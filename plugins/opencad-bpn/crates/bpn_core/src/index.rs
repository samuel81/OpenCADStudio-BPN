//! A uniform-grid spatial index over bounding boxes.
//!
//! Parcels in one village sheet are of similar size, which is the case a
//! uniform grid handles best: building is O(n), and each query touches only
//! the few cells under its box.

use crate::geom::{BBox, Pt};
use std::collections::HashMap;

pub struct GridIndex {
    cell: f64,
    origin: Pt,
    cells: HashMap<(i64, i64), Vec<usize>>,
    boxes: Vec<BBox>,
}

impl GridIndex {
    /// Index `boxes`; ids are their positions in the slice.
    pub fn new(boxes: &[BBox]) -> Self {
        let valid: Vec<&BBox> = boxes.iter().filter(|b| !b.is_empty()).collect();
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
            if (x1 - x0 + 1) * (y1 - y0 + 1) > 1_000_000 {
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
        let span = (x1 - x0 + 1).saturating_mul(y1 - y0 + 1);
        if span > self.cells.len() as i64 {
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
}
