//! Scenes in the editor: the Scenes layer, the Scene tool, the Scenes panel's actions, Make scene
//! from a region and Suggest scenes. A scene is a `scene` element (see scenes.rs). It is never
//! painted and never counted as content. This file decides when the editor shows and picks scenes,
//! and it keeps their numbers in order when one is added, moved or removed.
//!
//! The Scenes layer is a window setting: it is never saved or undone. While it is off a scene is
//! not drawn, cannot be hit, selected, marqueed, snapped to or erased, so it never gets in the way
//! of drawing.
use super::command::Tool;
use super::{AppState, Modal};
use crate::canvas_api::tidy::ids_in;
use crate::geometry::Point;
use crate::scene::{Document, Element, NarrationSettings, SceneSettings, Transition};
use crate::scenes::{self, DEFAULT_HOLD};
use std::collections::HashSet;

/// The shape of a new scene: 16:10, the default export size of 1280 by 800.
pub const ASPECT: f32 = 1.6;
/// The longest hold a scene can be given, in seconds.
pub const MAX_HOLD: f32 = 30.0;
/// The speeds the scene speed stepper cycles through. 1.0 is natural pace and stays unset.
pub const SPEEDS: [f32; 7] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];
/// A drag shorter than this many screen points is a click, which makes no scene.
const MIN_DRAG: f32 = 8.0;

/// Window-only text buffers for narration in Presentation settings.
pub struct NarrationEdits {
    /// The scene narration text being typed, by scene id.
    pub scene: Option<(String, rune::TextEdit)>,
    /// The drawing-level voice id field.
    pub voice: rune::TextEdit,
}

impl NarrationEdits {
    pub fn new() -> Self {
        Self {
            scene: None,
            voice: rune::TextEdit::new(""),
        }
    }
}

/// Whether an element can be hit, selected, marqueed, snapped to or erased: every element, except
/// a scene while the Scenes layer is off.
pub fn can_pick_with(scenes_layer: bool, e: &Element) -> bool {
    scenes_layer || e.kind != "scene"
}

/// The number a new scene takes: one more than the largest in use, or 1 for the first.
pub fn next_order(document: &Document) -> u32 {
    document
        .elements
        .iter()
        .filter(|e| e.kind == "scene")
        .map(|e| e.scene.as_ref().map_or(0, |s| s.order))
        .max()
        .map_or(1, |max| max + 1)
}

/// A new scene over `rect` (`[left, top, right, bottom]`), numbered `order` and named after it.
pub fn new_scene(order: u32, rect: [f32; 4]) -> Element {
    let mut e = Element::new("scene", rect[0], rect[1]);
    e.x = rect[0];
    e.y = rect[1];
    e.w = rect[2] - rect[0];
    e.h = rect[3] - rect[1];
    e.label = Some(format!("Scene {order}"));
    e.scene = Some(SceneSettings {
        order,
        hold: None,
        speed: None,
        transition: Transition::Glide,
        show_for: None,
        notes: None,
        narration: None,
    });
    e
}

/// The rectangle a drag from `start` to `end` marks: the drag's size, grown along one side to the
/// 16:10 aspect unless `free`, and drawn toward the side the drag went. `start` stays a corner.
pub fn scene_rect(start: Point, end: Point, free: bool) -> [f32; 4] {
    let (mut w, mut h) = ((end[0] - start[0]).abs(), (end[1] - start[1]).abs());
    if !free {
        w = w.max(h * ASPECT);
        h = w / ASPECT;
    }
    let x = if end[0] < start[0] {
        start[0] - w
    } else {
        start[0]
    };
    let y = if end[1] < start[1] {
        start[1] - h
    } else {
        start[1]
    };
    [x, y, x + w, y + h]
}

/// Keeps scene numbers right across one edit. `AppState::commit` calls this. A scene that is new to
/// the document takes the next number. When a scene was added or removed the numbers are made 1 to
/// n again. Any other edit leaves the numbers as they are.
pub(super) fn settle(before: &Document, after: &mut Document) {
    let known: HashSet<&str> = before.elements.iter().map(|e| e.id.as_str()).collect();
    let scene_count = |d: &Document| d.elements.iter().filter(|e| e.kind == "scene").count();
    let added: Vec<usize> = after
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == "scene" && !known.contains(e.id.as_str()))
        .map(|(i, _)| i)
        .collect();
    if added.is_empty() && scene_count(before) == scene_count(after) {
        return;
    }
    let first = after
        .elements
        .iter()
        .filter(|e| e.kind == "scene" && known.contains(e.id.as_str()))
        .map(|e| e.scene.as_ref().map_or(0, |s| s.order))
        .max()
        .map_or(1, |max| max + 1);
    for (n, i) in added.into_iter().enumerate() {
        after.elements[i]
            .scene
            .get_or_insert_with(SceneSettings::default)
            .order = first + n as u32;
    }
    scenes::renumber(after);
}

impl AppState {
    /// Whether this element can be picked right now. See `can_pick_with`.
    pub fn can_pick(&self, e: &Element) -> bool {
        can_pick_with(self.scenes_layer, e)
    }

    /// The ids a region holds, leaving out scenes while the Scenes layer is off.
    pub fn pickable_ids_in(&self, document: &Document, rect: [f32; 4]) -> Vec<String> {
        ids_in(document, rect)
            .into_iter()
            .filter(|id| {
                document
                    .elements
                    .iter()
                    .find(|e| &e.id == id)
                    .is_some_and(|e| self.can_pick(e))
            })
            .collect()
    }

    /// The scene elements' ids in replay order: by number, then by document order.
    pub fn scene_ids(&self) -> Vec<String> {
        let mut found: Vec<(u32, usize, &str)> = self
            .store
            .document
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == "scene")
            .map(|(i, e)| (e.scene.as_ref().map_or(0, |s| s.order), i, e.id.as_str()))
            .collect();
        found.sort();
        found.into_iter().map(|(_, _, id)| id.to_owned()).collect()
    }

    /// The number the next scene takes. See `next_order`.
    pub fn next_scene_order(&self) -> u32 {
        next_order(&self.store.document)
    }

    /// Shows or hides the Scenes layer. Hiding it drops scenes from the selection, ends a rename of
    /// one and clears the suggestions. Nothing in the drawing changes.
    pub fn set_scenes_layer(&mut self, on: bool) {
        if self.scenes_layer == on {
            return;
        }
        self.scenes_layer = on;
        if on {
            self.status = "Scenes shown".into();
            return;
        }
        let scenes: HashSet<String> = self.scene_ids().into_iter().collect();
        self.selected.retain(|id| !scenes.contains(id));
        if self
            .renaming
            .as_ref()
            .is_some_and(|(id, _)| scenes.contains(id))
        {
            self.renaming = None;
        }
        self.scene_suggestions = None;
        if self.tool == Tool::Scene {
            self.tool = Tool::Select;
        }
        self.status = "Scenes hidden".into();
    }

    pub fn toggle_scenes_layer(&mut self) {
        let on = !self.scenes_layer;
        self.set_scenes_layer(on);
    }

    /// Ends a Scene-tool drag. A real drag adds a scene, a click adds nothing.
    pub(super) fn finish_scene(&mut self, start: Point, end: Point, free: bool) {
        self.tool = Tool::Select;
        let zoom = self.store.document.viewport.zoom;
        let dragged = (end[0] - start[0]).abs().max((end[1] - start[1]).abs()) * zoom;
        if dragged < MIN_DRAG {
            return;
        }
        self.add_scene(scene_rect(start, end, free));
    }

    /// Adds a scene over `rect` as one undo step, numbered after the others, selected, with the
    /// Scenes layer shown. Returns the new scene's id, or None when the edit was refused.
    pub fn add_scene(&mut self, rect: [f32; 4]) -> Option<String> {
        if self.modal != Modal::None {
            return None;
        }
        let order = next_order(&self.store.document);
        let element = new_scene(order, rect);
        let id = element.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(element);
        if !self.commit(next) {
            return None;
        }
        self.scenes_layer = true;
        self.selected = vec![id.clone()];
        self.status = format!("Scene {order} added");
        Some(id)
    }

    /// Make scene: the marked region becomes the next scene, exactly as marked. The region clears.
    pub fn make_scene_from_region(&mut self) {
        if self.gesture.is_some() {
            return;
        }
        let Some(rect) = self.region else {
            return;
        };
        if self.add_scene(rect).is_some() {
            self.region = None;
        }
    }

    /// Suggest scenes: groups the content and shows each group as a ghost. Nothing changes until
    /// Apply.
    pub fn suggest_scenes(&mut self) {
        if self.modal != Modal::None || self.gesture.is_some() {
            return;
        }
        let boxes = scenes::suggest(&self.store.document, ASPECT);
        if boxes.is_empty() {
            self.scene_suggestions = None;
            let has_content = self
                .store
                .document
                .elements
                .iter()
                .any(|e| !e.hidden && e.kind != "scene");
            self.status = if has_content && !self.scene_ids().is_empty() {
                "Everything is already in a scene".into()
            } else {
                "Nothing to suggest yet".into()
            };
            return;
        }
        self.status = format!("{} suggested scenes · Apply or Discard", boxes.len());
        self.scene_suggestions = Some(boxes);
    }

    /// Apply: the suggested scenes are appended, numbered after the others, as one undo step.
    pub fn apply_scene_suggestions(&mut self) {
        let Some(boxes) = self.scene_suggestions.take() else {
            return;
        };
        let first = next_order(&self.store.document);
        let mut next = self.store.document.clone();
        for (i, rect) in boxes.iter().enumerate() {
            next.elements.push(new_scene(first + i as u32, *rect));
        }
        if self.commit(next) {
            self.selected.clear();
            self.status = format!("Added {} scenes", boxes.len());
        } else {
            self.scene_suggestions = Some(boxes);
        }
    }

    /// Discard, or Escape: the suggested scenes go. Returns whether there were any to drop.
    pub fn discard_scene_suggestions(&mut self) -> bool {
        self.scene_suggestions.take().is_some()
    }

    /// Selects a scene and pans the canvas so it is in the middle. The zoom stays as it is.
    pub fn select_scene(&mut self, id: &str) {
        if self.modal != Modal::None || self.gesture.is_some() {
            return;
        }
        self.selected = vec![id.to_owned()];
        let Some((cx, cy)) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .map(|e| (e.x + e.w / 2.0, e.y + e.h / 2.0))
        else {
            return;
        };
        // Centre in the unobstructed rect, so the scene is not jumped to under a panel.
        self.center_on_world([cx, cy]);
        self.camera.snap_tile_zoom(&self.store.document.viewport);
    }

    /// Moves a scene one place up (-1) or down (+1) in the replay order. The numbers stay 1 to n.
    pub fn move_scene(&mut self, id: &str, by: isize) {
        let mut order = self.scene_ids();
        let Some(at) = order.iter().position(|x| x == id) else {
            return;
        };
        let to = at as isize + by;
        if to < 0 || to >= order.len() as isize {
            return;
        }
        order.swap(at, to as usize);
        let mut next = self.store.document.clone();
        for (rank, sid) in order.iter().enumerate() {
            if let Some(e) = next.elements.iter_mut().find(|e| &e.id == sid) {
                e.scene.get_or_insert_with(SceneSettings::default).order = rank as u32 + 1;
            }
        }
        scenes::renumber(&mut next);
        if self.commit(next) {
            self.status = format!("Scene moved to {}", to + 1);
        }
    }

    /// Cycles a scene's transition through Glide, Slide, Fade, and Cut.
    pub fn toggle_scene_transition(&mut self, id: &str) {
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let settings = e.scene.get_or_insert_with(SceneSettings::default);
        settings.transition = settings.transition.cycled();
        self.commit(next);
    }

    /// Lengthens (`steps` +1) or shortens (-1) a scene's hold between 0 and 30 seconds. The step
    /// is 0.2 s below 2 s, 0.5 s below 10 s and 1 s above, so long holds stay quick to set.
    pub fn step_scene_hold(&mut self, id: &str, steps: i32) {
        if steps == 0 {
            return;
        }
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let current = e
            .scene
            .as_ref()
            .and_then(|s| s.hold)
            .unwrap_or(DEFAULT_HOLD);
        let step = if current < 2.0 {
            0.2
        } else if current < 10.0 {
            0.5
        } else {
            1.0
        };
        let hold = ((current + step * steps as f32).clamp(0.0, MAX_HOLD) * 10.0).round() / 10.0;
        if (hold - current).abs() < 1e-6 {
            return;
        }
        e.scene.get_or_insert_with(SceneSettings::default).hold = Some(hold);
        self.commit(next);
    }

    /// Lengthens (`steps` +1) or shortens (-1) a scene's time on screen in Slides, from the time it
    /// shows now: its own, else the drawing's slide time. The step is 0.5 s below 10 s and 1 s above.
    /// The result stays within 0.5 to 120 seconds, so a step past either end changes nothing.
    pub fn step_scene_show_for(&mut self, id: &str, steps: i32) {
        if steps == 0 {
            return;
        }
        let mut next = self.store.document.clone();
        let default = scenes::slide_default(&next);
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let own = e.scene.as_ref().and_then(|s| s.show_for);
        let current = scenes::slide_seconds(own, None, default);
        let step = if current < 10.0 { 0.5 } else { 1.0 };
        let value = show_for_within(current + step * steps as f32);
        if (value - current).abs() < 1e-6 {
            return;
        }
        e.scene.get_or_insert_with(SceneSettings::default).show_for = Some(value);
        self.commit(next);
    }

    /// Gives a scene the drawing's slide time again, so the Show for field is empty. One step.
    pub fn reset_scene_show_for(&mut self, id: &str) {
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        if e.scene.as_ref().and_then(|s| s.show_for).is_none() {
            return;
        }
        if let Some(scene) = e.scene.as_mut() {
            scene.show_for = None;
        }
        self.commit(next);
    }

    /// Lengthens or shortens the drawing's slide time, the default for every scene without its
    /// own. Starts from the current default (five seconds when none is set). One undo step.
    pub fn step_slide_show_for(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        let mut next = self.store.document.clone();
        let current = scenes::slide_seconds(None, None, scenes::slide_default(&next));
        let step = if current < 10.0 { 0.5 } else { 1.0 };
        let value = show_for_within(current + step * steps as f32);
        if (value - current).abs() < 1e-6 {
            return;
        }
        next.meta
            .slides
            .get_or_insert_with(Default::default)
            .show_for = Some(value);
        self.commit(next);
    }

    /// Clears the drawing's slide time, so it is five seconds again. One undo step.
    pub fn reset_slide_show_for(&mut self) {
        let mut next = self.store.document.clone();
        let Some(slides) = next.meta.slides.as_mut() else {
            return;
        };
        if slides.show_for.is_none() {
            return;
        }
        slides.show_for = None;
        self.commit(next);
    }

    /// Cycles a scene's drawing speed through the presets. Steps +1 is faster, -1 slower. A
    /// natural 1.0 is stored as None so a default scene stays clean.
    pub fn step_scene_speed(&mut self, id: &str, steps: i32) {
        if steps == 0 {
            return;
        }
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let current = e.scene.as_ref().and_then(|s| s.speed).unwrap_or(1.0);
        let index = SPEEDS
            .iter()
            .position(|speed| (speed - current).abs() < 1e-4)
            .unwrap_or(2);
        let index = (index as i32 + steps).clamp(0, SPEEDS.len() as i32 - 1) as usize;
        let value = SPEEDS[index];
        let speed = (value != 1.0).then_some(value);
        if speed == e.scene.as_ref().and_then(|s| s.speed) {
            return;
        }
        e.scene.get_or_insert_with(SceneSettings::default).speed = speed;
        self.commit(next);
    }

    /// Sets (or clears, with blank text) one scene's speaker notes as one undo step. Notes are
    /// private authoring data: they live on the scene element, which is never painted or
    /// exported, and a presentation shows them only when the presenter turns them on.
    pub fn set_scene_notes(&mut self, id: &str, notes: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let trimmed = notes.trim();
        let value = (!trimmed.is_empty()).then(|| {
            trimmed
                .chars()
                .take(crate::scene::MAX_SCENE_NOTES)
                .collect::<String>()
        });
        let mut next = self.store.document.clone();
        let Some(e) = next
            .elements
            .iter_mut()
            .find(|e| e.id == id && e.kind == "scene")
        else {
            return;
        };
        let settings = e.scene.get_or_insert_with(SceneSettings::default);
        if settings.notes == value {
            return;
        }
        settings.notes = value;
        self.commit(next);
    }

    /// The notes a scene currently holds, when any.
    pub fn scene_notes(&self, id: &str) -> Option<String> {
        self.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.scene.as_ref())
            .and_then(|s| s.notes.clone())
            .filter(|n| !n.trim().is_empty())
    }

    /// Sets (or clears, with blank text) one scene's narration as one undo step. Narration is
    /// spoken in narrated videos and exported, unlike speaker notes.
    pub fn set_scene_narration(&mut self, id: &str, narration: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let trimmed = narration.trim();
        let value = (!trimmed.is_empty()).then(|| {
            trimmed
                .chars()
                .take(crate::scene::MAX_SCENE_NARRATION)
                .collect::<String>()
        });
        let mut next = self.store.document.clone();
        let Some(e) = next
            .elements
            .iter_mut()
            .find(|e| e.id == id && e.kind == "scene")
        else {
            return;
        };
        let settings = e.scene.get_or_insert_with(SceneSettings::default);
        if settings.narration == value {
            return;
        }
        settings.narration = value;
        self.commit(next);
    }

    /// The narration a scene currently holds, when any.
    pub fn scene_narration(&self, id: &str) -> Option<String> {
        self.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.scene.as_ref())
            .and_then(|s| s.narration.clone())
            .filter(|n| !n.trim().is_empty())
    }

    /// The drawing's narration settings, with defaults filled in.
    pub fn narration_settings(&self) -> NarrationSettings {
        self.store
            .document
            .meta
            .narration
            .clone()
            .unwrap_or_default()
    }

    /// Sets the drawing's voice id as one undo step; blank clears it to the engine default.
    pub fn set_narration_voice(&mut self, voice: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let trimmed = voice.trim();
        let value = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        let current = self
            .store
            .document
            .meta
            .narration
            .as_ref()
            .and_then(|n| n.voice.clone());
        if current == value {
            self.narration_edits.voice = rune::TextEdit::new(trimmed);
            return;
        }
        let mut next = self.store.document.clone();
        let settings = next
            .meta
            .narration
            .get_or_insert_with(NarrationSettings::default);
        settings.voice = value;
        if next.meta.narration.as_ref() == Some(&NarrationSettings::default()) {
            next.meta.narration = None;
        }
        self.commit(next);
        self.narration_edits.voice = rune::TextEdit::new(trimmed);
    }

    /// Sets the drawing's speaking rate as one undo step, kept within 0.5–2.0.
    pub fn set_narration_rate(&mut self, rate: f32) {
        if self.gesture.is_some() || self.modal != Modal::None || !rate.is_finite() {
            return;
        }
        let rate = rate.clamp(
            crate::scene::MIN_NARRATION_RATE,
            crate::scene::MAX_NARRATION_RATE,
        );
        let current = self
            .store
            .document
            .meta
            .narration
            .as_ref()
            .map_or(crate::scene::DEFAULT_NARRATION_RATE, |n| n.rate);
        if (current - rate).abs() < 1e-6 {
            return;
        }
        let mut next = self.store.document.clone();
        let settings = next
            .meta
            .narration
            .get_or_insert_with(NarrationSettings::default);
        settings.rate = rate;
        if next.meta.narration.as_ref() == Some(&NarrationSettings::default()) {
            next.meta.narration = None;
        }
        self.commit(next);
    }

    /// Opens Presentation settings previewing the selected scene when there is one, else the
    /// first, and starts its notes field. Window state only.
    pub fn open_presentation_settings(&mut self) {
        let id = self
            .selected
            .first()
            .filter(|id| {
                self.store
                    .document
                    .elements
                    .iter()
                    .any(|e| &e.id == *id && e.kind == "scene")
            })
            .cloned()
            .or_else(|| {
                scenes::scenes(&self.store.document)
                    .first()
                    .map(|sc| sc.id.clone())
            });
        match id {
            Some(id) => self.preview_scene_in_presentation(&id),
            None => {
                self.presentation_preview = None;
                self.scene_notes_edit = None;
                self.narration_edits.scene = None;
                self.sync_narration_voice_edit();
                self.popover = Some(super::Popover::PresentationSettings);
                self.refresh_presentation_voices();
            }
        }
    }

    /// Loads the drawing-level voice field from the document.
    fn sync_narration_voice_edit(&mut self) {
        let voice = self
            .store
            .document
            .meta
            .narration
            .as_ref()
            .and_then(|n| n.voice.clone())
            .unwrap_or_default();
        self.narration_edits.voice = rune::TextEdit::new(voice);
    }

    /// Shows a scene in the Presentation settings live preview (without changing the popover).
    pub fn select_presentation_preview(&mut self, id: &str) {
        self.presentation_motion = None;
        self.presentation_preview = Some(id.to_owned());
        let notes = self.scene_notes(id).unwrap_or_default();
        self.scene_notes_edit = Some((id.to_owned(), rune::TextEdit::new(notes)));
        let narration = self.scene_narration(id).unwrap_or_default();
        self.narration_edits.scene = Some((id.to_owned(), rune::TextEdit::new(narration)));
    }

    /// Saves the speaker-notes text currently being typed for its scene, as one undo step.
    pub fn save_scene_notes_edit(&mut self) {
        if let Some((id, edit)) = self.scene_notes_edit.as_ref() {
            let (id, text) = (id.clone(), edit.text.clone());
            self.set_scene_notes(&id, &text);
        }
    }

    /// Saves the narration text currently being typed for its scene, as one undo step.
    pub fn save_scene_narration_edit(&mut self) {
        if let Some((id, edit)) = self.narration_edits.scene.as_ref() {
            let (id, text) = (id.clone(), edit.text.clone());
            self.set_scene_narration(&id, &text);
        }
    }

    /// Saves the drawing-level voice field as one undo step.
    pub fn save_narration_voice_edit(&mut self) {
        let text = self.narration_edits.voice.text.clone();
        self.set_narration_voice(&text);
    }

    /// Copies a scene's speaker notes into its narration as one undo step. An explicit action:
    /// notes are never spoken implicitly.
    pub fn copy_notes_to_narration(&mut self, id: &str) {
        let Some(notes) = self.scene_notes(id) else {
            return;
        };
        self.set_scene_narration(id, &notes);
        let text: String = notes
            .trim()
            .chars()
            .take(crate::scene::MAX_SCENE_NARRATION)
            .collect();
        if self.presentation_preview.as_deref() == Some(id)
            || self
                .narration_edits
                .scene
                .as_ref()
                .is_some_and(|(eid, _)| eid == id)
        {
            self.narration_edits.scene = Some((id.to_owned(), rune::TextEdit::new(text)));
        }
    }

    /// Speaks the first narrated scene asynchronously through the configured voice engine, then
    /// plays the cached WAV with ffplay when it is installed (otherwise the status names the WAV).
    pub fn preview_narration_voice(&mut self) {
        self.start_narration_preview();
    }

    /// Opens the "Flows in this scene…" dialog for a scene. Window state only.
    pub fn open_scene_flows(&mut self, scene_id: &str) {
        if self.modal != Modal::None || self.gesture.is_some() {
            return;
        }
        if !self
            .store
            .document
            .elements
            .iter()
            .any(|e| e.id == scene_id && e.kind == "scene")
        {
            return;
        }
        self.scene_flows_for = Some(scene_id.to_owned());
        self.modal = Modal::SceneFlows;
    }

    /// Closes the scene's flow dialog. Window state only.
    pub fn close_scene_flows(&mut self) {
        if self.modal == Modal::SceneFlows {
            self.modal = Modal::None;
        }
        self.scene_flows_for = None;
    }

    /// Whether a connector's flow runs while `scene_id` is on screen. An empty `flow.scenes`
    /// list means every scene.
    pub fn flow_runs_in_scene(&self, connector_id: &str, scene_id: &str) -> bool {
        self.store
            .document
            .elements
            .iter()
            .find(|e| e.id == connector_id && crate::geometry::is_connector(e))
            .and_then(|e| e.style.flow.as_ref())
            .is_some_and(|flow| {
                flow.scenes.is_empty() || flow.scenes.iter().any(|id| id == scene_id)
            })
    }

    /// Adds or removes a flowing connector from one scene as one undo step, writing
    /// `flow.scenes`. An empty list means every scene, so excluding a flow from its last named
    /// scene is refused rather than silently turning it back on everywhere.
    pub fn toggle_flow_in_scene(&mut self, connector_id: &str, scene_id: &str) {
        if self.gesture.is_some() {
            return;
        }
        let scene_ids = self.scene_ids();
        if !scene_ids.iter().any(|id| id == scene_id) {
            return;
        }
        let mut next = self.store.document.clone();
        let Some(e) = next
            .elements
            .iter_mut()
            .find(|e| e.id == connector_id && !e.hidden && crate::geometry::is_connector(e))
        else {
            return;
        };
        let Some(flow) = e.style.flow.as_mut() else {
            return;
        };
        let member = flow.scenes.is_empty() || flow.scenes.iter().any(|id| id == scene_id);
        let message = if member {
            if flow.scenes.is_empty() {
                let others: Vec<String> = scene_ids
                    .iter()
                    .filter(|id| id.as_str() != scene_id)
                    .cloned()
                    .collect();
                if others.is_empty() {
                    self.status =
                        "A flow always runs in at least one scene; turn its flow off in the style panel"
                            .into();
                    return;
                }
                if others.len() > 64 {
                    self.status = "A flow can name at most 64 scenes".into();
                    return;
                }
                flow.scenes = others;
            } else {
                flow.scenes.retain(|id| id != scene_id);
                if flow.scenes.is_empty() {
                    self.status =
                        "A flow always runs in at least one scene; turn its flow off in the style panel"
                            .into();
                    return;
                }
            }
            "Flow excluded from this scene"
        } else {
            if flow.scenes.len() >= 64 {
                self.status = "A flow can name at most 64 scenes".into();
                return;
            }
            flow.scenes.push(scene_id.to_owned());
            "Flow runs in this scene"
        };
        e.author.get_or_insert(crate::scene::Author::User);
        if self.commit(next) {
            self.status = message.into();
        }
    }

    /// Whether an element's effect runs while `scene_id` is on screen. An empty `effect.scenes`
    /// list means every scene.
    pub fn effect_runs_in_scene(&self, element_id: &str, scene_id: &str) -> bool {
        self.store
            .document
            .elements
            .iter()
            .find(|e| e.id == element_id && e.kind != "scene")
            .and_then(|e| e.style.effect.as_ref())
            .is_some_and(|effect| {
                effect.scenes.is_empty() || effect.scenes.iter().any(|id| id == scene_id)
            })
    }

    /// Adds or removes an element's effect from one scene as one undo step, writing
    /// `effect.scenes`.
    pub fn toggle_effect_in_scene(&mut self, element_id: &str, scene_id: &str) {
        if self.gesture.is_some() {
            return;
        }
        let scene_ids = self.scene_ids();
        if !scene_ids.iter().any(|id| id == scene_id) {
            return;
        }
        let mut next = self.store.document.clone();
        let Some(e) = next
            .elements
            .iter_mut()
            .find(|e| e.id == element_id && !e.hidden && e.kind != "scene")
        else {
            return;
        };
        let Some(effect) = e.style.effect.as_mut() else {
            return;
        };
        let member = effect.scenes.is_empty() || effect.scenes.iter().any(|id| id == scene_id);
        let message = if member {
            if effect.scenes.is_empty() {
                let others: Vec<String> = scene_ids
                    .iter()
                    .filter(|id| id.as_str() != scene_id)
                    .cloned()
                    .collect();
                if others.is_empty() {
                    self.status =
                        "An effect always runs in at least one scene; turn it off in the style panel"
                            .into();
                    return;
                }
                if others.len() > 64 {
                    self.status = "An effect can name at most 64 scenes".into();
                    return;
                }
                effect.scenes = others;
            } else {
                effect.scenes.retain(|id| id != scene_id);
                if effect.scenes.is_empty() {
                    self.status =
                        "An effect always runs in at least one scene; turn it off in the style panel"
                            .into();
                    return;
                }
            }
            "Effect excluded from this scene"
        } else {
            if effect.scenes.len() >= 64 {
                self.status = "An effect can name at most 64 scenes".into();
                return;
            }
            effect.scenes.push(scene_id.to_owned());
            "Effect runs in this scene"
        };
        e.author.get_or_insert(crate::scene::Author::User);
        if self.commit(next) {
            self.status = message.into();
        }
    }

    /// Opens the Presentation settings popover previewing the given scene, and starts its notes
    /// field from what the scene holds. Window state only.
    pub fn preview_scene_in_presentation(&mut self, id: &str) {
        self.presentation_motion = None;
        self.presentation_preview = Some(id.to_owned());
        let notes = self.scene_notes(id).unwrap_or_default();
        self.scene_notes_edit = Some((id.to_owned(), rune::TextEdit::new(notes)));
        let narration = self.scene_narration(id).unwrap_or_default();
        self.narration_edits.scene = Some((id.to_owned(), rune::TextEdit::new(narration)));
        self.sync_narration_voice_edit();
        self.popover = Some(super::Popover::PresentationSettings);
        self.refresh_presentation_voices();
    }

    /// Deletes a scene. The scenes after it move up one number.
    pub fn delete_scene(&mut self, id: &str) {
        if self.modal != Modal::None || self.gesture.is_some() {
            return;
        }
        self.selected = vec![id.to_owned()];
        self.delete_selected();
    }
}

/// A slide time kept within the 0.5 to 120 seconds a slide may take, to a tenth of a second.
fn show_for_within(seconds: f32) -> f32 {
    (seconds.clamp(scenes::MIN_SHOW_FOR, scenes::MAX_SHOW_FOR) * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rect_at, state};

    fn scene(id: &str, order: u32, x: f32, y: f32) -> Element {
        let mut e = new_scene(order, [x, y, x + 160.0, y + 100.0]);
        e.id = id.into();
        e
    }

    fn orders(d: &Document) -> Vec<(String, u32)> {
        let mut out: Vec<(String, u32)> = d
            .elements
            .iter()
            .filter(|e| e.kind == "scene")
            .map(|e| (e.id.clone(), e.scene.as_ref().unwrap().order))
            .collect();
        out.sort_by_key(|(_, order)| *order);
        out
    }

    #[test]
    fn a_drag_snaps_to_sixteen_by_ten_unless_it_is_free() {
        let snapped = scene_rect([100.0, 100.0], [400.0, 130.0], false);
        // 300 wide, so 187.5 tall at 16:10.
        assert_eq!(snapped, [100.0, 100.0, 400.0, 287.5]);
        let free = scene_rect([100.0, 100.0], [400.0, 130.0], true);
        assert_eq!(free, [100.0, 100.0, 400.0, 130.0]);
    }

    #[test]
    fn a_drag_up_and_left_keeps_its_starting_corner() {
        let r = scene_rect([400.0, 350.0], [100.0, 300.0], false);
        // Dragged left and up, the start corner (400, 350) stays put; 300 wide, 187.5 tall.
        assert_eq!(r, [100.0, 162.5, 400.0, 350.0]);
    }

    #[test]
    fn settle_gives_a_new_scene_the_next_number_and_renumbers_after_a_delete() {
        let before = Document {
            elements: vec![scene("a", 1, 0.0, 0.0), scene("b", 2, 300.0, 0.0)],
            ..Document::default()
        };
        let mut added = before.clone();
        added.elements.push(scene("c", 9, 600.0, 0.0));
        settle(&before, &mut added);
        assert_eq!(
            orders(&added),
            [("a".into(), 1), ("b".into(), 2), ("c".into(), 3)]
        );

        let mut deleted = before.clone();
        deleted.elements.remove(0);
        settle(&before, &mut deleted);
        assert_eq!(orders(&deleted), [("b".into(), 1)]);
    }

    #[test]
    fn settle_leaves_numbers_alone_when_no_scene_came_or_went() {
        let before = Document {
            elements: vec![scene("a", 4, 0.0, 0.0), scene("b", 7, 300.0, 0.0)],
            ..Document::default()
        };
        let mut edited = before.clone();
        edited.elements[0].x = 50.0;
        settle(&before, &mut edited);
        assert_eq!(orders(&edited), [("a".into(), 4), ("b".into(), 7)]);
    }

    #[test]
    fn a_scene_is_pickable_only_while_the_layer_is_shown() {
        let mut s = state();
        s.store.document.elements.push(scene("s", 1, 0.0, 0.0));
        assert!(!s.can_pick(&s.store.document.elements[0].clone()));
        s.scenes_layer = true;
        assert!(s.can_pick(&s.store.document.elements[0].clone()));
    }

    #[test]
    fn hiding_the_layer_drops_scenes_from_the_selection_but_keeps_shapes() {
        let mut s = state();
        s.scenes_layer = true;
        s.store.document.elements.push(rect_at("box", 0.0, 0.0));
        s.store.document.elements.push(scene("s", 1, 0.0, 0.0));
        s.selected = vec!["box".into(), "s".into()];
        s.set_scenes_layer(false);
        assert_eq!(s.selected, ["box"]);
    }

    #[test]
    fn a_new_scene_takes_the_next_number_and_is_one_undo_step() {
        let mut s = state();
        s.store.document.elements.push(scene("a", 1, 0.0, 0.0));
        let before = s.store.document.clone();
        let id = s.add_scene([400.0, 0.0, 800.0, 250.0]).expect("added");
        assert!(s.scenes_layer, "adding a scene shows the layer");
        assert_eq!(s.selected, std::slice::from_ref(&id));
        assert_eq!(
            orders(&s.store.document),
            [("a".into(), 1), (id.clone(), 2)]
        );
        s.undo(false);
        assert_eq!(s.store.document, before, "one undo removes it");
    }

    #[test]
    fn delete_scene_renumbers_the_scenes_after_it() {
        let mut s = state();
        for (id, order, x) in [("a", 1, 0.0), ("b", 2, 300.0), ("c", 3, 600.0)] {
            s.store.document.elements.push(scene(id, order, x, 0.0));
        }
        s.delete_scene("b");
        assert_eq!(
            orders(&s.store.document),
            [("a".into(), 1), ("c".into(), 2)]
        );
    }

    #[test]
    fn moving_a_scene_swaps_its_number_with_the_neighbour() {
        let mut s = state();
        for (id, order, x) in [("a", 1, 0.0), ("b", 2, 300.0), ("c", 3, 600.0)] {
            s.store.document.elements.push(scene(id, order, x, 0.0));
        }
        s.move_scene("c", -1);
        assert_eq!(s.scene_ids(), ["a", "c", "b"]);
        assert_eq!(
            orders(&s.store.document),
            [("a".into(), 1), ("c".into(), 2), ("b".into(), 3)]
        );
        s.move_scene("a", -1);
        assert_eq!(s.scene_ids(), ["a", "c", "b"], "the first cannot move up");
    }

    #[test]
    fn hold_steps_adapt_and_stay_within_zero_and_thirty() {
        let mut s = state();
        s.store.document.elements.push(scene("a", 1, 0.0, 0.0));
        s.step_scene_hold("a", 1);
        let hold = |s: &AppState| s.store.document.elements[0].scene.as_ref().unwrap().hold;
        assert_eq!(hold(&s), Some(0.8));
        // From 2 s the step becomes 0.5 s, and from 10 s it becomes 1 s.
        s.step_scene_hold("a", 6);
        assert_eq!(hold(&s), Some(2.0));
        s.step_scene_hold("a", 1);
        assert_eq!(hold(&s), Some(2.5));
        for _ in 0..100 {
            s.step_scene_hold("a", 1);
        }
        assert_eq!(hold(&s), Some(30.0));
        for _ in 0..200 {
            s.step_scene_hold("a", -1);
        }
        assert_eq!(hold(&s), Some(0.0));
    }

    #[test]
    fn speed_steps_cycle_the_presets_and_store_natural_as_unset() {
        let mut s = state();
        s.store.document.elements.push(scene("a", 1, 0.0, 0.0));
        let speed = |s: &AppState| s.store.document.elements[0].scene.as_ref().unwrap().speed;
        assert_eq!(speed(&s), None);
        s.step_scene_speed("a", 1);
        assert_eq!(speed(&s), Some(1.5));
        s.step_scene_speed("a", 1);
        assert_eq!(speed(&s), Some(2.0));
        for _ in 0..10 {
            s.step_scene_speed("a", 1);
        }
        assert_eq!(speed(&s), Some(4.0));
        for _ in 0..10 {
            s.step_scene_speed("a", -1);
        }
        assert_eq!(speed(&s), Some(0.5));
        s.step_scene_speed("a", 2);
        assert_eq!(speed(&s), None, "1.0 stores as None");
        s.step_scene_speed("a", 1);
        s.step_scene_speed("a", -1);
        assert_eq!(speed(&s), None, "1.0 stores as None");
    }

    #[test]
    fn transition_switches_between_glide_and_cut() {
        let mut s = state();
        s.store.document.elements.push(scene("a", 1, 0.0, 0.0));
        s.toggle_scene_transition("a");
        assert_eq!(
            s.store.document.elements[0]
                .scene
                .as_ref()
                .unwrap()
                .transition,
            Transition::Cut
        );
    }

    #[test]
    fn a_duplicated_scene_gets_the_next_number() {
        let mut s = state();
        s.store.document.elements.push(scene("a", 1, 0.0, 0.0));
        s.selected = vec!["a".into()];
        s.duplicate_selected();
        let order = orders(&s.store.document);
        assert_eq!(order.len(), 2);
        assert_eq!(order[0], ("a".into(), 1));
        assert_eq!(order[1].1, 2);
    }

    #[test]
    fn suggestions_change_nothing_until_applied_and_discard_leaves_the_document() {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 0.0, 0.0));
        s.store.document.elements.push(rect_at("b", 900.0, 0.0));
        let before = s.store.document.clone();
        s.suggest_scenes();
        assert_eq!(
            s.store.document, before,
            "suggesting does not change the drawing"
        );
        assert_eq!(s.scene_suggestions.as_ref().map(Vec::len), Some(2));
        assert!(s.discard_scene_suggestions());
        assert_eq!(
            s.store.document, before,
            "discarding leaves the drawing as it was"
        );

        s.suggest_scenes();
        s.apply_scene_suggestions();
        assert_eq!(orders(&s.store.document).len(), 2);
        s.undo(false);
        assert_eq!(s.store.document, before, "applying is one undo step");
    }

    #[test]
    fn suggesting_after_a_scene_exists_adds_only_the_uncovered_content() {
        let mut s = state();
        s.store.document.elements.push(scene("s1", 1, 0.0, 0.0));
        // Inside Scene 1 ([0, 0, 160, 100]): its centre is (100, 70).
        s.store
            .document
            .elements
            .push(rect_at("inside", 20.0, 20.0));
        // Outside Scene 1: new content of its own.
        s.store
            .document
            .elements
            .push(rect_at("outside", 400.0, 0.0));
        let scene_one = s.store.document.elements[0].clone();

        s.suggest_scenes();
        assert_eq!(
            s.scene_suggestions.as_ref().map(Vec::len),
            Some(1),
            "only the uncovered content is suggested"
        );
        s.apply_scene_suggestions();

        let order = orders(&s.store.document);
        assert_eq!(order.len(), 2);
        assert_eq!(order[0], ("s1".into(), 1));
        assert_eq!(order[1].1, 2, "the new scene takes the next number");
        assert_eq!(
            s.store.document.elements[0], scene_one,
            "Scene 1 is untouched"
        );
        let added = &s.store.document.elements[3];
        assert_eq!(added.kind, "scene");
        assert!(added.x <= 400.0 && added.x + added.w >= 560.0);
    }

    #[test]
    fn suggesting_when_everything_is_in_a_scene_says_so() {
        let mut s = state();
        s.store.document.elements.push(scene("s1", 1, 0.0, 0.0));
        s.store
            .document
            .elements
            .push(rect_at("inside", 20.0, 20.0));
        s.suggest_scenes();
        assert!(s.scene_suggestions.is_none());
        assert_eq!(s.status, "Everything is already in a scene");
    }

    #[test]
    fn narration_is_explicit_and_copy_from_notes_is_one_undo_step() {
        let mut s = state();
        let mut e = scene("a", 1, 0.0, 0.0);
        e.scene.as_mut().unwrap().notes = Some("Opening line".into());
        s.store.document.elements.push(e);
        s.open_presentation_settings();
        // Notes are never spoken implicitly.
        assert_eq!(s.scene_narration("a"), None);
        assert_eq!(
            s.narration_edits.scene.as_ref().map(|(id, _)| id.as_str()),
            Some("a")
        );
        s.narration_edits.scene.as_mut().unwrap().1 = rune::TextEdit::new("  Spoken line  ");
        s.save_scene_narration_edit();
        assert_eq!(s.scene_narration("a").as_deref(), Some("Spoken line"));
        s.run(crate::app::Command::Undo, &mut rune::Tx::default());
        assert_eq!(s.scene_narration("a"), None);
        s.run(crate::app::Command::Redo, &mut rune::Tx::default());
        assert_eq!(s.scene_narration("a").as_deref(), Some("Spoken line"));
        // Copy from notes is one explicit undo step.
        s.copy_notes_to_narration("a");
        assert_eq!(s.scene_narration("a").as_deref(), Some("Opening line"));
        assert_eq!(
            s.narration_edits.scene.as_ref().unwrap().1.text,
            "Opening line"
        );
        s.run(crate::app::Command::Undo, &mut rune::Tx::default());
        assert_eq!(s.scene_narration("a").as_deref(), Some("Spoken line"));
        s.set_scene_narration("a", "   ");
        assert_eq!(s.scene_narration("a"), None);
        // A scene without notes copies nothing.
        s.set_scene_notes("a", "");
        s.set_scene_narration("a", "Keep this");
        s.copy_notes_to_narration("a");
        assert_eq!(s.scene_narration("a").as_deref(), Some("Keep this"));
    }

    #[test]
    fn narration_voice_and_rate_are_one_undo_step_each() {
        let mut s = state();
        s.store.document.elements.push(scene("a", 1, 0.0, 0.0));
        s.open_presentation_settings();
        assert_eq!(s.narration_settings(), NarrationSettings::default());
        s.set_narration_voice("  af_heart  ");
        assert_eq!(s.narration_settings().voice.as_deref(), Some("af_heart"));
        assert_eq!(s.narration_edits.voice.text, "af_heart");
        s.run(crate::app::Command::Undo, &mut rune::Tx::default());
        assert_eq!(s.narration_settings().voice, None);
        assert!(s.store.document.meta.narration.is_none());
        s.run(crate::app::Command::Redo, &mut rune::Tx::default());
        assert_eq!(s.narration_settings().voice.as_deref(), Some("af_heart"));

        s.set_narration_rate(1.15);
        assert!((s.narration_settings().rate - 1.15).abs() < 1e-5);
        s.run(crate::app::Command::Undo, &mut rune::Tx::default());
        assert_eq!(s.narration_settings().rate, 1.0);
        assert_eq!(s.narration_settings().voice.as_deref(), Some("af_heart"));
        // Out-of-range rates are clamped, not stored.
        s.set_narration_rate(99.0);
        assert_eq!(s.narration_settings().rate, 2.0);
        s.set_narration_voice("");
        assert_eq!(s.narration_settings().voice, None);
        assert_eq!(s.narration_settings().rate, 2.0);
        // The preview reports the missing engine rather than pretending to speak.
        s.preview_narration_voice();
        assert!(s.status.contains("Add narration"), "{}", s.status);
        s.set_scene_narration("a", "Hello");
        s.preview_narration_voice();
        assert!(s.status.contains("voice engine"), "{}", s.status);
    }

    #[test]
    fn make_scene_uses_the_marked_region_exactly_and_clears_it() {
        let mut s = state();
        s.region = Some([10.0, 20.0, 330.0, 220.0]);
        s.make_scene_from_region();
        let e = &s.store.document.elements[0];
        assert_eq!([e.x, e.y, e.x + e.w, e.y + e.h], [10.0, 20.0, 330.0, 220.0]);
        assert!(s.region.is_none());
        assert!(s.scenes_layer);
    }
}
