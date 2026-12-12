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

/// The boundary of a 2D polyline, or `None` for anything else.
pub fn ring_of(e: &EntityType) -> Option<Ring> {
    match e {
        EntityType::LwPolyline(p) => Some(Ring {
            vertices: p
                .vertices
                .iter()
                .map(|v| Vertex {
                    p: Pt::new(v.location.x, v.location.y),
                    bulge: v.bulge,
                })
                .collect(),
            closed: p.is_closed,
        }),
        EntityType::Polyline2D(p) => Some(Ring {
            vertices: p
                .vertices
                .iter()
                .map(|v| Vertex {
                    p: Pt::new(v.location.x, v.location.y),
                    bulge: v.bulge,
                })
                .collect(),
            closed: p.flags.is_closed(),
        }),
        _ => None,
    }
}

/// Text of a TEXT or MTEXT entity, with the point a reader would call its
/// position (alignment point for aligned TEXT).
pub fn text_of(e: &EntityType) -> Option<(Pt, String)> {
    match e {
        EntityType::Text(t) => {
            let p = match (t.horizontal_alignment, t.vertical_alignment, t.alignment_point) {
                (TextHorizontalAlignment::Left, TextVerticalAlignment::Baseline, _) | (_, _, None) => t.insertion_point,
                (_, _, Some(a)) => a,
            };
            Some((Pt::new(p.x, p.y), t.value.clone()))
        }
        EntityType::MText(m) => Some((Pt::new(m.insertion_point.x, m.insertion_point.y), m.value.clone())),
        _ => None,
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
    out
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
    layers
        .layers
        .iter()
        .filter(|def| {
            host.add_layer(LayerConfig {
                name: def.name.clone(),
                color: Some(Color::from_index(def.color as i16)),
                linetype: Some(def.linetype.clone()),
                plottable: Some(def.plottable),
                description: Some(def.description.clone()),
                ..Default::default()
            })
            .is_some()
        })
        .count()
}

/// Create one layer of the standard if it is missing.
pub fn ensure_layer(host: &mut dyn HostApi, layers: &LayerStandard, role: LayerRole) {
    let def = layers.get(role);
    let _ = host.add_layer(LayerConfig {
        name: def.name.clone(),
        color: Some(Color::from_index(def.color as i16)),
        linetype: Some(def.linetype.clone()),
        plottable: Some(def.plottable),
        description: Some(def.description.clone()),
        ..Default::default()
    });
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

pub fn circle(layer: &str, c: Pt, r: f64) -> EntityType {
    on_layer(EntityType::Circle(Circle::from_coords(c.x, c.y, 0.0, r)), layer)
}

pub fn polyline(layer: &str, pts: &[Pt], closed: bool) -> EntityType {
    let mut p = LwPolyline::from_points(pts.iter().map(|p| Vector2::new(p.x, p.y)).collect());
    p.is_closed = closed;
    on_layer(EntityType::LwPolyline(p), layer)
}

/// Remove the vertices not in `keep` and set the closed flag, keeping
/// everything else about the polyline (handle, layer, widths, bulges).
pub fn rebuild_polyline(e: &EntityType, keep: &[usize], closed: bool) -> Option<EntityType> {
    match e {
        EntityType::LwPolyline(p) => {
            let mut q = p.clone();
            q.vertices = keep.iter().map(|&i| p.vertices[i]).collect();
            q.is_closed = closed;
            Some(EntityType::LwPolyline(q))
        }
        EntityType::Polyline2D(p) => {
            let mut q = p.clone();
            q.vertices = keep.iter().map(|&i| p.vertices[i].clone()).collect();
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
/// for entity kinds BPNREZONE does not move.
pub fn map_points(e: &EntityType, f: &dyn Fn(Pt) -> Pt) -> Option<EntityType> {
    let v3 = |v: Vector3| {
        let p = f(Pt::new(v.x, v.y));
        Vector3::new(p.x, p.y, v.z)
    };
    // Re-aim an angle: map a 1 m step along it and measure the result.
    let rot = |at: Vector3, angle: f64| {
        let a = Pt::new(at.x, at.y);
        let b = Pt::new(at.x + angle.cos(), at.y + angle.sin());
        let (fa, fb) = (f(a), f(b));
        (fb.y - fa.y).atan2(fb.x - fa.x)
    };
    let mut out = e.clone();
    match &mut out {
        EntityType::Point(p) => p.location = v3(p.location),
        EntityType::Line(l) => {
            l.start = v3(l.start);
            l.end = v3(l.end);
        }
        EntityType::Circle(c) => c.center = v3(c.center),
        EntityType::Arc(a) => {
            let c = a.center;
            let s = rot(c, a.start_angle);
            let en = rot(c, a.end_angle);
            a.center = v3(c);
            a.start_angle = s;
            a.end_angle = en;
        }
        EntityType::LwPolyline(p) => {
            for v in &mut p.vertices {
                let q = f(Pt::new(v.location.x, v.location.y));
                v.location = Vector2::new(q.x, q.y);
            }
        }
        EntityType::Polyline2D(p) => {
            for v in &mut p.vertices {
                v.location = v3(v.location);
            }
        }
        EntityType::Text(t) => {
            t.rotation = rot(t.insertion_point, t.rotation);
            t.insertion_point = v3(t.insertion_point);
            t.alignment_point = t.alignment_point.map(v3);
        }
        EntityType::MText(m) => {
            m.rotation = rot(m.insertion_point, m.rotation);
            m.insertion_point = v3(m.insertion_point);
        }
        _ => return None,
    }
    Some(out)
}
