//! BPNKEYS: AutoCAD's keyboard shortcuts and command aliases.
//!
//! OpenCADStudio already has most of them: F1 to F12, the usual Ctrl keys
//! and 183 AutoCAD-style aliases in its `ocad.pgp`. This fills the gaps
//! from AutoCAD's defaults with commands OpenCADStudio has: the free Ctrl
//! keys through the host's own `SHORTCUTS SET` (which saves them in its
//! settings), and the missing aliases appended to the user's `ocad.pgp`,
//! each line tagged `; BPNKEYS` so `BPNKEYS REMOVE` can take them out again.

use std::collections::BTreeMap;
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
    ("UNISOLATE", "UNISOLATEOBJECTS"),
    ("-V", "-VIEW"),
];

/// AutoCAD commands with no OpenCADStudio command, so no alias or key can
/// reach them yet.
pub const COMMANDS_NOT_COVERED: &str =
    "CHANGE (-CH), XBIND (XB), MATCHCELL, RECOVER, REINIT, CUSTOMIZE, TIME, STATUS, DDVPOINT (VP), DDGRIPS (GR), UCSMAN (UC)";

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
    } else if let Some(d) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        PathBuf::from(d)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".config")
    };
    Some(base.join("OpenCADStudio"))
}

/// The saved shortcut table, if the settings file can be read.
pub fn read_bindings(settings_json: &Path) -> Option<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(settings_json).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let b = v.get("shortcuts")?.get("bindings")?.as_object()?;
    Some(
        b.iter()
            .filter_map(|(k, v)| Some((k.to_ascii_uppercase(), v.as_str()?.to_ascii_uppercase())))
            .collect(),
    )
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

/// The alias file without the lines BPNKEYS added, and how many went.
pub fn without_aliases(body: &str) -> (String, usize) {
    let mut removed = 0;
    let mut out = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        let t = line.trim_end();
        if t.ends_with(TAG) || t.starts_with("; AutoCAD aliases added by the BPN plugin") {
            if t.ends_with(TAG) {
                removed += 1;
            }
            continue;
        }
        out.push_str(line);
    }
    // Drop the blank line the block started with.
    while out.ends_with("\n\n") {
        out.pop();
    }
    (out, removed)
}

/// What each key needs, given the saved table (`None`: unreadable, so the
/// host's defaults are assumed).
#[derive(Debug, PartialEq)]
pub enum KeyState {
    /// Already does what AutoCAD's key does.
    Same,
    /// Nothing there: APPLY sets it.
    Free,
    /// Something else there: only APPLY ALL changes it.
    Taken(String),
}

pub fn key_state(key: &Key, bindings: Option<&BTreeMap<String, String>>) -> KeyState {
    let now = match bindings {
        Some(b) => b.get(&key.name()).cloned(),
        None => key.host_default.map(str::to_string).or_else(|| {
            // Without the file, the keys the host binds out of the box
            // are the ones that are not free in the table above.
            (!matches!(
                key.key,
                "2" | "3" | "4" | "8" | "B" | "D" | "E" | "G" | "J" | "L" | "M" | "U" | "SHIFT+P"
            ))
            .then(|| key.command.to_string())
        }),
    };
    match now {
        Some(c) if c == key.command => KeyState::Same,
        Some(c) => KeyState::Taken(c),
        None => KeyState::Free,
    }
}

fn run_quiet(host: &mut dyn HostApi, line: &str) -> bool {
    match host.run_command(CommandRequest::RunQuiet { line: line.to_string() }) {
        Ok(outcome) => outcome.error.is_none(),
        Err(e) if e.contains("not supported") => host.execute_command(line),
        Err(_) => false,
    }
}

fn write_atomic(path: &Path, body: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("pgp.bpn-tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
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
}

fn places() -> Places {
    let dir = config_dir();
    Places {
        settings: dir.as_ref().map(|d| d.join("settings.json")),
        pgp: dir.map(|d| d.join("ocad.pgp")),
    }
}

fn list(host: &mut dyn HostApi) {
    let p = places();
    let bindings = p.settings.as_deref().and_then(read_bindings);
    let mut same = Vec::new();
    let mut free = Vec::new();
    let mut taken = Vec::new();
    for key in KEYS {
        match key_state(key, bindings.as_ref()) {
            KeyState::Same => same.push(key.label()),
            KeyState::Free => free.push(format!("{} {} ({})", key.label(), key.command, key.what)),
            KeyState::Taken(c) => taken.push(format!("{} is {c} here (AutoCAD: {})", key.label(), key.what)),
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
    for t in &taken {
        host.push_output(&format!("  Kept: {t}. BPNKEYS APPLY ALL changes it."));
    }
    host.push_output(&format!("  Not in OpenCADStudio, so no key: {KEYS_NOT_COVERED}."));
    if bindings.is_none() {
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

fn apply(host: &mut dyn HostApi, all: bool) {
    let p = places();
    let bindings = p.settings.as_deref().and_then(read_bindings);
    // Keys.
    let mut set = Vec::new();
    let mut failed = Vec::new();
    let mut changed = Vec::new();
    let mut kept = Vec::new();
    for key in KEYS {
        let state = key_state(key, bindings.as_ref());
        let go = match &state {
            KeyState::Same => false,
            KeyState::Free => true,
            KeyState::Taken(_) => all,
        };
        if let (KeyState::Taken(c), false) = (&state, all) {
            kept.push(format!("{} ({c})", key.label()));
        }
        if !go {
            continue;
        }
        if run_quiet(host, &format!("SHORTCUTS SET {} {}", key.name(), key.command)) {
            match state {
                KeyState::Taken(c) => changed.push(format!(
                    "{} {} (was {c}; SHORTCUTS SET {} {c} puts it back)",
                    key.label(),
                    key.command,
                    key.name()
                )),
                _ => set.push(format!("{} {}", key.label(), key.command)),
            }
        } else {
            failed.push(key.label());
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
    }
    if !kept.is_empty() {
        host.push_info(&format!(
            "  Kept {}; BPNKEYS APPLY ALL gives them AutoCAD's meaning.",
            kept.join(", ")
        ));
    }
    if !failed.is_empty() {
        host.push_error(&format!(
            "  This OpenCADStudio build did not take: {}",
            failed.join(", ")
        ));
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
    let backup = pgp.with_extension("pgp.bak");
    if let Err(e) = std::fs::write(&backup, &body) {
        host.push_error(&format!(
            "  Cannot back up {}: {e}. No aliases were added.",
            pgp.display()
        ));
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
        "  {} AutoCAD alias(es) added to {} (the old file is {}): {}",
        plan.missing.len(),
        pgp.display(),
        backup
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        plan.missing
            .iter()
            .map(|(a, c)| format!("{a}={c}"))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    host.push_output(
        "  The aliases work once OpenCADStudio starts again. Until then, leave ALIASEDIT's Apply alone: it saves the list loaded at start.",
    );
}

fn remove(host: &mut dyn HostApi) {
    let p = places();
    let bindings = p.settings.as_deref().and_then(read_bindings);
    let mut cleared = Vec::new();
    for key in KEYS {
        if key_state(key, None) != KeyState::Free && key.host_default.is_none() {
            continue; // OpenCADStudio's own key: never touched.
        }
        let now = bindings.as_ref().and_then(|b| b.get(&key.name()).cloned());
        if now.as_deref() != Some(key.command) {
            continue;
        }
        let line = match key.host_default {
            Some(d) => format!("SHORTCUTS SET {} {d}", key.name()),
            None => format!("SHORTCUTS CLEAR {}", key.name()),
        };
        if run_quiet(host, &line) {
            cleared.push(key.label());
        }
    }
    host.push_output(&format!(
        "BPNKEYS REMOVE: {} key(s) back to OpenCADStudio's own{}",
        cleared.len(),
        if cleared.is_empty() {
            ".".to_string()
        } else {
            format!(": {}", cleared.join(" "))
        }
    ));
    if let Some(pgp) = p.pgp {
        if let Ok(body) = std::fs::read_to_string(&pgp) {
            let (new_body, n) = without_aliases(&body);
            if n > 0 {
                match write_atomic(&pgp, &new_body) {
                    Ok(()) => host.push_output(&format!(
                        "  {n} alias(es) BPNKEYS added were taken out of {}; that takes effect when OpenCADStudio starts again.",
                        pgp.display()
                    )),
                    Err(e) => host.push_error(&format!("  Cannot write {}: {e}", pgp.display())),
                }
            } else {
                host.push_output("  No alias added by BPNKEYS is in the alias file.");
            }
        }
    }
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
        // Nothing more to add the second time.
        assert!(with_aliases(&added, &alias_plan(&m).missing).is_none());
        let (back, n) = without_aliases(&added);
        assert_eq!(n, ALIASES.len() - 1);
        assert_eq!(back, body);
    }

    #[test]
    fn key_states() {
        let mut b = BTreeMap::new();
        let ctrl = |k: &str| format!("{}+{k}", accel());
        b.insert(ctrl("F"), "FIND".to_string());
        b.insert(ctrl("1"), "PROPERTIES".to_string());
        b.insert(ctrl("D"), "DIST".to_string());
        let find = |k: &str| KEYS.iter().find(|x| x.key == k && x.ctrl).unwrap();
        assert_eq!(key_state(find("F"), Some(&b)), KeyState::Taken("FIND".into()));
        assert_eq!(key_state(find("1"), Some(&b)), KeyState::Same);
        assert_eq!(key_state(find("D"), Some(&b)), KeyState::Taken("DIST".into()));
        assert_eq!(key_state(find("2"), Some(&b)), KeyState::Free);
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
    fn settings_file_is_read() {
        let dir = std::env::temp_dir().join(format!("bpnkeys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        std::fs::write(
            &p,
            r#"{"theme":"x","shortcuts":{"bindings":{"ctrl+f":"find","F3":"TOGGLEOSNAP"}}}"#,
        )
        .unwrap();
        let b = read_bindings(&p).unwrap();
        assert_eq!(b.get("CTRL+F").map(String::as_str), Some("FIND"));
        std::fs::write(&p, "not json").unwrap();
        assert!(read_bindings(&p).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
