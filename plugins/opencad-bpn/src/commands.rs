//! The BPN* commands.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::doc::{self, handle_id, Parcel};
use crate::interactive::{self, AskText, CoordLabel, CoordTable, Method, Style, Survey};
use crate::settings::{Settings, KEYS};
use bpn_core::annotate;
use bpn_core::csv::{self, Order};
use bpn_core::geom::{interior_point, point_in_polygon, Pt};
use bpn_core::geotiff::{self, CrsMatch};
use bpn_core::layers::{LayerRole, LayerStandard};
use bpn_core::nib::{self, NibScheme};
use bpn_core::survey;
use bpn_core::tm3::{format_dms, rezone, Tm3Zone};
use bpn_core::topology::{self, CheckConfig, IssueKind, LabelInput, ParcelInput};
use ocs_plugin_api::host::{EntityType, GeoLocation, Handle, HostApi, HostSettingValue, ReaderEntityKind};

/// Chord tolerance used when arcs are straightened for point tests.
const SAGITTA: f64 = 0.005;

/// Every command, with its one-line help. The first word is the verb.
pub const HELP: &[(&str, &str)] = &[
    ("BPNHELP", "this list"),
    ("BPNCLASSIC [BLACK]", "classic AutoCAD look: menu bar and toolbars, dark model space, full crosshair, survey units"),
    ("BPNZONE [zone|LIST]", "set the drawing's TM-3 zone (e.g. 48.2) and its geolocation"),
    ("BPNSET [key value]", "show or change settings (text height, decimals, NIB prefix, tolerances)"),
    ("BPNLAYERS [file.csv]", "create the BPN layers; a CSV of role,name,color,linetype,description overrides them"),
    ("BPNIMPORT [order] file", "import survey points from CSV/TXT (orders: AUTO PENZD PNEZD ENZ NEZ)"),
    ("BPNBASEMAP file", "attach a GeoTIFF (or ECW/JP2 via your own GDAL) and check its zone"),
    ("BPNGEO lat lon [name]", "place a point from latitude/longitude (decimal or DMS, S/W negative)"),
    ("BPNLABEL", "click points to label their X/Y (and lat/long with LABEL_LATLON ON)"),
    ("BPNREZONE zone", "convert selected entities from that zone into the drawing's zone; nothing selected converts the whole drawing to it"),
    ("BPNPOLAR", "plot points from a station: angle and distance"),
    ("BPNORTHO", "plot points from a baseline: chainage and offset"),
    ("BPNTRI", "plot points from two known points and two distances"),
    ("BPNCHECK", "topology check: closure, overlaps, gaps/slivers, self-crossings, NIB labels"),
    ("BPNCLEAN", "close nearly closed parcels, drop duplicate vertices, empty texts and duplicate parcels"),
    ("BPNCLEARERR", "remove the BPNCHECK markers"),
    ("BPNCENTROID", "put one centroid point inside each parcel"),
    ("BPNNIB [prefix [width]]", "number the parcels that have no NIB yet, and report duplicate NIBs"),
    ("BPNAREA", "list area and perimeter of each parcel"),
    ("BPNLUAS", "write the area label inside each parcel"),
    ("BPNDIM", "write side lengths along each parcel boundary"),
    ("BPNNOTITIK", "number the corners clockwise and mark them"),
    ("BPNTABEL", "place the coordinate table of the selected parcel"),
];

pub fn verbs() -> impl Iterator<Item = &'static str> {
    HELP.iter().map(|(v, _)| v.split_whitespace().next().unwrap_or(v))
}

/// Split `VERB rest` into the upper-case verb and the untouched rest.
pub fn split_command(cmd: &str) -> (String, &str) {
    let t = cmd.trim();
    match t.split_once(char::is_whitespace) {
        Some((v, rest)) => (v.to_ascii_uppercase(), rest.trim()),
        None => (t.to_ascii_uppercase(), ""),
    }
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches('"').trim_matches('\'').to_string()
}

struct Ctx {
    settings: Settings,
    layers: LayerStandard,
}

impl Ctx {
    fn load(host: &dyn HostApi) -> Ctx {
        let settings = Settings::load(host);
        let layers = settings.layers();
        Ctx { settings, layers }
    }
    fn h(&self) -> f64 {
        self.settings.text_height
    }
    fn style(&self) -> Style {
        Style {
            height: self.settings.text_height,
            decimals: self.settings.decimals,
            comma: self.settings.decimal_comma,
        }
    }
    fn layer(&self, role: LayerRole) -> String {
        self.layers.name(role).to_string()
    }
    fn fmt(&self, v: f64) -> String {
        annotate::format_metres(v, self.settings.decimals, self.settings.decimal_comma)
    }
}

/// Run one command line. Returns `false` when the verb is not ours.
pub fn run(host: &mut dyn HostApi, cmd: &str) -> bool {
    let (verb, args) = split_command(cmd);
    if !verb.starts_with("BPN") {
        return false;
    }
    let mut ctx = Ctx::load(host);
    match verb.as_str() {
        "BPNHELP" => help(host),
        "BPNCLASSIC" => classic(host, args),
        "BPNZONE" => zone(host, &mut ctx, args),
        "BPNSET" => set(host, &mut ctx, args),
        "BPNLAYERS" => layers(host, &mut ctx, args),
        "BPNIMPORT" => import(host, &ctx, args),
        "BPNBASEMAP" => basemap(host, &ctx, args),
        "BPNGEO" => geo(host, &mut ctx, args),
        "BPNLABEL" => label(host, &ctx),
        "BPNREZONE" => rezone_cmd(host, &mut ctx, args),
        "BPNPOLAR" => survey_cmd(host, &ctx, Method::Polar),
        "BPNORTHO" => survey_cmd(host, &ctx, Method::Ortho),
        "BPNTRI" => survey_cmd(host, &ctx, Method::Tri),
        "BPNCHECK" => check(host, &ctx),
        "BPNCLEAN" => clean(host, &ctx),
        "BPNCLEARERR" => clear_errors(host, &ctx),
        "BPNCENTROID" => centroid(host, &ctx),
        "BPNNIB" => nib_cmd(host, &mut ctx, args),
        "BPNAREA" => area(host, &ctx),
        "BPNLUAS" => luas(host, &ctx),
        "BPNDIM" => dim(host, &ctx),
        "BPNNOTITIK" => notitik(host, &ctx),
        "BPNTABEL" => tabel(host, &ctx),
        _ => host.push_error(&format!("{verb}: unknown BPN command. Type BPNHELP for the list.")),
    }
    true
}

fn help(host: &mut dyn HostApi) {
    host.push_output("BPN land-parcel tools (OpenCADStudio-BPN):");
    for (v, d) in HELP {
        host.push_output(&format!("  {v:<24} {d}"));
    }
}

fn save(host: &mut dyn HostApi, s: &Settings) {
    if let Err(e) = s.save(host) {
        host.push_error(&format!("Could not store the BPN settings in the drawing: {e}"));
    }
}

fn require_zone(host: &mut dyn HostApi, ctx: &Ctx, verb: &str) -> Option<Tm3Zone> {
    if ctx.settings.zone.is_none() {
        host.push_error(&format!("{verb}: set the drawing's TM-3 zone first, e.g. BPNZONE 48.2"));
    }
    ctx.settings.zone
}

// ── Look and setup ──────────────────────────────────────────────────────

/// Host settings that make up the classic look. Each one is an ordinary
/// command line, so the user can undo any of them the usual way.
pub const CLASSIC_PROFILE: &[&str] = &[
    "WSCURRENT CLASSIC",
    "SETVAR MENUBAR 1",
    "SETVAR STATUSBAR 1",
    "SETVAR COLORTHEME 0",
    "SETVAR CURSORSIZE 100",
    "SETVAR DYNMODE 0",
    "SETVAR GRIDMODE 0",
    "SETVAR OSMODE 175",
    "SETVAR LUNITS 2",
    "SETVAR LUPREC 3",
    "SETVAR AUNITS 1",
    "SETVAR AUPREC 4",
    "SETVAR INSUNITS 6",
    "SETVAR PDMODE 34",
];

fn classic(host: &mut dyn HostApi, args: &str) {
    let background = if args.trim().eq_ignore_ascii_case("BLACK") {
        "BACKGROUND BLACK"
    } else {
        "BACKGROUND CLASSIC"
    };
    let mut failed = Vec::new();
    for line in std::iter::once(background).chain(CLASSIC_PROFILE.iter().copied()) {
        if !host.execute_command(line) {
            failed.push(line);
        }
    }
    host.push_output("Classic look on: menu bar and toolbars, dark model space, full-screen crosshair,");
    host.push_output("  object snaps END MID CEN NODE INT PERP, decimal metres to 3 places, angles in d°m's\".");
    host.push_output(
        "  WSCURRENT RIBBON brings the ribbon (and its BPN tab) back; BPNCLASSIC BLACK uses a black background.",
    );
    if !failed.is_empty() {
        host.push_error(&format!("This OpenCADStudio build did not take: {}", failed.join(", ")));
    }
}

fn zone(host: &mut dyn HostApi, ctx: &mut Ctx, args: &str) {
    if args.is_empty() {
        let current = ctx.settings.zone.map(|z| format!(" <{z}>")).unwrap_or_default();
        host.start_interactive(Box::new(AskText {
            prompt: format!("BPNZONE  TM-3 zone (46.2 … 54.1, LIST to show them){current}:"),
            verb: "BPNZONE",
            quote: false,
        }));
        return;
    }
    if args.eq_ignore_ascii_case("LIST") {
        host.push_output("TM-3 zones (DGN-95/WGS84, k0 0.9999, FE 200000, FN 1500000):");
        let all: Vec<String> = Tm3Zone::all()
            .map(|z| format!("{z} CM {}°E EPSG:{}", z.central_meridian(), z.epsg()))
            .collect();
        for chunk in all.chunks(3) {
            host.push_output(&format!("  {}", chunk.join("   ")));
        }
        return;
    }
    match ctx.settings.set("ZONE", args) {
        Ok(msg) => {
            save(host, &ctx.settings);
            apply_geolocation(host, ctx.settings.zone.unwrap());
            host.push_output(&format!(
                "{msg}, central meridian {}°E. Drawing units: metres.",
                ctx.settings.zone.unwrap().central_meridian()
            ));
        }
        Err(e) => host.push_error(&format!("BPNZONE: {e}")),
    }
}

fn apply_geolocation(host: &mut dyn HostApi, z: Tm3Zone) {
    let loc = GeoLocation {
        coordinate_system: format!("EPSG:{}", z.epsg()),
        design_point: [0.0, 0.0, 0.0],
        reference_point: [0.0, 0.0, 0.0],
        north_direction: [0.0, 1.0],
    };
    if let Err(e) = host.set_geo_location(&loc) {
        host.push_info(&format!("(Geolocation not stored in the drawing: {e})"));
    }
    let _ = host.set_system_variable("INSUNITS", HostSettingValue::Number(6.0));
}

fn set(host: &mut dyn HostApi, ctx: &mut Ctx, args: &str) {
    let mut it = args.splitn(2, char::is_whitespace);
    let key = it.next().unwrap_or("").trim();
    let value = it.next().unwrap_or("").trim();
    if key.is_empty() {
        host.push_output("BPN settings in this drawing:");
        for l in ctx.settings.describe() {
            host.push_output(&format!("  {l}"));
        }
        host.push_output("Change one with BPNSET KEY VALUE. Keys:");
        for (k, d) in KEYS {
            host.push_output(&format!("  {k:<14} {d}"));
        }
        return;
    }
    if value.is_empty() {
        host.push_error(&format!("BPNSET {key}: give a value too, e.g. BPNSET TEXT_HEIGHT 0.8"));
        return;
    }
    match ctx.settings.set(key, value) {
        Ok(msg) => {
            save(host, &ctx.settings);
            if key.eq_ignore_ascii_case("ZONE") {
                apply_geolocation(host, ctx.settings.zone.unwrap());
            }
            host.push_output(&msg);
        }
        Err(e) => host.push_error(&format!("BPNSET: {e}")),
    }
}

fn layers(host: &mut dyn HostApi, ctx: &mut Ctx, args: &str) {
    if !args.is_empty() {
        let path = unquote(args);
        let text = match std::fs::read(&path) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => {
                host.push_error(&format!("BPNLAYERS: cannot read {path}: {e}"));
                return;
            }
        };
        let mut test = LayerStandard::default();
        for w in test.apply_csv(&text) {
            host.push_info(&format!("BPNLAYERS: {w} (skipped)"));
        }
        ctx.settings.layer_overrides = text
            .lines()
            .map(|l| l.trim().trim_start_matches('\u{feff}').to_string())
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.to_ascii_lowercase().starts_with("role"))
            .collect();
        save(host, &ctx.settings);
        ctx.layers = ctx.settings.layers();
    }
    let added = doc::ensure_layers(host, &ctx.layers);
    host.push_output(&format!("BPN layers ({added} new):"));
    for l in &ctx.layers.layers {
        host.push_output(&format!(
            "  {:<22} colour {:<3} {}{}",
            l.name,
            l.color,
            l.description,
            if l.plottable { "" } else { " (not plotted)" }
        ));
    }
}

// ── Data in ─────────────────────────────────────────────────────────────

fn import(host: &mut dyn HostApi, ctx: &Ctx, args: &str) {
    if args.is_empty() {
        host.start_interactive(Box::new(AskText {
            prompt: "BPNIMPORT  Point file (CSV/TXT) path, optionally preceded by the column order (PENZD, PNEZD, ENZ, NEZ):".into(),
            verb: "BPNIMPORT",
            quote: false,
        }));
        return;
    }
    let (order, path) = match args.split_once(char::is_whitespace) {
        Some((first, rest)) if Order::parse(first).is_some() => (Order::parse(first).unwrap(), unquote(rest)),
        _ => (Order::Auto, unquote(args)),
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            host.push_error(&format!("BPNIMPORT: cannot read {path}: {e}"));
            return;
        }
    };
    let t0 = Instant::now();
    let res = csv::parse(&String::from_utf8_lossy(&bytes), order);
    if res.points.is_empty() {
        host.push_error("BPNIMPORT: no points found. Check the column order (BPNIMPORT PNEZD file, for example).");
        for e in res.errors.iter().take(5) {
            host.push_info(&format!("  line {}: {}", e.line, e.message));
        }
        return;
    }
    let h = ctx.h();
    let (pl, nl) = (ctx.layer(LayerRole::SurveyPoint), ctx.layer(LayerRole::SurveyLabel));
    doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyPoint);
    doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyLabel);
    let mut ents = Vec::with_capacity(res.points.len() * 2);
    let mut looks_geographic = 0usize;
    let mut outside_tm3 = 0usize;
    for p in &res.points {
        let at = Pt::new(p.e, p.n);
        ents.push(doc::point(&pl, at, p.z.unwrap_or(0.0)));
        if !p.name.is_empty() {
            ents.push(doc::text_left(&nl, Pt::new(at.x + 0.5 * h, at.y + 0.5 * h), h, &p.name));
        }
        if p.e.abs() <= 180.0 && p.n.abs() <= 90.0 {
            looks_geographic += 1;
        } else if !(0.0..=500_000.0).contains(&p.e) || !(0.0..=2_600_000.0).contains(&p.n) {
            outside_tm3 += 1;
        }
    }
    host.begin_undo_group("BPNIMPORT");
    let added = host.add_entities(ents);
    host.end_undo_group();
    host.push_output(&format!(
        "BPNIMPORT: {} point(s) from {} in {:.0} ms{}.",
        res.points.len(),
        Path::new(&path)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or(path.clone()),
        t0.elapsed().as_secs_f64() * 1000.0,
        if res.skipped_header { ", header skipped" } else { "" }
    ));
    if added.len() < res.points.len() {
        host.push_error("Some entities were refused by the drawing (locked layer?).");
    }
    for e in res.errors.iter().take(10) {
        host.push_info(&format!("  line {} skipped: {}", e.line, e.message));
    }
    if res.errors.len() > 10 {
        host.push_info(&format!("  … and {} more skipped lines", res.errors.len() - 10));
    }
    if looks_geographic > 0 {
        host.push_error(&format!(
            "{looks_geographic} point(s) look like latitude/longitude, not TM-3 metres. Use BPNGEO for those, or convert them first."
        ));
    }
    if outside_tm3 > 0 {
        host.push_info(&format!("{outside_tm3} point(s) fall outside the usual TM-3 range (E 0–500000, N 0–2600000). Check the column order."));
    }
    let _ = host.execute_command("ZOOM E");
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for n in names {
            let c = dir.join(n);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

/// Convert ECW / JPEG2000 / MrSID to a tiled GeoTIFF with the user's own
/// GDAL. Nothing proprietary ships with the plugin.
fn convert_with_gdal(host: &mut dyn HostApi, src: &Path) -> Option<PathBuf> {
    let Some(gdal) = find_on_path(&["gdal_translate", "gdal_translate.exe"]) else {
        host.push_error(
            "BPNBASEMAP: OpenCADStudio cannot read ECW/JP2/SID directly, and no gdal_translate was found on PATH.",
        );
        host.push_output(
            "  Option 1: install GDAL with its ECW driver (for example QGIS or OSGeo4W) and run BPNBASEMAP again;",
        );
        host.push_output("            the plugin converts the file to GeoTIFF next to the original.");
        host.push_output(&format!(
            "  Option 2: convert it yourself:  gdal_translate -of GTiff -co TILED=YES -co COMPRESS=DEFLATE \"{}\" out.tif",
            src.display()
        ));
        host.push_output("            (or Export → Raster in QGIS / Global Mapper), then BPNBASEMAP out.tif.");
        return None;
    };
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "basemap".into());
    let out = src.with_file_name(format!("{stem}_bpn.tif"));
    if out.is_file() {
        host.push_info(&format!(
            "BPNBASEMAP: using the GeoTIFF converted earlier, {}",
            out.display()
        ));
        return Some(out);
    }
    host.push_info(&format!("BPNBASEMAP: converting with {} …", gdal.display()));
    let t0 = Instant::now();
    let result = std::process::Command::new(&gdal)
        .args([
            "-of",
            "GTiff",
            "-co",
            "TILED=YES",
            "-co",
            "COMPRESS=DEFLATE",
            "-co",
            "BIGTIFF=IF_SAFER",
        ])
        .arg(src)
        .arg(&out)
        .output();
    match result {
        Ok(o) if o.status.success() && out.is_file() => {
            host.push_info(&format!(
                "  done in {:.1} s → {}",
                t0.elapsed().as_secs_f64(),
                out.display()
            ));
            Some(out)
        }
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            let tail: Vec<&str> = err.lines().rev().take(3).collect();
            host.push_error(&format!(
                "BPNBASEMAP: gdal_translate failed: {}",
                tail.into_iter().rev().collect::<Vec<_>>().join(" / ")
            ));
            if err.contains("not recognized") || err.contains("not supported") {
                host.push_output("  Your GDAL has no ECW driver. QGIS/OSGeo4W builds usually include it.");
            }
            None
        }
        Err(e) => {
            host.push_error(&format!("BPNBASEMAP: could not run gdal_translate: {e}"));
            None
        }
    }
}

fn world_file_for(img: &Path) -> Option<PathBuf> {
    let ext = img.extension()?.to_string_lossy().to_ascii_lowercase();
    let short: String = match ext.as_str() {
        "tif" | "tiff" => "tfw".into(),
        "jpg" | "jpeg" => "jgw".into(),
        "png" => "pgw".into(),
        "bmp" => "bpw".into(),
        _ => format!("{}w", &ext[..1]),
    };
    [short.as_str(), "wld"]
        .iter()
        .map(|e| img.with_extension(e))
        .find(|p| p.is_file())
}

fn basemap(host: &mut dyn HostApi, ctx: &Ctx, args: &str) {
    if args.is_empty() {
        host.start_interactive(Box::new(AskText {
            prompt: "BPNBASEMAP  Image path (GeoTIFF, ECW, JP2, or JPG/PNG with a world file):".into(),
            verb: "BPNBASEMAP",
            quote: true,
        }));
        return;
    }
    let mut path = PathBuf::from(unquote(args));
    if !path.is_file() {
        host.push_error(&format!("BPNBASEMAP: {} not found", path.display()));
        return;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "ecw" | "jp2" | "j2k" | "sid") {
        match convert_with_gdal(host, &path) {
            Some(p) => path = p,
            None => return,
        }
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut epsg = None;
    if matches!(ext.as_str(), "tif" | "tiff") {
        match std::fs::File::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|f| geotiff::read(std::io::BufReader::new(f)))
        {
            Ok(info) => {
                epsg = info.epsg();
                if let (Some(w), Some(hh)) = (info.width, info.height) {
                    let px = info
                        .pixel_scale
                        .map(|(sx, _)| format!(", {sx} m/pixel"))
                        .unwrap_or_default();
                    host.push_info(&format!("BPNBASEMAP: {w} × {hh} pixels{px}"));
                }
                if info.tiepoint.is_none() && !info.has_transformation && world_file_for(&path).is_none() {
                    host.push_error("BPNBASEMAP: the image has no georeference (no GeoTIFF tags, no world file). It will be placed by hand.");
                }
            }
            Err(e) => host.push_info(&format!(
                "BPNBASEMAP: could not read the GeoTIFF tags ({e}); attaching anyway."
            )),
        }
    } else if world_file_for(&path).is_none() {
        host.push_error("BPNBASEMAP: no world file next to the image, so it will be placed by hand.");
    }
    match ctx.settings.zone {
        Some(z) => match geotiff::compare(epsg, z) {
            CrsMatch::Same => host.push_info(&format!(
                "BPNBASEMAP: the image is in TM-3 {z} (EPSG:{}), the same as the drawing.",
                z.epsg()
            )),
            CrsMatch::OtherTm3Zone(other) => {
                host.push_error(&format!(
                    "BPNBASEMAP: the image is in TM-3 {other}, but the drawing is in {z}. It will not line up."
                ));
                host.push_output(&format!(
                    "  Reproject it first:  gdalwarp -t_srs EPSG:{} -r bilinear -co TILED=YES \"{}\" out_{}.tif",
                    z.epsg(),
                    path.display(),
                    z.epsg()
                ));
            }
            CrsMatch::Other(code) => {
                host.push_error(&format!(
                    "BPNBASEMAP: the image is in EPSG:{code}, not the drawing's TM-3 {z} (EPSG:{}).",
                    z.epsg()
                ));
                host.push_output(&format!(
                    "  Reproject it first:  gdalwarp -t_srs EPSG:{} -r bilinear -co TILED=YES \"{}\" out.tif",
                    z.epsg(),
                    path.display()
                ));
            }
            CrsMatch::Unknown => host.push_info(
                "BPNBASEMAP: the image does not say its coordinate system; it is assumed to match the drawing.",
            ),
        },
        None => {
            if let Some(z) = epsg.and_then(|c| Tm3Zone::from_epsg(c as u32)) {
                host.push_info(&format!(
                    "BPNBASEMAP: the image is in TM-3 {z}. Type BPNZONE {z} to use that zone for this drawing."
                ));
            } else {
                host.push_info("BPNBASEMAP: the drawing has no zone yet (BPNZONE), so the image's coordinate system was not checked.");
            }
        }
    }
    doc::ensure_layer(host, &ctx.layers, LayerRole::Basemap);
    let layer = ctx.layer(LayerRole::Basemap);
    let previous = host.system_variable("CLAYER");
    let switched = host
        .set_system_variable("CLAYER", HostSettingValue::Text(layer.clone()))
        .is_ok();
    if host.execute_command(&format!("IMAGEATTACH \"{}\"", path.display())) {
        if switched {
            let back = match previous {
                Some(HostSettingValue::Text(t)) => format!(" (it was {t})"),
                _ => String::new(),
            };
            host.push_output(&format!("Press Enter for <Georeferenced> placement. The current layer is now {layer}{back}; switch back before drawing."));
        } else {
            host.push_output("Press Enter for <Georeferenced> placement.");
        }
    } else {
        host.push_error(&format!("BPNBASEMAP: IMAGEATTACH refused {}", path.display()));
    }
}

/// A latitude or longitude, with an optional N/S/E/W letter (S and W are
/// negative).
pub fn parse_latlon(token: &str) -> Option<f64> {
    let t = token.trim();
    let (body, sign) = match t.chars().last()? {
        'N' | 'E' => (&t[..t.len() - 1], 1.0),
        'S' | 'W' if t.len() > 1 && !t[..t.len() - 1].ends_with(|c: char| c.is_ascii_alphabetic()) => {
            (&t[..t.len() - 1], -1.0)
        }
        _ => (t, 1.0),
    };
    survey::parse_angle(body).map(|v| v * sign)
}

fn geo(host: &mut dyn HostApi, ctx: &mut Ctx, args: &str) {
    if args.is_empty() {
        host.start_interactive(Box::new(AskText {
            prompt: "BPNGEO  Latitude Longitude [Name], e.g. -6.175392 106.827153 or 6°10'31.4\"S 106°49'37.8\"E:"
                .into(),
            verb: "BPNGEO",
            quote: false,
        }));
        return;
    }
    let f: Vec<&str> = args.split_whitespace().collect();
    let (Some(lat), Some(lon)) = (
        f.first().and_then(|s| parse_latlon(s)),
        f.get(1).and_then(|s| parse_latlon(s)),
    ) else {
        host.push_error("BPNGEO: type latitude then longitude, e.g. BPNGEO -6.175392 106.827153");
        return;
    };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        host.push_error("BPNGEO: latitude must be within ±90 and longitude within ±180 (latitude comes first).");
        return;
    }
    let z = match ctx.settings.zone {
        Some(z) => z,
        None => match Tm3Zone::from_longitude(lon) {
            Some(z) => {
                ctx.settings.zone = Some(z);
                save(host, &ctx.settings);
                apply_geolocation(host, z);
                host.push_info(&format!(
                    "BPNGEO: the drawing had no zone; set it to TM-3 {z} from this longitude."
                ));
                z
            }
            None => {
                host.push_error("BPNGEO: that longitude is outside the Indonesian TM-3 zones (93°E – 141°E).");
                return;
            }
        },
    };
    if (lon - z.central_meridian()).abs() > 1.5 + 1e-9 {
        let natural = Tm3Zone::from_longitude(lon)
            .map(|n| format!(" (its own zone is {n})"))
            .unwrap_or_default();
        host.push_info(&format!(
            "BPNGEO: {lon:.4}°E is outside zone {z}{natural}; the point is placed anyway, with more distortion."
        ));
    }
    let p = z.projection().forward_full(lat, lon);
    let at = Pt::new(p.easting, p.northing);
    let name = f.get(2).map(|s| s.to_string()).unwrap_or_else(|| "GEO".into());
    let h = ctx.h();
    doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyPoint);
    doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyLabel);
    host.begin_undo_group("BPNGEO");
    host.add_entities(vec![
        doc::point(&ctx.layer(LayerRole::SurveyPoint), at, 0.0),
        doc::text_left(
            &ctx.layer(LayerRole::SurveyLabel),
            Pt::new(at.x + 0.5 * h, at.y + 0.5 * h),
            h,
            &name,
        ),
    ]);
    host.end_undo_group();
    host.push_output(&format!(
        "{name}: {} {} → X {:.3}  Y {:.3} (TM-3 {z}; scale {:.7}, convergence {})",
        format_dms(lat, 'N', 'S', 3),
        format_dms(lon, 'E', 'W', 3),
        p.easting,
        p.northing,
        p.scale,
        format_dms(p.convergence_deg, '+', '-', 1)
    ));
}

fn label(host: &mut dyn HostApi, ctx: &Ctx) {
    if ctx.settings.label_latlon && ctx.settings.zone.is_none() {
        host.push_info("BPNLABEL: latitude/longitude needs the zone (BPNZONE); labelling X/Y only.");
    }
    doc::ensure_layer(host, &ctx.layers, LayerRole::CoordLabel);
    host.start_interactive(Box::new(CoordLabel {
        layer: ctx.layer(LayerRole::CoordLabel),
        style: ctx.style(),
        zone: ctx.settings.zone,
        latlon: ctx.settings.label_latlon,
    }));
}

fn rezone_cmd(host: &mut dyn HostApi, ctx: &mut Ctx, args: &str) {
    let Some(current) = require_zone(host, ctx, "BPNREZONE") else {
        return;
    };
    let Some(other) = Tm3Zone::parse(args) else {
        host.push_error("BPNREZONE: give a TM-3 zone, e.g. BPNREZONE 49.1");
        return;
    };
    if other == current {
        host.push_info(&format!(
            "BPNREZONE: the drawing is already in {current}; nothing to do."
        ));
        return;
    }
    let sel = host.selection();
    let whole = sel.is_empty();
    let (from, to, handles) = if whole {
        let reader = host.document_reader();
        let mut all = Vec::new();
        reader.for_each_entity(&mut |e| all.push(e.handle));
        drop(reader);
        (current, other, all)
    } else {
        (other, current, sel)
    };
    let t0 = Instant::now();
    let f = move |p: Pt| {
        let (e, n) = rezone(from, to, p.x, p.y);
        Pt::new(e, n)
    };
    let mut moved = 0usize;
    let mut skipped: HashMap<&'static str, usize> = HashMap::new();
    let entities = doc::fetch(host, &handles);
    host.begin_undo_group("BPNREZONE");
    for (_, e) in &entities {
        match doc::map_points(e, &f) {
            Some(n) => {
                if host.update_entity(n) {
                    moved += 1;
                } else {
                    *skipped.entry("refused").or_default() += 1;
                }
            }
            None => *skipped.entry(kind_name(e)).or_default() += 1,
        }
    }
    host.end_undo_group();
    if whole {
        ctx.settings.zone = Some(to);
        save(host, &ctx.settings);
        apply_geolocation(host, to);
        host.push_output(&format!(
            "BPNREZONE: converted the whole drawing from {from} to {to}: {moved} entities in {:.0} ms.",
            t0.elapsed().as_secs_f64() * 1000.0
        ));
    } else {
        host.push_output(&format!(
            "BPNREZONE: {moved} selected entities converted from {from} into the drawing's zone {to}."
        ));
    }
    if !skipped.is_empty() {
        let list: Vec<String> = skipped.iter().map(|(k, n)| format!("{n} {k}")).collect();
        host.push_info(&format!(
            "  not moved: {} (move those by hand, or explode them first)",
            list.join(", ")
        ));
    }
}

fn kind_name(e: &EntityType) -> &'static str {
    match e {
        EntityType::Insert(_) => "block reference(s)",
        EntityType::Hatch(_) => "hatch(es)",
        EntityType::Dimension(_) => "dimension(s)",
        EntityType::Spline(_) => "spline(s)",
        EntityType::Ellipse(_) => "ellipse(s)",
        _ => "other object(s)",
    }
}

fn survey_cmd(host: &mut dyn HostApi, ctx: &Ctx, method: Method) {
    doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyPoint);
    doc::ensure_layer(host, &ctx.layers, LayerRole::SurveyLabel);
    host.start_interactive(Box::new(Survey::new(
        method,
        ctx.layer(LayerRole::SurveyPoint),
        ctx.layer(LayerRole::SurveyLabel),
        ctx.h(),
    )));
}

// ── Topology ────────────────────────────────────────────────────────────

fn no_parcels(host: &mut dyn HostApi, ctx: &Ctx, verb: &str) {
    host.push_error(&format!(
        "{verb}: no parcels. Select parcel polylines, or put closed polylines on layer {} (BPNLAYERS creates it).",
        ctx.layer(LayerRole::Parcel)
    ));
}

fn check(host: &mut dyn HostApi, ctx: &Ctx) {
    let t0 = Instant::now();
    let (parcels, from_sel) = doc::parcels(host, &ctx.layers);
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNCHECK");
    }
    let labels = doc::nib_labels(host, &ctx.layers);
    let read_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let inputs: Vec<ParcelInput> = parcels
        .iter()
        .map(|p| ParcelInput {
            id: handle_id(p.handle),
            ring: p.ring.clone(),
        })
        .collect();
    let lab: Vec<LabelInput> = labels
        .iter()
        .map(|l| LabelInput {
            id: handle_id(l.handle),
            at: l.at,
            text: l.text.clone(),
        })
        .collect();
    let cfg = CheckConfig {
        eps: ctx.settings.eps,
        gap_tolerance: ctx.settings.gap_tol,
        check_labels: !lab.is_empty(),
        ..Default::default()
    };
    let t1 = Instant::now();
    let mut report = topology::check(&inputs, &lab, &cfg);
    let check_ms = t1.elapsed().as_secs_f64() * 1000.0;
    if from_sel {
        // Labels outside a partial selection are not orphans.
        report.issues.retain(|i| i.kind != IssueKind::OrphanLabel);
    }

    // Replace the previous markers.
    let err_layer = ctx.layer(LayerRole::Error);
    let old = doc::handles_on_layer(host, &err_layer, &[]);
    doc::ensure_layer(host, &ctx.layers, LayerRole::Error);
    let h = ctx.h();
    let r = (h * 0.6).max(ctx.settings.gap_tol * 4.0).max(0.25);
    const MAX_MARKERS: usize = 5000;
    let mut markers = Vec::new();
    for i in report.issues.iter().take(MAX_MARKERS) {
        markers.push(doc::circle(&err_layer, i.at, r));
        markers.push(doc::text_left(
            &err_layer,
            Pt::new(i.at.x + r * 1.1, i.at.y + r * 0.2),
            h * 0.8,
            i.kind.name_id(),
        ));
    }
    host.begin_undo_group("BPNCHECK");
    if !old.is_empty() {
        host.remove_entities(old);
    }
    if !markers.is_empty() {
        host.add_entities(markers);
    }
    host.end_undo_group();

    let pairs = report.pairs_checked;
    host.push_output(&format!(
        "BPNCHECK: {} parcel(s), {} NIB label(s), {} neighbour pair(s) — read {:.0} ms, checked {:.0} ms.",
        parcels.len(),
        labels.len(),
        pairs,
        read_ms,
        check_ms
    ));
    if report.is_clean() {
        host.push_output("  Clean: no overlaps, gaps, open or crossing boundaries, and every parcel has one NIB.");
        if lab.is_empty() {
            host.push_info(&format!(
                "  (No texts on layer {}, so NIB labels were not checked.)",
                ctx.layer(LayerRole::Nib)
            ));
        }
        return;
    }
    for (kind, n) in report.tally() {
        host.push_output(&format!(
            "  {:<28} {n}",
            format!("{} / {}", kind.name_id(), kind.name())
        ));
    }
    if report.issues.len() > MAX_MARKERS {
        host.push_info(&format!("  Only the first {MAX_MARKERS} problems are marked."));
    }
    host.push_output(&format!(
        "  Problems are circled on layer {err_layer}. BPNCLEAN fixes the simple ones; BPNCLEARERR removes the circles."
    ));
    // Select the parcels that have problems, so the user can isolate them.
    let mut bad: Vec<Handle> = Vec::new();
    let mut seen = HashSet::new();
    let ids: HashSet<u64> = parcels.iter().map(|p| handle_id(p.handle)).collect();
    for i in &report.issues {
        for id in &i.parcels {
            if ids.contains(id) && seen.insert(*id) {
                bad.push(Handle::from(*id));
            }
        }
    }
    if !bad.is_empty() && host.set_selection(&bad).is_ok() {
        host.push_info(&format!("  {} parcel(s) with problems are selected.", bad.len()));
    }
}

fn clear_errors(host: &mut dyn HostApi, ctx: &Ctx) {
    let old = doc::handles_on_layer(host, &ctx.layer(LayerRole::Error), &[]);
    let n = old.len();
    if n > 0 {
        host.begin_undo_group("BPNCLEARERR");
        host.remove_entities(old);
        host.end_undo_group();
    }
    host.push_output(&format!("BPNCLEARERR: removed {n} marker object(s)."));
}

/// Vertex indices that survive duplicate removal, and the closed flag.
pub fn clean_ring(ring: &bpn_core::geom::Ring, eps: f64, gap_tol: f64) -> (Vec<usize>, bool) {
    let mut keep: Vec<usize> = Vec::with_capacity(ring.vertices.len());
    for (i, v) in ring.vertices.iter().enumerate() {
        match keep.last() {
            Some(&j) if ring.vertices[j].p.dist(v.p) <= eps => {}
            _ => keep.push(i),
        }
    }
    let mut closed = ring.closed;
    if keep.len() >= 3 {
        let first = ring.vertices[keep[0]].p;
        let last = ring.vertices[*keep.last().unwrap()].p;
        let gap = first.dist(last);
        if closed && gap <= eps {
            keep.pop();
        } else if !closed && gap <= gap_tol {
            keep.pop();
            closed = true;
        }
    }
    (keep, closed)
}

/// An order-independent key for a ring, at 1 mm.
fn ring_key(ring: &bpn_core::geom::Ring) -> Vec<(i64, i64, i64)> {
    let q = |v: &bpn_core::geom::Vertex| {
        (
            (v.p.x * 1000.0).round() as i64,
            (v.p.y * 1000.0).round() as i64,
            (v.bulge * 1e6).round() as i64,
        )
    };
    let pts: Vec<(i64, i64, i64)> = ring.vertices.iter().map(q).collect();
    if pts.is_empty() {
        return pts;
    }
    let n = pts.len();
    let start = (0..n).min_by_key(|&i| (pts[i].0, pts[i].1)).unwrap();
    let fwd: Vec<_> = (0..n).map(|k| pts[(start + k) % n]).collect();
    // Reversed travel flips bulge signs and shifts them by one vertex.
    let rev: Vec<_> = (0..n)
        .map(|k| {
            let i = (start + n - k) % n;
            let b = pts[(i + n - 1) % n].2;
            (pts[i].0, pts[i].1, -b)
        })
        .collect();
    fwd.min(rev)
}

fn clean(host: &mut dyn HostApi, ctx: &Ctx) {
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    let (eps, tol) = (ctx.settings.eps, ctx.settings.gap_tol);
    let mut closed_n = 0;
    let mut dup_vertices = 0;
    let mut degenerate = 0;
    let mut updates = Vec::new();
    let mut remove: Vec<Handle> = Vec::new();
    let mut seen: HashSet<Vec<(i64, i64, i64)>> = HashSet::new();
    for p in &parcels {
        let (keep, closed) = clean_ring(&p.ring, eps, tol);
        if keep.len() < 3 {
            degenerate += 1;
        }
        let changed = keep.len() != p.ring.vertices.len() || closed != p.ring.closed;
        let ring_after = bpn_core::geom::Ring {
            vertices: keep.iter().map(|&i| p.ring.vertices[i]).collect(),
            closed,
        };
        if !seen.insert(ring_key(&ring_after)) {
            remove.push(p.handle);
            continue;
        }
        if changed {
            if closed && !p.ring.closed {
                closed_n += 1;
            }
            dup_vertices += p.ring.vertices.len() - keep.len() - usize::from(closed && !p.ring.closed);
            if let Some(e) = doc::rebuild_polyline(&p.entity, &keep, closed) {
                updates.push(e);
            }
        }
    }
    // Empty annotation texts.
    let text_roles = [
        LayerRole::Nib,
        LayerRole::CornerNumber,
        LayerRole::SideLength,
        LayerRole::Area,
        LayerRole::SurveyLabel,
        LayerRole::CoordLabel,
    ];
    let mut empty_texts = 0;
    for role in text_roles {
        let hs = doc::handles_on_layer(
            host,
            &ctx.layer(role),
            &[ReaderEntityKind::Text, ReaderEntityKind::Other],
        );
        for (h, e) in doc::fetch(host, &hs) {
            if let Some((_, t)) = doc::text_of(&e) {
                if nib::strip_mtext_codes(&t).trim().is_empty() {
                    remove.push(h);
                    empty_texts += 1;
                }
            }
        }
    }
    let dup_parcels = remove.len() - empty_texts;
    let n_updates = updates.len();
    if n_updates == 0 && remove.is_empty() {
        host.push_output(&format!(
            "BPNCLEAN: {} parcel(s) checked; nothing to clean.",
            parcels.len()
        ));
    } else {
        host.begin_undo_group("BPNCLEAN");
        let mut refused = 0;
        for e in updates {
            if !host.update_entity(e) {
                refused += 1;
            }
        }
        if !remove.is_empty() {
            host.remove_entities(remove);
        }
        host.end_undo_group();
        host.push_output(&format!(
            "BPNCLEAN: {} parcel(s) checked — closed {closed_n}, removed {dup_vertices} duplicate vertex(es), {dup_parcels} duplicate parcel(s), {empty_texts} empty text(s).",
            parcels.len()
        ));
        if refused > 0 {
            host.push_error(&format!(
                "  {refused} polyline(s) could not be changed (locked layer?)."
            ));
        }
    }
    if degenerate > 0 {
        host.push_info(&format!(
            "  {degenerate} parcel(s) have fewer than 3 distinct corners; check them by hand."
        ));
    }
    host.push_info("  Overlaps, gaps and crossings need a decision; run BPNCHECK to see them.");
}

/// Labels whose position lies inside each parcel (indices into `labels`).
fn labels_inside(parcels: &[Parcel], labels: &[doc::Label]) -> Vec<Vec<usize>> {
    let polys: Vec<Vec<Pt>> = parcels.iter().map(|p| p.ring.densify(SAGITTA)).collect();
    let boxes: Vec<bpn_core::geom::BBox> = polys.iter().map(|p| bpn_core::geom::BBox::of(p)).collect();
    let index = bpn_core::index::GridIndex::new(&boxes);
    let mut out = vec![Vec::new(); parcels.len()];
    for (li, l) in labels.iter().enumerate() {
        for pi in index.query_point(l.at) {
            if point_in_polygon(l.at, &polys[pi]) {
                out[pi].push(li);
            }
        }
    }
    out
}

fn inner_point(p: &Parcel) -> Option<Pt> {
    interior_point(&p.ring.densify(SAGITTA))
}

fn centroid(host: &mut dyn HostApi, ctx: &Ctx) {
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNCENTROID");
    }
    let layer = ctx.layer(LayerRole::Centroid);
    // Existing centroid points inside these parcels are replaced.
    let reader_points: Vec<doc::Label> = {
        let reader = host.document_reader();
        let mut v = Vec::new();
        reader.for_each_entity(&mut |e| {
            if e.kind == ReaderEntityKind::Point && e.layer_name.eq_ignore_ascii_case(&layer) {
                if let Some(p) = e.point {
                    v.push(doc::Label {
                        handle: e.handle,
                        at: Pt::new(p.x, p.y),
                        text: String::new(),
                    });
                }
            }
        });
        v
    };
    let inside = labels_inside(&parcels, &reader_points);
    let old: Vec<Handle> = inside.iter().flatten().map(|&i| reader_points[i].handle).collect();
    let mut ents = Vec::new();
    let mut failed = 0;
    for p in &parcels {
        match inner_point(p) {
            Some(c) => ents.push(doc::point(&layer, c, 0.0)),
            None => failed += 1,
        }
    }
    doc::ensure_layer(host, &ctx.layers, LayerRole::Centroid);
    host.begin_undo_group("BPNCENTROID");
    if !old.is_empty() {
        host.remove_entities(old.clone());
    }
    let n = ents.len();
    host.add_entities(ents);
    host.end_undo_group();
    host.push_output(&format!(
        "BPNCENTROID: {n} centroid(s) on {layer} (replaced {}).",
        old.len()
    ));
    if failed > 0 {
        host.push_info(&format!(
            "  {failed} parcel(s) are too thin or broken to hold one; run BPNCHECK."
        ));
    }
}

fn nib_cmd(host: &mut dyn HostApi, ctx: &mut Ctx, args: &str) {
    let mut f = args.split_whitespace();
    if let Some(prefix) = f.next() {
        if let Err(e) = ctx.settings.set("NIB_PREFIX", prefix) {
            host.push_error(&format!("BPNNIB: {e}"));
            return;
        }
        if let Some(w) = f.next() {
            if let Err(e) = ctx.settings.set("NIB_WIDTH", w) {
                host.push_error(&format!("BPNNIB: {e}"));
                return;
            }
        }
        save(host, &ctx.settings);
    }
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNNIB");
    }
    let labels = doc::nib_labels(host, &ctx.layers);

    // Duplicates across the whole drawing.
    let mut by_nib: HashMap<String, usize> = HashMap::new();
    for l in &labels {
        let n = nib::normalize(&l.text);
        if !n.is_empty() {
            *by_nib.entry(n).or_default() += 1;
        }
    }
    let mut dups: Vec<(&String, &usize)> = by_nib.iter().filter(|(_, c)| **c > 1).collect();
    dups.sort();

    let inside = labels_inside(&parcels, &labels);
    let mut missing: Vec<(usize, Pt)> = Vec::new();
    let mut many = 0;
    for (i, p) in parcels.iter().enumerate() {
        match inside[i].len() {
            0 => {
                if let Some(c) = inner_point(p) {
                    missing.push((i, c));
                }
            }
            1 => {}
            _ => many += 1,
        }
    }
    host.push_output(&format!(
        "BPNNIB: {} parcel(s): {} without a NIB, {} with more than one; {} duplicate NIB value(s).",
        parcels.len(),
        missing.len(),
        many,
        dups.len()
    ));
    for (n, c) in dups.iter().take(20) {
        host.push_output(&format!("  duplicate {n} ×{c}"));
    }
    if missing.is_empty() {
        return;
    }
    if ctx.settings.nib_prefix.is_empty() {
        host.push_error(
            "BPNNIB: set the area code first, e.g. BPNNIB 1005010300 5 (prefix digits, running-number width).",
        );
        return;
    }
    // North to south, then west to east — the usual reading order of a map sheet.
    let band = (ctx.h() * 5.0).max(1.0);
    missing.sort_by(|a, b| {
        let (ra, rb) = ((-a.1.y / band).round(), (-b.1.y / band).round());
        ra.total_cmp(&rb).then(a.1.x.total_cmp(&b.1.x))
    });
    let scheme = NibScheme::new(&ctx.settings.nib_prefix, ctx.settings.nib_width);
    let new = scheme.next_after_max(labels.iter().map(|l| l.text.as_str()), missing.len());
    if new.len() < missing.len() {
        host.push_error("BPNNIB: the running number would overflow; raise NIB_WIDTH.");
        return;
    }
    let layer = ctx.layer(LayerRole::Nib);
    let ents: Vec<EntityType> = missing
        .iter()
        .zip(&new)
        .map(|((_, at), nib)| doc::text_mc(&layer, *at, 0.0, ctx.h() * 1.2, nib))
        .collect();
    doc::ensure_layer(host, &ctx.layers, LayerRole::Nib);
    host.begin_undo_group("BPNNIB");
    host.add_entities(ents);
    host.end_undo_group();
    host.push_output(&format!(
        "  numbered {} parcel(s): {} … {}",
        new.len(),
        new.first().unwrap(),
        new.last().unwrap()
    ));
}

// ── Parcel annotation ───────────────────────────────────────────────────

fn area(host: &mut dyn HostApi, ctx: &Ctx) {
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNAREA");
    }
    let labels = doc::nib_labels(host, &ctx.layers);
    let inside = labels_inside(&parcels, &labels);
    let mut total = 0.0;
    host.push_output(&format!("{:<20} {:>14} {:>12}", "NIB", "Luas (m²)", "Keliling (m)"));
    for (i, p) in parcels.iter().enumerate() {
        let a = p.ring.area();
        total += a;
        if i < 200 {
            let name = match inside[i].as_slice() {
                [one] => nib::strip_mtext_codes(&labels[*one].text).trim().to_string(),
                [] => format!("(no NIB) #{:X}", handle_id(p.handle)),
                _ => format!("(several) #{:X}", handle_id(p.handle)),
            };
            host.push_output(&format!(
                "{name:<20} {:>14} {:>12}",
                ctx.fmt(a),
                ctx.fmt(p.ring.perimeter())
            ));
        }
    }
    if parcels.len() > 200 {
        host.push_output(&format!("… {} more", parcels.len() - 200));
    }
    let open = parcels.iter().filter(|p| !p.ring.closed).count();
    host.push_output(&format!(
        "Total {} parcel(s): {} m² ({} ha)",
        parcels.len(),
        ctx.fmt(total),
        annotate::format_metres(total / 10_000.0, 4, ctx.settings.decimal_comma)
    ));
    if open > 0 {
        host.push_info(&format!(
            "{open} parcel(s) are not closed; their area assumes a closing side (BPNCLEAN closes them)."
        ));
    }
}

fn add_annotations(host: &mut dyn HostApi, ctx: &Ctx, role: LayerRole, label: &str, ents: Vec<EntityType>) -> usize {
    doc::ensure_layer(host, &ctx.layers, role);
    let n = ents.len();
    host.begin_undo_group(label);
    host.add_entities(ents);
    host.end_undo_group();
    n
}

fn luas(host: &mut dyn HostApi, ctx: &Ctx) {
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNLUAS");
    }
    let layer = ctx.layer(LayerRole::Area);
    let ps = parcels
        .iter()
        .filter_map(|p| annotate::area_label(&p.ring, ctx.settings.decimals, ctx.settings.decimal_comma, SAGITTA));
    // Below the NIB, which sits on the same interior point.
    let ents = ps.map(|mut p| {
        p.at.y -= ctx.h() * 1.8;
        doc::text_mc(&layer, p.at, 0.0, ctx.h(), &p.text)
    });
    let n = add_annotations(host, ctx, LayerRole::Area, "BPNLUAS", ents.collect());
    host.push_output(&format!("BPNLUAS: {n} area label(s) on {layer}."));
}

fn dim(host: &mut dyn HostApi, ctx: &Ctx) {
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNDIM");
    }
    let layer = ctx.layer(LayerRole::SideLength);
    let h = ctx.h();
    let ents: Vec<EntityType> = parcels
        .iter()
        .flat_map(|p| annotate::side_labels(&p.ring, h * 0.8, ctx.settings.decimals, ctx.settings.decimal_comma))
        .map(|p| doc::text_mc(&layer, p.at, p.rotation, h, &p.text))
        .collect();
    let n = add_annotations(host, ctx, LayerRole::SideLength, "BPNDIM", ents);
    host.push_output(&format!("BPNDIM: {n} side length(s) on {layer}."));
}

fn notitik(host: &mut dyn HostApi, ctx: &Ctx) {
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNNOTITIK");
    }
    let (nl, ml) = (ctx.layer(LayerRole::CornerNumber), ctx.layer(LayerRole::BoundaryMark));
    let h = ctx.h();
    // Corners already marked (shared by neighbours, or a previous run).
    let mut marked: HashSet<(i64, i64)> = HashSet::new();
    {
        let reader = host.document_reader();
        reader.for_each_entity(&mut |e| {
            if e.kind == ReaderEntityKind::Point && e.layer_name.eq_ignore_ascii_case(&ml) {
                if let Some(p) = e.point {
                    marked.insert(((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64));
                }
            }
        });
    }
    let mut ents = Vec::new();
    let mut marks = 0;
    for p in &parcels {
        ents.extend(interactive::placements_to_text(
            &nl,
            h,
            annotate::corner_labels(&p.ring, 1, h * 1.2),
        ));
        for v in &p.ring.vertices {
            if marked.insert(((v.p.x * 1000.0).round() as i64, (v.p.y * 1000.0).round() as i64)) {
                ents.push(doc::point(&ml, v.p, 0.0));
                marks += 1;
            }
        }
    }
    doc::ensure_layer(host, &ctx.layers, LayerRole::BoundaryMark);
    let n = add_annotations(host, ctx, LayerRole::CornerNumber, "BPNNOTITIK", ents);
    host.push_output(&format!(
        "BPNNOTITIK: {} corner number(s) on {nl} (clockwise from the northernmost corner), {marks} new boundary mark(s) on {ml}.",
        n - marks
    ));
}

fn tabel(host: &mut dyn HostApi, ctx: &Ctx) {
    if host.selection().is_empty() {
        host.push_error("BPNTABEL: select one parcel polyline first.");
        return;
    }
    let (parcels, _) = doc::parcels(host, &ctx.layers);
    let Some(p) = parcels.into_iter().next() else {
        host.push_error("BPNTABEL: the selection holds no polyline.");
        return;
    };
    if host.selection().len() > 1 {
        host.push_info("BPNTABEL: more than one object is selected; using the first parcel.");
    }
    doc::ensure_layer(host, &ctx.layers, LayerRole::CoordTable);
    host.start_interactive(Box::new(CoordTable {
        layer: ctx.layer(LayerRole::CoordTable),
        style: ctx.style(),
        ring: p.ring,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use bpn_core::geom::{Ring, Vertex};

    #[test]
    fn split() {
        assert_eq!(split_command("bpnzone 48.2"), ("BPNZONE".into(), "48.2"));
        assert_eq!(
            split_command("  BPNIMPORT  PENZD  C:\\Data Ukur\\a.csv "),
            ("BPNIMPORT".into(), "PENZD  C:\\Data Ukur\\a.csv")
        );
        assert_eq!(split_command("BPNHELP"), ("BPNHELP".into(), ""));
    }

    #[test]
    fn every_help_verb_is_routed() {
        // The match in `run` must know every verb the help lists.
        let src = include_str!("commands.rs");
        for v in verbs() {
            assert!(src.contains(&format!("\"{v}\" =>")), "{v} is not routed");
        }
    }

    #[test]
    fn latlon_tokens() {
        assert!((parse_latlon("-6.175392").unwrap() + 6.175392).abs() < 1e-12);
        assert!((parse_latlon("6°10'31.4\"S").unwrap() + (6.0 + 10.0 / 60.0 + 31.4 / 3600.0)).abs() < 1e-9);
        assert!((parse_latlon("106°49'37.8\"E").unwrap() - (106.0 + 49.0 / 60.0 + 37.8 / 3600.0)).abs() < 1e-9);
        assert!((parse_latlon("106.5W").unwrap() + 106.5).abs() < 1e-12);
        assert!(parse_latlon("abc").is_none());
    }

    #[test]
    fn clean_closes_and_dedupes() {
        let ring = Ring {
            vertices: vec![
                Vertex::line(0.0, 0.0),
                Vertex::line(10.0, 0.0),
                Vertex::line(10.0, 0.0001),
                Vertex::line(10.0, 10.0),
                Vertex::line(0.0, 10.0),
                Vertex::line(0.0, 0.02),
            ],
            closed: false,
        };
        let (keep, closed) = clean_ring(&ring, 0.0005, 0.05);
        assert!(closed);
        assert_eq!(keep, vec![0, 1, 3, 4]);
        // Far from closing: stays open.
        let open = Ring {
            vertices: ring.vertices[..4].to_vec(),
            closed: false,
        };
        let (keep, closed) = clean_ring(&open, 0.0005, 0.05);
        assert!(!closed);
        assert_eq!(keep, vec![0, 1, 3]);
    }

    #[test]
    fn ring_key_ignores_start_and_direction() {
        let a = Ring::from_points(
            &[
                Pt::new(0.0, 0.0),
                Pt::new(5.0, 0.0),
                Pt::new(5.0, 5.0),
                Pt::new(0.0, 5.0),
            ],
            true,
        );
        let b = Ring::from_points(
            &[
                Pt::new(5.0, 5.0),
                Pt::new(5.0, 0.0),
                Pt::new(0.0, 0.0),
                Pt::new(0.0, 5.0),
            ],
            true,
        );
        let c = Ring::from_points(
            &[
                Pt::new(0.0, 0.0),
                Pt::new(6.0, 0.0),
                Pt::new(5.0, 5.0),
                Pt::new(0.0, 5.0),
            ],
            true,
        );
        assert_eq!(ring_key(&a), ring_key(&b));
        assert_ne!(ring_key(&a), ring_key(&c));
    }

    #[test]
    fn classic_profile_is_plain_commands() {
        for l in CLASSIC_PROFILE {
            assert!(
                l.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == ' '),
                "{l}"
            );
        }
    }
}
