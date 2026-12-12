//! `cargo bench -p bpn_core`: times the topology check on a synthetic village
//! sheet (no bench framework, so it builds offline).

use bpn_core::geom::{Pt, Ring};
use bpn_core::topology::{check, CheckConfig, LabelInput, ParcelInput};
use std::time::Instant;

fn main() {
    for side in [50usize, 100, 200] {
        let mut parcels = Vec::new();
        let mut labels = Vec::new();
        let (x0, y0) = (236_200.0, 817_190.0);
        for i in 0..side {
            for j in 0..side {
                let (x, y) = (x0 + i as f64 * 12.5, y0 + j as f64 * 20.0);
                // Six corners per parcel: a midpoint on the long sides.
                let pts = [
                    Pt::new(x, y),
                    Pt::new(x + 12.5, y),
                    Pt::new(x + 12.5, y + 10.0),
                    Pt::new(x + 12.5, y + 20.0),
                    Pt::new(x, y + 20.0),
                    Pt::new(x, y + 10.0),
                ];
                let id = (i * side + j) as u64;
                parcels.push(ParcelInput {
                    id,
                    ring: Ring::from_points(&pts, true),
                });
                labels.push(LabelInput {
                    id: 1_000_000 + id,
                    at: Pt::new(x + 6.0, y + 9.0),
                    text: format!("1001020300{id:05}"),
                });
            }
        }
        let t = Instant::now();
        let report = check(&parcels, &labels, &CheckConfig::default());
        let dt = t.elapsed();
        println!(
            "{:>6} parcels: {:>8.2} ms, {} candidate pairs, {} issues",
            parcels.len(),
            dt.as_secs_f64() * 1e3,
            report.pairs_checked,
            report.issues.len()
        );
    }
}
