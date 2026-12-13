//! Parcel geometry: points, rings with bulges, area, perimeter, centroid.
//!
//! Drawing coordinates in TM-3 are large (eastings of a few hundred thousand,
//! northings above a million), so every accumulation is done relative to the
//! ring's first vertex. That keeps the shoelace sum exact to well below a
//! square millimetre instead of losing digits to cancellation.

use std::f64::consts::PI;

/// A 2D point in drawing units (metres for TM-3 drawings).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

#[allow(clippy::should_implement_trait)]
impl Pt {
    pub const fn new(x: f64, y: f64) -> Self {
        Pt { x, y }
    }
    pub fn sub(self, o: Pt) -> Pt {
        Pt::new(self.x - o.x, self.y - o.y)
    }
    pub fn add(self, o: Pt) -> Pt {
        Pt::new(self.x + o.x, self.y + o.y)
    }
    pub fn scale(self, s: f64) -> Pt {
        Pt::new(self.x * s, self.y * s)
    }
    pub fn dot(self, o: Pt) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: Pt) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, o: Pt) -> f64 {
        self.sub(o).len()
    }
    pub fn lerp(self, o: Pt, t: f64) -> Pt {
        Pt::new(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t)
    }
}

/// A polyline vertex with the bulge of the segment that starts at it
/// (`tan(θ/4)`, positive counter-clockwise), as DWG stores it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vertex {
    pub p: Pt,
    pub bulge: f64,
}

impl Vertex {
    pub const fn line(x: f64, y: f64) -> Self {
        Vertex {
            p: Pt::new(x, y),
            bulge: 0.0,
        }
    }
}

/// An axis-aligned bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BBox {
    pub min: Pt,
    pub max: Pt,
}

impl BBox {
    pub fn empty() -> Self {
        BBox {
            min: Pt::new(f64::INFINITY, f64::INFINITY),
            max: Pt::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        }
    }
    pub fn of(points: &[Pt]) -> Self {
        let mut b = Self::empty();
        for p in points {
            b.include(*p);
        }
        b
    }
    pub fn include(&mut self, p: Pt) {
        self.min.x = self.min.x.min(p.x);
        self.min.y = self.min.y.min(p.y);
        self.max.x = self.max.x.max(p.x);
        self.max.y = self.max.y.max(p.y);
    }
    pub fn expand(self, d: f64) -> Self {
        BBox {
            min: Pt::new(self.min.x - d, self.min.y - d),
            max: Pt::new(self.max.x + d, self.max.y + d),
        }
    }
    pub fn intersects(&self, o: &BBox) -> bool {
        self.min.x <= o.max.x && o.min.x <= self.max.x && self.min.y <= o.max.y && o.min.y <= self.max.y
    }
    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
    pub fn width(&self) -> f64 {
        self.max.x - self.min.x
    }
    pub fn height(&self) -> f64 {
        self.max.y - self.min.y
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }
}

/// A parcel boundary as drawn: vertices with bulges and a closed flag.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ring {
    pub vertices: Vec<Vertex>,
    pub closed: bool,
}

impl Ring {
    pub fn from_points(points: &[Pt], closed: bool) -> Self {
        Ring {
            vertices: points.iter().map(|p| Vertex { p: *p, bulge: 0.0 }).collect(),
            closed,
        }
    }

    /// Which vertices survive duplicate removal, each with the bulge it must
    /// carry, and whether the result is closed.
    ///
    /// Consecutive vertices within `eps` collapse into the first one, which
    /// takes the later vertex's bulge (the zero-length side between them has
    /// no arc of its own). A closed ring whose last vertex repeats the first
    /// drops it. An open ring whose ends are within `close_within` is closed
    /// (pass 0 to never close an open ring).
    pub fn dedupe_plan(&self, eps: f64, close_within: f64) -> (Vec<(usize, f64)>, bool) {
        let mut keep: Vec<(usize, f64)> = Vec::with_capacity(self.vertices.len());
        for (i, v) in self.vertices.iter().enumerate() {
            match keep.last_mut() {
                Some((j, bulge)) if self.vertices[*j].p.dist(v.p) <= eps => *bulge = v.bulge,
                _ => keep.push((i, v.bulge)),
            }
        }
        let mut closed = self.closed;
        if keep.len() >= 3 {
            let first = self.vertices[keep[0].0].p;
            let last = self.vertices[keep[keep.len() - 1].0].p;
            let gap = first.dist(last);
            if closed && gap <= eps {
                keep.pop();
            } else if !closed && gap <= close_within.max(eps) && close_within > 0.0 {
                keep.pop();
                closed = true;
            }
        }
        (keep, closed)
    }

    /// The ring with repeated vertices removed (see [`Ring::dedupe_plan`]).
    /// An open ring whose last vertex lies on its first (within `eps`) is
    /// closed, dropping that repeated vertex; other open rings stay open.
    /// Annotation works on this, so a closing vertex drawn on top of the
    /// first is not numbered or measured twice, whether or not the polyline
    /// was closed.
    pub fn simplified(&self, eps: f64) -> Ring {
        let (keep, closed) = self.dedupe_plan(eps, eps);
        Ring {
            vertices: keep
                .into_iter()
                .map(|(i, bulge)| Vertex {
                    p: self.vertices[i].p,
                    bulge,
                })
                .collect(),
            closed,
        }
    }

    /// The segments of the ring as (start, end, bulge), including the closing
    /// segment when the ring is closed.
    pub fn segments(&self) -> impl Iterator<Item = (Pt, Pt, f64)> + '_ {
        let n = self.vertices.len();
        let count = if self.closed && n > 1 { n } else { n.saturating_sub(1) };
        (0..count).map(move |i| {
            let a = self.vertices[i];
            let b = self.vertices[(i + 1) % n];
            (a.p, b.p, a.bulge)
        })
    }

    /// Signed area (counter-clockwise positive), arcs included.
    pub fn signed_area(&self) -> f64 {
        let n = self.vertices.len();
        if n < 2 {
            return 0.0;
        }
        let o = self.vertices[0].p;
        let mut twice = 0.0;
        let mut arcs = 0.0;
        // Always integrate as a closed figure: an open ring is closed by a chord.
        for i in 0..n {
            let a = self.vertices[i];
            let b = self.vertices[(i + 1) % n];
            twice += a.p.sub(o).cross(b.p.sub(o));
            let closing = i == n - 1;
            if a.bulge != 0.0 && (!closing || self.closed) {
                arcs += arc_segment_area(a.p, b.p, a.bulge);
            }
        }
        twice / 2.0 + arcs
    }

    /// Area, always positive.
    pub fn area(&self) -> f64 {
        self.signed_area().abs()
    }

    /// Boundary length, arcs included; the closing segment counts only when
    /// the ring is closed.
    pub fn perimeter(&self) -> f64 {
        self.segments().map(|(a, b, bulge)| segment_length(a, b, bulge)).sum()
    }

    pub fn is_ccw(&self) -> bool {
        self.signed_area() > 0.0
    }

    /// The vertex positions only.
    pub fn points(&self) -> Vec<Pt> {
        self.vertices.iter().map(|v| v.p).collect()
    }

    /// Straight-segment approximation: every arc becomes chords whose sagitta
    /// stays under `max_sagitta`. Returns the open point list (no repeated
    /// first point) of the closed figure.
    pub fn densify(&self, max_sagitta: f64) -> Vec<Pt> {
        let mut out = Vec::with_capacity(self.vertices.len());
        let n = self.vertices.len();
        for i in 0..n {
            let v = self.vertices[i];
            out.push(v.p);
            let has_next = i + 1 < n || self.closed;
            if v.bulge != 0.0 && has_next {
                let b = self.vertices[(i + 1) % n].p;
                out.extend(arc_points(v.p, b, v.bulge, max_sagitta));
            }
        }
        out
    }

    /// The gap between the last and first vertex of an open ring.
    pub fn closure_gap(&self) -> f64 {
        match (self.vertices.first(), self.vertices.last()) {
            (Some(a), Some(b)) if self.vertices.len() > 1 => a.p.dist(b.p),
            _ => 0.0,
        }
    }

    pub fn bbox(&self) -> BBox {
        BBox::of(&self.points())
    }
}

/// Length of a straight or arc segment.
pub fn segment_length(a: Pt, b: Pt, bulge: f64) -> f64 {
    let c = a.dist(b);
    if bulge == 0.0 || c == 0.0 {
        return c;
    }
    let theta = 4.0 * bulge.atan();
    let r = c / (2.0 * (theta / 2.0).sin().abs());
    r * theta.abs()
}

/// The middle of the arc a→b (the chord's middle when `bulge` is 0). The
/// sagitta is bulge × chord / 2, and a positive (counter-clockwise) bulge
/// swings to the right of travel.
pub fn arc_midpoint(a: Pt, b: Pt, bulge: f64) -> Pt {
    let mid = a.lerp(b, 0.5);
    let d = b.sub(a);
    if bulge == 0.0 || d.len() == 0.0 {
        return mid;
    }
    mid.add(Pt::new(d.y, -d.x).scale(bulge / 2.0))
}

/// Signed area between the chord a→b and its arc.
fn arc_segment_area(a: Pt, b: Pt, bulge: f64) -> f64 {
    let c = a.dist(b);
    if c == 0.0 {
        return 0.0;
    }
    let theta = 4.0 * bulge.atan();
    let r = c / (2.0 * (theta / 2.0).sin().abs());
    0.5 * r * r * (theta - theta.sin())
}

/// Interior points of the arc a→b (not a or b), spaced so the sagitta of each
/// chord stays under `max_sagitta`.
pub fn arc_points(a: Pt, b: Pt, bulge: f64, max_sagitta: f64) -> Vec<Pt> {
    let c = a.dist(b);
    if bulge == 0.0 || c == 0.0 {
        return Vec::new();
    }
    let theta = 4.0 * bulge.atan();
    let r = c / (2.0 * (theta / 2.0).sin().abs());
    // Sagitta of a chord subtending φ: r(1 - cos φ/2) <= s.
    let max_phi = if max_sagitta >= r {
        PI
    } else {
        2.0 * (1.0 - max_sagitta / r).acos()
    };
    let steps = ((theta.abs() / max_phi.max(1e-6)).ceil() as usize).clamp(1, 4096);
    // Centre: from the chord midpoint along the left normal for CCW arcs.
    let mid = a.lerp(b, 0.5);
    let d = b.sub(a).scale(1.0 / c);
    let left = Pt::new(-d.y, d.x);
    let h = r * (theta / 2.0).cos().abs(); // distance centre–chord
                                           // For |θ| < π the centre lies on the side the arc turns towards.
    let sign = if theta.abs() < PI {
        theta.signum()
    } else {
        -theta.signum()
    };
    let centre = mid.add(left.scale(h * sign));
    let start = (a.y - centre.y).atan2(a.x - centre.x);
    (1..steps)
        .map(|k| {
            let ang = start + theta * (k as f64 / steps as f64);
            Pt::new(centre.x + r * ang.cos(), centre.y + r * ang.sin())
        })
        .collect()
}

/// Signed area of a straight polygon given as open point list.
pub fn polygon_signed_area(pts: &[Pt]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let o = pts[0];
    let mut twice = 0.0;
    for i in 0..pts.len() {
        let a = pts[i].sub(o);
        let b = pts[(i + 1) % pts.len()].sub(o);
        twice += a.cross(b);
    }
    twice / 2.0
}

/// Area centroid of a straight polygon (open point list).
pub fn polygon_centroid(pts: &[Pt]) -> Option<Pt> {
    if pts.len() < 3 {
        return None;
    }
    let o = pts[0];
    let mut a2 = 0.0;
    let mut cx = 0.0;
    let mut cy = 0.0;
    for i in 0..pts.len() {
        let p = pts[i].sub(o);
        let q = pts[(i + 1) % pts.len()].sub(o);
        let w = p.cross(q);
        a2 += w;
        cx += (p.x + q.x) * w;
        cy += (p.y + q.y) * w;
    }
    if a2.abs() < 1e-12 {
        return None;
    }
    Some(Pt::new(o.x + cx / (3.0 * a2), o.y + cy / (3.0 * a2)))
}

/// Even-odd point-in-polygon test (open point list). Points exactly on the
/// boundary may go either way; pair it with [`distance_to_boundary`].
pub fn point_in_polygon(p: Pt, pts: &[Pt]) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let a = pts[i];
        let b = pts[j];
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if p.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Distance from `p` to the segment a–b.
pub fn dist_point_segment(p: Pt, a: Pt, b: Pt) -> f64 {
    p.dist(closest_on_segment(p, a, b))
}

/// The point of segment a–b nearest to `p`.
pub fn closest_on_segment(p: Pt, a: Pt, b: Pt) -> Pt {
    let ab = b.sub(a);
    let l2 = ab.dot(ab);
    if l2 == 0.0 {
        return a;
    }
    let t = (p.sub(a).dot(ab) / l2).clamp(0.0, 1.0);
    a.lerp(b, t)
}

/// Distance from `p` to the closed boundary of `pts`.
pub fn distance_to_boundary(p: Pt, pts: &[Pt]) -> f64 {
    let n = pts.len();
    (0..n)
        .map(|i| dist_point_segment(p, pts[i], pts[(i + 1) % n]))
        .fold(f64::INFINITY, f64::min)
}

/// Where segments p1–p2 and q1–q2 cross *properly*: each segment's ends lie
/// more than `eps` on opposite sides of the other's line. Touching, shared
/// collinear edges and T-junctions within `eps` are not crossings.
pub fn proper_crossing(p1: Pt, p2: Pt, q1: Pt, q2: Pt, eps: f64) -> Option<Pt> {
    let side = |a: Pt, b: Pt, c: Pt| -> f64 {
        let ab = b.sub(a);
        let l = ab.len();
        if l == 0.0 {
            0.0
        } else {
            ab.cross(c.sub(a)) / l
        }
    };
    let d1 = side(q1, q2, p1);
    let d2 = side(q1, q2, p2);
    let d3 = side(p1, p2, q1);
    let d4 = side(p1, p2, q2);
    let opposite = |a: f64, b: f64| (a > eps && b < -eps) || (a < -eps && b > eps);
    if opposite(d1, d2) && opposite(d3, d4) {
        let t = d1 / (d1 - d2);
        Some(p1.lerp(p2, t))
    } else {
        None
    }
}

/// A point guaranteed inside the polygon (open point list), as far from the
/// boundary as a cheap search finds: the centroid when it is well inside,
/// otherwise the middle of the widest interior span on a few scanlines.
/// This is where a NIB label or centroid point belongs.
pub fn interior_point(pts: &[Pt]) -> Option<Pt> {
    if pts.len() < 3 {
        return None;
    }
    let bb = BBox::of(pts);
    let mut best: Option<(f64, Pt)> = None;
    if let Some(c) = polygon_centroid(pts) {
        if point_in_polygon(c, pts) {
            best = Some((distance_to_boundary(c, pts), c));
        }
    }
    const LINES: usize = 15;
    for k in 1..=LINES {
        let y = bb.min.y + bb.height() * k as f64 / (LINES + 1) as f64;
        let mut xs = Vec::new();
        let n = pts.len();
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            if (a.y > y) != (b.y > y) {
                xs.push(a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks_exact(2) {
            let c = Pt::new((pair[0] + pair[1]) / 2.0, y);
            let d = distance_to_boundary(c, pts);
            if best.is_none_or(|(bd, _)| d > bd) {
                best = Some((d, c));
            }
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, s: f64) -> Vec<Pt> {
        vec![
            Pt::new(x, y),
            Pt::new(x + s, y),
            Pt::new(x + s, y + s),
            Pt::new(x, y + s),
        ]
    }

    #[test]
    fn area_is_exact_at_tm3_magnitudes() {
        // A 12.345 m × 20 m rectangle at a Jakarta TM-3 coordinate.
        let (x, y) = (236_205.153, 817_191.178);
        let pts = [
            Pt::new(x, y),
            Pt::new(x + 12.345, y),
            Pt::new(x + 12.345, y + 20.0),
            Pt::new(x, y + 20.0),
        ];
        let ring = Ring::from_points(&pts, true);
        assert!((ring.area() - 246.9).abs() < 1e-9);
        assert!((ring.perimeter() - 64.69).abs() < 1e-9);
        assert!(ring.is_ccw());
    }

    #[test]
    fn semicircle_bulge_area_and_length() {
        // Diameter 2 along x with a bulge of 1 (180°): a closed half disc.
        let ring = Ring {
            vertices: vec![
                Vertex {
                    p: Pt::new(0.0, 0.0),
                    bulge: 0.0,
                },
                Vertex {
                    p: Pt::new(2.0, 0.0),
                    bulge: 1.0,
                },
            ],
            closed: true,
        };
        // 0→1 is straight; the closing arc 1→0 turns counter-clockwise, so it
        // swings over the top and the figure runs counter-clockwise.
        assert!((ring.area() - PI / 2.0).abs() < 1e-12, "{}", ring.area());
        assert!((ring.perimeter() - (2.0 + PI)).abs() < 1e-12);
        let dense = ring.densify(0.001);
        let a = polygon_signed_area(&dense).abs();
        assert!((a - PI / 2.0).abs() < 0.01, "{a}");
    }

    #[test]
    fn arc_points_lie_on_the_arc() {
        let pts = arc_points(Pt::new(1.0, 0.0), Pt::new(-1.0, 0.0), 1.0, 0.01);
        assert!(!pts.is_empty());
        for p in &pts {
            assert!((p.len() - 1.0).abs() < 1e-12);
            assert!(p.y > 0.0, "CCW from +x to -x passes through +y");
        }
    }

    #[test]
    fn centroid_and_interior_point() {
        let sq = square(10.0, 10.0, 4.0);
        assert_eq!(polygon_centroid(&sq), Some(Pt::new(12.0, 12.0)));
        // An L shape whose centroid falls outside its body.
        let l = vec![
            Pt::new(0.0, 0.0),
            Pt::new(10.0, 0.0),
            Pt::new(10.0, 1.0),
            Pt::new(1.0, 1.0),
            Pt::new(1.0, 10.0),
            Pt::new(0.0, 10.0),
        ];
        let c = polygon_centroid(&l).unwrap();
        assert!(!point_in_polygon(c, &l));
        let ip = interior_point(&l).unwrap();
        assert!(point_in_polygon(ip, &l));
        assert!(distance_to_boundary(ip, &l) > 0.4);
    }

    #[test]
    fn crossings_ignore_touching_and_shared_edges() {
        let o = Pt::new(0.0, 0.0);
        let x = Pt::new(2.0, 0.0);
        assert!(proper_crossing(o, Pt::new(2.0, 2.0), Pt::new(0.0, 2.0), x, 1e-6).is_some());
        // T-junction: touching at an end.
        assert!(proper_crossing(o, x, Pt::new(1.0, 0.0), Pt::new(1.0, 1.0), 1e-6).is_none());
        // Collinear overlap (shared boundary).
        assert!(proper_crossing(o, x, Pt::new(1.0, 0.0), Pt::new(3.0, 0.0), 1e-6).is_none());
    }

    #[test]
    fn open_ring_closure_gap() {
        let ring = Ring::from_points(
            &[
                Pt::new(0.0, 0.0),
                Pt::new(5.0, 0.0),
                Pt::new(5.0, 5.0),
                Pt::new(0.0, 0.003),
            ],
            false,
        );
        assert!((ring.closure_gap() - 0.003).abs() < 1e-12);
    }

    #[test]
    fn arc_midpoint_is_on_the_arc() {
        for bulge in [1.0, -1.0, 0.3, -0.3, 2.5, -0.01] {
            let (a, b) = (Pt::new(800_000.0, 1_900_000.0), Pt::new(800_040.0, 1_900_010.0));
            let m = arc_midpoint(a, b, bulge);
            // On the arc: halfway along it, the densified arc passes through it.
            let mut pts = vec![a];
            pts.extend(arc_points(a, b, bulge, 1e-6));
            pts.push(b);
            let near = pts
                .windows(2)
                .map(|w| dist_point_segment(m, w[0], w[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(near < 1e-5, "bulge {bulge}: {near}");
            let first = segment_length(a, m, (bulge.atan() / 2.0).tan());
            assert!(
                (first - segment_length(a, b, bulge) / 2.0).abs() < 1e-6,
                "bulge {bulge}"
            );
        }
        assert_eq!(
            arc_midpoint(Pt::new(0.0, 0.0), Pt::new(2.0, 0.0), 0.0),
            Pt::new(1.0, 0.0)
        );
    }

    #[test]
    fn simplified_closes_an_open_ring_drawn_back_onto_its_start() {
        let pts = [
            Pt::new(0.0, 0.0),
            Pt::new(5.0, 0.0),
            Pt::new(5.0, 5.0),
            Pt::new(0.0, 5.0),
            Pt::new(0.0, 0.0),
        ];
        let r = Ring::from_points(&pts, false).simplified(0.001);
        assert!(r.closed);
        assert_eq!(r.vertices.len(), 4);
        // Ends that do not meet stay open.
        let r = Ring::from_points(&pts[..4], false).simplified(0.001);
        assert!(!r.closed);
        assert_eq!(r.vertices.len(), 4);
    }
}
