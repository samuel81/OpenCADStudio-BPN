//! BPNSHPIN and BPNSHPOUT: ESRI Shapefile import and export.
//!
//! Parcels go out as polygons with their NIB, area (LUAS) and perimeter
//! (KELILING) and a `.prj` for the drawing's TM-3 zone. A shapefile comes in
//! as parcel boundaries (polygons), survey points (points) or polylines
//! (lines), converted from its own coordinate system into the drawing's
//! zone. Every attribute of an imported feature is kept on its entity as
//! XDATA (application `BPN_SHP`), so exporting it again writes the same
//! fields and values.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::commands::{apply_geolocation, no_parcels, require_zone, save, say_selection_only, unquote, Ctx};
use crate::doc;
use crate::interactive::AskText;
use bpn_core::geom::{point_in_polygon, BBox, Pt, Ring};
use bpn_core::layers::LayerRole;
use bpn_core::shp::{self, prj, Feature, Field, Geometry, Kind, Layer, P3};
use bpn_core::tm3::{rezone, Tm3Zone, TransverseMercator};
use ocs_plugin_api::host::{
    EntityType, ExtendedDataRecord, Handle, HostApi, LayerConfig, ReaderEntityKind, XDataValue,
};

/// XDATA application that holds a feature's original attributes.
pub const XDATA_APP: &str = "BPN_SHP";
/// Arcs are written as chords no further than this from the arc (metres).
pub const EXPORT_SAGITTA: f64 = 0.001;
/// Longest XDATA string (DXF keeps 255 bytes per value).
const CHUNK: usize = 250;
/// Fields the export always writes for parcels.
const PARCEL_FIELDS: [&str; 3] = ["NIB", "LUAS", "KELILING"];
/// Fields the export always writes for survey points.
const POINT_FIELDS: [&str; 4] = ["NAMA", "X", "Y", "Z"];
/// Attribute names that give a point its name, in order of preference.
const NAME_FIELDS: [&str; 6] = ["NAMA", "NAME", "TITIK", "ID", "NO", "KODE"];

// ── XDATA ───────────────────────────────────────────────────────────────

/// What an imported entity remembers about its feature.
#[derive(Debug, Clone, PartialEq)]
pub struct Original {
    /// `<file stem>#<record number>`: parts of one feature share it.
    pub feature: String,
    /// OUTER, HOLE, LINE or POINT.
    pub role: String,
    pub fields: Vec<(Field, String)>,
}

/// Encode a feature's attributes: a version tag, the feature id, the role,
/// then one `{ NAME|C|len|dec, value… }` group per field, the value cut into
/// pieces that fit a DXF string.
pub fn encode(o: &Original) -> ExtendedDataRecord {
    let mut r = ExtendedDataRecord::new(XDATA_APP);
    r.add_value(XDataValue::String("BPN_SHP 1".into()));
    r.add_value(XDataValue::String(format!("FEATURE {}", o.feature)));
    r.add_value(XDataValue::String(format!("ROLE {}", o.role)));
    for (f, v) in &o.fields {
        r.add_value(XDataValue::ControlString("{".into()));
        r.add_value(XDataValue::String(format!("{}|{}|{}|{}", f.name, f.kind, f.len, f.dec)));
        let mut rest = v.as_str();
        while !rest.is_empty() {
            let mut cut = rest.len().min(CHUNK);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            r.add_value(XDataValue::String(rest[..cut].to_string()));
            rest = &rest[cut..];
        }
        r.add_value(XDataValue::ControlString("}".into()));
    }
    r
}

/// Decode what [`encode`] wrote; `None` for anything else.
pub fn decode(r: &ExtendedDataRecord) -> Option<Original> {
    let mut it = r.values.iter();
    let text = |v: Option<&XDataValue>| match v {
        Some(XDataValue::String(s)) => Some(s.clone()),
        _ => None,
    };
    if text(it.next())? != "BPN_SHP 1" {
        return None;
    }
    let feature = text(it.next())?.strip_prefix("FEATURE ")?.to_string();
    let role = text(it.next())?.strip_prefix("ROLE ")?.to_string();
    let mut fields = Vec::new();
    while let Some(v) = it.next() {
        if !matches!(v, XDataValue::ControlString(s) if s == "{") {
            return None;
        }
        let head = text(it.next())?;
        let mut parts = head.rsplitn(4, '|');
        let dec: u8 = parts.next()?.parse().ok()?;
        let len: u8 = parts.next()?.parse().ok()?;
        let kind = parts.next()?.chars().next()?;
        let name = parts.next()?.to_string();
        let mut value = String::new();
        loop {
            match it.next()? {
                XDataValue::String(s) => value.push_str(s),
                XDataValue::ControlString(s) if s == "}" => break,
                _ => return None,
            }
        }
        fields.push((Field { name, kind, len, dec }, value));
    }
    Some(Original { feature, role, fields })
}

fn original_of(host: &dyn HostApi, h: Handle) -> Option<Original> {
    host.read_record(h, XDATA_APP).and_then(decode)
}

// ── Files ───────────────────────────────────────────────────────────────

/// The file next to `shp` with the same name and extension `ext`, in any
/// letter case.
fn sibling(shp: &Path, ext: &str) -> Option<PathBuf> {
    let stem = shp.file_stem()?.to_os_string();
    let dir = match shp.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let exact = dir.join(Path::new(&stem).with_extension(ext));
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.file_stem() == Some(stem.as_os_str())
            && p.extension()
                .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
            && p.is_file()
    })
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn today() -> (u16, u8, u8) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    shp::civil_from_days((secs / 86_400) as i64)
}

// ── Import ──────────────────────────────────────────────────────────────

/// How file coordinates become drawing coordinates.
enum Transform {
    Same,
    Rezone(Tm3Zone, Tm3Zone),
    FromTm(TransverseMercator, Tm3Zone),
    FromGeographic(Tm3Zone),
}

impl Transform {
    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        match self {
            Transform::Same => (x, y),
            Transform::Rezone(from, to) => rezone(*from, *to, x, y),
            Transform::FromTm(tm, to) => {
                let (lat, lon) = tm.inverse(x, y);
                to.projection().forward(lat, lon)
            }
            Transform::FromGeographic(to) => to.projection().forward(y, x),
        }
    }
}

fn all_points(layer: &Layer) -> impl Iterator<Item = &P3> {
    layer.features.iter().flat_map(|f| match &f.geometry {
        Geometry::Null => Vec::new(),
        Geometry::Points(p) => p.iter().collect(),
        Geometry::Parts(parts) => parts.iter().flatten().collect(),
    })
}

fn field_index(fields: &[Field], names: &[&str]) -> Option<usize> {
    names
        .iter()
        .find_map(|n| fields.iter().position(|f| f.name.eq_ignore_ascii_case(n)))
}

fn layer_name_for(stem: &str) -> String {
    let clean: String = stem
        .chars()
        .map(|c| {
            if "<>/\\\":;?*|=,`".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("SHP_{}", clean.to_uppercase())
}

/// `BPNSHPIN file.shp [LAYER name]`
pub(crate) fn import(host: &mut dyn HostApi, ctx: &mut Ctx, args: &str) {
    if args.trim().is_empty() {
        host.start_interactive(Box::new(AskText {
            prompt: "BPNSHPIN  Shapefile (.shp) path:".into(),
            verb: "BPNSHPIN",
            quote: true,
        }));
        return;
    }
    // A trailing LAYER <name> puts the shapes on that layer.
    let words: Vec<&str> = args.split_whitespace().collect();
    let (path_text, layer_opt) = if words.len() >= 3 && words[words.len() - 2].eq_ignore_ascii_case("LAYER") {
        let cut = args.trim_end().len() - words[words.len() - 1].len();
        let before = args[..cut].trim_end();
        (
            before[..before.len() - 5].trim_end().to_string(),
            Some(words[words.len() - 1].to_string()),
        )
    } else {
        (args.to_string(), None)
    };
    let path = PathBuf::from(unquote(&path_text));
    let is_shp = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("shp"));
    if !is_shp {
        host.push_error(&format!(
            "BPNSHPIN: give the .shp file of the shapefile ({} is not one)",
            path.display()
        ));
        return;
    }
    let shp_bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            host.push_error(&format!("BPNSHPIN: cannot read {}: {e}", path.display()));
            return;
        }
    };
    let read_opt = |ext: &str| sibling(&path, ext).and_then(|p| std::fs::read(p).ok());
    let dbf = read_opt("dbf");
    let cpg = read_opt("cpg").map(|b| String::from_utf8_lossy(&b).into_owned());
    let prj_text = read_opt("prj").map(|b| String::from_utf8_lossy(&b).into_owned());
    let name = file_name(&path);
    let t0 = Instant::now();
    let res = match shp::read(&shp_bytes, dbf.as_deref(), cpg.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            host.push_error(&format!("BPNSHPIN: {name}: {e}"));
            return;
        }
    };
    let layer = res.layer;
    let mut notes = res.notes;
    let first = all_points(&layer).find(|p| p.x.is_finite() && p.y.is_finite()).copied();
    let Some(first) = first else {
        host.push_error(&format!("BPNSHPIN: {name} holds no shapes"));
        return;
    };
    let looks_geographic = all_points(&layer).all(|p| p.x.abs() <= 180.0 && p.y.abs() <= 90.0);

    // Which zone and how to get there.
    let crs = match prj_text.as_deref().map(prj::parse) {
        Some(Err(e)) => {
            host.push_error(&format!("BPNSHPIN: {name}: {e}"));
            return;
        }
        Some(Ok(c)) => Some(c),
        None => None,
    };
    if matches!(crs, Some(prj::Crs::Geographic { .. })) && !looks_geographic {
        host.push_error(&format!(
            "BPNSHPIN: {name}: its .prj says longitude/latitude, but the coordinates are not degrees"
        ));
        return;
    }
    let source_lon = match &crs {
        Some(prj::Crs::Tm3(z)) => Some(z.projection().inverse(first.x, first.y).1),
        Some(prj::Crs::Tm { tm, .. }) => Some(tm.inverse(first.x, first.y).1),
        Some(prj::Crs::Geographic { .. }) => Some(first.x),
        None => None,
    };
    let mut zone = ctx.settings.zone;
    let mut zone_note = None;
    if zone.is_none() {
        let picked = match &crs {
            Some(prj::Crs::Tm3(z)) => Some((*z, "from its .prj")),
            Some(_) => source_lon
                .and_then(Tm3Zone::from_longitude)
                .map(|z| (z, "from where its data lies")),
            None => None,
        };
        match (picked, &crs) {
            (Some((z, why)), _) => {
                if let Err(e) = ctx.settings.set("ZONE", &z.to_string()) {
                    host.push_error(&format!("BPNSHPIN: {e}"));
                    return;
                }
                save(host, &ctx.settings);
                apply_geolocation(host, z);
                zone = Some(z);
                zone_note = Some(format!("Drawing zone set to TM-3 {z} {why} (BPNZONE changes it)."));
            }
            (None, Some(_)) => {
                host.push_error(&format!(
                    "BPNSHPIN: {name} lies outside Indonesia's TM-3 zones; set the drawing's zone first with BPNZONE"
                ));
                return;
            }
            (None, None) => {}
        }
    }
    let transform = match (&crs, zone) {
        (None, _) => Transform::Same,
        (Some(prj::Crs::Tm3(z)), Some(d)) if *z == d => Transform::Same,
        (Some(prj::Crs::Tm3(z)), Some(d)) => Transform::Rezone(*z, d),
        (Some(prj::Crs::Tm { tm, .. }), Some(d)) => Transform::FromTm(*tm, d),
        (Some(prj::Crs::Geographic { .. }), Some(d)) => Transform::FromGeographic(d),
        (Some(_), None) => unreachable!("a zone was picked above"),
    };
    let crs_text = match (&crs, zone) {
        (None, _) => "no .prj: coordinates taken as they are".to_string(),
        (Some(c), Some(d)) if matches!(transform, Transform::Same) => {
            format!("{}, the drawing's zone {d}", c.describe())
        }
        (Some(c), Some(d)) => format!("{} converted to TM-3 {d}", c.describe()),
        (Some(c), None) => c.describe(),
    };
    let xy = |p: &P3| {
        let (x, y) = transform.apply(p.x, p.y);
        Pt::new(x, y)
    };

    // Entities, each with the XDATA it gets once added.
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let h = ctx.h();
    let mut ents: Vec<EntityType> = Vec::new();
    let mut tags: Vec<Option<Original>> = Vec::new();
    let mut counts = HashMap::<&str, usize>::new();
    let nib_field = field_index(&layer.fields, &["NIB"]);
    let name_field = field_index(&layer.fields, &NAME_FIELDS);
    let target = match (&layer_opt, layer.kind) {
        (Some(l), _) => l.clone(),
        (None, Kind::Polygon) => ctx.layer(LayerRole::Parcel),
        (None, Kind::Point | Kind::MultiPoint) => ctx.layer(LayerRole::SurveyPoint),
        (None, Kind::PolyLine) => layer_name_for(&stem),
    };
    match (&layer_opt, layer.kind) {
        (None, Kind::Polygon) => {
            doc::ensure_layer(host, &ctx.layers, LayerRole::Parcel);
            doc::ensure_layer(host, &ctx.layers, LayerRole::Nib);
        }
        (None, Kind::Point | Kind::MultiPoint) => {
            doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyPoint);
            doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyLabel);
        }
        _ => {
            let _ = host.add_layer(LayerConfig {
                name: target.clone(),
                ..Default::default()
            });
            if layer.kind == Kind::Polygon {
                doc::ensure_layer(host, &ctx.layers, LayerRole::Nib);
            }
            if matches!(layer.kind, Kind::Point | Kind::MultiPoint) {
                doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyLabel);
            }
        }
    }
    let nib_layer = ctx.layer(LayerRole::Nib);
    let label_layer = ctx.layer(LayerRole::SurveyLabel);
    let mut multipart = 0usize;
    let mut nulls = 0usize;
    for (i, f) in layer.features.iter().enumerate() {
        let original = |role: &str| Original {
            feature: format!("{stem}#{}", i + 1),
            role: role.to_string(),
            fields: layer.fields.iter().cloned().zip(f.values.iter().cloned()).collect(),
        };
        match (&f.geometry, layer.kind) {
            (Geometry::Null, _) => nulls += 1,
            (Geometry::Points(pts), _) => {
                let label = name_field.map(|k| f.values[k].as_str()).unwrap_or("");
                for p in pts {
                    let at = xy(p);
                    ents.push(doc::point(&target, at, p.z));
                    tags.push(Some(original("POINT")));
                    *counts.entry("point").or_default() += 1;
                    if !label.is_empty() {
                        ents.push(doc::text_left(
                            &label_layer,
                            Pt::new(at.x + 0.5 * h, at.y + 0.5 * h),
                            h,
                            label,
                        ));
                        tags.push(None);
                    }
                }
            }
            (Geometry::Parts(parts), Kind::PolyLine) => {
                for part in parts.iter().filter(|p| p.len() >= 2) {
                    let pts: Vec<Pt> = part.iter().map(xy).collect();
                    ents.push(doc::polyline(&target, &pts, false));
                    tags.push(Some(original("LINE")));
                    *counts.entry("line").or_default() += 1;
                }
            }
            (Geometry::Parts(parts), _) => {
                let polys = shp::polygons(parts);
                if polys.len() > 1 {
                    multipart += 1;
                }
                let nib = nib_field.map(|k| f.values[k].as_str()).unwrap_or("");
                for poly in polys {
                    let outer: Vec<Pt> = poly.outer.iter().map(|p| xy(&P3::new(p.x, p.y, 0.0))).collect();
                    let holes: Vec<Vec<Pt>> = poly
                        .holes
                        .iter()
                        .map(|r| r.iter().map(|p| xy(&P3::new(p.x, p.y, 0.0))).collect())
                        .collect();
                    ents.push(doc::polyline(&target, &outer, true));
                    tags.push(Some(original("OUTER")));
                    *counts.entry("boundary").or_default() += 1;
                    for hole in &holes {
                        ents.push(doc::polyline(&target, hole, true));
                        tags.push(Some(original("HOLE")));
                        *counts.entry("hole").or_default() += 1;
                    }
                    if !nib.is_empty() {
                        let at = shp::label_point(&shp::Polygon { outer, holes });
                        if let Some(at) = at {
                            ents.push(doc::text_mc(&nib_layer, at, 0.0, h, nib));
                            tags.push(None);
                            *counts.entry("nib").or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    if ents.is_empty() {
        host.push_error(&format!("BPNSHPIN: {name} holds no shapes to draw"));
        return;
    }
    host.begin_undo_group("BPNSHPIN");
    let n_ents = ents.len();
    let handles = host.add_entities(ents);
    let mut refused = 0usize;
    let mut no_attrs = 0usize;
    if handles.len() == n_ents {
        for (handle, tag) in handles.iter().zip(tags) {
            if handle.is_null() {
                refused += 1;
                continue;
            }
            if let Some(o) = tag {
                if !o.fields.is_empty() && !host.write_record(*handle, encode(&o)) {
                    no_attrs += 1;
                }
            }
        }
    } else {
        refused = n_ents;
    }
    host.end_undo_group();

    let mut made = Vec::new();
    for (key, one, many) in [
        ("boundary", "parcel boundary", "parcel boundaries"),
        ("hole", "hole", "holes"),
        ("line", "polyline", "polylines"),
        ("point", "point", "points"),
    ] {
        if let Some(&n) = counts.get(key) {
            made.push(format!("{n} {}", if n == 1 { one } else { many }));
        }
    }
    host.push_output(&format!(
        "BPNSHPIN: {} {} feature(s) from {name} ({crs_text}) in {:.0} ms: {} on layer {target}.",
        layer.features.len() - nulls,
        layer.kind.name(),
        t0.elapsed().as_secs_f64() * 1000.0,
        made.join(", ")
    ));
    if let Some(n) = counts.get("nib") {
        host.push_output(&format!("  {n} NIB label(s) from the NIB field on layer {nib_layer}."));
    } else if layer.kind == Kind::Polygon {
        host.push_info("  The file has no NIB field (or it is empty): BPNNIB numbers the parcels.");
    }
    if !layer.fields.is_empty() {
        host.push_output(&format!(
            "  Attributes kept with each shape ({}): BPNSHPOUT writes them back.",
            layer
                .fields
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(n) = zone_note {
        host.push_output(&format!("  {n}"));
    }
    if counts.contains_key("hole") {
        host.push_info(
            "  Holes are drawn as their own closed polylines; BPNCHECK reports each as a parcel inside a parcel.",
        );
    }
    if multipart > 0 {
        host.push_info(&format!(
            "  {multipart} multi-part feature(s) became one boundary per part; each part exports as its own record."
        ));
    }
    if nulls > 0 {
        notes.push(format!("{nulls} record(s) with no shape were skipped"));
    }
    if crs.is_none() && looks_geographic {
        host.push_error(
            "  The coordinates look like longitude/latitude, but there is no .prj to say so. Add the .prj, or convert the file first.",
        );
    }
    for n in notes {
        host.push_info(&format!("  Note: {n}."));
    }
    if refused > 0 {
        host.push_error(&format!(
            "  {refused} entit(ies) were refused by the drawing (locked layer?)."
        ));
    }
    if no_attrs > 0 {
        host.push_error(&format!(
            "  {no_attrs} shape(s) could not keep their attributes (more than a drawing holds per object, or a locked layer)."
        ));
    }
    let _ = host.execute_command("ZOOM E");
}

// ── Export ──────────────────────────────────────────────────────────────

/// Join the original fields of many features into one column list, leaving
/// out the names the export writes itself. A name seen with two types
/// becomes text.
fn merged_fields(originals: &[Option<&Original>], reserved: &[&str]) -> Vec<Field> {
    let mut out: Vec<Field> = Vec::new();
    for o in originals.iter().flatten() {
        for (f, _) in &o.fields {
            if reserved.iter().any(|r| r.eq_ignore_ascii_case(&f.name)) {
                continue;
            }
            match out.iter_mut().find(|g| g.name.eq_ignore_ascii_case(&f.name)) {
                None => out.push(f.clone()),
                Some(g) => {
                    if g.kind != f.kind {
                        g.kind = 'C';
                        g.dec = 0;
                    } else {
                        g.dec = g.dec.max(f.dec);
                    }
                    g.len = g.len.max(f.len);
                }
            }
        }
    }
    out
}

fn original_values(o: Option<&Original>, fields: &[Field]) -> Vec<String> {
    fields
        .iter()
        .map(|f| {
            o.and_then(|o| o.fields.iter().find(|(g, _)| g.name.eq_ignore_ascii_case(&f.name)))
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        })
        .collect()
}

fn number_field(name: &str, values: &[f64], dec: u8, min: usize) -> Field {
    let w = values
        .iter()
        .map(|&v| shp::number_width(v, dec))
        .max()
        .unwrap_or(0)
        .max(min)
        .min(20);
    Field::number(name, w as u8, dec)
}

fn text_field(name: &str, values: &[String], min: usize) -> Field {
    let w = values.iter().map(|v| v.len()).max().unwrap_or(0).clamp(min, 254);
    Field::text(name, w as u8)
}

/// Open point list of a ring, arcs as chords, repeated points dropped.
fn chords(r: &Ring) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for p in r.densify(EXPORT_SAGITTA) {
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// `BPNSHPOUT [TITIK] [REPLACE] file.shp`
pub(crate) fn export(host: &mut dyn HostApi, ctx: &Ctx, args: &str) {
    let mut rest = args.trim();
    let (mut points, mut replace) = (false, false);
    loop {
        let (w, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if w.eq_ignore_ascii_case("TITIK") {
            points = true;
        } else if w.eq_ignore_ascii_case("REPLACE") {
            replace = true;
        } else {
            break;
        }
        rest = tail.trim_start();
    }
    if rest.is_empty() {
        let verb = match (points, replace) {
            (false, false) => "BPNSHPOUT",
            (true, false) => "BPNSHPOUT TITIK",
            (false, true) => "BPNSHPOUT REPLACE",
            (true, true) => "BPNSHPOUT TITIK REPLACE",
        };
        host.start_interactive(Box::new(AskText {
            prompt: format!(
                "BPNSHPOUT  Shapefile to write (.shp; the .shx, .dbf, .prj and .cpg go beside it) for the {}:",
                if points { "survey points" } else { "parcels" }
            ),
            verb,
            quote: true,
        }));
        return;
    }
    let Some(zone) = require_zone(host, ctx, "BPNSHPOUT") else {
        return;
    };
    let mut path = PathBuf::from(unquote(rest));
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("shp")) {
        let mut s = path.into_os_string();
        s.push(".shp");
        path = PathBuf::from(s);
    }
    let set: Vec<PathBuf> = ["shp", "shx", "dbf", "prj", "cpg"]
        .iter()
        .map(|e| path.with_extension(e))
        .collect();
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if !dir.is_dir() {
            host.push_error(&format!("BPNSHPOUT: folder {} not found", dir.display()));
            return;
        }
    }
    let existing: Vec<String> = set.iter().filter(|p| p.exists()).map(|p| file_name(p)).collect();
    if !existing.is_empty() && !replace {
        host.push_error(&format!(
            "BPNSHPOUT: {} already exist(s). Pick another name, or overwrite with BPNSHPOUT {}REPLACE {}",
            existing.join(", "),
            if points { "TITIK " } else { "" },
            path.display()
        ));
        return;
    }
    let t0 = Instant::now();
    let built = if points {
        point_layer(host, ctx)
    } else {
        parcel_layer(host, ctx)
    };
    let Some((layer, summary, notes)) = built else {
        return;
    };
    let files = match shp::write(&layer, today()) {
        Ok(f) => f,
        Err(e) => {
            host.push_error(&format!("BPNSHPOUT: {e}"));
            return;
        }
    };
    let prj_text = prj::tm3(zone);
    let contents: [&[u8]; 5] = [
        &files.shp,
        &files.shx,
        &files.dbf,
        prj_text.as_bytes(),
        shp::CPG.as_bytes(),
    ];
    for (p, bytes) in set.iter().zip(contents) {
        if let Err(e) = std::fs::write(p, bytes) {
            host.push_error(&format!("BPNSHPOUT: cannot write {}: {e}", p.display()));
            return;
        }
    }
    host.push_output(&format!(
        "BPNSHPOUT: {summary} to {} (with .shx .dbf .prj .cpg), TM-3 zone {zone} (EPSG:{}), in {:.0} ms.",
        file_name(&path),
        zone.epsg(),
        t0.elapsed().as_secs_f64() * 1000.0
    ));
    host.push_output(&format!(
        "  Fields: {}.",
        layer
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if !existing.is_empty() {
        host.push_info(&format!("  Replaced {}.", existing.join(", ")));
    }
    for n in notes {
        host.push_info(&format!("  {n}"));
    }
}

struct OutParcel {
    ring: Ring,
    pts: Vec<Pt>,
    holes: Vec<(Ring, Vec<Pt>)>,
    original: Option<Original>,
}

type Built = (Layer, String, Vec<String>);

fn parcel_layer(host: &mut dyn HostApi, ctx: &Ctx) -> Option<Built> {
    let (parcels, from_selection) = doc::parcels(host, &ctx.layers);
    if from_selection {
        say_selection_only(host, "BPNSHPOUT", parcels.len());
    }
    if parcels.is_empty() {
        no_parcels(host, ctx, "BPNSHPOUT");
        return None;
    }
    let (mut open, mut degenerate, mut orphan_holes) = (0usize, 0usize, 0usize);
    let mut outs: Vec<OutParcel> = Vec::new();
    let mut holes: Vec<(Ring, Vec<Pt>, String)> = Vec::new();
    for p in &parcels {
        if !p.ring.closed {
            open += 1;
            continue;
        }
        let ring = p.ring.simplified(ctx.settings.eps);
        let pts = chords(&ring);
        if ring.vertices.len() < 3 || pts.len() < 3 || ring.area() <= 0.0 {
            degenerate += 1;
            continue;
        }
        let original = original_of(host, p.handle);
        match original {
            Some(o) if o.role == "HOLE" => holes.push((ring, pts, o.feature)),
            o => outs.push(OutParcel {
                ring,
                pts,
                holes: Vec::new(),
                original: o,
            }),
        }
    }
    for (ring, pts, feature) in holes {
        let probe = bpn_core::geom::interior_point(&pts).unwrap_or(pts[0]);
        let home = outs
            .iter_mut()
            .find(|o| o.original.as_ref().is_some_and(|x| x.feature == feature) && point_in_polygon(probe, &o.pts));
        match home {
            Some(o) => o.holes.push((ring, pts)),
            None => orphan_holes += 1,
        }
    }
    if outs.is_empty() {
        host.push_error(
            "BPNSHPOUT: none of the parcels is a closed polyline with an area. BPNCLEAN closes nearly closed ones.",
        );
        return None;
    }
    // NIB: the NIB labels inside each parcel (and outside its holes).
    let labels = doc::nib_labels(host, &ctx.layers);
    let boxes: Vec<BBox> = outs.iter().map(|o| BBox::of(&o.pts)).collect();
    let index = bpn_core::index::GridIndex::new(&boxes);
    let mut inside: Vec<Vec<&str>> = vec![Vec::new(); outs.len()];
    for l in &labels {
        for i in index.query_point(l.at) {
            let o = &outs[i];
            if point_in_polygon(l.at, &o.pts) && !o.holes.iter().any(|(_, h)| point_in_polygon(l.at, h)) {
                inside[i].push(l.text.as_str());
            }
        }
    }
    let (mut no_nib, mut two_nibs) = (0usize, 0usize);
    let nibs: Vec<String> = outs
        .iter()
        .zip(&inside)
        .map(|(o, found)| {
            let mut texts: Vec<String> = found
                .iter()
                .map(|t| bpn_core::nib::strip_mtext_codes(t).trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            texts.dedup();
            if texts.len() > 1 {
                two_nibs += 1;
            }
            if texts.is_empty() {
                let from_file = o
                    .original
                    .as_ref()
                    .and_then(|x| x.fields.iter().find(|(f, _)| f.name.eq_ignore_ascii_case("NIB")))
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                if from_file.is_empty() {
                    no_nib += 1;
                }
                from_file
            } else {
                texts.join(";")
            }
        })
        .collect();
    let areas: Vec<f64> = outs
        .iter()
        .map(|o| o.ring.area() - o.holes.iter().map(|(r, _)| r.area()).sum::<f64>())
        .collect();
    let perimeters: Vec<f64> = outs
        .iter()
        .map(|o| o.ring.perimeter() + o.holes.iter().map(|(r, _)| r.perimeter()).sum::<f64>())
        .collect();
    let originals: Vec<Option<&Original>> = outs.iter().map(|o| o.original.as_ref()).collect();
    let extra = merged_fields(&originals, &PARCEL_FIELDS);
    let mut fields = vec![
        text_field("NIB", &nibs, 20),
        number_field("LUAS", &areas, 3, 16),
        number_field("KELILING", &perimeters, 3, 16),
    ];
    fields.extend(extra.iter().cloned());
    let features: Vec<Feature> = outs
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let hole_pts: Vec<Vec<Pt>> = o.holes.iter().map(|(_, h)| h.clone()).collect();
            let mut values = vec![
                nibs[i].clone(),
                shp::format_number(areas[i], 3),
                shp::format_number(perimeters[i], 3),
            ];
            values.extend(original_values(o.original.as_ref(), &extra));
            Feature {
                geometry: Geometry::Parts(shp::orient_polygon(&o.pts, &hole_pts)),
                values,
            }
        })
        .collect();
    let mut notes = Vec::new();
    let hole_count: usize = outs.iter().map(|o| o.holes.len()).sum();
    if hole_count > 0 {
        notes.push(format!("{hole_count} hole(s) written inside their parcels."));
    }
    if open > 0 {
        notes.push(format!(
            "Skipped {open} open polyline(s): a parcel must be closed (BPNCLEAN closes nearly closed ones)."
        ));
    }
    if degenerate > 0 {
        notes.push(format!("Skipped {degenerate} polyline(s) with no area."));
    }
    if orphan_holes > 0 {
        notes.push(format!(
            "Skipped {orphan_holes} hole(s) whose parcel is not being exported or no longer surrounds them."
        ));
    }
    if no_nib > 0 {
        notes.push(format!(
            "{no_nib} parcel(s) have no NIB label inside; their NIB is empty (BPNNIB numbers them)."
        ));
    }
    if two_nibs > 0 {
        notes.push(format!(
            "{two_nibs} parcel(s) hold more than one NIB label; the NIB field lists them separated by ; (BPNCHECK shows them)."
        ));
    }
    if outs.iter().any(|o| o.ring.vertices.iter().any(|v| v.bulge != 0.0)) {
        notes.push(format!(
            "Arcs are written as chords within {} mm of the arc; LUAS and KELILING are the true values.",
            EXPORT_SAGITTA * 1000.0
        ));
    }
    let n = features.len();
    Some((
        Layer {
            kind: Kind::Polygon,
            has_z: false,
            fields,
            features,
        },
        format!("{n} parcel(s)"),
        notes,
    ))
}

fn point_layer(host: &mut dyn HostApi, ctx: &Ctx) -> Option<Built> {
    let sel = host.selection();
    let from_selection = !sel.is_empty();
    let point_layer = ctx.layer(LayerRole::SurveyPoint);
    let handles = if from_selection {
        sel
    } else {
        doc::handles_on_layer(host, &point_layer, &[ReaderEntityKind::Point])
    };
    let pts: Vec<(Handle, P3)> = doc::fetch(host, &handles)
        .into_iter()
        .filter_map(|(h, e)| match e {
            EntityType::Point(p) => Some((h, P3::new(p.location.x, p.location.y, p.location.z))),
            _ => None,
        })
        .collect();
    if from_selection {
        say_selection_only(host, "BPNSHPOUT TITIK", pts.len());
    }
    if pts.is_empty() {
        host.push_error(&format!(
            "BPNSHPOUT TITIK: no points. Select points, or put them on layer {point_layer} (BPNIMPORT does)."
        ));
        return None;
    }
    // Names: the survey label BPNIMPORT and BPNSHPIN put up and right of
    // each point, matched to the nearest point within one text height.
    let h = ctx.h();
    let cell = |p: Pt| ((p.x / h).floor() as i64, (p.y / h).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, (_, p)) in pts.iter().enumerate() {
        grid.entry(cell(p.xy())).or_default().push(i);
    }
    let mut names: Vec<Option<(f64, String)>> = vec![None; pts.len()];
    let label_handles = doc::handles_on_layer(host, &ctx.layer(LayerRole::SurveyLabel), &[ReaderEntityKind::Text]);
    for (_, e) in doc::fetch(host, &label_handles) {
        let EntityType::Text(t) = e else { continue };
        let at = Pt::new(t.insertion_point.x - 0.5 * h, t.insertion_point.y - 0.5 * h);
        let (cx, cy) = cell(at);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &i in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    let d = pts[i].1.xy().dist(at);
                    if d <= h && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, i));
                    }
                }
            }
        }
        if let Some((d, i)) = best {
            if names[i].as_ref().is_none_or(|(bd, _)| d < *bd) {
                names[i] = Some((d, bpn_core::nib::strip_mtext_codes(&t.value).trim().to_string()));
            }
        }
    }
    let originals: Vec<Option<Original>> = pts.iter().map(|(hd, _)| original_of(host, *hd)).collect();
    let refs: Vec<Option<&Original>> = originals.iter().map(Option::as_ref).collect();
    let extra = merged_fields(&refs, &POINT_FIELDS);
    let name_vals: Vec<String> = names
        .iter()
        .map(|n| n.as_ref().map(|(_, s)| s.clone()).unwrap_or_default())
        .collect();
    let xs: Vec<f64> = pts.iter().map(|(_, p)| p.x).collect();
    let ys: Vec<f64> = pts.iter().map(|(_, p)| p.y).collect();
    let zs: Vec<f64> = pts.iter().map(|(_, p)| p.z).collect();
    let mut fields = vec![
        text_field("NAMA", &name_vals, 10),
        number_field("X", &xs, 3, 14),
        number_field("Y", &ys, 3, 14),
        number_field("Z", &zs, 3, 10),
    ];
    fields.extend(extra.iter().cloned());
    let features = pts
        .iter()
        .enumerate()
        .map(|(i, (_, p))| {
            let mut values = vec![
                name_vals[i].clone(),
                shp::format_number(p.x, 3),
                shp::format_number(p.y, 3),
                shp::format_number(p.z, 3),
            ];
            values.extend(original_values(refs[i], &extra));
            Feature {
                geometry: Geometry::Points(vec![*p]),
                values,
            }
        })
        .collect::<Vec<_>>();
    let unnamed = name_vals.iter().filter(|n| n.is_empty()).count();
    let mut notes = Vec::new();
    if unnamed > 0 {
        notes.push(format!(
            "{unnamed} point(s) have no name label next to them; their NAMA is empty."
        ));
    }
    let n = features.len();
    Some((
        Layer {
            kind: Kind::Point,
            has_z: true,
            fields,
            features,
        },
        format!("{n} survey point(s) (3D)"),
        notes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdata_round_trip_with_long_and_unicode_values() {
        let long = "é".repeat(200) + "x"; // 401 bytes: three pieces
        let o = Original {
            feature: "bidang#7".into(),
            role: "OUTER".into(),
            fields: vec![
                (Field::text("PEMILIK", 254), long.clone()),
                (Field::number("LUAS_SERT", 12, 2), "1234.50".into()),
                (Field::text("A|B", 5), String::new()),
            ],
        };
        let r = encode(&o);
        assert_eq!(r.application_name, XDATA_APP);
        assert!(r.values.iter().all(|v| match v {
            XDataValue::String(s) => s.len() <= CHUNK,
            _ => true,
        }));
        assert_eq!(decode(&r), Some(o));
        let mut other = ExtendedDataRecord::new(XDATA_APP);
        other.add_value(XDataValue::String("something else".into()));
        assert_eq!(decode(&other), None);
    }

    #[test]
    fn fields_merge_by_name() {
        let a = Original {
            feature: "a#1".into(),
            role: "OUTER".into(),
            fields: vec![
                (Field::number("NIB", 14, 0), "1".into()),
                (Field::number("NO", 4, 0), "1".into()),
            ],
        };
        let b = Original {
            feature: "b#1".into(),
            role: "OUTER".into(),
            fields: vec![
                (Field::text("no", 10), "x".into()),
                (Field::number("HARGA", 12, 2), "5.00".into()),
            ],
        };
        let f = merged_fields(&[Some(&a), None, Some(&b)], &PARCEL_FIELDS);
        assert_eq!(f, vec![Field::text("NO", 10), Field::number("HARGA", 12, 2)]);
        assert_eq!(original_values(Some(&b), &f), vec!["x".to_string(), "5.00".to_string()]);
        assert_eq!(original_values(None, &f), vec![String::new(), String::new()]);
    }

    #[test]
    fn layer_names_for_lines() {
        assert_eq!(layer_name_for("jalan desa"), "SHP_JALAN DESA");
        assert_eq!(layer_name_for("a/b:c"), "SHP_A_B_C");
    }
}
