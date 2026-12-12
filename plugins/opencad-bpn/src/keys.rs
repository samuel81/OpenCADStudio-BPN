//! BPNKEYS: AutoCAD's keyboard shortcuts and command aliases.
//!
//! OpenCADStudio already has most of them: F1 to F12, the usual Ctrl keys
//! and 183 AutoCAD-style aliases in its `ocad.pgp`. This fills the gaps
//! from AutoCAD's defaults with commands OpenCADStudio has: the free Ctrl
//! keys through the host's own `SHORTCUTS SET` (which saves them in its
//! settings), and the missing aliases appended to the user's `ocad.pgp`,
//! each line tagged `; BPNKEYS`. What APPLY set is also written to
//! `bpnkeys.json` beside the settings, so `BPNKEYS REMOVE` undoes exactly
//! that and nothing the user set themselves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ocs_plugin_api::host::{CommandRequest, HostApi};

/// One AutoCAD key. `key` has no modifier for function keys; `ctrl` keys get
/// Ctrl (Cmd on macOS) in front.
pub struct Key {
    pub key: &'static str,
    pub ctrl: bool,
    pub command: &'static str,
    pub what: &'static str,
    /// What OpenCADStudio binds there out of the box, when it differs.
    pub host_default: Option<&'static str>,
}

const fn k(key: &'static str, command: &'static str, what: &'static str) -> Key {
    Key {
        key,
        ctrl: true,
        command,
        what,
        host_default: None,
    }
}
const fn f(key: &'static str, command: &'static str, what: &'static str) -> Key {
    Key {
        key,
        ctrl: false,
        command,
        what,
        host_default: None,
    }
}

/// AutoCAD's default keys that OpenCADStudio has a command for.
pub const KEYS: &[Key] = &[
    f("F1", "HELP", "Help"),
    f("F2", "COMMANDHISTORY", "Command history"),
    f("F3", "TOGGLEOSNAP", "Object snap on/off"),
    f("F4", "TOGGLE3DOSNAP", "3D object snap on/off"),
    f("F5", "ISOPLANE", "Next isoplane"),
    f("F6", "TOGGLEDUCS", "Dynamic UCS on/off"),
    f("F7", "GRID", "Grid on/off"),
    f("F8", "ORTHO", "Ortho on/off"),
    f("F9", "SNAP", "Snap on/off"),
    f("F10", "POLAR", "Polar tracking on/off"),
    f("F11", "OTRACK", "Object snap tracking on/off"),
    f("F12", "DYNINPUT", "Dynamic input on/off"),
    k("0", "CLEANSCREEN", "Clean screen"),
    k("1", "PROPERTIES", "Properties"),
    k("2", "ADCENTER", "DesignCenter"),
    k("3", "TOOLPALETTES", "Tool palettes"),
    k("4", "SHEETSET", "Sheet Set Manager"),
    k("8", "QUICKCALC", "QuickCalc"),
    k("9", "COMMANDLINETOGGLE", "Command line on/off"),
    k("A", "SELECTALL", "Select all"),
    k("B", "SNAP", "Snap on/off, as F9"),
    k("C", "COPYCLIP", "Copy"),
    k("D", "TOGGLEDUCS", "Dynamic UCS on/off, as F6"),
    k("E", "ISOPLANE", "Next isoplane, as F5"),
    Key {
        key: "F",
        ctrl: true,
        command: "TOGGLEOSNAP",
        what: "Object snap on/off, as F3",
        host_default: Some("FIND"),
    },
    k("G", "GRID", "Grid on/off, as F7"),
    k("H", "TOGGLEGROUPS", "Group selection on/off (PICKSTYLE)"),
    k("J", "FINALIZE", "Enter, repeats the last command"),
    k("K", "HYPERLINK", "Hyperlink"),
    k("L", "ORTHO", "Ortho on/off, as F8"),
    k("M", "FINALIZE", "Enter, repeats the last command"),
    k("N", "NEW", "New drawing"),
    k("O", "OPEN", "Open"),
    k("P", "PLOT", "Plot"),
    k("Q", "QUIT", "Quit"),
    k("R", "NEXTVIEWPORT", "Next viewport"),
    k("S", "SAVE", "Save"),
    k("U", "POLAR", "Polar tracking on/off, as F10"),
    k("V", "PASTECLIP", "Paste"),
    // OpenCADStudio binds Ctrl+W itself on every system (Cmd+W closes on macOS).
    Key {
        key: "CTRL+W",
        ctrl: false,
        command: "TOGGLESELECTIONCYCLING",
        what: "Selection cycling on/off",
        host_default: None,
    },
    k("X", "CUTCLIP", "Cut"),
    k("Y", "REDO", "Redo"),
    k("Z", "UNDO", "Undo"),
    k("SHIFT+C", "COPYBASE", "Copy with base point"),
    k("SHIFT+P", "QUICKPROPERTIES", "Quick Properties"),
    k("SHIFT+S", "SAVEAS", "Save as"),
    k("SHIFT+V", "PASTEBLOCK", "Paste as block"),
];

/// AutoCAD default keys with no OpenCADStudio command behind them.
pub const KEYS_NOT_COVERED: &str =
    "Ctrl+6 (dbConnect), Ctrl+7 (Markup Set Manager), Ctrl+T (tablet), Ctrl+Shift+H (hide palettes), Ctrl+Shift+I (infer constraints)";

/// AutoCAD aliases (from its acad.pgp, plus the classic command names
/// DTEXT, DESIGNCENTER, DXFIN and MREDO) that OpenCADStudio's own alias file
/// lacks, each to a command OpenCADStudio has.
pub const ALIASES: &[(&str, &str)] = &[
    ("3A", "3DARRAY"),
    ("3DO", "3DORBIT"),
    ("3F", "3DFACE"),
    ("3P", "3DPOLY"),
    ("AP", "APPLOAD"),
    ("CLI", "COMMANDLINE"),
    ("DAR", "DIMARC"),
    ("DC", "ADCENTER"),
    ("DCENTER", "ADCENTER"),
    ("DCON", "DIMCONSTRAINT"),
    ("DDA", "DIMDISASSOCIATE"),
    ("DELCON", "DELCONSTRAINT"),
    ("DESIGNCENTER", "ADCENTER"),
    ("DOV", "DIMOVERRIDE"),
    ("DRE", "DIMREASSOCIATE"),
    ("DTEXT", "TEXT"),
    ("DXFIN", "OPEN"),
    ("GEO", "GEOGRAPHICLOCATION"),
    ("-H", "HATCH"),
    ("-I", "-INSERT"),
    ("IMP", "IMPORT"),
    ("ISOLATE", "ISOLATEOBJECTS"),
    ("-LA", "-LAYER"),
    ("LO", "-LAYOUT"),
    ("LS", "LIST"),
    ("-LT", "-LINETYPE"),
    ("LTYPE", "LINETYPE"),
    ("-LTYPE", "-LINETYPE"),
    ("MREDO", "REDO"),
    ("NORTH", "GEOGRAPHICLOCATION"),
    ("NORTHDIR", "GEOGRAPHICLOCATION"),
    ("PA", "PASTESPEC"),
    ("PAR", "PARAMETERS"),
    ("PARAM", "BPARAMETER"),
    ("PCATTACH", "POINTCLOUDATTACH"),
    ("PRE", "PREVIEW"),
    ("-PU", "-PURGE"),
    ("-REN", "-RENAME"),
    ("SE", "DSETTINGS"),
    ("-T", "MTEXT"),
    ("TI", "TILEMODE"),
    ("TO", "TOOLBAR"),
    ("XB", "XBIND"),
    ("UNISOLATE", "UNISOLATEOBJECTS"),
    ("-V", "-VIEW"),
];

/// AutoCAD commands with no OpenCADStudio command, so no alias or key can
/// reach them yet.
pub const COMMANDS_NOT_COVERED: &str =
    "CHANGE (-CH), MATCHCELL, RECOVER, REINIT, CUSTOMIZE, TIME, STATUS, DDVPOINT (VP), DDGRIPS (GR), UCSMAN (UC)";

/// Tag that marks the alias lines this command wrote.
const TAG: &str = "; BPNKEYS";

pub fn accel() -> &'static str {
    if cfg!(target_os = "macos") {
        "CMD"
    } else {
        "CTRL"
    }
}

impl Key {
    /// The key as the host's shortcut table writes it (`CTRL+B`, `F3`).
    pub fn name(&self) -> String {
        if self.ctrl {
            format!("{}+{}", accel(), self.key)
        } else {
            self.key.to_string()
        }
    }
    /// The key as a person reads it (`Ctrl+B`, `Ctrl+Shift+P`).
    pub fn label(&self) -> String {
        let pretty = |s: &str| {
            s.split('+')
                .map(|p| match p {
                    "CTRL" => "Ctrl".to_string(),
                    "CMD" => "Cmd".to_string(),
                    "SHIFT" => "Shift".to_string(),
                    o => o.to_string(),
                })
                .collect::<Vec<_>>()
                .join("+")
        };
        pretty(&self.name())
    }
}

// ── Where the host keeps things ─────────────────────────────────────────

/// The host's config folder, found the way the host finds it.
pub fn config_dir() -> Option<PathBuf> {
    let base: PathBuf = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?)
            .join("Library")
            .join("Application Support")
    } else if let Some(d) = std::env::var_os("XDG_CONFIG_HOME") {
        // As the host: a set but empty value is used as it is (a folder
        // relative to where OpenCADStudio was started, which this plugin
        // process shares).
        PathBuf::from(d)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".config")
    };
    Some(base.join("OpenCADStudio"))
}

/// The host's saved shortcut table: its rows, and the default keys it has
/// already been offered (`known_defaults`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Saved {
    pub bindings: BTreeMap<String, String>,
    pub known: BTreeSet<String>,
}

/// The saved shortcut table, if the settings file can be read.
pub fn read_saved(settings_json: &Path) -> Option<Saved> {
    let text = std::fs::read_to_string(settings_json).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let s = v.get("shortcuts")?;
    let b = s.get("bindings")?.as_object()?;
    let known = s
        .get("known_defaults")
        .and_then(|k| k.as_array())
        .map(|k| {
            k.iter()
                .filter_map(|x| Some(x.as_str()?.to_ascii_uppercase()))
                .collect()
        })
        .unwrap_or_default();
    Some(Saved {
        bindings: b
            .iter()
            .filter_map(|(k, v)| Some((k.to_ascii_uppercase(), v.as_str()?.to_ascii_uppercase())))
            .collect(),
        known,
    })
}

/// The aliases of a PGP text, as the host reads them: `ALIAS,*COMMAND`,
/// `;` starts a comment, the last definition wins.
pub fn parse_pgp(body: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in body.trim_start_matches('\u{feff}').lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        let Some((a, t)) = line.split_once(',') else {
            continue;
        };
        let a = a.trim().to_uppercase();
        let t = t.trim();
        let t = t.strip_prefix('*').unwrap_or(t).trim().to_uppercase();
        if a.is_empty()
            || t.is_empty()
            || t.contains(',')
            || a.contains(char::is_whitespace)
            || t.contains(char::is_whitespace)
        {
            continue;
        }
        out.insert(a, t);
    }
    out
}

/// What the alias file needs.
#[derive(Debug, Default, PartialEq)]
pub struct AliasPlan {
    /// Already there with the AutoCAD meaning.
    pub present: Vec<&'static str>,
    /// There, but the user (or the host) points it elsewhere: left alone.
    pub other: Vec<(&'static str, String)>,
    /// Missing: APPLY adds them.
    pub missing: Vec<(&'static str, &'static str)>,
}

pub fn alias_plan(existing: &BTreeMap<String, String>) -> AliasPlan {
    let mut p = AliasPlan::default();
    for &(a, c) in ALIASES {
        match existing.get(a) {
            Some(t) if t == c => p.present.push(a),
            Some(t) => p.other.push((a, t.clone())),
            None => p.missing.push((a, c)),
        }
    }
    p
}

/// The alias file with the missing aliases appended (tagged), or `None`
/// when nothing is missing.
pub fn with_aliases(body: &str, missing: &[(&str, &str)]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let mut out = body.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n; AutoCAD aliases added by the BPN plugin (BPNKEYS APPLY; BPNKEYS REMOVE takes them out).\n");
    for (a, c) in missing {
        out.push_str(&format!("{:<14}*{:<20} {TAG}\n", format!("{a},"), c));
    }
    Some(out)
}

/// The alias file without the lines BPNKEYS added, and how many went: the
/// tagged lines, and lines that define exactly an alias BPNKEYS recorded
/// adding (the host writes its alias file again without comments when the
/// aliases are saved in ALIASEDIT or Customize, so the tags can be gone).
pub fn without_aliases(body: &str, recorded: &[(String, String)]) -> (String, usize) {
    let mut removed = 0;
    let mut out: Vec<&str> = Vec::new();
    for line in body.split_inclusive('\n') {
        let t = line.trim_end();
        if t.starts_with("; AutoCAD aliases added by the BPN plugin") {
            // And the blank line APPLY put before it.
            if out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            continue;
        }
        let ours = t.ends_with(TAG)
            || parse_pgp(line)
                .into_iter()
                .next()
                .is_some_and(|(a, c)| recorded.iter().any(|(ra, rc)| *ra == a && *rc == c));
        if ours {
            removed += 1;
            continue;
        }
        out.push(line);
    }
    (out.concat(), removed)
}

/// What each key needs, given the saved table (`None`: no readable
/// settings file, so the host's defaults are assumed, as the host does).
#[derive(Debug, PartialEq)]
pub enum KeyState {
    /// Already does what AutoCAD's key does.
    Same,
    /// Nothing there, and OpenCADStudio binds nothing there either: APPLY sets it.
    Free,
    /// A key OpenCADStudio binds out of the box that the user cleared:
    /// only APPLY ALL sets it.
    Cleared,
    /// Something else there: only APPLY ALL changes it.
    Taken(String),
}

/// The keys of `KEYS` that OpenCADStudio binds nothing to out of the box.
const HOST_FREE: &[&str] = &["2", "3", "4", "8", "B", "D", "E", "G", "J", "L", "M", "U", "SHIFT+P"];

impl Key {
    /// What OpenCADStudio binds to this key out of the box.
    pub fn host_binding(&self) -> Option<&'static str> {
        if self.ctrl && HOST_FREE.contains(&self.key) {
            None
        } else {
            Some(self.host_default.unwrap_or(self.command))
        }
    }
}

/// What the key does now, worked out as the host does when it loads its
/// settings: the saved rows, plus every default the table was never
/// offered. A default it was offered and lacks is one the user removed.
pub fn current(key: &Key, saved: Option<&Saved>) -> Option<String> {
    let name = key.name();
    let Some(s) = saved else {
        return key.host_binding().map(str::to_string);
    };
    if let Some(c) = s.bindings.get(&name) {
        return Some(c.clone());
    }
    // macOS: a table from before Cmd+W closed the drawing still has selection
    // cycling on Cmd+W; the host moves it to Ctrl+W on load.
    if name == "CTRL+W"
        && cfg!(target_os = "macos")
        && s.bindings.get("CMD+W").map(String::as_str) == Some("TOGGLESELECTIONCYCLING")
    {
        return Some("TOGGLESELECTIONCYCLING".into());
    }
    match key.host_binding() {
        Some(d) if !s.known.contains(&name) => Some(d.to_string()),
        _ => None,
    }
}

pub fn key_state(key: &Key, saved: Option<&Saved>) -> KeyState {
    match current(key, saved) {
        Some(c) if c == key.command => KeyState::Same,
        Some(c) => KeyState::Taken(c),
        None if key.host_binding().is_some() => KeyState::Cleared,
        None => KeyState::Free,
    }
}

// ── What APPLY did ──────────────────────────────────────────────────────

/// One key APPLY set: the command it wrote and what was there before.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyRecord {
    pub key: String,
    pub set: String,
    pub before: Option<String>,
}

/// What BPNKEYS APPLY changed, kept in `bpnkeys.json` so REMOVE undoes
/// only that.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Record {
    pub keys: Vec<KeyRecord>,
    pub aliases: Vec<(String, String)>,
}

impl Record {
    pub fn read(path: &Path) -> Result<Record, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Record::default()),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let v: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{} is not readable: {e}", path.display()))?;
        let str_of = |x: &serde_json::Value, k: &str| x.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let mut r = Record::default();
        for k in v.get("keys").and_then(|k| k.as_array()).into_iter().flatten() {
            if let (Some(key), Some(set)) = (str_of(k, "key"), str_of(k, "set")) {
                r.keys.push(KeyRecord {
                    key,
                    set,
                    before: str_of(k, "before"),
                });
            }
        }
        for a in v.get("aliases").and_then(|a| a.as_array()).into_iter().flatten() {
            if let (Some(alias), Some(command)) = (str_of(a, "alias"), str_of(a, "command")) {
                r.aliases.push((alias, command));
            }
        }
        Ok(r)
    }

    pub fn to_json(&self) -> String {
        let keys: Vec<serde_json::Value> = self
            .keys
            .iter()
            .map(|k| serde_json::json!({"key": k.key, "set": k.set, "before": k.before}))
            .collect();
        let aliases: Vec<serde_json::Value> = self
            .aliases
            .iter()
            .map(|(a, c)| serde_json::json!({"alias": a, "command": c}))
            .collect();
        let v = serde_json::json!({
            "about": "Keys and aliases BPNKEYS APPLY set; BPNKEYS REMOVE undoes them.",
            "keys": keys,
            "aliases": aliases,
        });
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }

    /// Note that APPLY set `key` to `set` over `before`. A key APPLY set
    /// earlier and still holding that keeps its first `before`.
    pub fn note_key(&mut self, key: &str, set: &str, before: Option<String>) {
        if let Some(k) = self.keys.iter_mut().find(|k| k.key == key) {
            if before.as_deref() != Some(k.set.as_str()) {
                k.before = before;
            }
            k.set = set.to_string();
        } else {
            self.keys.push(KeyRecord {
                key: key.to_string(),
                set: set.to_string(),
                before,
            });
        }
    }

    pub fn note_alias(&mut self, alias: &str, command: &str) {
        if !self.aliases.iter().any(|(a, c)| a == alias && c == command) {
            self.aliases.push((alias.to_string(), command.to_string()));
        }
    }
}

/// Run a line quietly; the host's own error text when it fails.
pub(crate) fn run_quiet(host: &mut dyn HostApi, line: &str) -> Result<(), String> {
    match host.run_command(CommandRequest::RunQuiet { line: line.to_string() }) {
        Ok(outcome) => match outcome.error {
            None => Ok(()),
            Some(e) => Err(e),
        },
        Err(e) if e.contains("not supported") => {
            if host.execute_command(line) {
                Ok(())
            } else {
                Err("the command was not accepted".into())
            }
        }
        Err(e) => Err(e),
    }
}

/// Replace a file's contents through a temporary file and a rename. A link
/// is followed, so the file it points to is the one written, and the
/// file's permissions are kept.
pub fn write_atomic(path: &Path, body: &str) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = target.with_file_name(format!("{name}.bpn-tmp"));
    let result = (|| {
        std::fs::write(&tmp, body)?;
        if let Ok(m) = std::fs::metadata(&target) {
            std::fs::set_permissions(&tmp, m.permissions())?;
        }
        std::fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Failed lines, grouped by the host's reason.
fn failures(failed: &[(String, String)]) -> String {
    let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (what, why) in failed {
        by.entry(why.as_str()).or_default().push(what.as_str());
    }
    by.iter()
        .map(|(why, what)| format!("{} ({why})", what.join(", ")))
        .collect::<Vec<_>>()
        .join("; ")
}

// ── The command ─────────────────────────────────────────────────────────

pub fn run(host: &mut dyn HostApi, args: &str) {
    let words: Vec<String> = args.split_whitespace().map(|w| w.to_ascii_uppercase()).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] | ["LIST"] => list(host),
        ["APPLY"] => apply(host, false),
        ["APPLY", "ALL"] => apply(host, true),
        ["REMOVE"] => remove(host),
        _ => host.push_error("BPNKEYS: use BPNKEYS, BPNKEYS APPLY, BPNKEYS APPLY ALL or BPNKEYS REMOVE"),
    }
}

struct Places {
    settings: Option<PathBuf>,
    pgp: Option<PathBuf>,
    record: Option<PathBuf>,
}

fn places() -> Places {
    let dir = config_dir();
    Places {
        settings: dir.as_ref().map(|d| d.join("settings.json")),
        pgp: dir.as_ref().map(|d| d.join("ocad.pgp")),
        record: dir.map(|d| d.join("bpnkeys.json")),
    }
}

/// The backup of the alias file as it was before the first APPLY.
const BACKUP: &str = "ocad.pgp.bpnkeys-bak";

const ALIAS_SAVE_NOTE: &str = "saving aliases in ALIASEDIT or Customize writes back the list it loaded at start";

fn list(host: &mut dyn HostApi) {
    let p = places();
    let saved = p.settings.as_deref().and_then(read_saved);
    let mut same = Vec::new();
    let mut free = Vec::new();
    let mut kept = Vec::new();
    for key in KEYS {
        match key_state(key, saved.as_ref()) {
            KeyState::Same => same.push(key.label()),
            KeyState::Free => free.push(format!("{} {} ({})", key.label(), key.command, key.what)),
            KeyState::Cleared => kept.push(format!(
                "{} has no command here; you removed {} from it (AutoCAD: {})",
                key.label(),
                key.host_binding().unwrap_or(""),
                key.what
            )),
            KeyState::Taken(c) => kept.push(format!("{} is {c} here (AutoCAD: {})", key.label(), key.what)),
        }
    }
    host.push_output("AutoCAD keys and aliases in OpenCADStudio:");
    host.push_output(&format!(
        "  Keys already as in AutoCAD ({}): {}",
        same.len(),
        same.join(" ")
    ));
    if free.is_empty() {
        host.push_output("  No AutoCAD key is missing.");
    } else {
        host.push_output(&format!("  Keys BPNKEYS APPLY adds ({}):", free.len()));
        for l in &free {
            host.push_output(&format!("    {l}"));
        }
    }
    for t in &kept {
        host.push_output(&format!("  Kept: {t}. BPNKEYS APPLY ALL changes it."));
    }
    host.push_output(&format!("  Not in OpenCADStudio, so no key: {KEYS_NOT_COVERED}."));
    if saved.is_none() {
        host.push_info("  (Your saved shortcuts could not be read, so OpenCADStudio's defaults are shown.)");
    }
    match p.pgp.as_deref().map(std::fs::read_to_string) {
        Some(Ok(body)) => {
            let plan = alias_plan(&parse_pgp(&body));
            host.push_output(&format!(
                "  Command aliases: {} of the {} AutoCAD aliases OpenCADStudio lacked are in your alias file{}.",
                plan.present.len(),
                ALIASES.len(),
                if plan.missing.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; BPNKEYS APPLY adds the other {}: {}",
                        plan.missing.len(),
                        plan.missing.iter().map(|(a, _)| *a).collect::<Vec<_>>().join(" ")
                    )
                }
            ));
            for (a, t) in &plan.other {
                host.push_output(&format!("  Kept your alias {a} = {t}."));
            }
        }
        _ => host.push_info("  The alias file (ocad.pgp) could not be read; ALIASEDIT shows the aliases."),
    }
    host.push_output(&format!("  Not in OpenCADStudio, so no alias: {COMMANDS_NOT_COVERED}."));
    host.push_output("  Change keys in SHORTCUTS (or SHORTCUTS SET CTRL+D DIST); change aliases in ALIASEDIT.");
}

fn save_record(host: &mut dyn HostApi, path: &Path, record: &Record) -> bool {
    match write_atomic(path, &record.to_json()) {
        Ok(()) => true,
        Err(e) => {
            host.push_error(&format!(
                "  Cannot write {}: {e}. BPNKEYS REMOVE will not know what this APPLY changed.",
                path.display()
            ));
            false
        }
    }
}

fn apply(host: &mut dyn HostApi, all: bool) {
    let p = places();
    let Some(record_path) = p.record.clone() else {
        host.push_error("BPNKEYS: OpenCADStudio's settings folder could not be found; nothing was changed.");
        return;
    };
    let mut record = match Record::read(&record_path) {
        Ok(r) => r,
        Err(e) => {
            host.push_error(&format!("BPNKEYS: {e}. Nothing was changed."));
            return;
        }
    };
    let saved = p.settings.as_deref().and_then(read_saved);
    // Keys.
    let mut set = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut changed = Vec::new();
    let mut kept = Vec::new();
    for key in KEYS {
        let state = key_state(key, saved.as_ref());
        let go = match &state {
            KeyState::Same => false,
            KeyState::Free => true,
            KeyState::Cleared | KeyState::Taken(_) => all,
        };
        if !go {
            match &state {
                KeyState::Taken(c) => kept.push(format!("{} ({c})", key.label())),
                KeyState::Cleared => kept.push(format!("{} (cleared by you)", key.label())),
                _ => {}
            }
            continue;
        }
        let before = current(key, saved.as_ref());
        match run_quiet(host, &format!("SHORTCUTS SET {} {}", key.name(), key.command)) {
            Ok(()) => {
                record.note_key(&key.name(), key.command, before);
                match state {
                    KeyState::Taken(c) => changed.push(format!("{} {} (was {c})", key.label(), key.command)),
                    KeyState::Cleared => changed.push(format!("{} {} (was cleared)", key.label(), key.command)),
                    _ => set.push(format!("{} {}", key.label(), key.command)),
                }
            }
            Err(e) => failed.push((key.label(), e)),
        }
    }
    if set.is_empty() && changed.is_empty() && failed.is_empty() {
        host.push_output("BPNKEYS: every AutoCAD key OpenCADStudio has a command for is already set.");
    } else {
        host.push_output(&format!(
            "BPNKEYS: {} AutoCAD key(s) set, saved in your settings:",
            set.len() + changed.len()
        ));
        for s in set.iter().chain(&changed) {
            host.push_output(&format!("  {s}"));
        }
        if !set.is_empty() || !changed.is_empty() {
            host.push_output("  BPNKEYS REMOVE puts these keys back as they were.");
        }
    }
    if !kept.is_empty() {
        host.push_info(&format!(
            "  Kept {}; BPNKEYS APPLY ALL gives them AutoCAD's meaning.",
            kept.join(", ")
        ));
    }
    if !failed.is_empty() {
        host.push_error(&format!("  Not set: {}", failures(&failed)));
    }
    if !save_record(host, &record_path, &record) {
        return;
    }
    // Aliases.
    let Some(pgp) = p.pgp else {
        host.push_error("  The alias file's folder could not be found; no aliases were added.");
        return;
    };
    let body = match std::fs::read_to_string(&pgp) {
        Ok(b) => b,
        Err(e) => {
            host.push_error(&format!(
                "  Cannot read the alias file {}: {e}. No aliases were added.",
                pgp.display()
            ));
            return;
        }
    };
    let plan = alias_plan(&parse_pgp(&body));
    let Some(new_body) = with_aliases(&body, &plan.missing) else {
        host.push_output("  Every AutoCAD alias is already in your alias file.");
        return;
    };
    // The first backup is the user's own file; a later APPLY keeps it.
    let backup = pgp.with_file_name(BACKUP);
    let first_backup = !backup.exists();
    if first_backup {
        if let Err(e) = std::fs::write(&backup, &body) {
            host.push_error(&format!(
                "  Cannot back up {}: {e}. No aliases were added.",
                pgp.display()
            ));
            return;
        }
    }
    for (a, c) in &plan.missing {
        record.note_alias(a, c);
    }
    // Recorded first, so REMOVE can find them even if the alias file is
    // written and this record is not.
    if !save_record(host, &record_path, &record) {
        return;
    }
    if let Err(e) = write_atomic(&pgp, &new_body) {
        host.push_error(&format!(
            "  Cannot write {}: {e}. No aliases were added.",
            pgp.display()
        ));
        return;
    }
    host.push_output(&format!(
        "  {} AutoCAD alias(es) added to {}: {}",
        plan.missing.len(),
        pgp.display(),
        plan.missing
            .iter()
            .map(|(a, c)| format!("{a}={c}"))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    host.push_output(&format!(
        "  {} your alias file as it was before BPNKEYS first changed it is {BACKUP}.",
        if first_backup { "Backed up:" } else { "Kept:" }
    ));
    host.push_output(&format!(
        "  The aliases work once OpenCADStudio starts again. Until then, {ALIAS_SAVE_NOTE}, without them; BPNKEYS APPLY then adds them again."
    ));
}

fn remove(host: &mut dyn HostApi) {
    let p = places();
    let Some(record_path) = p.record.clone() else {
        host.push_error("BPNKEYS REMOVE: OpenCADStudio's settings folder could not be found; nothing was changed.");
        return;
    };
    let mut record = match Record::read(&record_path) {
        Ok(r) => r,
        Err(e) => {
            host.push_error(&format!("BPNKEYS REMOVE: {e}. Nothing was changed."));
            return;
        }
    };
    let saved = p.settings.as_deref().and_then(read_saved);
    let mut back = Vec::new();
    let mut yours = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut keep = Vec::new();
    if saved.is_none() && !record.keys.is_empty() {
        host.push_error(
            "BPNKEYS REMOVE: your saved shortcuts could not be read, so no key was changed; SHORTCUTS shows them.",
        );
        keep = record.keys.clone();
    } else {
        for r in &record.keys {
            let Some(key) = KEYS.iter().find(|k| k.name() == r.key) else {
                continue;
            };
            let now = current(key, saved.as_ref());
            if now.as_deref() != Some(r.set.as_str()) {
                // Changed since APPLY: the user's own now.
                yours.push(key.label());
                continue;
            }
            let line = match &r.before {
                Some(b) => format!("SHORTCUTS SET {} {b}", r.key),
                None => format!("SHORTCUTS CLEAR {}", r.key),
            };
            match run_quiet(host, &line) {
                Ok(()) => back.push(match &r.before {
                    Some(b) => format!("{} {b}", key.label()),
                    None => format!("{} cleared", key.label()),
                }),
                Err(e) => {
                    failed.push((key.label(), e));
                    keep.push(r.clone());
                }
            }
        }
    }
    if record.keys.is_empty() {
        host.push_output("BPNKEYS REMOVE: no key set by BPNKEYS APPLY is on record, so no key was changed.");
    } else {
        host.push_output(&format!(
            "BPNKEYS REMOVE: {} key(s) back as they were before BPNKEYS APPLY{}",
            back.len(),
            if back.is_empty() {
                ".".to_string()
            } else {
                format!(": {}", back.join(", "))
            }
        ));
    }
    if !yours.is_empty() {
        host.push_info(&format!(
            "  Left alone, since they changed after BPNKEYS APPLY: {}",
            yours.join(", ")
        ));
    }
    if !failed.is_empty() {
        host.push_error(&format!("  Not changed: {}", failures(&failed)));
    }
    record.keys = keep;
    // Aliases.
    if let Some(pgp) = p.pgp {
        match std::fs::read_to_string(&pgp) {
            Ok(body) => {
                let (new_body, n) = without_aliases(&body, &record.aliases);
                if n > 0 {
                    match write_atomic(&pgp, &new_body) {
                        Ok(()) => {
                            host.push_output(&format!(
                                "  {n} alias(es) BPNKEYS added were taken out of {}; that takes effect when OpenCADStudio starts again.",
                                pgp.display()
                            ));
                            host.push_output(&format!(
                                "  Until then, {ALIAS_SAVE_NOTE}, with them; BPNKEYS REMOVE then takes them out again."
                            ));
                        }
                        Err(e) => host.push_error(&format!("  Cannot write {}: {e}", pgp.display())),
                    }
                } else {
                    host.push_output("  No alias added by BPNKEYS is in the alias file.");
                }
            }
            Err(e) => host.push_error(&format!("  Cannot read the alias file {}: {e}", pgp.display())),
        }
    }
    // The aliases stay on record: a save in ALIASEDIT before a restart can
    // put them back, and a later REMOVE must still find them.
    save_record(host, &record_path, &record);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_have_no_repeats() {
        let mut keys: Vec<String> = KEYS.iter().map(Key::name).collect();
        keys.sort();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n);
        let mut a: Vec<&str> = ALIASES.iter().map(|(a, _)| *a).collect();
        a.sort();
        let n = a.len();
        a.dedup();
        assert_eq!(a.len(), n);
    }

    #[test]
    fn pgp_reading_matches_the_host() {
        let m = parse_pgp("\u{feff}; c\nL,*LINE\nls , *list ; note\nBAD\nX,*A,B\n-I,  *-INSERT\n");
        assert_eq!(m.get("L").map(String::as_str), Some("LINE"));
        assert_eq!(m.get("LS").map(String::as_str), Some("LIST"));
        assert_eq!(m.get("-I").map(String::as_str), Some("-INSERT"));
        assert!(!m.contains_key("X") && !m.contains_key("BAD"));
    }

    #[test]
    fn aliases_are_appended_once_and_removed_again() {
        let body = "; OpenCADStudio command aliases.\nL,        *LINE\nLS,       *LAYERSTATE\n";
        let plan = alias_plan(&parse_pgp(body));
        assert_eq!(
            plan.other,
            vec![("LS", "LAYERSTATE".to_string())],
            "the user's own LS stays"
        );
        assert_eq!(plan.missing.len(), ALIASES.len() - 1);
        let added = with_aliases(body, &plan.missing).unwrap();
        assert!(added.starts_with(body), "the user's file is kept as it was");
        let m = parse_pgp(&added);
        assert_eq!(m.get("LS").map(String::as_str), Some("LAYERSTATE"));
        assert_eq!(m.get("DTEXT").map(String::as_str), Some("TEXT"));
        assert_eq!(m.get("-H").map(String::as_str), Some("HATCH"));
        assert_eq!(m.get("XB").map(String::as_str), Some("XBIND"));
        // Nothing more to add the second time.
        assert!(with_aliases(&added, &alias_plan(&m).missing).is_none());
        let (back, n) = without_aliases(&added, &[]);
        assert_eq!(n, ALIASES.len() - 1);
        assert_eq!(back, body);
    }

    #[test]
    fn remove_keeps_the_users_blank_lines_and_line_ends() {
        for body in [
            "L,*LINE\n\n\n",
            "L,*LINE\r\nLS,*LAYERSTATE\r\n",
            "\u{feff}; x\nL,*LINE\n",
            "",
        ] {
            let plan = alias_plan(&parse_pgp(body));
            let added = with_aliases(body, &plan.missing).unwrap();
            assert_eq!(without_aliases(&added, &[]).0, body, "{body:?}");
        }
    }

    #[test]
    fn recorded_aliases_go_after_the_host_wrote_the_file_without_tags() {
        // As the host's ALIASEDIT save writes it: sorted, no comments.
        let body = "3P,*3DPOLY\nDTEXT,*MTEXT\nL,*LINE\nXB,*XBIND\n";
        let rec = vec![
            ("3P".to_string(), "3DPOLY".to_string()),
            ("DTEXT".to_string(), "TEXT".to_string()),
            ("XB".to_string(), "XBIND".to_string()),
        ];
        let (back, n) = without_aliases(body, &rec);
        assert_eq!(n, 2);
        // DTEXT now points elsewhere: the user's choice, kept.
        assert_eq!(back, "DTEXT,*MTEXT\nL,*LINE\n");
    }

    fn ctrl(k: &str) -> String {
        format!("{}+{k}", accel())
    }

    fn find(k: &str) -> &'static Key {
        KEYS.iter().find(|x| x.key == k && x.ctrl).unwrap()
    }

    fn saved(rows: &[(&str, &str)], known: Option<&[&str]>) -> Saved {
        Saved {
            bindings: rows.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            known: known.unwrap_or(&[]).iter().map(|k| k.to_string()).collect(),
        }
    }

    /// Every key name OpenCADStudio binds out of the box (as far as `KEYS` goes).
    fn host_default_names() -> Vec<String> {
        KEYS.iter()
            .filter(|k| k.host_binding().is_some())
            .map(Key::name)
            .collect()
    }

    #[test]
    fn key_states() {
        let s = saved(
            &[(&ctrl("F"), "FIND"), (&ctrl("1"), "PROPERTIES"), (&ctrl("D"), "DIST")],
            None,
        );
        assert_eq!(key_state(find("F"), Some(&s)), KeyState::Taken("FIND".into()));
        assert_eq!(key_state(find("1"), Some(&s)), KeyState::Same);
        assert_eq!(key_state(find("D"), Some(&s)), KeyState::Taken("DIST".into()));
        assert_eq!(key_state(find("2"), Some(&s)), KeyState::Free);
        // Without known_defaults the host fills in its defaults: Ctrl+Q quits.
        assert_eq!(key_state(find("Q"), Some(&s)), KeyState::Same);
        // Without the settings file the host's defaults are assumed.
        assert_eq!(key_state(find("F"), None), KeyState::Taken("FIND".into()));
        assert_eq!(key_state(find("1"), None), KeyState::Same);
        assert_eq!(key_state(find("2"), None), KeyState::Free);
        assert_eq!(
            find("SHIFT+P").label(),
            format!("{}+Shift+P", if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" })
        );
    }

    #[test]
    fn a_default_key_the_user_cleared_is_theirs() {
        let names = host_default_names();
        let known: Vec<&str> = names.iter().map(String::as_str).collect();
        // The user removed Ctrl+Q and Ctrl+F in SHORTCUTS; the host saved the
        // table without them, with every default offered.
        let rows: Vec<(String, String)> = KEYS
            .iter()
            .filter(|k| k.key != "Q" && k.key != "F")
            .filter_map(|k| Some((k.name(), k.host_binding()?.to_string())))
            .collect();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let s = saved(&rows, Some(&known));
        assert_eq!(key_state(find("Q"), Some(&s)), KeyState::Cleared);
        assert_eq!(key_state(find("F"), Some(&s)), KeyState::Cleared);
        assert_eq!(key_state(find("2"), Some(&s)), KeyState::Free);
        assert_eq!(key_state(find("S"), Some(&s)), KeyState::Same);
        // A default the table was never offered is filled in, as the host does.
        let fewer: Vec<&str> = known.iter().copied().filter(|k| *k != ctrl("Q")).collect();
        let s = saved(&rows, Some(&fewer));
        assert_eq!(key_state(find("Q"), Some(&s)), KeyState::Same);
    }

    #[test]
    fn the_record_keeps_what_was_there_first() {
        let mut r = Record::default();
        r.note_key("CTRL+F", "TOGGLEOSNAP", Some("FIND".into()));
        // A second APPLY over its own value keeps the first before.
        r.note_key("CTRL+F", "TOGGLEOSNAP", Some("TOGGLEOSNAP".into()));
        assert_eq!(r.keys[0].before.as_deref(), Some("FIND"));
        // The user set the key again in between: that is what comes back.
        r.note_key("CTRL+F", "TOGGLEOSNAP", Some("LINE".into()));
        assert_eq!(r.keys[0].before.as_deref(), Some("LINE"));
        r.note_key("CTRL+2", "ADCENTER", None);
        r.note_alias("3P", "3DPOLY");
        r.note_alias("3P", "3DPOLY");
        let dir = std::env::temp_dir().join(format!("bpnkeys-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("bpnkeys.json");
        assert_eq!(
            Record::read(&p).unwrap(),
            Record::default(),
            "no file: nothing on record"
        );
        write_atomic(&p, &r.to_json()).unwrap();
        let back = Record::read(&p).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.aliases.len(), 1);
        std::fs::write(&p, "{broken").unwrap();
        assert!(Record::read(&p).is_err(), "a broken record stops the command");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn writing_follows_a_link_and_keeps_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bpnkeys-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let real = dir.join("dotfiles").join("ocad.pgp");
        std::fs::write(&real, "L,*LINE\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.join("ocad.pgp");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_atomic(&link, "L,*LINE\nLS,*LIST\n").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "L,*LINE\nLS,*LIST\n");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(
            std::fs::read_dir(dir.join("dotfiles")).unwrap().count(),
            1,
            "no temp file left"
        );
        // A failed write leaves no temp file behind.
        let missing = dir.join("gone").join("ocad.pgp");
        assert!(write_atomic(&missing, "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn config_folder_is_found_as_the_host_finds_it() {
        // No other unit test reads these variables.
        let old = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", "/cfg");
        assert_eq!(config_dir(), Some(PathBuf::from("/cfg/OpenCADStudio")));
        // Set but empty: the host uses it as it is, a folder relative to
        // where it was started.
        std::env::set_var("XDG_CONFIG_HOME", "");
        assert_eq!(config_dir(), Some(PathBuf::from("OpenCADStudio")));
        match old {
            Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
    }

    #[test]
    fn settings_file_is_read() {
        let dir = std::env::temp_dir().join(format!("bpnkeys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        std::fs::write(
            &p,
            r#"{"theme":"x","shortcuts":{"bindings":{"ctrl+f":"find","F3":"TOGGLEOSNAP"},"known_defaults":["CTRL+Q"]}}"#,
        )
        .unwrap();
        let s = read_saved(&p).unwrap();
        assert_eq!(s.bindings.get("CTRL+F").map(String::as_str), Some("FIND"));
        assert!(s.known.contains("CTRL+Q"));
        std::fs::write(&p, "not json").unwrap();
        assert!(read_saved(&p).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
