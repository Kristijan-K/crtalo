//! Which part of a drawing an export shows, shared by the window and the headless service.
//!
//! Cropping is a rendering decision, not a UI one: both callers use these rules so a selected
//! element and its pen travel are framed the same way wherever the export starts.
use super::geometry::{self, Rect};
use super::look;
use crate::export::spec::{Crop, ExportScope};
use crate::scene::{Document, Element};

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

/// The ids a scope includes, in document order. None for [ExportScope::Everything], which applies
/// no filter. Scene elements are never included: they are never painted.
pub fn scope_ids(document: &Document, scope: &ExportScope) -> Option<Vec<String>> {
    if scope == &ExportScope::Everything {
        return None;
    }
    let scenes = crate::scenes::scenes(document);
    let assigned = crate::scenes::assign(document, &scenes);
    let chosen = scope
        .scene()
        .and_then(|id| scenes.iter().position(|scene| scene.id == id));
    Some(
        document
            .elements
            .iter()
            .zip(&assigned)
            .filter(|(e, _)| e.kind != "scene")
            .filter(|(_, scene)| match scope {
                ExportScope::Everything => true,
                ExportScope::Scenes => scene.is_some(),
                ExportScope::Scene(_) => chosen.is_some() && **scene == chosen,
                ExportScope::Outside => scene.is_none(),
            })
            .map(|(e, _)| e.id.clone())
            .collect(),
    )
}

/// The part of the drawing a scope shows, before a crop: the scene's own rectangle for one scene,
/// otherwise the ink of its elements with the usual air. The page stands in when there is no ink.
pub fn scope_bounds(document: &Document, scope: &ExportScope, page: Rect) -> Rect {
    if let Some(id) = scope.scene()
        && let Some(rect) = super::scenes::frame_of(document, id)
    {
        return rect;
    }
    match scope_ids(document, scope) {
        None => look::padded(look::ink_bounds(document).unwrap_or(page)),
        Some(ids) => look::padded(
            look::ink_selection(document, |e| ids.iter().any(|id| id == &e.id)).unwrap_or(page),
        ),
    }
}

/// The target rectangle for a scope and a crop. A drawing crop frames a scope's own ink; one scene
/// keeps its own rectangle, exactly as the camera shows it.
pub fn scope_target(
    document: &Document,
    scope: &ExportScope,
    crop: Crop,
    selection: &[String],
    page: Rect,
) -> Rect {
    match crop {
        Crop::Drawing if scope != &ExportScope::Everything => scope_bounds(document, scope, page),
        _ => content_target(document, crop, selection, page),
    }
}

/// A video crop takes in the pen's travel and its tip, as the replay draws them, but only for the
/// scope's own elements. The whole page keeps its edges; one scene keeps its own rectangle.
pub fn scope_video_target(
    document: &Document,
    scope: &ExportScope,
    crop: Crop,
    target: Rect,
    selection: &[String],
    show_tip: bool,
    mine: Option<&crate::ink::HandProfile>,
) -> Rect {
    if crop == Crop::Page || (crop == Crop::Drawing && scope.scene().is_some()) {
        return target;
    }
    let ids = match (scope, crop) {
        (ExportScope::Everything, Crop::Selection) => Some(selection.to_vec()),
        _ => scope_ids(document, scope),
    };
    let keep = |e: &Element| {
        ids.as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == &e.id))
    };
    painted_target(document, target, keep, show_tip, mine)
}

fn painted_target(
    document: &Document,
    target: Rect,
    keep: impl Fn(&Element) -> bool,
    show_tip: bool,
    mine: Option<&crate::ink::HandProfile>,
) -> Rect {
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
        let painted = scope_video_target(
            &document,
            &ExportScope::Everything,
            Crop::Drawing,
            target,
            &[],
            true,
            None,
        );
        assert!(geometry::inside(target, painted, 0.01));
        let page_target = content_target(&document, Crop::Page, &[], crate::export::spec::PAGE);
        assert_eq!(
            scope_video_target(
                &document,
                &ExportScope::Everything,
                Crop::Page,
                page_target,
                &[],
                true,
                None
            ),
            page_target,
            "a page video keeps the page"
        );
    }

    /// Two boxes, one inside a scene and one outside it.
    fn scoped() -> Document {
        let mut document = document();
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s".into();
        // Element::new places the box around its centre; this scene starts at the page corner.
        (scene.x, scene.y, scene.w, scene.h) = (0.0, 0.0, 400.0, 250.0);
        scene.scene = Some(crate::scene::SceneSettings {
            order: 1,
            ..Default::default()
        });
        document.elements.push(scene);
        document
    }

    #[test]
    fn a_scope_lists_the_elements_it_draws_and_never_the_scene_itself() {
        let document = scoped();
        assert_eq!(scope_ids(&document, &ExportScope::Everything), None);
        assert_eq!(
            scope_ids(&document, &ExportScope::Scenes),
            Some(vec!["a".to_string()])
        );
        assert_eq!(
            scope_ids(&document, &ExportScope::Outside),
            Some(vec!["b".to_string()])
        );
        assert_eq!(
            scope_ids(&document, &ExportScope::Scene("s".into())),
            Some(vec!["a".to_string()])
        );
        assert_eq!(
            scope_ids(&document, &ExportScope::Scene("ghost".into())),
            Some(Vec::new())
        );
    }

    #[test]
    fn a_scene_away_from_the_origin_is_its_own_xywh_frame() {
        let mut document = document();
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "c".into();
        (scene.x, scene.y, scene.w, scene.h) = (400.0, 300.0, 300.0, 200.0);
        scene.scene = Some(crate::scene::SceneSettings {
            order: 1,
            ..Default::default()
        });
        document.elements.push(scene);
        let page = crate::export::spec::PAGE;
        assert_eq!(
            scope_bounds(&document, &ExportScope::Scene("c".into()), page),
            [400.0, 300.0, 300.0, 200.0]
        );
        assert_eq!(
            scope_target(
                &document,
                &ExportScope::Scene("c".into()),
                Crop::Drawing,
                &[],
                page
            ),
            [400.0, 300.0, 300.0, 200.0]
        );
    }

    #[test]
    fn one_scene_keeps_its_own_frame_and_other_scopes_use_their_ink() {
        let document = scoped();
        let page = crate::export::spec::PAGE;
        let scene = scope_target(
            &document,
            &ExportScope::Scene("s".into()),
            Crop::Drawing,
            &[],
            page,
        );
        assert_eq!(scene, [0.0, 0.0, 400.0, 250.0]);
        let scenes = scope_target(&document, &ExportScope::Scenes, Crop::Drawing, &[], page);
        assert!(
            scenes[0] < 100.0 && scenes[0] + scenes[2] < 400.0,
            "{scenes:?}"
        );
        let outside = scope_target(&document, &ExportScope::Outside, Crop::Drawing, &[], page);
        assert!(outside[0] > 400.0, "{outside:?}");
        assert_eq!(
            scope_target(&document, &ExportScope::Scenes, Crop::Page, &[], page),
            page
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
