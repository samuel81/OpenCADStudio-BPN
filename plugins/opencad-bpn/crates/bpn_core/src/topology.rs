//! Parcel topology checks.
//!
//! The rules a land-parcel map must meet before it is handed in:
//!
//! - every parcel is a closed ring with at least three distinct corners and a
//!   real area, no repeated vertices and no self-crossing;
//! - no two parcels overlap, and no parcel appears twice;
//! - neighbouring parcels share their boundary exactly: a corner that sits a
//!   few millimetres or centimetres off its neighbour's boundary is a gap or a
//!   sliver;
//! - every parcel holds exactly one NIB label, every NIB label sits inside a
//!   parcel, and no NIB is used twice.
//!
//! Candidate pairs come from a grid index and are checked on all cores, so a
//! village sheet of thousands of parcels checks in milliseconds.

use crate::geom::{
    dist_point_segment, distance_to_boundary, interior_point, point_in_polygon, polygon_signed_area, proper_crossing,
    BBox, Pt, Ring,
};
use crate::index::GridIndex;
use crate::nib;
use std::collections::HashMap;

/// A parcel to check: its drawing handle and its boundary.
#[derive(Debug, Clone)]
pub struct ParcelInput {
    pub id: u64,
    pub ring: Ring,
}

/// A text or point that names a parcel (its NIB).
#[derive(Debug, Clone)]
pub struct LabelInput {
    pub id: u64,
    pub at: Pt,
    pub text: String,
}

/// Tolerances, in drawing units (metres).
#[derive(Debug, Clone, Copy)]
pub struct CheckConfig {
    /// Points closer than this are the same point (default 0.5 mm).
    pub eps: f64,
    /// A corner within this distance of a neighbour's boundary, but not on
    /// it, is a gap or sliver (default 5 cm).
    pub gap_tolerance: f64,
    /// Parcels smaller than this are degenerate (default 0.01 m²).
    pub min_area: f64,
    /// Largest chord tolerance used to straighten arcs (default 5 mm); the
    /// check uses at most half of `eps`, so shared arcs line up.
    pub arc_sagitta: f64,
    /// Check NIB labels (needs labels; off when there are none yet).
    pub check_labels: bool,
    /// Worker threads; 0 uses every core.
    pub threads: usize,
}

impl Default for CheckConfig {
    fn default() -> Self {
        CheckConfig {
            eps: 0.0005,
            gap_tolerance: 0.05,
            min_area: 0.01,
            arc_sagitta: 0.005,
            check_labels: true,
            threads: 0,
        }
    }
}

/// What went wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IssueKind {
    /// The polyline is open. `value` is the gap between its ends.
    NotClosed,
    /// Fewer than three distinct corners, or no area.
    Degenerate,
    /// Two consecutive vertices at the same place.
    DuplicateVertex,
    /// A drawn side shorter than the gap tolerance but longer than `eps`:
    /// usually a stray vertex. `value` is its length.
    ShortSide,
    /// The boundary crosses itself.
    SelfIntersection,
    /// The same parcel is drawn twice.
    DuplicateParcel,
    /// Two parcels overlap.
    Overlap,
    /// A corner lies near, but not on, a neighbour's boundary. `value` is the
    /// distance.
    Gap,
    /// A parcel holds no NIB label.
    NoLabel,
    /// A parcel holds more than one NIB label.
    MultipleLabels,
    /// A NIB label lies outside every parcel.
    OrphanLabel,
    /// The same NIB labels more than one parcel.
    DuplicateNib,
}

impl IssueKind {
    /// Short English name, for reports.
    pub fn name(&self) -> &'static str {
        match self {
            IssueKind::NotClosed => "not closed",
            IssueKind::Degenerate => "degenerate parcel",
            IssueKind::DuplicateVertex => "duplicate vertex",
            IssueKind::ShortSide => "very short side",
            IssueKind::SelfIntersection => "self-intersection",
            IssueKind::DuplicateParcel => "duplicate parcel",
            IssueKind::Overlap => "overlap",
            IssueKind::Gap => "gap or sliver",
            IssueKind::NoLabel => "no NIB label",
            IssueKind::MultipleLabels => "several NIB labels",
            IssueKind::OrphanLabel => "NIB label outside parcels",
            IssueKind::DuplicateNib => "duplicate NIB",
        }
    }

    /// Indonesian name, as operators say it.
    pub fn name_id(&self) -> &'static str {
        match self {
            IssueKind::NotClosed => "poligon tidak tertutup",
            IssueKind::Degenerate => "bidang tidak valid",
            IssueKind::DuplicateVertex => "titik ganda",
            IssueKind::ShortSide => "sisi sangat pendek",
            IssueKind::SelfIntersection => "batas berpotongan sendiri",
            IssueKind::DuplicateParcel => "bidang ganda",
            IssueKind::Overlap => "tumpang tindih",
            IssueKind::Gap => "celah",
            IssueKind::NoLabel => "tanpa NIB",
            IssueKind::MultipleLabels => "NIB lebih dari satu",
            IssueKind::OrphanLabel => "NIB di luar bidang",
            IssueKind::DuplicateNib => "NIB ganda",
        }
    }
}

/// One problem, with where to look.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub kind: IssueKind,
    pub at: Pt,
    pub parcels: Vec<u64>,
    pub labels: Vec<u64>,
    pub value: f64,
}

/// What the check found about one parcel.
#[derive(Debug, Clone, PartialEq)]
pub struct ParcelSummary {
    pub id: u64,
    pub area: f64,
    pub perimeter: f64,
    /// The single NIB label inside it, when there is exactly one.
    pub label: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub issues: Vec<Issue>,
    pub parcels: Vec<ParcelSummary>,
    pub pairs_checked: usize,
}

impl Report {
    pub fn count(&self, kind: IssueKind) -> usize {
        self.issues.iter().filter(|i| i.kind == kind).count()
    }
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }
    /// Issue counts by kind, in a stable order.
    pub fn tally(&self) -> Vec<(IssueKind, usize)> {
        let mut m: HashMap<IssueKind, usize> = HashMap::new();
        for i in &self.issues {
            *m.entry(i.kind).or_default() += 1;
        }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort();
        v
    }
}

struct Prepared {
    id: u64,
    /// The boundary with arcs straightened, for crossings and containment.
    pts: Vec<Pt>,
    /// The drawn corners only, for the gap check: a point on an arc's
    /// straightened run is not a corner.
    corners: Vec<Pt>,
    bbox: BBox,
    usable: bool,
}

/// Run every check.
pub fn check(parcels: &[ParcelInput], labels: &[LabelInput], cfg: &CheckConfig) -> Report {
    let mut issues = Vec::new();
    let mut summaries = Vec::with_capacity(parcels.len());
    let prepared: Vec<Prepared> = parcels.iter().map(|p| prepare(p, cfg, &mut issues)).collect();
    for (p, prep) in parcels.iter().zip(&prepared) {
        let ring = if p.ring.closed {
            p.ring.clone()
        } else {
            Ring {
                closed: true,
                ..p.ring.clone()
            }
        };
        summaries.push(ParcelSummary {
            id: prep.id,
            area: ring.area(),
            perimeter: ring.perimeter(),
            label: None,
        });
    }

    let boxes: Vec<BBox> = prepared
        .iter()
        .map(|p| if p.usable { p.bbox } else { BBox::empty() })
        .collect();
    let index = GridIndex::new(&boxes);
    let pairs = index.candidate_pairs(cfg.gap_tolerance + cfg.eps);
    let pairs_checked = pairs.len();
    issues.extend(par_map_pairs(&pairs, cfg.threads, |&(i, j)| {
        check_pair(&prepared[i], &prepared[j], cfg)
    }));

    if cfg.check_labels {
        check_labels(&prepared, &index, labels, cfg, &mut issues, &mut summaries);
    }

    issues.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.parcels.cmp(&b.parcels))
            .then_with(|| a.labels.cmp(&b.labels))
    });
    Report {
        issues,
        parcels: summaries,
        pairs_checked,
    }
}

fn prepare(p: &ParcelInput, cfg: &CheckConfig, issues: &mut Vec<Issue>) -> Prepared {
    let ring = &p.ring;
    let first = ring.vertices.first().map(|v| v.p).unwrap_or_default();
    let mut closes_by_touch = false;
    if !ring.closed {
        let gap = ring.closure_gap();
        closes_by_touch = gap <= cfg.gap_tolerance;
        issues.push(Issue {
            kind: IssueKind::NotClosed,
            at: ring.vertices.last().map(|v| v.p).unwrap_or(first),
            parcels: vec![p.id],
            labels: vec![],
            value: gap,
        });
    }
    let closed_ring = Ring {
        vertices: ring.vertices.clone(),
        closed: true,
    };
    // Sides of the drawn vertices that are longer than `eps` but within the
    // gap tolerance: a stray vertex, not a real side. (Checked before arcs
    // are straightened, whose chords are not drawn sides.)
    {
        let v = &ring.vertices;
        let n = v.len();
        let sides = if ring.closed { n } else { n.saturating_sub(1) };
        for i in 0..sides {
            let (a, b) = (v[i].p, v[(i + 1) % n].p);
            let d = a.dist(b);
            if d > cfg.eps && d <= cfg.gap_tolerance {
                issues.push(Issue {
                    kind: IssueKind::ShortSide,
                    at: b,
                    parcels: vec![p.id],
                    labels: vec![],
                    value: d,
                });
            }
        }
    }
    // Arcs become chords that stray from the true arc by at most half the
    // point tolerance, so two parcels sharing an arc, each straightened on
    // its own vertices, still meet within `eps` and are not reported as
    // overlapping or gapped.
    let mut pts = closed_ring.densify(cfg.arc_sagitta.min(cfg.eps * 0.5));
    // An open polyline whose ends nearly touch is checked as if closed (it
    // is already reported as not closed). A closed ring keeps a repeated
    // closing vertex, which is reported below as a duplicate vertex.
    if pts.len() > 1
        && !ring.closed
        && closes_by_touch
        && pts[0].dist(pts[pts.len() - 1]) <= cfg.gap_tolerance.max(cfg.eps)
    {
        pts.pop();
    }
    // Repeated consecutive vertices.
    let mut clean: Vec<Pt> = Vec::with_capacity(pts.len());
    for &q in &pts {
        if let Some(&last) = clean.last() {
            if last.dist(q) <= cfg.eps {
                issues.push(Issue {
                    kind: IssueKind::DuplicateVertex,
                    at: q,
                    parcels: vec![p.id],
                    labels: vec![],
                    value: last.dist(q),
                });
                continue;
            }
        }
        clean.push(q);
    }
    if clean.len() > 2 && clean[0].dist(clean[clean.len() - 1]) <= cfg.eps {
        let q = clean.pop().unwrap();
        issues.push(Issue {
            kind: IssueKind::DuplicateVertex,
            at: q,
            parcels: vec![p.id],
            labels: vec![],
            value: 0.0,
        });
    }
    let area = polygon_signed_area(&clean).abs();
    let usable_shape = ring.closed || closes_by_touch;
    // A figure-eight nets out to little or no area, so look for the crossing
    // before judging the area.
    if clean.len() >= 4 {
        if let Some(at) = self_crossing(&clean, cfg.eps) {
            issues.push(Issue {
                kind: IssueKind::SelfIntersection,
                at,
                parcels: vec![p.id],
                labels: vec![],
                value: 0.0,
            });
        }
    }
    if clean.len() < 3 || area < cfg.min_area {
        issues.push(Issue {
            kind: IssueKind::Degenerate,
            at: clean.first().copied().unwrap_or(first),
            parcels: vec![p.id],
            labels: vec![],
            value: area,
        });
        return Prepared {
            id: p.id,
            bbox: BBox::of(&clean),
            pts: clean,
            corners: ring.vertices.iter().map(|v| v.p).collect(),
            usable: false,
        };
    }
    Prepared {
        id: p.id,
        bbox: BBox::of(&clean),
        pts: clean,
        corners: ring.vertices.iter().map(|v| v.p).collect(),
        usable: usable_shape,
    }
}

fn self_crossing(pts: &[Pt], eps: f64) -> Option<Pt> {
    let n = pts.len();
    for i in 0..n {
        let (a1, a2) = (pts[i], pts[(i + 1) % n]);
        let ba = BBox::of(&[a1, a2]).expand(eps);
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue; // adjacent through the closure
            }
            let (b1, b2) = (pts[j], pts[(j + 1) % n]);
            if !ba.intersects(&BBox::of(&[b1, b2])) {
                continue;
            }
            if let Some(x) = proper_crossing(a1, a2, b1, b2, eps) {
                return Some(x);
            }
        }
    }
    None
}

fn strictly_inside(p: Pt, poly: &[Pt], eps: f64) -> bool {
    point_in_polygon(p, poly) && distance_to_boundary(p, poly) > eps
}

fn same_shape(a: &[Pt], b: &[Pt], eps: f64) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| p.dist(*q) <= eps))
}

fn check_pair(a: &Prepared, b: &Prepared, cfg: &CheckConfig) -> Vec<Issue> {
    let eps = cfg.eps;
    let ids = vec![a.id.min(b.id), a.id.max(b.id)];
    if same_shape(&a.pts, &b.pts, eps) {
        return vec![Issue {
            kind: IssueKind::DuplicateParcel,
            at: a.pts[0],
            parcels: ids,
            labels: vec![],
            value: 0.0,
        }];
    }
    // Overlap: a proper crossing of two edges …
    if a.bbox.intersects(&b.bbox) {
        let na = a.pts.len();
        let nb = b.pts.len();
        for i in 0..na {
            let (p1, p2) = (a.pts[i], a.pts[(i + 1) % na]);
            let bb = BBox::of(&[p1, p2]);
            if !bb.intersects(&b.bbox) {
                continue;
            }
            for j in 0..nb {
                let (q1, q2) = (b.pts[j], b.pts[(j + 1) % nb]);
                if let Some(x) = proper_crossing(p1, p2, q1, q2, eps) {
                    return vec![Issue {
                        kind: IssueKind::Overlap,
                        at: x,
                        parcels: ids,
                        labels: vec![],
                        value: 0.0,
                    }];
                }
            }
        }
        // … or a point of one strictly inside the other (containment,
        // shared corners with a diagonal edge, identical outlines).
        for (x, y) in [(a, b), (b, a)] {
            let n = x.pts.len();
            let probes = x
                .pts
                .iter()
                .copied()
                .chain((0..n).map(|i| x.pts[i].lerp(x.pts[(i + 1) % n], 0.5)))
                .chain(interior_point(&x.pts));
            for p in probes {
                if y.bbox.contains(p) && strictly_inside(p, &y.pts, eps) {
                    return vec![Issue {
                        kind: IssueKind::Overlap,
                        at: p,
                        parcels: ids,
                        labels: vec![],
                        value: 0.0,
                    }];
                }
            }
        }
    }
    // Gaps and slivers: a corner near, but not on, the other boundary.
    let mut out = Vec::new();
    for (x, y) in [(a, b), (b, a)] {
        let grown = y.bbox.expand(cfg.gap_tolerance);
        for &v in &x.corners {
            if !grown.contains(v) {
                continue;
            }
            let ny = y.pts.len();
            let d = (0..ny)
                .map(|j| dist_point_segment(v, y.pts[j], y.pts[(j + 1) % ny]))
                .fold(f64::INFINITY, f64::min);
            if d > eps && d <= cfg.gap_tolerance {
                out.push(Issue {
                    kind: IssueKind::Gap,
                    at: v,
                    parcels: ids.clone(),
                    labels: vec![],
                    value: d,
                });
            }
        }
    }
    out
}

fn check_labels(
    prepared: &[Prepared],
    index: &GridIndex,
    labels: &[LabelInput],
    cfg: &CheckConfig,
    issues: &mut Vec<Issue>,
    summaries: &mut [ParcelSummary],
) {
    let mut inside: Vec<Vec<usize>> = vec![Vec::new(); prepared.len()];
    for (li, label) in labels.iter().enumerate() {
        let hits: Vec<usize> = index
            .query_point(label.at)
            .into_iter()
            .filter(|&pi| prepared[pi].usable && point_in_polygon(label.at, &prepared[pi].pts))
            .collect();
        if hits.is_empty() {
            issues.push(Issue {
                kind: IssueKind::OrphanLabel,
                at: label.at,
                parcels: vec![],
                labels: vec![label.id],
                value: 0.0,
            });
        }
        for pi in hits {
            inside[pi].push(li);
        }
    }
    for (pi, prep) in prepared.iter().enumerate() {
        if !prep.usable {
            continue;
        }
        match inside[pi].as_slice() {
            [] => issues.push(Issue {
                kind: IssueKind::NoLabel,
                at: interior_point(&prep.pts).unwrap_or(prep.pts[0]),
                parcels: vec![prep.id],
                labels: vec![],
                value: 0.0,
            }),
            [only] => summaries[pi].label = Some(labels[*only].id),
            many => issues.push(Issue {
                kind: IssueKind::MultipleLabels,
                at: labels[many[0]].at,
                parcels: vec![prep.id],
                labels: many.iter().map(|&l| labels[l].id).collect(),
                value: many.len() as f64,
            }),
        }
    }
    let mut by_nib: HashMap<String, Vec<usize>> = HashMap::new();
    for (li, l) in labels.iter().enumerate() {
        let key = nib::normalize(&l.text);
        if !key.is_empty() {
            by_nib.entry(key).or_default().push(li);
        }
    }
    let mut dups: Vec<_> = by_nib.into_values().filter(|v| v.len() > 1).collect();
    dups.sort();
    for group in dups {
        issues.push(Issue {
            kind: IssueKind::DuplicateNib,
            at: labels[group[0]].at,
            parcels: vec![],
            labels: group.iter().map(|&l| labels[l].id).collect(),
            value: group.len() as f64,
        });
    }
    let _ = cfg;
}

/// Map `f` over `items` on `threads` worker threads (0 = all cores),
/// concatenating the results in input order.
fn par_map_pairs<T: Sync, R: Send>(items: &[T], threads: usize, f: impl Fn(&T) -> Vec<R> + Sync) -> Vec<R> {
    let threads = if threads == 0 {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
    } else {
        threads
    };
    // Small jobs are not worth a thread.
    if threads <= 1 || items.len() < 2048 {
        return items.iter().flat_map(&f).collect();
    }
    let chunk = items.len().div_ceil(threads);
    std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| {
                let f = &f;
                s.spawn(move || part.iter().flat_map(f).collect::<Vec<R>>())
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("topology worker panicked"))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Pt;

    fn rect(id: u64, x: f64, y: f64, w: f64, h: f64) -> ParcelInput {
        let pts = [
            Pt::new(x, y),
            Pt::new(x + w, y),
            Pt::new(x + w, y + h),
            Pt::new(x, y + h),
        ];
        ParcelInput {
            id,
            ring: Ring::from_points(&pts, true),
        }
    }
    fn label(id: u64, x: f64, y: f64, t: &str) -> LabelInput {
        LabelInput {
            id,
            at: Pt::new(x, y),
            text: t.into(),
        }
    }
    fn no_labels() -> CheckConfig {
        CheckConfig {
            check_labels: false,
            ..CheckConfig::default()
        }
    }
    const X0: f64 = 236_200.0;
    const Y0: f64 = 817_190.0;

    /// Parcel A below an arc from (x0+L, y0) to (x0, y0) with bulge `b`
    /// (bulging north); the land above the arc split into `parts` parcels,
    /// each drawn on its own piece of the arc.
    fn arc_split(b: f64, parts: usize, shift: f64) -> Vec<ParcelInput> {
        use crate::geom::Vertex;
        let (x0, y0, len) = (X0, Y0, 40.0);
        let theta = 4.0 * b.atan();
        let r = (len / 2.0) / (theta / 2.0).sin();
        // Centre below the chord (the arc bulges north).
        let c = Pt::new(x0 + len / 2.0, y0 - len / 2.0 / (theta / 2.0).tan());
        let start = (y0 - c.y).atan2(x0 + len - c.x); // angle of (x0+L, y0)
        let at = |k: f64| {
            let a = start + theta * k;
            Pt::new(c.x + r * a.cos(), c.y + r * a.sin())
        };
        let mut out = vec![ParcelInput {
            id: 1,
            ring: Ring {
                vertices: vec![
                    Vertex {
                        p: Pt::new(x0, y0 - 20.0),
                        bulge: 0.0,
                    },
                    Vertex {
                        p: Pt::new(x0 + len, y0 - 20.0),
                        bulge: 0.0,
                    },
                    Vertex { p: at(0.0), bulge: b },
                    Vertex { p: at(1.0), bulge: 0.0 },
                ],
                closed: true,
            },
        }];
        let piece = -(theta / parts as f64 / 4.0).tan();
        for k in 0..parts {
            // Walk west to east along the arc: from k+1 to k (clockwise).
            let (w, e) = (
                at(1.0 - k as f64 / parts as f64),
                at(1.0 - (k + 1) as f64 / parts as f64),
            );
            out.push(ParcelInput {
                id: 2 + k as u64,
                ring: Ring {
                    vertices: vec![
                        Vertex { p: w, bulge: piece },
                        Vertex { p: e, bulge: 0.0 },
                        Vertex {
                            p: Pt::new(e.x, y0 + 30.0 + shift),
                            bulge: 0.0,
                        },
                        Vertex {
                            p: Pt::new(w.x, y0 + 30.0 + shift),
                            bulge: 0.0,
                        },
                    ],
                    closed: true,
                },
            });
        }
        out
    }

    #[test]
    fn an_arc_shared_by_several_neighbours_is_clean() {
        for b in [0.05, 0.2, 0.4, 1.0] {
            for parts in [1, 2, 3, 7] {
                let ps = arc_split(b, parts, 0.0);
                let r = check(&ps, &[], &no_labels());
                assert!(r.is_clean(), "bulge {b}, {parts} parts: {:?}", r.issues);
                // The pieces add up to parcel A's arc.
                let above: f64 = ps[1..].iter().map(|p| p.ring.area()).sum();
                let flat = 40.0 * 30.0;
                let a_cap = 40.0 * 20.0 - ps[0].ring.area();
                assert!((above - (flat + a_cap)).abs() < 1e-6, "areas {above} {a_cap}");
            }
        }
    }

    #[test]
    fn a_bulge_into_a_neighbour_is_still_an_overlap() {
        // The neighbours' pieces bulge 2 cm less than A's arc: A overlaps them.
        let mut ps = arc_split(0.3, 2, 0.0);
        ps[0].ring.vertices[2].bulge = 0.3 + 0.002;
        let rep = check(&ps, &[], &no_labels());
        assert!(rep.count(IssueKind::Overlap) >= 1, "{:?}", rep.tally());
    }

    #[test]
    fn stray_and_repeated_vertices_are_reported() {
        // A closing vertex 2 cm from the first: a very short side.
        let mut p = rect(1, X0, Y0, 10.0, 20.0);
        p.ring.vertices.push(crate::geom::Vertex {
            p: Pt::new(X0 + 0.02, Y0),
            bulge: 0.0,
        });
        let r = check(&[p], &[], &no_labels());
        assert_eq!(r.count(IssueKind::ShortSide), 1, "{:?}", r.issues);
        assert_eq!(r.issues.len(), 1, "{:?}", r.issues);
        // A closing vertex repeating the first: a duplicate vertex.
        let mut p = rect(1, X0, Y0, 10.0, 20.0);
        p.ring.vertices.push(crate::geom::Vertex {
            p: Pt::new(X0, Y0),
            bulge: 0.0,
        });
        let r = check(&[p], &[], &no_labels());
        assert_eq!(r.count(IssueKind::DuplicateVertex), 1, "{:?}", r.issues);
        assert_eq!(r.issues.len(), 1, "{:?}", r.issues);
        // An open polyline whose ends touch: only "not closed".
        let mut p = rect(1, X0, Y0, 10.0, 20.0);
        p.ring.vertices.push(crate::geom::Vertex {
            p: Pt::new(X0, Y0),
            bulge: 0.0,
        });
        p.ring.closed = false;
        let r = check(&[p], &[], &no_labels());
        assert_eq!(r.count(IssueKind::NotClosed), 1, "{:?}", r.issues);
        assert_eq!(r.issues.len(), 1, "{:?}", r.issues);
    }

    #[test]
    fn neighbours_sharing_a_boundary_are_clean() {
        let ps = [
            rect(1, X0, Y0, 10.0, 20.0),
            rect(2, X0 + 10.0, Y0, 15.0, 20.0),
            rect(3, X0, Y0 + 20.0, 25.0, 8.0),
        ];
        let r = check(&ps, &[], &no_labels());
        assert!(r.is_clean(), "{:?}", r.issues);
        assert_eq!(r.pairs_checked, 3);
        assert!((r.parcels[0].area - 200.0).abs() < 1e-9);
    }

    #[test]
    fn t_junction_without_shared_vertex_is_clean() {
        // Parcel 3 spans the top of 1 and 2: 1 and 2's top corners meet the
        // middle of 3's bottom edge.
        let ps = [
            rect(1, X0, Y0, 10.0, 10.0),
            rect(2, X0 + 10.0, Y0, 10.0, 10.0),
            rect(3, X0, Y0 + 10.0, 20.0, 10.0),
        ];
        assert!(check(&ps, &[], &no_labels()).is_clean());
    }

    #[test]
    fn overlap_by_crossing_and_by_containment() {
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0 + 9.0, Y0 + 2.0, 10.0, 5.0)],
            &[],
            &no_labels(),
        );
        assert_eq!(r.count(IssueKind::Overlap), 1, "{:?}", r.issues);
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0 + 2.0, Y0 + 2.0, 3.0, 3.0)],
            &[],
            &no_labels(),
        );
        assert_eq!(r.count(IssueKind::Overlap), 1);
        // Inner parcel sharing two outer edges (corner-inset): no crossing,
        // vertex on boundary, but its interior is inside.
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0, Y0, 5.0, 5.0)],
            &[],
            &no_labels(),
        );
        assert_eq!(r.count(IssueKind::Overlap), 1, "{:?}", r.issues);
    }

    #[test]
    fn duplicate_parcel() {
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0, Y0, 10.0, 10.0)],
            &[],
            &no_labels(),
        );
        assert_eq!(r.count(IssueKind::DuplicateParcel), 1);
        assert_eq!(r.count(IssueKind::Overlap), 0);
    }

    #[test]
    fn small_gap_and_sliver_are_found_wide_road_is_not() {
        // 2 cm gap between neighbours.
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0 + 10.02, Y0, 10.0, 10.0)],
            &[],
            &no_labels(),
        );
        assert_eq!(r.count(IssueKind::Gap), 4, "{:?}", r.issues);
        assert!((r.issues[0].value - 0.02).abs() < 1e-6);
        // 1 cm sliver overlap is an overlap, not a gap.
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0 + 9.99, Y0, 10.0, 10.0)],
            &[],
            &no_labels(),
        );
        assert_eq!(r.count(IssueKind::Overlap), 1);
        // A 6 m road between parcels is not a gap.
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0 + 16.0, Y0, 10.0, 10.0)],
            &[],
            &no_labels(),
        );
        assert!(r.is_clean());
        // 0.3 mm off is "the same point".
        let r = check(
            &[rect(1, X0, Y0, 10.0, 10.0), rect(2, X0 + 10.0003, Y0, 10.0, 10.0)],
            &[],
            &no_labels(),
        );
        assert!(r.is_clean(), "{:?}", r.issues);
    }

    #[test]
    fn open_degenerate_duplicate_vertex_and_bowtie() {
        let open = ParcelInput {
            id: 1,
            ring: Ring::from_points(
                &[
                    Pt::new(0.0, 0.0),
                    Pt::new(10.0, 0.0),
                    Pt::new(10.0, 10.0),
                    Pt::new(0.0, 10.0),
                    Pt::new(0.0, 0.01),
                ],
                false,
            ),
        };
        let r = check(&[open], &[], &no_labels());
        assert_eq!(r.count(IssueKind::NotClosed), 1);
        assert!((r.issues[0].value - 0.01).abs() < 1e-12);
        assert_eq!(r.count(IssueKind::Degenerate), 0);

        let line = ParcelInput {
            id: 2,
            ring: Ring::from_points(&[Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), Pt::new(20.0, 0.0)], true),
        };
        assert_eq!(check(&[line], &[], &no_labels()).count(IssueKind::Degenerate), 1);

        let dup = ParcelInput {
            id: 3,
            ring: Ring::from_points(
                &[
                    Pt::new(0.0, 0.0),
                    Pt::new(10.0, 0.0),
                    Pt::new(10.0, 0.0),
                    Pt::new(10.0, 10.0),
                    Pt::new(0.0, 10.0),
                ],
                true,
            ),
        };
        let r = check(&[dup], &[], &no_labels());
        assert_eq!(r.count(IssueKind::DuplicateVertex), 1);
        assert!((r.parcels[0].area - 100.0).abs() < 1e-9);

        let bowtie = ParcelInput {
            id: 4,
            ring: Ring::from_points(
                &[
                    Pt::new(0.0, 0.0),
                    Pt::new(10.0, 10.0),
                    Pt::new(10.0, 0.0),
                    Pt::new(0.0, 10.0),
                ],
                true,
            ),
        };
        assert_eq!(
            check(&[bowtie], &[], &no_labels()).count(IssueKind::SelfIntersection),
            1
        );
    }

    #[test]
    fn nib_labels() {
        let ps = [
            rect(1, 0.0, 0.0, 10.0, 10.0),
            rect(2, 10.0, 0.0, 10.0, 10.0),
            rect(3, 20.0, 0.0, 10.0, 10.0),
        ];
        let ls = [
            label(100, 5.0, 5.0, "10.01.02.03.00001"),
            label(101, 15.0, 5.0, "10010203 00001"), // same NIB written differently
            label(102, 16.0, 6.0, "10.01.02.03.00002"),
            label(103, 50.0, 50.0, "10.01.02.03.00003"),
        ];
        let r = check(&ps, &ls, &CheckConfig::default());
        assert_eq!(r.count(IssueKind::MultipleLabels), 1);
        assert_eq!(r.count(IssueKind::NoLabel), 1);
        assert_eq!(r.count(IssueKind::OrphanLabel), 1);
        assert_eq!(r.count(IssueKind::DuplicateNib), 1);
        assert_eq!(r.parcels[0].label, Some(100));
        assert_eq!(r.parcels[1].label, None);
    }

    #[test]
    fn large_grid_is_clean_and_parallel_matches_serial() {
        let mut ps = Vec::new();
        let mut id = 0;
        for i in 0..60 {
            for j in 0..60 {
                id += 1;
                ps.push(rect(id, X0 + i as f64 * 12.5, Y0 + j as f64 * 20.0, 12.5, 20.0));
            }
        }
        // Nudge one corner 1 cm into a gap.
        ps[100].ring.vertices[1].p.x += 0.01;
        let serial = check(
            &ps,
            &[],
            &CheckConfig {
                threads: 1,
                ..no_labels()
            },
        );
        let parallel = check(
            &ps,
            &[],
            &CheckConfig {
                threads: 4,
                ..no_labels()
            },
        );
        assert_eq!(serial.issues, parallel.issues);
        // Each inner parcel touches eight neighbours: about four pairs apiece.
        assert!(serial.pairs_checked > 3600 * 3, "{}", serial.pairs_checked);
        assert!(
            serial.count(IssueKind::Overlap) >= 1,
            "moving a corner out 1 cm overlaps the neighbour"
        );
    }
}
