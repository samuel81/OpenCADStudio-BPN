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
/// Fields the export works out from the drawing, and the column that keeps
/// a file's own value when it differs.
const PARCEL_KEPT: [(&str, &str); 3] = [("NIB", "NIB_ASAL"), ("LUAS", "LUAS_ASAL"), ("KELILING", "KEL_ASAL")];
const POINT_KEPT: [(&str, &str); 4] = [("NAMA", "NAMA_ASAL"), ("X", "X_ASAL"), ("Y", "Y_ASAL"), ("Z", "Z_ASAL")];
/// Longest file name part of a feature id (bytes), so `FEATURE …` stays
/// within a DXF string.
const MAX_STEM: usize = 200;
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
/// letter case (the name's own case first).
fn sibling(shp: &Path, ext: &str) -> Option<PathBuf> {
    let stem = shp.file_stem()?.to_os_string();
    let dir = match shp.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    // Not `with_extension`: that would pair `x.v2.shp` with `x.dbf`.
    let mut name = stem.clone();
    name.push(".");
    name.push(ext);
    let exact = dir.join(name);
    if exact.is_file() {
        return Some(exact);
    }
    // Otherwise the extension in any case, the name exactly if one is there,
    // else in any case too (as Windows would find it).
    let stem_text = stem.to_string_lossy();
    let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(ext))
                && p.file_stem()
                    .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem_text.to_lowercase())
                && p.is_file()
        })
        .collect();
    found.sort_by_key(|p| p.file_stem() != Some(stem.as_os_str()));
    found.into_iter().next()
}

/// The start of the feature ids of one import: the file name (cut to
/// [`MAX_STEM`] bytes) and a token of the moment, so two imports of files
/// with the same name never share ids.
fn feature_prefix(stem: &str) -> String {
    let mut cut = stem.len().min(MAX_STEM);
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}@{:x}.{:x}", &stem[..cut], (nanos as u64) & 0xFF_FFFF_FFFF, seq)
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
    let mut new_zone = None;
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
                // Set once the import is known to draw something.
                zone = Some(z);
                new_zone = Some(z);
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
    let run = feature_prefix(&stem);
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
    let nib_layer = ctx.layer(LayerRole::Nib);
    let label_layer = ctx.layer(LayerRole::SurveyLabel);
    let mut multipart = 0usize;
    let mut nulls = 0usize;
    for (i, f) in layer.features.iter().enumerate() {
        let original = |role: &str| Original {
            feature: format!("{run}#{}", i + 1),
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
    // Only now, with something to draw, change the drawing.
    if let Some(z) = new_zone {
        if let Err(e) = ctx.settings.set("ZONE", &z.to_string()) {
            host.push_error(&format!("BPNSHPIN: {e}"));
            return;
        }
    }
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
    host.begin_undo_group("BPNSHPIN");
    if let Some(z) = new_zone {
        save(host, &ctx.settings);
        apply_geolocation(host, z);
    }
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
        let list = layer
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let (exported_on, measured): (Option<String>, &[(&str, &str)]) = match layer.kind {
            Kind::Polygon => (Some(ctx.layer(LayerRole::Parcel)), &PARCEL_KEPT),
            Kind::Point | Kind::MultiPoint => (Some(ctx.layer(LayerRole::SurveyPoint)), &POINT_KEPT),
            Kind::PolyLine => (None, &[]),
        };
        match exported_on {
            Some(home) => {
                let how = if target.eq_ignore_ascii_case(&home) {
                    "BPNSHPOUT writes them back".to_string()
                } else {
                    format!("BPNSHPOUT writes them back for the shapes you select (they are not on {home})")
                };
                host.push_output(&format!("  Attributes kept with each shape ({list}): {how}."));
                let ours: Vec<(&str, &str)> = measured
                    .iter()
                    .filter(|(n, _)| layer.fields.iter().any(|f| f.name.eq_ignore_ascii_case(n)))
                    .copied()
                    .collect();
                if !ours.is_empty() {
                    host.push_info(&format!(
                        "  BPNSHPOUT takes {} from the drawing again; where the file's own value differs, the file's value goes out as {}.",
                        ours.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "),
                        ours.iter().map(|(_, a)| *a).collect::<Vec<_>>().join(", ")
                    ));
                }
            }
            None => host.push_output(&format!("  Attributes kept with each polyline ({list}).")),
        }
    }
    if layer.has_z && matches!(layer.kind, Kind::PolyLine | Kind::Polygon) && all_points(&layer).any(|p| p.z != 0.0) {
        notes.push(
            "the file's heights (Z) of lines and polygons were not kept: they are drawn flat (points keep theirs)"
                .into(),
        );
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

/// Split `BPNSHPOUT` arguments into the TITIK and REPLACE options (before
/// or after the file name) and the file name.
fn out_args(args: &str) -> Result<(bool, bool, String), String> {
    let (mut points, mut replace) = (false, false);
    let mut option = |w: &str| {
        if w.eq_ignore_ascii_case("TITIK") {
            points = true;
            true
        } else if w.eq_ignore_ascii_case("REPLACE") {
            replace = true;
            true
        } else {
            false
        }
    };
    let mut rest = args.trim();
    loop {
        let (w, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if w.is_empty() || !option(w) {
            break;
        }
        rest = tail.trim_start();
    }
    let path = if let Some(inner) = rest.strip_prefix('"') {
        // A quoted name: options may follow the closing quote.
        let (name, after) = inner.split_once('"').ok_or("the file name has no closing quote")?;
        for w in after.split_whitespace() {
            if !option(w) {
                return Err(format!("did not understand {w:?} after the file name"));
            }
        }
        name.to_string()
    } else {
        // Options after the name: TITIK or REPLACE as last words, as long
        // as something is left for the name.
        let mut name = rest.trim_end();
        while let Some((before, last)) = name.rsplit_once(char::is_whitespace) {
            if before.trim().is_empty() || !option(last) {
                break;
            }
            name = before.trim_end();
        }
        unquote(name).to_string()
    };
    Ok((points, replace, path))
}

/// The export's file for extension `ext`: an existing file of the set in
/// any letter case keeps its name; otherwise `ext` in the case the user
/// typed `.shp`.
fn target(shp: &Path, ext: &str, upper: bool) -> PathBuf {
    if ext.eq_ignore_ascii_case("shp") {
        return shp.to_path_buf();
    }
    sibling(shp, ext).unwrap_or_else(|| {
        let mut name = shp.file_stem().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(if upper {
            ext.to_ascii_uppercase()
        } else {
            ext.to_string()
        });
        shp.with_file_name(name)
    })
}

/// Write the files of a set: each to a temporary name beside it first,
/// then, once all are written and every old file can be replaced, renamed
/// into place, so a failure leaves the old set as it was.
fn write_set(files: &[(PathBuf, &[u8])]) -> Result<(), String> {
    let tmp_of = |p: &Path| {
        let mut n = std::ffi::OsString::from(".");
        n.push(p.file_name().unwrap_or_default());
        n.push(".bpn-tmp");
        p.with_file_name(n)
    };
    let mut written: Vec<PathBuf> = Vec::new();
    let clean = |written: &[PathBuf]| {
        for t in written {
            let _ = std::fs::remove_file(t);
        }
    };
    for (p, bytes) in files {
        let t = tmp_of(p);
        if let Err(e) = std::fs::write(&t, bytes) {
            clean(&written);
            let _ = std::fs::remove_file(&t);
            return Err(format!("cannot write {}: {e}", p.display()));
        }
        written.push(t);
    }
    // An old file another program holds open (ArcGIS, QGIS on Windows)
    // cannot be replaced: find out before anything is.
    for (p, _) in files {
        if p.exists() {
            if let Err(e) = std::fs::OpenOptions::new().write(true).open(p) {
                clean(&written);
                return Err(format!(
                    "cannot replace {}: {e} (is it open in another program?); nothing was changed",
                    p.display()
                ));
            }
        }
    }
    for ((p, _), t) in files.iter().zip(&written) {
        if let Err(e) = std::fs::rename(t, p) {
            clean(&written);
            return Err(format!("cannot write {}: {e}", p.display()));
        }
    }
    Ok(())
}

/// `BPNSHPOUT [TITIK] [REPLACE] file.shp [TITIK] [REPLACE]`
pub(crate) fn export(host: &mut dyn HostApi, ctx: &Ctx, args: &str) {
    let (points, replace, name) = match out_args(args) {
        Ok(a) => a,
        Err(e) => {
            host.push_error(&format!("BPNSHPOUT: {e}"));
            return;
        }
    };
    if name.is_empty() {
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
    let mut path = PathBuf::from(&name);
    let upper = match path.extension() {
        Some(e) if e.eq_ignore_ascii_case("shp") => e.to_string_lossy() == "SHP",
        _ => {
            let mut s = path.into_os_string();
            s.push(".shp");
            path = PathBuf::from(s);
            false
        }
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if !dir.is_dir() {
            host.push_error(&format!("BPNSHPOUT: folder {} not found", dir.display()));
            return;
        }
    }
    // A set already there in another letter case is the same set: keep its
    // names, so the files still go together on a case-sensitive disk.
    if let Some(old) = sibling(&path, "shp") {
        path = old;
    }
    let set: Vec<PathBuf> = ["shp", "shx", "dbf", "prj", "cpg"]
        .iter()
        .map(|e| target(&path, e, upper))
        .collect();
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
    let Some((mut layer, summary, mut notes)) = built else {
        return;
    };
    finish_fields(&mut layer, &mut notes);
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
    let pairs: Vec<(PathBuf, &[u8])> = set.iter().cloned().zip(contents).collect();
    if let Err(e) = write_set(&pairs) {
        host.push_error(&format!("BPNSHPOUT: {e}"));
        return;
    }
    // Spatial indexes of the old set describe shapes that are gone.
    let mut stale = Vec::new();
    if !existing.is_empty() {
        for ext in ["qix", "sbn", "sbx"] {
            if let Some(p) = sibling(&path, ext) {
                if std::fs::remove_file(&p).is_ok() {
                    stale.push(file_name(&p));
                }
            }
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
    if !stale.is_empty() {
        host.push_info(&format!(
            "  Removed the old spatial index {} (it described the old shapes).",
            stale.join(", ")
        ));
    }
    for n in notes {
        host.push_info(&format!("  {n}"));
    }
}

/// Make the column names valid for a `.dbf` and keep at most
/// [`shp::MAX_FIELDS`] columns, saying what changed.
fn finish_fields(layer: &mut Layer, notes: &mut Vec<String>) {
    if layer.fields.len() > shp::MAX_FIELDS {
        let dropped: Vec<String> = layer.fields[shp::MAX_FIELDS..].iter().map(|f| f.name.clone()).collect();
        layer.fields.truncate(shp::MAX_FIELDS);
        for f in &mut layer.features {
            f.values.truncate(shp::MAX_FIELDS);
        }
        notes.push(format!(
            "A .dbf holds at most {} columns; left out {}.",
            shp::MAX_FIELDS,
            dropped.join(", ")
        ));
    }
    let changed = shp::fix_field_names(&mut layer.fields);
    if !changed.is_empty() {
        notes.push(format!(
            "Column name(s) changed to fit a .dbf (ASCII letters, digits and _, at most 10): {}.",
            changed
                .iter()
                .map(|(a, b)| format!("{a} → {b}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
}

/// When a feature's file had its own value for a column the export works
/// out again, and any of them differs from what is written now, the file's
/// values as a column of their own (named `asal`).
fn kept_column(
    name: &str,
    asal: &str,
    originals: &[Option<&Original>],
    written: &[String],
    numeric: bool,
) -> Option<(Field, Vec<String>)> {
    let mut field: Option<Field> = None;
    let mut values = Vec::with_capacity(originals.len());
    let mut differs = false;
    for (o, now) in originals.iter().zip(written) {
        let found = o.and_then(|o| o.fields.iter().find(|(f, _)| f.name.eq_ignore_ascii_case(name)));
        let v = found.map(|(_, v)| v.trim().to_string()).unwrap_or_default();
        if let Some((f, _)) = found {
            match &mut field {
                None => field = Some(f.clone()),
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
        if !v.is_empty() {
            let same = if numeric {
                matches!((v.parse::<f64>(), now.trim().parse::<f64>()), (Ok(a), Ok(b)) if (a - b).abs() < 0.0005)
            } else {
                v == now.trim()
            };
            differs |= !same;
        }
        values.push(v);
    }
    let mut f = field.filter(|_| differs)?;
    f.name = asal.to_string();
    if f.len == 0 {
        f.len = 1;
    }
    Some((f, values))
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
    // A selection that has a parcel but not its holes: take the holes too,
    // or LUAS would be written without them.
    let mut added_holes = 0usize;
    if from_selection {
        let wanted: Vec<&str> = outs
            .iter()
            .filter_map(|o| o.original.as_ref().map(|x| x.feature.as_str()))
            .collect();
        if !wanted.is_empty() {
            let have: Vec<Handle> = parcels.iter().map(|p| p.handle).collect();
            let mut layers: Vec<String> = parcels.iter().map(|p| p.entity.common().layer.clone()).collect();
            layers.sort();
            layers.dedup();
            for l in &layers {
                let more: Vec<Handle> = doc::handles_on_layer(host, l, &[ReaderEntityKind::Polyline])
                    .into_iter()
                    .filter(|h| !have.contains(h))
                    .collect();
                for (handle, e) in doc::fetch(host, &more) {
                    let Some(o) = original_of(host, handle) else { continue };
                    if o.role != "HOLE" || !wanted.contains(&o.feature.as_str()) {
                        continue;
                    }
                    let Some(r) = doc::ring_of(&e).filter(|r| r.closed) else {
                        continue;
                    };
                    let ring = r.simplified(ctx.settings.eps);
                    let pts = chords(&ring);
                    if ring.vertices.len() >= 3 && pts.len() >= 3 && ring.area() > 0.0 {
                        holes.push((ring, pts, o.feature));
                        added_holes += 1;
                    }
                }
            }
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
    let area_text: Vec<String> = areas.iter().map(|&a| shp::format_number(a, 3)).collect();
    let perimeter_text: Vec<String> = perimeters.iter().map(|&a| shp::format_number(a, 3)).collect();
    let kept: Vec<(Field, Vec<String>)> = [
        (PARCEL_KEPT[0], &nibs, false),
        (PARCEL_KEPT[1], &area_text, true),
        (PARCEL_KEPT[2], &perimeter_text, true),
    ]
    .into_iter()
    .filter_map(|((name, asal), now, numeric)| kept_column(name, asal, &originals, now, numeric))
    .collect();
    fields.extend(kept.iter().map(|(f, _)| f.clone()));
    fields.extend(extra.iter().cloned());
    let features: Vec<Feature> = outs
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let hole_pts: Vec<Vec<Pt>> = o.holes.iter().map(|(_, h)| h.clone()).collect();
            let mut values = vec![nibs[i].clone(), area_text[i].clone(), perimeter_text[i].clone()];
            values.extend(kept.iter().map(|(_, v)| v[i].clone()));
            values.extend(original_values(o.original.as_ref(), &extra));
            Feature {
                geometry: Geometry::Parts(shp::orient_polygon(&o.pts, &hole_pts)),
                values,
            }
        })
        .collect();
    let mut notes = Vec::new();
    if !kept.is_empty() {
        notes.push(format!(
            "{}: the values the imported file had, where the drawing now gives others.",
            kept.iter().map(|(f, _)| f.name.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if added_holes > 0 {
        notes.push(format!(
            "Took {added_holes} hole(s) of the selected parcels along, though they were not selected."
        ));
    }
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
    let text_of = |v: &[f64]| v.iter().map(|&a| shp::format_number(a, 3)).collect::<Vec<_>>();
    let (xt, yt, zt) = (text_of(&xs), text_of(&ys), text_of(&zs));
    let kept: Vec<(Field, Vec<String>)> = [
        (POINT_KEPT[0], &name_vals, false),
        (POINT_KEPT[1], &xt, true),
        (POINT_KEPT[2], &yt, true),
        (POINT_KEPT[3], &zt, true),
    ]
    .into_iter()
    .filter_map(|((name, asal), now, numeric)| kept_column(name, asal, &refs, now, numeric))
    .collect();
    fields.extend(kept.iter().map(|(f, _)| f.clone()));
    fields.extend(extra.iter().cloned());
    let features = pts
        .iter()
        .enumerate()
        .map(|(i, (_, p))| {
            let mut values = vec![name_vals[i].clone(), xt[i].clone(), yt[i].clone(), zt[i].clone()];
            values.extend(kept.iter().map(|(_, v)| v[i].clone()));
            values.extend(original_values(refs[i], &extra));
            Feature {
                geometry: Geometry::Points(vec![*p]),
                values,
            }
        })
        .collect::<Vec<_>>();
    let unnamed = name_vals.iter().filter(|n| n.is_empty()).count();
    let mut notes = Vec::new();
    if !kept.is_empty() {
        notes.push(format!(
            "{}: the values the imported file had, where the drawing now gives others.",
            kept.iter().map(|(f, _)| f.name.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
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
    fn export_options_before_or_after_the_name() {
        let ok = |a: &str| out_args(a).unwrap();
        assert_eq!(ok("out.shp"), (false, false, "out.shp".into()));
        assert_eq!(ok("TITIK out.shp"), (true, false, "out.shp".into()));
        assert_eq!(ok("out.shp TITIK"), (true, false, "out.shp".into()));
        assert_eq!(ok("REPLACE my file.shp titik"), (true, true, "my file.shp".into()));
        assert_eq!(
            ok("\"C:\\data\\a b.shp\" REPLACE"),
            (false, true, "C:\\data\\a b.shp".into())
        );
        assert_eq!(ok("TITIK"), (true, false, String::new()));
        assert_eq!(ok("TITIK REPLACE"), (true, true, String::new()));
        assert!(out_args("\"a.shp\" NOW").is_err());
        assert!(out_args("\"a.shp").is_err());
    }

    #[test]
    fn file_values_that_differ_get_their_own_column() {
        let o = |v: &str| Original {
            feature: "a#1".into(),
            role: "OUTER".into(),
            fields: vec![(Field::number("LUAS", 16, 3), v.into())],
        };
        let (a, b) = (o("400.000"), o("999.5"));
        // The same values (to half a millimetre): no column.
        assert!(kept_column(
            "LUAS",
            "LUAS_ASAL",
            &[Some(&a), None],
            &["400.0002".into(), "1.000".into()],
            true
        )
        .is_none());
        let (f, v) = kept_column(
            "LUAS",
            "LUAS_ASAL",
            &[Some(&a), Some(&b)],
            &["400.000".into(), "990.000".into()],
            true,
        )
        .unwrap();
        assert_eq!(f, Field::number("LUAS_ASAL", 16, 3));
        assert_eq!(v, ["400.000", "999.5"]);
    }

    #[test]
    fn layer_names_for_lines() {
        assert_eq!(layer_name_for("jalan desa"), "SHP_JALAN DESA");
        assert_eq!(layer_name_for("a/b:c"), "SHP_A_B_C");
    }
}
