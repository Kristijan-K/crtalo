//! Pointer gestures and viewport changes.
use super::{AppState, Modal, Mode};
use crate::scene::{Bindings, Document, Element};
use rune::{Drag, Phase, TextEdit, WheelEvent};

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
    Stroke {
        points: Vec<[f32; 2]>,
    },
    Arrow {
        start: [f32; 2],
        current: [f32; 2],
        start_id: Option<String>,
    },
}

impl AppState {
    pub fn track_canvas_cursor(&mut self, x: f32, y: f32) {
        if self.modal != Modal::None {
            return;
        }
        let [w, h] = self.canvas_size;
        let toolbar_width = 545.0_f32.min((w - 250.0).max(360.0));
        let toolbar_x = ((w - toolbar_width) / 2.0).max(155.0);
        let over_toolbar = (y < 75.0 && x >= toolbar_x && x <= toolbar_x + toolbar_width)
            || (x < 380.0 && (80.0..125.0).contains(&y))
            || (x < 200.0 && (y < 80.0 || (!self.selected.is_empty() && y < 240.0)))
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
                match self.mode {
                    Mode::Select => {
                        let resize = self.selected.iter().find_map(|id| {
                            self.store
                                .document
                                .elements
                                .iter()
                                .find(|e| &e.id == id)
                                .filter(|e| {
                                    (point[0] - e.x - e.w).abs()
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
                    Mode::Pen => {
                        self.gesture = Some(Gesture::Stroke {
                            points: vec![point],
                        })
                    }
                    Mode::Arrow => {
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
                        }
                    }
                }
                Some(Gesture::Stroke { points }) => {
                    if points
                        .last()
                        .is_none_or(|p| (p[0] - point[0]).abs() + (p[1] - point[1]).abs() > 1.0)
                    {
                        points.push(point);
                    }
                }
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
                    Some(Gesture::Stroke { points }) if !drag.cancelled() && points.len() > 1 => {
                        let minx = points.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
                        let miny = points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
                        let maxx = points
                            .iter()
                            .map(|p| p[0])
                            .fold(f32::NEG_INFINITY, f32::max);
                        let maxy = points
                            .iter()
                            .map(|p| p[1])
                            .fold(f32::NEG_INFINITY, f32::max);
                        let mut e = Element::new("freehand", minx, miny);
                        e.x = minx;
                        e.y = miny;
                        e.w = maxx - minx;
                        e.h = maxy - miny;
                        e.points = points
                            .into_iter()
                            .map(|p| [p[0] - minx, p[1] - miny])
                            .collect();
                        e.style.fill = "transparent".into();
                        let mut next = self.store.document.clone();
                        next.elements.push(e);
                        self.commit(next);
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
                        e.style.fill = "transparent".into();
                        let id = e.id.clone();
                        let mut next = self.store.document.clone();
                        next.elements.push(e);
                        self.commit(next);
                        self.selected = vec![id];
                        self.mode = Mode::Select;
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
            let old = self.store.document.viewport.clone();
            let zoom = (old.zoom * (1.0 + e.dy * 0.003)).clamp(0.1, 4.0);
            let world = self.screen_to_world(e.x, e.y);
            self.store.document.viewport.zoom = zoom;
            self.store.document.viewport.pan_x = e.x - world[0] * zoom;
            self.store.document.viewport.pan_y = e.y - world[1] * zoom;
        } else {
            self.store.document.viewport.pan_x += e.dx;
            self.store.document.viewport.pan_y += e.dy;
        }
        self.queue_save();
        true
    }

    pub fn zoom_by(&mut self, factor: f32) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.store.document.viewport.zoom =
            (self.store.document.viewport.zoom * factor).clamp(0.1, 4.0);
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
            Some(Gesture::Stroke { points }) => Some(points.clone()),
            Some(Gesture::Arrow { start, current, .. }) => Some(vec![*start, *current]),
            _ => None,
        }
    }
}
