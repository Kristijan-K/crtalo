//! Document model and the single, transactional mutation path.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const MAX_ELEMENTS: usize = 10_000;
const MAX_POINTS: usize = 50_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Document {
    pub version: u32,
    pub meta: Meta,
    #[serde(default)]
    pub viewport: Viewport,
    pub elements: Vec<Element>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Meta {
    pub title: String,
    #[serde(default = "grid_default")]
    pub grid_size: f32,
}

fn grid_default() -> f32 {
    16.0
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Viewport {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: 1,
            meta: Meta {
                title: "Untitled drawing".into(),
                grid_size: 16.0,
            },
            viewport: Viewport::default(),
            elements: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Element {
    pub id: String,
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub style: Style,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bindings: Option<Bindings>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Style {
    #[serde(default = "stroke_default")]
    pub stroke: String,
    #[serde(default = "fill_default")]
    pub fill: String,
    #[serde(default = "width_default")]
    pub stroke_width: f32,
    #[serde(default = "radius_default")]
    pub corner_radius: f32,
    #[serde(default)]
    pub roughness: f32,
}
fn stroke_default() -> String {
    "#5541bf".into()
}
fn fill_default() -> String {
    "#eeebff".into()
}
fn width_default() -> f32 {
    2.0
}
fn radius_default() -> f32 {
    12.0
}
impl Default for Style {
    fn default() -> Self {
        Self {
            stroke: stroke_default(),
            fill: fill_default(),
            stroke_width: 2.0,
            corner_radius: 12.0,
            roughness: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Bindings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_id: Option<String>,
}

impl Element {
    pub fn new(kind: &str, x: f32, y: f32) -> Self {
        let (w, h) = match kind {
            "ellipse" => (120.0, 120.0),
            "text" => (160.0, 36.0),
            "ui_button" => (144.0, 44.0),
            "ui_input" => (216.0, 46.0),
            "ui_card" | "ui_modal" => (280.0, 180.0),
            "ui_navbar" => (420.0, 64.0),
            _ => (160.0, 100.0),
        };
        let label = match kind {
            "ui_button" => Some("Button".into()),
            "ui_input" => Some("Enter text…".into()),
            "ui_card" => Some("Card".into()),
            "ui_modal" => Some("Modal".into()),
            "ui_navbar" => Some("Navigation".into()),
            _ => None,
        };
        Self {
            id: format!("el_{}", Uuid::new_v4().simple()),
            kind: kind.into(),
            x: x - w / 2.0,
            y: y - h / 2.0,
            w,
            h,
            label,
            style: Style::default(),
            points: Vec::new(),
            bindings: None,
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        let padding = if matches!(self.kind.as_str(), "line" | "arrow" | "freehand") {
            8.0
        } else {
            0.0
        };
        x >= self.x - padding
            && x <= self.x + self.w + padding
            && y >= self.y - padding
            && y <= self.y + self.h + padding
    }
}

impl Document {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported document version".into());
        }
        if self.elements.len() > MAX_ELEMENTS {
            return Err("Too many elements".into());
        }
        if !self.viewport.pan_x.is_finite()
            || !self.viewport.pan_y.is_finite()
            || !self.viewport.zoom.is_finite()
            || !(0.05..=10.0).contains(&self.viewport.zoom)
            || !self.meta.grid_size.is_finite()
            || self.meta.grid_size <= 0.0
        {
            return Err("Invalid viewport or grid".into());
        }
        let mut ids = HashSet::new();
        for element in &self.elements {
            if element.id.is_empty() || element.id.len() > 128 || !ids.insert(&element.id) {
                return Err("Missing, duplicate, or overlong element ID".into());
            }
            if !matches!(
                element.kind.as_str(),
                "rect"
                    | "ellipse"
                    | "diamond"
                    | "line"
                    | "arrow"
                    | "text"
                    | "freehand"
                    | "ui_button"
                    | "ui_input"
                    | "ui_card"
                    | "ui_modal"
                    | "ui_navbar"
            ) {
                return Err(format!("Unsupported element kind: {}", element.kind));
            }
            if ![
                element.x,
                element.y,
                element.w,
                element.h,
                element.style.stroke_width,
                element.style.corner_radius,
                element.style.roughness,
            ]
            .iter()
            .all(|n| n.is_finite() && n.abs() <= 1_000_000.0)
                || element.w < 0.0
                || element.h < 0.0
                || element.style.stroke_width < 0.0
                || element.style.stroke_width > 100.0
                || element.points.len() > MAX_POINTS
                || element
                    .points
                    .iter()
                    .flatten()
                    .any(|n| !n.is_finite() || n.abs() > 1_000_000.0)
                || element.label.as_ref().is_some_and(|s| s.len() > 50_000)
                || !valid_color(&element.style.stroke)
                || !valid_color(&element.style.fill)
            {
                return Err(format!(
                    "Invalid geometry, style or content for {}",
                    element.id
                ));
            }
        }
        for element in &self.elements {
            if let Some(binding) = &element.bindings {
                for target in [&binding.start_id, &binding.end_id].into_iter().flatten() {
                    if !ids.contains(target) || target == &element.id {
                        return Err(format!("Invalid connector binding for {}", element.id));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<String> {
        self.elements
            .iter()
            .rev()
            .find(|e| {
                if matches!(e.kind.as_str(), "line" | "arrow" | "freehand") {
                    let points = if e.kind == "arrow" {
                        arrow_points(self, e)
                    } else if e.points.len() >= 2 {
                        e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect()
                    } else {
                        vec![[e.x, e.y], [e.x + e.w, e.y + e.h]]
                    };
                    let tolerance = 8.0 / self.viewport.zoom;
                    points
                        .windows(2)
                        .any(|p| segment_distance([x, y], p[0], p[1]) <= tolerance)
                } else {
                    e.contains(x, y)
                }
            })
            .map(|e| e.id.clone())
    }

    pub fn bindable_near(&self, x: f32, y: f32, radius: f32) -> Option<String> {
        self.elements
            .iter()
            .rev()
            .find(|e| {
                !matches!(e.kind.as_str(), "line" | "arrow" | "freehand" | "text")
                    && x >= e.x - radius
                    && x <= e.x + e.w + radius
                    && y >= e.y - radius
                    && y <= e.y + e.h + radius
            })
            .map(|e| e.id.clone())
    }
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let length2 = dx * dx + dy * dy;
    let t = if length2 < f32::EPSILON {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length2).clamp(0.0, 1.0)
    };
    ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt()
}

fn valid_color(s: &str) -> bool {
    s == "transparent"
        || (s.starts_with('#')
            && matches!(s.len(), 4 | 7 | 9)
            && s[1..].bytes().all(|c| c.is_ascii_hexdigit()))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Patch {
    pub base_revision: u64,
    pub operation_id: String,
    pub summary: String,
    #[serde(default)]
    pub delete_ids: Vec<String>,
    #[serde(default)]
    pub upsert_elements: Vec<Element>,
}

pub struct Store {
    pub document: Document,
    pub revision: u64,
    undo: Vec<Document>,
    redo: Vec<Document>,
}

impl Store {
    pub fn new(document: Document) -> Result<Self, String> {
        document.validate()?;
        Ok(Self {
            document,
            revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    pub fn commit(&mut self, next: Document) -> Result<bool, String> {
        next.validate()?;
        if self.document == next {
            return Ok(false);
        }
        self.undo.push(std::mem::replace(&mut self.document, next));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision = self.revision.saturating_add(1);
        Ok(true)
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut previous) = self.undo.pop() else {
            return false;
        };
        // Viewport changes are not undoable drawing edits. Keep the current view
        // when navigating document history instead of restoring an old zoom/pan.
        previous.viewport = self.document.viewport.clone();
        self.redo
            .push(std::mem::replace(&mut self.document, previous));
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut next) = self.redo.pop() else {
            return false;
        };
        next.viewport = self.document.viewport.clone();
        self.undo.push(std::mem::replace(&mut self.document, next));
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn patch(
        &mut self,
        patch: &Patch,
        selected: &[String],
        generation: bool,
    ) -> Result<bool, String> {
        if patch.base_revision != self.revision {
            return Err("Canvas changed while AI was working".into());
        }
        let next = apply_patch(&self.document, patch, selected, generation)?;
        self.commit(next)
    }
}

/// Validate a patch atomically. The untrusted model never edits the live document directly.
pub fn apply_patch(
    document: &Document,
    patch: &Patch,
    selected: &[String],
    generation: bool,
) -> Result<Document, String> {
    if patch.operation_id.is_empty()
        || patch.operation_id.len() > 128
        || patch.summary.len() > 2_000
    {
        return Err("Invalid patch metadata".into());
    }
    let old: HashMap<&str, &Element> = document
        .elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let allowed: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut touched = HashSet::new();
    for id in &patch.delete_ids {
        if !old.contains_key(id.as_str()) || !touched.insert(id.as_str()) {
            return Err("Invalid delete IDs".into());
        }
        if generation || (!selected.is_empty() && !allowed.contains(id.as_str())) {
            return Err("Patch is outside its scope".into());
        }
    }
    for e in &patch.upsert_elements {
        if !touched.insert(e.id.as_str()) {
            return Err("Duplicate patch ID".into());
        }
        if (generation && old.contains_key(e.id.as_str()))
            || (!generation
                && !selected.is_empty()
                && (!old.contains_key(e.id.as_str()) || !allowed.contains(e.id.as_str())))
        {
            return Err("Patch is outside its scope".into());
        }
    }
    let deletes: HashSet<&str> = patch.delete_ids.iter().map(String::as_str).collect();
    let replacements: HashMap<&str, &Element> = patch
        .upsert_elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let mut next = document.clone();
    next.elements.retain(|e| !deletes.contains(e.id.as_str()));
    for e in &mut next.elements {
        if let Some(replacement) = replacements.get(e.id.as_str()) {
            *e = (*replacement).clone();
        }
        detach_deleted(document, e, &deletes);
    }
    for e in &patch.upsert_elements {
        if !old.contains_key(e.id.as_str()) {
            next.elements.push(e.clone());
        }
    }
    next.validate()?;
    Ok(next)
}

/// Resolve bound arrow endpoints in world coordinates, so moving a shape moves its connector.
pub fn arrow_points(document: &Document, e: &Element) -> Vec<[f32; 2]> {
    let mut points: Vec<_> = e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect();
    if points.len() < 2 {
        points = vec![[e.x, e.y], [e.x + e.w, e.y + e.h]];
    }
    if let Some(binding) = &e.bindings {
        let last = points.len() - 1;
        let start = binding
            .start_id
            .as_ref()
            .and_then(|id| document.elements.iter().find(|e| &e.id == id));
        let end = binding
            .end_id
            .as_ref()
            .and_then(|id| document.elements.iter().find(|e| &e.id == id));
        let toward_start = end
            .map(|e| [e.x + e.w / 2.0, e.y + e.h / 2.0])
            .unwrap_or(points[last]);
        let toward_end = start
            .map(|e| [e.x + e.w / 2.0, e.y + e.h / 2.0])
            .unwrap_or(points[0]);
        if let Some(start) = start {
            points[0] = edge(start, toward_start);
        }
        if let Some(end) = end {
            points[last] = edge(end, toward_end);
        }
    }
    points
}

fn edge(e: &Element, toward: [f32; 2]) -> [f32; 2] {
    let (hw, hh) = (e.w / 2.0, e.h / 2.0);
    let center = [e.x + hw, e.y + hh];
    let (dx, dy) = (toward[0] - center[0], toward[1] - center[1]);
    let scale = (dx.abs() / hw.max(0.01))
        .max(dy.abs() / hh.max(0.01))
        .max(0.001);
    [center[0] + dx / scale, center[1] + dy / scale]
}

/// Keep an arrow's visible endpoint in place when its bound shape is deleted.
pub fn detach_deleted(document: &Document, e: &mut Element, deleted: &HashSet<&str>) {
    let Some(bindings) = &e.bindings else { return };
    let start = bindings
        .start_id
        .as_ref()
        .is_some_and(|id| deleted.contains(id.as_str()));
    let end = bindings
        .end_id
        .as_ref()
        .is_some_and(|id| deleted.contains(id.as_str()));
    if !start && !end {
        return;
    }
    let points = arrow_points(document, e);
    let min_x = points.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let min_y = points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_x = points
        .iter()
        .map(|p| p[0])
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = points
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    e.x = min_x;
    e.y = min_y;
    e.w = max_x - min_x;
    e.h = max_y - min_y;
    e.points = points
        .into_iter()
        .map(|p| [p[0] - min_x, p[1] - min_y])
        .collect();
    if let Some(bindings) = &mut e.bindings {
        if start {
            bindings.start_id = None;
        }
        if end {
            bindings.end_id = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patch_is_atomic_and_undoes_in_one_step() {
        let mut store = Store::new(Document::default()).unwrap();
        let a = Element::new("rect", 100.0, 100.0);
        let b = Element::new("ellipse", 300.0, 100.0);
        let patch = Patch {
            base_revision: 0,
            operation_id: "one".into(),
            summary: "Make nodes".into(),
            delete_ids: vec![],
            upsert_elements: vec![a, b],
        };
        assert!(store.patch(&patch, &[], true).unwrap());
        assert_eq!(store.document.elements.len(), 2);
        assert!(store.undo());
        assert!(store.document.elements.is_empty());
        assert!(store.redo());
        assert_eq!(store.document.elements.len(), 2);
    }
    #[test]
    fn stale_and_out_of_scope_patches_do_not_modify_the_document() {
        let mut doc = Document::default();
        doc.elements.push(Element::new("rect", 100.0, 100.0));
        doc.elements.push(Element::new("rect", 300.0, 100.0));
        let selected = vec![doc.elements[0].id.clone()];
        let original = doc.clone();
        let patch = Patch {
            base_revision: 0,
            operation_id: "x".into(),
            summary: "bad".into(),
            delete_ids: vec![doc.elements[1].id.clone()],
            upsert_elements: vec![],
        };
        assert!(apply_patch(&doc, &patch, &selected, false).is_err());
        assert_eq!(doc, original);
        let mut store = Store::new(doc).unwrap();
        store.revision = 1;
        assert!(store.patch(&patch, &selected, false).is_err());
        assert_eq!(store.document, original);
    }

    #[test]
    fn deleting_a_moved_shape_detaches_at_its_visible_edge() {
        let mut doc = Document::default();
        let mut shape = Element::new("rect", 100.0, 100.0);
        shape.x += 90.0;
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.x = 100.0;
        arrow.y = 100.0;
        arrow.w = 250.0;
        arrow.h = 0.0;
        arrow.points = vec![[0.0, 0.0], [250.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some(shape.id.clone()),
            end_id: None,
        });
        doc.elements = vec![shape.clone(), arrow.clone()];
        let before = arrow_points(&doc, &arrow)[0];
        let patch = Patch {
            base_revision: 0,
            operation_id: "delete".into(),
            summary: "Delete".into(),
            delete_ids: vec![shape.id],
            upsert_elements: vec![],
        };
        let next = apply_patch(&doc, &patch, &[], false).unwrap();
        let remaining = &next.elements[0];
        assert_eq!(remaining.bindings.as_ref().unwrap().start_id, None);
        assert_eq!(arrow_points(&next, remaining)[0], before);
    }

    #[test]
    fn selection_cleanup_cannot_add_outside_objects() {
        let mut doc = Document::default();
        let a = Element::new("rect", 100.0, 100.0);
        doc.elements.push(a.clone());
        let patch = Patch {
            base_revision: 0,
            operation_id: "x".into(),
            summary: "x".into(),
            delete_ids: vec![],
            upsert_elements: vec![Element::new("rect", 900.0, 900.0)],
        };
        assert!(apply_patch(&doc, &patch, &[a.id], false).is_err());
    }

    #[test]
    fn undo_preserves_the_current_viewport() {
        let mut store = Store::new(Document::default()).unwrap();
        let mut next = store.document.clone();
        next.elements.push(Element::new("rect", 100.0, 100.0));
        store.commit(next).unwrap();
        store.document.viewport.pan_x = 123.0;
        assert!(store.undo());
        assert_eq!(store.document.viewport.pan_x, 123.0);
        assert!(store.redo());
        assert_eq!(store.document.viewport.pan_x, 123.0);
    }

    #[test]
    fn path_hit_tests_use_the_line_not_the_bounding_box() {
        let mut doc = Document::default();
        let mut line = Element::new("arrow", 0.0, 0.0);
        line.x = 0.0;
        line.y = 0.0;
        line.w = 200.0;
        line.h = 200.0;
        line.points = vec![[0.0, 0.0], [200.0, 200.0]];
        doc.elements.push(line.clone());
        assert_eq!(doc.hit(100.0, 100.0), Some(line.id));
        assert_eq!(doc.hit(190.0, 10.0), None);
    }
}
