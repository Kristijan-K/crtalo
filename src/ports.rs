//! Named connection points on any element, and the binding helpers shared by the editor,
//! components and (later) the script API (`docs/next/shape-packs.md` §4.2).
use crate::components::{self, End};
use crate::geometry;
use crate::scene::{Anchor, Document, Element};

/// Virtual default anchor ports synthesized for shapes that have no explicit `e.ports`:
/// 8 snap points (4 cardinals + 4 corners) for rectangular shapes, 4 cardinals for others.
pub fn default_ports(e: &Element) -> Vec<(String, [f32; 2])> {
    if !crate::scene::supports_ports(&e.kind) && !matches!(e.kind.as_str(), "lane" | "table" | "code" | "markdown") {
        return Vec::new();
    }
    if e.kind == "triangle" {
        return vec![
            ("top".into(), [0.5, 0.0]),
            ("right".into(), [0.75, 0.5]),
            ("bottom".into(), [0.5, 1.0]),
            ("left".into(), [0.25, 0.5]),
        ];
    }
    if matches!(e.kind.as_str(), "ellipse" | "diamond" | "database" | "shape") {
        return vec![
            ("top".into(), [0.5, 0.0]),
            ("right".into(), [1.0, 0.5]),
            ("bottom".into(), [0.5, 1.0]),
            ("left".into(), [0.0, 0.5]),
        ];
    }
    vec![
        ("top".into(), [0.5, 0.0]),
        ("right".into(), [1.0, 0.5]),
        ("bottom".into(), [0.5, 1.0]),
        ("left".into(), [0.0, 0.5]),
        ("top_left".into(), [0.0, 0.0]),
        ("top_right".into(), [1.0, 0.0]),
        ("bottom_right".into(), [1.0, 1.0]),
        ("bottom_left".into(), [0.0, 1.0]),
    ]
}

/// Explicit ports if the element defines any, otherwise its virtual default snap ports.
pub fn effective_ports(doc: &Document, e: &Element) -> Vec<(String, [f32; 2])> {
    let explicit = ports_of(doc, e);
    if !explicit.is_empty() {
        explicit
    } else {
        default_ports(e)
    }
}

/// Nearest explicit OR virtual default port to `point` within `radius` world units.
pub fn nearest_effective(
    doc: &Document,
    point: [f32; 2],
    radius: f32,
    exclude: Option<&str>,
) -> Option<(PortHit, bool)> {
    if radius <= 0.0 {
        return None;
    }
    let mut best: Option<(PortHit, bool)> = None;
    for e in &doc.elements {
        if e.hidden || e.kind == "scene" || exclude.is_some_and(|id| id == e.id) {
            continue;
        }
        let explicit = ports_of(doc, e);
        let is_explicit = !explicit.is_empty();
        let ports = if is_explicit {
            explicit
        } else {
            default_ports(e)
        };
        for (name, at) in ports {
            let world = world_port(e, at);
            let distance = (world[0] - point[0]).hypot(world[1] - point[1]);
            if distance > radius {
                continue;
            }
            if best.as_ref().is_none_or(|(b, _)| distance < b.distance) {
                best = Some((
                    PortHit {
                        target: e.id.clone(),
                        name,
                        at,
                        point: world,
                        distance,
                    },
                    is_explicit,
                ));
            }
        }
    }
    best
}

/// Projects `point` onto the nearest point on `e`'s boundary as a fractional `[fx, fy]` anchor
/// in `[0..1]`, along with its world position.
pub fn project_perimeter_anchor(e: &Element, point: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let c = geometry::centre(e);
    let local = if e.rotation == 0.0 {
        point
    } else {
        geometry::rotate(point, c, -e.rotation)
    };
    let w = e.w.max(1.0);
    let h = e.h.max(1.0);
    let (fx, fy) = match e.kind.as_str() {
        "ellipse" => {
            let dx = (local[0] - c[0]) / (w * 0.5);
            let dy = (local[1] - c[1]) / (h * 0.5);
            let len = dx.hypot(dy);
            if len < 1e-4 {
                (0.5, 0.0)
            } else {
                (0.5 + 0.5 * dx / len, 0.5 + 0.5 * dy / len)
            }
        }
        "diamond" => {
            let dx = (local[0] - c[0]) / (w * 0.5);
            let dy = (local[1] - c[1]) / (h * 0.5);
            let norm = dx.abs() + dy.abs();
            if norm < 1e-4 {
                (0.5, 0.0)
            } else {
                (0.5 + 0.5 * dx / norm, 0.5 + 0.5 * dy / norm)
            }
        }
        "triangle" => {
            let q = [(local[0] - e.x) / w, (local[1] - e.y) / h];
            let edges = [
                ([0.5_f32, 0.0], [1.0, 1.0]),
                ([1.0, 1.0], [0.0, 1.0]),
                ([0.0, 1.0], [0.5, 0.0]),
            ];
            let mut best = (0.5, 0.0);
            let mut best_d2 = f32::INFINITY;
            for (a, b) in edges {
                let abx = b[0] - a[0];
                let aby = b[1] - a[1];
                let len2 = abx * abx + aby * aby;
                let t = (((q[0] - a[0]) * abx + (q[1] - a[1]) * aby) / len2).clamp(0.0, 1.0);
                let px = a[0] + t * abx;
                let py = a[1] + t * aby;
                let d2 = (q[0] - px).powi(2) + (q[1] - py).powi(2);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best = (px, py);
                }
            }
            best
        }
        _ => {
            let rx = ((local[0] - e.x) / w).clamp(0.0, 1.0);
            let ry = ((local[1] - e.y) / h).clamp(0.0, 1.0);
            let d_left = rx;
            let d_right = 1.0 - rx;
            let d_top = ry;
            let d_bot = 1.0 - ry;
            let m = d_left.min(d_right).min(d_top).min(d_bot);
            if (m - d_left).abs() < 1e-5 {
                (0.0, ry)
            } else if (m - d_right).abs() < 1e-5 {
                (1.0, ry)
            } else if (m - d_top).abs() < 1e-5 {
                (rx, 0.0)
            } else {
                (rx, 1.0)
            }
        }
    };
    let frac = [fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0)];
    let world = world_port(e, frac);
    (frac, world)
}

/// Visible bindable elements (with explicit or default ports) whose box is near `point`.
pub fn elements_near_effective(doc: &Document, point: [f32; 2], radius: f32) -> Vec<&Element> {
    doc.elements
        .iter()
        .filter(|e| {
            !e.hidden
                && !effective_ports(doc, e).is_empty()
                && point[0] >= e.x - radius
                && point[0] <= e.x + e.w + radius
                && point[1] >= e.y - radius
                && point[1] <= e.y + e.h + radius
        })
        .collect()
}

/// The named points an element exposes: its own saved ports, or its component master's points
/// when it is an instance part. Names are matched case-insensitively, as component ports are.
pub fn ports_of(doc: &Document, e: &Element) -> Vec<(String, [f32; 2])> {
    if !e.ports.is_empty() {
        return e
            .ports
            .iter()
            .map(|port| (port.name.clone(), port.at))
            .collect();
    }
    let Some(link) = &e.component else {
        return Vec::new();
    };
    let Some(master) = components::master(doc, &link.master_id) else {
        return Vec::new();
    };
    master
        .ports
        .iter()
        .filter(|port| port.template_id == link.template_id)
        .map(|port| (port.name.clone(), port.at))
        .collect()
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Binds one connector end to a named connection point of `target`. With no name, the end
/// binds to the target's edge nearest its other end (an ordinary element binding).
pub fn bind(
    document: &mut Document,
    connector_id: &str,
    end: End,
    target_id: &str,
    name: Option<&str>,
) -> Result<(), String> {
    if connector_id == target_id {
        return Err("A connector cannot bind to itself".into());
    }
    let target = document
        .elements
        .iter()
        .find(|e| e.id == target_id)
        .ok_or_else(|| format!("No element called {target_id}"))?
        .clone();
    let (anchor, port_name) = match name {
        Some(name) => {
            let ports = ports_of(document, &target);
            let found = ports
                .iter()
                .find(|(port, _)| same_name(port, name))
                .ok_or_else(|| {
                    if ports.is_empty() {
                        format!("{target_id} has no named connection points")
                    } else {
                        format!(
                            "{target_id} has no connection point {name}. Its points are: {}",
                            ports
                                .iter()
                                .map(|(port, _)| port.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                })?;
            (Some(Anchor::At(found.1)), Some(found.0.clone()))
        }
        None => (None, None),
    };
    let connector = document
        .elements
        .iter_mut()
        .find(|e| e.id == connector_id)
        .ok_or_else(|| format!("No element called {connector_id}"))?;
    let bindings = connector.bindings.get_or_insert_with(Default::default);
    match end {
        End::Start => {
            bindings.start_id = Some(target_id.to_owned());
            bindings.start_anchor = anchor;
            bindings.start_port = port_name;
        }
        End::End => {
            bindings.end_id = Some(target_id.to_owned());
            bindings.end_anchor = anchor;
            bindings.end_port = port_name;
        }
    }
    Ok(())
}

/// Re-syncs every connector end bound to a named port with the port's current fraction. A
/// binding whose port has disappeared keeps its saved place as a plain anchor and loses the name.
pub fn refresh(document: &mut Document) {
    // Resolve one binding at a time against the document as it is now.
    let ids: Vec<String> = document.elements.iter().map(|e| e.id.clone()).collect();
    for connector_id in ids {
        let ends = {
            let Some(connector) = document.elements.iter().find(|e| e.id == connector_id) else {
                continue;
            };
            let Some(b) = &connector.bindings else {
                continue;
            };
            [
                (End::Start, b.start_id.clone(), b.start_port.clone()),
                (End::End, b.end_id.clone(), b.end_port.clone()),
            ]
        };
        for (end, target, port_name) in ends {
            let (Some(target), Some(port_name)) = (target, port_name) else {
                continue;
            };
            let anchor = document
                .elements
                .iter()
                .find(|e| e.id == target)
                .and_then(|target_e| {
                    let ports = ports_of(document, target_e);
                    ports
                        .iter()
                        .find(|(name, _)| same_name(name, &port_name))
                        .map(|(name, at)| (name.clone(), Some(Anchor::At(*at))))
                });
            let Some(connector) = document.elements.iter_mut().find(|e| e.id == connector_id)
            else {
                continue;
            };
            let Some(b) = &mut connector.bindings else {
                continue;
            };
            match anchor {
                Some((name, at)) => match end {
                    End::Start => {
                        b.start_port = Some(name);
                        b.start_anchor = at;
                    }
                    End::End => {
                        b.end_port = Some(name);
                        b.end_anchor = at;
                    }
                },
                None => match end {
                    End::Start => b.start_port = None,
                    End::End => b.end_port = None,
                },
            }
        }
    }
}

/// A port found near a world point.
#[derive(Clone, Debug, PartialEq)]
pub struct PortHit {
    pub target: String,
    pub name: String,
    /// Fraction of the target box.
    pub at: [f32; 2],
    /// World point, with the target's rotation applied.
    pub point: [f32; 2],
    pub distance: f32,
}

fn world_port(e: &Element, at: [f32; 2]) -> [f32; 2] {
    geometry::anchor_point(e, Some(Anchor::At(at)), None)
        .unwrap_or([e.x + e.w * at[0], e.y + e.h * at[1]])
}

/// The nearest named port to `point` within `radius` world units, on any visible element except
/// `exclude` (the connector or the other end's target).
pub fn nearest(
    doc: &Document,
    point: [f32; 2],
    radius: f32,
    exclude: Option<&str>,
) -> Option<PortHit> {
    if radius <= 0.0 {
        return None;
    }
    let mut best: Option<PortHit> = None;
    for e in &doc.elements {
        if e.hidden || e.kind == "scene" || exclude.is_some_and(|id| id == e.id) {
            continue;
        }
        for (name, at) in ports_of(doc, e) {
            let world = world_port(e, at);
            let distance = (world[0] - point[0]).hypot(world[1] - point[1]);
            if distance > radius {
                continue;
            }
            if best.as_ref().is_none_or(|b| distance < b.distance) {
                best = Some(PortHit {
                    target: e.id.clone(),
                    name,
                    at,
                    point: world,
                    distance,
                });
            }
        }
    }
    best
}

/// The nearest named port on one specific element within `radius` world units.
pub fn nearest_on(
    doc: &Document,
    target_id: &str,
    point: [f32; 2],
    radius: f32,
) -> Option<PortHit> {
    if radius <= 0.0 {
        return None;
    }
    let e = doc
        .elements
        .iter()
        .find(|e| e.id == target_id && !e.hidden)?;
    let mut best: Option<PortHit> = None;
    for (name, at) in ports_of(doc, e) {
        let world = world_port(e, at);
        let distance = (world[0] - point[0]).hypot(world[1] - point[1]);
        if distance <= radius && best.as_ref().is_none_or(|b| distance < b.distance) {
            best = Some(PortHit {
                target: e.id.clone(),
                name,
                at,
                point: world,
                distance,
            });
        }
    }
    best
}

/// Visible elements with ports whose box is within `radius` world units of `point` (or holds it).
pub fn elements_near(doc: &Document, point: [f32; 2], radius: f32) -> Vec<&Element> {
    doc.elements
        .iter()
        .filter(|e| {
            !e.hidden
                && e.kind != "scene"
                && !ports_of(doc, e).is_empty()
                && box_distance(e, point) <= radius
        })
        .collect()
}

/// Distance from a world point to an element's stored box, in box-local coordinates with
/// rotation undone.
fn box_distance(e: &Element, point: [f32; 2]) -> f32 {
    let local = geometry::rotate(point, geometry::centre(e), -e.rotation);
    // Outside distances along each axis; zero when the point is inside that span.
    let dx = if local[0] < e.x {
        e.x - local[0]
    } else if local[0] > e.x + e.w {
        local[0] - (e.x + e.w)
    } else {
        0.0
    };
    let dy = if local[1] < e.y {
        e.y - local[1]
    } else if local[1] > e.y + e.h {
        local[1] - (e.y + e.h)
    } else {
        0.0
    };
    dx.hypot(dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{ComponentLink, ComponentMaster, ConnectionPort, End};
    use crate::scene::{Document, Element, Port};
    use std::collections::BTreeMap;

    fn boxed(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x + w / 2.0, y + h / 2.0);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e
    }

    fn arrow() -> Element {
        let mut a = Element::new("arrow", 0.0, 0.0);
        a.id = "arr".into();
        a.x = 0.0;
        a.y = 0.0;
        a.w = 100.0;
        a.h = 0.0;
        a.points = vec![[0.0, 0.0], [100.0, 0.0]];
        a
    }

    #[test]
    fn bind_sets_port_and_anchor_and_refresh_follows_port_changes() {
        let mut target = boxed("box", 100.0, 100.0, 100.0, 100.0);
        target.ports = vec![
            Port {
                name: "e".into(),
                at: [1.0, 0.5],
            },
            Port {
                name: "n".into(),
                at: [0.5, 0.0],
            },
        ];
        let mut doc = Document {
            elements: vec![target, arrow()],
            ..Document::default()
        };
        bind(&mut doc, "arr", End::End, "box", Some("e")).unwrap();
        let b = doc.elements[1].bindings.as_ref().unwrap();
        assert_eq!(b.end_id.as_deref(), Some("box"));
        assert_eq!(b.end_port.as_deref(), Some("e"));
        assert_eq!(b.end_anchor, Some(Anchor::At([1.0, 0.5])));
        doc.validate().unwrap();

        // Moving the port and refreshing re-syncs the anchor.
        doc.elements[0].ports[0].at = [1.0, 0.25];
        refresh(&mut doc);
        assert_eq!(
            doc.elements[1].bindings.as_ref().unwrap().end_anchor,
            Some(Anchor::At([1.0, 0.25]))
        );
        // Removing it clears the name and keeps the last place as a plain anchor.
        doc.elements[0].ports.retain(|p| p.name != "e");
        refresh(&mut doc);
        let b = doc.elements[1].bindings.as_ref().unwrap();
        assert!(b.end_port.is_none());
        assert_eq!(b.end_anchor, Some(Anchor::At([1.0, 0.25])));
        doc.validate().unwrap();

        assert!(bind(&mut doc, "arr", End::End, "box", Some("nope")).is_err());
        bind(&mut doc, "arr", End::End, "box", None).unwrap();
        let b = doc.elements[1].bindings.as_ref().unwrap();
        assert!(b.end_port.is_none());
        assert!(b.end_anchor.is_none());
        assert!(bind(&mut doc, "arr", End::End, "arr", Some("e")).is_err());
    }

    #[test]
    fn component_instances_expose_their_masters_ports() {
        let mut doc = Document::default();
        let mut root = Element::new("rect", 50.0, 30.0);
        root.id = "root".into();
        root.x = 0.0;
        root.y = 0.0;
        root.w = 100.0;
        root.h = 60.0;
        doc.components.push(ComponentMaster {
            id: "m1".into(),
            name: "Button".into(),
            description: String::new(),
            revision: 1,
            root_template_id: "root".into(),
            size: [100.0, 60.0],
            elements: vec![root],
            ports: vec![ConnectionPort {
                name: "right".into(),
                template_id: "root".into(),
                at: [1.0, 0.5],
            }],
            parameters: Vec::new(),
        });
        let mut instance = boxed("inst", 200.0, 100.0, 100.0, 60.0);
        instance.component = Some(ComponentLink {
            master_id: "m1".into(),
            template_id: "root".into(),
            root: true,
            params: BTreeMap::new(),
            last_derived: None,
            overrides: None,
        });
        doc.elements.push(instance);
        doc.elements.push(arrow());
        let ports = ports_of(&doc, &doc.elements[0]);
        assert_eq!(ports, vec![("right".to_string(), [1.0, 0.5])]);
        bind(&mut doc, "arr", End::Start, "inst", Some("right")).unwrap();
        let b = doc.elements[1].bindings.as_ref().unwrap();
        assert_eq!(b.start_port.as_deref(), Some("right"));
        assert_eq!(b.start_anchor, Some(Anchor::At([1.0, 0.5])));
        doc.validate().unwrap();
    }

    #[test]
    fn nearest_finds_ports_and_skips_hidden_or_excluded_elements() {
        let mut box_ = boxed("box", 100.0, 100.0, 100.0, 100.0);
        box_.ports = vec![
            Port {
                name: "e".into(),
                at: [1.0, 0.5],
            },
            Port {
                name: "n".into(),
                at: [0.5, 0.0],
            },
        ];
        let mut rotated = boxed("rot", 300.0, 100.0, 100.0, 100.0);
        rotated.rotation = 90.0;
        rotated.ports = vec![Port {
            name: "e".into(),
            at: [1.0, 0.5],
        }];
        let doc = Document {
            elements: vec![box_, rotated],
            ..Document::default()
        };
        let hit = nearest(&doc, [205.0, 151.0], 12.0, None).expect("port e");
        assert_eq!(hit.target, "box");
        assert_eq!(hit.name, "e");
        assert_eq!(hit.point, [200.0, 150.0]);
        assert!(nearest(&doc, [205.0, 151.0], 12.0, Some("box")).is_none());
        assert_eq!(nearest(&doc, [205.0, 151.0], 2.0, None), None);
        // The rotated box's east port turns to the bottom of its box centre.
        let rhit = nearest(&doc, [350.0, 202.0], 3.0, None).expect("rotated port");
        assert_eq!(rhit.target, "rot");
        assert!((rhit.point[0] - 350.0).abs() < 0.01 && (rhit.point[1] - 200.0).abs() < 0.01);
        let near = elements_near(&doc, [190.0, 150.0], 20.0);
        assert_eq!(near.len(), 1);
        assert_eq!(near[0].id, "box");
    }
}
