//! Per-drawing settings, kept in the drawing itself as an XRecord
//! (`BPN` dictionary, record `SETTINGS`), so they travel with the DWG/DXF.
//!
//! Each entry is a group-code-1 string `key=value`; layer overrides are
//! stored one per entry as `layer=role,name,color,linetype,description`.

use bpn_core::layers::LayerStandard;
use bpn_core::tm3::Tm3Zone;
use ocs_plugin_api::host::{HostApi, XRecordEntry, XRecordValue};

pub const DICT: &[&str] = &["BPN"];
pub const RECORD: &str = "SETTINGS";

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The drawing's TM-3 zone; drawing units are metres in that zone.
    pub zone: Option<Tm3Zone>,
    /// Annotation text height in drawing units (metres).
    pub text_height: f64,
    /// Decimals for distances and areas.
    pub decimals: usize,
    /// Write `12,34` (Indonesian) instead of `12.34`.
    pub decimal_comma: bool,
    /// Gap / sliver tolerance for BPNCHECK and BPNCLEAN.
    pub gap_tol: f64,
    /// Coincidence tolerance.
    pub eps: f64,
    /// Area code that starts every NIB.
    pub nib_prefix: String,
    /// Width of the running number in a NIB.
    pub nib_width: usize,
    /// BPNLABEL also writes latitude/longitude.
    pub label_latlon: bool,
    /// Layer overrides, as CSV lines (see `LayerStandard::apply_csv`).
    pub layer_overrides: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            zone: None,
            text_height: 1.0,
            decimals: 2,
            decimal_comma: true,
            gap_tol: 0.05,
            eps: bpn_core::topology::DEFAULT_EPS,
            nib_prefix: String::new(),
            nib_width: 5,
            label_latlon: false,
            layer_overrides: Vec::new(),
        }
    }
}

/// Keys `BPNSET` understands, with a one-line description.
pub const KEYS: &[(&str, &str)] = &[
    ("ZONE", "TM-3 zone, e.g. 48.2 (same as BPNZONE)"),
    ("TEXT_HEIGHT", "annotation text height in metres (default 1.0)"),
    ("DECIMALS", "decimals for distances and areas (default 2)"),
    ("DECIMAL_COMMA", "ON writes 12,34; OFF writes 12.34 (default ON)"),
    ("GAP_TOL", "gap/sliver tolerance in metres (default 0.05)"),
    ("EPS", "coincidence tolerance in metres (default 0.002)"),
    (
        "NIB_PREFIX",
        "area code digits that start every new NIB (NONE clears it)",
    ),
    ("NIB_WIDTH", "digits in the NIB running number (default 5)"),
    ("LABEL_LATLON", "ON adds latitude/longitude to BPNLABEL (default OFF)"),
];

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_uppercase().as_str() {
        "1" | "ON" | "YES" | "Y" | "TRUE" | "YA" => Some(true),
        "0" | "OFF" | "NO" | "N" | "FALSE" | "TIDAK" => Some(false),
        _ => None,
    }
}

fn parse_num(v: &str) -> Option<f64> {
    v.trim().replace(',', ".").parse::<f64>().ok().filter(|x| x.is_finite())
}

impl Settings {
    /// Set one key from text. Returns a confirmation line or an error.
    pub fn set(&mut self, key: &str, value: &str) -> Result<String, String> {
        let key = key.trim().to_ascii_uppercase();
        let value = value.trim();
        match key.as_str() {
            "ZONE" => {
                let z = Tm3Zone::parse(value)
                    .ok_or_else(|| format!("'{value}' is not a TM-3 zone in Indonesia (46.2 … 54.1)"))?;
                self.zone = Some(z);
                Ok(format!("Zone set to TM-3 {z} (EPSG:{})", z.epsg()))
            }
            "TEXT_HEIGHT" => {
                let v = parse_num(value)
                    .filter(|v| *v > 0.0)
                    .ok_or("TEXT_HEIGHT needs a positive number")?;
                self.text_height = v;
                Ok(format!("Text height {v} m"))
            }
            "DECIMALS" => {
                let v = value
                    .parse::<usize>()
                    .ok()
                    .filter(|v| *v <= 6)
                    .ok_or("DECIMALS needs 0 … 6")?;
                self.decimals = v;
                Ok(format!("{v} decimals"))
            }
            "DECIMAL_COMMA" => {
                self.decimal_comma = parse_bool(value).ok_or("DECIMAL_COMMA needs ON or OFF")?;
                Ok(format!(
                    "Decimal comma {}",
                    if self.decimal_comma { "on" } else { "off" }
                ))
            }
            "GAP_TOL" => {
                let v = parse_num(value)
                    .filter(|v| *v > 0.0 && *v < 10.0)
                    .ok_or("GAP_TOL needs a number of metres, e.g. 0.05")?;
                self.gap_tol = v;
                Ok(format!("Gap tolerance {v} m"))
            }
            "EPS" => {
                let v = parse_num(value)
                    .filter(|v| *v > 0.0 && *v < 0.1)
                    .ok_or("EPS needs a small number of metres, e.g. 0.002")?;
                self.eps = v;
                Ok(format!("Coincidence tolerance {v} m"))
            }
            "NIB_PREFIX" => {
                // NONE or "" clears it.
                let value = if value.eq_ignore_ascii_case("NONE") || value == "\"\"" || value == "''" {
                    ""
                } else {
                    value
                };
                let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.is_empty() && !value.is_empty() {
                    return Err("NIB_PREFIX needs digits".into());
                }
                self.nib_prefix = digits.clone();
                if digits.is_empty() {
                    Ok("NIB prefix cleared".into())
                } else {
                    Ok(format!("NIB prefix '{digits}'"))
                }
            }
            "NIB_WIDTH" => {
                let v = value
                    .parse::<usize>()
                    .ok()
                    .filter(|v| (1..=12).contains(v))
                    .ok_or("NIB_WIDTH needs 1 … 12")?;
                self.nib_width = v;
                Ok(format!("NIB running number has {v} digits"))
            }
            "LABEL_LATLON" => {
                self.label_latlon = parse_bool(value).ok_or("LABEL_LATLON needs ON or OFF")?;
                Ok(format!(
                    "Latitude/longitude labels {}",
                    if self.label_latlon { "on" } else { "off" }
                ))
            }
            _ => Err(format!("Unknown setting '{key}'. Type BPNSET to list them.")),
        }
    }

    /// One line per setting, for BPNSET with no arguments.
    pub fn describe(&self) -> Vec<String> {
        let zone = match self.zone {
            Some(z) => format!("{z} (EPSG:{}, CM {}°E)", z.epsg(), z.central_meridian()),
            None => "not set".into(),
        };
        let mut out = vec![
            format!("ZONE          {zone}"),
            format!("TEXT_HEIGHT   {}", self.text_height),
            format!("DECIMALS      {}", self.decimals),
            format!("DECIMAL_COMMA {}", if self.decimal_comma { "ON" } else { "OFF" }),
            format!("GAP_TOL       {}", self.gap_tol),
            format!("EPS           {}", self.eps),
            format!(
                "NIB_PREFIX    {}",
                if self.nib_prefix.is_empty() {
                    "(not set)"
                } else {
                    &self.nib_prefix
                }
            ),
            format!("NIB_WIDTH     {}", self.nib_width),
            format!("LABEL_LATLON  {}", if self.label_latlon { "ON" } else { "OFF" }),
        ];
        if !self.layer_overrides.is_empty() {
            out.push(format!(
                "LAYERS        {} override(s) from BPNLAYERS",
                self.layer_overrides.len()
            ));
        }
        out
    }

    pub fn layers(&self) -> LayerStandard {
        let mut std = LayerStandard::default();
        if !self.layer_overrides.is_empty() {
            let _ = std.apply_csv(&self.layer_overrides.join("\n"));
        }
        std
    }

    pub fn to_entries(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(z) = self.zone {
            out.push(format!("zone={z}"));
        }
        out.push(format!("text_height={}", self.text_height));
        out.push(format!("decimals={}", self.decimals));
        out.push(format!(
            "decimal_comma={}",
            if self.decimal_comma { "on" } else { "off" }
        ));
        out.push(format!("gap_tol={}", self.gap_tol));
        out.push(format!("eps={}", self.eps));
        out.push(format!("nib_prefix={}", self.nib_prefix));
        out.push(format!("nib_width={}", self.nib_width));
        out.push(format!("label_latlon={}", if self.label_latlon { "on" } else { "off" }));
        for l in &self.layer_overrides {
            out.push(format!("layer={l}"));
        }
        out
    }

    /// Read back what `to_entries` wrote. Unknown or bad entries are skipped,
    /// so a drawing saved by a newer version still opens.
    pub fn from_entries<'a>(entries: impl IntoIterator<Item = &'a str>) -> Settings {
        let mut s = Settings::default();
        for e in entries {
            let Some((k, v)) = e.split_once('=') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case("layer") {
                s.layer_overrides.push(v.to_string());
            } else if k.trim().eq_ignore_ascii_case("nib_prefix") && v.trim().is_empty() {
                s.nib_prefix.clear();
            } else {
                let _ = s.set(k, v);
            }
        }
        s
    }

    pub fn load(host: &dyn HostApi) -> Settings {
        match host.read_xrecord(DICT, RECORD) {
            Ok(entries) => {
                let strings: Vec<String> = entries
                    .into_iter()
                    .filter_map(|e| match e.value {
                        XRecordValue::String(s) => Some(s),
                        _ => None,
                    })
                    .collect();
                Settings::from_entries(strings.iter().map(String::as_str))
            }
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self, host: &mut dyn HostApi) -> Result<(), String> {
        let entries = || {
            self.to_entries()
                .into_iter()
                .map(|s| XRecordEntry::new(1, XRecordValue::String(s)))
                .collect::<Vec<_>>()
        };
        match host.update_xrecord(DICT, RECORD, entries()) {
            Ok(_) => Ok(()),
            Err(_) => host.create_xrecord(DICT, RECORD, entries()).map(|_| ()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings::default();
        s.set("zone", "48.2").unwrap();
        s.set("text_height", "0,8").unwrap();
        s.set("decimal_comma", "off").unwrap();
        s.set("nib_prefix", "10.05.01").unwrap();
        s.layer_overrides.push("parcel,PERSIL,3,CONTINUOUS,Bidang".into());
        let back = Settings::from_entries(s.to_entries().iter().map(String::as_str));
        assert_eq!(back, s);
        assert_eq!(back.nib_prefix, "100501");
        assert_eq!(back.layers().name(bpn_core::layers::LayerRole::Parcel), "PERSIL");
    }

    #[test]
    fn nib_prefix_can_be_cleared() {
        let mut s = Settings::default();
        s.set("nib_prefix", "100501").unwrap();
        for clear in ["NONE", "none", "\"\"", "''"] {
            s.set("nib_prefix", "100501").unwrap();
            assert_eq!(s.set("nib_prefix", clear).unwrap(), "NIB prefix cleared");
            assert_eq!(s.nib_prefix, "");
            let back = Settings::from_entries(s.to_entries().iter().map(String::as_str));
            assert_eq!(back.nib_prefix, "");
        }
        assert!(s.set("nib_prefix", "abc").is_err());
    }

    #[test]
    fn bad_values_are_refused() {
        let mut s = Settings::default();
        assert!(s.set("zone", "47.9").is_err());
        assert!(s.set("text_height", "-1").is_err());
        assert!(s.set("nope", "1").is_err());
        assert_eq!(s, Settings::default());
    }
}
