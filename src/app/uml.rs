//! UML class editing state and commands: the class bar's add/set-kind actions, inline member
//! row editing and the `/ y` Insert submenu.
use super::{AppState, Modal};
use crate::scene::{ClassKind, Element, Member};
use rune::TextEdit;

/// An inline editor open on one member row of a class.
pub struct InlineMember {
    pub class_id: String,
    pub member_id: String,
    pub text: TextEdit,
}

/// Window state for UML class editing. Never saved or undone.
#[derive(Default)]
pub struct UmlUi {
    pub inline_member: Option<InlineMember>,
    /// The `/` menu's UML submenu is open (after `y`).
    pub submenu_open: bool,
}

impl AppState {
    /// The single selected UML class, if exactly one is selected.
    pub fn selected_uml_class(&self) -> Option<&Element> {
        let id = self.selected.first().filter(|_| self.selected.len() == 1)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && e.kind == "uml_class" && e.uml_class.is_some())
    }

    fn selected_uml_class_id(&self) -> Result<String, String> {
        let e = self
            .selected_uml_class()
            .ok_or_else(|| "Select one UML class to edit it.".to_owned())?;
        if e.locked {
            return Err("This class is locked; unlock it first.".to_owned());
        }
        Ok(e.id.clone())
    }

    fn find_member_mut<'a>(
        data: &'a mut crate::scene::UmlClassData,
        id: &str,
    ) -> Option<&'a mut Member> {
        data.attributes
            .iter_mut()
            .chain(data.operations.iter_mut())
            .chain(data.literals.iter_mut())
            .find(|m| m.id == id)
    }

    /// Adds an attribute or operation to the selected class as one undo step.
    pub fn uml_add_member(&mut self, operation: bool) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let id = match self.selected_uml_class_id() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let Some(data) = e.uml_class.as_mut() else {
            return;
        };
        let placeholder = if operation {
            "+ newOperation(): void"
        } else {
            "- newAttribute: Type"
        };
        if data.member_count() >= crate::uml::class::MAX_MEMBERS {
            self.error = Some(format!(
                "A class can have at most {} members.",
                crate::uml::class::MAX_MEMBERS
            ));
            return;
        }
        let member = crate::uml::class::new_member(data, placeholder);
        if operation {
            data.operations.push(member);
        } else {
            data.attributes.push(member);
        }
        crate::uml::class::sync_height(e);
        if let Err(error) = next.validate() {
            self.error = Some(format!("Class could not be saved: {error}"));
            return;
        }
        if self.commit(next) {
            self.error = None;
            self.selected = vec![id];
            self.tool = super::Tool::Select;
        }
    }

    /// Changes the selected class's kind as one undo step.
    pub fn uml_set_kind(&mut self, kind: ClassKind) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let id = match self.selected_uml_class_id() {
            Ok(id) => id,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return;
        };
        let Some(data) = e.uml_class.as_mut() else {
            return;
        };
        if data.kind == kind {
            return;
        }
        data.kind = kind;
        crate::uml::class::sync_height(e);
        if let Err(error) = next.validate() {
            self.error = Some(format!("Class could not be saved: {error}"));
            return;
        }
        if self.commit(next) {
            self.error = None;
        }
    }

    /// Opens an inline editor on one member row of class `id`.
    pub fn begin_uml_member_edit(&mut self, id: &str, member_id: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(e) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id && e.kind == "uml_class")
        else {
            return;
        };
        if e.locked || e.hidden {
            return;
        }
        let Some(member) = e
            .uml_class
            .as_ref()
            .and_then(|data| data.members().find(|m| m.id == member_id))
            .cloned()
        else {
            return;
        };
        self.selected = vec![id.to_owned()];
        self.context_menu = None;
        self.popover = None;
        self.error = None;
        self.edit_id = Some(id.to_owned());
        self.edit_connector_label = None;
        self.draft_text = None;
        self.edit = TextEdit::new(member.text.clone());
        self.edit.focused = false;
        self.uml.inline_member = Some(InlineMember {
            class_id: id.to_owned(),
            member_id: member_id.to_owned(),
            text: TextEdit::new(member.text),
        });
        if let Some(inline) = self.uml.inline_member.as_mut() {
            inline.text.focused = true;
        }
        self.modal = Modal::Text;
    }

    /// Saves or cancels the open inline member edit, as one undo step on save.
    pub(crate) fn finish_uml_member_edit(&mut self, cancel: bool) {
        let Some(inline) = self.uml.inline_member.take() else {
            return;
        };
        if !cancel {
            let mut next = self.store.document.clone();
            let Some(e) = next
                .elements
                .iter_mut()
                .find(|e| e.id == inline.class_id && e.kind == "uml_class")
            else {
                self.error = Some("The class no longer exists.".into());
                self.uml.inline_member = Some(inline);
                return;
            };
            let Some(data) = e.uml_class.as_mut() else {
                self.error = Some("This element is not a UML class.".into());
                self.uml.inline_member = Some(inline);
                return;
            };
            let text = inline.text.text.trim().to_owned();
            if text.chars().count() > crate::uml::class::MAX_MEMBER_CHARS {
                self.error = Some(format!(
                    "A member may have at most {} characters.",
                    crate::uml::class::MAX_MEMBER_CHARS
                ));
                self.uml.inline_member = Some(inline);
                return;
            }
            let Some(member) = Self::find_member_mut(data, &inline.member_id) else {
                self.error = Some("That member no longer exists.".into());
                self.uml.inline_member = Some(inline);
                return;
            };
            member.text = text;
            crate::uml::class::sync_height(e);
            if let Err(error) = next.validate() {
                self.error = Some(format!("Class could not be saved: {error}"));
                self.uml.inline_member = Some(inline);
                return;
            }
            if !self.commit(next) {
                self.uml.inline_member = Some(inline);
                return;
            }
            self.selected = vec![inline.class_id.clone()];
            self.error = None;
        }
        self.edit_id = None;
        self.edit_connector_label = None;
        self.draft_text = None;
        self.edit.focused = false;
        self.modal = Modal::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::scene::{Document, Member, UmlClassData};
    use rune::{Key, KeyEvent, Mods, TextEdit};

    fn class_state() -> (AppState, String) {
        let mut s = state();
        let mut e = Element::new("uml_class", 400.0, 300.0);
        e.id = "c1".into();
        e.w = 260.0;
        e.uml_class = Some(UmlClassData {
            name: "Order".into(),
            kind: ClassKind::Class,
            stereotypes: vec!["entity".into()],
            attributes: vec![Member {
                id: "m_11111111".into(),
                text: "- id: OrderId".into(),
                is_static: false,
                is_abstract: false,
            }],
            operations: vec![Member {
                id: "m_22222222".into(),
                text: "+ place(): void".into(),
                is_static: false,
                is_abstract: false,
            }],
            literals: Vec::new(),
            hide_empty: true,
        });
        let member = "m_11111111".to_owned();
        s.store.document.elements.push(e);
        s.selected = vec!["c1".into()];
        (s, member)
    }

    #[test]
    fn slash_y_c_inserts_a_uml_class_from_the_insert_submenu() {
        let mut rt = rt_for(state());
        rt.pointer_move(500.0, 350.0);
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Text("/".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert_eq!(rt.state.popover, Some(crate::app::Popover::DiagramMenu));
        rt.key(KeyEvent {
            key: Key::Text("y".into()),
            mods: Mods::default(),
        });
        rt.frame(0.02);
        assert!(rt.state.uml.submenu_open);
        assert_eq!(rt.state.popover, Some(crate::app::Popover::DiagramMenu));
        rt.key(KeyEvent {
            key: Key::Text("c".into()),
            mods: Mods::default(),
        });
        rt.frame(0.03);
        assert_eq!(rt.state.popover, None);
        assert!(!rt.state.uml.submenu_open);
        let e = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "uml_class")
            .expect("a class was inserted");
        assert!(e.uml_class.is_some());
        assert_eq!(rt.state.selected, vec![e.id.clone()]);
    }

    #[test]
    fn full_source_editor_preserves_member_ids_and_adds_members_in_one_undo() {
        let (mut s, member) = class_state();
        assert!(s.can_edit_source());
        assert!(s.edit_selected_source());
        assert_eq!(s.modal, Modal::Text);
        let source = s.edit.text.clone();
        assert!(source.contains("«entity» Order"), "{source}");
        assert!(source.contains("#1 - id: OrderId"), "{source}");
        let edited = format!("{source}\n+ total(): Money");
        s.edit = TextEdit::new(edited);
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        let e = &s.store.document.elements[0];
        let data = e.uml_class.as_ref().unwrap();
        assert_eq!(data.attributes[0].id, member, "the marker keeps the id");
        assert_eq!(data.operations.len(), 2);
        assert!(data.operations[1].text.contains("total"));
        assert!(data.operations[1].id.starts_with("m_"));
        s.undo(false);
        let restored = s.store.document.elements[0].uml_class.as_ref().unwrap();
        assert_eq!(restored.operations.len(), 1);
        assert_eq!(restored.operations[0].id, "m_22222222");
    }

    #[test]
    fn source_editor_refuses_removing_a_bound_member_and_keeps_the_editor_open() {
        let (mut s, _) = class_state();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow-1".into();
        arrow.bindings = Some(crate::scene::Bindings {
            start_id: Some("c1".into()),
            start_anchor: Some(crate::scene::Anchor::Mark("m_11111111".into())),
            end_id: Some("c1".into()),
            end_anchor: None,
            ..Default::default()
        });
        // A second class so the document validates with both ends.
        let mut other = Element::new("uml_class", 800.0, 300.0);
        other.id = "c2".into();
        other.uml_class = Some(UmlClassData {
            name: "Other".into(),
            ..Default::default()
        });
        crate::uml::class::sync_height(&mut other);
        arrow.bindings.as_mut().unwrap().end_id = Some("c2".into());
        s.store.document.elements.push(other);
        s.store.document.elements.push(arrow);
        let before = s.store.document.clone();
        assert!(s.edit_selected_source());
        let without = s
            .edit
            .text
            .lines()
            .filter(|l| !l.starts_with("#1"))
            .collect::<Vec<_>>()
            .join("\n");
        s.edit = TextEdit::new(without);
        s.finish_text(false);
        assert_eq!(
            s.modal,
            Modal::Text,
            "the editor stays open with the reason"
        );
        assert!(
            s.error.as_deref().is_some_and(|e| e.contains("arrow-1")),
            "{:?}",
            s.error
        );
        assert_eq!(s.store.document, before);
        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn inline_member_edit_saves_one_member_and_cancels_cleanly() {
        let (mut s, member) = class_state();
        let before = s.store.document.clone();
        s.begin_uml_member_edit("c1", &member);
        assert_eq!(s.modal, Modal::Text);
        assert!(s.uml.inline_member.is_some());
        s.uml.inline_member.as_mut().unwrap().text = TextEdit::new("+ renamed: Value");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert!(s.uml.inline_member.is_none());
        let e = &s.store.document.elements[0];
        assert_eq!(
            e.uml_class.as_ref().unwrap().attributes[0].text,
            "+ renamed: Value"
        );
        assert_eq!(e.uml_class.as_ref().unwrap().attributes[0].id, member);
        s.undo(false);
        assert_eq!(s.store.document, before);

        s.begin_uml_member_edit("c1", &member);
        s.uml.inline_member.as_mut().unwrap().text = TextEdit::new("- never saved");
        s.finish_text(true);
        assert_eq!(s.store.document, before);
        assert_eq!(s.modal, Modal::None);
    }

    #[test]
    fn add_member_and_kind_are_single_undo_steps() {
        let (mut s, _) = class_state();
        s.uml_add_member(false);
        assert_eq!(
            s.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .attributes
                .len(),
            2
        );
        s.uml_add_member(true);
        assert_eq!(
            s.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .operations
                .len(),
            2
        );
        let before_h = s.store.document.elements[0].h;
        s.uml_set_kind(ClassKind::Enum);
        let data = s.store.document.elements[0].uml_class.as_ref().unwrap();
        assert_eq!(data.kind, ClassKind::Enum);
        assert!(s.store.document.elements[0].h >= before_h);
        s.undo(false);
        assert_eq!(
            s.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .kind,
            ClassKind::Class
        );
    }

    #[test]
    fn a_blank_editor_round_trip_still_loads_as_a_document() {
        let (mut s, _) = class_state();
        let doc: &Document = &s.store.document;
        assert!(doc.validate().is_ok());
        assert!(s.edit_selected_source());
        s.finish_text(true);
        assert_eq!(s.modal, Modal::None);
    }
}
