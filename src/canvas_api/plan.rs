//! Which part of a drawing an export shows, shared by the window and the headless service.
//!
//! Cropping is a rendering decision, not a UI one: both callers use these rules so a selected
//! element and its pen travel are framed the same way wherever the export starts.
use super::geometry::{self, Rect};
use super::look;
use crate::export::spec::Crop;
use crate::scene::Document;

/// The target rectangle for a crop. `selection` holds the ids for [Crop::Selection]; `page` is the
/// caller's page (the window's 1200×800 page, or a headless drawing's own canvas).
pub fn content_target(document: &Document, crop: Crop, selection: &[String], page: Rect) -> Rect {
    match crop {
        Crop::Page => page,
        Crop::Drawing => look::padded(look::ink_bounds(document).unwrap_or(page)),
        Crop::Selection => look::padded(
            look::ink_selection(document, |e| selection.contains(&e.id)).unwrap_or(page),
        ),
    }
}

/// A video crop also takes in the pen's travel and its tip, as the replay draws them. The whole
/// page keeps its edges instead: a page video is the page, not a moving crop.
pub fn video_target(
    document: &Document,
    crop: Crop,
    target: Rect,
    selection: Option<&[String]>,
    show_tip: bool,
    mine: Option<&crate::ink::HandProfile>,
) -> Rect {
    if crop == Crop::Page {
        return target;
    }
    let keep = |e: &crate::scene::Element| selection.is_none_or(|ids| ids.contains(&e.id));
    let painted = crate::replay::painted_bounds(document, mine, keep, show_tip);
    painted.map_or(target, |[x, y, right, bottom]| {
        geometry::union(target, look::padded([x, y, right - x, bottom - y]))
    })
}

/// The frame for an export: an exact pixel size when one was chosen, otherwise the content's own
/// proportions with a longest side of `max`.
pub fn frame(target: Rect, size: Option<[u32; 2]>, scale: Option<f32>, max: u32) -> look::Frame {
    match size {
        Some(px) => look::frame_at(target, px),
        None => look::frame(target, scale, max),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Document, Element};

    fn document() -> Document {
        let mut document = Document::default();
        let mut a = Element::new("rect", 100.0, 100.0);
        (a.x, a.y, a.w, a.h) = (100.0, 100.0, 200.0, 100.0);
        a.id = "a".into();
        let mut b = Element::new("rect", 500.0, 300.0);
        (b.x, b.y, b.w, b.h) = (500.0, 300.0, 100.0, 50.0);
        b.id = "b".into();
        document.elements.extend([a, b]);
        document
    }

    #[test]
    fn drawing_crop_is_the_ink_with_air_and_page_keeps_its_edges() {
        let document = document();
        let drawing = content_target(&document, Crop::Drawing, &[], crate::export::spec::PAGE);
        let page = content_target(&document, Crop::Page, &[], crate::export::spec::PAGE);
        assert_eq!(page, crate::export::spec::PAGE);
        assert!(drawing[0] < 100.0 && drawing[1] < 100.0);
        assert!(drawing[0] + drawing[2] > 600.0);
        assert!(drawing[1] + drawing[3] > 350.0);
        assert!(drawing[2] < page[2] && drawing[3] < page[3]);
    }

    #[test]
    fn a_selection_crop_uses_only_the_named_elements() {
        let document = document();
        let target = content_target(
            &document,
            Crop::Selection,
            &["a".into()],
            crate::export::spec::PAGE,
        );
        assert!(target[0] <= 100.0 && target[1] <= 100.0);
        assert!(target[0] + target[2] >= 300.0 && target[0] + target[2] < 500.0);
        assert!(target[1] + target[3] >= 200.0 && target[1] + target[3] < 300.0);
    }

    #[test]
    fn a_video_crop_keeps_the_target_inside_the_painted_bounds() {
        let document = document();
        let target = content_target(&document, Crop::Drawing, &[], crate::export::spec::PAGE);
        let painted = video_target(&document, Crop::Drawing, target, None, true, None);
        assert!(geometry::inside(target, painted, 0.01));
        let page_target = content_target(&document, Crop::Page, &[], crate::export::spec::PAGE);
        assert_eq!(
            video_target(&document, Crop::Page, page_target, None, true, None),
            page_target,
            "a page video keeps the page"
        );
    }

    #[test]
    fn a_chosen_output_size_wins_over_scale_and_auto_size() {
        let target = [0.0, 0.0, 200.0, 100.0];
        let fixed = frame(target, Some([400, 600]), None, 1600);
        assert_eq!(fixed.px, [400, 600]);
        let auto = frame(target, None, None, 1600);
        assert!(auto.px[0].max(auto.px[1]) <= 1600);
        assert!(auto.px[0] > target[2] as u32 && auto.px[1] > target[3] as u32);
    }
}
