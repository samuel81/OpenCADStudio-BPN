//! A uniform-grid spatial index over bounding boxes.
//!
//! Parcels in one village sheet are of similar size, which is the case a
//! uniform grid handles best: building is O(n), and each query touches only
//! the few cells under its box.

use crate::geom::{BBox, Pt};
use std::collections::HashMap;

/// Boxes beyond this many metres from the origin, or with a non-finite
/// corner, are not real map coordinates (bad data or a unit mix-up). They go
/// in an overflow list instead of the grid, so they can neither flood it nor
/// make a cell range overflow.
const SANE: f64 = 1e10;

/// Most cells one box may cover before it goes in the overflow list.
const MAX_CELLS: i128 = 1_000_000;

fn sane(b: &BBox) -> bool {
    [b.min.x, b.min.y, b.max.x, b.max.y]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= SANE)
}

/// Number of cells in an inclusive cell range, without overflow.
fn span(x0: i64, y0: i64, x1: i64, y1: i64) -> i128 {
    (x1 as i128 - x0 as i128 + 1).max(0) * (y1 as i128 - y0 as i128 + 1).max(0)
}

pub struct GridIndex {
    cell: f64,
    origin: Pt,
    cells: HashMap<(i64, i64), Vec<usize>>,
    boxes: Vec<BBox>,
}

impl GridIndex {
    /// Index `boxes`; ids are their positions in the slice.
    pub fn new(boxes: &[BBox]) -> Self {
        let valid: Vec<&BBox> = boxes.iter().filter(|b| !b.is_empty() && sane(b)).collect();
        let mut all = BBox::empty();
        for b in &valid {
            all.include(b.min);
            all.include(b.max);
        }
        // Cell size: the median box extent, so a typical box spans ~1–4 cells.
        let mut sizes: Vec<f64> = valid.iter().map(|b| b.width().max(b.height())).collect();
        sizes.sort_by(|a, b| a.total_cmp(b));
        let median = sizes.get(sizes.len() / 2).copied().unwrap_or(1.0);
        let cell = if median.is_finite() && median > 0.0 {
            median
        } else {
            1.0
        };
        let origin = if all.is_empty() { Pt::default() } else { all.min };
        let mut idx = GridIndex {
            cell,
            origin,
            cells: HashMap::new(),
            boxes: boxes.to_vec(),
        };
        for (i, b) in boxes.iter().enumerate() {
            if b.is_empty() {
                continue;
            }
            let (x0, y0, x1, y1) = idx.range(b);
            // A pathological giant box would flood the grid; cap its span.
            if !sane(b) || span(x0, y0, x1, y1) > MAX_CELLS {
                idx.cells.entry((i64::MIN, i64::MIN)).or_default().push(i);
                continue;
            }
            for cx in x0..=x1 {
                for cy in y0..=y1 {
                    idx.cells.entry((cx, cy)).or_default().push(i);
                }
            }
        }
        idx
    }

    fn range(&self, b: &BBox) -> (i64, i64, i64, i64) {
        let f = |v: f64, o: f64| ((v - o) / self.cell).floor() as i64;
        (
            f(b.min.x, self.origin.x),
            f(b.min.y, self.origin.y),
            f(b.max.x, self.origin.x),
            f(b.max.y, self.origin.y),
        )
    }

    /// Ids whose boxes intersect `q`, each once, ascending.
    pub fn query(&self, q: &BBox) -> Vec<usize> {
        let mut out = Vec::new();
        let (x0, y0, x1, y1) = self.range(q);
        if !sane(q) || span(x0, y0, x1, y1) > self.cells.len() as i128 {
            // A huge query: scanning the boxes is cheaper than the cells.
            for (i, b) in self.boxes.iter().enumerate() {
                if !b.is_empty() && b.intersects(q) {
                    out.push(i);
                }
            }
            return out;
        }
        for cx in x0..=x1 {
            for cy in y0..=y1 {
                if let Some(ids) = self.cells.get(&(cx, cy)) {
                    out.extend(ids.iter().copied().filter(|&i| self.boxes[i].intersects(q)));
                }
            }
        }
        if let Some(ids) = self.cells.get(&(i64::MIN, i64::MIN)) {
            out.extend(ids.iter().copied().filter(|&i| self.boxes[i].intersects(q)));
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Ids whose boxes contain `p`.
    pub fn query_point(&self, p: Pt) -> Vec<usize> {
        self.query(&BBox { min: p, max: p })
    }

    /// Every pair (i, j), i < j, whose boxes grown by `pad` intersect.
    pub fn candidate_pairs(&self, pad: f64) -> Vec<(usize, usize)> {
        let mut pairs = Vec::new();
        for (i, b) in self.boxes.iter().enumerate() {
            if b.is_empty() {
                continue;
            }
            for j in self.query(&b.expand(pad)) {
                if j > i {
                    pairs.push((i, j));
                }
            }
        }
        pairs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_match_brute_force() {
        let mut boxes = Vec::new();
        let mut seed = 7u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        for _ in 0..300 {
            let x = rnd() * 500.0;
            let y = rnd() * 500.0;
            boxes.push(BBox {
                min: Pt::new(x, y),
                max: Pt::new(x + 5.0 + rnd() * 30.0, y + 5.0 + rnd() * 30.0),
            });
        }
        let idx = GridIndex::new(&boxes);
        let mut got = idx.candidate_pairs(0.5);
        got.sort_unstable();
        let mut want = Vec::new();
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                if boxes[i].expand(0.5).intersects(&boxes[j]) {
                    want.push((i, j));
                }
            }
        }
        assert_eq!(got, want);
    }

    #[test]
    fn garbage_coordinates_neither_hang_nor_panic() {
        let normal = |x: f64| BBox {
            min: Pt::new(x, 817_000.0),
            max: Pt::new(x + 20.0, 817_020.0),
        };
        let boxes = vec![
            normal(236_000.0),
            normal(236_020.0),
            BBox {
                min: Pt::new(236_000.0, 817_000.0),
                max: Pt::new(1e20, 817_020.0),
            },
            BBox {
                min: Pt::new(-1e300, -1e300),
                max: Pt::new(1e300, 1e300),
            },
            BBox {
                min: Pt::new(f64::NAN, 0.0),
                max: Pt::new(f64::NAN, 1.0),
            },
            BBox {
                min: Pt::new(f64::NEG_INFINITY, 0.0),
                max: Pt::new(f64::INFINITY, 1.0),
            },
        ];
        let idx = GridIndex::new(&boxes);
        // The grid is laid out from the ordinary boxes alone.
        assert_eq!(idx.cell, 20.0);
        assert_eq!(idx.origin, Pt::new(236_000.0, 817_000.0));
        let pairs = idx.candidate_pairs(0.05);
        assert!(pairs.contains(&(0, 1)), "{pairs:?}");
        assert!(pairs.contains(&(0, 2)), "{pairs:?}");
        let q = BBox {
            min: Pt::new(-1e300, -1e300),
            max: Pt::new(1e300, 1e300),
        };
        let all = idx.query(&q);
        assert!(all.contains(&0) && all.contains(&1) && all.contains(&2), "{all:?}");
        let nan = BBox {
            min: Pt::new(f64::NAN, f64::NAN),
            max: Pt::new(f64::NAN, f64::NAN),
        };
        let _ = idx.query(&nan);
        let _ = idx.query_point(Pt::new(236_010.0, 817_010.0));
    }
}
