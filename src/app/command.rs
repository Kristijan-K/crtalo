//! A minimal stand-in for the editor's command model (`Tool`, `Command`, `Defaults`,
//! `AppState::run`, `AppState::can`), until `feat/next-editor` publishes
//! `src/app/command.rs`. This file is expected to be replaced by a merge from that branch;
//! keep the names so call sites do not need to change.
use super::{AppState, Modal};
use crate::scene::{Brush, Document, Hand, Style};

/// Per-tool defaults, applied to a new element when nothing is selected.
#[derive(Clone, Debug, PartialEq)]
pub struct Defaults {
    pub style: Style,
    pub brush: Brush,
    pub hand: Hand,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            style: Style::default(),
            brush: Brush::Ink,
            hand: Hand::Sketch,
        }
    }
}

/// Structural commands that do not need a gesture, a gesture gesture or the clipboard: they act
/// on the current selection (or are always available) and commit at most once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Undo,
    Redo,
    Delete,
    BringToFront,
    BringForward,
    SendBackward,
    SendToBack,
    Lock,
    Unlock,
    Hide,
    Show,
}

impl AppState {
    /// Whether `command` would do anything right now; drives both button/menu disabling and
    /// which context-menu rows to show.
    pub fn can(&self, command: Command) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        let selected = || {
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id))
        };
        match command {
            Command::Undo => self.store.can_undo(),
            Command::Redo => self.store.can_redo(),
            Command::Delete => !self.selected.is_empty(),
            Command::BringToFront | Command::SendToBack => !self.selected.is_empty()
                && self.store.document.elements.len() > self.selected.len(),
            Command::BringForward => self.can_reorder(1),
            Command::SendBackward => self.can_reorder(-1),
            Command::Lock => selected().any(|e| !e.locked),
            Command::Unlock => selected().any(|e| e.locked),
            Command::Hide => selected().any(|e| !e.hidden),
            Command::Show => selected().any(|e| e.hidden),
        }
    }

    /// Runs `command`, committing at most once.
    pub fn run(&mut self, command: Command) {
        if !self.can(command) {
            return;
        }
        match command {
            Command::Undo => self.undo(false),
            Command::Redo => self.undo(true),
            Command::Delete => self.delete_selected(),
            Command::BringToFront => self.reorder_selected(ReorderTo::Front),
            Command::SendToBack => self.reorder_selected(ReorderTo::Back),
            Command::BringForward => self.reorder_selected(ReorderTo::By(1)),
            Command::SendBackward => self.reorder_selected(ReorderTo::By(-1)),
            Command::Lock => self.set_selected_flag(|e| e.locked = true),
            Command::Unlock => self.set_selected_flag(|e| e.locked = false),
            Command::Hide => self.set_selected_flag(|e| e.hidden = true),
            Command::Show => self.set_selected_flag(|e| e.hidden = false),
        }
    }
}

pub(super) enum ReorderTo {
    Front,
    Back,
    By(i32),
}

impl AppState {
    fn can_reorder(&self, delta: i32) -> bool {
        if self.selected.is_empty() {
            return false;
        }
        let ids = &self.selected;
        let elements = &self.store.document.elements;
        if delta > 0 {
            elements
                .iter()
                .enumerate()
                .rev()
                .any(|(i, e)| ids.contains(&e.id) && i + 1 < elements.len())
        } else {
            elements
                .iter()
                .enumerate()
                .any(|(i, e)| ids.contains(&e.id) && i > 0)
        }
    }

    fn set_selected_flag(&mut self, mut apply: impl FnMut(&mut crate::scene::Element)) {
        let mut next = self.store.document.clone();
        for e in &mut next.elements {
            if self.selected.contains(&e.id) {
                apply(e);
            }
        }
        self.commit(next);
    }

    pub(super) fn reorder_selected(&mut self, to: ReorderTo) {
        if self.selected.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        reorder(&mut next, &self.selected, to);
        self.commit(next);
    }

    /// Locks or hides a single element by id, regardless of the current selection: the layer
    /// list's row toggles act on their own row, not on whatever else is selected.
    pub fn toggle_lock(&mut self, id: &str) {
        let mut next = self.store.document.clone();
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            e.locked = !e.locked;
        }
        self.commit(next);
    }

    pub fn toggle_hide(&mut self, id: &str) {
        let mut next = self.store.document.clone();
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            e.hidden = !e.hidden;
        }
        self.commit(next);
    }
}

/// Moves the selected elements within painting order, keeping their relative order.
pub(super) fn reorder(document: &mut Document, ids: &[String], to: ReorderTo) {
    let elements = &mut document.elements;
    let picked: Vec<_> = elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .cloned()
        .collect();
    if picked.is_empty() {
        return;
    }
    match to {
        ReorderTo::Front => {
            elements.retain(|e| !ids.contains(&e.id));
            elements.extend(picked);
        }
        ReorderTo::Back => {
            elements.retain(|e| !ids.contains(&e.id));
            for (i, e) in picked.into_iter().enumerate() {
                elements.insert(i, e);
            }
        }
        ReorderTo::By(delta) => {
            let positions: Vec<usize> = elements
                .iter()
                .enumerate()
                .filter(|(_, e)| ids.contains(&e.id))
                .map(|(i, _)| i)
                .collect();
            let order = if delta > 0 {
                positions.iter().rev().copied().collect::<Vec<_>>()
            } else {
                positions.clone()
            };
            for i in order {
                let j = if delta > 0 { i + 1 } else { i.wrapping_sub(1) };
                if j < elements.len() && !ids.contains(&elements[j].id) {
                    elements.swap(i, j);
                }
            }
        }
    }
}
