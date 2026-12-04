//! Marks on pictures: a mark drawn over a picture belongs to it, moves, scales and deletes with
//! it, and the image toolbar's tools (crop, redact, trace, steps, callouts, spotlight).
use crate::scene::{Document, Element};

/// Whether `e` is a picture element.
pub fn is_image(e: &Element) -> bool {
    e.kind == "image" && e.image.is_some()
}

/// The picture a new element was drawn on: the topmost picture (hidden ones excluded, locked
/// ones included) that more than half of the element's area lies over. Elements with no area
/// (a straight horizontal or vertical stroke) belong to a picture that contains their centre.
pub fn host_image(document: &Document, e: &Element) -> Option<String> {
    let (l, t, r, b) = (
        e.x.min(e.x + e.w),
        e.y.min(e.y + e.h),
        e.x.max(e.x + e.w),
        e.y.max(e.y + e.h),
    );
    let area = (r - l) * (b - t);
    document
        .elements
        .iter()
        .rev()
        .filter(|image| is_image(image) && !image.hidden && image.id != e.id)
        .find(|image| {
            let (il, it) = (image.x, image.y);
            let (ir, ib) = (image.x + image.w, image.y + image.h);
            if area <= f32::EPSILON {
                let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
                return cx >= il && cx <= ir && cy >= it && cy <= ib;
            }
            let overlap = (r.min(ir) - l.max(il)).max(0.0) * (b.min(ib) - t.max(it)).max(0.0);
            overlap * 2.0 > area
        })
        .map(|image| image.id.clone())
}

/// Make each of the new elements a mark of the picture it was drawn over. Pictures themselves
/// and elements already parented are left alone.
pub fn adopt(document: &mut Document, new_ids: &[String]) {
    let adopted: Vec<(String, String)> = new_ids
        .iter()
        .filter_map(|id| {
            let e = document.elements.iter().find(|e| &e.id == id)?;
            if is_image(e) || e.parent.is_some() {
                return None;
            }
            Some((id.clone(), host_image(document, e)?))
        })
        .collect();
    for (id, host) in adopted {
        if let Some(e) = document.elements.iter_mut().find(|e| e.id == id) {
            e.parent = Some(host);
        }
    }
}

/// The ids given, plus every mark (recursively) of a picture among them. Frames and code cards
/// are not expanded here: only pictures carry their marks through a resize or a delete.
pub fn with_marks(document: &Document, ids: &[String]) -> Vec<String> {
    let mut all: Vec<String> = ids.to_vec();
    loop {
        let before = all.len();
        for e in &document.elements {
            let Some(parent) = &e.parent else { continue };
            let host_is_image = document
                .elements
                .iter()
                .any(|p| &p.id == parent && is_image(p));
            if host_is_image && all.contains(parent) && !all.contains(&e.id) {
                all.push(e.id.clone());
            }
        }
        if all.len() == before {
            return all;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::scene::ImageData;

    fn picture(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("image", x, y);
        (e.x, e.y) = (x, y);
        e.id = id.into();
        e.w = w;
        e.h = h;
        e.image = Some(ImageData {
            asset: "sha256-0000000000000000000000000000000000000000000000000000000000000000.png"
                .into(),
            natural: [w, h],
            ..ImageData::default()
        });
        e
    }

    fn mark(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        (e.x, e.y) = (x, y);
        e.id = id.into();
        e.w = 40.0;
        e.h = 30.0;
        e
    }

    /// A picture at 100,100 of 200x200 with a circle-sized mark and a rectangle inside it.
    fn picture_with_marks() -> crate::app::AppState {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        doc.elements.push(mark("m1", 120.0, 120.0));
        doc.elements.push(mark("m2", 200.0, 220.0));
        doc.elements.push(mark("outside", 500.0, 500.0));
        adopt(&mut doc, &["m1".into(), "m2".into(), "outside".into()]);
        s.store.document = doc;
        s
    }

    /// A press, a move and a release, with the frames Rune needs to deliver each one.
    fn drag(rt: &mut rune::Runtime<crate::app::AppState>, from: [f32; 2], to: [f32; 2]) {
        rt.pointer_down(from[0], from[1]);
        rt.frame(0.01);
        rt.pointer_move(to[0], to[1]);
        rt.frame(0.02);
        rt.pointer_up(to[0], to[1]);
        rt.frame(0.03);
    }

    #[test]
    fn a_mark_drawn_over_most_of_a_picture_belongs_to_it() {
        let mut doc = Document::default();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        doc.elements.push(mark("inside", 120.0, 120.0));
        doc.elements.push(mark("half", 280.0, 120.0));
        doc.elements.push(mark("away", 500.0, 500.0));
        adopt(&mut doc, &["inside".into(), "half".into(), "away".into()]);
        let parent = |id: &str| {
            doc.elements
                .iter()
                .find(|e| e.id == id)
                .and_then(|e| e.parent.clone())
        };
        assert_eq!(parent("inside").as_deref(), Some("img"));
        assert_eq!(parent("half"), None, "only a quarter lies over the picture");
        assert_eq!(parent("away"), None);
        assert_eq!(parent("img"), None, "a picture never belongs to another");
    }

    #[test]
    fn moving_an_image_moves_its_marks_in_one_step() {
        let mut s = picture_with_marks();
        s.selected = vec!["img".into()];
        let revision = s.store.revision;
        let mut rt = rt_for(s);
        drag(&mut rt, [200.0, 200.0], [260.0, 230.0]);
        let doc = &rt.state.store.document;
        let at = |id: &str| {
            let e = doc.elements.iter().find(|e| e.id == id).unwrap();
            [e.x, e.y]
        };
        assert_eq!(at("img"), [160.0, 130.0]);
        assert_eq!(at("m1"), [180.0, 150.0]);
        assert_eq!(at("m2"), [260.0, 250.0]);
        assert_eq!(at("outside"), [500.0, 500.0]);
        assert_eq!(
            rt.state.store.revision,
            revision + 1,
            "one undo step for the move"
        );
    }

    #[test]
    fn resizing_an_image_scales_its_marks_with_it() {
        let mut s = picture_with_marks();
        s.selected = vec!["img".into()];
        let mut rt = rt_for(s);
        // The south-east handle sits at 300,300 in the window at this zoom.
        drag(&mut rt, [300.0, 300.0], [500.0, 400.0]);
        let doc = &rt.state.store.document;
        let get = |id: &str| doc.elements.iter().find(|e| e.id == id).unwrap().clone();
        let img = get("img");
        assert_eq!((img.w, img.h), (400.0, 300.0));
        let m1 = get("m1");
        assert_eq!((m1.x, m1.y), (100.0 + 20.0 * 2.0, 100.0 + 20.0 * 1.5));
        assert_eq!((m1.w, m1.h), (80.0, 45.0));
        assert_eq!((get("outside").x, get("outside").w), (500.0, 40.0));
    }

    #[test]
    fn deleting_an_image_deletes_its_marks_and_nothing_else() {
        let mut s = picture_with_marks();
        s.selected = vec!["img".into()];
        s.delete_selected();
        let ids: Vec<&str> = s
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["outside"]);
        s.store.undo();
        assert_eq!(
            s.store.document.elements.len(),
            4,
            "one undo brings them all back"
        );
    }
}
