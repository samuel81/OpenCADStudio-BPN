//! Coordinate file import.
//!
//! Reads the point lists total stations, GNSS controllers and spreadsheets
//! export: comma, semicolon, tab or space separated; decimal points or, with
//! semicolon/tab separators, decimal commas; an optional header line; and
//! the usual column orders (`PENZD` = point, easting, northing, height,
//! description; `PNEZD`; `ENZ`; `NEZ`). With `Auto`, a first column that is
//! not a number, or a line of more than three columns, carries the point name
//! first, and the order is P-E-N; up to three numbers are E N Z.

/// Column order of a coordinate file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Detect: name column when the first field is not numeric, E before N.
    Auto,
    Penzd,
    Pnezd,
    Enz,
    Nez,
}

impl Order {
    pub fn parse(s: &str) -> Option<Order> {
        match s.trim().to_ascii_uppercase().as_str() {
            "AUTO" => Some(Order::Auto),
            "PENZD" | "PENZ" | "PEN" | "PXYZ" | "PXY" => Some(Order::Penzd),
            "PNEZD" | "PNEZ" | "PNE" | "PYXZ" | "PYX" => Some(Order::Pnezd),
            "ENZ" | "EN" | "XYZ" | "XY" => Some(Order::Enz),
            "NEZ" | "NE" | "YXZ" | "YX" => Some(Order::Nez),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CsvPoint {
    pub name: String,
    pub e: f64,
    pub n: f64,
    pub z: Option<f64>,
    pub description: String,
    /// 1-based source line.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CsvError {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct CsvResult {
    pub points: Vec<CsvPoint>,
    pub errors: Vec<CsvError>,
    pub skipped_header: bool,
}

fn detect_delimiter(lines: &[&str]) -> Option<char> {
    let sample: Vec<&&str> = lines.iter().filter(|l| !l.trim().is_empty()).take(20).collect();
    // None means whitespace-separated.
    ['\t', ';', ',']
        .into_iter()
        .find(|&d| !sample.is_empty() && sample.iter().filter(|l| l.contains(d)).count() * 2 >= sample.len())
}

fn parse_num(s: &str, decimal_comma: bool) -> Option<f64> {
    let t = s.trim().trim_matches('"');
    if t.is_empty() {
        return None;
    }
    let t = if decimal_comma {
        t.replace(',', ".")
    } else {
        t.to_string()
    };
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse a coordinate file's text.
pub fn parse(text: &str, order: Order) -> CsvResult {
    let lines: Vec<&str> = text.lines().collect();
    let delim = detect_delimiter(&lines);
    let decimal_comma = matches!(delim, Some(';') | Some('\t') | None);
    let mut out = CsvResult::default();
    let mut first_data = true;
    let mut auto_counter = 0usize;
    for (i, raw) in lines.iter().enumerate() {
        let line_no = i + 1;
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let fields: Vec<&str> = match delim {
            Some(d) => line.split(d).map(|f| f.trim().trim_matches('"')).collect(),
            None => line.split_whitespace().collect(),
        };
        let num = |k: usize| fields.get(k).and_then(|f| parse_num(f, decimal_comma));
        let resolved = match order {
            // Up to three numeric columns: E N [Z]. Anything longer, or a
            // non-numeric first column, carries a point name first.
            Order::Auto if num(0).is_some() && fields.len() <= 3 => Order::Enz,
            Order::Auto => Order::Penzd,
            o => o,
        };
        let (name_col, e_col, n_col, z_col) = match resolved {
            Order::Penzd => (Some(0), 1, 2, 3),
            Order::Pnezd => (Some(0), 2, 1, 3),
            Order::Enz => (None, 0, 1, 2),
            Order::Nez => (None, 1, 0, 2),
            Order::Auto => unreachable!(),
        };
        let (e, n) = match (num(e_col), num(n_col)) {
            (Some(e), Some(n)) => (e, n),
            _ => {
                if first_data {
                    out.skipped_header = true;
                    first_data = false;
                    continue;
                }
                out.errors.push(CsvError {
                    line: line_no,
                    message: format!("no coordinates in \"{line}\""),
                });
                continue;
            }
        };
        first_data = false;
        auto_counter += 1;
        let name = match name_col {
            Some(c) => fields.get(c).map(|s| s.to_string()).unwrap_or_default(),
            None => auto_counter.to_string(),
        };
        let desc_col = z_col + 1;
        let z = num(z_col);
        // A non-numeric field where the height belongs is the description.
        let description = if z.is_none() && fields.get(z_col).is_some() {
            fields[z_col..].join(" ")
        } else {
            fields.get(desc_col..).map(|d| d.join(" ")).unwrap_or_default()
        };
        out.points.push(CsvPoint {
            name,
            e,
            n,
            z,
            description,
            line: line_no,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comma_with_header_penzd() {
        let r = parse(
            "Nama,X,Y,Z,Ket\nBT1,236205.153,817191.178,12.5,patok beton\nBT2,236215.153,817191.178,12.4,\n",
            Order::Auto,
        );
        assert!(r.skipped_header);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.points[0].name, "BT1");
        assert_eq!(r.points[0].e, 236205.153);
        assert_eq!(r.points[0].z, Some(12.5));
        assert_eq!(r.points[0].description, "patok beton");
    }

    #[test]
    fn semicolon_with_decimal_comma_pnezd() {
        let r = parse("1;817191,178;236205,153;12,5\n2;817201,178;236205,153\n", Order::Pnezd);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.points[0].e, 236205.153);
        assert_eq!(r.points[0].n, 817191.178);
        assert_eq!(r.points[1].z, None);
    }

    #[test]
    fn whitespace_enz_and_auto_numbering() {
        let r = parse("236205.153 817191.178 10\n236215.153 817191.178 11\n", Order::Auto);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.points[1].name, "2");
        assert_eq!(r.points[1].z, Some(11.0));
    }

    #[test]
    fn numeric_point_names_and_tabs() {
        let r = parse("101\t236205,1\t817191,2\t5\tBM\n", Order::Auto);
        assert_eq!(r.points[0].name, "101");
        assert_eq!(r.points[0].e, 236205.1);
        assert_eq!(r.points[0].description, "BM");
    }

    #[test]
    fn bad_lines_are_reported_not_fatal() {
        let r = parse("P,E,N\nA,1,2\nB,x,y\nC,3,4\n", Order::Auto);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.errors.len(), 1);
        assert_eq!(r.errors[0].line, 3);
    }

    #[test]
    fn description_without_height() {
        let r = parse("A,1,2,pagar tembok\n", Order::Penzd);
        assert_eq!(r.points[0].z, None);
        assert_eq!(r.points[0].description, "pagar tembok");
    }
}
