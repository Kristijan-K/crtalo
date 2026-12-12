//! Boolean shape operations from the selection: the editor half of crate::boolean_ops.
//!
//! The selection's eligible operands (unlocked, visible closed shapes) combine in selection
//! order, so for Subtract the first selected shape is the subject the rest cut away from.
//! Locked or ineligible selected elements are left untouched. The outcome commits as one
//! undo step through AppState::commit, which is what makes the operation respect the
//! read-only refusal for newer drawings, version previews and AI job claims. Callable entry
//! points for a future command palette: can_boolean, boolean_selected and apply_boolean.

use super::AppState;
use crate::boolean_ops::{self, BooleanOp};
use std::collections::HashSet;
use uuid::Uuid;

impl AppState {
    /// The selected elements a boolean operation would consume, in selection order:
    /// unlocked, visible, closed-shape operands (see boolean_ops::is_operand).
    pub fn boolean_operands(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in &self.selected {
            if let Some(e) = self.store.document.elements.iter().find(|e| &e.id == id)
                && boolean_ops::is_operand(e)
            {
                out.push(id.clone());
            }
        }
        out
    }

    /// Whether a boolean operation on the selection would do anything: at least two
    /// eligible operands are selected. The same precondition holds for every operation.
    pub fn can_boolean(&self) -> bool {
        self.boolean_operands().len() >= 2
    }

    /// Combine the selected operands with the given operation. Returns whether it applied;
    /// on refusal the reason is in the window's error line.
    pub fn boolean_selected(&mut self, op: BooleanOp) -> bool {
        let ids = self.boolean_operands();
        if ids.len() < 2 {
            self.error =
                Some("Select at least two unlocked closed shapes to combine them.".to_owned());
            return false;
        }
        self.apply_boolean(op, &ids).is_ok()
    }

    /// Combine the given element ids (in the order given) with the given operation and
    /// select the result. Every id must name an unlocked, visible closed-shape operand;
    /// the operation is refused atomically otherwise, or when an AI claim owns the change.
    /// Returns the result ids: empty when nothing is left, the operands still removed.
    pub fn apply_boolean(&mut self, op: BooleanOp, ids: &[String]) -> Result<Vec<String>, String> {
        let taken: HashSet<String> = self
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let mut fresh: HashSet<String> = HashSet::new();
        let outcome = match boolean_ops::apply(&self.store.document, ids, op, &mut || loop {
            let id = format!("el_{}", Uuid::new_v4().simple());
            if !taken.contains(&id) && fresh.insert(id.clone()) {
                return id;
            }
        }) {
            Ok(outcome) => outcome,
            Err(message) => {
                self.error = Some(message.clone());
                return Err(message);
            }
        };
        if let Some(message) = self.claim_refusal(&self.store.document, &outcome.document) {
            self.error = Some(message.clone());
            return Err(message);
        }
        let removed = outcome.removed_ids.len();
        let made = outcome.result_ids.len();
        let area = outcome.net_area;
        let result_ids = outcome.result_ids.clone();
        if !self.commit(outcome.document) {
            let message = self
                .error
                .clone()
                .unwrap_or_else(|| "This drawing cannot be edited right now.".to_owned());
            self.error = Some(message.clone());
            return Err(message);
        }
        self.selected = result_ids.clone();
        self.error = None;
        self.status = match made {
            0 => format!("{}: {removed} shapes removed, nothing left", op.label()),
            1 => format!(
                "{}: {removed} shapes became 1 shape (area {area:.0})",
                op.label()
            ),
            n => format!(
                "{}: {removed} shapes became {n} shapes (area {area:.0})",
                op.label()
            ),
        };
        Ok(result_ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Command;
    use crate::scene::Element;
    use rune::{Key, KeyEvent, Mods};

    fn rect(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x + w / 2.0, y + h / 2.0);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e.style.corner_radius = 0.0;
        e
    }

    fn state_with(elements: Vec<Element>, selected: &[&str]) -> AppState {
        let mut s = crate::app::tests::state();
        s.store.document.elements = elements;
        s.selected = selected.iter().map(|id| id.to_string()).collect();
        s
    }

    #[test]
    fn union_command_combines_the_selection_as_one_undo_step() {
        let mut s = state_with(
            vec![
                rect("a", 0.0, 0.0, 100.0, 100.0),
                rect("b", 50.0, 0.0, 100.0, 100.0),
            ],
            &["a", "b"],
        );
        let before = s.store.document.clone();
        assert!(s.can_boolean());
        assert!(s.can(&Command::Boolean(BooleanOp::Union)));
        let mut tx = rune::Tx::default();
        s.run(Command::Boolean(BooleanOp::Union), &mut tx);
        assert_eq!(s.store.document.elements.len(), 1);
        let result = &s.store.document.elements[0];
        assert_eq!(result.kind, "freehand");
        assert_eq!(
            s.selected,
            vec![result.id.clone()],
            "the result stays selected"
        );
        assert!(s.status.starts_with("Union"), "{}", s.status);
        assert!(s.store.undo(), "one undo step");
        assert_eq!(s.store.document, before, "undo brings both shapes back");
    }

    #[test]
    fn subtract_follows_selection_order_not_document_order() {
        let mut s = state_with(
            vec![
                rect("a", 0.0, 0.0, 100.0, 100.0),
                rect("b", 50.0, 0.0, 100.0, 100.0),
            ],
            &["b", "a"],
        );
        assert!(s.boolean_selected(BooleanOp::Subtract));
        let result = &s.store.document.elements[0];
        // b is the subject this time: what remains is b's right half, x 50..150 minus a.
        assert_eq!(
            result.x, 100.0,
            "b minus a keeps only the part past a: {result:?}"
        );
        assert_eq!(result.w, 50.0);
    }

    #[test]
    fn a_locked_selected_shape_is_left_untouched_and_outside_the_operation() {
        let mut locked = rect("c", 300.0, 0.0, 50.0, 50.0);
        locked.locked = true;
        let locked_before = locked.clone();
        let mut s = state_with(
            vec![
                rect("a", 0.0, 0.0, 100.0, 100.0),
                rect("b", 50.0, 0.0, 100.0, 100.0),
                locked,
            ],
            &["a", "b", "c"],
        );
        assert!(s.boolean_selected(BooleanOp::Union));
        let remaining: Vec<&str> = s
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(
            remaining.len(),
            2,
            "result plus the locked shape: {remaining:?}"
        );
        let kept = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "c")
            .unwrap();
        assert_eq!(*kept, locked_before);
    }

    #[test]
    fn fewer_than_two_operands_says_why_and_changes_nothing() {
        let mut s = state_with(vec![rect("a", 0.0, 0.0, 100.0, 100.0)], &["a"]);
        let before = s.store.document.clone();
        assert!(!s.can_boolean());
        assert!(!s.can(&Command::Boolean(BooleanOp::Union)));
        assert!(!s.boolean_selected(BooleanOp::Union));
        assert!(
            s.error
                .as_deref()
                .is_some_and(|e| e.contains("at least two")),
            "{:?}",
            s.error
        );
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn an_empty_result_removes_the_operands_and_undo_restores_them() {
        let mut s = state_with(
            vec![
                rect("a", 0.0, 0.0, 50.0, 50.0),
                rect("b", 200.0, 0.0, 50.0, 50.0),
            ],
            &["a", "b"],
        );
        let before = s.store.document.clone();
        assert!(s.boolean_selected(BooleanOp::Intersect));
        assert!(s.store.document.elements.is_empty());
        assert!(s.selected.is_empty());
        assert!(s.status.contains("nothing left"), "{}", s.status);
        assert!(s.store.undo());
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn a_claimed_area_refuses_the_operation_without_changing_anything() {
        let mut s = state_with(
            vec![
                rect("a", 0.0, 0.0, 100.0, 100.0),
                rect("b", 50.0, 0.0, 100.0, 100.0),
            ],
            &["a", "b"],
        );
        s.claims
            .request(
                &s.store.document,
                crate::claims::Holder::Run {
                    session: "ses_bool".into(),
                },
                crate::claims::Area::Region([-10.0, -10.0, 300.0, 300.0]),
                "test",
                true,
            )
            .unwrap();
        let before = s.store.document.clone();
        let revision = s.store.revision;
        let error = s
            .apply_boolean(BooleanOp::Union, &["a".to_string(), "b".to_string()])
            .unwrap_err();
        assert!(error.contains("AI is working"), "{error}");
        assert_eq!(s.store.document, before);
        assert_eq!(s.store.revision, revision);
    }

    #[test]
    fn a_result_past_the_ring_budget_is_refused_with_the_reason_shown() {
        let mut elements = vec![rect("big", 0.0, 0.0, 900.0, 100.0)];
        let mut selected = vec!["big".to_string()];
        for i in 0..70 {
            let id = format!("cut{i}");
            elements.push(rect(&id, 10.0 + i as f32 * 13.0, 40.0, 10.0, 10.0));
            selected.push(id);
        }
        let mut s = state_with(elements, &[]);
        s.selected = selected;
        let before = s.store.document.clone();
        assert!(!s.boolean_selected(BooleanOp::Subtract));
        let error = s.error.clone().unwrap_or_default();
        assert!(error.contains("64 rings"), "{error}");
        assert!(error.contains("nothing was changed"), "{error}");
        assert_eq!(s.store.document, before, "every operand is left as it was");
        assert_eq!(s.selected.len(), 71, "the selection is left as it was");
    }

    #[test]
    fn alt_shift_u_unions_the_selection() {
        let mut s = state_with(
            vec![
                rect("a", 0.0, 0.0, 100.0, 100.0),
                rect("b", 50.0, 0.0, 100.0, 100.0),
            ],
            &["a", "b"],
        );
        let mut tx = rune::Tx::default();
        let ev = KeyEvent {
            key: Key::Text("U".into()),
            mods: Mods {
                alt: true,
                shift: true,
                ..Default::default()
            },
        };
        assert!(crate::app::on_key(&mut s, &ev, &mut tx));
        assert_eq!(
            s.store.document.elements.len(),
            1,
            "Alt+Shift+U applied the union"
        );
        assert_eq!(s.store.document.elements[0].kind, "freehand");
    }
}
