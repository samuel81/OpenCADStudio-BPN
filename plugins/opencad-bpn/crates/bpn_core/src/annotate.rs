//! Parcel annotation: side lengths along each boundary, corner numbers, a
//! coordinate table, and the area label.
//!
//! Everything returns plain placements (position, rotation, text), and the
//! plugin turns them into TEXT entities. Rotations are kept readable: text is
//! never upside down, whatever the direction the boundary was drawn in.

use crate::geom::{interior_point, point_in_polygon, polygon_signed_area, segment_length, Pt, Ring};
use std::f64::consts::PI;

/// A piece of text to place.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// Middle-centre of the text.
    pub at: Pt,
    /// Rotation in radians, counter-clockwise from +X.
    pub rotation: f64,
    pub text: String,
}

/// Fold a direction into (-90°, 90°] so text along it reads left to right.
pub fn readable_angle(mut a: f64) -> f64 {
    while a <= -PI / 2.0 + 1e-12 {
        a += PI;
    }
    while a > PI / 2.0 + 1e-12 {
        a -= PI;
    }
    a
}

/// Format a distance in metres with `decimals` places and a decimal comma
/// when `comma` is set (the Indonesian convention).
pub fn format_metres(v: f64, decimals: usize, comma: bool) -> String {
    let s = format!("{:.*}", decimals, v);
    if comma {
        s.replace('.', ",")
    } else {
        s
    }
}

/// Side-length labels: one per boundary segment, centred on it, parallel to
/// it, and pushed `offset` outside the parcel (inside when `offset` < 0).
pub fn side_labels(ring: &Ring, offset: f64, decimals: usize, comma: bool) -> Vec<Placement> {
    let ccw = ring.signed_area() >= 0.0;
    ring.segments()
        .filter(|(a, b, _)| a.dist(*b) > 1e-9)
        .map(|(a, b, bulge)| {
            let d = b.sub(a);
            let len = d.len();
            let dir = d.scale(1.0 / len);
            // Outward normal: right of travel for a CCW ring, left for CW.
            let out = if ccw {
                Pt::new(dir.y, -dir.x)
            } else {
                Pt::new(-dir.y, dir.x)
            };
            let mut mid = a.lerp(b, 0.5);
            if bulge != 0.0 {
                // The arc's midpoint: the sagitta is bulge × chord / 2, and a
                // positive (counter-clockwise) bulge swings right of travel.
                let right = Pt::new(dir.y, -dir.x);
                mid = mid.add(right.scale(bulge * len / 2.0));
            }
            Placement {
                at: mid.add(out.scale(offset)),
                rotation: readable_angle(dir.y.atan2(dir.x)),
                text: format_metres(segment_length(a, b, bulge), decimals, comma),
            }
        })
        .collect()
}

/// Corner order for numbering: clockwise, starting from the northernmost
/// corner (westernmost on a tie). Returns indices into `ring.vertices`.
pub fn corner_order(ring: &Ring) -> Vec<usize> {
    let n = ring.vertices.len();
    if n == 0 {
        return Vec::new();
    }
    let start = (0..n)
        .max_by(|&i, &j| {
            let (a, b) = (ring.vertices[i].p, ring.vertices[j].p);
            a.y.total_cmp(&b.y).then(b.x.total_cmp(&a.x))
        })
        .unwrap();
    let cw = ring.signed_area() < 0.0;
    (0..n)
        .map(|k| if cw { (start + k) % n } else { (start + n - k) % n })
        .collect()
}

/// Corner numbers, placed just inside the parcel along the bisector of each
/// corner, so that where neighbours share a corner every number stays in its
/// own parcel. `offset` is how far the number's centre keeps from both sides;
/// at a sharp corner it moves further in (at most three times `offset`).
/// Sides that are arcs are followed by their tangent at the corner. Where
/// the parcel is too narrow for that (a footpath or ditch strip), the number
/// comes closer to its corner, step by step, until it is inside.
pub fn corner_labels(ring: &Ring, first_number: u32, offset: f64) -> Vec<Placement> {
    let pts = ring.points();
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    // The outline with its arcs, to test where a number lands.
    let outline = Ring {
        vertices: ring.vertices.clone(),
        closed: true,
    }
    .densify(offset.abs().max(1e-6) * 0.01);
    let ccw = polygon_signed_area(&pts) >= 0.0;
    let unit = |d: Pt| d.scale(1.0 / d.len().max(1e-12));
    // Turn a direction by `a` radians, counter-clockwise.
    let turn = |d: Pt, a: f64| Pt::new(d.x * a.cos() - d.y * a.sin(), d.x * a.sin() + d.y * a.cos());
    corner_order(ring)
        .into_iter()
        .enumerate()
        .map(|(k, i)| {
            let p = pts[i];
            let ip = (i + n - 1) % n;
            let prev = pts[ip];
            let next = pts[(i + 1) % n];
            // Directions of travel into and out of the corner. An arc with
            // bulge b leaves its start turned by -2·atan(b) from its chord
            // and arrives turned by +2·atan(b).
            let u = turn(unit(p.sub(prev)), 2.0 * ring.vertices[ip].bulge.atan());
            let v = turn(unit(next.sub(p)), -2.0 * ring.vertices[i].bulge.atan());
            // Inward normals of the two sides; their sum is the bisector.
            let inward = |d: Pt| {
                if ccw {
                    Pt::new(-d.y, d.x)
                } else {
                    Pt::new(d.y, -d.x)
                }
            };
            let mut b = inward(u).add(inward(v));
            if b.len() < 1e-9 {
                // The sides turn straight back: step in from the first one.
                b = inward(u);
            }
            let b = unit(b);
            // Distance along the bisector that keeps `offset` from each side.
            let half = b.cross(u.scale(-1.0)).abs().max(b.cross(v).abs());
            let along = if half > 1e-9 {
                (offset / half).min(offset * 3.0)
            } else {
                offset
            };
            // Halve the distance until the number is inside; at the last
            // step it sits a sixteenth of the way in, against its corner.
            let at = (0..5)
                .map(|step| p.add(b.scale(along / f64::from(1u32 << step))))
                .find(|q| point_in_polygon(*q, &outline))
                .unwrap_or_else(|| p.add(b.scale(along / 16.0)));
            Placement {
                at,
                rotation: 0.0,
                text: (first_number + k as u32).to_string(),
            }
        })
        .collect()
}

/// One row of a coordinate table.
#[derive(Debug, Clone, PartialEq)]
pub struct CoordRow {
    pub number: u32,
    pub x: f64,
    pub y: f64,
    /// Length of the side from this corner to the next one in the table.
    pub side: f64,
}

/// The coordinate table of a parcel, in [`corner_order`]. A side that is an
/// arc is given as the arc's length, as BPNDIM writes it.
pub fn coordinate_rows(ring: &Ring, first_number: u32) -> Vec<CoordRow> {
    let order = corner_order(ring);
    let n = order.len();
    let m = ring.vertices.len();
    order
        .iter()
        .enumerate()
        .map(|(k, &i)| {
            let j = order[(k + 1) % n];
            let p = ring.vertices[i].p;
            let q = ring.vertices[j].p;
            // The side's bulge is stored on whichever end it starts from.
            let bulge = if (i + 1) % m == j {
                ring.vertices[i].bulge
            } else {
                ring.vertices[j].bulge
            };
            CoordRow {
                number: first_number + k as u32,
                x: p.x,
                y: p.y,
                side: segment_length(p, q, bulge),
            }
        })
        .collect()
}

/// Text lines of a coordinate table, laid out from `top_left` downward,
/// with columns No | X (Easting) | Y (Northing) | Jarak.
pub fn coordinate_table(
    rows: &[CoordRow],
    top_left: Pt,
    text_height: f64,
    decimals: usize,
    comma: bool,
) -> Vec<Placement> {
    let row_h = text_height * 1.8;
    let cols = [0.0, 4.0, 20.0, 36.0].map(|c| c * text_height);
    let header = ["No", "X (Timur)", "Y (Utara)", "Jarak (m)"];
    let mut out = Vec::new();
    let left = |col: usize, row: usize, text: String| Placement {
        at: Pt::new(top_left.x + cols[col], top_left.y - row_h * (row as f64 + 0.5)),
        rotation: 0.0,
        text,
    };
    for (c, h) in header.iter().enumerate() {
        out.push(left(c, 0, h.to_string()));
    }
    for (r, row) in rows.iter().enumerate() {
        out.push(left(0, r + 1, row.number.to_string()));
        out.push(left(1, r + 1, format_metres(row.x, 3, comma)));
        out.push(left(2, r + 1, format_metres(row.y, 3, comma)));
        out.push(left(3, r + 1, format_metres(row.side, decimals, comma)));
    }
    out
}

/// The area label (`L = 1.234 m²`) at a point well inside the parcel.
pub fn area_label(ring: &Ring, decimals: usize, comma: bool, sagitta: f64) -> Option<Placement> {
    let pts = ring.densify(sagitta);
    let at = interior_point(&pts)?;
    Some(Placement {
        at,
        rotation: 0.0,
        text: format!("L = {} m²", format_metres(ring.area(), decimals, comma)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::point_in_polygon;

    fn rect(cw: bool) -> Ring {
        let mut pts = vec![
            Pt::new(0.0, 0.0),
            Pt::new(10.0, 0.0),
            Pt::new(10.0, 20.0),
            Pt::new(0.0, 20.0),
        ];
        if cw {
            pts.reverse();
        }
        Ring::from_points(&pts, true)
    }

    #[test]
    fn side_labels_sit_outside_and_read_upright() {
        for cw in [false, true] {
            let labels = side_labels(&rect(cw), 0.5, 2, false);
            assert_eq!(labels.len(), 4);
            for l in &labels {
                let inside = l.at.x > 0.0 && l.at.x < 10.0 && l.at.y > 0.0 && l.at.y < 20.0;
                assert!(!inside, "{l:?}");
                assert!(l.rotation > -PI / 2.0 && l.rotation <= PI / 2.0 + 1e-9);
            }
            let texts: Vec<_> = labels.iter().map(|l| l.text.as_str()).collect();
            assert_eq!(texts.iter().filter(|t| **t == "10.00").count(), 2);
            assert_eq!(texts.iter().filter(|t| **t == "20.00").count(), 2);
        }
        assert_eq!(side_labels(&rect(false), 0.5, 2, true)[0].text, "10,00");
    }

    #[test]
    fn corners_number_clockwise_from_the_north_west() {
        for cw in [false, true] {
            let ring = rect(cw);
            let rows = coordinate_rows(&ring, 1);
            let xy: Vec<_> = rows.iter().map(|r| (r.x, r.y)).collect();
            assert_eq!(xy, vec![(0.0, 20.0), (10.0, 20.0), (10.0, 0.0), (0.0, 0.0)], "cw={cw}");
            assert_eq!(rows[0].side, 10.0);
            assert_eq!(rows[1].side, 20.0);
            let labels = corner_labels(&ring, 1, 1.0);
            let want = [("1", 1.0, 19.0), ("2", 9.0, 19.0), ("3", 9.0, 1.0), ("4", 1.0, 1.0)];
            assert_eq!(labels.len(), 4);
            for (l, (t, x, y)) in labels.iter().zip(want) {
                assert_eq!(l.text, t);
                assert!(
                    (l.at.x - x).abs() < 1e-9 && (l.at.y - y).abs() < 1e-9,
                    "inside corner {t}, cw={cw}: {:?}",
                    l.at
                );
            }
        }
    }

    #[test]
    fn corner_numbers_stay_inside_arcs_and_sharp_corners() {
        use crate::geom::Vertex;
        // A 10 x 10 square whose east side is a half circle bulging east.
        let mut verts = vec![
            Vertex::line(0.0, 0.0),
            Vertex::line(10.0, 0.0),
            Vertex::line(10.0, 10.0),
            Vertex::line(0.0, 10.0),
        ];
        verts[1].bulge = 1.0;
        let ring = Ring {
            vertices: verts,
            closed: true,
        };
        let labels = corner_labels(&ring, 1, 1.0);
        // Corner (10, 0): the arc leaves heading east, so the corner is
        // straight and its number sits 1 north of it.
        let se = labels.iter().find(|l| l.text == "3").unwrap();
        assert!(
            (se.at.x - 10.0).abs() < 1e-9 && (se.at.y - 1.0).abs() < 1e-9,
            "{:?}",
            se.at
        );
        let poly = ring.densify(0.001);
        for l in &labels {
            assert!(point_in_polygon(l.at, &poly), "{} at {:?} is outside", l.text, l.at);
        }
        // A thin wedge: its sharp tip's number moves in, but no more than 3x.
        let wedge = Ring::from_points(&[Pt::new(0.0, 0.0), Pt::new(20.0, -1.0), Pt::new(20.0, 1.0)], true);
        let poly = wedge.densify(0.001);
        for l in corner_labels(&wedge, 1, 0.5) {
            assert!(point_in_polygon(l.at, &poly), "{} at {:?}", l.text, l.at);
        }
        let tip = corner_labels(&wedge, 1, 0.5)
            .into_iter()
            .find(|l| l.at.x < 10.0)
            .unwrap();
        assert!((tip.at.x - 1.5).abs() < 1e-9 && tip.at.y.abs() < 1e-9, "{:?}", tip.at);
    }

    #[test]
    fn area_label_text() {
        let l = area_label(&rect(false), 2, true, 0.01).unwrap();
        assert_eq!(l.text, "L = 200,00 m²");
        assert_eq!(l.at, Pt::new(5.0, 10.0));
    }

    #[test]
    fn table_layout() {
        let rows = coordinate_rows(&rect(false), 1);
        let t = coordinate_table(&rows, Pt::new(0.0, 0.0), 1.0, 2, false);
        assert_eq!(t.len(), 4 + 4 * 4);
        assert_eq!(t[4].text, "1");
        assert_eq!(t[5].text, "0.000");
        assert_eq!(t[6].text, "20.000");
    }

    #[test]
    fn readable() {
        assert!((readable_angle(PI) - 0.0).abs() < 1e-12);
        assert!((readable_angle(-PI / 2.0) - PI / 2.0).abs() < 1e-12);
        assert!((readable_angle(3.0 * PI / 4.0) + PI / 4.0).abs() < 1e-12);
    }

    #[test]
    fn corner_numbers_stay_inside_a_narrow_strip() {
        // A footpath 0.8 m wide and 30 m long: narrower than twice the
        // 1.2 m offset.
        for cw in [true, false] {
            let mut pts = vec![
                Pt::new(236_000.0, 817_000.0),
                Pt::new(236_030.0, 817_000.0),
                Pt::new(236_030.0, 817_000.8),
                Pt::new(236_000.0, 817_000.8),
            ];
            if cw {
                pts.reverse();
            }
            let ring = Ring::from_points(&pts, true);
            let labels = corner_labels(&ring, 1, 1.2);
            assert_eq!(labels.len(), 4);
            for l in &labels {
                assert!(point_in_polygon(l.at, &pts), "{} at {:?} is outside", l.text, l.at);
            }
        }
        // A wide parcel keeps the full offset.
        let ring = rect(true);
        let pts = ring.points();
        for l in corner_labels(&ring, 1, 1.2) {
            let d = pts.iter().map(|p| p.dist(l.at)).fold(f64::INFINITY, f64::min);
            assert!((d - 1.2 * std::f64::consts::SQRT_2).abs() < 1e-9, "{d}");
        }
    }

    #[test]
    fn table_gives_an_arc_side_its_arc_length() {
        use crate::geom::Vertex;
        // A semicircle of radius 5 on the south side, walked both ways.
        let ccw = Ring {
            vertices: vec![
                Vertex {
                    p: Pt::new(10.0, 0.0),
                    bulge: 0.0,
                },
                Vertex::line(10.0, 10.0),
                Vertex {
                    p: Pt::new(0.0, 10.0),
                    bulge: 0.0,
                },
                Vertex {
                    p: Pt::new(0.0, 0.0),
                    bulge: 1.0,
                },
            ],
            closed: true,
        };
        let half_circle = 5.0 * std::f64::consts::PI;
        let mut cw = ccw.clone();
        cw.vertices.reverse();
        // Reversed travel: the arc's bulge moves to its other end and flips.
        for v in cw.vertices.iter_mut() {
            v.bulge = 0.0;
        }
        cw.vertices[3].bulge = -1.0; // (10,0) -> (0,0), closing the ring
        for ring in [ccw, cw] {
            let rows = coordinate_rows(&ring, 1);
            let sides: Vec<f64> = rows.iter().map(|r| r.side).collect();
            assert!(sides.iter().any(|s| (s - half_circle).abs() < 1e-9), "{sides:?}");
            let total: f64 = sides.iter().sum();
            assert!((total - (30.0 + half_circle)).abs() < 1e-9, "{sides:?}");
        }
    }
}
