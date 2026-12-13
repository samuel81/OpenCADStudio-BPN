//! Transverse Mercator projection and the Indonesian TM-3° zones.
//!
//! The projection uses Krüger's series to sixth order in the third flattening
//! `n`, as given by Karney (2011), "Transverse Mercator with an accuracy of a
//! few nanometres". Inside a 3° zone the error is far below a millimetre,
//! which the tests check against PROJ.
//!
//! TM-3° on DGN-95 (the datum the Indonesian land agency uses) is a Transverse
//! Mercator on the WGS 84 ellipsoid with scale factor 0.9999, false easting
//! 200 000 m and false northing 1 500 000 m. Each 6° UTM zone is split into
//! two 3° zones: `x.1` is the western half, `x.2` the eastern half. The EPSG
//! codes 23830 (zone 46.2) to 23845 (zone 54.1) name them. Those parameters
//! and codes come from the EPSG registry, checked in the tests against PROJ.

use std::f64::consts::PI;
use std::fmt;

/// A reference ellipsoid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipsoid {
    /// Semi-major axis in metres.
    pub a: f64,
    /// Flattening.
    pub f: f64,
}

impl Ellipsoid {
    /// WGS 84, the ellipsoid DGN-95 uses.
    pub const WGS84: Ellipsoid = Ellipsoid {
        a: 6_378_137.0,
        f: 1.0 / 298.257_223_563,
    };

    /// First eccentricity squared.
    pub fn e2(&self) -> f64 {
        self.f * (2.0 - self.f)
    }
}

/// A Transverse Mercator definition, with its series coefficients computed
/// once so each conversion costs a few dozen floating-point operations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransverseMercator {
    /// Central meridian in degrees.
    pub lon0: f64,
    /// Scale factor on the central meridian.
    pub k0: f64,
    /// False easting in metres.
    pub false_easting: f64,
    /// False northing in metres.
    pub false_northing: f64,
    ellipsoid: Ellipsoid,
    e: f64,
    /// Rectifying radius A.
    a_rect: f64,
    alpha: [f64; 6],
    beta: [f64; 6],
}

/// Projected coordinates with the local grid factors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projected {
    pub easting: f64,
    pub northing: f64,
    /// Grid convergence in degrees: the angle from true north to grid north,
    /// positive when grid north lies east of true north.
    pub convergence_deg: f64,
    /// Point scale factor (grid distance / ellipsoid distance).
    pub scale: f64,
}

impl TransverseMercator {
    /// Build a projection from its defining parameters.
    pub fn new(ellipsoid: Ellipsoid, lon0: f64, k0: f64, false_easting: f64, false_northing: f64) -> Self {
        let f = ellipsoid.f;
        let n = f / (2.0 - f);
        let n2 = n * n;
        let n3 = n2 * n;
        let n4 = n3 * n;
        let n5 = n4 * n;
        let n6 = n5 * n;
        let a_rect = ellipsoid.a / (1.0 + n) * (1.0 + n2 / 4.0 + n4 / 64.0 + n6 / 256.0);
        let alpha = [
            n / 2.0 - 2.0 / 3.0 * n2 + 5.0 / 16.0 * n3 + 41.0 / 180.0 * n4 - 127.0 / 288.0 * n5 + 7891.0 / 37800.0 * n6,
            13.0 / 48.0 * n2 - 3.0 / 5.0 * n3 + 557.0 / 1440.0 * n4 + 281.0 / 630.0 * n5 - 1983433.0 / 1935360.0 * n6,
            61.0 / 240.0 * n3 - 103.0 / 140.0 * n4 + 15061.0 / 26880.0 * n5 + 167603.0 / 181440.0 * n6,
            49561.0 / 161280.0 * n4 - 179.0 / 168.0 * n5 + 6601661.0 / 7257600.0 * n6,
            34729.0 / 80640.0 * n5 - 3418889.0 / 1995840.0 * n6,
            212378941.0 / 319334400.0 * n6,
        ];
        let beta = [
            n / 2.0 - 2.0 / 3.0 * n2 + 37.0 / 96.0 * n3 - 1.0 / 360.0 * n4 - 81.0 / 512.0 * n5
                + 96199.0 / 604800.0 * n6,
            1.0 / 48.0 * n2 + 1.0 / 15.0 * n3 - 437.0 / 1440.0 * n4 + 46.0 / 105.0 * n5 - 1118711.0 / 3870720.0 * n6,
            17.0 / 480.0 * n3 - 37.0 / 840.0 * n4 - 209.0 / 4480.0 * n5 + 5569.0 / 90720.0 * n6,
            4397.0 / 161280.0 * n4 - 11.0 / 504.0 * n5 - 830251.0 / 7257600.0 * n6,
            4583.0 / 161280.0 * n5 - 108847.0 / 3991680.0 * n6,
            20648693.0 / 638668800.0 * n6,
        ];
        TransverseMercator {
            lon0,
            k0,
            false_easting,
            false_northing,
            ellipsoid,
            e: ellipsoid.e2().sqrt(),
            a_rect,
            alpha,
            beta,
        }
    }

    /// Geographic (degrees) to grid (metres).
    pub fn forward(&self, lat: f64, lon: f64) -> (f64, f64) {
        let p = self.forward_full(lat, lon);
        (p.easting, p.northing)
    }

    /// Geographic (degrees) to grid, with convergence and point scale.
    pub fn forward_full(&self, lat: f64, lon: f64) -> Projected {
        let phi = lat.to_radians();
        let lam = normalize_lon(lon - self.lon0).to_radians();
        let e = self.e;
        let tau = phi.tan();
        let sin_phi = phi.sin();
        // Conformal latitude tangent τ'.
        let sigma = (e * (e * sin_phi).atanh()).sinh();
        let tau_p = tau * (1.0 + sigma * sigma).sqrt() - sigma * (1.0 + tau * tau).sqrt();
        let xi_p = tau_p.atan2(lam.cos());
        let eta_p = (lam.sin() / (tau_p * tau_p + lam.cos() * lam.cos()).sqrt()).asinh();

        let mut xi = xi_p;
        let mut eta = eta_p;
        let mut p = 1.0;
        let mut q = 0.0;
        for (j, &a) in self.alpha.iter().enumerate() {
            let k = 2.0 * (j as f64 + 1.0);
            let (s, c) = (k * xi_p).sin_cos();
            let (sh, ch) = ((k * eta_p).sinh(), (k * eta_p).cosh());
            xi += a * s * ch;
            eta += a * c * sh;
            p += k * a * c * ch;
            q += k * a * s * sh;
        }
        let easting = self.false_easting + self.k0 * self.a_rect * eta;
        let northing = self.false_northing + self.k0 * self.a_rect * xi;

        let gamma_p = (xi_p.tan() * eta_p.tanh()).atan();
        let gamma_pp = q.atan2(p);
        let convergence_deg = (gamma_p + gamma_pp).to_degrees();
        let e2 = self.ellipsoid.e2();
        let scale = self.k0 * (1.0 - e2 * sin_phi * sin_phi).sqrt() * (1.0 + tau * tau).sqrt()
            / (tau_p * tau_p + lam.cos() * lam.cos()).sqrt()
            * (self.a_rect / self.ellipsoid.a)
            * (p * p + q * q).sqrt();
        Projected {
            easting,
            northing,
            convergence_deg,
            scale,
        }
    }

    /// Grid (metres) to geographic (degrees).
    pub fn inverse(&self, easting: f64, northing: f64) -> (f64, f64) {
        let xi = (northing - self.false_northing) / (self.k0 * self.a_rect);
        let eta = (easting - self.false_easting) / (self.k0 * self.a_rect);
        let mut xi_p = xi;
        let mut eta_p = eta;
        for (j, &b) in self.beta.iter().enumerate() {
            let k = 2.0 * (j as f64 + 1.0);
            xi_p -= b * (k * xi).sin() * (k * eta).cosh();
            eta_p -= b * (k * xi).cos() * (k * eta).sinh();
        }
        let sinh_eta = eta_p.sinh();
        let tau_p = xi_p.sin() / (sinh_eta * sinh_eta + xi_p.cos() * xi_p.cos()).sqrt();
        let lam = sinh_eta.atan2(xi_p.cos());

        // Newton iteration for τ from τ' (converges in 2–3 steps).
        let e = self.e;
        let e2m = 1.0 - e * e;
        let mut tau = tau_p;
        for _ in 0..8 {
            let sigma = (e * (e * tau / (1.0 + tau * tau).sqrt()).atanh()).sinh();
            let tau_i = tau * (1.0 + sigma * sigma).sqrt() - sigma * (1.0 + tau * tau).sqrt();
            let d = (tau_p - tau_i) / (1.0 + tau_i * tau_i).sqrt() * (1.0 + e2m * tau * tau)
                / (e2m * (1.0 + tau * tau).sqrt());
            tau += d;
            if d.abs() < 1e-14 {
                break;
            }
        }
        let lat = tau.atan().to_degrees();
        let lon = normalize_lon(self.lon0 + lam.to_degrees());
        (lat, lon)
    }
}

fn normalize_lon(mut d: f64) -> f64 {
    while d > 180.0 {
        d -= 360.0;
    }
    while d < -180.0 {
        d += 360.0;
    }
    d
}

/// An Indonesian TM-3° zone, written `46.2` … `54.1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tm3Zone {
    /// The 6° UTM zone number it halves (46–54).
    pub utm: u8,
    /// 1 for the western half, 2 for the eastern half.
    pub half: u8,
}

/// TM-3° scale factor on the central meridian.
pub const TM3_K0: f64 = 0.9999;
/// TM-3° false easting in metres.
pub const TM3_FALSE_EASTING: f64 = 200_000.0;
/// TM-3° false northing in metres.
pub const TM3_FALSE_NORTHING: f64 = 1_500_000.0;

impl Tm3Zone {
    /// The first zone of the series (EPSG 23830).
    pub const FIRST: Tm3Zone = Tm3Zone { utm: 46, half: 2 };
    /// The last zone of the series (EPSG 23845).
    pub const LAST: Tm3Zone = Tm3Zone { utm: 54, half: 1 };

    /// A zone, if it is one of the sixteen Indonesian TM-3° zones.
    pub fn new(utm: u8, half: u8) -> Option<Self> {
        let z = Tm3Zone { utm, half };
        (matches!(half, 1 | 2) && z >= Self::FIRST && z <= Self::LAST).then_some(z)
    }

    /// Every zone, west to east.
    pub fn all() -> impl Iterator<Item = Tm3Zone> {
        (46u8..=54).flat_map(|u| [1u8, 2].into_iter().filter_map(move |h| Tm3Zone::new(u, h)))
    }

    /// Central meridian in degrees.
    pub fn central_meridian(&self) -> f64 {
        let utm_cm = self.utm as f64 * 6.0 - 183.0;
        if self.half == 1 {
            utm_cm - 1.5
        } else {
            utm_cm + 1.5
        }
    }

    /// The zone whose 3° strip holds `lon`, if it falls in Indonesia's range.
    /// A longitude on a zone edge goes to the eastern zone. Zone 54.1 also
    /// takes 141°E to 141.01°E, the strip of Papua up to the border meridian
    /// that EPSG gives it.
    pub fn from_longitude(lon: f64) -> Option<Self> {
        if !lon.is_finite() {
            return None;
        }
        if (141.0..=141.01).contains(&lon) {
            return Tm3Zone::new(54, 1);
        }
        let strip = ((lon + 180.0) / 3.0).floor() as i32; // 0 = 180°W–177°W
        let utm = strip / 2 + 1;
        let half = (strip % 2) + 1;
        Tm3Zone::new(u8::try_from(utm).ok()?, half as u8)
    }

    /// Parse `48.2`, `48-2`, `48,2`, `TM3 48.2` or `EPSG:23834`.
    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim().to_ascii_uppercase();
        if let Some(code) = t.strip_prefix("EPSG:") {
            return Self::from_epsg(code.trim().parse().ok()?);
        }
        let t = t
            .trim_start_matches("TM3")
            .trim_start_matches("TM-3")
            .trim_start_matches("ZONE")
            .trim();
        let t = t.trim_start_matches(|c: char| !c.is_ascii_digit());
        let mut parts = t.split(['.', '-', ',', '/', ' ']).filter(|p| !p.is_empty());
        let utm: u8 = parts.next()?.parse().ok()?;
        let half: u8 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Self::new(utm, half)
    }

    /// The EPSG code of `DGN95 / Indonesia TM-3 zone <self>`.
    pub fn epsg(&self) -> u32 {
        // 46.2 is 23830; a zone built by hand outside 46.2–54.1 gets a code
        // outside 23830–23845 instead of overflowing.
        let idx = (i64::from(self.utm) - 46) * 2 + i64::from(self.half) - 2;
        (23830 + idx).clamp(0, i64::from(u32::MAX)) as u32
    }

    /// The zone of an EPSG code in 23830–23845.
    pub fn from_epsg(code: u32) -> Option<Self> {
        Tm3Zone::all().find(|z| z.epsg() == code)
    }

    /// The projection for this zone.
    pub fn projection(&self) -> TransverseMercator {
        TransverseMercator::new(
            Ellipsoid::WGS84,
            self.central_meridian(),
            TM3_K0,
            TM3_FALSE_EASTING,
            TM3_FALSE_NORTHING,
        )
    }
}

impl fmt::Display for Tm3Zone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.utm, self.half)
    }
}

/// Re-project grid coordinates from one TM-3 zone to another (through
/// geographic coordinates on the same datum).
pub fn rezone(from: Tm3Zone, to: Tm3Zone, easting: f64, northing: f64) -> (f64, f64) {
    if from == to {
        return (easting, northing);
    }
    let (lat, lon) = from.projection().inverse(easting, northing);
    to.projection().forward(lat, lon)
}

/// Degrees to `D°M'S.ss"` with a hemisphere letter.
pub fn format_dms(value: f64, positive: char, negative: char, decimals: usize) -> String {
    let hemi = if value < 0.0 { negative } else { positive };
    let v = value.abs();
    let scale = 10f64.powi(decimals as i32);
    // Round on total seconds so 59.9999" never prints as 60".
    let total = (v * 3600.0 * scale).round() / scale;
    let d = (total / 3600.0).floor();
    let m = ((total - d * 3600.0) / 60.0).floor();
    let s = total - d * 3600.0 - m * 60.0;
    format!(
        "{}°{:02}'{:0w$.p$}\" {}",
        d as i64,
        m as i64,
        s,
        hemi,
        // Two digits for whole seconds, then the point and the decimals.
        w = if decimals == 0 { 2 } else { decimals + 3 },
        p = decimals
    )
}

/// Radians helper for callers that think in degrees.
pub fn deg(rad: f64) -> f64 {
    rad * 180.0 / PI
}

#[cfg(test)]
mod tests {
    use super::*;

    // (EPSG, lat, lon, E, N) from PROJ 9 / pyproj 3.8 (EPSG:4326 -> code).
    const REFERENCE: &[(u32, f64, f64, f64, f64)] = &[
        (23834, -6.175392, 106.827153, 236205.153257, 817191.178061),
        (23834, -6.9, 107.6, 321565.583516, 736936.658142),
        (23830, 5.55, 95.32, 290850.891689, 2113707.977507),
        (23837, -8.65, 115.21, 168085.190510, 543543.375558),
        (23840, 1.48, 124.84, 237832.524737, 1663636.827882),
        (23845, -2.53, 140.7, 333450.487123, 1220211.536999),
        (23834, 0.0, 106.5, 200000.0, 1500000.0),
    ];

    #[test]
    fn forward_matches_proj_to_a_tenth_of_a_millimetre() {
        for &(epsg, lat, lon, e, n) in REFERENCE {
            let zone = Tm3Zone::from_epsg(epsg).unwrap();
            let (ce, cn) = zone.projection().forward(lat, lon);
            assert!((ce - e).abs() < 1e-4, "{epsg} E {ce} vs {e}");
            assert!((cn - n).abs() < 1e-4, "{epsg} N {cn} vs {n}");
        }
    }

    #[test]
    fn inverse_round_trips_below_a_micro_degree() {
        for &(epsg, lat, lon, e, n) in REFERENCE {
            let zone = Tm3Zone::from_epsg(epsg).unwrap();
            let (clat, clon) = zone.projection().inverse(e, n);
            assert!((clat - lat).abs() < 1e-9, "{epsg} lat {clat} vs {lat}");
            assert!((clon - lon).abs() < 1e-9, "{epsg} lon {clon} vs {lon}");
        }
    }

    #[test]
    fn zone_table_matches_epsg() {
        let zones: Vec<_> = Tm3Zone::all().collect();
        assert_eq!(zones.len(), 16);
        assert_eq!(zones[0].to_string(), "46.2");
        assert_eq!(zones[0].epsg(), 23830);
        assert_eq!(zones[15].to_string(), "54.1");
        assert_eq!(zones[15].epsg(), 23845);
        assert_eq!(Tm3Zone::parse("48.2").unwrap().epsg(), 23834);
        assert_eq!(Tm3Zone::parse("48.2").unwrap().central_meridian(), 106.5);
        assert_eq!(Tm3Zone::parse("48.1").unwrap().central_meridian(), 103.5);
        assert_eq!(Tm3Zone::parse("46.2").unwrap().central_meridian(), 94.5);
        assert_eq!(Tm3Zone::parse("54.1").unwrap().central_meridian(), 139.5);
    }

    #[test]
    fn zone_lookup_and_parsing() {
        assert_eq!(Tm3Zone::from_longitude(106.827).unwrap().to_string(), "48.2");
        assert_eq!(Tm3Zone::from_longitude(105.0).unwrap().to_string(), "48.2");
        assert_eq!(Tm3Zone::from_longitude(104.99).unwrap().to_string(), "48.1");
        assert_eq!(Tm3Zone::from_longitude(115.21).unwrap().to_string(), "50.1");
        assert_eq!(Tm3Zone::from_longitude(124.84).unwrap().to_string(), "51.2");
        assert!(Tm3Zone::from_longitude(10.0).is_none());
        assert_eq!(Tm3Zone::from_longitude(93.5).unwrap().to_string(), "46.2");
        assert!(
            Tm3Zone::from_longitude(92.0).is_none(),
            "46.1 is not an Indonesian zone"
        );
        assert!(
            Tm3Zone::from_longitude(141.5).is_none(),
            "54.2 is not an Indonesian zone"
        );
        // EPSG 23845 runs to the Merauke border meridian, 141.01°E.
        assert_eq!(Tm3Zone::from_longitude(140.99).unwrap().to_string(), "54.1");
        assert_eq!(Tm3Zone::from_longitude(141.0).unwrap().to_string(), "54.1");
        assert_eq!(Tm3Zone::from_longitude(141.01).unwrap().to_string(), "54.1");
        assert!(Tm3Zone::from_longitude(141.02).is_none());
        // A zone built by hand outside the table gives a code, not a panic.
        let odd = Tm3Zone { utm: 40, half: 1 };
        assert!(odd.epsg() < 23830);
        for s in ["48.2", "48-2", "TM3 48.2", "tm-3 zone 48.2", "EPSG:23834", "48,2"] {
            assert_eq!(Tm3Zone::parse(s), Tm3Zone::new(48, 2), "{s}");
        }
        assert!(Tm3Zone::parse("48.3").is_none());
        assert!(Tm3Zone::parse("55.1").is_none());
        assert!(Tm3Zone::parse("abc").is_none());
    }

    #[test]
    fn factors_on_the_central_meridian() {
        let p = Tm3Zone::parse("48.2").unwrap().projection().forward_full(0.0, 106.5);
        assert!((p.scale - 0.9999).abs() < 1e-12);
        assert!(p.convergence_deg.abs() < 1e-12);
    }

    #[test]
    fn factors_match_proj() {
        // pyproj Proj(EPSG:23834).get_factors(107.6, -6.9)
        let p = Tm3Zone::parse("48.2").unwrap().projection().forward_full(-6.9, 107.6);
        // PROJ: meridional scale 1.0000828495441, convergence -0.1321668474229°.
        assert!((p.scale - 1.000_082_849_5).abs() < 1e-9, "scale {}", p.scale);
        assert!(
            (p.convergence_deg - -0.132_166_847_4).abs() < 1e-8,
            "conv {}",
            p.convergence_deg
        );
    }

    #[test]
    fn rezone_between_neighbours() {
        let z1 = Tm3Zone::parse("48.1").unwrap();
        let z2 = Tm3Zone::parse("48.2").unwrap();
        let (e2, n2) = z2.projection().forward(-6.5, 105.1);
        let (e1, n1) = rezone(z2, z1, e2, n2);
        let (back_e, back_n) = rezone(z1, z2, e1, n1);
        assert!((back_e - e2).abs() < 1e-6 && (back_n - n2).abs() < 1e-6);
        let (lat, lon) = z1.projection().inverse(e1, n1);
        assert!((lat + 6.5).abs() < 1e-9 && (lon - 105.1).abs() < 1e-9);
    }

    #[test]
    fn dms_formatting() {
        assert_eq!(format_dms(-6.175392, 'N', 'S', 2), "6°10'31.41\" S");
        assert_eq!(format_dms(106.5, 'E', 'W', 1), "106°30'00.0\" E");
        assert_eq!(format_dms(1.0 - 1e-9, 'N', 'S', 2), "1°00'00.00\" N");
        assert_eq!(format_dms(106.5 + 5.0 / 3600.0, 'E', 'W', 0), "106°30'05\" E");
    }
}
