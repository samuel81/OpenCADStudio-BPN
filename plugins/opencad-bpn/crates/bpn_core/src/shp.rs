//! ESRI Shapefile reading and writing (`.shp`, `.shx`, `.dbf`, `.prj`,
//! `.cpg`), written from the published ESRI technical description and the
//! dBase III file layout.
//!
//! Like the rest of the crate this does no I/O: [`read`] takes the bytes of
//! the files and [`write`] returns them. Geometry types 1, 3, 5 and 8 are
//! read with their Z and M variants (M values are dropped); multipatch is
//! not. [`write`] makes Point, PointZ, PolyLine, Polygon and MultiPoint
//! files. Attribute values are kept as the text stored in the `.dbf`, so a
//! value read and written again is byte-for-byte the same.
//!
//! [`prj`] reads the coordinate system of a `.prj` (ESRI or OGC WKT 1) and
//! writes the `.prj` of a TM-3 zone.

use crate::geom::{interior_point, point_in_polygon, polygon_signed_area, Pt};

/// A point with an elevation (0 when the file has none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct P3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl P3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        P3 { x, y, z }
    }
    pub fn xy(&self) -> Pt {
        Pt::new(self.x, self.y)
    }
}

/// The geometry family of a shapefile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Point,
    PolyLine,
    Polygon,
    MultiPoint,
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Point => "point",
            Kind::PolyLine => "line",
            Kind::Polygon => "polygon",
            Kind::MultiPoint => "multipoint",
        }
    }

    /// The shape-type code, 2D or with Z.
    fn code(&self, z: bool) -> i32 {
        let base = match self {
            Kind::Point => 1,
            Kind::PolyLine => 3,
            Kind::Polygon => 5,
            Kind::MultiPoint => 8,
        };
        if z {
            base + 10
        } else {
            base
        }
    }

    /// The family and whether it has Z, for a shape-type code.
    fn from_code(code: i32) -> Option<(Kind, bool)> {
        Some(match code {
            1 => (Kind::Point, false),
            3 => (Kind::PolyLine, false),
            5 => (Kind::Polygon, false),
            8 => (Kind::MultiPoint, false),
            11 => (Kind::Point, true),
            13 => (Kind::PolyLine, true),
            15 => (Kind::Polygon, true),
            18 => (Kind::MultiPoint, true),
            21 => (Kind::Point, false),
            23 => (Kind::PolyLine, false),
            25 => (Kind::Polygon, false),
            28 => (Kind::MultiPoint, false),
            _ => return None,
        })
    }
}

/// One feature's geometry. Points and multipoints use `Points`; lines and
/// polygons use `Parts`, one list per part (polygon rings repeat their first
/// point at the end, as in the file).
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    Null,
    Points(Vec<P3>),
    Parts(Vec<Vec<P3>>),
}

/// A `.dbf` column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// Up to 10 ASCII characters.
    pub name: String,
    /// `C` text, `N` / `F` number, `L` logical, `D` date (others are read as text).
    pub kind: char,
    pub len: u8,
    pub dec: u8,
}

impl Field {
    pub fn text(name: &str, len: u8) -> Field {
        Field {
            name: name.to_string(),
            kind: 'C',
            len,
            dec: 0,
        }
    }
    pub fn number(name: &str, len: u8, dec: u8) -> Field {
        Field {
            name: name.to_string(),
            kind: 'N',
            len,
            dec,
        }
    }
    fn is_numeric(&self) -> bool {
        matches!(self.kind, 'N' | 'F')
    }
}

/// A feature: geometry and one value per field, as the stored text with
/// padding removed (an empty string is an empty or null value).
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    pub geometry: Geometry,
    pub values: Vec<String>,
}

/// A whole shapefile.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub kind: Kind,
    pub has_z: bool,
    pub fields: Vec<Field>,
    pub features: Vec<Feature>,
}

/// What [`read`] found, with notes about anything it skipped or guessed.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadResult {
    pub layer: Layer,
    pub notes: Vec<String>,
}

/// The bytes of the three main files.
#[derive(Debug, Clone, PartialEq)]
pub struct Files {
    pub shp: Vec<u8>,
    pub shx: Vec<u8>,
    pub dbf: Vec<u8>,
}

/// The `.cpg` text that goes with what [`write`] makes.
pub const CPG: &str = "UTF-8";

// ── Reading ─────────────────────────────────────────────────────────────

struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len());
        match end {
            Some(e) => {
                let s = &self.b[self.at..e];
                self.at = e;
                Ok(s)
            }
            None => Err("the .shp file ends in the middle of a shape".into()),
        }
    }
    fn i32_le(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64_le(&mut self) -> Result<f64, String> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn count(&mut self, what: &str, max: usize) -> Result<usize, String> {
        let n = self.i32_le()?;
        if n < 0 || n as usize > max {
            return Err(format!("a shape has an impossible {what} count ({n})"));
        }
        Ok(n as usize)
    }
}

fn be_i32(b: &[u8], at: usize) -> i32 {
    i32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

/// Read a shapefile from its `.shp` bytes and, if there is one, its `.dbf`
/// and `.cpg` text. Records are read in order from the `.shp` itself, so a
/// missing or damaged `.shx` does not matter. Records deleted in the `.dbf`
/// are left out.
pub fn read(shp: &[u8], dbf: Option<&[u8]>, cpg: Option<&str>) -> Result<ReadResult, String> {
    if shp.len() < 100 || be_i32(shp, 0) != 9994 {
        return Err("not a shapefile (.shp header missing)".into());
    }
    let file_type = i32::from_le_bytes(shp[32..36].try_into().unwrap());
    if file_type == 31 {
        return Err("multipatch shapefiles are not supported".into());
    }
    let (kind, has_z) = Kind::from_code(file_type).ok_or_else(|| format!("shape type {file_type} is not supported"))?;
    let declared = (be_i32(shp, 24).max(0) as usize).saturating_mul(2);
    let end = if declared >= 100 && declared <= shp.len() {
        declared
    } else {
        shp.len()
    };
    let mut notes = Vec::new();
    let mut geoms = Vec::new();
    let mut at = 100;
    while at + 8 <= end {
        let len = be_i32(shp, at + 4);
        if len < 2 {
            return Err(format!("record {} has a bad length", geoms.len() + 1));
        }
        let start = at + 8;
        let stop = (len as usize)
            .checked_mul(2)
            .and_then(|l| start.checked_add(l))
            .filter(|&s| s <= shp.len())
            .ok_or_else(|| format!("the .shp file is cut short in record {}", geoms.len() + 1))?;
        geoms.push(read_shape(&shp[start..stop], kind)?);
        at = stop;
    }
    let (fields, rows, deleted) = match dbf {
        Some(d) => {
            let t = read_dbf(d, cpg)?;
            notes.extend(t.notes);
            (t.fields, t.rows, t.deleted)
        }
        None => {
            notes.push("no .dbf file: the shapes come without attributes".into());
            (Vec::new(), Vec::new(), Vec::new())
        }
    };
    if dbf.is_some() && rows.len() != geoms.len() {
        notes.push(format!(
            "the .dbf has {} record(s) for {} shape(s); only the first {} are paired",
            rows.len(),
            geoms.len(),
            rows.len().min(geoms.len())
        ));
    }
    let mut features = Vec::with_capacity(geoms.len());
    let mut skipped_deleted = 0;
    for (i, geometry) in geoms.into_iter().enumerate() {
        if dbf.is_some() && i >= rows.len() {
            break;
        }
        if deleted.get(i).copied().unwrap_or(false) {
            skipped_deleted += 1;
            continue;
        }
        let values = rows
            .get(i)
            .cloned()
            .unwrap_or_else(|| vec![String::new(); fields.len()]);
        features.push(Feature { geometry, values });
    }
    if skipped_deleted > 0 {
        notes.push(format!(
            "{skipped_deleted} record(s) marked deleted in the .dbf were left out"
        ));
    }
    Ok(ReadResult {
        layer: Layer {
            kind,
            has_z,
            fields,
            features,
        },
        notes,
    })
}

fn read_shape(b: &[u8], kind: Kind) -> Result<Geometry, String> {
    let mut c = Cursor { b, at: 0 };
    let code = c.i32_le()?;
    if code == 0 {
        return Ok(Geometry::Null);
    }
    let (k, z) = Kind::from_code(code).ok_or_else(|| format!("a record has shape type {code}"))?;
    if k != kind {
        return Err(format!("a {} record in a {} shapefile", k.name(), kind.name()));
    }
    // Never more points than the bytes could hold.
    let max = b.len() / 16 + 1;
    match k {
        Kind::Point => {
            let x = c.f64_le()?;
            let y = c.f64_le()?;
            let zv = if z { c.f64_le()? } else { 0.0 };
            if x.is_nan() || y.is_nan() {
                return Ok(Geometry::Null);
            }
            Ok(Geometry::Points(vec![P3::new(x, y, finite_or_zero(zv))]))
        }
        Kind::MultiPoint => {
            c.take(32)?;
            let n = c.count("point", max)?;
            let mut pts = Vec::with_capacity(n);
            for _ in 0..n {
                let x = c.f64_le()?;
                let y = c.f64_le()?;
                pts.push(P3::new(x, y, 0.0));
            }
            if z {
                c.take(16)?;
                for p in pts.iter_mut() {
                    p.z = finite_or_zero(c.f64_le()?);
                }
            }
            Ok(Geometry::Points(pts))
        }
        Kind::PolyLine | Kind::Polygon => {
            c.take(32)?;
            let nparts = c.count("part", max)?;
            let npoints = c.count("point", max)?;
            let mut starts = Vec::with_capacity(nparts);
            for _ in 0..nparts {
                let s = c.i32_le()?;
                if s < 0 || s as usize > npoints || starts.last().is_some_and(|&l| s as usize <= l) {
                    return Err("a shape has its parts out of order".into());
                }
                starts.push(s as usize);
            }
            if nparts > 0 && starts[0] != 0 {
                return Err("a shape's first part does not start at its first point".into());
            }
            let mut pts = Vec::with_capacity(npoints);
            for _ in 0..npoints {
                let x = c.f64_le()?;
                let y = c.f64_le()?;
                pts.push(P3::new(x, y, 0.0));
            }
            if z {
                c.take(16)?;
                for p in pts.iter_mut() {
                    p.z = finite_or_zero(c.f64_le()?);
                }
            }
            let mut parts = Vec::with_capacity(nparts);
            for (i, &s) in starts.iter().enumerate() {
                let e = starts.get(i + 1).copied().unwrap_or(npoints);
                parts.push(pts[s..e].to_vec());
            }
            Ok(Geometry::Parts(parts))
        }
    }
}

fn finite_or_zero(v: f64) -> f64 {
    // M and Z "no data" values are below -1e38.
    if v.is_finite() && v > -1e38 {
        v
    } else {
        0.0
    }
}

struct Table {
    fields: Vec<Field>,
    rows: Vec<Vec<String>>,
    deleted: Vec<bool>,
    notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Utf8,
    Cp1252,
}

fn read_dbf(d: &[u8], cpg: Option<&str>) -> Result<Table, String> {
    if d.len() < 33 {
        return Err("the .dbf file is too short".into());
    }
    let nrec = u32::from_le_bytes(d[4..8].try_into().unwrap()) as usize;
    let hlen = u16::from_le_bytes(d[8..10].try_into().unwrap()) as usize;
    let rlen = u16::from_le_bytes(d[10..12].try_into().unwrap()) as usize;
    let ldid = d[29];
    if hlen > d.len() || hlen < 33 || rlen == 0 {
        return Err("the .dbf header is damaged".into());
    }
    // Every column takes its width in the record, but only the ones read
    // here become fields.
    struct Column<'a> {
        name: &'a [u8],
        kind: char,
        width: usize,
        dec: u8,
        off: usize,
    }
    let mut columns = Vec::new();
    let mut off = 1usize; // deletion flag
    let mut at = 32;
    while at + 32 <= hlen && d[at] != 0x0D {
        let raw = &d[at..at + 11];
        let name_end = raw.iter().position(|&c| c == 0).unwrap_or(11);
        let kind = d[at + 11] as char;
        let (len, dec) = (d[at + 16], d[at + 17]);
        // FoxPro and GDAL keep text columns wider than 255 in two bytes.
        let width = if kind == 'C' {
            len as usize + 256 * dec as usize
        } else {
            len as usize
        };
        columns.push(Column {
            name: &raw[..name_end],
            kind,
            width,
            dec,
            off,
        });
        off += width;
        at += 32;
    }
    if off > rlen {
        return Err("the .dbf fields do not fit its record length".into());
    }
    // Which text encoding: the .cpg says, then the language byte, then a guess.
    let mut note = None;
    let declared = cpg.map(|s| s.trim().trim_start_matches('\u{feff}').trim().to_ascii_uppercase());
    let enc = match declared.as_deref() {
        Some("UTF-8" | "UTF8" | "65001") => Some(Encoding::Utf8),
        Some(
            "1252" | "CP1252" | "WINDOWS-1252" | "ANSI 1252" | "ISO-8859-1" | "ISO88591" | "8859-1" | "88591"
            | "LATIN1" | "28591",
        ) => Some(Encoding::Cp1252),
        Some(other) if !other.is_empty() => {
            note = Some(format!(
                "the .cpg names code page {other}, which is read here as UTF-8 or Windows-1252"
            ));
            None
        }
        _ => match ldid {
            0x57 | 0x03 | 0x58 | 0x59 => Some(Encoding::Cp1252),
            _ => None,
        },
    };
    // Columns read here: text, numbers, logicals and dates. Binary and memo
    // columns (FoxPro I, B, Y, T, @, +, O, M and the like) would only come
    // in as garbage, so they are left out.
    let decode = |v: &[u8], enc: Encoding| -> String {
        match enc {
            Encoding::Utf8 => String::from_utf8_lossy(v).into_owned(),
            Encoding::Cp1252 => v.iter().map(|&b| cp1252(b)).collect(),
        }
    };
    let mut skipped = Vec::new();
    let mut cut_wide = Vec::new();
    let mut kept: Vec<&Column> = Vec::new();
    let mut rows = Vec::with_capacity(nrec.min(d.len() / rlen + 1));
    let mut deleted = Vec::with_capacity(rows.capacity());
    let mut raw_rows: Vec<&[u8]> = Vec::with_capacity(rows.capacity());
    for r in 0..nrec {
        let Some(s) = r.checked_mul(rlen).and_then(|o| o.checked_add(hlen)) else {
            break;
        };
        if s.checked_add(rlen).is_none_or(|e| e > d.len()) {
            break;
        }
        let rec = &d[s..s + rlen];
        deleted.push(rec[0] == b'*');
        raw_rows.push(rec);
    }
    let enc = enc.unwrap_or_else(|| {
        let names_utf8 = columns.iter().all(|c| std::str::from_utf8(c.name).is_ok());
        let all_utf8 = raw_rows.iter().all(|rec| {
            columns
                .iter()
                .all(|c| std::str::from_utf8(&rec[c.off..c.off + c.width]).is_ok())
        });
        if all_utf8 && names_utf8 {
            Encoding::Utf8
        } else {
            Encoding::Cp1252
        }
    });
    let mut fields = Vec::new();
    for c in &columns {
        let name = field_name(c.name, enc);
        if !matches!(c.kind, 'C' | 'N' | 'F' | 'L' | 'D') || c.width == 0 {
            skipped.push(if name.is_empty() { "(no name)".to_string() } else { name });
            continue;
        }
        if c.width > 254 {
            cut_wide.push(name.clone());
        }
        let (len, dec) = if c.kind == 'C' {
            (c.width.min(254) as u8, 0)
        } else {
            (c.width as u8, c.dec)
        };
        fields.push(Field {
            name,
            kind: c.kind,
            len,
            dec,
        });
        kept.push(c);
    }
    for rec in raw_rows {
        let row = kept
            .iter()
            .map(|c| {
                let s = decode(&rec[c.off..c.off + c.width], enc);
                let s = s.trim_matches(|ch: char| ch == ' ' || ch == '\0');
                // GDAL and ArcGIS write an empty number or date as asterisks.
                if matches!(c.kind, 'N' | 'F' | 'D') && !s.is_empty() && s.bytes().all(|b| b == b'*') {
                    return String::new();
                }
                let mut s = s.to_string();
                if s.len() > 254 {
                    let mut cut = 254;
                    while !s.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    s.truncate(cut);
                }
                s
            })
            .collect();
        rows.push(row);
    }
    let mut notes: Vec<String> = note.into_iter().collect();
    if !skipped.is_empty() {
        notes.push(format!(
            "column(s) {} hold binary or memo values this plugin cannot read and were left out",
            skipped.join(", ")
        ));
    }
    if !cut_wide.is_empty() {
        notes.push(format!(
            "text column(s) {} are wider than 254 characters; longer values were cut to 254",
            cut_wide.join(", ")
        ));
    }
    Ok(Table {
        fields,
        rows,
        deleted,
        notes,
    })
}

/// A column name as the file stores it: up to the first NUL, in the file's
/// code page, a character cut off at the end of the 11 bytes dropped.
fn field_name(raw: &[u8], enc: Encoding) -> String {
    let s = match enc {
        Encoding::Utf8 => match std::str::from_utf8(raw) {
            Ok(s) => s.to_string(),
            Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&raw[..e.valid_up_to()]).into_owned(),
            Err(_) => String::from_utf8_lossy(raw).into_owned(),
        },
        Encoding::Cp1252 => raw.iter().map(|&b| cp1252(b)).collect(),
    };
    s.trim().to_string()
}

fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

// ── Writing ─────────────────────────────────────────────────────────────

struct Bounds {
    min: [f64; 3],
    max: [f64; 3],
}

impl Bounds {
    fn new() -> Self {
        Bounds {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        }
    }
    fn add(&mut self, p: &P3) {
        for (i, v) in [p.x, p.y, p.z].into_iter().enumerate() {
            self.min[i] = self.min[i].min(v);
            self.max[i] = self.max[i].max(v);
        }
    }
    fn get(&self, i: usize) -> (f64, f64) {
        if self.min[i] <= self.max[i] {
            (self.min[i], self.max[i])
        } else {
            (0.0, 0.0)
        }
    }
}

fn put_f64(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// The value the format reads as "no data" for M (anything below -1e38).
const NO_DATA: f64 = -1e39;

fn header(code: i32, words: usize, b: &Bounds) -> Vec<u8> {
    let mut h = Vec::with_capacity(100);
    h.extend_from_slice(&9994i32.to_be_bytes());
    h.extend_from_slice(&[0u8; 20]);
    h.extend_from_slice(&(words as i32).to_be_bytes());
    put_i32(&mut h, 1000);
    put_i32(&mut h, code);
    let (x0, x1) = b.get(0);
    let (y0, y1) = b.get(1);
    let (z0, z1) = b.get(2);
    for v in [x0, y0, x1, y1, z0, z1, 0.0, 0.0] {
        put_f64(&mut h, v);
    }
    h
}

/// Write a layer. Polygon rings are written as given, so the caller puts
/// outer rings clockwise and holes counter-clockwise (see
/// [`orient_polygon`]); every ring is closed here if it is not already.
/// `date` is the `(year, month, day)` written into the `.dbf` header.
pub fn write(layer: &Layer, date: (u16, u8, u8)) -> Result<Files, String> {
    let z = layer.has_z && layer.kind == Kind::Point;
    if layer.has_z && !z {
        return Err("only point files are written with Z".into());
    }
    let code = layer.kind.code(z);
    let mut all = Bounds::new();
    let mut shp_body = Vec::new();
    let mut shx_body = Vec::new();
    for (i, f) in layer.features.iter().enumerate() {
        if f.values.len() != layer.fields.len() {
            return Err(format!(
                "feature {} has {} value(s) for {} field(s)",
                i + 1,
                f.values.len(),
                layer.fields.len()
            ));
        }
        let content =
            shape_bytes(layer.kind, z, &f.geometry, &mut all).map_err(|e| format!("feature {}: {e}", i + 1))?;
        let offset_words = (100 + shp_body.len()) / 2;
        shx_body.extend_from_slice(&(offset_words as i32).to_be_bytes());
        shx_body.extend_from_slice(&((content.len() / 2) as i32).to_be_bytes());
        shp_body.extend_from_slice(&((i + 1) as i32).to_be_bytes());
        shp_body.extend_from_slice(&((content.len() / 2) as i32).to_be_bytes());
        shp_body.extend_from_slice(&content);
    }
    let mut shp = header(code, (100 + shp_body.len()) / 2, &all);
    shp.extend_from_slice(&shp_body);
    let mut shx = header(code, (100 + shx_body.len()) / 2, &all);
    shx.extend_from_slice(&shx_body);
    let dbf = write_dbf(layer, date)?;
    Ok(Files { shp, shx, dbf })
}

fn shape_bytes(kind: Kind, z: bool, g: &Geometry, all: &mut Bounds) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let finite = |p: &P3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    match (kind, g) {
        (_, Geometry::Null) => put_i32(&mut out, 0),
        (Kind::Point, Geometry::Points(pts)) => {
            let [p] = pts.as_slice() else {
                return Err("a point feature needs exactly one point".into());
            };
            if !finite(p) {
                return Err("a coordinate is not a number".into());
            }
            all.add(p);
            put_i32(&mut out, kind.code(z));
            put_f64(&mut out, p.x);
            put_f64(&mut out, p.y);
            if z {
                put_f64(&mut out, p.z);
                // No measure: the spec's "no data" (below -1e38).
                put_f64(&mut out, NO_DATA);
            }
        }
        (Kind::MultiPoint, Geometry::Points(pts)) => {
            let mut b = Bounds::new();
            for p in pts {
                if !finite(p) {
                    return Err("a coordinate is not a number".into());
                }
                b.add(p);
                all.add(p);
            }
            put_i32(&mut out, kind.code(false));
            for v in [b.get(0).0, b.get(1).0, b.get(0).1, b.get(1).1] {
                put_f64(&mut out, v);
            }
            put_i32(&mut out, pts.len() as i32);
            for p in pts {
                put_f64(&mut out, p.x);
                put_f64(&mut out, p.y);
            }
        }
        (Kind::PolyLine | Kind::Polygon, Geometry::Parts(parts)) => {
            let mut rings: Vec<Vec<P3>> = Vec::with_capacity(parts.len());
            for part in parts {
                let mut r = part.clone();
                if kind == Kind::Polygon {
                    if r.len() < 3 {
                        return Err("a polygon ring has fewer than three points".into());
                    }
                    if r.first().map(|p| (p.x, p.y)) != r.last().map(|p| (p.x, p.y)) {
                        r.push(r[0]);
                    }
                } else if r.len() < 2 {
                    return Err("a line part has fewer than two points".into());
                }
                rings.push(r);
            }
            if rings.is_empty() {
                return Err("a shape with no parts".into());
            }
            let mut b = Bounds::new();
            for p in rings.iter().flatten() {
                if !finite(p) {
                    return Err("a coordinate is not a number".into());
                }
                b.add(p);
                all.add(p);
            }
            put_i32(&mut out, kind.code(false));
            for v in [b.get(0).0, b.get(1).0, b.get(0).1, b.get(1).1] {
                put_f64(&mut out, v);
            }
            put_i32(&mut out, rings.len() as i32);
            put_i32(&mut out, rings.iter().map(Vec::len).sum::<usize>() as i32);
            let mut start = 0;
            for r in &rings {
                put_i32(&mut out, start as i32);
                start += r.len();
            }
            for p in rings.iter().flatten() {
                put_f64(&mut out, p.x);
                put_f64(&mut out, p.y);
            }
        }
        _ => return Err(format!("the geometry does not fit a {} file", kind.name())),
    }
    Ok(out)
}

/// The width a number takes as written by [`format_number`].
pub fn number_width(v: f64, dec: u8) -> usize {
    format!("{v:.*}", dec as usize).len()
}

/// A number as a `.dbf` N field stores it (before padding).
pub fn format_number(v: f64, dec: u8) -> String {
    let s = format!("{v:.*}", dec as usize);
    if s.starts_with("-0") && s.trim_start_matches(['-', '0', '.']).is_empty() {
        s[1..].to_string()
    } else {
        s
    }
}

/// Most columns a `.dbf` takes (dBase III and the readers that follow it).
pub const MAX_FIELDS: usize = 255;

/// Make every column name one that [`write`] takes: ASCII letters, digits
/// and `_` (anything else becomes `_`), 1 to 10 characters, no two the same
/// in any letter case. Names already valid and unique stay as they are.
/// Returns each change as `(old, new)`.
pub fn fix_field_names(fields: &mut [Field]) -> Vec<(String, String)> {
    let mut changed = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    for f in fields.iter_mut() {
        let mut base: String = f
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .take(10)
            .collect();
        if base.is_empty() {
            base = "FIELD".into();
        }
        let mut name = base.clone();
        let mut k = 1;
        while taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
            let tail = format!("_{k}");
            let keep = 10usize.saturating_sub(tail.len()).min(base.len());
            name = format!("{}{tail}", &base[..keep]);
            k += 1;
        }
        taken.push(name.clone());
        if name != f.name {
            changed.push((std::mem::replace(&mut f.name, name.clone()), name));
        }
    }
    changed
}

fn write_dbf(layer: &Layer, (y, m, d): (u16, u8, u8)) -> Result<Vec<u8>, String> {
    let n = layer.fields.len();
    if n > MAX_FIELDS {
        return Err(format!("{n} columns; a .dbf holds at most {MAX_FIELDS}"));
    }
    for f in &layer.fields {
        if f.name.is_empty() || f.name.len() > 10 || !f.name.is_ascii() {
            return Err(format!("field name {:?} must be 1 to 10 ASCII characters", f.name));
        }
        if f.len == 0 {
            return Err(format!("field {} has no width", f.name));
        }
    }
    let rlen: usize = 1 + layer.fields.iter().map(|f| f.len as usize).sum::<usize>();
    let hlen = 32 + 32 * n + 1;
    if rlen > u16::MAX as usize {
        return Err("the attribute record is longer than a .dbf allows".into());
    }
    let mut out = Vec::with_capacity(hlen + rlen * layer.features.len() + 1);
    out.push(0x03);
    out.push((y.saturating_sub(1900)).min(255) as u8);
    out.push(m);
    out.push(d);
    out.extend_from_slice(&(layer.features.len() as u32).to_le_bytes());
    out.extend_from_slice(&(hlen as u16).to_le_bytes());
    out.extend_from_slice(&(rlen as u16).to_le_bytes());
    out.extend_from_slice(&[0u8; 20]); // language byte 0: the .cpg names UTF-8
    for f in &layer.fields {
        let mut name = [0u8; 11];
        name[..f.name.len()].copy_from_slice(f.name.as_bytes());
        out.extend_from_slice(&name);
        out.push(f.kind as u8);
        out.extend_from_slice(&[0u8; 4]);
        out.push(f.len);
        out.push(f.dec);
        out.extend_from_slice(&[0u8; 14]);
    }
    out.push(0x0D);
    for (i, feat) in layer.features.iter().enumerate() {
        out.push(b' ');
        for (f, v) in layer.fields.iter().zip(&feat.values) {
            let w = f.len as usize;
            let mut bytes: Vec<u8> = v.as_bytes().to_vec();
            if bytes.len() > w {
                if f.kind == 'C' {
                    // Cut on a character boundary.
                    let mut cut = w;
                    while !v.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    bytes.truncate(cut);
                } else {
                    return Err(format!(
                        "feature {}: value {v:?} does not fit field {} ({} wide)",
                        i + 1,
                        f.name,
                        f.len
                    ));
                }
            }
            let pad = w - bytes.len();
            if f.is_numeric() {
                out.extend(std::iter::repeat_n(b' ', pad));
                out.extend_from_slice(&bytes);
            } else {
                out.extend_from_slice(&bytes);
                out.extend(std::iter::repeat_n(b' ', pad));
            }
        }
    }
    out.push(0x1A);
    Ok(out)
}

// ── Polygon rings ───────────────────────────────────────────────────────

/// One polygon: an outer ring and its holes, as open point lists (the
/// closing point is not repeated).
#[derive(Debug, Clone, PartialEq)]
pub struct Polygon {
    pub outer: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

fn open_ring(part: &[P3]) -> Vec<Pt> {
    let mut r: Vec<Pt> = Vec::with_capacity(part.len());
    for p in part {
        let q = p.xy();
        if r.last() != Some(&q) {
            r.push(q);
        }
    }
    while r.len() > 1 && r.first() == r.last() {
        r.pop();
    }
    r
}

/// Sort a polygon record's rings into outer rings and holes. The format
/// puts outer rings clockwise and holes counter-clockwise; a hole goes to
/// an outer ring that contains it (see below). Files that ignore the rule
/// (every ring the same way round) get every ring as an outer ring, and a
/// "hole" that no outer ring contains becomes an outer ring too. A hole
/// goes to the smallest outer ring that is larger than it and holds most of
/// its corners, so an island inside a hole never takes the hole.
pub fn polygons(parts: &[Vec<P3>]) -> Vec<Polygon> {
    let rings: Vec<Vec<Pt>> = parts.iter().map(|p| open_ring(p)).filter(|r| r.len() >= 3).collect();
    let areas: Vec<f64> = rings.iter().map(|r| polygon_signed_area(r)).collect();
    let any_cw = areas.iter().any(|&a| a < 0.0);
    let any_ccw = areas.iter().any(|&a| a > 0.0);
    let mut out: Vec<Polygon> = Vec::new();
    let mut holes = Vec::new();
    for (r, &a) in rings.iter().zip(&areas) {
        if a == 0.0 {
            continue;
        }
        if a < 0.0 || !(any_cw && any_ccw) {
            out.push(Polygon {
                outer: r.clone(),
                holes: Vec::new(),
            });
        } else {
            holes.push(r.clone());
        }
    }
    for h in holes {
        // The host is larger than the hole and has the hole's corners
        // inside it (most of them: a corner may sit on the boundary). An
        // island drawn inside the hole is smaller, so it never hosts it.
        let hole_area = polygon_signed_area(&h).abs();
        let probe = interior_point(&h).unwrap_or(h[0]);
        let smallest = |test: &dyn Fn(&Polygon) -> bool| {
            out.iter()
                .enumerate()
                .filter(|(_, p)| polygon_signed_area(&p.outer).abs() > hole_area && test(p))
                .min_by(|a, b| {
                    polygon_signed_area(&a.1.outer)
                        .abs()
                        .total_cmp(&polygon_signed_area(&b.1.outer).abs())
                })
                .map(|(i, _)| i)
        };
        let host = smallest(&|p: &Polygon| {
            let inside = h.iter().filter(|&&q| point_in_polygon(q, &p.outer)).count();
            2 * inside > h.len()
        })
        // Every corner on the boundary: fall back to a point inside the hole.
        .or_else(|| smallest(&|p: &Polygon| point_in_polygon(probe, &p.outer)));
        match host {
            Some(i) => out[i].holes.push(h),
            None => out.push(Polygon {
                outer: h,
                holes: Vec::new(),
            }),
        }
    }
    out
}

/// Where a label belongs inside a polygon with holes: on a few horizontal
/// lines, the middle of the widest span that is inside the outer ring and
/// outside every hole (even-odd over all rings), or the centroid when it is
/// further from the boundary.
pub fn label_point(p: &Polygon) -> Option<Pt> {
    if p.holes.is_empty() {
        return interior_point(&p.outer);
    }
    let rings: Vec<&Vec<Pt>> = std::iter::once(&p.outer).chain(p.holes.iter()).collect();
    let inside = |q: Pt| point_in_polygon(q, &p.outer) && !p.holes.iter().any(|h| point_in_polygon(q, h));
    let clearance = |q: Pt| {
        rings
            .iter()
            .map(|r| crate::geom::distance_to_boundary(q, r))
            .fold(f64::INFINITY, f64::min)
    };
    let mut best: Option<(f64, Pt)> = None;
    if let Some(c) = crate::geom::polygon_centroid(&p.outer).filter(|&c| inside(c)) {
        best = Some((clearance(c), c));
    }
    let bb = crate::geom::BBox::of(&p.outer);
    const LINES: usize = 31;
    for k in 1..=LINES {
        let y = bb.min.y + bb.height() * k as f64 / (LINES + 1) as f64;
        let mut xs = Vec::new();
        for r in &rings {
            let n = r.len();
            for i in 0..n {
                let (a, b) = (r[i], r[(i + 1) % n]);
                if (a.y > y) != (b.y > y) {
                    xs.push(a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y));
                }
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks_exact(2) {
            let c = Pt::new((pair[0] + pair[1]) / 2.0, y);
            if !inside(c) {
                continue;
            }
            let d = clearance(c);
            if best.is_none_or(|(bd, _)| d > bd) {
                best = Some((d, c));
            }
        }
    }
    best.map(|(_, q)| q).or_else(|| interior_point(&p.outer))
}

/// The rings of one polygon in file order and orientation: the outer ring
/// clockwise, each hole counter-clockwise, each closed.
pub fn orient_polygon(outer: &[Pt], holes: &[Vec<Pt>]) -> Vec<Vec<P3>> {
    let ring = |pts: &[Pt], clockwise: bool| {
        let mut r: Vec<Pt> = pts.to_vec();
        if (polygon_signed_area(&r) < 0.0) != clockwise {
            r.reverse();
        }
        let mut out: Vec<P3> = r.iter().map(|p| P3::new(p.x, p.y, 0.0)).collect();
        if let Some(&f) = out.first() {
            out.push(f);
        }
        out
    };
    std::iter::once(ring(outer, true))
        .chain(holes.iter().map(|h| ring(h, false)))
        .collect()
}

/// Civil date from days since 1970-01-01 (for the `.dbf` header).
pub fn civil_from_days(days: i64) -> (u16, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((y + i64::from(m <= 2)) as u16, m as u8, d as u8)
}

// ── Coordinate systems ──────────────────────────────────────────────────

pub mod prj {
    //! The coordinate system of a `.prj` file.

    use crate::tm3::{Ellipsoid, Tm3Zone, TransverseMercator, TM3_FALSE_EASTING, TM3_FALSE_NORTHING, TM3_K0};

    /// What a `.prj` describes, as far as the plugin can use it.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Crs {
        /// One of the Indonesian TM-3 zones.
        Tm3(Tm3Zone),
        /// Another Transverse Mercator grid in metres (UTM, for example).
        Tm { name: String, tm: TransverseMercator },
        /// Longitude and latitude in degrees.
        Geographic { name: String },
    }

    impl Crs {
        pub fn describe(&self) -> String {
            match self {
                Crs::Tm3(z) => format!("TM-3 zone {z}"),
                Crs::Tm { name, .. } => name.replace('_', " "),
                Crs::Geographic { name } => format!("{} (longitude/latitude)", name.replace('_', " ")),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Arg {
        Text(String),
        Num(f64),
        Node(Node),
    }

    #[derive(Debug, Clone, PartialEq)]
    struct Node {
        name: String,
        args: Vec<Arg>,
    }

    impl Node {
        fn child(&self, name: &str) -> Option<&Node> {
            self.args.iter().find_map(|a| match a {
                Arg::Node(n) if n.name.eq_ignore_ascii_case(name) => Some(n),
                _ => None,
            })
        }
        fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
            self.args.iter().filter_map(move |a| match a {
                Arg::Node(n) if n.name.eq_ignore_ascii_case(name) => Some(n),
                _ => None,
            })
        }
        fn text(&self, i: usize) -> Option<&str> {
            match self.args.get(i) {
                Some(Arg::Text(s)) => Some(s),
                _ => None,
            }
        }
        fn num(&self, i: usize) -> Option<f64> {
            match self.args.get(i) {
                Some(Arg::Num(v)) => Some(*v),
                _ => None,
            }
        }
    }

    struct Parser<'a> {
        s: &'a [u8],
        at: usize,
    }

    impl Parser<'_> {
        fn ws(&mut self) {
            while self.at < self.s.len() && self.s[self.at].is_ascii_whitespace() {
                self.at += 1;
            }
        }
        fn ident(&mut self) -> Result<String, String> {
            self.ws();
            let start = self.at;
            while self.at < self.s.len() && (self.s[self.at].is_ascii_alphanumeric() || self.s[self.at] == b'_') {
                self.at += 1;
            }
            let name = String::from_utf8_lossy(&self.s[start..self.at]).into_owned();
            if name.is_empty() {
                return Err("the .prj is not WKT".into());
            }
            self.ws();
            Ok(name)
        }
        fn opening(&self) -> Option<u8> {
            match self.s.get(self.at) {
                Some(b'[') => Some(b']'),
                Some(b'(') => Some(b')'),
                _ => None,
            }
        }
        fn node(&mut self, depth: usize) -> Result<Node, String> {
            let name = self.ident()?;
            if self.opening().is_none() {
                return Err(format!("the .prj has {name} without brackets"));
            }
            self.body(name, depth)
        }
        fn body(&mut self, name: String, depth: usize) -> Result<Node, String> {
            if depth > 32 {
                return Err("the .prj is nested too deeply".into());
            }
            let close = self
                .opening()
                .ok_or_else(|| format!("the .prj has {name} without brackets"))?;
            self.at += 1;
            let mut args = Vec::new();
            loop {
                self.ws();
                match self.s.get(self.at) {
                    None => return Err("the .prj ends early".into()),
                    Some(&c) if c == close => {
                        self.at += 1;
                        break;
                    }
                    Some(b',') => self.at += 1,
                    Some(b'"') => {
                        self.at += 1;
                        let st = self.at;
                        while self.at < self.s.len() && self.s[self.at] != b'"' {
                            self.at += 1;
                        }
                        args.push(Arg::Text(String::from_utf8_lossy(&self.s[st..self.at]).into_owned()));
                        self.at += 1;
                    }
                    Some(c) if c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.') => {
                        let st = self.at;
                        while self.at < self.s.len()
                            && (self.s[self.at].is_ascii_digit()
                                || matches!(self.s[self.at], b'-' | b'+' | b'.' | b'e' | b'E'))
                        {
                            self.at += 1;
                        }
                        let t = String::from_utf8_lossy(&self.s[st..self.at]).into_owned();
                        args.push(Arg::Num(
                            t.parse().map_err(|_| format!("the .prj has a bad number {t}"))?,
                        ));
                    }
                    Some(_) => {
                        // A keyword node, or a bare word such as the EAST
                        // of AXIS["Easting",EAST] in OGC WKT.
                        let word = self.ident()?;
                        if self.opening().is_some() {
                            args.push(Arg::Node(self.body(word, depth + 1)?));
                        } else {
                            args.push(Arg::Text(word));
                        }
                    }
                }
            }
            Ok(Node { name, args })
        }
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    fn convert_hint() -> &'static str {
        "convert it first, e.g. ogr2ogr -t_srs EPSG:23834 out.shp in.shp (23830–23845 are TM-3 46.2–54.1)"
    }

    /// Check the datum: DGN95, WGS 84 and SRGI2013 all sit on the WGS 84 or
    /// GRS 1980 ellipsoid, a tenth of a millimetre apart, and are used as
    /// one here (PROJ also converts between them without a shift).
    fn check_geogcs(g: &Node) -> Result<String, String> {
        let name = g.text(0).unwrap_or("").to_string();
        let datum = g.child("DATUM").ok_or("the .prj has no datum")?;
        let sph = datum
            .child("SPHEROID")
            .or_else(|| datum.child("ELLIPSOID"))
            .ok_or("the .prj has no ellipsoid")?;
        let (a, rf) = (sph.num(1).unwrap_or(0.0), sph.num(2).unwrap_or(0.0));
        let wgs = close(a, 6_378_137.0, 1e-3) && (close(rf, 298.257_223_563, 1e-6) || close(rf, 298.257_222_101, 1e-6));
        if !wgs {
            return Err(format!(
                "its datum {} is not DGN95, WGS 84 or SRGI2013; {}",
                datum.text(0).unwrap_or("?"),
                convert_hint()
            ));
        }
        if let Some(pm) = g.child("PRIMEM") {
            if pm.num(1).is_some_and(|v| v != 0.0) {
                return Err(format!("its prime meridian is not Greenwich; {}", convert_hint()));
            }
        }
        if let Some(u) = g.child("UNIT") {
            if u.num(1).is_some_and(|v| !close(v, std::f64::consts::PI / 180.0, 1e-9)) {
                return Err(format!("its angles are not in degrees; {}", convert_hint()));
            }
        }
        Ok(name)
    }

    /// Read a `.prj`.
    pub fn parse(text: &str) -> Result<Crs, String> {
        let t = text.trim().trim_start_matches('\u{feff}');
        let root = Parser { s: t.as_bytes(), at: 0 }.node(0)?;
        match root.name.to_ascii_uppercase().as_str() {
            "GEOGCS" => Ok(Crs::Geographic {
                name: check_geogcs(&root)?,
            }),
            "PROJCS" => {
                let name = root.text(0).unwrap_or("").to_string();
                let g = root.child("GEOGCS").ok_or("the .prj has no GEOGCS")?;
                check_geogcs(g)?;
                let method = root
                    .child("PROJECTION")
                    .and_then(|p| p.text(0))
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !(method == "transverse_mercator" || method == "gauss_kruger") {
                    return Err(format!("{name} uses the {method} projection; {}", convert_hint()));
                }
                let param = |keys: &[&str]| {
                    root.children("PARAMETER").find_map(|p| {
                        let k = p.text(0)?.to_ascii_lowercase();
                        keys.contains(&k.as_str()).then(|| p.num(1)).flatten()
                    })
                };
                let fe = param(&["false_easting"]).unwrap_or(0.0);
                let fnn = param(&["false_northing"]).unwrap_or(0.0);
                let cm = param(&["central_meridian", "longitude_of_center", "longitude_of_origin"])
                    .ok_or("the .prj has no central meridian")?;
                let k = param(&["scale_factor"]).unwrap_or(1.0);
                let lat0 = param(&["latitude_of_origin", "latitude_of_center"]).unwrap_or(0.0);
                if lat0 != 0.0 {
                    return Err(format!("{name} has its origin off the equator; {}", convert_hint()));
                }
                let unit = root.child("UNIT").and_then(|u| u.num(1)).unwrap_or(1.0);
                if !close(unit, 1.0, 1e-9) {
                    return Err(format!("{name} is not in metres; {}", convert_hint()));
                }
                if close(k, TM3_K0, 1e-9) && close(fe, TM3_FALSE_EASTING, 1e-6) && close(fnn, TM3_FALSE_NORTHING, 1e-6)
                {
                    if let Some(z) = Tm3Zone::all().find(|z| close(z.central_meridian(), cm, 1e-9)) {
                        return Ok(Crs::Tm3(z));
                    }
                }
                Ok(Crs::Tm {
                    name,
                    tm: TransverseMercator::new(Ellipsoid::WGS84, cm, k, fe, fnn),
                })
            }
            other => Err(format!(
                "the .prj starts with {other}; save it as ESRI WKT 1 (PROJCS or GEOGCS) or {}",
                convert_hint()
            )),
        }
    }

    /// The ESRI `.prj` text of a TM-3 zone, as ArcGIS and PROJ write it.
    pub fn tm3(zone: Tm3Zone) -> String {
        format!(
            "PROJCS[\"DGN_1995_Indonesia_TM-3_Zone_{zone}\",GEOGCS[\"GCS_DGN_1995\",\
DATUM[\"D_Datum_Geodesi_Nasional_1995\",SPHEROID[\"WGS_1984\",6378137.0,298.257223563]],\
PRIMEM[\"Greenwich\",0.0],UNIT[\"Degree\",0.0174532925199433]],PROJECTION[\"Transverse_Mercator\"],\
PARAMETER[\"False_Easting\",200000.0],PARAMETER[\"False_Northing\",1500000.0],\
PARAMETER[\"Central_Meridian\",{:.1}],PARAMETER[\"Scale_Factor\",0.9999],\
PARAMETER[\"Latitude_Of_Origin\",0.0],UNIT[\"Meter\",1.0]]",
            zone.central_meridian()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::prj::{self, Crs};
    use super::*;
    use crate::tm3::Tm3Zone;

    fn square(x: f64, y: f64, w: f64, clockwise: bool) -> Vec<P3> {
        let mut r = vec![
            P3::new(x, y, 0.0),
            P3::new(x, y + w, 0.0),
            P3::new(x + w, y + w, 0.0),
            P3::new(x + w, y, 0.0),
        ];
        if !clockwise {
            r.reverse();
        }
        r.push(r[0]);
        r
    }

    fn parcels() -> Layer {
        Layer {
            kind: Kind::Polygon,
            has_z: false,
            fields: vec![
                Field::text("NIB", 14),
                Field::number("LUAS", 16, 3),
                Field::text("PEMILIK", 40),
            ],
            features: vec![
                Feature {
                    geometry: Geometry::Parts(vec![square(700_000.0, 9_300_000.0, 20.0, true)]),
                    values: vec!["10010101000001".into(), "400.000".into(), "Siti Rahayu".into()],
                },
                Feature {
                    geometry: Geometry::Parts(vec![
                        square(700_100.0, 9_300_000.0, 30.0, true),
                        square(700_110.0, 9_300_010.0, 5.0, false),
                    ]),
                    values: vec!["10010101000002".into(), "875.000".into(), "Ñoño “Ölçü” 甲".into()],
                },
                Feature {
                    geometry: Geometry::Null,
                    values: vec![String::new(), String::new(), String::new()],
                },
            ],
        }
    }

    #[test]
    fn polygon_file_layout_matches_the_specification() {
        let f = write(&parcels(), (2026, 12, 12)).unwrap();
        // Header: file code, length in words, version, type, bounds.
        assert_eq!(be_i32(&f.shp, 0), 9994);
        assert_eq!(be_i32(&f.shp, 24) as usize * 2, f.shp.len());
        assert_eq!(i32::from_le_bytes(f.shp[28..32].try_into().unwrap()), 1000);
        assert_eq!(i32::from_le_bytes(f.shp[32..36].try_into().unwrap()), 5);
        let rd = |at: usize| f64::from_le_bytes(f.shp[at..at + 8].try_into().unwrap());
        assert_eq!(
            (rd(36), rd(44), rd(52), rd(60)),
            (700_000.0, 9_300_000.0, 700_130.0, 9_300_030.0)
        );
        // First record: number 1, 5 closed points in one part = 4+32+4+4+4+80 bytes.
        assert_eq!(be_i32(&f.shp, 100), 1);
        assert_eq!(be_i32(&f.shp, 104) * 2, 128);
        // Index: three records, the first at word 50.
        assert_eq!(f.shx.len(), 100 + 3 * 8);
        assert_eq!(be_i32(&f.shx, 24) as usize * 2, f.shx.len());
        assert_eq!(be_i32(&f.shx, 100), 50);
        assert_eq!(be_i32(&f.shx, 104), 64);
        let second = be_i32(&f.shx, 108) as usize * 2;
        assert_eq!(be_i32(&f.shp, second), 2);
        // Null record: just its type.
        let third = be_i32(&f.shx, 116) as usize * 2;
        assert_eq!(be_i32(&f.shp, third + 4), 2);
        // dBase III: 3 records, header 32+3*32+1, record 1+14+16+40.
        assert_eq!(f.dbf[0], 0x03);
        assert_eq!(&f.dbf[1..4], &[126, 12, 12]);
        assert_eq!(u32::from_le_bytes(f.dbf[4..8].try_into().unwrap()), 3);
        assert_eq!(u16::from_le_bytes(f.dbf[8..10].try_into().unwrap()), 129);
        assert_eq!(u16::from_le_bytes(f.dbf[10..12].try_into().unwrap()), 71);
        assert_eq!(&f.dbf[32..35], b"NIB");
        assert_eq!(f.dbf[43], b'C');
        assert_eq!(f.dbf[128], 0x0D);
        assert_eq!(*f.dbf.last().unwrap(), 0x1A);
        assert_eq!(f.dbf.len(), 129 + 3 * 71 + 1);
        // Numbers are right-aligned.
        assert_eq!(&f.dbf[129 + 15..129 + 31], b"         400.000");
    }

    #[test]
    fn written_files_read_back_the_same() {
        let layer = parcels();
        let f = write(&layer, (2026, 1, 2)).unwrap();
        let r = read(&f.shp, Some(&f.dbf), Some(CPG)).unwrap();
        assert!(r.notes.is_empty(), "{:?}", r.notes);
        assert_eq!(r.layer, layer);
        // Without a .cpg, valid UTF-8 is still read as UTF-8.
        let r = read(&f.shp, Some(&f.dbf), None).unwrap();
        assert_eq!(r.layer.features[1].values[2], "Ñoño “Ölçü” 甲");
    }

    #[test]
    fn rings_are_closed_and_holes_found() {
        let mut layer = parcels();
        // Open rings are closed on writing.
        if let Geometry::Parts(p) = &mut layer.features[0].geometry {
            p[0].pop();
        }
        let f = write(&layer, (2026, 1, 2)).unwrap();
        let r = read(&f.shp, Some(&f.dbf), None).unwrap();
        let Geometry::Parts(p) = &r.layer.features[0].geometry else {
            panic!()
        };
        assert_eq!(p[0].len(), 5);
        assert_eq!(p[0][0], p[0][4]);
        let Geometry::Parts(p) = &r.layer.features[1].geometry else {
            panic!()
        };
        let polys = polygons(p);
        assert_eq!(polys.len(), 1);
        assert_eq!(polys[0].outer.len(), 4);
        assert_eq!(polys[0].holes.len(), 1);
        // Two separate clockwise rings are two polygons; all rings the same
        // way round (a file that ignores the rule) are all outer rings.
        let two = polygons(&[square(0.0, 0.0, 1.0, true), square(5.0, 0.0, 1.0, true)]);
        assert_eq!(two.len(), 2);
        let ccw = polygons(&[square(0.0, 0.0, 10.0, false), square(2.0, 2.0, 1.0, false)]);
        assert_eq!(ccw.len(), 2);
        // A counter-clockwise ring outside every outer ring is its own polygon.
        let lone = polygons(&[square(0.0, 0.0, 1.0, true), square(5.0, 5.0, 1.0, false)]);
        assert_eq!(lone.len(), 2);
        assert!(lone.iter().all(|p| p.holes.is_empty()));
    }

    #[test]
    fn labels_avoid_holes() {
        let outer = vec![
            Pt::new(0.0, 0.0),
            Pt::new(0.0, 10.0),
            Pt::new(10.0, 10.0),
            Pt::new(10.0, 0.0),
        ];
        // A hole over the middle, where the centroid is.
        let hole = vec![
            Pt::new(2.0, 2.0),
            Pt::new(8.0, 2.0),
            Pt::new(8.0, 8.0),
            Pt::new(2.0, 8.0),
        ];
        let p = Polygon {
            outer: outer.clone(),
            holes: vec![hole.clone()],
        };
        let q = label_point(&p).unwrap();
        assert!(point_in_polygon(q, &outer) && !point_in_polygon(q, &hole), "{q:?}");
        assert_eq!(
            label_point(&Polygon {
                outer: outer.clone(),
                holes: vec![]
            }),
            interior_point(&outer)
        );
    }

    #[test]
    fn orientation_follows_the_format() {
        let outer = vec![
            Pt::new(0.0, 0.0),
            Pt::new(10.0, 0.0),
            Pt::new(10.0, 10.0),
            Pt::new(0.0, 10.0),
        ];
        let hole = vec![Pt::new(2.0, 2.0), Pt::new(2.0, 3.0), Pt::new(3.0, 3.0)];
        let rings = orient_polygon(&outer, &[hole]);
        let a = |r: &Vec<P3>| polygon_signed_area(&r[..r.len() - 1].iter().map(P3::xy).collect::<Vec<_>>());
        assert!(a(&rings[0]) < 0.0, "outer clockwise");
        assert!(a(&rings[1]) > 0.0, "hole counter-clockwise");
        assert_eq!(rings[0].first(), rings[0].last());
    }

    #[test]
    fn point_z_and_multipoint() {
        let layer = Layer {
            kind: Kind::Point,
            has_z: true,
            fields: vec![Field::text("NAMA", 10)],
            features: vec![Feature {
                geometry: Geometry::Points(vec![P3::new(1.5, 2.5, 3.25)]),
                values: vec!["BM1".into()],
            }],
        };
        let f = write(&layer, (2026, 1, 1)).unwrap();
        assert_eq!(i32::from_le_bytes(f.shp[32..36].try_into().unwrap()), 11);
        assert_eq!(be_i32(&f.shp, 104) * 2, 36);
        // Z after X and Y, then M as "no data" so readers see no measures.
        assert_eq!(f64::from_le_bytes(f.shp[128..136].try_into().unwrap()), 3.25);
        assert!(f64::from_le_bytes(f.shp[136..144].try_into().unwrap()) < -1e38);
        assert_eq!(read(&f.shp, Some(&f.dbf), None).unwrap().layer, layer);
        let mp = Layer {
            kind: Kind::MultiPoint,
            has_z: false,
            fields: vec![],
            features: vec![Feature {
                geometry: Geometry::Points(vec![P3::new(1.0, 2.0, 0.0), P3::new(3.0, 4.0, 0.0)]),
                values: vec![],
            }],
        };
        let f = write(&mp, (2026, 1, 1)).unwrap();
        assert_eq!(read(&f.shp, Some(&f.dbf), None).unwrap().layer, mp);
    }

    #[test]
    fn polygon_z_is_read_with_its_elevations() {
        // Hand-built PolygonZ record (type 15) with M values.
        let pts = [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.0, 0.0)];
        let mut c = Vec::new();
        put_i32(&mut c, 15);
        for v in [0.0, 0.0, 1.0, 1.0] {
            put_f64(&mut c, v);
        }
        put_i32(&mut c, 1);
        put_i32(&mut c, 4);
        put_i32(&mut c, 0);
        for (x, y) in pts {
            put_f64(&mut c, x);
            put_f64(&mut c, y);
        }
        put_f64(&mut c, 5.0);
        put_f64(&mut c, 8.0);
        for z in [5.0, 6.0, 8.0, 5.0] {
            put_f64(&mut c, z);
        }
        put_f64(&mut c, 0.0);
        put_f64(&mut c, 0.0);
        for _ in 0..4 {
            put_f64(&mut c, -1e39);
        }
        let mut shp = header(15, (100 + 8 + c.len()) / 2, &Bounds::new());
        shp.extend_from_slice(&1i32.to_be_bytes());
        shp.extend_from_slice(&((c.len() / 2) as i32).to_be_bytes());
        shp.extend_from_slice(&c);
        let r = read(&shp, None, None).unwrap();
        assert!(r.layer.has_z);
        assert_eq!(r.notes.len(), 1, "no .dbf note");
        let Geometry::Parts(p) = &r.layer.features[0].geometry else {
            panic!()
        };
        assert_eq!(p[0][2], P3::new(1.0, 1.0, 8.0));
    }

    #[test]
    fn latin1_text_deleted_rows_and_damage() {
        let layer = Layer {
            kind: Kind::Point,
            has_z: false,
            fields: vec![Field::text("NAMA", 8), Field::number("NO", 4, 0)],
            features: vec![
                Feature {
                    geometry: Geometry::Points(vec![P3::new(1.0, 1.0, 0.0)]),
                    values: vec!["a".into(), "1".into()],
                },
                Feature {
                    geometry: Geometry::Points(vec![P3::new(2.0, 2.0, 0.0)]),
                    values: vec!["b".into(), "2".into()],
                },
            ],
        };
        let f = write(&layer, (2026, 1, 1)).unwrap();
        let mut dbf = f.dbf.clone();
        let (hlen, rlen) = (97, 13);
        dbf[hlen + 1] = 0x80; // € in Windows-1252, not valid UTF-8
        dbf[hlen + 2] = 0xC9; // É
        dbf[hlen + rlen] = b'*'; // second record deleted
        let r = read(&f.shp, Some(&dbf), None).unwrap();
        assert_eq!(r.layer.features.len(), 1);
        assert_eq!(r.layer.features[0].values, vec!["€É".to_string(), "1".to_string()]);
        assert!(r.notes.iter().any(|n| n.contains("deleted")));
        let r = read(&f.shp, Some(&dbf), Some("1252")).unwrap();
        assert_eq!(r.layer.features[0].values[0], "€É");
        // Damage is an error, never a panic.
        assert!(read(&f.shp[..f.shp.len() - 3], Some(&dbf), None).is_err());
        assert!(read(&f.shp[..50], None, None).is_err());
        assert!(read(b"not a shapefile at all", None, None).is_err());
        let mut bad = f.shp.clone();
        bad[100 + 8..100 + 12].copy_from_slice(&3i32.to_le_bytes());
        assert!(read(&bad, None, None).is_err());
        for cut in 0..f.shp.len() {
            let _ = read(&f.shp[..cut], Some(&dbf[..cut.min(dbf.len())]), None);
        }
    }

    #[test]
    fn writer_refuses_what_does_not_fit() {
        let mut layer = parcels();
        layer.fields[1] = Field::number("LUAS", 3, 0);
        assert!(write(&layer, (2026, 1, 1)).unwrap_err().contains("does not fit"));
        let mut layer = parcels();
        layer.fields[0].name = "TOO_LONG_NAME".into();
        assert!(write(&layer, (2026, 1, 1)).is_err());
        // Long text is cut on a character boundary.
        let mut layer = parcels();
        layer.fields[2].len = 8;
        let f = write(&layer, (2026, 1, 1)).unwrap();
        let r = read(&f.shp, Some(&f.dbf), None).unwrap();
        assert_eq!(r.layer.features[1].values[2], "Ñoño");
        assert_eq!(format_number(-0.0001, 3), "0.000");
        assert_eq!(format_number(1234.5, 2), "1234.50");
        assert_eq!(number_width(1234.5, 3), 8);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_799), (2026, 12, 12));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn tm3_prj_round_trips_for_every_zone() {
        for z in Tm3Zone::all() {
            assert_eq!(prj::parse(&prj::tm3(z)).unwrap(), Crs::Tm3(z), "zone {z}");
        }
        assert!(prj::tm3(Tm3Zone::parse("48.2").unwrap()).contains("Zone_48.2\""));
        assert!(prj::tm3(Tm3Zone::parse("48.2").unwrap()).contains("\"Central_Meridian\",106.5]"));
    }

    #[test]
    fn other_prj_files() {
        let utm = r#"PROJCS["WGS_1984_UTM_Zone_48S",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",10000000.0],PARAMETER["Central_Meridian",105.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;
        match prj::parse(utm).unwrap() {
            Crs::Tm { name, tm } => {
                assert_eq!(name, "WGS_1984_UTM_Zone_48S");
                assert_eq!(
                    (tm.lon0, tm.k0, tm.false_easting, tm.false_northing),
                    (105.0, 0.9996, 500_000.0, 10_000_000.0)
                );
            }
            other => panic!("{other:?}"),
        }
        let geo = r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]"#;
        assert!(matches!(prj::parse(geo).unwrap(), Crs::Geographic { .. }));
        // OGC flavour with an AUTHORITY and lower-case parameter names.
        let ogc = r#"PROJCS["DGN95 / Indonesia TM-3 zone 48.2", GEOGCS["DGN95", DATUM["Datum_Geodesi_Nasional_1995", SPHEROID["WGS 84",6378137,298.257223563, AUTHORITY["EPSG","7030"]]], PRIMEM["Greenwich",0], UNIT["degree",0.0174532925199433]], PROJECTION["Transverse_Mercator"], PARAMETER["latitude_of_origin",0], PARAMETER["central_meridian",106.5], PARAMETER["scale_factor",0.9999], PARAMETER["false_easting",200000], PARAMETER["false_northing",1500000], UNIT["metre",1], AUTHORITY["EPSG","23834"]]"#;
        assert_eq!(prj::parse(ogc).unwrap(), Crs::Tm3(Tm3Zone::parse("48.2").unwrap()));
        // Another ellipsoid, another unit, another projection, WKT 2: refused with a hint.
        let id74 = geo.replace("6378137.0,298.257223563", "6378160.0,298.247");
        assert!(prj::parse(&id74).unwrap_err().contains("ogr2ogr"));
        let feet = utm.replace("UNIT[\"Meter\",1.0]]", "UNIT[\"Foot_US\",0.3048006096012192]]");
        assert!(prj::parse(&feet).unwrap_err().contains("metres"));
        let merc = utm.replace("Transverse_Mercator", "Mercator");
        assert!(prj::parse(&merc).unwrap_err().contains("mercator"));
        assert!(prj::parse("PROJCRS[\"x\",BASEGEOGCRS[\"y\"]]")
            .unwrap_err()
            .contains("WKT 1"));
        assert!(prj::parse("garbage").is_err());
        assert!(prj::parse("PROJCS[\"a\"").is_err());
    }

    #[test]
    fn a_hole_with_an_island_in_it_stays_with_its_outer_ring() {
        // As GDAL writes MULTIPOLYGON(((0..100),(10..90 hole)),((20..80 island))).
        let parts = vec![
            square(0.0, 0.0, 100.0, true),
            square(10.0, 10.0, 80.0, false),
            square(20.0, 20.0, 60.0, true),
        ];
        let polys = polygons(&parts);
        assert_eq!(polys.len(), 2);
        let big = polys
            .iter()
            .find(|p| polygon_signed_area(&p.outer).abs() > 9000.0)
            .unwrap();
        let island = polys
            .iter()
            .find(|p| polygon_signed_area(&p.outer).abs() < 4000.0)
            .unwrap();
        assert_eq!(big.holes.len(), 1, "{polys:?}");
        assert!(island.holes.is_empty(), "{polys:?}");
        // The parcel's label lands in the ring between the hole and the edge,
        // not on the island.
        let q = label_point(big).unwrap();
        assert!(!point_in_polygon(q, &big.holes[0]), "{q:?}");
        // A hole whose corners all sit on the outer boundary still finds it.
        let edge = polygons(&[
            square(0.0, 0.0, 10.0, true),
            vec![
                P3::new(0.0, 0.0, 0.0),
                P3::new(10.0, 0.0, 0.0),
                P3::new(5.0, 5.0, 0.0),
                P3::new(0.0, 0.0, 0.0),
            ],
        ]);
        assert_eq!(edge.len(), 1);
        assert_eq!(edge[0].holes.len(), 1);
    }

    #[test]
    fn ogc_wkt_from_gdal_with_axis_words() {
        // gdalsrsinfo -o wkt1 EPSG:23834, EPSG:4326 and EPSG:32749 (GDAL 3.8).
        let tm3 = r#"PROJCS["DGN95 / Indonesia TM-3 zone 48.2",
    GEOGCS["DGN95",
        DATUM["Datum_Geodesi_Nasional_1995",
            SPHEROID["WGS 84",6378137,298.257223563,
                AUTHORITY["EPSG","7030"]],
            AUTHORITY["EPSG","6755"]],
        PRIMEM["Greenwich",0,
            AUTHORITY["EPSG","8901"]],
        UNIT["degree",0.0174532925199433,
            AUTHORITY["EPSG","9122"]],
        AUTHORITY["EPSG","4755"]],
    PROJECTION["Transverse_Mercator"],
    PARAMETER["latitude_of_origin",0],
    PARAMETER["central_meridian",106.5],
    PARAMETER["scale_factor",0.9999],
    PARAMETER["false_easting",200000],
    PARAMETER["false_northing",1500000],
    UNIT["metre",1,
        AUTHORITY["EPSG","9001"]],
    AXIS["Easting",EAST],
    AXIS["Northing",NORTH],
    AUTHORITY["EPSG","23834"]]"#;
        assert_eq!(prj::parse(tm3).unwrap(), Crs::Tm3(Tm3Zone::parse("48.2").unwrap()));
        let geo = r#"GEOGCS["WGS 84",
    DATUM["WGS_1984",
        SPHEROID["WGS 84",6378137,298.257223563,
            AUTHORITY["EPSG","7030"]],
        AUTHORITY["EPSG","6326"]],
    PRIMEM["Greenwich",0,
        AUTHORITY["EPSG","8901"]],
    UNIT["degree",0.0174532925199433,
        AUTHORITY["EPSG","9122"]],
    AXIS["Latitude",NORTH],
    AXIS["Longitude",EAST],
    AUTHORITY["EPSG","4326"]]"#;
        assert!(matches!(prj::parse(geo).unwrap(), Crs::Geographic { .. }));
        let utm = r#"PROJCS["WGS 84 / UTM zone 49S",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563,AUTHORITY["EPSG","7030"]],AUTHORITY["EPSG","6326"]],PRIMEM["Greenwich",0,AUTHORITY["EPSG","8901"]],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]],AUTHORITY["EPSG","4326"]],PROJECTION["Transverse_Mercator"],PARAMETER["latitude_of_origin",0],PARAMETER["central_meridian",111],PARAMETER["scale_factor",0.9996],PARAMETER["false_easting",500000],PARAMETER["false_northing",10000000],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],AUTHORITY["EPSG","32749"]]"#;
        match prj::parse(utm).unwrap() {
            Crs::Tm { tm, .. } => assert_eq!((tm.lon0, tm.k0), (111.0, 0.9996)),
            other => panic!("{other:?}"),
        }
        // A bare word where a node belongs is still refused, never a hang.
        assert!(prj::parse("EAST").is_err());
        assert!(prj::parse("PROJCS[\"a\",#]").is_err());
    }

    /// A `.dbf` built byte by byte: columns as (raw name, type, len, dec)
    /// and records as their raw bytes after the deletion flag.
    fn raw_dbf(cols: &[(&[u8], u8, u8, u8)], recs: &[&[u8]]) -> Vec<u8> {
        let width: usize = cols
            .iter()
            .map(|&(_, k, l, d)| {
                if k == b'C' {
                    l as usize + 256 * d as usize
                } else {
                    l as usize
                }
            })
            .sum();
        let hlen = 32 + 32 * cols.len() + 1;
        let mut out = vec![0x03, 126, 1, 1];
        out.extend_from_slice(&(recs.len() as u32).to_le_bytes());
        out.extend_from_slice(&(hlen as u16).to_le_bytes());
        out.extend_from_slice(&((width + 1) as u16).to_le_bytes());
        out.extend_from_slice(&[0u8; 20]);
        for &(name, k, l, d) in cols {
            let mut n = [0u8; 11];
            n[..name.len()].copy_from_slice(name);
            out.extend_from_slice(&n);
            out.push(k);
            out.extend_from_slice(&[0u8; 4]);
            out.push(l);
            out.push(d);
            out.extend_from_slice(&[0u8; 14]);
        }
        out.push(0x0D);
        for r in recs {
            assert_eq!(r.len(), width);
            out.push(b' ');
            out.extend_from_slice(r);
        }
        out.push(0x1A);
        out
    }

    fn two_points() -> Files {
        let layer = Layer {
            kind: Kind::Point,
            has_z: false,
            fields: vec![],
            features: vec![
                Feature {
                    geometry: Geometry::Points(vec![P3::new(1.0, 1.0, 0.0)]),
                    values: vec![],
                },
                Feature {
                    geometry: Geometry::Points(vec![P3::new(2.0, 2.0, 0.0)]),
                    values: vec![],
                },
            ],
        };
        write(&layer, (2026, 1, 1)).unwrap()
    }

    #[test]
    fn odd_dbf_columns_names_and_nulls() {
        let f = two_points();
        // 11 name bytes and no NUL, the last UTF-8 character cut in half (as
        // GDAL leaves a long name); a FoxPro integer column; a null number
        // written as asterisks; a 300-character text column.
        let long = "x".repeat(300);
        let mut r1 = Vec::new();
        r1.extend_from_slice(b"Siti  ");
        r1.extend_from_slice(&7i32.to_le_bytes());
        r1.extend_from_slice(b"******");
        r1.extend_from_slice(long.as_bytes());
        let mut r2 = Vec::new();
        r2.extend_from_slice("Ñoño  ".as_bytes()[..6].as_ref());
        r2.extend_from_slice(&8i32.to_le_bytes());
        r2.extend_from_slice(b"    12");
        r2.extend_from_slice(" ".repeat(300).as_bytes());
        let dbf = raw_dbf(
            &[
                (b"PEMILIK_AB\xC3", b'C', 6, 0),
                (b"JUMLAH", b'I', 4, 0),
                (b"NIB", b'N', 6, 0),
                (b"KET", b'C', 44, 1),
            ],
            &[&r1, &r2],
        );
        let r = read(&f.shp, Some(&dbf), Some("\u{feff}UTF-8\r\n")).unwrap();
        let names: Vec<&str> = r.layer.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["PEMILIK_AB", "NIB", "KET"]);
        assert_eq!(r.layer.fields[2].len, 254);
        assert_eq!(r.layer.features[0].values[0], "Siti");
        assert_eq!(r.layer.features[0].values[1], "", "asterisks are a null number");
        assert_eq!(r.layer.features[0].values[2], "x".repeat(254));
        assert_eq!(r.layer.features[1].values[0], "Ñoño");
        assert_eq!(r.layer.features[1].values[1], "12");
        assert!(
            r.notes.iter().any(|n| n.contains("JUMLAH") && n.contains("left out")),
            "{:?}",
            r.notes
        );
        assert!(
            r.notes.iter().any(|n| n.contains("KET") && n.contains("254")),
            "{:?}",
            r.notes
        );
        // The BOM in the .cpg is no unknown code page.
        assert!(!r.notes.iter().any(|n| n.contains("code page")), "{:?}", r.notes);
        // Windows-1252 names come in as their letters.
        let dbf = raw_dbf(&[(b"PEMILIK\xC9", b'C', 4, 0)], &[b"a   ", b"b   "]);
        let r = read(&f.shp, Some(&dbf), Some("1252")).unwrap();
        assert_eq!(r.layer.fields[0].name, "PEMILIKÉ");
        // ...and can be written again once named validly.
        let mut layer = r.layer.clone();
        assert!(write(&layer, (2026, 1, 1)).is_err());
        let changed = fix_field_names(&mut layer.fields);
        assert_eq!(changed, vec![("PEMILIKÉ".to_string(), "PEMILIK_".to_string())]);
        write(&layer, (2026, 1, 1)).unwrap();
    }

    #[test]
    fn field_names_are_made_valid_and_unique() {
        let mut f = vec![
            Field::text("NIB", 4),
            Field::text("nib", 4),
            Field::text("", 4),
            Field::text("KETERANGAN_PANJANG", 4),
            Field::text("KETERANGAN", 4),
            Field::text("no telp", 4),
        ];
        let changed = fix_field_names(&mut f);
        let names: Vec<&str> = f.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["NIB", "nib_1", "FIELD", "KETERANGAN", "KETERANG_1", "no_telp"]);
        assert_eq!(changed.len(), 5);
        assert!(fix_field_names(&mut f).is_empty(), "valid names stay");
        let many = Layer {
            kind: Kind::Point,
            has_z: false,
            fields: (0..256).map(|i| Field::text(&format!("F{i}"), 1)).collect(),
            features: vec![],
        };
        assert!(write(&many, (2026, 1, 1)).unwrap_err().contains("255"));
    }

    #[test]
    fn a_huge_record_length_is_an_error() {
        let mut shp = two_points().shp;
        shp[104..108].copy_from_slice(&i32::MAX.to_be_bytes());
        assert!(read(&shp, None, None).unwrap_err().contains("cut short"));
    }
}
