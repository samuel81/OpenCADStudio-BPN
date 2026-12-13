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
pub(crate) const SAGITTA: f64 = 0.005;

/// Every command, with its one-line help. The first word is the verb.
pub const HELP: &[(&str, &str)] = &[
    ("BPNHELP", "this list"),
    ("BPNCLASSIC [BLACK]", "classic AutoCAD look: menu bar and toolbars, dark model space, full crosshair, survey units"),
    ("BPNKEYS [APPLY [ALL]|REMOVE]", "AutoCAD's Ctrl and F keys and command aliases: show which are set, add the missing ones, or take them out again"),
    ("BPNZONE [zone|LIST]", "set the drawing's TM-3 zone (e.g. 48.2) and its geolocation"),
    ("BPNSET [key value]", "show or change settings (text height, decimals, NIB prefix, tolerances)"),
    ("BPNLAYERS [file.csv]", "create the BPN layers; a CSV of role,name,color,linetype,description overrides them"),
    ("BPNIMPORT [order] file", "import survey points from CSV/TXT (orders: AUTO PENZD PNEZD ENZ NEZ)"),
    ("BPNSHPIN file.shp [LAYER name]", "import a shapefile: polygons become parcels with NIB labels, points survey points, lines polylines; its .prj is converted to the drawing's zone"),
    ("BPNSHPOUT [TITIK] [REPLACE] file", "export the parcels (TITIK: survey points) to a shapefile with NIB, LUAS, KELILING and a TM-3 .prj"),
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
    ("BPNKKP [STATUS|NIB nib]", "KKP Web connection point: offline in this build, makes no server calls"),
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

/// The argument without one pair of surrounding quotes. A quote that is not
/// matched at the other end belongs to the name (`O'Brien.csv`).
pub(crate) fn unquote(s: &str) -> String {
    let t = s.trim();
    for q in ['"', '\''] {
        if t.len() >= 2 && t.starts_with(q) && t.ends_with(q) {
            return t[1..t.len() - 1].to_string();
        }
    }
    t.to_string()
}

/// A path as programs and the image reader expect it on Windows: without
/// the `\\?\` prefix `canonicalize` adds. `\\?\UNC\server\share` is the
/// network path `\\server\share`, not a relative `UNC\server\share`.
pub fn plain_path(p: &str) -> String {
    if let Some(rest) = p.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = p.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        p.to_string()
    }
}

pub(crate) struct Ctx {
    pub(crate) settings: Settings,
    pub(crate) layers: LayerStandard,
}

impl Ctx {
    fn load(host: &dyn HostApi) -> Ctx {
        let settings = Settings::load(host);
        let layers = settings.layers();
        Ctx { settings, layers }
    }
    pub(crate) fn h(&self) -> f64 {
        self.settings.text_height
    }
    fn style(&self) -> Style {
        Style {
            height: self.settings.text_height,
            decimals: self.settings.decimals,
            comma: self.settings.decimal_comma,
        }
    }
    pub(crate) fn layer(&self, role: LayerRole) -> String {
        self.layers.name(role).to_string()
    }
    pub(crate) fn fmt(&self, v: f64) -> String {
        annotate::format_metres(v, self.settings.decimals, self.settings.decimal_comma)
    }
    /// The parcels to annotate, with repeated vertices removed so a closing
    /// vertex drawn on top of the first is not numbered or measured twice.
    fn annotation_parcels(&self, host: &mut dyn HostApi, verb: &str) -> Vec<doc::Parcel> {
        let (mut parcels, from_selection) = doc::parcels(host, &self.layers);
        if from_selection && verb != "BPNTABEL" {
            say_selection_only(host, verb, parcels.len());
        }
        for p in &mut parcels {
            p.ring = p.ring.simplified(self.settings.eps);
        }
        parcels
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
        "BPNKEYS" => crate::keys::run(host, args),
        "BPNZONE" => zone(host, &mut ctx, args),
        "BPNSET" => set(host, &mut ctx, args),
        "BPNLAYERS" => layers(host, &mut ctx, args),
        "BPNIMPORT" => import(host, &ctx, args),
        "BPNSHPIN" => crate::shapefile::import(host, &mut ctx, args),
        "BPNSHPOUT" => crate::shapefile::export(host, &ctx, args),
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
        "BPNKKP" => kkp_cmd(host, &*crate::kkp::service(), args),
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

pub(crate) fn save(host: &mut dyn HostApi, s: &Settings) {
    if let Err(e) = s.save(host) {
        host.push_error(&format!("Could not store the BPN settings in the drawing: {e}"));
    }
}

pub(crate) fn require_zone(host: &mut dyn HostApi, ctx: &Ctx, verb: &str) -> Option<Tm3Zone> {
    if ctx.settings.zone.is_none() {
        host.push_error(&format!("{verb}: set the drawing's TM-3 zone first, e.g. BPNZONE 48.2"));
    }
    ctx.settings.zone
}

// ── Look and setup ──────────────────────────────────────────────────────

/// Host settings that make up the classic look. Each one is an ordinary
/// command line, so the user can set any of them back the same way
/// (most are app preferences, which U does not undo).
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
    let black = args.trim().eq_ignore_ascii_case("BLACK");
    let background = if black {
        "BACKGROUND BLACK"
    } else {
        "BACKGROUND CLASSIC"
    };
    let mut failed = Vec::new();
    for line in std::iter::once(background).chain(CLASSIC_PROFILE.iter().copied()) {
        // Quietly: fourteen SETVAR echoes would bury the summary below.
        if let Err(e) = crate::keys::run_quiet(host, line) {
            failed.push(format!("{line} ({e})"));
        }
    }
    let space = if black { "black" } else { "dark" };
    host.push_output(&format!(
        "Classic look on: menu bar and toolbars, {space} model space, full-screen crosshair,"
    ));
    host.push_output("  object snaps END MID CEN NODE INT PERP, decimal metres to 3 places, angles in d°m's\".");
    host.push_output(if black {
        "  WSCURRENT RIBBON brings the ribbon (and its BPN tab) back; BPNCLASSIC alone uses the classic dark background."
    } else {
        "  WSCURRENT RIBBON brings the ribbon (and its BPN tab) back; BPNCLASSIC BLACK uses a black background."
    });
    host.push_output("  BPNKEYS shows AutoCAD's keys and aliases here; BPNKEYS APPLY adds the missing ones.");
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
            // One undo step for the stored zone and the geolocation.
            host.begin_undo_group("BPNZONE");
            save(host, &ctx.settings);
            apply_geolocation(host, ctx.settings.zone.unwrap());
            host.end_undo_group();
            host.push_output(&format!(
                "{msg}, central meridian {}°E. Drawing units: metres.",
                ctx.settings.zone.unwrap().central_meridian()
            ));
        }
        Err(e) => host.push_error(&format!("BPNZONE: {e}")),
    }
}

pub(crate) fn apply_geolocation(host: &mut dyn HostApi, z: Tm3Zone) {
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
            // One undo step for the stored settings and, for ZONE, the geolocation.
            host.begin_undo_group("BPNSET");
            save(host, &ctx.settings);
            if key.eq_ignore_ascii_case("ZONE") {
                if let Some(z) = ctx.settings.zone {
                    apply_geolocation(host, z);
                }
            }
            host.end_undo_group();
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
        match test.try_apply_csv(&text) {
            Ok(warnings) => {
                for w in warnings {
                    host.push_info(&format!("BPNLAYERS: {w} (skipped)"));
                }
            }
            Err(e) => {
                host.push_error(&format!("BPNLAYERS: {path}: {e}"));
                return;
            }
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
    host.push_output(&format!(
        "BPN layers: {} in all, {added} added now:",
        ctx.layers.layers.len()
    ));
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
    let mut latitude_first = 0usize;
    let mut outside_tm3 = 0usize;
    for p in &res.points {
        let at = Pt::new(p.e, p.n);
        ents.push(doc::point(&pl, at, p.z.unwrap_or(0.0)));
        if !p.name.is_empty() {
            ents.push(doc::text_left(&nl, Pt::new(at.x + 0.5 * h, at.y + 0.5 * h), h, &p.name));
        }
        if p.e.abs() <= 180.0 && p.n.abs() <= 90.0 {
            looks_geographic += 1;
        } else if p.e.abs() <= 90.0 && p.n.abs() <= 180.0 {
            latitude_first += 1;
        } else if !(0.0..=500_000.0).contains(&p.e) || !(0.0..=2_600_000.0).contains(&p.n) {
            outside_tm3 += 1;
        }
    }
    let n_entities = ents.len();
    host.begin_undo_group("BPNIMPORT");
    // The host keeps a NULL handle in the place of each entity it refused
    // (on a locked layer, for example).
    let added = host.add_entities(ents);
    host.end_undo_group();
    let refused = added.iter().filter(|h| h.is_null()).count();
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
    if refused > 0 || added.len() < n_entities {
        host.push_error(&format!(
            "{} of the {n_entities} point(s) and name(s) were refused by the drawing (locked layer?).",
            refused + n_entities.saturating_sub(added.len())
        ));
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
    if latitude_first > 0 {
        host.push_error(&format!(
            "{latitude_first} point(s) look like latitude/longitude with the latitude first. Use BPNGEO for those, or convert them first."
        ));
    }
    if outside_tm3 > 0 {
        host.push_info(&format!("{outside_tm3} point(s) fall outside the usual TM-3 range (E 0–500000, N 0–2600000). Check the column order."));
    }
    let _ = host.execute_command("ZOOM E");
}

/// A program on PATH, as the shell would find it: empty PATH entries are
/// skipped (they would mean the current folder), on Windows only the `.exe`
/// is taken, and elsewhere the file has to be executable.
fn find_on_path(name: &str) -> Option<PathBuf> {
    find_in(&std::env::var_os("PATH")?, name)
}

fn find_in(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| {
            if cfg!(windows) {
                dir.join(format!("{name}.exe"))
            } else {
                dir.join(name)
            }
        })
        .find(|c| is_program(c))
}

#[cfg(unix)]
fn is_program(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(p: &Path) -> bool {
    p.is_file()
}

/// What a converted basemap was made from, written next to it so a later
/// run reuses it only for the very same source file. Modification times
/// alone are not enough: a copy keeps the original's time on Windows.
fn conversion_stamp(src: &Path) -> Option<String> {
    let m = std::fs::metadata(src).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    let path = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
    Some(format!(
        "BPNBASEMAP conversion 1\nsource={}\nsize={}\nmodified={}.{:09}\n",
        plain_path(&path.to_string_lossy()),
        m.len(),
        t.as_secs(),
        t.subsec_nanos()
    ))
}

/// The GeoTIFF a conversion of `src` goes to: the source's name and
/// extension, so `peta.jp2` and `peta.ecw` never share one.
pub fn converted_name(src: &Path) -> PathBuf {
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "basemap".into());
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    src.with_file_name(format!("{stem}_{ext}_bpn.tif"))
}

/// The record of what `out` was converted from.
fn stamp_file(out: &Path) -> PathBuf {
    let mut name = out.file_name().unwrap_or_default().to_os_string();
    name.push(".src");
    out.with_file_name(name)
}

/// Convert ECW / JPEG2000 / MrSID to a tiled GeoTIFF with the user's own
/// GDAL. Nothing proprietary ships with the plugin.
fn convert_with_gdal(host: &mut dyn HostApi, src: &Path) -> Option<PathBuf> {
    let gdal = find_on_path("gdal_translate");
    convert_image(host, gdal.as_deref(), src)
}

/// [`convert_with_gdal`] with the converter given, for tests.
#[doc(hidden)]
pub fn convert_image(host: &mut dyn HostApi, gdal: Option<&Path>, src: &Path) -> Option<PathBuf> {
    let Some(gdal) = gdal else {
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
    // Absolute paths, so a file name that starts with "-" is never read as
    // an option, in or out.
    let input = std::fs::canonicalize(src)
        .or_else(|_| std::path::absolute(src))
        .map(|p| PathBuf::from(plain_path(&p.to_string_lossy())))
        .unwrap_or_else(|_| src.to_path_buf());
    let out = converted_name(&input);
    let stamp = conversion_stamp(src);
    let stamp_path = stamp_file(&out);
    if out.is_file() && stamp.is_some() && std::fs::read_to_string(&stamp_path).ok() == stamp {
        host.push_info(&format!(
            "BPNBASEMAP: using the GeoTIFF converted earlier from this same file, {}",
            out.display()
        ));
        return Some(out);
    }
    // Write beside it under a name of this run's own and rename at the end,
    // so a stopped conversion never leaves a half-written file that a later
    // run would use, and two runs never write the same file.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let part = out.with_extension(format!("{}-{nonce}.part.tif", std::process::id()));
    host.push_info(&format!(
        "BPNBASEMAP: converting with {} … A large image takes a while, and the conversion cannot be stopped from here.",
        gdal.display()
    ));
    let t0 = Instant::now();
    let mut cmd = std::process::Command::new(gdal);
    cmd.args([
        "-of",
        "GTiff",
        "-co",
        "TILED=YES",
        "-co",
        "COMPRESS=DEFLATE",
        "-co",
        "BIGTIFF=IF_SAFER",
    ])
    .arg(&input)
    .arg(&part);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let o = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            host.push_error(&format!("BPNBASEMAP: could not run gdal_translate: {e}"));
            return None;
        }
    };
    if !o.status.success() || !part.is_file() {
        let _ = std::fs::remove_file(&part);
        let err = String::from_utf8_lossy(&o.stderr);
        let tail: Vec<&str> = err.lines().rev().take(3).collect();
        host.push_error(&format!(
            "BPNBASEMAP: gdal_translate failed: {}",
            tail.into_iter().rev().collect::<Vec<_>>().join(" / ")
        ));
        if err.contains("not recognized") || err.contains("not supported") {
            host.push_output(
                "  Either the file is damaged, or your GDAL cannot read this format (many GDAL builds have no ECW driver; QGIS/OSGeo4W builds usually do).",
            );
        }
        return None;
    }
    // The old record goes first: if the rename below fails, nothing claims
    // the old GeoTIFF came from this source.
    let _ = std::fs::remove_file(&stamp_path);
    if let Err(e) = std::fs::rename(&part, &out) {
        host.push_error(&format!(
            "BPNBASEMAP: the conversion worked, but {} could not be replaced ({e}).",
            out.display()
        ));
        host.push_output(&format!(
            "  The converted image is kept as {}. If the old one is attached or open elsewhere, detach or close it, then rename the new one, or attach it as it is with BPNBASEMAP.",
            part.display()
        ));
        return None;
    }
    if let Some(stamp) = stamp {
        if let Err(e) = std::fs::write(&stamp_path, stamp) {
            host.push_info(&format!(
                "  (could not write {}: {e}; the next run converts again)",
                stamp_path.display()
            ));
        }
    }
    host.push_info(&format!(
        "  done in {:.1} s → {}",
        t0.elapsed().as_secs_f64(),
        out.display()
    ));
    Some(out)
}

/// The world file next to an image, if there is one. Tries the short form
/// (first and last letter of the extension plus `w`: `.tfw`, `.jgw`,
/// `.pgw`, `.gfw`), the long form (extension plus `w`: `.tiffw`), and
/// `.wld`, each in lower and upper case.
pub fn world_file_for(img: &Path) -> Option<PathBuf> {
    world_file_names(img)
        .into_iter()
        .map(|e| img.with_extension(e))
        .find(|p| p.is_file())
}

/// Candidate world-file extensions for an image, in the order they are tried.
pub fn world_file_names(img: &Path) -> Vec<String> {
    let ext = img
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let chars: Vec<char> = ext.chars().collect();
    let mut names = Vec::new();
    if let (Some(first), Some(last)) = (chars.first(), chars.last()) {
        names.push(format!("{first}{last}w"));
        if chars.len() == 4 {
            // .tiff → .tfw, .jpeg → .jgw: first, third, w.
            names.push(format!("{first}{}w", chars[2]));
        }
        names.push(format!("{ext}w"));
    }
    names.push("wld".into());
    let mut all = Vec::new();
    for n in names {
        let upper = n.to_uppercase();
        if !all.contains(&n) {
            all.push(n);
        }
        if !all.contains(&upper) {
            all.push(upper);
        }
    }
    all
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
    // Where the image goes: the GeoTIFF tags first, then a world file, as
    // GDAL reads it.
    let mut epsg = None;
    let mut geographic = false;
    let mut own_projection = false;
    let mut placement: Option<geotiff::Affine> = None;
    if matches!(ext.as_str(), "tif" | "tiff") {
        match std::fs::File::open(&path)
            .map_err(|e| e.to_string())
            .and_then(|f| geotiff::read(std::io::BufReader::new(f)))
        {
            Ok(info) => {
                epsg = info.epsg();
                geographic = info.is_geographic();
                own_projection = info.model_type == Some(1) && epsg.is_none();
                placement = info.affine();
            }
            Err(e) => host.push_info(&format!("BPNBASEMAP: could not read the GeoTIFF tags ({e}).")),
        }
    }
    let mut from_world_file = None;
    if placement.is_none() {
        if let Some(wf) = world_file_for(&path) {
            match std::fs::read_to_string(&wf)
                .ok()
                .and_then(|t| geotiff::parse_world_file(&t))
            {
                Some(w) => {
                    placement = Some(geotiff::Affine::from_world_file(w));
                    from_world_file = Some(wf);
                }
                None => {
                    host.push_error(&format!(
                        "BPNBASEMAP: {} is not a world file (it needs six numbers).",
                        wf.display()
                    ));
                    return;
                }
            }
        }
    }
    let Some(placement) = placement else {
        host.push_error(&format!(
            "BPNBASEMAP: {} has no georeference (no GeoTIFF tags and no world file), so it cannot be placed by its coordinates.",
            path.display()
        ));
        host.push_output("  Put its world file (.tfw, .jgw, .pgw …) next to it, or place it by hand with IMAGEATTACH.");
        return;
    };
    if !placement.is_usable() {
        host.push_error(
            "BPNBASEMAP: the image's rows run northwards or its pixels have no size, which this command does not place.",
        );
        host.push_output(&format!(
            "  Make a north-up copy first:  gdalwarp -co TILED=YES \"{}\" northup.tif",
            path.display()
        ));
        return;
    }

    // The image must be in the drawing's coordinate system to line up.
    let warp = |host: &mut dyn HostApi, z: Tm3Zone, out: &str| {
        host.push_output(&format!(
            "  Reproject it first:  gdalwarp -t_srs EPSG:{} -r bilinear -co TILED=YES \"{}\" {out}",
            z.epsg(),
            path.display()
        ));
    };
    match ctx.settings.zone {
        Some(z) => match geotiff::compare(epsg, z) {
            CrsMatch::Same => host.push_info(&format!(
                "BPNBASEMAP: the image is in TM-3 {z} (EPSG:{}), the same as the drawing.",
                z.epsg()
            )),
            CrsMatch::OtherTm3Zone(other) => {
                host.push_error(&format!(
                    "BPNBASEMAP: the image is in TM-3 {other}, but the drawing is in {z}, so it would not line up. Nothing was attached."
                ));
                return warp(host, z, &format!("out_{}.tif", z.epsg()));
            }
            CrsMatch::Other(code) => {
                host.push_error(&format!(
                    "BPNBASEMAP: the image is in EPSG:{code}{}, not the drawing's TM-3 {z} (EPSG:{}). Nothing was attached.",
                    if geographic { " (latitude/longitude)" } else { "" },
                    z.epsg()
                ));
                return warp(host, z, &format!("out_{}.tif", z.epsg()));
            }
            CrsMatch::Unknown if own_projection => host.push_info(&format!(
                "BPNBASEMAP: the image is in a projection of its own with no EPSG code (a custom Transverse Mercator, for example); its coordinates are taken as TM-3 {z}. Check that it lines up with the parcels."
            )),
            CrsMatch::Unknown => host.push_info(&format!(
                "BPNBASEMAP: the image does not say its coordinate system; its coordinates are taken as TM-3 {z}."
            )),
        },
        None => {
            if geographic {
                host.push_error(&format!(
                    "BPNBASEMAP: the image is in latitude/longitude (EPSG:{}), which does not fit a drawing in metres. Nothing was attached.",
                    epsg.unwrap_or_default()
                ));
                host.push_output("  Set the zone with BPNZONE, then reproject the image to it with gdalwarp -t_srs EPSG:<zone code>.");
                return;
            }
            if let Some(z) = epsg.and_then(|c| Tm3Zone::from_epsg(c as u32)) {
                host.push_info(&format!(
                    "BPNBASEMAP: the image is in TM-3 {z}. Type BPNZONE {z} to use that zone for this drawing."
                ));
            } else {
                host.push_info("BPNBASEMAP: the drawing has no zone yet (BPNZONE), so the image's coordinate system was not checked.");
            }
        }
    }

    // Attach it on the basemap layer at its place; the host reads the file
    // and makes the image definition.
    doc::ensure_layer(host, &ctx.layers, LayerRole::Basemap);
    let layer = ctx.layer(LayerRole::Basemap);
    let file = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let file = plain_path(&file.to_string_lossy());
    let (_, u, v) = placement.placement(0.0);
    let (x0, y0) = placement.at(0.0, 0.0);
    let image = doc::raster_image(&layer, &file, Pt::new(x0, y0), Pt::new(u.0, u.1), Pt::new(v.0, v.1));
    host.begin_undo_group("BPNBASEMAP");
    let handle = host.add_entity(image);
    if handle.is_null() {
        host.end_undo_group();
        host.push_error(&format!(
            "BPNBASEMAP: OpenCADStudio could not open {file} as a picture. TIFF, PNG, JPEG and BMP work; convert other formats to GeoTIFF."
        ));
        return;
    }
    // Only now is the picture's height in pixels known: move the host's own
    // copy (it carries the image definition the host made) down to its
    // bottom-left corner.
    let mut placed = None;
    if let Some((_, EntityType::RasterImage(mut r))) = doc::fetch(host, &[handle]).pop() {
        let (cols, rows) = (r.size.x, r.size.y);
        if rows > 0.0 && r.definition_handle.is_some_and(|h| !h.is_null()) {
            let ((llx, lly), _, _) = placement.placement(rows);
            r.insertion_point = ocs_plugin_api::host::acadrust::types::Vector3::new(llx, lly, 0.0);
            if host.update_entity(EntityType::RasterImage(r)) {
                placed = Some((cols, rows, llx, lly));
            }
        }
    }
    host.end_undo_group();
    let Some((cols, rows, llx, lly)) = placed else {
        host.push_error(
            "BPNBASEMAP: the image was attached but could not be moved to its place; undo it (U) and report this.",
        );
        return;
    };
    let (sx, sy) = placement.pixel_size();
    let unit = if geographic { "°" } else { " m" };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (x1, y1) = placement.at(cols, 0.0);
    host.push_output(&format!(
        "BPNBASEMAP: {name} on {layer}, {cols} × {rows} pixels of {}{unit}{}, from X {} Y {} to X {} Y {}{}.",
        trim_number(sx),
        if (sx - sy).abs() > 1e-9 * sx.max(sy) {
            format!(" × {}{unit}", trim_number(sy))
        } else {
            String::new()
        },
        trim_number(llx),
        trim_number(lly),
        trim_number(x1),
        trim_number(y1),
        from_world_file
            .map(|w| format!(" (world file {})", w.file_name().unwrap_or_default().to_string_lossy()))
            .unwrap_or_default()
    ));
}

/// A number with at most four decimals and no trailing zeros.
fn trim_number(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// A latitude or longitude, with an optional N/S/E/W letter (S and W are
/// negative).
pub fn parse_latlon(token: &str) -> Option<f64> {
    let t = token.trim();
    let last = t.chars().last()?;
    let body = &t[..t.len() - last.len_utf8()];
    let sign = match last.to_ascii_uppercase() {
        'N' | 'E' => 1.0,
        'W' => -1.0,
        // A final S is south unless it is the seconds mark of d/m/s
        // notation ("6d10m31.4s"); "6d10m31.4sS" is south again.
        'S' => {
            let letter_dms = body.contains(['d', 'D', 'm', 'M']);
            if letter_dms && body.ends_with(|c: char| c.is_ascii_digit() || c == '.' || c == ',') {
                return survey::parse_angle(t);
            }
            -1.0
        }
        _ => return survey::parse_angle(t),
    };
    let v = survey::parse_angle(body)?;
    // "-6.1S" says south twice; refuse it rather than guess.
    if v < 0.0 {
        return None;
    }
    Some(v * sign)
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
        signed_dms(p.convergence_deg)
    ));
}

/// An angle as -0°02'06.7" (a minus sign in front, none for zero).
fn signed_dms(v: f64) -> String {
    let s = format_dms(v.abs(), ' ', ' ', 1).trim_end().to_string();
    if v < 0.0 && s != "0°00'00.0\"" {
        format!("-{s}")
    } else {
        s
    }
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
    if args.is_empty() {
        let prompt = if host.selection().is_empty() {
            format!("BPNREZONE  Convert the whole drawing from {current} to which TM-3 zone?")
        } else {
            format!("BPNREZONE  The selected entities are in which TM-3 zone (they go into {current})?")
        };
        host.start_interactive(Box::new(AskText {
            prompt,
            verb: "BPNREZONE",
            quote: false,
        }));
        return;
    }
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
    if whole {
        // In the same undo step as the coordinates, so one U puts the zone
        // back with them.
        ctx.settings.zone = Some(to);
        save(host, &ctx.settings);
        apply_geolocation(host, to);
    }
    host.end_undo_group();
    if whole {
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
        let mut list: Vec<String> = skipped
            .iter()
            .filter(|(k, _)| **k != "image(s)")
            .map(|(k, n)| format!("{n} {k}"))
            .collect();
        list.sort();
        if !list.is_empty() {
            host.push_info(&format!(
                "  not moved: {} (move those by hand, or explode them first)",
                list.join(", ")
            ));
        }
        if skipped.contains_key("image(s)") {
            host.push_info(&format!(
                "  not moved: {} image(s). An image cannot be shifted into another zone: reproject it with gdalwarp -t_srs EPSG:{} and attach it again with BPNBASEMAP.",
                skipped["image(s)"],
                to.epsg()
            ));
        }
    }
}

fn kind_name(e: &EntityType) -> &'static str {
    match e {
        EntityType::Insert(_) => "block reference(s)",
        EntityType::Hatch(_) => "hatch(es)",
        EntityType::Dimension(_) => "dimension(s)",
        EntityType::Spline(_) => "spline(s)",
        EntityType::Ellipse(_) => "ellipse(s)",
        EntityType::RasterImage(_) => "image(s)",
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

pub(crate) fn no_parcels(host: &mut dyn HostApi, ctx: &Ctx, verb: &str) {
    host.push_error(&format!(
        "{verb}: no parcels. Select parcel polylines, or put closed polylines on layer {} (BPNLAYERS creates it).",
        ctx.layer(LayerRole::Parcel)
    ));
}

/// A command that found a selection works on it alone. BPNCHECK leaves the
/// problem parcels selected, so say it every time rather than surprise anyone.
pub(crate) fn say_selection_only(host: &mut dyn HostApi, verb: &str, n: usize) {
    host.push_info(&format!(
        "{verb}: working on the {n} selected parcel(s) only. Clear the selection (Esc) to work on every parcel."
    ));
}

fn check(host: &mut dyn HostApi, ctx: &Ctx) {
    let t0 = Instant::now();
    let (parcels, from_sel) = doc::parcels(host, &ctx.layers);
    if from_sel {
        say_selection_only(host, "BPNCHECK", parcels.len());
    }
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
    // Model space only: a block or a layout may use the same layer name.
    let old = doc::in_model_space(host, &doc::handles_on_layer(host, &err_layer, &[]));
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
    let tally = report.tally();
    let names: Vec<String> = tally
        .iter()
        .map(|(kind, _)| format!("{} / {}", kind.name_id(), kind.name()))
        .collect();
    let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    for ((kind, n), name) in tally.iter().zip(&names) {
        let pad = " ".repeat(width - name.chars().count());
        // A gap is marked at each corner that sits near the neighbour, so one
        // gap between two parcels usually shows as several markers.
        let note = if *kind == IssueKind::Gap {
            let mut pairs: Vec<(u64, u64)> = report
                .issues
                .iter()
                .filter(|i| i.kind == IssueKind::Gap && i.parcels.len() == 2)
                .map(|i| (i.parcels[0].min(i.parcels[1]), i.parcels[0].max(i.parcels[1])))
                .collect();
            pairs.sort_unstable();
            pairs.dedup();
            format!(" corner(s), between {} pair(s) of parcels", pairs.len())
        } else {
            String::new()
        };
        host.push_output(&format!("  {name}{pad}  {n}{note}"));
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
    let old = doc::in_model_space(host, &doc::handles_on_layer(host, &ctx.layer(LayerRole::Error), &[]));
    let n = old.len();
    if n > 0 {
        host.begin_undo_group("BPNCLEARERR");
        host.remove_entities(old);
        host.end_undo_group();
    }
    host.push_output(&format!("BPNCLEARERR: removed {n} marker object(s)."));
}

/// Vertices that survive duplicate removal (with the bulge each keeps), and
/// the closed flag.
pub fn clean_ring(ring: &bpn_core::geom::Ring, eps: f64, gap_tol: f64) -> (Vec<(usize, f64)>, bool) {
    ring.dedupe_plan(eps, gap_tol)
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
    let (parcels, from_selection) = doc::parcels(host, &ctx.layers);
    if from_selection {
        say_selection_only(host, "BPNCLEAN", parcels.len());
    }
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
            vertices: keep
                .iter()
                .map(|&(i, bulge)| bpn_core::geom::Vertex {
                    p: p.ring.vertices[i].p,
                    bulge,
                })
                .collect(),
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
pub(crate) fn labels_inside(parcels: &[Parcel], labels: &[doc::Label]) -> Vec<Vec<usize>> {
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
    let parcels = ctx.annotation_parcels(host, "BPNCENTROID");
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
    let old = doc::in_model_space(host, &old);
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
    let parcels = ctx.annotation_parcels(host, "BPNNIB");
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
    let parcels = ctx.annotation_parcels(host, "BPNAREA");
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
    let parcels = ctx.annotation_parcels(host, "BPNLUAS");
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

/// A side's ends to the millimetre, in a fixed order, with its bulge as seen
/// in that order (an arc walked backwards has the opposite bulge).
type SideKey = ((i64, i64), (i64, i64), i64);

fn side_key(a: Pt, b: Pt, bulge: f64) -> SideKey {
    let mm = |p: Pt| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64);
    let (ka, kb) = (mm(a), mm(b));
    if ka <= kb {
        (ka, kb, (bulge * 1e6).round() as i64)
    } else {
        (kb, ka, (-bulge * 1e6).round() as i64)
    }
}

fn dim(host: &mut dyn HostApi, ctx: &Ctx) {
    let parcels = ctx.annotation_parcels(host, "BPNDIM");
    if parcels.is_empty() {
        return no_parcels(host, ctx, "BPNDIM");
    }
    let layer = ctx.layer(LayerRole::SideLength);
    let h = ctx.h();
    // A side shared by two parcels is written once, by the first parcel.
    let mut seen: HashSet<SideKey> = HashSet::new();
    let mut shared = 0;
    let mut ents: Vec<EntityType> = Vec::new();
    for p in &parcels {
        let labels = annotate::side_labels(&p.ring, h * 0.8, ctx.settings.decimals, ctx.settings.decimal_comma);
        let sides = p.ring.segments().filter(|(a, b, _)| a.dist(*b) > 1e-9);
        for ((a, b, bulge), label) in sides.zip(labels) {
            if seen.insert(side_key(a, b, bulge)) {
                ents.push(doc::text_mc(&layer, label.at, label.rotation, h, &label.text));
            } else {
                shared += 1;
            }
        }
    }
    let n = add_annotations(host, ctx, LayerRole::SideLength, "BPNDIM", ents);
    if shared > 0 {
        host.push_output(&format!(
            "BPNDIM: {n} side length(s) on {layer}; {shared} side(s) shared by two parcels are written once."
        ));
    } else {
        host.push_output(&format!("BPNDIM: {n} side length(s) on {layer}."));
    }
}

fn notitik(host: &mut dyn HostApi, ctx: &Ctx) {
    let parcels = ctx.annotation_parcels(host, "BPNNOTITIK");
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
    let parcels = ctx.annotation_parcels(host, "BPNTABEL");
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

/// `BPNKKP [STATUS|NIB nib]`: the KKP Web connection point. The service is
/// passed in so tests can use a fake one; the plugin uses [`crate::kkp::service`].
pub fn kkp_cmd(host: &mut dyn HostApi, kkp: &dyn crate::kkp::KkpService, args: &str) {
    use crate::kkp::{KkpError, KkpStatus};
    let (sub, rest) = split_command(args);
    let not_connected = |host: &mut dyn HostApi| {
        host.push_info(
            "BPNKKP: KKP Web is not connected in this build. The plugin makes no calls to BPN servers; \
             a connection needs an official BPN API and your own authorised access.",
        )
    };
    match sub.as_str() {
        "" | "STATUS" => match kkp.status() {
            KkpStatus::NotConfigured => not_connected(host),
            KkpStatus::Connected { user } => host.push_info(&format!("BPNKKP: connected to {} as {user}.", kkp.name())),
        },
        "NIB" => {
            let nib = rest.trim();
            if nib.is_empty() || !nib.chars().all(|c| c.is_ascii_digit()) {
                host.push_error("BPNKKP: give a NIB of digits, e.g. BPNKKP NIB 10050101000123");
                return;
            }
            match kkp.find_parcel(nib) {
                Ok(p) => {
                    let area = p.ring.area();
                    let reg = p
                        .registered_area
                        .map(|a| format!(", registered {a:.0} m²"))
                        .unwrap_or_default();
                    let right = p.right.map(|r| format!(", {r}")).unwrap_or_default();
                    host.push_info(&format!(
                        "BPNKKP: NIB {} in zone {}: {} corners, drawn area {area:.2} m²{reg}{right}.",
                        p.nib,
                        p.zone,
                        p.ring.vertices.len()
                    ));
                }
                Err(KkpError::NotConfigured) => not_connected(host),
                Err(e) => host.push_error(&format!("BPNKKP: {e}")),
            }
        }
        other => host.push_error(&format!(
            "BPNKKP: unknown option {other}. Use BPNKKP STATUS or BPNKKP NIB <nib>."
        )),
    }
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
        let close = |t: &str, v: f64| (parse_latlon(t).unwrap_or(f64::NAN) - v).abs() < 1e-9;
        let dms = 6.0 + 10.0 / 60.0 + 31.4 / 3600.0;
        assert!(close("6.175s", -6.175), "lowercase s is south");
        assert!(close("6.175S", -6.175));
        assert!(close("106.8e", 106.8));
        assert!(close("106.8w", -106.8));
        assert!(close("6.2n", 6.2));
        assert!(close("6d10m31.4s", dms), "d/m/s seconds mark is not south");
        assert!(close("6d10m31.4sS", -dms));
        assert!(close("6d10m31.4S", dms), "uppercase D M S notation too");
        assert!(close("6°10'31.4\"s", -dms));
        assert!(close("6,175S", -6.175), "decimal comma");
        assert!(parse_latlon("-6.1S").is_none(), "south twice");
        assert!(parse_latlon("S").is_none());
        assert!(parse_latlon("").is_none());
        assert!(parse_latlon("6°").is_some());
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
        let idx: Vec<usize> = keep.iter().map(|k| k.0).collect();
        assert_eq!(idx, vec![0, 1, 3, 4]);
        // Far from closing: stays open.
        let open = Ring {
            vertices: ring.vertices[..4].to_vec(),
            closed: false,
        };
        let (keep, closed) = clean_ring(&open, 0.0005, 0.05);
        assert!(!closed);
        let idx: Vec<usize> = keep.iter().map(|k| k.0).collect();
        assert_eq!(idx, vec![0, 1, 3]);
    }

    #[test]
    fn convergence_prints_its_sign_in_front() {
        assert_eq!(signed_dms(-0.035193008), "-0°02'06.7\"");
        assert_eq!(signed_dms(0.035193008), "0°02'06.7\"");
        assert_eq!(signed_dms(-0.000001), "0°00'00.0\"");
    }

    #[test]
    fn world_file_names_follow_the_esri_rule() {
        let n = |p: &str| world_file_names(Path::new(p));
        assert_eq!(&n("a.tif")[..2], ["tfw", "TFW"]);
        assert!(n("a.tiff").contains(&"tfw".to_string()));
        assert!(n("a.tiff").contains(&"tiffw".to_string()));
        assert!(n("a.jpeg").contains(&"jgw".to_string()));
        assert_eq!(&n("a.gif")[..2], ["gfw", "GFW"]);
        assert_eq!(&n("a.png")[..1], ["pgw"]);
        assert_eq!(n("peta."), ["wld", "WLD"]);
        assert_eq!(n("peta"), ["wld", "WLD"]);
        assert!(n("foto.äbc").contains(&"äcw".to_string()));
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

    #[test]
    fn plain_paths_for_windows() {
        assert_eq!(plain_path(r"\\?\C:\peta\a.tif"), r"C:\peta\a.tif");
        assert_eq!(plain_path(r"\\?\UNC\nas\peta\a.tif"), r"\\nas\peta\a.tif");
        assert_eq!(plain_path(r"\\nas\peta\a.tif"), r"\\nas\peta\a.tif");
        assert_eq!(plain_path("/home/u/a.tif"), "/home/u/a.tif");
    }

    #[test]
    fn unquote_takes_only_a_matching_pair() {
        assert_eq!(unquote("\"a b.csv\""), "a b.csv");
        assert_eq!(unquote(" 'a b.csv' "), "a b.csv");
        assert_eq!(unquote("O'Brien.csv"), "O'Brien.csv");
        assert_eq!(unquote("data'"), "data'");
        assert_eq!(unquote("'"), "'");
    }

    #[test]
    fn converted_names_keep_the_extension() {
        assert_eq!(
            converted_name(Path::new("/d/peta.jp2")),
            PathBuf::from("/d/peta_jp2_bpn.tif")
        );
        assert_ne!(
            converted_name(Path::new("/d/peta.jp2")),
            converted_name(Path::new("/d/peta.J2K"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn programs_on_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bpn-path-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        // Not executable in a, executable in b: b's is the one.
        std::fs::write(a.join("gdal_translate"), "").unwrap();
        std::fs::write(b.join("gdal_translate"), "").unwrap();
        std::fs::set_permissions(b.join("gdal_translate"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([a.as_path(), b.as_path()]).unwrap();
        assert_eq!(find_in(&path, "gdal_translate"), Some(b.join("gdal_translate")));
        // An empty entry is not the current folder.
        assert!(Path::new("tools/stage.sh").is_file());
        assert_eq!(find_in(std::ffi::OsStr::new(""), "tools/stage.sh"), None);
        assert_eq!(find_in(std::ffi::OsStr::new(":"), "tools/stage.sh"), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
