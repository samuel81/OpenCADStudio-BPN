//! Interactive steps: prompts for typed values, coordinate labels, the
//! coordinate table, and survey plotting (polar, orthogonal, trilateration).
//!
//! These run without a `HostApi` (the host calls them between inputs), so
//! everything they need — layer names, settings, the zone — is handed to
//! them when they start, and what they draw goes back as committed entities.

use crate::doc;
use bpn_core::annotate::{self, format_metres};
use bpn_core::geom::{Pt, Ring};
use bpn_core::survey::{self, Side};
use bpn_core::tm3::{format_dms, Tm3Zone};
use ocs_plugin_api::host::{CommandStep, EntityType, InteractiveCommand, InteractiveInputKind};

/// Ask for one line of text, then run `verb <text>` as a command.
pub struct AskText {
    pub prompt: String,
    pub verb: &'static str,
    pub quote: bool,
}

impl InteractiveCommand for AskText {
    fn prompt(&self) -> String {
        self.prompt.clone()
    }
    fn on_point(&mut self, _pt: [f64; 3]) -> CommandStep {
        CommandStep::NeedPoint
    }
    fn input_kind(&self) -> InteractiveInputKind {
        InteractiveInputKind::FreeText
    }
    fn on_text_input(&mut self, text: &str) -> CommandStep {
        let t = text.trim();
        if t.is_empty() {
            return CommandStep::Cancel;
        }
        if self.quote {
            CommandStep::Dispatch(format!("{} \"{}\"", self.verb, t.trim_matches('"')))
        } else {
            CommandStep::Dispatch(format!("{} {}", self.verb, t))
        }
    }
    fn on_enter(&mut self) -> CommandStep {
        CommandStep::Cancel
    }
}

/// What an annotation needs to know, copied from the settings.
#[derive(Clone)]
pub struct Style {
    pub height: f64,
    pub decimals: usize,
    pub comma: bool,
}

// ── BPNLABEL ────────────────────────────────────────────────────────────

/// Click points; each gets a short leader and its X/Y (and lat/long).
pub struct CoordLabel {
    pub layer: String,
    pub style: Style,
    pub zone: Option<Tm3Zone>,
    pub latlon: bool,
}

impl InteractiveCommand for CoordLabel {
    fn prompt(&self) -> String {
        "BPNLABEL  Pick a point to label [Enter to finish]:".into()
    }
    fn on_point(&mut self, pt: [f64; 3]) -> CommandStep {
        let h = self.style.height;
        let p = Pt::new(pt[0], pt[1]);
        let elbow = Pt::new(p.x + 1.5 * h, p.y + 1.5 * h);
        let mut lines = vec![
            format!("X = {}", format_metres(p.x, 3, self.style.comma)),
            format!("Y = {}", format_metres(p.y, 3, self.style.comma)),
        ];
        if self.latlon {
            if let Some(z) = self.zone {
                let (lat, lon) = z.projection().inverse(p.x, p.y);
                lines.push(format_dms(lat, 'N', 'S', 3));
                lines.push(format_dms(lon, 'E', 'W', 3));
            }
        }
        let width = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64 * 0.75 * h;
        let mut out: Vec<EntityType> = vec![doc::polyline(
            &self.layer,
            &[p, elbow, Pt::new(elbow.x + width, elbow.y)],
            false,
        )];
        for (k, l) in lines.iter().enumerate() {
            let base = Pt::new(
                elbow.x + 0.3 * h,
                elbow.y + 0.4 * h - k as f64 * 1.6 * h + (lines.len() as f64 - 1.0) * 1.6 * h,
            );
            out.push(doc::text_left(&self.layer, base, h, l));
        }
        CommandStep::CommitMany(out)
    }
    fn on_enter(&mut self) -> CommandStep {
        CommandStep::Done
    }
}

// ── BPNTABEL ────────────────────────────────────────────────────────────

/// Place the coordinate table of one parcel.
pub struct CoordTable {
    pub layer: String,
    pub style: Style,
    pub ring: Ring,
}

impl CoordTable {
    pub fn entities(&self, top_left: Pt) -> Vec<EntityType> {
        let h = self.style.height;
        let rows = annotate::coordinate_rows(&self.ring, 1);
        let mut out: Vec<EntityType> =
            annotate::coordinate_table(&rows, top_left, h, self.style.decimals, self.style.comma)
                .into_iter()
                .map(|p| doc::text_ml(&self.layer, p.at, h, &p.text))
                .collect();
        // Grid: one line per row boundary and per column boundary.
        let row_h = h * 1.8;
        let left = top_left.x - 0.6 * h;
        let right = top_left.x + 48.0 * h;
        let n = rows.len() + 1;
        let bottom = top_left.y - row_h * n as f64;
        for r in 0..=n {
            let y = top_left.y - row_h * r as f64;
            out.push(doc::line(&self.layer, Pt::new(left, y), Pt::new(right, y)));
        }
        for x in [
            left,
            top_left.x + 3.4 * h,
            top_left.x + 19.4 * h,
            top_left.x + 35.4 * h,
            right,
        ] {
            out.push(doc::line(&self.layer, Pt::new(x, top_left.y), Pt::new(x, bottom)));
        }
        out
    }
}

impl InteractiveCommand for CoordTable {
    fn prompt(&self) -> String {
        "BPNTABEL  Pick the top-left corner of the coordinate table:".into()
    }
    fn on_point(&mut self, pt: [f64; 3]) -> CommandStep {
        CommandStep::CommitManyAndEnd(self.entities(Pt::new(pt[0], pt[1])))
    }
    fn on_enter(&mut self) -> CommandStep {
        CommandStep::Cancel
    }
}

// ── Survey plotting ─────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    /// Station, backsight (or Enter for azimuths), then "angle distance".
    Polar,
    /// Baseline A→B, then "chainage offset" (offset right of A→B positive).
    Ortho,
    /// Two known points, then "distA distB [L|R]".
    Tri,
}

pub struct Survey {
    pub method: Method,
    pub point_layer: String,
    pub name_layer: String,
    pub height: f64,
    pub prefix: String,
    pub next_number: u32,
    a: Option<Pt>,
    b: Option<Pt>,
    /// For polar: the user chose azimuths (no backsight).
    azimuth_mode: bool,
    last_message: Option<String>,
}

impl Survey {
    pub fn new(method: Method, point_layer: String, name_layer: String, height: f64) -> Self {
        Survey {
            method,
            point_layer,
            name_layer,
            height,
            prefix: "P".into(),
            next_number: 1,
            a: None,
            b: None,
            azimuth_mode: false,
            last_message: None,
        }
    }

    fn reading(&self) -> bool {
        self.a.is_some() && (self.b.is_some() || self.azimuth_mode)
    }

    fn name_tag(&self) -> &'static str {
        match self.method {
            Method::Polar => "BPNPOLAR",
            Method::Ortho => "BPNORTHO",
            Method::Tri => "BPNTRI",
        }
    }

    /// Work out the point from one typed reading.
    pub fn solve(&self, text: &str) -> Result<(Pt, Option<String>), String> {
        let a = self.a.ok_or("no station yet")?;
        let mut f: Vec<&str> = text.split_whitespace().collect();
        let num = |s: &str| s.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite());
        match self.method {
            Method::Polar => {
                if f.len() < 2 {
                    return Err("type: angle distance [name], e.g. 45°30'15\" 25.40".into());
                }
                // "45 30 15 25.40": degrees, minutes and seconds typed with
                // spaces. Four leading numbers can only mean that (a name
                // after the distance would be the third value).
                let spaced_dms = f.len() >= 4
                    && f[..4].iter().all(|t| num(t).is_some())
                    && f[1..3].iter().all(|t| num(t).is_some_and(|v| (0.0..60.0).contains(&v)));
                // "45 30 25.40" could be 45°30' at 25.40 m, or 45° at 30 m
                // named "25.40". Refuse rather than guess: a whole number of
                // degrees followed by a possible minutes value and a third
                // number.
                let whole = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
                if !spaced_dms
                    && f.len() == 3
                    && whole(f[0])
                    && f[1..].iter().all(|t| num(t).is_some())
                    && num(f[1]).is_some_and(|v| (0.0..60.0).contains(&v))
                {
                    return Err(format!(
                        "'{}' could be degrees and minutes or angle, distance and name; type the angle as one word, e.g. {}-{} or {}°{}' for degrees and minutes, then the distance",
                        text.trim(),
                        f[0],
                        f[1],
                        f[0],
                        f[1]
                    ));
                }
                let (angle_text, rest) = if spaced_dms {
                    (f[..3].join(" "), &f[3..])
                } else {
                    (f[0].to_string(), &f[1..])
                };
                if rest.len() > 2 {
                    return Err(format!(
                        "too many values in '{}'; type: angle distance [name], e.g. 45°30'15\" 25.40 or 45-30-15 25.40",
                        text.trim()
                    ));
                }
                let ang = survey::parse_angle(&angle_text).ok_or_else(|| format!("'{angle_text}' is not an angle"))?;
                let d = num(rest[0])
                    .filter(|d| *d > 0.0)
                    .ok_or_else(|| format!("'{}' is not a distance", rest[0]))?;
                let p = match (self.azimuth_mode, self.b) {
                    (true, _) | (_, None) => survey::polar(a, ang, d),
                    (false, Some(b)) => survey::polar_from_backsight(a, b, ang, d),
                };
                Ok((p, rest.get(1).map(|s| s.to_string())))
            }
            Method::Ortho => {
                let b = self.b.ok_or("no baseline end yet")?;
                if f.len() < 2 {
                    return Err("type: chainage offset [name]; offset is positive to the right of the baseline".into());
                }
                if f.len() > 3 {
                    return Err(format!(
                        "too many values in '{}'; type: chainage offset [name]",
                        text.trim()
                    ));
                }
                let ch = num(f[0]).ok_or_else(|| format!("'{}' is not a chainage", f[0]))?;
                let off = num(f[1]).ok_or_else(|| format!("'{}' is not an offset", f[1]))?;
                let p = survey::orthogonal(a, b, ch, off).ok_or("the baseline has no length")?;
                Ok((p, f.get(2).map(|s| s.to_string())))
            }
            Method::Tri => {
                let b = self.b.ok_or("no second point yet")?;
                if f.len() < 2 {
                    return Err("type: distance-from-A distance-from-B [L|R] [name]".into());
                }
                let da = num(f[0])
                    .filter(|d| *d > 0.0)
                    .ok_or_else(|| format!("'{}' is not a distance", f[0]))?;
                let db = num(f[1])
                    .filter(|d| *d > 0.0)
                    .ok_or_else(|| format!("'{}' is not a distance", f[1]))?;
                let mut side = Side::Left;
                if let Some(s) = f.get(2).and_then(|s| Side::parse(s)) {
                    side = s;
                    f.remove(2);
                }
                if f.len() > 3 {
                    return Err(format!(
                        "too many values in '{}'; type: distance-from-A distance-from-B [L|R] [name]",
                        text.trim()
                    ));
                }
                let p = survey::trilaterate(a, da, b, db, side)
                    .ok_or("the two circles do not meet; check the distances")?;
                Ok((p, f.get(2).map(|s| s.to_string())))
            }
        }
    }

    fn commit(&mut self, p: Pt, name: Option<String>) -> CommandStep {
        let name = name.unwrap_or_else(|| {
            let n = format!("{}{}", self.prefix, self.next_number);
            self.next_number += 1;
            n
        });
        let h = self.height;
        self.last_message = Some(format!("{name}: X {:.3}  Y {:.3}", p.x, p.y));
        let mut out = vec![
            doc::point(&self.point_layer, p, 0.0),
            doc::text_left(&self.name_layer, Pt::new(p.x + 0.5 * h, p.y + 0.5 * h), h, &name),
        ];
        if self.method == Method::Polar {
            if let Some(a) = self.a {
                out.push(doc::line(&self.name_layer, a, p));
            }
        }
        CommandStep::CommitMany(out)
    }
}

impl InteractiveCommand for Survey {
    fn prompt(&self) -> String {
        let last = self
            .last_message
            .as_deref()
            .map(|m| format!("[{m}]  "))
            .unwrap_or_default();
        match (self.method, self.a, self.b, self.azimuth_mode) {
            (Method::Polar, None, _, _) => "BPNPOLAR  Pick the instrument station:".into(),
            (Method::Polar, Some(_), None, false) => {
                "BPNPOLAR  Pick the backsight point [Enter = angles are azimuths from grid north]:".into()
            }
            (Method::Polar, _, _, _) => {
                format!(
                    "{last}BPNPOLAR  Angle Distance [Name], angle as 45.5, 45-30-15 or 45°30'15\" (Enter to finish):"
                )
            }
            (Method::Ortho, None, _, _) => "BPNORTHO  Pick the baseline start (A):".into(),
            (Method::Ortho, Some(_), None, _) => "BPNORTHO  Pick the baseline end (B):".into(),
            (Method::Ortho, _, _, _) => {
                format!("{last}BPNORTHO  Chainage Offset(+right) [Name] (Enter to finish):")
            }
            (Method::Tri, None, _, _) => "BPNTRI  Pick known point A:".into(),
            (Method::Tri, Some(_), None, _) => "BPNTRI  Pick known point B:".into(),
            (Method::Tri, _, _, _) => {
                format!("{last}BPNTRI  DistA DistB [L|R] [Name] (Enter to finish):")
            }
        }
    }

    fn input_kind(&self) -> InteractiveInputKind {
        if self.reading() {
            InteractiveInputKind::FreeText
        } else {
            InteractiveInputKind::Point
        }
    }

    fn on_point(&mut self, pt: [f64; 3]) -> CommandStep {
        let p = Pt::new(pt[0], pt[1]);
        let Some(a) = self.a else {
            self.a = Some(p);
            return CommandStep::NeedPoint;
        };
        if self.b.is_none() && !self.azimuth_mode {
            if p.dist(a) < 1e-9 {
                self.last_message = Some("the second point is the same as the first".into());
                return CommandStep::NeedPoint;
            }
            self.b = Some(p);
        }
        CommandStep::NeedPoint
    }

    fn on_enter(&mut self) -> CommandStep {
        if self.method == Method::Polar && self.a.is_some() && self.b.is_none() && !self.azimuth_mode {
            self.azimuth_mode = true;
            return CommandStep::NeedPoint;
        }
        CommandStep::Done
    }

    fn on_text_input(&mut self, text: &str) -> CommandStep {
        let t = text.trim();
        if t.is_empty() {
            return self.on_enter();
        }
        if !self.reading() {
            // A typed coordinate during a pick step: "x,y".
            let parts: Vec<f64> = t.split(',').filter_map(|s| s.trim().parse::<f64>().ok()).collect();
            if parts.len() >= 2 {
                return self.on_point([parts[0], parts[1], 0.0]);
            }
            self.last_message = Some(format!("{}: pick a point or type x,y", self.name_tag()));
            return CommandStep::NeedPoint;
        }
        match self.solve(t) {
            Ok((p, name)) => self.commit(p, name),
            Err(e) => {
                self.last_message = Some(e);
                CommandStep::NeedPoint
            }
        }
    }

    fn on_undo_step(&mut self) -> Option<CommandStep> {
        // Step back through the picks; committed points are undone by the
        // document undo.
        if self.reading() {
            return None;
        }
        if self.b.is_some() {
            self.b = None;
        } else if self.a.is_some() {
            self.a = None;
        } else {
            return None;
        }
        Some(CommandStep::NeedPoint)
    }
}

/// The NIB / area / dimension label texts for a parcel, as entities.
pub fn placements_to_text(layer: &str, height: f64, ps: Vec<annotate::Placement>) -> Vec<EntityType> {
    ps.into_iter()
        .map(|p| doc::text_mc(layer, p.at, p.rotation, height, &p.text))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn survey(method: Method) -> Survey {
        Survey::new(method, "P".into(), "N".into(), 1.0)
    }

    #[test]
    fn polar_with_azimuths() {
        let mut s = survey(Method::Polar);
        s.on_point([1000.0, 2000.0, 0.0]);
        assert!(matches!(s.on_enter(), CommandStep::NeedPoint));
        assert!(s.reading());
        let (p, name) = s.solve("90 10").unwrap();
        assert!((p.x - 1010.0).abs() < 1e-9 && (p.y - 2000.0).abs() < 1e-9);
        assert!(name.is_none());
        let (p, name) = s.solve("180°00'00\" 5,5 BT1").unwrap();
        assert!((p.x - 1000.0).abs() < 1e-9 && (p.y - 1994.5).abs() < 1e-9);
        assert_eq!(name.as_deref(), Some("BT1"));
    }

    #[test]
    fn polar_angles_typed_with_spaces() {
        let mut s = survey(Method::Polar);
        s.on_point([0.0, 0.0, 0.0]);
        s.on_enter();
        let az = 45.0 + 30.0 / 60.0 + 15.0 / 3600.0;
        let want = survey::polar(Pt::new(0.0, 0.0), az, 25.4);
        for reading in ["45 30 15 25.40", "45-30-15 25.40", "45°30'15\" 25,40", "45d30m15s 25.4"] {
            let (p, name) = s.solve(reading).unwrap();
            assert!(p.dist(want) < 1e-9, "{reading}: {p:?}");
            assert!(name.is_none(), "{reading}");
        }
        let (p, name) = s.solve("45 30 15 25.40 BT7").unwrap();
        assert!(p.dist(want) < 1e-9);
        assert_eq!(name.as_deref(), Some("BT7"));
        // Angle, distance and a numeric point name stay that.
        let (p, name) = s.solve("45.5 25.4 101").unwrap();
        assert!(p.dist(survey::polar(Pt::new(0.0, 0.0), 45.5, 25.4)) < 1e-9);
        assert_eq!(name.as_deref(), Some("101"));
        // Leftovers are refused, not ignored.
        assert!(s.solve("45 25.4 BT1 extra").unwrap_err().contains("too many values"));
        assert!(s.solve("45 70 15 25.4").is_err(), "70 is not minutes");
        // Degrees and minutes with spaces, then a distance: could also be
        // angle, distance and a numeric name, so it is refused, not guessed.
        for reading in ["45 30 25.40", "45 30 101", "45 25.40 101"] {
            let err = s.solve(reading).unwrap_err();
            assert!(err.contains("one word"), "{reading}: {err}");
        }
        // Written unambiguously, both meanings work.
        let (p, name) = s.solve("45-30 25.40").unwrap();
        assert!(p.dist(survey::polar(Pt::new(0.0, 0.0), 45.5, 25.4)) < 1e-9);
        assert!(name.is_none());
        let (p, name) = s.solve("45°30' 25.40").unwrap();
        assert!(p.dist(survey::polar(Pt::new(0.0, 0.0), 45.5, 25.4)) < 1e-9);
        assert!(name.is_none());
        let (p, name) = s.solve("45 30 P7").unwrap();
        assert!(p.dist(survey::polar(Pt::new(0.0, 0.0), 45.0, 30.0)) < 1e-9);
        assert_eq!(name.as_deref(), Some("P7"));
        let (_, name) = s.solve("45° 30 101").unwrap();
        assert_eq!(name.as_deref(), Some("101"));
    }

    #[test]
    fn polar_with_backsight() {
        let mut s = survey(Method::Polar);
        s.on_point([0.0, 0.0, 0.0]);
        s.on_point([0.0, 100.0, 0.0]); // backsight due north
        let (p, _) = s.solve("90 10").unwrap();
        assert!((p.x - 10.0).abs() < 1e-9 && p.y.abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn ortho_and_tri() {
        let mut s = survey(Method::Ortho);
        s.on_point([0.0, 0.0, 0.0]);
        s.on_point([10.0, 0.0, 0.0]);
        let (p, _) = s.solve("4 2").unwrap();
        assert!((p.x - 4.0).abs() < 1e-9 && (p.y + 2.0).abs() < 1e-9, "{p:?}");

        let mut t = survey(Method::Tri);
        t.on_point([0.0, 0.0, 0.0]);
        t.on_point([6.0, 0.0, 0.0]);
        let (l, _) = t.solve("5 5 L").unwrap();
        let (r, name) = t.solve("5 5 R X9").unwrap();
        assert!((l.x - 3.0).abs() < 1e-9 && (l.y - 4.0).abs() < 1e-9, "{l:?}");
        assert!((r.y + 4.0).abs() < 1e-9, "{r:?}");
        assert_eq!(name.as_deref(), Some("X9"));
        assert!(t.solve("1 1").is_err());
    }

    #[test]
    fn auto_names_count_up() {
        let mut s = survey(Method::Polar);
        s.on_point([0.0, 0.0, 0.0]);
        s.on_enter();
        assert!(matches!(s.on_text_input("0 1"), CommandStep::CommitMany(_)));
        assert!(matches!(s.on_text_input("0 2"), CommandStep::CommitMany(_)));
        assert_eq!(s.next_number, 3);
        assert!(matches!(s.on_text_input("nonsense"), CommandStep::NeedPoint));
        assert!(matches!(s.on_text_input(""), CommandStep::Done));
    }

    #[test]
    fn table_has_text_and_grid() {
        let ring = Ring::from_points(
            &[
                Pt::new(0.0, 0.0),
                Pt::new(10.0, 0.0),
                Pt::new(10.0, 20.0),
                Pt::new(0.0, 20.0),
            ],
            true,
        );
        let t = CoordTable {
            layer: "T".into(),
            style: Style {
                height: 1.0,
                decimals: 2,
                comma: true,
            },
            ring,
        };
        let ents = t.entities(Pt::new(100.0, 100.0));
        let texts = ents.iter().filter(|e| matches!(e, EntityType::Text(_))).count();
        let lines = ents.iter().filter(|e| matches!(e, EntityType::Line(_))).count();
        assert_eq!(texts, 4 + 4 * 4);
        assert_eq!(lines, 6 + 5);
    }
}
