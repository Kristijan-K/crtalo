//! Presentation mode: each frame of a drawing is a slide, fitted to the window and reached with
//! the arrow keys, space or a click. A drawing without frames presents as one slide. The
//! viewport the person was working in is never changed by a presentation, so leaving it
//! restores it exactly.
use super::{AppState, Modal};
use crate::camera::{ease, fit, lerp};
use crate::geometry;
use crate::scene::{Document, Element, Viewport};
use crate::scenes;
use rune::{Drag, Key, KeyEvent, Phase};
use std::time::{Duration, Instant};

/// How long a move between slides takes.
const MOVE: Duration = Duration::from_millis(450);
/// The slide counter stays this long, then fades over the last part of it.
const COUNTER_SHOWN: Duration = Duration::from_millis(1600);
const COUNTER_FADE: Duration = Duration::from_millis(400);
/// A press that travels less than this is a click.
const CLICK_SLOP: f32 = 4.0;

/// Where a presentation is. The camera is computed from this each frame, so a resized window
/// still fits the slide.
#[derive(Clone, Debug)]
pub struct Presenting {
    pub slide: usize,
    /// Where the camera was when the current move began.
    from: Viewport,
    moved_at: Option<Instant>,
    counter_at: Option<Instant>,
}

/// The slides of a drawing: its scenes in replay order (frames stand in for scenes when there are
/// no scene elements), or the whole drawing as one slide when there are neither.
pub fn slides(document: &Document) -> Vec<[f32; 4]> {
    let found = scenes::scenes(document);
    if !found.is_empty() {
        return found.iter().map(|s| s.rect).collect();
    }
    geometry::content_bounds(document, |_| true)
        .into_iter()
        .collect()
}

fn rect_of(e: &Element) -> [f32; 4] {
    [
        e.x.min(e.x + e.w),
        e.y.min(e.y + e.h),
        e.x.max(e.x + e.w),
        e.y.max(e.y + e.h),
    ]
}

/// The camera at `now` for `p` showing `rect` in a window of `size`.
fn camera(p: &Presenting, rect: [f32; 4], size: [f32; 2], now: Instant) -> Viewport {
    let target = fit(rect, size);
    match p.moved_at {
        Some(started) => {
            let t = now.saturating_duration_since(started).as_secs_f32() / MOVE.as_secs_f32();
            if t >= 1.0 {
                target
            } else {
                lerp(&p.from, &target, ease(t.max(0.0)))
            }
        }
        None => target,
    }
}

impl AppState {
    pub fn presenting(&self) -> bool {
        self.slideshow.is_some()
    }

    /// The slide shown and how many there are, with the counter's opacity at `now`.
    pub fn slide_counter(&self, now: Instant) -> Option<(usize, usize, f32)> {
        let p = self.slideshow.as_ref()?;
        let shown = p
            .counter_at
            .map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        let alpha = if shown >= COUNTER_SHOWN {
            return None;
        } else if shown + COUNTER_FADE > COUNTER_SHOWN {
            (COUNTER_SHOWN - shown).as_secs_f32() / COUNTER_FADE.as_secs_f32()
        } else {
            1.0
        };
        Some((p.slide, slides(&self.store.document).len(), alpha))
    }

    /// Starts a presentation from the first slide. Nothing to show leaves the editor as it was.
    pub fn start_presenting(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None || self.presenting() {
            return;
        }
        if slides(&self.store.document).is_empty() {
            self.status = "Nothing to present yet".into();
            return;
        }
        let now = Instant::now();
        self.popover = None;
        self.context_menu = None;
        self.selected.clear();
        self.laser_trail.clear();
        self.slideshow = Some(Presenting {
            slide: 0,
            from: self.store.document.viewport.clone(),
            moved_at: Some(now),
            counter_at: Some(now),
        });
        self.status = "Presenting · Esc to stop".into();
    }

    /// Leaves the presentation. The drawing's own viewport was never changed, so it is back as
    /// it was before the presentation began.
    pub fn stop_presenting(&mut self) {
        if self.slideshow.take().is_some() {
            self.status = "Presentation ended".into();
        }
    }

    /// Shows slide `index` (clamped to the slides there are) with an eased camera move.
    pub fn present_go(&mut self, index: usize) {
        let size = self.canvas_size;
        let rects = slides(&self.store.document);
        let Some(current) = self.slideshow.clone() else {
            return;
        };
        if rects.is_empty() {
            return;
        }
        let index = index.min(rects.len() - 1);
        if index == current.slide {
            return;
        }
        let now = Instant::now();
        let from = camera(
            &current,
            rects[current.slide.min(rects.len() - 1)],
            size,
            now,
        );
        self.slideshow = Some(Presenting {
            slide: index,
            from,
            moved_at: Some(now),
            counter_at: Some(now),
        });
    }

    pub fn present_next(&mut self) {
        if let Some(p) = &self.slideshow {
            let next = p.slide + 1;
            self.present_go(next);
        }
    }

    pub fn present_previous(&mut self) {
        if let Some(p) = &self.slideshow {
            let previous = p.slide.saturating_sub(1);
            self.present_go(previous);
        }
    }

    /// The viewport the canvas uses while presenting, or None when not presenting.
    pub(super) fn presented_viewport(&self, size: [f32; 2], now: Instant) -> Option<Viewport> {
        let p = self.slideshow.as_ref()?;
        let rects = slides(&self.store.document);
        let rect = *rects.get(p.slide.min(rects.len().checked_sub(1)?))?;
        Some(camera(p, rect, size, now))
    }

    /// Whether a presentation needs another frame: the camera is moving or the counter shows.
    pub(super) fn presentation_busy(&self, now: Instant) -> bool {
        let Some(p) = &self.slideshow else {
            return false;
        };
        let moving = p
            .moved_at
            .is_some_and(|at| now.saturating_duration_since(at) < MOVE);
        moving || self.slide_counter(now).is_some()
    }

    /// Keys while presenting. Laser (Q) is the only tool key that still reaches the editor.
    pub(super) fn present_key(&mut self, ev: &KeyEvent) -> bool {
        match &ev.key {
            Key::Right | Key::Down | Key::PageDown => self.present_next(),
            Key::Left | Key::Up | Key::PageUp | Key::Backspace => self.present_previous(),
            Key::Text(c) if c == " " => self.present_next(),
            Key::Function(5) => self.present_go(0),
            Key::Text(c) if c == "r" => self.replay_slide(),
            _ => {}
        }
        true
    }

    /// Pointer input while presenting: a click advances, and the laser draws. Nothing else
    /// (panning, selecting, editing) reaches the drawing.
    pub(super) fn present_drag(&mut self, drag: &Drag) -> bool {
        if !self.presenting() {
            return false;
        }
        match self.tool {
            crate::app::Tool::Laser => {
                if matches!(drag.phase, Phase::Down | Phase::Move) {
                    let point = self.screen_to_world(drag.x, drag.y);
                    self.laser_trail.push((point, Instant::now()));
                }
            }
            _ => {
                if matches!(drag.phase, Phase::Up) && drag.dx.hypot(drag.dy) < CLICK_SLOP {
                    self.present_next();
                }
            }
        }
        true
    }

    /// Replays the contents of the current slide: the elements that belong to its scene. A drawing
    /// with no scenes or frames replays the elements whose centres lie in the whole drawing.
    pub fn replay_slide(&mut self) {
        let Some(slide) = self.slideshow.as_ref().map(|p| p.slide) else {
            return;
        };
        let found = scenes::scenes(&self.store.document);
        let mut document = self.store.document.clone();
        if found.is_empty() {
            let rects = slides(&self.store.document);
            let Some(rect) = rects.get(slide).copied() else {
                return;
            };
            document.elements.retain(|e| {
                let r = rect_of(e);
                let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                cx >= rect[0] && cx <= rect[2] && cy >= rect[1] && cy <= rect[3]
            });
        } else {
            if slide >= found.len() {
                return;
            }
            let mut assigned = scenes::assign(&self.store.document, &found)
                .into_iter()
                .map(|scene| scene == Some(slide));
            document
                .elements
                .retain(|_| assigned.next().unwrap_or(false));
        }
        self.open_replay_document(document);
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{rect_at, rt_for, state};
    use crate::app::{AppState, Modal};
    use crate::scene::{Document, Element, SceneSettings, Store, Transition};
    use rune::{Key, KeyEvent, Mods};
    use std::time::{Duration, Instant};

    fn frame(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("frame", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 300.0;
        e.h = 200.0;
        e
    }

    /// A drawing whose frames sit at the given positions, in that drawing order.
    fn deck(frames: &[(&str, f32, f32)]) -> AppState {
        let mut s = state();
        let doc = Document {
            elements: frames.iter().map(|(id, x, y)| frame(id, *x, *y)).collect(),
            ..Default::default()
        };
        s.store = Store::new(doc).unwrap();
        s.canvas_size = [1200.0, 800.0];
        s
    }

    fn key(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods::default(),
        }
    }

    fn index_of(s: &AppState) -> usize {
        s.slideshow.as_ref().expect("presenting").slide
    }

    #[test]
    fn frames_are_slides_in_drawing_order_and_no_frames_means_one_slide() {
        let s = deck(&[("b", 900.0, 0.0), ("a", 0.0, 0.0), ("c", 0.0, 500.0)]);
        let rects = super::slides(&s.store.document);
        // Drawing order, not position: the Layers panel is what reorders frames.
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[0][0], 900.0);
        assert_eq!(rects[1][0], 0.0);

        let mut doc = Document::default();
        doc.elements.push(rect_at("box", 10.0, 10.0));
        let whole = super::slides(&doc);
        assert_eq!(whole.len(), 1);
        assert!(whole[0][2] > whole[0][0]);
    }

    #[test]
    fn scenes_take_priority_over_frames_as_slides() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut scene = Element::new("scene", 1200.0, 0.0);
        scene.id = "s".into();
        scene.x = 1200.0;
        scene.y = 0.0;
        scene.w = 300.0;
        scene.h = 200.0;
        scene.scene = Some(SceneSettings {
            order: 1,
            hold: None,
            speed: None,
            transition: Transition::Glide,
        });
        s.store.document.elements.push(scene);
        assert_eq!(
            super::slides(&s.store.document),
            vec![[1200.0, 0.0, 1500.0, 200.0]]
        );
    }

    #[test]
    fn a_drawing_with_nothing_in_it_does_not_start_a_presentation() {
        let mut s = state();
        s.start_presenting();
        assert!(!s.presenting());
        assert_eq!(s.status, "Nothing to present yet");
    }

    #[test]
    fn next_and_previous_stop_at_the_ends_and_keys_drive_them() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting();
        assert!(s.presenting());
        assert_eq!(index_of(&s), 0);
        s.present_previous();
        assert_eq!(index_of(&s), 0);
        s.present_next();
        assert_eq!(index_of(&s), 1);
        s.present_next();
        assert_eq!(index_of(&s), 1);
        s.present_key(&key(Key::Left));
        assert_eq!(index_of(&s), 0);
        s.present_key(&key(Key::Text(" ".into())));
        assert_eq!(index_of(&s), 1);
        s.present_key(&key(Key::Function(5)));
        assert_eq!(index_of(&s), 0);
    }

    #[test]
    fn leaving_restores_the_drawings_own_viewport_and_never_commits() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.store.document.viewport.zoom = 1.7;
        s.store.document.viewport.pan_x = -30.0;
        let before = s.store.document.clone();
        let revision = s.store.revision;
        s.start_presenting();
        s.present_next();
        s.stop_presenting();
        assert!(!s.presenting());
        assert_eq!(s.store.document, before);
        assert_eq!(s.store.revision, revision);
        assert_eq!(s.drawn_viewport([1200.0, 800.0]), before.viewport);
    }

    #[test]
    fn the_camera_settles_on_the_slide_and_fits_it_with_a_margin() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 1000.0, 0.0)]);
        s.start_presenting();
        s.present_next();
        let later = Instant::now() + Duration::from_secs(2);
        let v = s.presented_viewport([1200.0, 800.0], later).unwrap();
        // The slide's centre (1150, 100) lands in the middle of the window.
        let centre = (1150.0 * v.zoom + v.pan_x, 100.0 * v.zoom + v.pan_y);
        assert!((centre.0 - 600.0).abs() < 0.5 && (centre.1 - 400.0).abs() < 0.5);
        // The 300 wide slide fits inside the window minus the margins.
        assert!(300.0 * v.zoom <= 1200.0 - 2.0 * crate::camera::MARGIN + 0.5);
    }

    #[test]
    fn the_camera_moves_eased_between_slides_rather_than_jumping() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 1000.0, 0.0)]);
        s.start_presenting();
        let start = s
            .presented_viewport([1200.0, 800.0], Instant::now())
            .unwrap();
        s.present_next();
        let mid = s
            .presented_viewport([1200.0, 800.0], Instant::now() + Duration::from_millis(100))
            .unwrap();
        let end = s
            .presented_viewport([1200.0, 800.0], Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert!(mid.pan_x != start.pan_x && mid.pan_x != end.pan_x);
        assert!(s.presentation_busy(Instant::now()));
        assert!(!s.presentation_busy(Instant::now() + Duration::from_secs(5)));
    }

    #[test]
    fn the_counter_shows_then_fades_away() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting();
        let now = Instant::now();
        assert_eq!(s.slide_counter(now).map(|(i, n, _)| (i, n)), Some((0, 2)));
        assert!(s.slide_counter(now + Duration::from_secs(3)).is_none());
    }

    #[test]
    fn a_click_advances_and_a_drag_does_not() {
        let s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 0);
        rt.pointer_down(10.0, 10.0);
        rt.frame(0.016);
        rt.pointer_up(10.0, 10.0);
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 1);
        rt.pointer_down(10.0, 10.0);
        rt.frame(0.016);
        rt.pointer_move(200.0, 10.0);
        rt.frame(0.016);
        rt.pointer_up(200.0, 10.0);
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 1);
    }

    #[test]
    fn editing_keys_do_nothing_while_presenting_and_escape_leaves() {
        let s = deck(&[("a", 0.0, 0.0)]);
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        assert!(rt.state.presenting());
        let before = rt.state.store.document.clone();
        rt.key(key(Key::Delete));
        rt.frame(0.016);
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(0.016);
        assert_eq!(rt.state.store.document, before);
        assert!(rt.state.presenting());
        rt.key(key(Key::Escape));
        rt.frame(0.016);
        assert!(!rt.state.presenting());
        assert!(matches!(rt.state.modal, Modal::None));
    }

    #[test]
    fn the_laser_key_still_reaches_the_editor_while_presenting() {
        let s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        rt.key(key(Key::Text("q".into())));
        rt.frame(0.016);
        assert_eq!(rt.state.tool, crate::app::Tool::Laser);
        assert!(rt.state.presenting());
    }

    #[test]
    fn replay_per_slide_contains_only_what_is_in_the_frame() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut inside = rect_at("inside", 50.0, 50.0);
        inside.w = 60.0;
        inside.h = 40.0;
        s.store.document.elements.push(inside);
        s.store
            .document
            .elements
            .push(rect_at("outside", 900.0, 300.0));
        s.start_presenting();
        s.replay_slide();
        assert!(matches!(s.modal, Modal::Replay));
        let shown: Vec<&str> = s
            .replay_bar
            .as_ref()
            .unwrap()
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert!(shown.contains(&"a"));
        assert!(shown.contains(&"inside"));
        assert!(!shown.contains(&"outside"));
        assert!(!shown.contains(&"b"));
    }
}
