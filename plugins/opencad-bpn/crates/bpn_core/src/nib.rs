//! NIB (Nomor Identifikasi Bidang) helpers.
//!
//! A NIB is an area code followed by a running parcel number. The exact
//! digit layout is the office's to set, so nothing here hard-codes it: the
//! [`NibScheme`] takes the prefix (area code) as the user types it and the
//! width of the running number (5 digits by default). Comparison ignores
//! dots, dashes and spaces, so `10.01.02.03.00001` and `1001020300001` are the
//! same NIB.

use std::collections::HashSet;

/// The digits of a NIB, with separators and spaces dropped. Text that holds
/// no digit normalises to an empty string (not a NIB).
pub fn normalize(text: &str) -> String {
    // MTEXT formatting codes such as \P or {\fArial;…} would leak digits from
    // font names; strip the common ones first.
    let plain = strip_mtext_codes(text);
    plain.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Remove the MTEXT inline codes plain-text consumers do not want.
///
/// Codes with a value end at `;` (`\f…;`, `\H…;`, `\C…;`, `\p…;` and so on)
/// and are dropped whole. Switches with no value (`\L`, `\l`, `\O`, `\o`,
/// `\K`, `\k`, `\N`) are dropped and the text after them kept. `\P` and
/// `\~` become spaces, `\U+XXXX` becomes its character, and a stacked
/// fraction `\S1/2;` keeps its parts with a space between.
pub fn strip_mtext_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => {}
            '\\' => match chars.next() {
                Some('P') | Some('~') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some('{') => out.push('{'),
                Some('}') => out.push('}'),
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k' | 'N') => {}
                Some('U') if chars.peek() == Some(&'+') => {
                    chars.next();
                    let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) => out.push(ch),
                        None => {
                            out.push_str("\\U+");
                            out.push_str(&hex);
                        }
                    }
                }
                Some('S') => {
                    for d in chars.by_ref() {
                        match d {
                            ';' => break,
                            '/' | '^' | '#' => out.push(' '),
                            _ => out.push(d),
                        }
                    }
                }
                // \f…; \H…; \C…; \T…; \Q…; \W…; \A…; \p…; and others: skip to ';'.
                Some(_) => {
                    for d in chars.by_ref() {
                        if d == ';' {
                            break;
                        }
                    }
                }
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

/// How new NIBs are numbered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NibScheme {
    /// Area code, digits only (separators are dropped).
    pub prefix: String,
    /// Width of the running number, zero padded.
    pub seq_width: usize,
}

impl NibScheme {
    pub fn new(prefix: &str, seq_width: usize) -> Self {
        NibScheme {
            prefix: normalize(prefix),
            seq_width: seq_width.clamp(1, 12),
        }
    }

    /// The running number of `nib` when it belongs to this scheme.
    pub fn sequence_of(&self, nib: &str) -> Option<u64> {
        let n = normalize(nib);
        let rest = n.strip_prefix(&self.prefix)?;
        (rest.len() == self.seq_width).then(|| rest.parse().ok()).flatten()
    }

    pub fn format(&self, seq: u64) -> String {
        format!("{}{:0w$}", self.prefix, seq, w = self.seq_width)
    }

    /// `count` new NIBs, lowest free running numbers first, never reusing one
    /// in `existing` (any spelling).
    pub fn next_free<'a>(&self, existing: impl IntoIterator<Item = &'a str>, count: usize) -> Vec<String> {
        let used: HashSet<u64> = existing.into_iter().filter_map(|n| self.sequence_of(n)).collect();
        let max = 10u64.saturating_pow(self.seq_width as u32);
        let mut out = Vec::with_capacity(count);
        let mut seq = 1;
        while out.len() < count && seq < max {
            if !used.contains(&seq) {
                out.push(self.format(seq));
            }
            seq += 1;
        }
        out
    }

    /// Like [`next_free`](Self::next_free) but continuing after the highest
    /// number in use, the way offices usually number new parcels.
    pub fn next_after_max<'a>(&self, existing: impl IntoIterator<Item = &'a str>, count: usize) -> Vec<String> {
        let start = existing
            .into_iter()
            .filter_map(|n| self.sequence_of(n))
            .max()
            .unwrap_or(0)
            + 1;
        let max = 10u64.saturating_pow(self.seq_width as u32);
        (start..max).take(count).map(|s| self.format(s)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalisation() {
        assert_eq!(normalize("10.01.02.03.00001"), "1001020300001");
        assert_eq!(normalize(" 10-01 02 03 00001 "), "1001020300001");
        assert_eq!(normalize("{\\fArial|b1;10.01}\\P00001"), "100100001");
        assert_eq!(normalize("JALAN"), "");
    }

    #[test]
    fn mtext_switches_keep_their_text() {
        assert_eq!(normalize("\\L317101000100007\\l"), "317101000100007");
        assert_eq!(normalize("\\O12\\o\\K34\\k"), "1234");
        assert_eq!(normalize("10\\~01"), "1001");
        assert_eq!(normalize("{\\H2.5x;\\C1;31.71}\\P0001"), "31710001");
        assert_eq!(
            normalize("\\pxi-3,l3,t4;31710001"),
            "31710001",
            "paragraph codes leak no digits"
        );
        assert_eq!(normalize("\\U+0033\\U+0031"), "31");
        assert_eq!(strip_mtext_codes("NIB \\S1/2;"), "NIB 1 2");
        assert_eq!(strip_mtext_codes("A\\\\B"), "A\\B");
        assert_eq!(strip_mtext_codes("trailing \\"), "trailing ");
    }

    #[test]
    fn numbering_skips_used_and_continues() {
        let s = NibScheme::new("10.01.02.03", 5);
        assert_eq!(s.prefix, "10010203");
        let existing = ["10.01.02.03.00001", "1001020300003", "99999999.00002"];
        assert_eq!(
            s.next_free(existing, 3),
            vec!["1001020300002", "1001020300004", "1001020300005"]
        );
        assert_eq!(s.next_after_max(existing, 2), vec!["1001020300004", "1001020300005"]);
        assert_eq!(s.sequence_of("10010203.00042"), Some(42));
        assert_eq!(s.sequence_of("100102030042"), None, "wrong width");
    }

    #[test]
    fn running_out_of_numbers_stops() {
        let s = NibScheme::new("7", 1);
        assert_eq!(s.next_free(["71", "72"], 20).len(), 7);
    }
}
