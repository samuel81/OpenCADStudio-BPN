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

/// Split a line into fields. `None` splits on runs of whitespace. A field
/// may be quoted (`"BT 1, utara"`), and the delimiter inside the quotes
/// then belongs to the field; `""` inside quotes is one quote mark.
fn split_fields(line: &str, delim: Option<char>) -> Vec<String> {
    let is_delim = |c: char| match delim {
        Some(d) => c == d,
        None => c.is_whitespace(),
    };
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        // Leading blanks of a field (never a tab or space delimiter itself).
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() && !is_delim(c) {
                chars.next();
            } else {
                break;
            }
        }
        if delim.is_none() {
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            if chars.peek().is_none() {
                break;
            }
        }
        let mut field = String::new();
        let mut quoted = false;
        if chars.peek() == Some(&'"') {
            chars.next();
            quoted = true;
            while let Some(c) = chars.next() {
                if c == '"' {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        field.push('"');
                    } else {
                        break;
                    }
                } else {
                    field.push(c);
                }
            }
        }
        let mut ended = true;
        for c in chars.by_ref() {
            if is_delim(c) {
                ended = false;
                break;
            }
            field.push(c);
        }
        // An unquoted field loses stray quote marks, as it always has.
        let f = if quoted {
            field.trim_end()
        } else {
            field.trim().trim_matches('"')
        };
        out.push(f.to_string());
        if ended {
            break;
        }
    }
    out
}

/// True when splitting on `delim` cut a field that is really two numbers
/// separated by a blank, the sign that the file is not split on `delim`.
fn splits_numbers(fields: &[String], comma: bool) -> bool {
    fields.iter().any(|f| {
        let mut parts = f.split_whitespace();
        let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
            return false;
        };
        parse_num(a, comma).is_some() && parse_num(b, comma).is_some()
    })
}

/// Pick the delimiter under which most sample lines hold at least two
/// numbers, then the one that reads the most numbers. Remaining ties go to
/// tab, then semicolon, then comma, then whitespace. `None` means
/// whitespace-separated.
fn detect_delimiter(lines: &[&str]) -> Option<char> {
    let sample: Vec<&str> = lines
        .iter()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//"))
        .take(50)
        .collect();
    let score = |d: Option<char>| {
        let comma = decimal_comma_for(d);
        let (mut rows, mut numbers) = (0usize, 0usize);
        for l in &sample {
            let f = split_fields(l, d);
            let n = f.iter().filter(|x| parse_num(x, comma).is_some()).count();
            if f.len() >= 2 && n >= 2 && !(d.is_some() && splits_numbers(&f, comma)) {
                rows += 1;
                numbers += n;
            }
        }
        (rows, numbers)
    };
    let mut best = (None, score(None));
    for d in [',', ';', '\t'] {
        let s = score(Some(d));
        if s >= best.1 && s.0 > 0 {
            best = (Some(d), s);
        }
    }
    best.0
}

/// In AUTO order, the column order of the whole file, decided once from its
/// first data rows so that every row is read the same way:
///
/// * a point name that is not a number in the first column means P E N;
/// * with numbers only, map coordinates (10 km or more) say which columns
///   hold E and N: a whole number then two map coordinates is P E N, two map
///   coordinates then a smaller value is E N Z;
/// * small local coordinates fall back to the field count: more than three
///   columns carry a point name first.
fn auto_order(lines: &[&str], delim: Option<char>) -> Order {
    let comma = decimal_comma_for(delim);
    let big = |v: f64| v.abs() >= 10_000.0;
    let (mut pen, mut enz, mut long_rows, mut rows) = (0usize, 0usize, 0usize, 0usize);
    for l in lines {
        let l = l.trim().trim_start_matches('\u{feff}');
        if l.is_empty() || l.starts_with('#') || l.starts_with("//") {
            continue;
        }
        let f = split_fields(l, delim);
        let nums: Vec<Option<f64>> = f.iter().map(|x| parse_num(x, comma)).collect();
        if f.len() < 2 || nums.iter().flatten().count() < 2 {
            continue; // a header or a broken line
        }
        if nums[0].is_none() {
            return Order::Penzd;
        }
        rows += 1;
        if f.len() > 3 {
            long_rows += 1;
        }
        match (nums[0], nums[1], nums.get(2).copied().flatten()) {
            (Some(a), Some(b), Some(c)) if a.fract() == 0.0 && big(b) && big(c) => pen += 1,
            (Some(a), Some(b), c) if big(a) && big(b) && !c.is_some_and(big) => enz += 1,
            _ => {}
        }
        if rows >= 200 {
            break;
        }
    }
    if pen != enz {
        return if pen > enz { Order::Penzd } else { Order::Enz };
    }
    if long_rows * 2 > rows {
        Order::Penzd
    } else {
        Order::Enz
    }
}

fn parse_num(s: &str, decimal_comma: bool) -> Option<f64> {
    let t = s.trim().trim_matches('"');
    if t.is_empty() {
        return None;
    }
    // A comma file can only hold a comma in a quoted field: one comma and no
    // point there is a decimal comma ("236205,153").
    let t = if decimal_comma || (t.matches(',').count() == 1 && !t.contains('.')) {
        t.replace(',', ".")
    } else {
        t.to_string()
    };
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Lines ending in LF, CR LF or a lone CR (old Mac exports).
fn normalise_line_ends(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Parse a coordinate file's text.
pub fn parse(text: &str, order: Order) -> CsvResult {
    let text = normalise_line_ends(text);
    let lines: Vec<&str> = text.split('\n').collect();
    let delim = detect_delimiter(&lines);
    let decimal_comma = decimal_comma_for(delim);
    let resolved = match order {
        Order::Auto => auto_order(&lines, delim),
        o => o,
    };
    let (name_col, e_col, n_col, z_col) = match resolved {
        Order::Penzd | Order::Auto => (Some(0), 1, 2, 3),
        Order::Pnezd => (Some(0), 2, 1, 3),
        Order::Enz => (None, 0, 1, 2),
        Order::Nez => (None, 1, 0, 2),
    };
    let mut out = CsvResult::default();
    let mut first_data = true;
    let mut auto_counter = 0usize;
    for (i, raw) in lines.iter().enumerate() {
        let line_no = i + 1;
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let fields = split_fields(line, delim);
        let num = |k: usize| fields.get(k).and_then(|f| parse_num(f, decimal_comma));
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
            Some(c) => fields.get(c).cloned().unwrap_or_default(),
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
            description: description.trim().to_string(),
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

    /// AUTO decides the order once for the whole file: an E,N,Z,D file whose
    /// first row has no description is not read as P,E,N from row two on.
    #[test]
    fn auto_order_is_one_order_per_file() {
        let r = parse("236205.1,817191.2,12.5\n236215.1,817191.2,12.4,patok\n", Order::Auto);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.points.len(), 2);
        for p in &r.points {
            assert!(p.e > 236000.0 && p.n > 817000.0, "{p:?}");
        }
        assert_eq!(r.points[1].z, Some(12.4));
        assert_eq!(r.points[1].description, "patok");
        // P,E,N with a few rows carrying a height and a description.
        let r = parse("1,236205.1,817191.2\n2,236215.1,817191.2,12.4,patok\n", Order::Auto);
        assert_eq!(r.points[1].name, "2");
        assert_eq!(r.points[1].e, 236215.1);
        assert_eq!(r.points[0].name, "1");
        assert_eq!(r.points[0].e, 236205.1);
    }

    /// Decimal commas in a blank-separated file of numbers only.
    #[test]
    fn spaces_with_decimal_commas_and_no_names() {
        let r = parse("236205,153 817191,178 12,5\n236215,153 817191,178 12,4\n", Order::Auto);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(!r.skipped_header);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.points[0].e, 236205.153);
        assert_eq!(r.points[0].n, 817191.178);
        assert_eq!(r.points[0].z, Some(12.5));
        let r = parse("1,5 2,5\n3,5 4,5\n", Order::Auto);
        assert_eq!(r.points.len(), 2, "{:?}", r.errors);
        assert_eq!((r.points[1].e, r.points[1].n), (3.5, 4.5));
    }

    /// Quoted fields keep their commas.
    #[test]
    fn quoted_fields() {
        let r = parse(
            "\"BT 1, utara\",236205.1,817191.2,12\nBT2,\"236205,153\",\"817191,178\",12\n\"BT \"\"3\"\"\",1.5,2.5\n",
            Order::Auto,
        );
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(!r.skipped_header);
        assert_eq!(r.points.len(), 3);
        assert_eq!(r.points[0].name, "BT 1, utara");
        assert_eq!(r.points[0].e, 236205.1);
        assert_eq!(r.points[1].e, 236205.153);
        assert_eq!(r.points[1].n, 817191.178);
        assert_eq!(r.points[1].z, Some(12.0));
        assert_eq!(r.points[2].name, "BT \"3\"");
    }

    /// Old Mac line ends (a lone CR).
    #[test]
    fn carriage_return_line_ends() {
        let r = parse("P,E,N\rA,1,2\rB,3,4\r", Order::Auto);
        assert_eq!(r.points.len(), 2, "{:?}", r.errors);
        assert_eq!(r.points[1].line, 3);
        let r = parse("A,1,2\r\nB,3,4\r\n", Order::Auto);
        assert_eq!(r.points.len(), 2);
        assert_eq!(r.points[1].line, 2);
    }
}
