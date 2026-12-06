//! Scenes: the numbered areas a replay and a presentation visit, in order. A drawing without scene
//! elements uses its frames as scenes, in document order.
#![allow(dead_code)] // The export and MCP callers that use this arrive in the next change.
use crate::camera;
use crate::geometry::{self, Index};
use crate::scene::{Document, Element, SceneSettings, Transition};
use std::collections::HashMap;

/// Seconds the camera holds on a scene that sets no hold of its own.
pub const DEFAULT_HOLD: f32 = 0.6;
/// Seconds the camera holds on the last scene, and on the closing overview.
pub const LAST_HOLD: f32 = 1.2;
/// The longest hold a scene or a replay may ask for, in seconds.
pub const MAX_HOLD: f32 = 30.0;
/// The slowest a drawing may be played, as a multiplier of natural hand pace.
pub const MIN_SPEED: f32 = 0.25;
/// The fastest a drawing may be played, as a multiplier of natural hand pace.
pub const MAX_SPEED: f32 = 10.0;
/// The speed of a replay that does not ask for another, as a multiplier of natural hand pace.
pub const DEFAULT_SPEED: f32 = 1.0;
/// How far, in world units, a box grows on each side when suggested scenes are grouped.
const GROUP_REACH: f32 = 120.0;
/// Margin around a suggested scene, as a fraction of its size.
const SUGGEST_MARGIN: f32 = 0.06;

/// One numbered area of the drawing, ready for the camera.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub id: String,
    /// World rectangle `[left, top, right, bottom]`, normalised.
    pub rect: [f32; 4],
    pub order: u32,
    pub label: Option<String>,
    /// Seconds the camera holds on the scene, when the scene sets one explicitly.
    pub hold: Option<f32>,
    /// Drawing speed multiplier for this scene, when it sets one explicitly.
    pub speed: Option<f32>,
    pub transition: Transition,
    /// True when the scene is a frame used as a scene because the drawing has no scene elements.
    pub from_frame: bool,
}

impl Scene {
    /// Seconds the camera holds on this scene. A replay-level override wins, then the scene's own
    /// hold, then LAST_HOLD for a last scene with no closing overview, else DEFAULT_HOLD.
    pub fn effective_hold(
        &self,
        override_hold: Option<f32>,
        is_last_without_overview: bool,
    ) -> f32 {
        override_hold
            .or(self.hold)
            .unwrap_or(if is_last_without_overview {
                LAST_HOLD
            } else {
                DEFAULT_HOLD
            })
    }
}

/// The scenes of a drawing in replay order: scene elements sorted by their number, then by
/// document order. A drawing with no scene elements uses its frames, numbered 1 to n in
/// document order.
pub fn scenes(doc: &Document) -> Vec<Scene> {
    let mut found: Vec<(u32, usize, Scene)> = doc
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == "scene")
        .map(|(i, e)| {
            let settings = e.scene.clone().unwrap_or_default();
            (settings.order, i, scene_of(e, settings, false))
        })
        .collect();
    if found.is_empty() {
        found = doc
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == "frame")
            .enumerate()
            .map(|(n, (index, e))| {
                let order = n as u32 + 1;
                let settings = SceneSettings {
                    order,
                    hold: None,
                    speed: None,
                    transition: Transition::Glide,
                };
                (order, index, scene_of(e, settings, true))
            })
            .collect();
    }
    found.sort_by_key(|(order, index, _)| (*order, *index));
    found.into_iter().map(|(_, _, scene)| scene).collect()
}

fn scene_of(e: &Element, settings: SceneSettings, from_frame: bool) -> Scene {
    Scene {
        id: e.id.clone(),
        rect: normalised(e),
        order: settings.order,
        label: e.label.clone().filter(|s| !s.trim().is_empty()),
        hold: settings.hold,
        speed: settings.speed,
        transition: settings.transition,
        from_frame,
    }
}

fn normalised(e: &Element) -> [f32; 4] {
    [
        e.x.min(e.x + e.w),
        e.y.min(e.y + e.h),
        e.x.max(e.x + e.w),
        e.y.max(e.y + e.h),
    ]
}

/// The scene each element belongs to, one entry per element, as an index into `scenes`.
///
/// An element belongs to the lowest-numbered scene that contains the centre of its bounds. A scene
/// element belongs to none. A connector bound to other elements belongs to the latest of its own
/// scene and the scenes of its start and end, so it is never drawn before both of its ends.
pub fn assign(doc: &Document, scenes: &[Scene]) -> Vec<Option<usize>> {
    let index = Index::new(doc);
    let mut out: Vec<Option<usize>> = doc
        .elements
        .iter()
        .map(|e| {
            if e.kind == "scene" {
                return None;
            }
            let [l, t, r, b] = geometry::bounds(&index, e);
            lowest_containing(scenes, [(l + r) / 2.0, (t + b) / 2.0])
        })
        .collect();
    let by_id: HashMap<&str, usize> = doc
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let before = out.clone();
    for (i, e) in doc.elements.iter().enumerate() {
        let Some(bindings) = e.bindings.as_ref() else {
            continue;
        };
        let ends = [&bindings.start_id, &bindings.end_id]
            .into_iter()
            .flatten()
            .filter_map(|id| by_id.get(id.as_str()).and_then(|&j| before[j]));
        out[i] = before[i].into_iter().chain(ends).max();
    }
    out
}

fn lowest_containing(scenes: &[Scene], [x, y]: [f32; 2]) -> Option<usize> {
    scenes
        .iter()
        .position(|s| x >= s.rect[0] && x <= s.rect[2] && y >= s.rect[1] && y <= s.rect[3])
}

/// Rewrites the scene numbers to 1 to n in their current order. Ties keep document order, and
/// the elements themselves do not move in the document.
pub fn renumber(doc: &mut Document) {
    let mut order: Vec<(u32, usize)> = doc
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == "scene")
        .map(|(i, e)| (e.scene.as_ref().map_or(0, |s| s.order), i))
        .collect();
    order.sort();
    for (rank, (_, i)) in order.into_iter().enumerate() {
        doc.elements[i]
            .scene
            .get_or_insert_with(SceneSettings::default)
            .order = rank as u32 + 1;
    }
}

/// Suggested scenes: the visible content grouped by gaps. Boxes closer than about 120 units are
/// joined, the groups are ordered by their earliest element, and each is framed for `aspect`
/// (the output's width over its height). Nothing is applied to the drawing.
pub fn suggest(doc: &Document, aspect: f32) -> Vec<[f32; 4]> {
    let index = Index::new(doc);
    let mut groups: Vec<Group> = doc
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.hidden && e.kind != "scene")
        .map(|(first, e)| Group {
            first,
            rect: geometry::bounds(&index, e),
        })
        .collect();
    while let Some((a, b)) = touching_pair(&groups) {
        let other = groups.remove(b);
        let joined = &mut groups[a];
        joined.rect = geometry::union(joined.rect, other.rect);
        joined.first = joined.first.min(other.first);
    }
    groups.sort_by_key(|g| g.first);
    groups
        .iter()
        .map(|g| camera::frame_rect(g.rect, aspect, SUGGEST_MARGIN, f32::INFINITY, 1.0))
        .collect()
}

struct Group {
    /// The smallest document index the group holds.
    first: usize,
    rect: [f32; 4],
}

/// The first pair of groups close enough to join, as indices with `a < b`.
fn touching_pair(groups: &[Group]) -> Option<(usize, usize)> {
    for a in 0..groups.len() {
        for b in a + 1..groups.len() {
            if near(groups[a].rect, groups[b].rect) {
                return Some((a, b));
            }
        }
    }
    None
}

/// Whether two boxes lie within the grouping reach of each other on both axes.
fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    let reach = 2.0 * GROUP_REACH;
    a[0] - b[2] <= reach && b[0] - a[2] <= reach && a[1] - b[3] <= reach && b[1] - a[3] <= reach
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Viewport};

    fn element(id: &str, kind: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        // Element::new centres a new element on its point, so the corner is set afterwards.
        let mut e = Element::new(kind, x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e
    }

    fn scene_at(id: &str, order: u32, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = element(id, "scene", x, y, w, h);
        e.scene = Some(SceneSettings {
            order,
            hold: None,
            speed: None,
            transition: Transition::Glide,
        });
        e
    }

    fn doc(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Default::default()
        }
    }

    fn bound(mut e: Element, start: &str, end: &str) -> Element {
        e.bindings = Some(Bindings {
            start_id: Some(start.into()),
            end_id: Some(end.into()),
            ..Default::default()
        });
        e
    }

    #[test]
    fn an_element_belongs_to_a_scene_that_contains_its_centre() {
        let d = doc(vec![
            scene_at("s1", 1, 0.0, 0.0, 200.0, 200.0),
            element("inside", "rect", 50.0, 50.0, 40.0, 40.0),
            element("outside", "rect", 500.0, 500.0, 40.0, 40.0),
        ]);
        let scenes = scenes(&d);
        assert_eq!(assign(&d, &scenes), vec![None, Some(0), None]);
    }

    #[test]
    fn the_lowest_numbered_scene_wins_where_scenes_overlap() {
        let d = doc(vec![
            scene_at("late", 2, 0.0, 0.0, 300.0, 300.0),
            scene_at("early", 1, 100.0, 100.0, 300.0, 300.0),
            element("both", "rect", 150.0, 150.0, 20.0, 20.0),
        ]);
        let scenes = scenes(&d);
        assert_eq!(scenes[0].id, "early");
        assert_eq!(assign(&d, &scenes)[2], Some(0));
    }

    #[test]
    fn a_scene_nested_in_another_belongs_to_no_scene() {
        let d = doc(vec![
            scene_at("outer", 1, 0.0, 0.0, 400.0, 400.0),
            scene_at("inner", 2, 100.0, 100.0, 50.0, 50.0),
        ]);
        let scenes = scenes(&d);
        assert_eq!(assign(&d, &scenes), vec![None, None]);
    }

    #[test]
    fn a_connector_between_scenes_two_and_four_belongs_to_scene_four() {
        let d = doc(vec![
            scene_at("s2", 2, 0.0, 0.0, 200.0, 200.0),
            scene_at("s4", 4, 1000.0, 0.0, 200.0, 200.0),
            element("a", "rect", 50.0, 50.0, 40.0, 40.0),
            element("b", "rect", 1050.0, 50.0, 40.0, 40.0),
            bound(element("link", "arrow", 90.0, 70.0, 960.0, 0.0), "a", "b"),
        ]);
        let scenes = scenes(&d);
        let assigned = assign(&d, &scenes);
        let scene_of_id = |id: &str| scenes.iter().position(|s| s.id == id);
        assert_eq!(assigned[2], scene_of_id("s2"));
        assert_eq!(assigned[3], scene_of_id("s4"));
        assert_eq!(assigned[4], scene_of_id("s4"));
    }

    #[test]
    fn without_scenes_the_frames_are_the_scenes_in_document_order() {
        let mut first = element("first", "frame", 900.0, 0.0, 300.0, 200.0);
        first.label = Some("Ink".into());
        let second = element("second", "frame", 0.0, 0.0, 300.0, 200.0);
        let d = doc(vec![first, second]);
        let found = scenes(&d);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, "first");
        assert_eq!(found[0].order, 1);
        assert_eq!(found[0].label.as_deref(), Some("Ink"));
        assert!(found[0].from_frame);
        assert_eq!(found[1].order, 2);
        assert_eq!(found[1].rect, [0.0, 0.0, 300.0, 200.0]);
    }

    #[test]
    fn scene_elements_outrank_frames_and_sort_by_number() {
        let d = doc(vec![
            element("frame", "frame", 0.0, 0.0, 300.0, 200.0),
            scene_at("three", 3, 0.0, 0.0, 10.0, 10.0),
            scene_at("one", 1, 0.0, 0.0, 10.0, 10.0),
        ]);
        let found = scenes(&d);
        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["one", "three"]);
        assert!(!found[0].from_frame);
    }

    #[test]
    fn negative_sizes_are_normalised_into_a_rectangle() {
        let d = doc(vec![scene_at("s", 1, 200.0, 150.0, -100.0, -50.0)]);
        assert_eq!(scenes(&d)[0].rect, [100.0, 100.0, 200.0, 150.0]);
    }

    #[test]
    fn renumber_gives_scenes_one_to_n_in_their_order() {
        let mut d = doc(vec![
            scene_at("a", 7, 0.0, 0.0, 10.0, 10.0),
            scene_at("b", 3, 0.0, 0.0, 10.0, 10.0),
            scene_at("c", 5, 0.0, 0.0, 10.0, 10.0),
        ]);
        renumber(&mut d);
        let orders: Vec<u32> = d
            .elements
            .iter()
            .map(|e| e.scene.as_ref().unwrap().order)
            .collect();
        assert_eq!(orders, [3, 1, 2]);
        assert_eq!(d.elements[0].id, "a");
    }

    #[test]
    fn suggest_finds_three_separated_clusters_in_document_order() {
        let mut elements = Vec::new();
        for (n, x) in [0.0f32, 2000.0, 4000.0].into_iter().enumerate() {
            for k in 0..3 {
                let id = format!("c{n}-{k}");
                elements.push(element(&id, "rect", x + k as f32 * 60.0, 0.0, 40.0, 40.0));
            }
        }
        // Scenes already on the page are not content and are left out.
        elements.push(scene_at("s", 1, 0.0, 0.0, 10.0, 10.0));
        let suggested = suggest(&doc(elements), 1.6);
        assert_eq!(suggested.len(), 3);
        assert!(suggested[0][2] < suggested[1][0]);
        assert!(suggested[1][2] < suggested[2][0]);
        // Each is framed for the aspect ratio.
        let first = suggested[0];
        assert!(((first[2] - first[0]) / (first[3] - first[1]) - 1.6).abs() < 1e-3);
    }

    #[test]
    fn scenes_do_not_count_as_content() {
        let d = doc(vec![scene_at("s", 1, 0.0, 0.0, 400.0, 300.0)]);
        assert_eq!(geometry::content_bounds(&d, |_| true), None);
        let schedule = crate::replay::ReplayPlan::new(&d, None, None).schedule();
        assert!(schedule.is_none(), "a scene must not draw any ink");
    }

    #[test]
    fn a_document_with_only_a_scene_exports_the_same_picture_as_an_empty_one() {
        let viewport = Viewport::default();
        let options = crate::export::Options {
            viewport: &viewport,
            size: [800.0, 600.0],
            dark: false,
            paper: None,
            only: None,
            assets: &[],
            mine: None,
        };
        let with_scene = doc(vec![scene_at("s", 1, 0.0, 0.0, 400.0, 300.0)]);
        let empty = doc(Vec::new());
        assert_eq!(
            crate::export::svg(&with_scene, &options),
            crate::export::svg(&empty, &options)
        );
    }

    #[test]
    fn a_scene_loads_and_round_trips_through_save() {
        let mut cut = scene_at("s", 2, 10.0, 20.0, 300.0, 200.0);
        cut.scene.as_mut().unwrap().transition = Transition::Cut;
        cut.scene.as_mut().unwrap().hold = Some(0.9);
        cut.label = Some("Shapes".into());
        let d = doc(vec![cut]);
        d.validate().expect("a scene is a valid element kind");
        let saved = serde_json::to_string(&d).unwrap();
        assert!(saved.contains(r#""kind":"scene""#), "{saved}");
        assert!(saved.contains(r#""transition":"cut""#), "{saved}");
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded, d);
        // A plain element without replay settings writes no scene key at all.
        let plain = serde_json::to_string(&shape_for_round_trip()).unwrap();
        assert!(!plain.contains(r#""scene""#), "{plain}");
    }

    #[test]
    fn effective_hold_prefers_an_override_then_the_scene_then_the_last_default() {
        let mut scene = scenes(&doc(vec![scene_at("s", 1, 0.0, 0.0, 10.0, 10.0)]))
            .pop()
            .expect("a scene");
        assert!((scene.effective_hold(None, false) - DEFAULT_HOLD).abs() < 1e-6);
        assert!((scene.effective_hold(None, true) - LAST_HOLD).abs() < 1e-6);
        scene.hold = Some(2.5);
        assert!((scene.effective_hold(None, false) - 2.5).abs() < 1e-6);
        assert!((scene.effective_hold(None, true) - 2.5).abs() < 1e-6);
        assert!((scene.effective_hold(Some(7.0), true) - 7.0).abs() < 1e-6);
    }

    #[test]
    fn a_scene_speed_is_optional_and_old_files_still_load() {
        let d = doc(vec![scene_at("s", 1, 0.0, 0.0, 10.0, 10.0)]);
        let saved = serde_json::to_string(&d).unwrap();
        assert!(
            !saved.contains(r#""speed""#),
            "absent speed writes nothing: {saved}"
        );
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.elements[0].scene.as_ref().unwrap().speed, None);
        let mut fast = d.clone();
        fast.elements[0].scene.as_mut().unwrap().speed = Some(2.0);
        let saved = serde_json::to_string(&fast).unwrap();
        assert!(saved.contains(r#""speed":2.0"#), "{saved}");
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.elements[0].scene.as_ref().unwrap().speed, Some(2.0));
        let found = scenes(&loaded);
        assert_eq!(found[0].speed, Some(2.0));
    }

    fn shape_for_round_trip() -> Element {
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = "plain".into();
        e
    }
}
