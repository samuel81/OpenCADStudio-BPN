//! Field-survey plotting: polar shots, orthogonal (chainage/offset) shots and
//! trilateration, plus angle parsing.
//!
//! Directions are azimuths (bearings) in degrees, measured clockwise from
//! grid north, the way field books record them. Distances are horizontal
//! grid distances; reduce slope or ellipsoid distances before plotting.

use crate::geom::Pt;

/// Parse an angle in degrees: decimal (`123.4567`, `123,4567`) or
/// degrees-minutes-seconds (`123°45'12.5"`, `123-45-12.5`, `123 45 12.5`,
/// `123d45m12.5s`). A leading `-` negates. Only the last part may have a
/// fraction (`10.5 30` is refused), and a `-` that is not a separator
/// between two numbers (`10 -30`, `--5`) is refused rather than guessed at.
pub fn parse_angle(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let (neg, body) = match t.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, t),
    };
    if body.starts_with('-') || body.ends_with('-') || body.contains(" -") || body.contains("- ") || body.contains("--")
    {
        return None;
    }
    let is_sep = |c: char| {
        matches!(
            c,
            '°' | '\'' | '"' | '′' | '″' | 'd' | 'D' | 'm' | 'M' | 's' | 'S' | ' ' | '-' | ':'
        )
    };
    let parts: Vec<&str> = body.split(is_sep).filter(|p| !p.is_empty()).collect();
    let num = |p: &str| p.replace(',', ".").parse::<f64>().ok();
    let v = match parts.as_slice() {
        [d] => num(d)?,
        [d, m] => num(d)? + num(m)? / 60.0,
        [d, m, s] => num(d)? + num(m)? / 60.0 + num(s)? / 3600.0,
        _ => return None,
    };
    if parts.len() > 1 {
        // Degrees and minutes before the last part are whole numbers.
        if parts[..parts.len() - 1].iter().any(|p| p.contains(['.', ','])) {
            return None;
        }
        // Minutes and seconds must be below 60.
        if parts[1..]
            .iter()
            .any(|p| num(p).is_none_or(|x| !(0.0..60.0).contains(&x)))
        {
            return None;
        }
    }
    v.is_finite().then_some(if neg { -v } else { v })
}

/// Azimuth (degrees clockwise from north, 0–360) from `a` to `b`.
pub fn azimuth(a: Pt, b: Pt) -> f64 {
    let az = (b.x - a.x).atan2(b.y - a.y).to_degrees();
    if az < 0.0 {
        az + 360.0
    } else {
        az
    }
}

/// The point at `distance` from `station` along `azimuth_deg`.
pub fn polar(station: Pt, azimuth_deg: f64, distance: f64) -> Pt {
    let r = azimuth_deg.to_radians();
    Pt::new(station.x + distance * r.sin(), station.y + distance * r.cos())
}

/// A polar shot measured as a horizontal angle clockwise from a backsight.
pub fn polar_from_backsight(station: Pt, backsight: Pt, angle_deg: f64, distance: f64) -> Pt {
    polar(station, azimuth(station, backsight) + angle_deg, distance)
}

/// An orthogonal shot: `chainage` along the baseline a→b from `a`, then
/// `offset` square off it, positive to the right of a→b.
pub fn orthogonal(a: Pt, b: Pt, chainage: f64, offset: f64) -> Option<Pt> {
    let d = b.sub(a);
    let l = d.len();
    if l == 0.0 {
        return None;
    }
    let u = d.scale(1.0 / l);
    let right = Pt::new(u.y, -u.x);
    Some(a.add(u.scale(chainage)).add(right.scale(offset)))
}

/// Which side of the line a→b a trilaterated point lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn parse(s: &str) -> Option<Side> {
        match s.trim().to_ascii_uppercase().as_str() {
            "L" | "LEFT" | "KIRI" | "KI" => Some(Side::Left),
            "R" | "RIGHT" | "KANAN" | "KA" => Some(Side::Right),
            _ => None,
        }
    }
}

/// How far apart two tapes' circles may miss and still be taken as meeting
/// (on the line through the two known points): field tapes to a point on
/// that line often come out a fraction of a millimetre short.
pub const TAPE_TOLERANCE: f64 = 0.001;

/// The point at distance `da` from `a` and `db` from `b`, on `side` of a→b.
/// `None` when the circles miss each other by more than [`TAPE_TOLERANCE`]
/// (the tapes do not close).
pub fn trilaterate(a: Pt, da: f64, b: Pt, db: f64, side: Side) -> Option<Pt> {
    let d = a.dist(b);
    if d == 0.0 || da < 0.0 || db < 0.0 || da + db < d - TAPE_TOLERANCE || (da - db).abs() > d + TAPE_TOLERANCE {
        return None;
    }
    let x = (da * da - db * db + d * d) / (2.0 * d);
    let h = (da * da - x * x).max(0.0).sqrt();
    let u = b.sub(a).scale(1.0 / d);
    let left = Pt::new(-u.y, u.x);
    let s = if side == Side::Left { 1.0 } else { -1.0 };
    Some(a.add(u.scale(x)).add(left.scale(h * s)))
}

/// Misclosure of a traverse that should return to its start: the linear
/// misclosure and the ratio 1 : (length / misclosure).
pub fn misclosure(points: &[Pt]) -> Option<(f64, f64)> {
    if points.len() < 3 {
        return None;
    }
    let length: f64 = points.windows(2).map(|w| w[0].dist(w[1])).sum();
    let mis = points[0].dist(points[points.len() - 1]);
    Some((mis, if mis > 0.0 { length / mis } else { f64::INFINITY }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Pt, b: Pt) -> bool {
        a.dist(b) < 1e-9
    }

    #[test]
    fn angles() {
        assert_eq!(parse_angle("90"), Some(90.0));
        assert_eq!(parse_angle("45,5"), Some(45.5));
        let v = parse_angle("123°45'36\"").unwrap();
        assert!((v - 123.76).abs() < 1e-12);
        assert_eq!(parse_angle("123-45-36"), parse_angle("123 45 36"));
        assert_eq!(parse_angle("123d45m36s"), parse_angle("123 45 36"));
        assert_eq!(parse_angle("-10 30"), Some(-10.5));
        assert_eq!(parse_angle("10 75"), None);
        assert_eq!(parse_angle("abc"), None);
        // Readings that could only be guessed at.
        assert_eq!(parse_angle("10 -30"), None);
        assert_eq!(parse_angle("10- 30"), None);
        assert_eq!(parse_angle("10.5 30"), None);
        assert_eq!(parse_angle("10,5 30"), None);
        assert_eq!(parse_angle("--5"), None);
        assert_eq!(parse_angle("- -5"), None);
        assert_eq!(parse_angle("10-"), None);
        assert_eq!(parse_angle("10--30"), None);
        // Still fine.
        assert_eq!(parse_angle("-5"), Some(-5.0));
        assert_eq!(parse_angle("- 5"), Some(-5.0));
        assert_eq!(parse_angle("10 30.5"), Some(10.0 + 30.5 / 60.0));
        assert_eq!(parse_angle("123° 45' 36\""), parse_angle("123 45 36"));
    }

    #[test]
    fn azimuths_and_polar() {
        let o = Pt::new(1000.0, 2000.0);
        assert!((azimuth(o, Pt::new(1000.0, 2010.0)) - 0.0).abs() < 1e-12);
        assert!((azimuth(o, Pt::new(1010.0, 2000.0)) - 90.0).abs() < 1e-12);
        assert!((azimuth(o, Pt::new(990.0, 2000.0)) - 270.0).abs() < 1e-12);
        assert!(close(polar(o, 90.0, 25.0), Pt::new(1025.0, 2000.0)));
        assert!(close(polar(o, 180.0, 5.0), Pt::new(1000.0, 1995.0)));
        // Backsight due north, turn 90° clockwise: east.
        assert!(close(
            polar_from_backsight(o, Pt::new(1000.0, 2100.0), 90.0, 10.0),
            Pt::new(1010.0, 2000.0)
        ));
    }

    #[test]
    fn orthogonal_offsets() {
        let a = Pt::new(0.0, 0.0);
        let b = Pt::new(0.0, 100.0); // baseline due north
        assert!(
            close(orthogonal(a, b, 30.0, 5.0).unwrap(), Pt::new(5.0, 30.0)),
            "right of north is east"
        );
        assert!(close(orthogonal(a, b, 30.0, -5.0).unwrap(), Pt::new(-5.0, 30.0)));
        assert!(orthogonal(a, a, 1.0, 1.0).is_none());
    }

    #[test]
    fn trilateration() {
        let a = Pt::new(0.0, 0.0);
        let b = Pt::new(8.0, 0.0);
        assert!(close(
            trilaterate(a, 5.0, b, 5.0, Side::Left).unwrap(),
            Pt::new(4.0, 3.0)
        ));
        assert!(close(
            trilaterate(a, 5.0, b, 5.0, Side::Right).unwrap(),
            Pt::new(4.0, -3.0)
        ));
        assert!(trilaterate(a, 3.0, b, 3.0, Side::Left).is_none(), "tapes too short");
        // A point on the baseline whose tapes come out 0.02 mm short.
        let p = trilaterate(a, 3.0, b, 4.99998, Side::Left).unwrap();
        assert!(p.dist(Pt::new(3.0, 0.0)) < 1e-4, "{p:?}");
        // Beyond the baseline's end, 0.5 mm long.
        let p = trilaterate(a, 10.0005, b, 2.0, Side::Right).unwrap();
        assert!(p.dist(Pt::new(10.0, 0.0)) < 1e-3, "{p:?}");
        assert!(trilaterate(a, 3.0, b, 4.99, Side::Left).is_none(), "1 cm short");
        assert_eq!(Side::parse("kanan"), Some(Side::Right));
    }

    #[test]
    fn traverse_misclosure() {
        let pts = [
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(100.0, 100.0),
            Pt::new(0.0, 100.0),
            Pt::new(0.0, 0.04),
        ];
        let (m, ratio) = misclosure(&pts).unwrap();
        assert!((m - 0.04).abs() < 1e-12);
        assert!((ratio - 399.96 / 0.04).abs() < 1e-6);
    }
}
