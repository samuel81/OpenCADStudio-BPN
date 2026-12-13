//! Reading what a basemap image says about its coordinate system.
//!
//! Open CAD Studio already places a GeoTIFF or a world-file image at its
//! georeferenced position (`IMAGEATTACH`). What it does not check is whether
//! the image is in the *drawing's* coordinate system. This module reads the
//! GeoTIFF keys (the EPSG code of a projected or geographic CRS) and the
//! world-file affine, so the plugin can warn before a basemap in UTM or
//! lat/long lands kilometres away from TM-3 parcels.
//!
//! Only the first image directory's tags are read, never the pixels, so a
//! multi-gigabyte orthophoto is inspected in microseconds.

use std::io::{Read, Seek, SeekFrom};

/// What an image declares.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GeoInfo {
    pub width: Option<u64>,
    pub height: Option<u64>,
    /// ProjectedCSTypeGeoKey (3072).
    pub projected_epsg: Option<u16>,
    /// GeographicTypeGeoKey (2048).
    pub geographic_epsg: Option<u16>,
    /// ModelPixelScale (sx, sy).
    pub pixel_scale: Option<(f64, f64)>,
    /// First ModelTiepoint: raster (i, j) → model (x, y).
    pub tiepoint: Option<[f64; 4]>,
    /// ModelTransformation present.
    pub has_transformation: bool,
    /// ModelTransformation as `[a, b, c, d, e, f]`: X = a·i + b·j + c,
    /// Y = d·i + e·j + f, for raster position (i, j).
    pub transformation: Option<[f64; 6]>,
    /// GTRasterTypeGeoKey says PixelIsPoint: the model coordinates name
    /// pixel centres, not pixel corners.
    pub pixel_is_point: bool,
    /// GTModelTypeGeoKey (1024): 1 projected, 2 geographic, 3 geocentric.
    pub model_type: Option<u16>,
}

/// Where an image's pixel corners fall in the drawing: X = a·col + b·row + c,
/// Y = d·col + e·row + f, with (col, row) = (0, 0) the outer corner of the
/// top-left pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    /// From a world file `[a, d, b, e, c, f]`, whose c and f name the centre
    /// of the top-left pixel.
    pub fn from_world_file(w: [f64; 6]) -> Affine {
        let [a, d, b, e, c, f] = w;
        Affine {
            a,
            b,
            c: c - (a + b) / 2.0,
            d,
            e,
            f: f - (d + e) / 2.0,
        }
    }

    /// The model position of raster position (col, row).
    pub fn at(&self, col: f64, row: f64) -> (f64, f64) {
        (
            self.a * col + self.b * row + self.c,
            self.d * col + self.e * row + self.f,
        )
    }

    /// Placement for a drawing image entity `rows` pixels high: its
    /// bottom-left corner, and the u and v vectors of one pixel (u along a
    /// row, v up a column).
    pub fn placement(&self, rows: f64) -> ((f64, f64), (f64, f64), (f64, f64)) {
        (self.at(0.0, rows), (self.a, self.d), (-self.b, -self.e))
    }

    /// Ground size of one pixel along a row and down a column.
    pub fn pixel_size(&self) -> (f64, f64) {
        (self.a.hypot(self.d), self.b.hypot(self.e))
    }

    /// True when the pixels have area and the image is not mirrored the
    /// way no north-up raster is.
    pub fn is_usable(&self) -> bool {
        let det = self.a * self.e - self.b * self.d;
        [self.a, self.b, self.c, self.d, self.e, self.f]
            .iter()
            .all(|v| v.is_finite())
            && det < 0.0
    }
}

impl GeoInfo {
    /// The model coordinate of the upper-left corner, when a tiepoint and
    /// scale define it.
    pub fn origin(&self) -> Option<(f64, f64)> {
        let [i, j, x, y] = self.tiepoint?;
        let (sx, sy) = self.pixel_scale?;
        Some((x - i * sx, y + j * sy))
    }

    /// Where the pixels go, from the GeoTIFF tags alone.
    pub fn affine(&self) -> Option<Affine> {
        let mut t = if let Some([a, b, c, d, e, f]) = self.transformation {
            Affine { a, b, c, d, e, f }
        } else {
            let [i, j, x, y] = self.tiepoint?;
            let (sx, sy) = self.pixel_scale?;
            Affine {
                a: sx,
                b: 0.0,
                c: x - i * sx,
                d: 0.0,
                e: -sy,
                f: y + j * sy,
            }
        };
        if self.pixel_is_point {
            // The coordinates are of pixel centres: the corner is half a
            // pixel up and left, as GDAL reads it.
            t.c -= (t.a + t.b) / 2.0;
            t.f -= (t.d + t.e) / 2.0;
        }
        Some(t)
    }

    /// Latitude/longitude only, with no projection.
    ///
    /// The model type key decides when the file has one: a projection the
    /// file defines itself (a custom Transverse Mercator, say) still carries
    /// the geographic CRS it is based on, and that does not make the pixels
    /// lat/long.
    pub fn is_geographic(&self) -> bool {
        match self.model_type {
            Some(t) => t == MODEL_GEOGRAPHIC,
            None => self.projected_epsg.is_none() && self.geographic_epsg.is_some(),
        }
    }

    /// The image's EPSG code, projected preferred. A projected image whose
    /// projection has no EPSG code gives `None`, never its base geographic
    /// code.
    pub fn epsg(&self) -> Option<u16> {
        match self.model_type {
            Some(MODEL_PROJECTED) => self.projected_epsg,
            Some(MODEL_GEOGRAPHIC) => self.geographic_epsg,
            Some(_) => None,
            None => self.projected_epsg.or(self.geographic_epsg),
        }
    }
}

const TAG_WIDTH: u16 = 256;
const TAG_HEIGHT: u16 = 257;
const TAG_PIXEL_SCALE: u16 = 33550;
const TAG_TIEPOINT: u16 = 33922;
const TAG_TRANSFORMATION: u16 = 34264;
const TAG_GEOKEYS: u16 = 34735;
const KEY_MODEL_TYPE: u16 = 1024;
const MODEL_PROJECTED: u16 = 1;
const MODEL_GEOGRAPHIC: u16 = 2;
const KEY_RASTER_TYPE: u16 = 1025;
const RASTER_PIXEL_IS_POINT: u16 = 2;
const KEY_GEOGRAPHIC: u16 = 2048;
const KEY_PROJECTED: u16 = 3072;

struct Endian(bool); // true = little
impl Endian {
    fn u16(&self, b: &[u8]) -> u16 {
        let a = [b[0], b[1]];
        if self.0 {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        }
    }
    fn u32(&self, b: &[u8]) -> u32 {
        let a = [b[0], b[1], b[2], b[3]];
        if self.0 {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        }
    }
    fn u64(&self, b: &[u8]) -> u64 {
        let a: [u8; 8] = b[..8].try_into().unwrap();
        if self.0 {
            u64::from_le_bytes(a)
        } else {
            u64::from_be_bytes(a)
        }
    }
    fn f64(&self, b: &[u8]) -> f64 {
        f64::from_bits(self.u64(b))
    }
}

fn type_size(t: u16) -> Option<usize> {
    Some(match t {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 | 16 | 17 | 18 => 8,
        _ => return None,
    })
}

/// Read the GeoTIFF tags of a TIFF or BigTIFF stream.
pub fn read<R: Read + Seek>(mut r: R) -> Result<GeoInfo, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut head = [0u8; 16];
    r.read_exact(&mut head[..8]).map_err(io)?;
    let en = match &head[..2] {
        b"II" => Endian(true),
        b"MM" => Endian(false),
        _ => return Err("not a TIFF file".into()),
    };
    let big = match en.u16(&head[2..4]) {
        42 => false,
        43 => true,
        _ => return Err("not a TIFF file".into()),
    };
    let ifd = if big {
        r.read_exact(&mut head[8..16]).map_err(io)?;
        en.u64(&head[8..16])
    } else {
        en.u32(&head[4..8]) as u64
    };
    r.seek(SeekFrom::Start(ifd)).map_err(io)?;
    let count = if big {
        let mut b = [0u8; 8];
        r.read_exact(&mut b).map_err(io)?;
        en.u64(&b)
    } else {
        let mut b = [0u8; 2];
        r.read_exact(&mut b).map_err(io)?;
        en.u16(&b) as u64
    };
    if count > 4096 {
        return Err("implausible TIFF directory".into());
    }
    let entry_len = if big { 20 } else { 12 };
    let inline_len = if big { 8 } else { 4 };
    let mut entries = vec![0u8; count as usize * entry_len];
    r.read_exact(&mut entries).map_err(io)?;

    let mut info = GeoInfo::default();
    let mut geokeys: Option<Vec<u16>> = None;
    for e in entries.chunks_exact(entry_len) {
        let tag = en.u16(&e[0..2]);
        if !matches!(
            tag,
            TAG_WIDTH | TAG_HEIGHT | TAG_PIXEL_SCALE | TAG_TIEPOINT | TAG_TRANSFORMATION | TAG_GEOKEYS
        ) {
            continue;
        }
        let typ = en.u16(&e[2..4]);
        let Some(size) = type_size(typ) else { continue };
        let n = if big {
            en.u64(&e[4..12])
        } else {
            en.u32(&e[4..8]) as u64
        };
        let Some(total) = (size as u64).checked_mul(n) else {
            continue;
        };
        if total > 1 << 20 {
            continue;
        }
        let value_field = &e[entry_len - inline_len..];
        let data = if total <= inline_len as u64 {
            value_field[..total as usize].to_vec()
        } else {
            let off = if big {
                en.u64(value_field)
            } else {
                en.u32(value_field) as u64
            };
            let mut buf = vec![0u8; total as usize];
            r.seek(SeekFrom::Start(off)).map_err(io)?;
            r.read_exact(&mut buf).map_err(io)?;
            buf
        };
        let ints = || -> Vec<u64> {
            data.chunks_exact(size)
                .map(|c| match size {
                    2 => en.u16(c) as u64,
                    4 => en.u32(c) as u64,
                    8 => en.u64(c),
                    _ => c[0] as u64,
                })
                .collect()
        };
        let doubles = || -> Vec<f64> {
            if typ == 12 {
                data.chunks_exact(8).map(|c| en.f64(c)).collect()
            } else {
                Vec::new()
            }
        };
        match tag {
            TAG_WIDTH => info.width = ints().first().copied(),
            TAG_HEIGHT => info.height = ints().first().copied(),
            TAG_PIXEL_SCALE => {
                let d = doubles();
                if d.len() >= 2 {
                    info.pixel_scale = Some((d[0], d[1]));
                }
            }
            TAG_TIEPOINT => {
                let d = doubles();
                if d.len() >= 6 {
                    info.tiepoint = Some([d[0], d[1], d[3], d[4]]);
                }
            }
            TAG_TRANSFORMATION => {
                let m = doubles();
                info.has_transformation = m.len() >= 16;
                if m.len() >= 16 {
                    info.transformation = Some([m[0], m[1], m[3], m[4], m[5], m[7]]);
                }
            }
            TAG_GEOKEYS if typ == 3 => geokeys = Some(ints().into_iter().map(|v| v as u16).collect()),
            _ => {}
        }
    }
    if let Some(keys) = geokeys {
        // Header: version, revision, minor, count; then 4 shorts per key.
        let n = keys.get(3).copied().unwrap_or(0) as usize;
        for k in keys.get(4..).unwrap_or(&[]).chunks_exact(4).take(n) {
            let (id, location, value) = (k[0], k[1], k[3]);
            if location != 0 {
                continue; // value stored elsewhere; EPSG codes are inline
            }
            match id {
                KEY_PROJECTED if value != 32767 => info.projected_epsg = Some(value),
                KEY_GEOGRAPHIC if value != 32767 => info.geographic_epsg = Some(value),
                KEY_RASTER_TYPE => info.pixel_is_point = value == RASTER_PIXEL_IS_POINT,
                KEY_MODEL_TYPE => info.model_type = Some(value),
                _ => {}
            }
        }
    }
    Ok(info)
}

/// Parse a world file (`.tfw`, `.jgw`, `.wld`, `.eww` …): six numbers
/// `a d b e c f` for `X = a·col + b·row + c`, `Y = d·col + e·row + f`.
///
/// Anything else in the file (a seventh number, a word, a number that does
/// not parse) refuses it, because a dropped token would shift the rest into
/// the wrong slots.
pub fn parse_world_file(text: &str) -> Option<[f64; 6]> {
    let mut v = Vec::with_capacity(6);
    for t in text.split_whitespace() {
        let n: f64 = t.replace(',', ".").parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        v.push(n);
    }
    (v.len() == 6).then(|| [v[0], v[1], v[2], v[3], v[4], v[5]])
}

/// How an image's CRS relates to the drawing's TM-3 zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrsMatch {
    /// The image is in the drawing's zone.
    Same,
    /// The image is in another TM-3 zone.
    OtherTm3Zone(String),
    /// The image is in some other CRS (UTM, lat/long, …).
    Other(u16),
    /// The image does not say.
    Unknown,
}

/// Compare an image EPSG code with the drawing's zone.
pub fn compare(epsg: Option<u16>, zone: crate::tm3::Tm3Zone) -> CrsMatch {
    match epsg {
        None => CrsMatch::Unknown,
        Some(c) if c as u32 == zone.epsg() => CrsMatch::Same,
        Some(c) => match crate::tm3::Tm3Zone::from_epsg(c as u32) {
            Some(z) => CrsMatch::OtherTm3Zone(z.to_string()),
            None => CrsMatch::Other(c),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A minimal little-endian GeoTIFF directory (no pixels needed).
    fn tiny_geotiff(epsg: u16) -> Vec<u8> {
        tiny_geotiff_typed(epsg, 1)
    }

    fn tiny_geotiff_typed(epsg: u16, raster_type: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        let n_entries = 5u16;
        let ifd_len = 2 + n_entries as usize * 12 + 4;
        let data_start = 8 + ifd_len;
        let scale: Vec<u8> = [0.25f64, 0.25, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let tie: Vec<u8> = [0.0f64, 0.0, 0.0, 236000.0, 818000.0, 0.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let keys: Vec<u8> = [1u16, 1, 0, 3, 1024, 0, 1, 1, 1025, 0, 1, raster_type, 3072, 0, 1, epsg]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let off_scale = data_start as u32;
        let off_tie = off_scale + scale.len() as u32;
        let off_keys = off_tie + tie.len() as u32;
        out.extend_from_slice(&n_entries.to_le_bytes());
        let entry = |out: &mut Vec<u8>, tag: u16, typ: u16, count: u32, val: u32| {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&typ.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&val.to_le_bytes());
        };
        entry(&mut out, 256, 4, 1, 4000);
        entry(&mut out, 257, 3, 1, 3000);
        entry(&mut out, 33550, 12, 3, off_scale);
        entry(&mut out, 33922, 12, 6, off_tie);
        entry(&mut out, 34735, 3, 16, off_keys);
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend(scale);
        out.extend(tie);
        out.extend(keys);
        out
    }

    #[test]
    fn reads_geokeys_and_placement() {
        let info = read(Cursor::new(tiny_geotiff(23834))).unwrap();
        assert_eq!(info.width, Some(4000));
        assert_eq!(info.height, Some(3000));
        assert_eq!(info.projected_epsg, Some(23834));
        assert_eq!(info.pixel_scale, Some((0.25, 0.25)));
        assert_eq!(info.origin(), Some((236000.0, 818000.0)));
        let z = crate::tm3::Tm3Zone::parse("48.2").unwrap();
        assert_eq!(compare(info.epsg(), z), CrsMatch::Same);
        assert_eq!(compare(Some(23833), z), CrsMatch::OtherTm3Zone("48.1".into()));
        assert_eq!(compare(Some(32748), z), CrsMatch::Other(32748));
        assert_eq!(compare(None, z), CrsMatch::Unknown);
    }

    #[test]
    fn placement_follows_gdal() {
        // PixelIsArea: the tiepoint is the outer corner.
        let info = read(Cursor::new(tiny_geotiff(23834))).unwrap();
        assert!(!info.pixel_is_point);
        let t = info.affine().unwrap();
        assert!(t.is_usable());
        let ((x0, y0), u, v) = t.placement(3000.0);
        assert_eq!((x0, y0), (236000.0, 818000.0 - 750.0));
        assert_eq!((u, v), ((0.25, 0.0), (0.0, 0.25)));
        // PixelIsPoint: the tiepoint is a pixel centre, so the corner is half
        // a pixel up and left.
        let info = read(Cursor::new(tiny_geotiff_typed(23834, 2))).unwrap();
        assert!(info.pixel_is_point);
        assert_eq!(
            info.affine().unwrap().at(0.0, 0.0),
            (236000.0 - 0.125, 818000.0 + 0.125)
        );
        // A world file names the centre of the top-left pixel.
        let w = Affine::from_world_file(parse_world_file("0.5 0 0 -0.5 100.25 199.75").unwrap());
        assert_eq!(w.at(0.0, 0.0), (100.0, 200.0));
        // A rotated world file: 30° turn, 2 m pixels.
        let (s, c) = (30f64.to_radians().sin(), 30f64.to_radians().cos());
        let r = Affine::from_world_file([2.0 * c, 2.0 * s, 2.0 * s, -2.0 * c, 1000.0, 2000.0]);
        assert!(r.is_usable());
        let (ll, u, v) = r.placement(10.0);
        let (px, py) = r.at(0.0, 10.0);
        assert_eq!(ll, (px, py));
        assert!((u.0 * v.0 + u.1 * v.1).abs() < 1e-12, "u and v stay square");
        assert!((r.pixel_size().0 - 2.0).abs() < 1e-12 && (r.pixel_size().1 - 2.0).abs() < 1e-12);
        // Rows that run up the page (no north-up raster does that) are refused.
        assert!(!Affine {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 0.0,
            e: 1.0,
            f: 0.0
        }
        .is_usable());
    }

    #[test]
    fn rejects_non_tiff() {
        assert!(read(Cursor::new(b"\x89PNG\r\n\x1a\n........".to_vec())).is_err());
    }

    #[test]
    fn world_files() {
        let w = parse_world_file("0.25\n0.0\n0.0\n-0.25\n236000.125\n817999.875\n").unwrap();
        assert_eq!(w, [0.25, 0.0, 0.0, -0.25, 236000.125, 817999.875]);
        assert!(parse_world_file("1 2 3").is_none());
        // Stray text or a seventh number refuses the file, not shifts it.
        assert!(parse_world_file("0.25 0 x 0 -0.25 236000 818000").is_none());
        assert!(parse_world_file("0.25 0 0 -0.25 236000 818000 7").is_none());
        assert!(parse_world_file("0.25 0 0 -0.25 236000 NaN").is_none());
        assert_eq!(
            parse_world_file("0,25 0 0 -0,25 236000,5 818000").unwrap(),
            [0.25, 0.0, 0.0, -0.25, 236000.5, 818000.0]
        );
    }

    /// A BigTIFF directory entry whose count times size does not fit in 64
    /// bits is skipped, not multiplied into a panic.
    #[test]
    fn huge_bigtiff_counts_are_skipped() {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&43u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&16u64.to_le_bytes());
        out.extend_from_slice(&1u64.to_le_bytes());
        out.extend_from_slice(&TAG_PIXEL_SCALE.to_le_bytes());
        out.extend_from_slice(&12u16.to_le_bytes());
        out.extend_from_slice(&(1u64 << 61).to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        let info = read(Cursor::new(out)).unwrap();
        assert_eq!(info.pixel_scale, None);
    }

    /// GeoKeys as GDAL writes them for a projection with no EPSG code: model
    /// type projected, projected CRS user-defined, geographic CRS 4326.
    fn keys_file(model: u16, projected: u16, geographic: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        let keys: Vec<u8> = [
            1u16, 1, 0, 3, 1024, 0, 1, model, 2048, 0, 1, geographic, 3072, 0, 1, projected,
        ]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&TAG_GEOKEYS.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&(8u32 + 2 + 12 + 4).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend(keys);
        out
    }

    #[test]
    fn user_defined_projection_is_not_lat_long() {
        let info = read(Cursor::new(keys_file(1, 32767, 4326))).unwrap();
        assert_eq!(info.model_type, Some(1));
        assert!(!info.is_geographic());
        assert_eq!(info.epsg(), None);
        let info = read(Cursor::new(keys_file(2, 32767, 4326))).unwrap();
        assert!(info.is_geographic());
        assert_eq!(info.epsg(), Some(4326));
        let info = read(Cursor::new(keys_file(1, 23834, 4326))).unwrap();
        assert!(!info.is_geographic());
        assert_eq!(info.epsg(), Some(23834));
    }
}
