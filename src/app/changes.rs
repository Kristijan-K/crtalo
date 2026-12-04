//! What an AI run changed: the elements it added, changed and removed. The set is kept from the
//! run's commit until the next edit, so the canvas can outline them (green added, amber changed,
//! faint dashed ghosts where removed elements were).
use crate::geometry::{self, Index};
use crate::scene::{Document, Element};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangeSet {
    pub added: BTreeSet<String>,
    pub changed: BTreeSet<String>,
    pub removed: BTreeSet<String>,
    /// Where the removed elements were: world rectangles (left, top, right, bottom).
    pub ghosts: Vec<[f32; 4]>,
    /// Whether the outlines are drawn. The toggle turns them off without forgetting them.
    pub shown: bool,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

/// The change from `before` to `after`, by element id.
pub fn between(before: &Document, after: &Document) -> ChangeSet {
    let old: HashMap<&str, &Element> = before.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let new: HashMap<&str, &Element> = after.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut set = ChangeSet {
        shown: true,
        ..ChangeSet::default()
    };
    for e in &after.elements {
        match old.get(e.id.as_str()) {
            None => {
                set.added.insert(e.id.clone());
            }
            Some(previous) if *previous != e => {
                set.changed.insert(e.id.clone());
            }
            Some(_) => {}
        }
    }
    let index = Index::new(before);
    for e in &before.elements {
        if !new.contains_key(e.id.as_str()) {
            set.removed.insert(e.id.clone());
            set.ghosts.push(geometry::bounds(&index, e));
        }
    }
    set
}

#[cfg(test)]
mod tests {
    use super::between;
    use crate::app::tests::rect_at;
    use crate::scene::Document;

    fn doc(ids: &[(&str, f32)]) -> Document {
        Document {
            elements: ids.iter().map(|(id, x)| rect_at(id, *x, 0.0)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn added_changed_and_removed_are_computed_by_id() {
        let before = doc(&[("keep", 0.0), ("move", 300.0), ("gone", 600.0)]);
        let after = doc(&[("keep", 0.0), ("move", 350.0), ("new", 900.0)]);
        let set = between(&before, &after);
        assert_eq!(set.added.iter().collect::<Vec<_>>(), vec!["new"]);
        assert_eq!(set.changed.iter().collect::<Vec<_>>(), vec!["move"]);
        assert_eq!(set.removed.iter().collect::<Vec<_>>(), vec!["gone"]);
        assert_eq!(set.ghosts.len(), 1);
        assert!(set.shown);
        assert!(!set.is_empty());
    }

    #[test]
    fn an_unchanged_document_has_an_empty_change_set() {
        let d = doc(&[("a", 0.0)]);
        let set = between(&d, &d.clone());
        assert!(set.is_empty());
        assert!(set.ghosts.is_empty());
    }

    #[test]
    fn the_next_edit_forgets_the_change_set() {
        let mut s = crate::app::tests::state();
        s.store = crate::scene::Store::new(doc(&[("a", 0.0)])).unwrap();
        s.changes = between(&doc(&[]), &doc(&[("a", 0.0)]));
        assert!(!s.changes.is_empty());
        let mut next = s.store.document.clone();
        next.elements.push(rect_at("b", 300.0, 0.0));
        s.commit(next);
        assert!(s.changes.is_empty());
    }

    #[test]
    fn the_outlines_are_on_screen_only_while_shown() {
        let on_screen = |shown: bool| {
            let mut s = crate::app::tests::state();
            s.store = crate::scene::Store::new(doc(&[("a", 0.0), ("b", 300.0)])).unwrap();
            s.changes = between(&doc(&[("a", 0.0)]), &doc(&[("a", 0.0), ("b", 300.0)]));
            s.changes.shown = shown;
            let rt = crate::app::tests::rt_for(s);
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("ai-changes"))
        };
        assert!(on_screen(true));
        assert!(!on_screen(false));
    }
}
