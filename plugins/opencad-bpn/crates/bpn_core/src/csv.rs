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

/// The decimal separator that goes with a field delimiter: a comma file
/// uses decimal points, every other layout accepts decimal commas.
fn decimal_comma_for(delim: Option<char>) -> bool {
    delim != Some(',')
}

fn split_fields(line: &str, delim: Option<char>) -> Vec<&str> {
    match delim {
        Some(d) => line.split(d).map(|f| f.trim().trim_matches('"')).collect(),
        None => line.split_whitespace().collect(),
    }
}

/// Pick the delimiter under which most sample lines hold at least two
/// numbers. Ties go to tab, then semicolon, then comma, then whitespace.
/// `None` means whitespace-separated.
fn detect_delimiter(lines: &[&str]) -> Option<char> {
    let sample: Vec<&str> = lines
        .iter()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//"))
        .take(50)
        .collect();
    let score = |d: Option<char>| {
        let comma = decimal_comma_for(d);
        sample
            .iter()
            .filter(|l| {
                let f = split_fields(l, d);
                f.len() >= 2 && f.iter().filter(|x| parse_num(x, comma).is_some()).count() >= 2
            })
            .count()
    };
    let mut best = (None, score(None));
    for d in [',', ';', '\t'] {
        let s = score(Some(d));
        if s >= best.1 && s > 0 {
            best = (Some(d), s);
        }
    }
    best.0
}

/// In AUTO order, whether a file whose rows are three numbers is point
/// number, easting, northing (`P,E,N`, the usual total-station export)
/// rather than easting, northing, height. It is when the first column is
/// whole numbers and the third column holds map coordinates (10 km or more)
/// on most rows; heights never reach that.
fn three_numbers_are_pen(lines: &[&str], delim: Option<char>) -> bool {
    let comma = decimal_comma_for(delim);
    let (mut rows, mut pen) = (0usize, 0usize);
    for l in lines {
        let l = l.trim().trim_start_matches('\u{feff}');
        if l.is_empty() || l.starts_with('#') || l.starts_with("//") {
            continue;
        }
        let f = split_fields(l, delim);
        if f.len() != 3 {
            continue;
        }
        let nums: Vec<Option<f64>> = f.iter().map(|x| parse_num(x, comma)).collect();
        let (Some(a), Some(_), Some(c)) = (nums[0], nums[1], nums[2]) else {
            continue;
        };
        rows += 1;
        if a.fract() == 0.0 && c.abs() >= 10_000.0 {
            pen += 1;
        }
    }
    rows > 0 && pen * 2 > rows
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
    let decimal_comma = decimal_comma_for(delim);
    let pen_file = order == Order::Auto && three_numbers_are_pen(&lines, delim);
    let mut out = CsvResult::default();
    let mut first_data = true;
    let mut auto_counter = 0usize;
    for (i, raw) in lines.iter().enumerate() {
        let line_no = i + 1;
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let fields: Vec<&str> = split_fields(line, delim);
        let num = |k: usize| fields.get(k).and_then(|f| parse_num(f, decimal_comma));
        let resolved = match order {
            // Up to three numeric columns: E N [Z], unless the file reads as
            // P E N. Anything longer, or a non-numeric first column, carries
            // a point name first.
            Order::Auto if num(0).is_some() && fields.len() <= 3 && !pen_file => Order::Enz,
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
    fn three_numbers_with_map_coordinates_are_pen() {
        let r = parse("1,236205.153,817191.178\n2,236215.153,817191.178\n", Order::Auto);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.points[0].name, "1");
        assert_eq!(r.points[0].e, 236205.153);
        assert_eq!(r.points[0].n, 817191.178);
        assert_eq!(r.points[0].z, None);
        // E N Z stays E N Z: the third column is a height.
        let r = parse("236205,817191,12.5\n236215,817191,12.4\n", Order::Auto);
        assert_eq!(r.points[0].e, 236205.0);
        assert_eq!(r.points[0].z, Some(12.5));
    }

    #[test]
    fn spaces_with_decimal_commas() {
        let r = parse(
            "BT1 236205,153 817191,178 12,5\nBT2 236215,153 817191,178 12,4\n",
            Order::Auto,
        );
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.points[0].name, "BT1");
        assert_eq!(r.points[0].e, 236205.153);
        assert_eq!(r.points[0].z, Some(12.5));
    }

    #[test]
    fn semicolons_in_a_comma_file_description() {
        let r = parse("A,1.5,2.5,3,pagar; tembok\nB,4.5,5.5,6,x; y\n", Order::Auto);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.points[0].e, 1.5);
        assert_eq!(r.points[0].description, "pagar; tembok");
    }

    #[test]
    fn description_without_height() {
        let r = parse("A,1,2,pagar tembok\n", Order::Penzd);
        assert_eq!(r.points[0].z, None);
        assert_eq!(r.points[0].description, "pagar tembok");
    }
}
