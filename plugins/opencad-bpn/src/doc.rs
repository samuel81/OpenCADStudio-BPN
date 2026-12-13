//! Reading parcels and labels from the drawing, and building the entities
//! the commands add.

use bpn_core::geom::{Pt, Ring, Vertex};
use bpn_core::layers::{LayerRole, LayerStandard};
use ocs_plugin_api::host::acadrust::entities::{
    Circle, Line, LwPolyline, Point, Text, TextHorizontalAlignment, TextVerticalAlignment,
};
use ocs_plugin_api::host::acadrust::types::{Color, Vector2, Vector3};
use ocs_plugin_api::host::{EntityType, Handle, HostApi, LayerConfig, ReaderEntityKind};

/// A parcel boundary found in the drawing.
pub struct Parcel {
    pub handle: Handle,
    pub entity: EntityType,
    pub ring: Ring,
}

/// A NIB (or any) text found in the drawing.
pub struct Label {
    pub handle: Handle,
    pub at: Pt,
    pub text: String,
}

pub fn handle_id(h: Handle) -> u64 {
    u64::from(h)
}

/// How an entity's object coordinates (OCS) lie on the plan: `Some(false)`
/// when its extrusion is +Z (OCS is the drawing's XY), `Some(true)` when it
/// is -Z (as mirrored or some exported drawings have it: OCS x runs west, so
/// x is mirrored and arcs turn the other way), `None` when it is tilted out
/// of the plan, which no parcel or label is.
pub fn ocs_mirrored(normal: Vector3) -> Option<bool> {
    let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
    if !len.is_finite() || len <= 0.0 {
        // A missing extrusion is read as the default, +Z.
        return Some(false);
    }
    let (x, y, z) = (normal.x / len, normal.y / len, normal.z / len);
    if x.abs() < 1e-9 && y.abs() < 1e-9 {
        Some(z < 0.0)
    } else {
        None
    }
}

/// Mirror a point between OCS and the plan for an entity with a -Z
/// extrusion (its own inverse).
fn mirror_x(mirrored: bool, p: Pt) -> Pt {
    if mirrored {
        Pt::new(-p.x, p.y)
    } else {
        p
    }
}

/// The boundary of a 2D polyline, in drawing coordinates, or `None` for
/// anything else (including a polyline tilted out of the plan).
pub fn ring_of(e: &EntityType) -> Option<Ring> {
    let ring = |m: bool, it: &mut dyn Iterator<Item = (f64, f64, f64)>, closed: bool| Ring {
        vertices: it
            .map(|(x, y, bulge)| Vertex {
                p: mirror_x(m, Pt::new(x, y)),
                bulge: if m { -bulge } else { bulge },
            })
            .collect(),
        closed,
    };
    match e {
        EntityType::LwPolyline(p) => {
            let m = ocs_mirrored(p.normal)?;
            let mut it = p.vertices.iter().map(|v| (v.location.x, v.location.y, v.bulge));
            Some(ring(m, &mut it, p.is_closed))
        }
        EntityType::Polyline2D(p) => {
            let m = ocs_mirrored(p.normal)?;
            let mut it = p.vertices.iter().map(|v| (v.location.x, v.location.y, v.bulge));
            Some(ring(m, &mut it, p.flags.is_closed()))
        }
        _ => None,
    }
}

/// Text of a TEXT or MTEXT entity and the middle of where it is drawn, the
/// point that decides which parcel a label sits in.
///
/// Fonts are not measured: a character is taken as 0.6 of the text height
/// wide (narrow survey fonts run 0.5 to 0.8), which is close enough to put
/// the point inside the label rather than at one of its ends.
pub fn text_of(e: &EntityType) -> Option<(Pt, String)> {
    match e {
        EntityType::Text(t) => {
            let plain = bpn_core::nib::strip_mtext_codes(&t.value);
            let chars = plain.chars().count().max(1) as f64;
            let h = t.height.abs().max(1e-9);
            let width_factor = if t.width_factor > 0.0 { t.width_factor } else { 1.0 };
            let w = 0.6 * h * chars * width_factor;
            let (ux, uy) = (t.rotation.cos(), t.rotation.sin());
            // Along the baseline (u) and up the text (v), from the insertion point.
            let at = |p: ocs_plugin_api::host::acadrust::types::Vector3, du: f64, dv: f64| {
                Pt::new(p.x + du * ux - dv * uy, p.y + du * uy + dv * ux)
            };
            let ins = t.insertion_point;
            let p = match (t.horizontal_alignment, t.alignment_point) {
                // Aligned and Fit run from the insertion point to the
                // alignment point.
                (TextHorizontalAlignment::Aligned | TextHorizontalAlignment::Fit, Some(a)) => {
                    let mid = Pt::new((ins.x + a.x) / 2.0, (ins.y + a.y) / 2.0);
                    Pt::new(mid.x - h / 2.0 * uy, mid.y + h / 2.0 * ux)
                }
                (TextHorizontalAlignment::Middle, Some(a)) => Pt::new(a.x, a.y),
                (TextHorizontalAlignment::Left, _) | (_, None) => {
                    let dv = vertical_offset(t.vertical_alignment, h);
                    at(ins, w / 2.0, dv)
                }
                (TextHorizontalAlignment::Center, Some(a)) => at(a, 0.0, vertical_offset(t.vertical_alignment, h)),
                (TextHorizontalAlignment::Right, Some(a)) => at(a, -w / 2.0, vertical_offset(t.vertical_alignment, h)),
            };
            // Worked out in the text's own coordinates; a -Z extrusion
            // mirrors them onto the plan.
            let p = mirror_x(ocs_mirrored(t.normal).unwrap_or(false), p);
            Some((p, t.value.clone()))
        }
        EntityType::MText(m) => {
            use ocs_plugin_api::host::acadrust::entities::AttachmentPoint as A;
            let h = m.height.abs().max(1e-9);
            let lines = m.value.matches("\\P").count() as f64 + 1.0;
            let longest = m
                .value
                .split("\\P")
                .map(|l| bpn_core::nib::strip_mtext_codes(l).chars().count())
                .max()
                .unwrap_or(1)
                .max(1) as f64;
            let w = if m.rectangle_width > 0.0 {
                m.rectangle_width.min(0.6 * h * longest)
            } else {
                0.6 * h * longest
            };
            let tall = h * (1.0 + (lines - 1.0) * 1.667);
            let (du, dv) = match m.attachment_point {
                A::TopLeft => (w / 2.0, -tall / 2.0),
                A::TopCenter => (0.0, -tall / 2.0),
                A::TopRight => (-w / 2.0, -tall / 2.0),
                A::MiddleLeft => (w / 2.0, 0.0),
                A::MiddleCenter => (0.0, 0.0),
                A::MiddleRight => (-w / 2.0, 0.0),
                A::BottomLeft => (w / 2.0, tall / 2.0),
                A::BottomCenter => (0.0, tall / 2.0),
                A::BottomRight => (-w / 2.0, tall / 2.0),
            };
            // The saved direction is in drawing coordinates; the rotation
            // is in the text's own, which a -Z extrusion mirrors. "Up" is
            // the extrusion crossed with the text's direction.
            let s = if ocs_mirrored(m.normal).unwrap_or(false) {
                -1.0
            } else {
                1.0
            };
            let (ux, uy) = match m.dwg_x_direction {
                Some(d) if d.x != 0.0 || d.y != 0.0 => {
                    let l = d.x.hypot(d.y);
                    (d.x / l, d.y / l)
                }
                _ => (s * m.rotation.cos(), m.rotation.sin()),
            };
            let (vx, vy) = (-s * uy, s * ux);
            let p = m.insertion_point;
            Some((
                Pt::new(p.x + du * ux + dv * vx, p.y + du * uy + dv * vy),
                m.value.clone(),
            ))
        }
        _ => None,
    }
}

/// How far the middle of a line of text sits above its alignment point.
fn vertical_offset(v: TextVerticalAlignment, h: f64) -> f64 {
    match v {
        TextVerticalAlignment::Baseline | TextVerticalAlignment::Bottom => h / 2.0,
        TextVerticalAlignment::Middle => 0.0,
        TextVerticalAlignment::Top => -h / 2.0,
    }
}

/// Handles of the entities of `kinds` on `layer` (case-insensitive), in
/// drawing order. Uses the zero-copy reader, so it is cheap on big drawings.
pub fn handles_on_layer(host: &dyn HostApi, layer: &str, kinds: &[ReaderEntityKind]) -> Vec<Handle> {
    let reader = host.document_reader();
    let mut out = Vec::new();
    reader.for_each_entity(&mut |e| {
        if (kinds.is_empty() || kinds.contains(&e.kind)) && e.layer_name.eq_ignore_ascii_case(layer) {
            out.push(e.handle);
        }
    });
    out
}

pub fn fetch(host: &dyn HostApi, handles: &[Handle]) -> Vec<(Handle, EntityType)> {
    if handles.is_empty() {
        return Vec::new();
    }
    // Large drawings: ask in chunks so a single message stays small.
    let mut out = Vec::with_capacity(handles.len());
    for chunk in handles.chunks(4096) {
        match host.entities_batch(chunk) {
            Ok(list) => out.extend(chunk.iter().copied().zip(list).filter_map(|(h, e)| e.map(|e| (h, e)))),
            // Hosts without batch reads: read the document directly.
            Err(_) => out.extend(
                chunk
                    .iter()
                    .filter_map(|h| host.document().get_entity(*h).cloned().map(|e| (*h, e))),
            ),
        }
    }
    keep_model_space(host, out)
}

/// Drop entities that are not in model space: the geometry inside block
/// definitions (in block units) and paper-space layouts. The document reader
/// lists every entity, so a layer scan finds those too.
///
/// Every entity is compared with the drawing's model-space block, even when
/// they all share one owner: a drawing whose only parcel sits in a layout,
/// or whose parcels all sit inside one block, must not be edited either.
fn keep_model_space(host: &dyn HostApi, list: Vec<(Handle, EntityType)>) -> Vec<(Handle, EntityType)> {
    if list.is_empty() {
        return list;
    }
    let ms = host.document().header.model_space_block_handle;
    if ms.is_null() {
        return list;
    }
    list.into_iter()
        .filter(|(_, e)| {
            let o = e.common().owner_handle;
            o == ms || o.is_null()
        })
        .collect()
}

/// The handles among `handles` whose entities are in model space.
pub fn in_model_space(host: &dyn HostApi, handles: &[Handle]) -> Vec<Handle> {
    fetch(host, handles).into_iter().map(|(h, _)| h).collect()
}

/// The parcels to work on: the selected polylines when something is
/// selected, otherwise every polyline on the parcel layer.
pub fn parcels(host: &dyn HostApi, layers: &LayerStandard) -> (Vec<Parcel>, bool) {
    let sel = host.selection();
    let from_selection = !sel.is_empty();
    let handles = if from_selection {
        sel
    } else {
        handles_on_layer(host, layers.name(LayerRole::Parcel), &[ReaderEntityKind::Polyline])
    };
    let list = fetch(host, &handles)
        .into_iter()
        .filter_map(|(handle, entity)| ring_of(&entity).map(|ring| Parcel { handle, entity, ring }))
        .collect();
    (list, from_selection)
}

/// Every TEXT/MTEXT on the NIB layer.
pub fn nib_labels(host: &dyn HostApi, layers: &LayerStandard) -> Vec<Label> {
    let handles = handles_on_layer(
        host,
        layers.name(LayerRole::Nib),
        &[ReaderEntityKind::Text, ReaderEntityKind::Other],
    );
    fetch(host, &handles)
        .into_iter()
        .filter_map(|(handle, e)| text_of(&e).map(|(at, text)| Label { handle, at, text }))
        .collect()
}

/// Create every layer of the standard that is missing. Returns how many
/// were added.
pub fn ensure_layers(host: &mut dyn HostApi, layers: &LayerStandard) -> usize {
    layers.layers.iter().filter(|def| add_layer(host, def)).count()
}

/// Create one layer of the standard if it is missing.
pub fn ensure_layer(host: &mut dyn HostApi, layers: &LayerStandard, role: LayerRole) {
    add_layer(host, layers.get(role));
}

/// Add one layer; true when it was added now. The host refuses a layer
/// whose linetype the drawing does not have (it would point at no
/// linetype). Such a layer is made with Continuous instead, and the user is
/// told which one.
fn add_layer(host: &mut dyn HostApi, def: &bpn_core::layers::LayerDef) -> bool {
    let config = |linetype: Option<String>| LayerConfig {
        name: def.name.clone(),
        color: Some(Color::from_index(def.color as i16)),
        linetype,
        plottable: Some(def.plottable),
        description: Some(def.description.clone()),
        ..Default::default()
    };
    if host.add_layer(config(Some(def.linetype.clone()))).is_some() {
        return true;
    }
    if def.linetype.eq_ignore_ascii_case("continuous") {
        return false; // there already, as a rule
    }
    // Refused, or there already: without the linetype only a missing layer
    // is added, so an existing one is left alone.
    if host.add_layer(config(None)).is_some() {
        host.push_info(&format!(
            "Layer {} was made with linetype Continuous: this drawing has no linetype {} (load it with LINETYPE, then set it with LAYER).",
            def.name, def.linetype
        ));
        return true;
    }
    false
}

// ── Builders ────────────────────────────────────────────────────────────

pub fn on_layer(mut e: EntityType, layer: &str) -> EntityType {
    let c = e.common_mut();
    c.layer = layer.to_string();
    c.color = Color::ByLayer;
    e
}

/// Middle-centre text.
pub fn text_mc(layer: &str, at: Pt, rotation: f64, height: f64, value: &str) -> EntityType {
    let pos = Vector3::new(at.x, at.y, 0.0);
    let mut t = Text::with_value(value, pos).with_height(height).with_rotation(rotation);
    t.horizontal_alignment = TextHorizontalAlignment::Center;
    t.vertical_alignment = TextVerticalAlignment::Middle;
    t.alignment_point = Some(pos);
    on_layer(EntityType::Text(t), layer)
}

/// Middle-left text.
pub fn text_ml(layer: &str, at: Pt, height: f64, value: &str) -> EntityType {
    let pos = Vector3::new(at.x, at.y, 0.0);
    let mut t = Text::with_value(value, pos).with_height(height);
    t.horizontal_alignment = TextHorizontalAlignment::Left;
    t.vertical_alignment = TextVerticalAlignment::Middle;
    t.alignment_point = Some(pos);
    on_layer(EntityType::Text(t), layer)
}

/// Plain left-baseline text.
pub fn text_left(layer: &str, at: Pt, height: f64, value: &str) -> EntityType {
    let t = Text::with_value(value, Vector3::new(at.x, at.y, 0.0)).with_height(height);
    on_layer(EntityType::Text(t), layer)
}

pub fn point(layer: &str, p: Pt, z: f64) -> EntityType {
    on_layer(EntityType::Point(Point::from_coords(p.x, p.y, z)), layer)
}

pub fn line(layer: &str, a: Pt, b: Pt) -> EntityType {
    on_layer(EntityType::Line(Line::from_coords(a.x, a.y, 0.0, b.x, b.y, 0.0)), layer)
}

/// A raster image of `file` whose pixel (0, 0) corner is at `corner`, with
/// one pixel's `u` (along a row) and `v` (up a column) vectors. The host
/// reads the file for its pixel size.
pub fn raster_image(layer: &str, file: &str, corner: Pt, u: Pt, v: Pt) -> EntityType {
    use ocs_plugin_api::host::acadrust::entities::{ImageDisplayFlags, RasterImage};
    let mut r = RasterImage::new(file, Vector3::new(corner.x, corner.y, 0.0), 1.0, 1.0);
    r.common.layer = layer.to_string();
    r.u_vector = Vector3::new(u.x, u.y, 0.0);
    r.v_vector = Vector3::new(v.x, v.y, 0.0);
    r.flags =
        ImageDisplayFlags::SHOW_IMAGE | ImageDisplayFlags::SHOW_NOT_ALIGNED | ImageDisplayFlags::USE_CLIPPING_BOUNDARY;
    EntityType::RasterImage(r)
}

pub fn circle(layer: &str, c: Pt, r: f64) -> EntityType {
    on_layer(EntityType::Circle(Circle::from_coords(c.x, c.y, 0.0, r)), layer)
}

pub fn polyline(layer: &str, pts: &[Pt], closed: bool) -> EntityType {
    let mut p = LwPolyline::from_points(pts.iter().map(|p| Vector2::new(p.x, p.y)).collect());
    p.is_closed = closed;
    on_layer(EntityType::LwPolyline(p), layer)
}

/// Remove the vertices not in `keep` and set the closed flag, keeping
/// everything else about the polyline (handle, layer, widths). The bulges in
/// `keep` are as [`ring_of`] reads them, in drawing coordinates.
pub fn rebuild_polyline(e: &EntityType, keep: &[(usize, f64)], closed: bool) -> Option<EntityType> {
    match e {
        EntityType::LwPolyline(p) => {
            let sign = if ocs_mirrored(p.normal)? { -1.0 } else { 1.0 };
            let mut q = p.clone();
            q.vertices = keep
                .iter()
                .map(|&(i, bulge)| {
                    let mut v = p.vertices[i];
                    v.bulge = sign * bulge;
                    v
                })
                .collect();
            q.is_closed = closed;
            Some(EntityType::LwPolyline(q))
        }
        EntityType::Polyline2D(p) => {
            let sign = if ocs_mirrored(p.normal)? { -1.0 } else { 1.0 };
            let mut q = p.clone();
            q.vertices = keep
                .iter()
                .map(|&(i, bulge)| {
                    let mut v = p.vertices[i].clone();
                    v.bulge = sign * bulge;
                    v
                })
                .collect();
            let bits = q.flags.bits();
            q.flags = ocs_plugin_api::host::acadrust::entities::PolylineFlags::from_bits(if closed {
                bits | 1
            } else {
                bits & !1
            });
            Some(EntityType::Polyline2D(q))
        }
        _ => None,
    }
}

/// Apply `f` to every XY coordinate an entity is placed by. Returns `None`
/// for entity kinds BPNREZONE does not move, and for entities tilted out of
/// the plan.
///
/// Circles and arcs keep meeting the polylines they were drawn against:
/// their radius grows or shrinks with the grid scale at their centre (a
/// point on one zone's central meridian moved to the next zone is about
/// 1.4 mm in a metre larger). Text heights and block scales are annotation
/// sizes and stay as they are.
pub fn map_points(e: &EntityType, f: &dyn Fn(Pt) -> Pt) -> Option<EntityType> {
    // `f` works in drawing coordinates; entities with a -Z extrusion keep
    // most of their points in mirrored object coordinates (OCS).
    let g = |m: bool, p: Pt| mirror_x(m, f(mirror_x(m, p)));
    let wcs = |v: Vector3| {
        let p = f(Pt::new(v.x, v.y));
        Vector3::new(p.x, p.y, v.z)
    };
    let ocs = |m: bool, v: Vector3| {
        let p = g(m, Pt::new(v.x, v.y));
        Vector3::new(p.x, p.y, v.z)
    };
    // Re-aim an angle (in the same coordinates as `at`): map a 1 m step
    // along it and measure the result.
    let rot = |m: bool, at: Vector3, angle: f64| {
        let a = Pt::new(at.x, at.y);
        let b = Pt::new(at.x + angle.cos(), at.y + angle.sin());
        let (fa, fb) = (g(m, a), g(m, b));
        (fb.y - fa.y).atan2(fb.x - fa.x)
    };
    // How much a length grows at `at`: a metre across it, mapped.
    let scale = |m: bool, at: Vector3| {
        let (a, b) = (Pt::new(at.x - 0.5, at.y), Pt::new(at.x + 0.5, at.y));
        let k = g(m, a).dist(g(m, b));
        if k.is_finite() && k > 0.0 {
            k
        } else {
            1.0
        }
    };
    let mut out = e.clone();
    match &mut out {
        EntityType::Point(p) => p.location = wcs(p.location),
        EntityType::Line(l) => {
            l.start = wcs(l.start);
            l.end = wcs(l.end);
        }
        EntityType::Circle(c) => {
            let m = ocs_mirrored(c.normal)?;
            c.radius *= scale(m, c.center);
            c.center = ocs(m, c.center);
        }
        EntityType::Arc(a) => {
            let m = ocs_mirrored(a.normal)?;
            let c = a.center;
            let s = rot(m, c, a.start_angle);
            let en = rot(m, c, a.end_angle);
            a.radius *= scale(m, c);
            a.center = ocs(m, c);
            a.start_angle = s;
            a.end_angle = en;
        }
        EntityType::LwPolyline(p) => {
            let m = ocs_mirrored(p.normal)?;
            for v in &mut p.vertices {
                let q = g(m, Pt::new(v.location.x, v.location.y));
                v.location = Vector2::new(q.x, q.y);
            }
        }
        EntityType::Polyline2D(p) => {
            let m = ocs_mirrored(p.normal)?;
            for v in &mut p.vertices {
                v.location = ocs(m, v.location);
            }
        }
        EntityType::Text(t) => {
            let m = ocs_mirrored(t.normal)?;
            t.rotation = rot(m, t.insertion_point, t.rotation);
            t.insertion_point = ocs(m, t.insertion_point);
            t.alignment_point = t.alignment_point.map(|v| ocs(m, v));
        }
        EntityType::MText(mt) => {
            // The insertion point is in drawing coordinates, the rotation in
            // the text's own.
            let m = ocs_mirrored(mt.normal)?;
            let ins = mt.insertion_point;
            let at = mirror_x(m, Pt::new(ins.x, ins.y));
            let r = match mt.dwg_x_direction {
                // A saved direction is in drawing coordinates.
                Some(d) if d.x != 0.0 || d.y != 0.0 => {
                    mirror_x(m, Pt::new(d.x, d.y)).y.atan2(mirror_x(m, Pt::new(d.x, d.y)).x)
                }
                _ => mt.rotation,
            };
            mt.rotation = rot(m, Vector3::new(at.x, at.y, ins.z), r);
            mt.insertion_point = wcs(ins);
            // The renderer prefers this saved direction over `rotation`.
            mt.dwg_x_direction = None;
        }
        // A block reference moves by its insertion point and turns with the
        // grid; its definition is in block units and stays as it is.
        EntityType::Insert(i) => {
            let m = ocs_mirrored(i.normal)?;
            i.rotation = rot(m, i.insert_point, i.rotation);
            i.insert_point = ocs(m, i.insert_point);
            for a in &mut i.attributes {
                let am = ocs_mirrored(a.normal).unwrap_or(m);
                a.rotation = rot(am, a.insertion_point, a.rotation);
                a.insertion_point = ocs(am, a.insertion_point);
                a.alignment_point = ocs(am, a.alignment_point);
            }
        }
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod text_position_tests {
    use super::*;
    use ocs_plugin_api::host::acadrust::entities::{AttachmentPoint, MText};

    fn left(value: &str, at: (f64, f64), h: f64, rot: f64) -> EntityType {
        let mut t = Text::with_value(value, Vector3::new(at.0, at.1, 0.0)).with_height(h);
        t.rotation = rot;
        EntityType::Text(t)
    }

    #[test]
    fn left_text_is_located_at_its_middle() {
        // 15 characters, height 1: about 9 m long, middle 4.5 m along.
        let (p, _) = text_of(&left("317101000100001", (100.0, 200.0), 1.0, 0.0)).unwrap();
        assert!((p.x - 104.5).abs() < 1e-9 && (p.y - 200.5).abs() < 1e-9, "{p:?}");
        // Turned 90°: the text runs north.
        let (p, _) = text_of(&left("12", (0.0, 0.0), 2.0, std::f64::consts::FRAC_PI_2)).unwrap();
        assert!((p.x + 1.0).abs() < 1e-9 && (p.y - 1.2).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn centred_and_aligned_text() {
        let mut t = Text::with_value("ABCD", Vector3::new(0.0, 0.0, 0.0)).with_height(1.0);
        t.horizontal_alignment = TextHorizontalAlignment::Center;
        t.vertical_alignment = TextVerticalAlignment::Middle;
        t.alignment_point = Some(Vector3::new(50.0, 60.0, 0.0));
        let (p, _) = text_of(&EntityType::Text(t.clone())).unwrap();
        assert_eq!(p, Pt::new(50.0, 60.0));
        t.horizontal_alignment = TextHorizontalAlignment::Aligned;
        t.alignment_point = Some(Vector3::new(10.0, 0.0, 0.0));
        let (p, _) = text_of(&EntityType::Text(t)).unwrap();
        assert!((p.x - 5.0).abs() < 1e-9 && (p.y - 0.5).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn mtext_follows_its_attachment_point() {
        let mut m = MText::new();
        m.value = "\\L317101000100020\\l".into();
        m.height = 1.0;
        m.insertion_point = Vector3::new(0.0, 0.0, 0.0);
        m.attachment_point = AttachmentPoint::TopLeft;
        let (p, text) = text_of(&EntityType::MText(Box::new(m.clone()))).unwrap();
        assert!((p.x - 4.5).abs() < 1e-9 && (p.y + 0.5).abs() < 1e-9, "{p:?}");
        assert_eq!(bpn_core::nib::normalize(&text), "317101000100020");
        m.attachment_point = AttachmentPoint::MiddleCenter;
        let (p, _) = text_of(&EntityType::MText(Box::new(m))).unwrap();
        assert_eq!(p, Pt::new(0.0, 0.0));
    }
}

#[cfg(test)]
mod extrusion_tests {
    use super::*;
    use ocs_plugin_api::host::acadrust::entities::Arc;

    const DOWN: Vector3 = Vector3 {
        x: 0.0,
        y: 0.0,
        z: -1.0,
    };

    /// A polyline drawn with a -Z extrusion: OCS x runs west, so its object
    /// coordinates are the plan's with x negated, and its arcs turn the
    /// other way.
    fn mirrored_square() -> EntityType {
        let mut p = LwPolyline::from_points(vec![
            Vector2::new(-236_000.0, 817_000.0),
            Vector2::new(-236_010.0, 817_000.0),
            Vector2::new(-236_010.0, 817_010.0),
            Vector2::new(-236_000.0, 817_010.0),
        ]);
        p.is_closed = true;
        p.normal = DOWN;
        p.vertices[0].bulge = 0.5;
        EntityType::LwPolyline(p)
    }

    #[test]
    fn a_mirrored_polyline_is_read_on_the_plan() {
        let r = ring_of(&mirrored_square()).unwrap();
        assert_eq!(r.vertices[0].p, Pt::new(236_000.0, 817_000.0));
        assert_eq!(r.vertices[1].p, Pt::new(236_010.0, 817_000.0));
        assert_eq!(r.vertices[0].bulge, -0.5);
        // Tilted out of the plan: not a parcel.
        let EntityType::LwPolyline(mut p) = mirrored_square() else {
            unreachable!()
        };
        p.normal = Vector3::new(0.0, 0.6, 0.8);
        assert!(ring_of(&EntityType::LwPolyline(p)).is_none());
        // Cleaning writes bulges back in the polyline's own coordinates.
        let e = rebuild_polyline(&mirrored_square(), &[(0, -0.5), (1, 0.0), (2, 0.0)], true).unwrap();
        let EntityType::LwPolyline(q) = &e else { unreachable!() };
        assert_eq!(q.vertices[0].bulge, 0.5);
        assert_eq!(ring_of(&e).unwrap().vertices[0].bulge, -0.5);
    }

    #[test]
    fn moving_a_mirrored_polyline_moves_it_on_the_plan() {
        let shift = |p: Pt| Pt::new(p.x + 100.0, p.y + 50.0);
        let moved = map_points(&mirrored_square(), &shift).unwrap();
        let before = ring_of(&mirrored_square()).unwrap();
        let after = ring_of(&moved).unwrap();
        for (a, b) in before.vertices.iter().zip(&after.vertices) {
            assert_eq!(shift(a.p), b.p);
            assert_eq!(a.bulge, b.bulge);
        }
        let EntityType::LwPolyline(q) = &moved else {
            unreachable!()
        };
        assert_eq!(q.vertices[0].location, Vector2::new(-236_100.0, 817_050.0));
    }

    #[test]
    fn circles_and_arcs_follow_the_scale_and_the_extrusion() {
        // A 0.1 % larger grid about the origin.
        let grow = |p: Pt| Pt::new(p.x * 1.001, p.y * 1.001);
        let c = EntityType::Circle(Circle::from_coords(1000.0, 2000.0, 0.0, 30.0));
        let EntityType::Circle(m) = map_points(&c, &grow).unwrap() else {
            unreachable!()
        };
        assert!((m.radius - 30.03).abs() < 1e-9, "{}", m.radius);
        assert!((m.center.x - 1001.0).abs() < 1e-9 && (m.center.y - 2002.0).abs() < 1e-9);

        // A mirrored arc: centre at plan (10, 0), from plan angle 180° (its
        // own 0°) to plan angle 90° (its own 90°).
        let mut a = Arc::new();
        a.center = Vector3::new(-10.0, 0.0, 0.0);
        a.radius = 5.0;
        a.start_angle = 0.0;
        a.end_angle = std::f64::consts::FRAC_PI_2;
        a.normal = DOWN;
        let shift = |p: Pt| Pt::new(p.x + 5.0, p.y);
        let EntityType::Arc(m) = map_points(&EntityType::Arc(a.clone()), &shift).unwrap() else {
            unreachable!()
        };
        assert!(
            (m.center.x - -15.0).abs() < 1e-9 && m.center.y.abs() < 1e-9,
            "{:?}",
            m.center
        );
        assert!(m.start_angle.abs() < 1e-9, "{}", m.start_angle);
        assert!(
            (m.end_angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
            "{}",
            m.end_angle
        );
        assert!((m.radius - 5.0).abs() < 1e-9);
        // Tilted: left alone and reported by the caller.
        a.normal = Vector3::new(1.0, 0.0, 0.0);
        assert!(map_points(&EntityType::Arc(a), &shift).is_none());
    }

    #[test]
    fn mirrored_text_is_found_on_the_plan() {
        let mut t = Text::with_value("12", Vector3::new(-100.0, 200.0, 0.0)).with_height(1.0);
        t.horizontal_alignment = TextHorizontalAlignment::Middle;
        t.alignment_point = Some(Vector3::new(-100.0, 200.0, 0.0));
        t.normal = DOWN;
        let (p, _) = text_of(&EntityType::Text(t.clone())).unwrap();
        assert_eq!(p, Pt::new(100.0, 200.0));
        let shift = |p: Pt| Pt::new(p.x + 1.0, p.y);
        let moved = map_points(&EntityType::Text(t), &shift).unwrap();
        let (p, _) = text_of(&moved).unwrap();
        assert!((p.x - 101.0).abs() < 1e-9 && (p.y - 200.0).abs() < 1e-9, "{p:?}");
    }
}
