//! The structured timeline editor: add, rename and remove lanes, tracks and events without
//! replacing the whole source. Every change goes through the same statement engine as the
//! timeline_edit MCP tool, so ids, box, style and arrows bound to milestones stay as they are.
use super::{AppState, Modal};
use crate::timeline;
use crate::timeline_source::{self, Op};
use rune::TextEdit;

/// The part of the source the form is changing. An event names its current 1-based source line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Lane(String),
    Track(String),
    Event { line: usize },
}

/// The editor's form fields and the pending edit. Kept in the app so typing survives redraws.
pub struct TimelineEditor {
    pub lane_id: TextEdit,
    pub lane_label: TextEdit,
    pub track_id: TextEdit,
    pub track_label: TextEdit,
    pub track_colour: TextEdit,
    pub statement: TextEdit,
    pub target: Option<Target>,
    /// Why the last change was refused, shown in the editor.
    pub error: Option<String>,
    /// What the last change did, shown in the editor.
    pub message: Option<String>,
}

impl Default for TimelineEditor {
    fn default() -> Self {
        Self {
            lane_id: TextEdit::new(""),
            lane_label: TextEdit::new(""),
            track_id: TextEdit::new(""),
            track_label: TextEdit::new(""),
            track_colour: TextEdit::new(""),
            statement: TextEdit::new(""),
            target: None,
            error: None,
            message: None,
        }
    }
}

impl TimelineEditor {
    fn blur(&mut self) {
        self.lane_id.focused = false;
        self.lane_label.focused = false;
        self.track_id.focused = false;
        self.track_label.focused = false;
        self.track_colour.focused = false;
        self.statement.focused = false;
    }
}

fn trimmed(edit: &TextEdit) -> String {
    edit.text.trim().to_owned()
}

impl AppState {
    /// The single selected timeline, if exactly one timeline is selected.
    pub fn selected_timeline(&self) -> Option<&crate::scene::Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && e.kind == "timeline")
    }

    fn timeline_source_text(&self) -> Result<(String, String), String> {
        let e = self
            .selected_timeline()
            .ok_or_else(|| "Select one timeline to edit it.".to_owned())?;
        if e.locked {
            return Err("This timeline is locked; unlock it first.".to_owned());
        }
        let source = e
            .timeline
            .as_ref()
            .map(|t| t.text.clone())
            .ok_or_else(|| "This element has no timeline source.".to_owned())?;
        Ok((e.id.clone(), source))
    }

    /// Opens the structured editor for the selected timeline.
    pub fn open_timeline_edit(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Err(error) = self.timeline_source_text() {
            self.error = Some(error);
            return;
        }
        self.timeline_edit = TimelineEditor::default();
        self.modal = Modal::Timeline;
        self.context_menu = None;
    }

    /// Closes the structured editor. The source is untouched.
    pub fn close_timeline_edit(&mut self) {
        self.timeline_edit.blur();
        self.timeline_edit = TimelineEditor::default();
        self.modal = Modal::None;
    }

    /// Leaves the structured editor for the whole-source editor, at the same timeline.
    pub fn edit_timeline_source(&mut self) {
        let Ok((id, source)) = self.timeline_source_text() else {
            self.timeline_edit.error = Some("Select one unlocked timeline to edit it.".into());
            return;
        };
        self.close_timeline_edit();
        self.edit_id = Some(id.clone());
        self.draft_text = None;
        self.edit = TextEdit::new(source);
        self.edit.focused = true;
        self.selected = vec![id];
        self.modal = Modal::Text;
    }

    /// Applies timeline steps to the selected timeline as one undoable edit.
    fn apply_timeline_ops(&mut self, ops: Vec<Op>) -> Result<(), String> {
        let (id, current) = self.timeline_source_text()?;
        let next_source = timeline_source::apply(&current, &ops)?;
        let before = timeline::mark_ids(&current);
        let after = timeline::mark_ids(&next_source);
        for mark in before.difference(&after) {
            match timeline::attached_to(&self.store.document, &id, mark) {
                Some(timeline::Attachment::Arrow(arrow)) => {
                    return Err(format!(
                        "milestone @{mark} is the end of arrow {arrow}; keep that milestone, or detach the arrow first"
                    ));
                }
                Some(timeline::Attachment::Pin(pin)) => {
                    return Err(format!(
                        "milestone @{mark} has pin {pin} on it; keep that milestone, or move the pin first"
                    ));
                }
                None => {}
            }
        }
        let mut next = self.store.document.clone();
        let Some(element) = next.elements.iter_mut().find(|e| e.id == id) else {
            return Err("The timeline no longer exists.".into());
        };
        let Some(data) = element.timeline.as_mut() else {
            return Err("This element has no timeline source.".into());
        };
        data.text = next_source;
        if !self.commit(next) {
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| "The timeline could not be saved.".into()));
        }
        Ok(())
    }

    fn applied(&mut self, what: &str) {
        self.timeline_edit.target = None;
        self.timeline_edit.error = None;
        self.timeline_edit.message = Some(what.to_owned());
    }

    fn refused(&mut self, error: String) {
        self.timeline_edit.error = Some(error);
        self.timeline_edit.message = None;
    }

    /// Starts editing a lane's label. Its id stays fixed, because events name it.
    pub fn timeline_edit_lane(&mut self, id: &str) {
        let Ok((_, source)) = self.timeline_source_text() else {
            self.refused("Select one unlocked timeline to edit it.".into());
            return;
        };
        let Ok(tl) = timeline::parse(&source) else {
            self.refused("The source has an error; use Edit source to fix it first.".into());
            return;
        };
        let Some(lane) = tl.lanes.iter().find(|lane| lane.id == id) else {
            self.refused(format!("there is no lane {id}"));
            return;
        };
        self.timeline_edit.lane_id = TextEdit::new(id);
        self.timeline_edit.lane_label = TextEdit::new(lane.label.clone());
        self.timeline_edit.target = Some(Target::Lane(id.to_owned()));
        self.timeline_edit.error = None;
        self.timeline_edit.message = None;
    }

    /// Adds a lane, or saves the one being edited.
    pub fn timeline_lane_save(&mut self) {
        let label = trimmed(&self.timeline_edit.lane_label);
        let op = match self.timeline_edit.target.clone() {
            Some(Target::Lane(id)) => Op::SetLane {
                id,
                label: Some(label),
            },
            Some(_) => {
                self.refused("Finish the other edit first.".into());
                return;
            }
            None => {
                let id = trimmed(&self.timeline_edit.lane_id);
                if id.is_empty() {
                    self.refused("Give the lane an id, such as home.".into());
                    return;
                }
                Op::AddLane { id, label }
            }
        };
        let what = match &op {
            Op::SetLane { id, .. } => format!("Saved lane {id}."),
            Op::AddLane { id, .. } => format!("Added lane {id}."),
            _ => String::new(),
        };
        match self.apply_timeline_ops(vec![op]) {
            Ok(()) => {
                self.timeline_edit.lane_id = TextEdit::new("");
                self.timeline_edit.lane_label = TextEdit::new("");
                self.applied(&what);
            }
            Err(error) => self.refused(error),
        }
    }

    pub fn timeline_lane_remove(&mut self, id: &str) {
        match self.apply_timeline_ops(vec![Op::RemoveLane { id: id.to_owned() }]) {
            Ok(()) => {
                if matches!(&self.timeline_edit.target, Some(Target::Lane(old)) if old == id) {
                    self.timeline_edit.target = None;
                }
                self.applied(&format!("Removed lane {id}."));
            }
            Err(error) => self.refused(error),
        }
    }

    pub fn timeline_edit_track(&mut self, id: &str) {
        let Ok((_, source)) = self.timeline_source_text() else {
            self.refused("Select one unlocked timeline to edit it.".into());
            return;
        };
        let Ok(tl) = timeline::parse(&source) else {
            self.refused("The source has an error; use Edit source to fix it first.".into());
            return;
        };
        let Some(track) = tl.tracks.iter().find(|track| track.id == id) else {
            self.refused(format!("there is no track {id}"));
            return;
        };
        self.timeline_edit.track_id = TextEdit::new(id);
        self.timeline_edit.track_label = TextEdit::new(track.label.clone());
        self.timeline_edit.track_colour = TextEdit::new(track.colour.clone());
        self.timeline_edit.target = Some(Target::Track(id.to_owned()));
        self.timeline_edit.error = None;
        self.timeline_edit.message = None;
    }

    /// Adds a track, or saves the one being edited. An unchanged colour is kept.
    pub fn timeline_track_save(&mut self) {
        let label = trimmed(&self.timeline_edit.track_label);
        let colour = trimmed(&self.timeline_edit.track_colour);
        let colour = (!colour.is_empty()).then_some(colour);
        let op = match self.timeline_edit.target.clone() {
            Some(Target::Track(id)) => Op::SetTrack {
                id,
                colour,
                label: Some(label),
            },
            Some(_) => {
                self.refused("Finish the other edit first.".into());
                return;
            }
            None => {
                let id = trimmed(&self.timeline_edit.track_id);
                if id.is_empty() {
                    self.refused("Give the track an id, such as ana.".into());
                    return;
                }
                Op::AddTrack { id, colour, label }
            }
        };
        let what = match &op {
            Op::SetTrack { id, .. } => format!("Saved track {id}."),
            Op::AddTrack { id, .. } => format!("Added track {id}."),
            _ => String::new(),
        };
        match self.apply_timeline_ops(vec![op]) {
            Ok(()) => {
                self.timeline_edit.track_id = TextEdit::new("");
                self.timeline_edit.track_label = TextEdit::new("");
                self.timeline_edit.track_colour = TextEdit::new("");
                self.applied(&what);
            }
            Err(error) => self.refused(error),
        }
    }

    pub fn timeline_track_remove(&mut self, id: &str) {
        match self.apply_timeline_ops(vec![Op::RemoveTrack { id: id.to_owned() }]) {
            Ok(()) => {
                if matches!(&self.timeline_edit.target, Some(Target::Track(old)) if old == id) {
                    self.timeline_edit.target = None;
                }
                self.applied(&format!("Removed track {id}."));
            }
            Err(error) => self.refused(error),
        }
    }

    /// Starts editing the event on a 1-based source line.
    pub fn timeline_edit_event(&mut self, line: usize) {
        let Ok((_, source)) = self.timeline_source_text() else {
            self.refused("Select one unlocked timeline to edit it.".into());
            return;
        };
        let Some((_, statement)) = timeline_source::event_lines(&source)
            .into_iter()
            .find(|(number, _)| *number == line)
        else {
            self.refused(format!("There is no event on line {line}."));
            return;
        };
        self.timeline_edit.statement = TextEdit::new(statement);
        self.timeline_edit.target = Some(Target::Event { line });
        self.timeline_edit.error = None;
        self.timeline_edit.message = None;
    }

    /// Adds an event, or saves the one being edited.
    pub fn timeline_event_save(&mut self) {
        let statement = trimmed(&self.timeline_edit.statement);
        let op = match self.timeline_edit.target.clone() {
            Some(Target::Event { line }) => Op::SetEvent { line, statement },
            Some(_) => {
                self.refused("Finish the other edit first.".into());
                return;
            }
            None => Op::AddEvent { statement },
        };
        let what = match &self.timeline_edit.target {
            Some(Target::Event { line }) => format!("Saved the event on line {line}."),
            _ => "Added the event.".to_owned(),
        };
        match self.apply_timeline_ops(vec![op]) {
            Ok(()) => {
                self.timeline_edit.statement = TextEdit::new("");
                self.applied(&what);
            }
            Err(error) => self.refused(error),
        }
    }

    pub fn timeline_event_remove(&mut self, line: usize) {
        match self.apply_timeline_ops(vec![Op::RemoveEvent { line }]) {
            Ok(()) => {
                if matches!(&self.timeline_edit.target, Some(Target::Event { line: old }) if *old == line)
                {
                    self.timeline_edit.target = None;
                }
                self.applied(&format!("Removed the event on line {line}."));
            }
            Err(error) => self.refused(error),
        }
    }

    /// Leaves a form without changing anything.
    pub fn timeline_form_cancel(&mut self) {
        self.timeline_edit.target = None;
        self.timeline_edit.error = None;
        self.timeline_edit.message = None;
        self.timeline_edit.blur();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::{Bindings, Element, TimelineData};

    const SRC: &str = "timeline\nlane home Home\nlane work Work\ntrack ana #e03131 Ana\n1990 start ana home Born\n1996 milestone ana @job Job\n2000 event ana Grew\n";

    fn with_timeline() -> AppState {
        let mut s = state();
        let mut tl = Element::new("timeline", 100.0, 50.0);
        tl.id = "tl1".into();
        (tl.w, tl.h) = (760.0, 520.0);
        tl.timeline = Some(TimelineData {
            text: SRC.into(),
            until: None,
        });
        s.store.document.elements.push(tl);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: None,
            end_id: Some("tl1".into()),
            start_anchor: None,
            end_anchor: Some(crate::scene::Anchor::Mark("job".into())),
            ..Bindings::default()
        });
        s.store.document.elements.push(arrow);
        s.selected = vec!["tl1".into()];
        s
    }

    fn source(s: &AppState) -> String {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == "tl1")
            .and_then(|e| e.timeline.as_ref())
            .unwrap()
            .text
            .clone()
    }

    #[test]
    fn the_form_adds_a_lane_track_and_event_without_moving_the_timeline() {
        let mut s = with_timeline();
        let before = s.store.document.elements[0].clone();
        s.open_timeline_edit();
        assert_eq!(s.modal, Modal::Timeline);

        s.timeline_edit.lane_id = TextEdit::new("club");
        s.timeline_edit.lane_label = TextEdit::new("Club");
        s.timeline_lane_save();
        assert!(
            s.timeline_edit.error.is_none(),
            "{:?}",
            s.timeline_edit.error
        );
        assert!(source(&s).contains("lane club Club"));

        s.timeline_edit.track_id = TextEdit::new("ivo");
        s.timeline_edit.track_label = TextEdit::new("Ivo");
        s.timeline_edit.track_colour = TextEdit::new("#1971c2");
        s.timeline_track_save();
        assert!(
            s.timeline_edit.error.is_none(),
            "{:?}",
            s.timeline_edit.error
        );
        assert!(source(&s).contains("track ivo #1971c2 Ivo"));

        s.timeline_edit.statement = TextEdit::new("2002 start ivo club Joins");
        s.timeline_event_save();
        assert!(
            s.timeline_edit.error.is_none(),
            "{:?}",
            s.timeline_edit.error
        );
        assert!(source(&s).contains("2002 start ivo club Joins"));

        let after = s.store.document.elements[0].clone();
        assert_eq!(
            (after.id.as_str(), after.x, after.y, after.w, after.h),
            (before.id.as_str(), before.x, before.y, before.w, before.h)
        );
        let arrow = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "a1")
            .unwrap();
        assert_eq!(
            arrow.bindings.as_ref().unwrap().end_anchor,
            Some(crate::scene::Anchor::Mark("job".into()))
        );
    }

    #[test]
    fn rename_and_remove_keep_the_rest_of_the_source() {
        let mut s = with_timeline();
        s.open_timeline_edit();
        s.timeline_edit_lane("home");
        s.timeline_edit.lane_label = TextEdit::new("Family home");
        s.timeline_lane_save();
        assert!(source(&s).contains("lane home Family home"));

        s.timeline_edit_track("ana");
        s.timeline_edit.track_colour = TextEdit::new("#2f9e44");
        s.timeline_edit.track_label = TextEdit::new("Ana K");
        s.timeline_track_save();
        assert!(source(&s).contains("track ana #2f9e44 Ana K"));

        s.timeline_edit_event(5);
        s.timeline_edit.statement = TextEdit::new("1991 start ana home Born at home");
        s.timeline_event_save();
        assert!(source(&s).contains("1991 start ana home Born at home"));

        s.timeline_event_remove(7);
        assert!(
            s.timeline_edit.error.is_none(),
            "{:?}",
            s.timeline_edit.error
        );
        assert!(!source(&s).contains("2000 event ana Grew"));
        assert!(source(&s).contains("lane work Work"));
    }

    #[test]
    fn a_refused_change_leaves_the_source_and_undo_history_alone() {
        let mut s = with_timeline();
        let before = source(&s);
        let revision = s.store.revision;
        s.open_timeline_edit();
        s.timeline_lane_remove("home");
        let error = s.timeline_edit.error.clone().unwrap();
        assert!(
            error.contains("step 1") && error.contains("lane home"),
            "{error}"
        );
        assert_eq!(source(&s), before);
        assert_eq!(s.store.revision, revision);
        assert!(!s.store.undo());
    }

    #[test]
    fn a_milestone_with_an_arrow_cannot_be_removed() {
        let mut s = with_timeline();
        let before = source(&s);
        s.open_timeline_edit();
        s.timeline_event_remove(6);
        let error = s.timeline_edit.error.clone().unwrap();
        assert!(error.contains("@job") && error.contains("a1"), "{error}");
        assert_eq!(source(&s), before);
    }

    #[test]
    fn a_milestone_with_a_pin_on_it_cannot_be_removed() {
        let mut s = with_timeline();
        s.store.document.elements.retain(|e| e.id != "a1");
        let mut pin = Element::new("ellipse", 0.0, 0.0);
        pin.id = "p1".into();
        pin.pin = true;
        (pin.w, pin.h) = (32.0, 32.0);
        pin.parent = Some("tl1".into());
        pin.bindings = Some(Bindings {
            start_id: Some("tl1".into()),
            start_anchor: Some(crate::scene::Anchor::Mark("job".into())),
            end_id: None,
            end_anchor: None,
            ..Bindings::default()
        });
        s.store.document.elements.push(pin);
        let before = source(&s);
        s.open_timeline_edit();
        s.timeline_event_remove(6);
        let error = s.timeline_edit.error.clone().unwrap();
        assert!(error.contains("@job") && error.contains("p1"), "{error}");
        assert_eq!(source(&s), before);
    }

    #[test]
    fn edit_source_opens_the_whole_source_and_a_locked_timeline_is_refused() {
        let mut s = with_timeline();
        s.open_timeline_edit();
        s.edit_timeline_source();
        assert_eq!(s.modal, Modal::Text);
        assert_eq!(s.edit.text, SRC);
        assert_eq!(s.edit_id.as_deref(), Some("tl1"));

        let mut s = with_timeline();
        s.store.document.elements[0].locked = true;
        s.open_timeline_edit();
        assert_eq!(s.modal, Modal::None);
        assert!(s.error.as_deref().unwrap_or("").contains("locked"));
    }
}
