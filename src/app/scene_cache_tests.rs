//! The render cache key the tiles and minimap share (AppState::render_doc_key): stable for a
//! committed document, moved by every commit/undo/swap, and withheld while anything may be
//! mutating the document in place. Kept apart from the big tests.rs so parallel tracks do not
//! collide on it.

use super::gesture::Gesture;
use super::tests::state;
use crate::scene::{Document, Element, Store};

fn doc_with_rect(x: f32) -> Document {
    let mut doc = Document::default();
    let mut e = Element::new("rect", x, 10.0);
    e.id = "r".into();
    doc.elements.push(e);
    doc
}

#[test]
fn render_doc_key_is_stable_until_commit_undo_or_store_swap() {
    let mut s = state();
    let k0 = s
        .render_doc_key()
        .expect("committed store document, nothing in flight");
    assert_eq!(s.render_doc_key(), Some(k0), "stable across view commits");

    // Window-side state that does not touch the document must not move the key: a selection
    // change is exactly the view commit the keyed cache exists to make cheap.
    s.selected.push("anything".into());
    assert_eq!(s.render_doc_key(), Some(k0));

    // A commit moves it, and undo moves it again rather than resurrecting the first key
    // (undo restores the first document, but at a new revision).
    let mut next = s.store.document.clone();
    next.elements.push(Element::new("ellipse", 40.0, 40.0));
    assert!(s.commit(next));
    let k1 = s.render_doc_key().expect("after commit");
    assert_ne!(k1, k0);
    assert!(s.store.undo());
    let k2 = s.render_doc_key().expect("after undo");
    assert_ne!(k2, k1);
    assert_ne!(k2, k0, "undo must not resurrect the pre-commit key");

    // Opening another drawing replaces the whole store: revision is back at 0, but the new
    // store identity must still produce a different key (same-revision swap).
    s.store = Store::new(doc_with_rect(5.0)).unwrap();
    assert_eq!(s.store.revision, 0);
    let k_swap = s.render_doc_key().expect("swapped-in document");
    assert_ne!(k_swap, k0);
    assert_ne!(k_swap, k2);

    // A second editor on the same thread mints its own identity too.
    let other = state();
    assert_ne!(other.render_doc_key(), Some(k_swap));
    assert_ne!(other.render_doc_key(), Some(k0));
}

#[test]
fn render_doc_key_is_withheld_while_the_document_mutates_in_place() {
    let mut s = state();
    assert!(s.render_doc_key().is_some());

    // A style slider drag rewrites the selected elements in place until it commits on
    // release; the key must fall back to fingerprinting for exactly that window.
    s.style_drag = Some(s.store.document.clone());
    assert_eq!(s.render_doc_key(), None, "style drag mutates in place");
    s.style_drag = None;
    assert!(s.render_doc_key().is_some());

    // So does any pointer gesture on the canvas.
    s.gesture = Some(Gesture::Marquee {
        start: [0.0, 0.0],
        current: [4.0, 4.0],
        additive: false,
    });
    assert_eq!(s.render_doc_key(), None, "gesture mutates in place");
    s.gesture = None;

    // A preview draws a different document than the store's; keying the store's cache for
    // it would show the wrong drawing.
    s.preview = Some(doc_with_rect(1.0));
    assert_eq!(
        s.render_doc_key(),
        None,
        "preview is not the store document"
    );
    s.preview = None;
    assert!(s.render_doc_key().is_some());
}

#[test]
fn snapshot_keys_are_unique_across_editors() {
    let mut a = state();
    let mut b = state();
    let ka = a.alloc_snapshot_key();
    let kb = b.alloc_snapshot_key();
    assert_ne!(ka & (1u64 << 63), 0, "snapshot keys keep the high bit set");
    assert_ne!(ka, kb, "two editors must never mint the same snapshot key");
    assert_ne!(a.alloc_snapshot_key(), ka);
}
