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
/// Seconds a scene stays on screen in Slides style and auto-advancing presentation when neither
/// the scene nor the drawing sets a time.
pub const DEFAULT_SHOW_FOR: f32 = 5.0;
/// The shortest time a slide may stay on screen, in seconds.
pub const MIN_SHOW_FOR: f32 = 0.5;
/// The longest time a slide may stay on screen, in seconds.
pub const MAX_SHOW_FOR: f32 = 120.0;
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
    /// Seconds the scene stays on screen in Slides style, when the scene sets one explicitly.
    pub show_for: Option<f32>,
    /// The presenter's private speaker notes for this scene, when it has any. Never painted.
    pub notes: Option<String>,
    /// Words spoken over this scene in a narrated video, when it has any. Exported.
    pub narration: Option<String>,
    /// Who made the scene element (user, ai or import), when the file says.
    pub author: Option<String>,
    /// True when the scene is a frame used as a scene because the drawing has no scene elements.
    pub from_frame: bool,
}

/// The drawing's own default slide time, from `meta.slides`, when it sets one.
pub fn slide_default(doc: &Document) -> Option<f32> {
    doc.meta.slides.as_ref().and_then(|s| s.show_for)
}

/// Seconds a slide stays on screen: `override_`, else the slide's own time, else the drawing's
/// default, else DEFAULT_SHOW_FOR. A value that is not a number is ignored, and the result is kept
/// within MIN_SHOW_FOR to MAX_SHOW_FOR. A closing or opening slide that is not a scene passes None
/// for `own`.
pub fn slide_seconds(
    own: Option<f32>,
    override_: Option<f32>,
    drawing_default: Option<f32>,
) -> f32 {
    let usable = |s: Option<f32>| s.filter(|s| s.is_finite());
    usable(override_)
        .or(usable(own))
        .or(usable(drawing_default))
        .unwrap_or(DEFAULT_SHOW_FOR)
        .clamp(MIN_SHOW_FOR, MAX_SHOW_FOR)
}

impl Scene {
    /// Seconds this scene stays on screen as a slide. See [`slide_seconds`] for the precedence.
    pub fn effective_show_for(&self, override_: Option<f32>, drawing_default: Option<f32>) -> f32 {
        slide_seconds(self.show_for, override_, drawing_default)
    }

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
                    show_for: None,
                    notes: None,
                    narration: None,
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
        show_for: settings.show_for,
        notes: settings.notes.clone().filter(|n| !n.trim().is_empty()),
        narration: settings.narration.clone().filter(|n| !n.trim().is_empty()),
        author: e.author.map(|a| {
            match a {
                crate::scene::Author::User => "user",
                crate::scene::Author::Ai => "ai",
                crate::scene::Author::Import => "import",
            }
            .to_owned()
        }),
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

/// The rectangles of the drawing's own scene elements, in document order. A drawing that only
/// uses frames has none: frames are a fallback for replay, not areas that block new suggestions.
fn explicit_scenes(doc: &Document) -> Vec<[f32; 4]> {
    doc.elements
        .iter()
        .filter(|e| e.kind == "scene")
        .map(normalised)
        .collect()
}

/// Whether a point lies inside a normalised rectangle, edges included.
fn rect_contains(rect: [f32; 4], [x, y]: [f32; 2]) -> bool {
    x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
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
/// (the output's width over its height). Content already inside an existing scene is left out, so
/// a scene is never suggested twice, and each suggested frame is shifted clear of existing scenes
/// when the space allows, keeping its aspect and all of its content. Nothing is applied to the
/// drawing.
pub fn suggest(doc: &Document, aspect: f32) -> Vec<[f32; 4]> {
    let index = Index::new(doc);
    let existing = explicit_scenes(doc);
    // When explicit scenes exist, scenes(doc) returns only them, so assign() matches every element
    // already covered by an existing scene—including connectors spanning between covered scenes.
    let existing_scenes = if existing.is_empty() {
        Vec::new()
    } else {
        scenes(doc)
    };
    let assigned = assign(doc, &existing_scenes);
    let mut groups: Vec<Group> = doc
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.hidden && e.kind != "scene")
        .filter_map(|(first, e)| {
            if assigned[first].is_some() {
                return None;
            }
            let rect = geometry::bounds(&index, e);
            Some(Group { first, rect })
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
        .map(|g| {
            let framed = camera::frame_rect(g.rect, aspect, SUGGEST_MARGIN, f32::INFINITY, 1.0);
            avoid_existing_scenes(framed, g.rect, &existing)
        })
        .collect()
}

/// Moves `rect` (the frame around `content`) clear of the existing scenes if it can, without
/// changing its width or height and without losing any of `content`. The shifts tried are the
/// smallest ones that put an edge of the frame on an edge of each scene it overlaps. A frame that
/// cannot be freed of every scene keeps whatever overlap is smallest.
fn avoid_existing_scenes(mut rect: [f32; 4], content: [f32; 4], existing: &[[f32; 4]]) -> [f32; 4] {
    if existing.is_empty() || total_overlap(rect, existing) <= 0.0 {
        return rect;
    }
    // Two passes: moving clear of one scene can touch another.
    for _ in 0..2 {
        // The range of shifts that keep all of the content inside the frame.
        let dx_min = (content[2] - rect[2]).min(0.0);
        let dx_max = (content[0] - rect[0]).max(0.0);
        let dy_min = (content[3] - rect[3]).min(0.0);
        let dy_max = (content[1] - rect[1]).max(0.0);
        let mut candidates: Vec<(f32, f32)> = vec![(0.0, 0.0)];
        for s in existing {
            if overlap_area(rect, *s) <= 0.0 {
                continue;
            }
            let xs = [
                (s[2] - rect[0]).clamp(dx_min, dx_max),
                (s[0] - rect[2]).clamp(dx_min, dx_max),
            ];
            let ys = [
                (s[3] - rect[1]).clamp(dy_min, dy_max),
                (s[1] - rect[3]).clamp(dy_min, dy_max),
            ];
            candidates.push((xs[0], 0.0));
            candidates.push((xs[1], 0.0));
            candidates.push((0.0, ys[0]));
            candidates.push((0.0, ys[1]));
            for x in xs {
                for y in ys {
                    candidates.push((x, y));
                }
            }
        }
        let mut best = (0.0, 0.0);
        let mut best_overlap = total_overlap(rect, existing);
        let mut best_distance = 0.0f32;
        for (dx, dy) in candidates {
            let overlap = total_overlap(shift_rect(rect, dx, dy), existing);
            let distance = dx * dx + dy * dy;
            let less_overlap = overlap < best_overlap - 1e-3;
            let tied_and_closer =
                (overlap - best_overlap).abs() <= 1e-3 && distance < best_distance;
            if less_overlap || tied_and_closer {
                best = (dx, dy);
                best_overlap = overlap;
                best_distance = distance;
            }
        }
        rect = shift_rect(rect, best.0, best.1);
        if (best.0 == 0.0 && best.1 == 0.0) || total_overlap(rect, existing) <= 1e-3 {
            break;
        }
    }
    rect
}

/// The area two rectangles share, zero when they do not meet.
fn overlap_area(a: [f32; 4], b: [f32; 4]) -> f32 {
    (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0)
}

/// The area `r` shares with all of `existing` together.
fn total_overlap(r: [f32; 4], existing: &[[f32; 4]]) -> f32 {
    existing.iter().map(|s| overlap_area(r, *s)).sum()
}

/// `r` moved by `dx` and `dy`, keeping its size.
fn shift_rect(r: [f32; 4], dx: f32, dy: f32) -> [f32; 4] {
    [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy]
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
            show_for: None,
            notes: None,
            narration: None,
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
    fn content_inside_an_existing_scene_is_not_suggested_again() {
        let d = doc(vec![
            scene_at("s1", 1, 0.0, 0.0, 200.0, 150.0),
            element("a0", "rect", 20.0, 20.0, 40.0, 40.0),
            element("a1", "rect", 80.0, 20.0, 40.0, 40.0),
            // Within GROUP_REACH of a1, so an unfiltered grouping would join both clusters.
            element("b0", "rect", 300.0, 0.0, 40.0, 40.0),
        ]);
        let suggested = suggest(&d, 1.6);
        assert_eq!(suggested.len(), 1, "{suggested:?}");
        let only = suggested[0];
        // It holds all of the new content ...
        assert!(only[0] <= 300.0 && only[1] <= 0.0, "{only:?}");
        assert!(only[2] >= 340.0 && only[3] >= 40.0, "{only:?}");
        // ... and none of the content already in Scene 1.
        assert!(!rect_contains(only, [40.0, 40.0]), "{only:?}");
        assert!(!rect_contains(only, [100.0, 40.0]), "{only:?}");
        assert!(only[0] > 200.0, "it does not reach into Scene 1: {only:?}");
    }

    #[test]
    fn a_suggested_frame_shifts_clear_of_an_existing_scene() {
        let d = doc(vec![
            scene_at("s1", 1, 0.0, 0.0, 200.0, 200.0),
            // Tall and narrow: its centred 16:10 frame would reach back over Scene 1.
            element("tall", "rect", 210.0, 0.0, 20.0, 200.0),
        ]);
        let suggested = suggest(&d, 1.6);
        assert_eq!(suggested.len(), 1);
        let only = suggested[0];
        let scene = [0.0, 0.0, 200.0, 200.0];
        assert!(
            overlap_area(only, scene) <= 1e-3,
            "it moved clear of Scene 1: {only:?}"
        );
        let aspect = (only[2] - only[0]) / (only[3] - only[1]);
        assert!((aspect - 1.6).abs() < 1e-3, "aspect kept: {aspect}");
        // All of the uncovered content stays inside the frame.
        assert!(only[0] <= 210.0 && only[1] <= 0.0, "{only:?}");
        assert!(only[2] >= 230.0 && only[3] >= 200.0, "{only:?}");
    }

    #[test]
    fn content_sandwiched_between_scenes_still_gets_a_valid_frame() {
        let scenes = [[0.0, 0.0, 1000.0, 1000.0], [1040.0, 0.0, 2040.0, 1000.0]];
        let d = doc(vec![
            scene_at("s1", 1, 0.0, 0.0, 1000.0, 1000.0),
            scene_at("s2", 2, 1040.0, 0.0, 1000.0, 1000.0),
            element("gap", "rect", 1005.0, 400.0, 30.0, 200.0),
        ]);
        let suggested = suggest(&d, 1.6);
        assert_eq!(suggested.len(), 1);
        let only = suggested[0];
        let aspect = (only[2] - only[0]) / (only[3] - only[1]);
        assert!((aspect - 1.6).abs() < 1e-3, "aspect kept: {aspect}");
        // The 40-unit gap cannot hold the frame, so some overlap remains, but the content fits.
        assert!(total_overlap(only, &scenes) > 0.0, "{only:?}");
        assert!(only[0] <= 1005.0 && only[1] <= 400.0, "{only:?}");
        assert!(only[2] >= 1035.0 && only[3] >= 600.0, "{only:?}");
    }

    #[test]
    fn nothing_is_suggested_when_everything_is_already_in_a_scene() {
        let d = doc(vec![
            scene_at("s1", 1, 0.0, 0.0, 1000.0, 1000.0),
            element("a", "rect", 100.0, 100.0, 40.0, 40.0),
            element("b", "rect", 300.0, 100.0, 40.0, 40.0),
        ]);
        assert!(suggest(&d, 1.6).is_empty());
    }

    #[test]
    fn frames_do_not_block_suggestions_the_way_scenes_do() {
        let d = doc(vec![
            element("f", "frame", 0.0, 0.0, 1000.0, 1000.0),
            element("a", "rect", 100.0, 100.0, 40.0, 40.0),
            element("b", "rect", 300.0, 100.0, 40.0, 40.0),
        ]);
        assert_eq!(suggest(&d, 1.6).len(), 1);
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

    #[test]
    fn suggest_skips_connectors_already_assigned_to_existing_scenes() {
        let mut a = Element::new("rect", 150.0, 200.0);
        a.id = "a".into();
        (a.x, a.y, a.w, a.h) = (100.0, 160.0, 120.0, 80.0);
        let mut b = Element::new("rect", 1050.0, 200.0);
        b.id = "b".into();
        (b.x, b.y, b.w, b.h) = (1000.0, 160.0, 120.0, 80.0);
        let mut arrow = Element::new("arrow", 220.0, 200.0);
        arrow.id = "ab".into();
        (arrow.x, arrow.y, arrow.w, arrow.h) = (220.0, 200.0, 780.0, 1.0);
        arrow.points = vec![[0.0, 0.0], [780.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        let d = doc(vec![
            a,
            b,
            arrow,
            scene_at("sc1", 1, 60.0, 100.0, 200.0, 200.0),
            scene_at("sc2", 2, 960.0, 100.0, 200.0, 200.0),
        ]);
        assert!(
            suggest(&d, 1.6).is_empty(),
            "a connector between two covered scenes must not spawn a third proposal"
        );
    }

    fn shape_for_round_trip() -> Element {
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = "plain".into();
        e
    }

    fn bare_scene(show_for: Option<f32>) -> Scene {
        Scene {
            id: "s".into(),
            rect: [0.0, 0.0, 100.0, 80.0],
            order: 1,
            label: None,
            hold: None,
            speed: None,
            transition: Transition::Glide,
            show_for,
            notes: None,
            narration: None,
            author: None,
            from_frame: false,
        }
    }

    #[test]
    fn a_slide_time_comes_from_the_override_then_the_scene_then_the_drawing_then_five_seconds() {
        let scene = bare_scene(Some(7.0));
        assert_eq!(scene.effective_show_for(Some(2.0), Some(9.0)), 2.0);
        assert_eq!(scene.effective_show_for(None, Some(9.0)), 7.0);
        let bare = bare_scene(None);
        assert_eq!(bare.effective_show_for(None, Some(9.0)), 9.0);
        assert_eq!(bare.effective_show_for(None, None), DEFAULT_SHOW_FOR);
        assert_eq!(DEFAULT_SHOW_FOR, 5.0);
        assert_eq!(bare.effective_show_for(Some(f32::NAN), Some(3.0)), 3.0);
    }

    #[test]
    fn a_slide_time_is_kept_between_half_a_second_and_two_minutes() {
        let bare = bare_scene(None);
        assert_eq!(bare.effective_show_for(Some(0.1), None), MIN_SHOW_FOR);
        assert_eq!(bare.effective_show_for(Some(500.0), None), MAX_SHOW_FOR);
        assert_eq!((MIN_SHOW_FOR, MAX_SHOW_FOR), (0.5, 120.0));
    }

    #[test]
    fn the_drawing_default_is_read_from_meta_slides() {
        let mut d = Document::default();
        assert_eq!(slide_default(&d), None);
        d.meta.slides = Some(crate::scene::SlideSettings {
            show_for: Some(4.0),
            ..Default::default()
        });
        assert_eq!(slide_default(&d), Some(4.0));
        d.meta.slides = Some(Default::default());
        assert_eq!(slide_default(&d), None);
    }

    #[test]
    fn narration_is_carried_and_blank_narration_is_dropped() {
        let mut spoken = element("spoken", "scene", 0.0, 0.0, 300.0, 200.0);
        spoken.scene = Some(SceneSettings {
            order: 1,
            narration: Some("Hello there".into()),
            ..Default::default()
        });
        let mut blank = element("blank", "scene", 400.0, 0.0, 300.0, 200.0);
        blank.scene = Some(SceneSettings {
            order: 2,
            narration: Some("   ".into()),
            ..Default::default()
        });
        let d = Document {
            elements: vec![spoken, blank],
            ..Default::default()
        };
        let found = scenes(&d);
        assert_eq!(found[0].narration.as_deref(), Some("Hello there"));
        assert_eq!(found[1].narration, None);
        // A frame standing in for a scene has no narration.
        let mut frame = element("f", "frame", 0.0, 0.0, 300.0, 200.0);
        frame.scene = None;
        let frames = Document {
            elements: vec![frame],
            ..Default::default()
        };
        assert_eq!(scenes(&frames)[0].narration, None);
    }

    #[test]
    fn a_scene_element_carries_its_slide_time_into_the_scene() {
        let mut e = element("s", "scene", 0.0, 0.0, 300.0, 200.0);
        e.scene = Some(SceneSettings {
            order: 1,
            show_for: Some(8.0),
            ..Default::default()
        });
        let d = Document {
            elements: vec![e],
            ..Default::default()
        };
        assert_eq!(scenes(&d)[0].show_for, Some(8.0));
    }
}
