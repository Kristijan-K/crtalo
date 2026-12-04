//! Pointer gestures and viewport changes.
use super::headless::fitted;
use super::{AppState, Modal, Tool};
use crate::geometry::{self, Point};
use crate::scene::{Author, Bindings, Brush, Document, Element};
use rune::{Drag, Phase, TextEdit, WheelEvent};
use std::time::Instant;

const MAX_PEN_POINTS: usize = 50_000;
// Even the largest validated world coordinates must fit in a small editor window.
const ZOOM: std::ops::RangeInclusive<f32> = 0.00001..=4.0;
/// Room left around content that is fitted to the window, clear of the toolbars.
const FIT_MARGIN: f32 = 100.0;

pub(super) enum Gesture {
    Move {
        before: Document,
        ids: Vec<String>,
        origin: [f32; 2],
    },
    Resize {
        before: Document,
        id: String,
        origin: [f32; 2],
    },
    Stroke(Pen),
    Arrow {
        start: [f32; 2],
        current: [f32; 2],
        start_id: Option<String>,
    },
}

/// A pen stroke as it happened.
pub(super) struct Pen {
    started: Instant,
    points: Vec<Point>,
    time_ms: Vec<u32>,
    /// Pressure per point, from 0 to 1, when the device reports it. Rune's pointer events do not.
    pressure: Vec<f32>,
}

impl Pen {
    fn start(at: Point) -> Self {
        Self {
            started: Instant::now(),
            points: vec![at],
            time_ms: vec![0],
            pressure: Vec::new(),
        }
    }

    fn move_to(&mut self, at: Point) {
        let far = self
            .points
            .last()
            .is_none_or(|p| (p[0] - at[0]).abs() + (p[1] - at[1]).abs() > 1.0);
        if far && self.points.len() < MAX_PEN_POINTS {
            self.points.push(at);
            let ms = self.started.elapsed().as_millis();
            self.time_ms.push(u32::try_from(ms).unwrap_or(u32::MAX));
        }
    }

    /// The finished stroke, exactly as recorded.
    fn element(self) -> Element {
        let low = |k: usize| {
            self.points
                .iter()
                .map(|p| p[k])
                .fold(f32::INFINITY, f32::min)
        };
        let high = |k: usize| {
            self.points
                .iter()
                .map(|p| p[k])
                .fold(f32::NEG_INFINITY, f32::max)
        };
        let (x, y) = (low(0), low(1));
        let mut e = Element::new("freehand", x, y);
        (e.x, e.y, e.w, e.h) = (x, y, high(0) - x, high(1) - y);
        e.points = self.points.iter().map(|p| [p[0] - x, p[1] - y]).collect();
        if self.pressure.len() == e.points.len() {
            e.pressure = self.pressure;
        }
        e.time_ms = self.time_ms;
        e.author = Some(Author::User);
        e.brush = Some(Brush::Ink);
        e
    }
}

impl AppState {
    pub fn track_canvas_cursor(&mut self, x: f32, y: f32) {
        if self.modal != Modal::None {
            return;
        }
        let [w, h] = self.canvas_size;
        let toolbar_width = 620.0_f32.min((w - 250.0).max(360.0));
        let toolbar_x = ((w - toolbar_width) / 2.0).max(170.0);
        let over_toolbar = (y < 75.0 && x >= toolbar_x && x <= toolbar_x + toolbar_width)
            || (x < 260.0 && y < 480.0)
            || (x > w - 120.0 && y < 75.0)
            || (y > h - 75.0 && (x < 240.0 || x > w - 180.0));
        if !over_toolbar {
            self.cursor = Some([x, y]);
        }
    }

    pub fn drag(&mut self, drag: &mut Drag, mods: rune::Mods) {
        if self.modal != Modal::None {
            return;
        }
        self.cursor = Some([drag.x, drag.y]);
        let point = self.screen_to_world(drag.x, drag.y);
        match drag.phase {
            Phase::Down => {
                // A gesture mutates the working copy before it is committed. Invalidate
                // any in-flight result before that temporary state becomes visible.
                if self.active_session.is_some() {
                    self.cancel_ai();
                }
                match self.tool {
                    Tool::Select => {
                        let resize = self.selected.iter().find_map(|id| {
                            self.store
                                .document
                                .elements
                                .iter()
                                .find(|e| &e.id == id)
                                .filter(|e| {
                                    geometry::has_corner_handle(e)
                                        && (point[0] - e.x - e.w).abs()
                                            <= 10.0 / self.store.document.viewport.zoom
                                        && (point[1] - e.y - e.h).abs()
                                            <= 10.0 / self.store.document.viewport.zoom
                                })
                                .map(|e| e.id.clone())
                        });
                        if let Some(id) = resize {
                            self.gesture = Some(Gesture::Resize {
                                before: self.store.document.clone(),
                                id,
                                origin: point,
                            });
                        } else if let Some(id) = self.store.document.hit(point[0], point[1]) {
                            if mods.shift {
                                if self.selected.contains(&id) {
                                    self.selected.retain(|selected| selected != &id);
                                    return;
                                }
                                self.selected.push(id.clone());
                            } else if !self.selected.contains(&id) {
                                self.selected = vec![id.clone()];
                            }
                            if drag.clicks >= 2 {
                                let value = self
                                    .store
                                    .document
                                    .elements
                                    .iter()
                                    .find(|e| e.id == id)
                                    .and_then(|e| e.label.clone())
                                    .unwrap_or_default();
                                self.edit_id = Some(id);
                                self.draft_text = None;
                                self.edit = TextEdit::new(value);
                                self.edit.focused = true;
                                self.modal = Modal::Text;
                            } else {
                                self.gesture = Some(Gesture::Move {
                                    before: self.store.document.clone(),
                                    ids: self.selected.clone(),
                                    origin: point,
                                });
                            }
                        } else {
                            self.selected.clear();
                        }
                    }
                    Tool::Pen => self.gesture = Some(Gesture::Stroke(Pen::start(point))),
                    Tool::Arrow => {
                        self.gesture = Some(Gesture::Arrow {
                            start: point,
                            current: point,
                            start_id: self.store.document.bindable_near(
                                point[0],
                                point[1],
                                12.0 / self.store.document.viewport.zoom,
                            ),
                        })
                    }
                    // The editor agent is adding drag gestures for the rest of the tools.
                    _ => {}
                }
            }
            Phase::Move => match &mut self.gesture {
                Some(Gesture::Move {
                    before,
                    ids,
                    origin,
                }) => {
                    for e in self
                        .store
                        .document
                        .elements
                        .iter_mut()
                        .filter(|e| ids.contains(&e.id))
                    {
                        if let Some(old) = before.elements.iter().find(|old| old.id == e.id) {
                            e.x = old.x + point[0] - origin[0];
                            e.y = old.y + point[1] - origin[1];
                        }
                    }
                }
                Some(Gesture::Resize { before, id, origin }) => {
                    if let (Some(e), Some(old)) = (
                        self.store
                            .document
                            .elements
                            .iter_mut()
                            .find(|e| &e.id == id),
                        before.elements.iter().find(|e| &e.id == id),
                    ) {
                        e.w = (old.w + point[0] - origin[0]).max(12.0);
                        e.h = (old.h + point[1] - origin[1]).max(12.0);
                        if matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
                            let sx = if old.w.abs() > f32::EPSILON {
                                e.w / old.w
                            } else {
                                1.0
                            };
                            let sy = if old.h.abs() > f32::EPSILON {
                                e.h / old.h
                            } else {
                                1.0
                            };
                            e.points = old.points.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
                            // Path data cannot be stretched in place, so it becomes points.
                            if let Some(stroke) = old
                                .d
                                .as_deref()
                                .map(geometry::svg_path)
                                .filter(|strokes| strokes.len() == 1)
                                .and_then(|mut strokes| strokes.pop())
                            {
                                e.d = None;
                                e.points = stroke.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
                                (e.pressure, e.time_ms) = (Vec::new(), Vec::new());
                            }
                        }
                    }
                }
                Some(Gesture::Stroke(pen)) => pen.move_to(point),
                Some(Gesture::Arrow { current, .. }) => *current = point,
                None => {}
            },
            Phase::Up => {
                let gesture = self.gesture.take();
                match gesture {
                    Some(Gesture::Move { before, .. } | Gesture::Resize { before, .. }) => {
                        let after = std::mem::replace(&mut self.store.document, before);
                        if !drag.cancelled() {
                            self.commit(after);
                        }
                    }
                    Some(Gesture::Stroke(mut pen)) if !drag.cancelled() => {
                        // A release can be the first event at its final position.
                        pen.move_to(point);
                        if pen.points.len() > 1 {
                            let mut next = self.store.document.clone();
                            next.elements.push(pen.element());
                            self.commit(next);
                        }
                    }
                    Some(Gesture::Arrow {
                        start,
                        current,
                        start_id,
                    }) if !drag.cancelled()
                        && (current[0] - start[0]).abs() + (current[1] - start[1]).abs() > 5.0 =>
                    {
                        let end_id = self
                            .store
                            .document
                            .bindable_near(
                                current[0],
                                current[1],
                                12.0 / self.store.document.viewport.zoom,
                            )
                            .filter(|id| Some(id) != start_id.as_ref());
                        let mut e = Element::new("arrow", start[0], start[1]);
                        e.x = start[0].min(current[0]);
                        e.y = start[1].min(current[1]);
                        e.w = (start[0] - current[0]).abs();
                        e.h = (start[1] - current[1]).abs();
                        e.points = vec![
                            [start[0] - e.x, start[1] - e.y],
                            [current[0] - e.x, current[1] - e.y],
                        ];
                        e.bindings = Some(Bindings {
                            start_id,
                            end_id,
                            ..Bindings::default()
                        });
                        e.author = Some(Author::User);
                        let id = e.id.clone();
                        let mut next = self.store.document.clone();
                        next.elements.push(e);
                        self.commit(next);
                        self.selected = vec![id];
                        self.tool = Tool::Select;
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn wheel(&mut self, e: WheelEvent) -> bool {
        // Never serialize the uncommitted geometry of a drag.
        if self.gesture.is_some() || self.modal != Modal::None {
            return true;
        }
        if e.mods.cmd || e.mods.ctrl {
            let zoom = self.store.document.viewport.zoom * (1.0 + e.dy * 0.003);
            self.zoom_about([e.x, e.y], zoom);
        } else {
            self.store.document.viewport.pan_x += e.dx;
            self.store.document.viewport.pan_y += e.dy;
        }
        self.queue_save();
        true
    }

    /// Change the zoom, keeping what is under a screen point where it is.
    fn zoom_about(&mut self, at: Point, zoom: f32) {
        let world = self.screen_to_world(at[0], at[1]);
        let zoom = zoom.clamp(*ZOOM.start(), *ZOOM.end());
        let viewport = &mut self.store.document.viewport;
        viewport.zoom = zoom;
        viewport.pan_x = at[0] - world[0] * zoom;
        viewport.pan_y = at[1] - world[1] * zoom;
    }

    /// Zoom around the middle of the window.
    pub fn zoom_to(&mut self, zoom: f32) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let middle = [self.canvas_size[0] / 2.0, self.canvas_size[1] / 2.0];
        self.zoom_about(middle, zoom);
        self.queue_save();
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom_to(self.store.document.viewport.zoom * factor);
    }

    /// Show everything, or only the selection, as large as fits.
    pub fn fit(&mut self, selection: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let selected = &self.selected;
        let Some(world) = geometry::content_bounds(&self.store.document, |e| {
            !selection || selected.contains(&e.id)
        }) else {
            return;
        };
        let [w, h] = self.canvas_size;
        let margin = FIT_MARGIN.min(w / 4.0).min(h / 4.0);
        let mut next = fitted(world, [w - margin * 2.0, h - margin * 2.0], *ZOOM.end());
        next.zoom = next.zoom.max(*ZOOM.start());
        next.pan_x = w / 2.0 - (world[0] + world[2]) / 2.0 * next.zoom;
        next.pan_y = h / 2.0 - (world[1] + world[3]) / 2.0 * next.zoom;
        self.store.document.viewport = next;
        self.queue_save();
    }

    pub(super) fn cancel_gesture(&mut self) {
        if let Some(Gesture::Move { before, .. } | Gesture::Resize { before, .. }) =
            self.gesture.take()
        {
            self.store.document = before;
        }
    }

    pub fn gesture_points(&self) -> Option<Vec<[f32; 2]>> {
        match &self.gesture {
            Some(Gesture::Stroke(pen)) => Some(pen.points.clone()),
            Some(Gesture::Arrow { start, current, .. }) => Some(vec![*start, *current]),
            _ => None,
        }
    }
}
