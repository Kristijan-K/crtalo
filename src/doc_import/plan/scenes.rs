//! Scene element generation (F11 helper). Scenes are cameras, not parents. New scenes are appended
//! in source order after existing explicit scenes with source-sized rectangles, title labels and
//! Cut transitions. A frames-only drawing keeps its current presentation by migrating its frames
//! to explicit equivalent cameras before the imported scenes; the frames and their content are
//! left untouched. `FramesPolicy::NoScenes` imports without adding cameras (leaving frame fallback
//! intact), and `SceneMode::Off` adds no cameras at all.

use super::super::types::{Fault, FramesPolicy, Layout, PlanOptions, SceneMode, UnitKey};
use super::ids::IdAllocator;
use crate::scene::{Author, Document, Element, MAX_SCENE_NOTES, SceneSettings, Transition};

/// The longest scene label the live validator accepts, in bytes.
const MAX_SCENE_LABEL_BYTES: usize = 50_000;

/// One imported unit's scene request. `rect` is `[left, top, right, bottom]` in world units.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneUnit {
    pub key: UnitKey,
    pub label: String,
    pub rect: [f64; 4],
    pub notes: Option<String>,
}

/// The camera elements a plan adds (migrated frame cameras first, then imported scenes).
#[derive(Clone, Debug, PartialEq)]
pub struct SceneAdditions {
    pub elements: Vec<Element>,
    /// Existing explicit scene elements in the base before this addition.
    pub existing_scenes: usize,
    /// Frame elements migrated to explicit equivalent cameras.
    pub migrated_frames: usize,
    /// New camera elements for imported units.
    pub imported_scenes: usize,
    /// True when a frames-only base now uses explicit migrated cameras instead of frame fallback.
    pub frame_fallback_suppressed: bool,
}

/// Generates scene elements for `units` against `base`, allocating fresh IDs from `allocator`.
/// See the module docs for the frame-only policy.
pub fn scene_elements(
    base: &Document,
    allocator: &mut IdAllocator,
    units: &[SceneUnit],
    opts: &PlanOptions,
) -> Result<SceneAdditions, Fault> {
    let explicit_scene_count = base
        .elements
        .iter()
        .filter(|element| element.kind == "scene")
        .count();
    if opts.scenes == SceneMode::Off {
        return Ok(SceneAdditions {
            elements: Vec::new(),
            existing_scenes: explicit_scene_count,
            migrated_frames: 0,
            imported_scenes: 0,
            frame_fallback_suppressed: false,
        });
    }
    let frames: Vec<&Element> = base
        .elements
        .iter()
        .filter(|element| element.kind == "frame")
        .collect();
    let frames_only = explicit_scene_count == 0 && !frames.is_empty();
    let migrate_frames = frames_only && opts.frames == FramesPolicy::Preserve;
    let no_imported_scenes = frames_only && opts.frames == FramesPolicy::NoScenes;
    let mut elements = Vec::new();
    let mut migrated_frames = 0usize;

    let start_order = if migrate_frames {
        for (index, frame) in frames.iter().enumerate() {
            let rect = frame_rect(frame)?;
            let order = u32::try_from(index + 1)
                .map_err(|_| Fault::Internal("too many frame elements".into()))?;
            let id = allocator.fresh_scene("frame", index as u32)?;
            let scene = camera(
                id,
                rect,
                order,
                frame.label.clone(),
                None,
                Transition::Glide,
            )?;
            elements.push(scene);
            migrated_frames += 1;
        }
        u32::try_from(frames.len() + 1)
            .map_err(|_| Fault::Internal("too many frame elements".into()))?
    } else if explicit_scene_count > 0 {
        let max = base
            .elements
            .iter()
            .filter(|element| element.kind == "scene")
            .map(|element| element.scene.as_ref().map_or(0, |s| s.order))
            .max()
            .unwrap_or(0);
        max.checked_add(1)
            .ok_or_else(|| Fault::Internal("scene order overflows".into()))?
    } else {
        1
    };

    let mut imported_scenes = 0usize;
    if !no_imported_scenes {
        for (index, unit) in units.iter().enumerate() {
            validate_rect(unit.rect)?;
            let offset = u32::try_from(index)
                .map_err(|_| Fault::Internal("too many imported scenes".into()))?;
            let order = start_order
                .checked_add(offset)
                .ok_or_else(|| Fault::Internal("scene order overflows".into()))?;
            let label = if unit.label.trim().is_empty() {
                format!("Scene {order}")
            } else {
                unit.label.clone()
            };
            if label.len() > MAX_SCENE_LABEL_BYTES {
                return Err(Fault::Budget(format!(
                    "scene label for unit {} is longer than the limit of {MAX_SCENE_LABEL_BYTES} bytes",
                    unit.key.as_str()
                )));
            }
            let notes = if opts.notes {
                match unit.notes.as_deref().filter(|n| !n.trim().is_empty()) {
                    Some(text) => {
                        if text.chars().count() > MAX_SCENE_NOTES {
                            return Err(Fault::Budget(format!(
                                "scene notes for unit {} exceed the limit of {MAX_SCENE_NOTES} characters",
                                unit.key.as_str()
                            )));
                        }
                        Some(text.to_owned())
                    }
                    None => None,
                }
            } else {
                None
            };
            let id = allocator.fresh_scene(unit.key.as_str(), index as u32)?;
            elements.push(camera(
                id,
                unit.rect,
                order,
                Some(label),
                notes,
                Transition::Slide,
            )?);
            imported_scenes += 1;
        }
    }
    Ok(SceneAdditions {
        elements,
        existing_scenes: explicit_scene_count,
        migrated_frames,
        imported_scenes,
        frame_fallback_suppressed: migrated_frames > 0,
    })
}

fn camera(
    id: String,
    rect: [f64; 4],
    order: u32,
    label: Option<String>,
    notes: Option<String>,
    transition: Transition,
) -> Result<Element, Fault> {
    validate_rect(rect)?;
    let left = rect[0] as f32;
    let top = rect[1] as f32;
    let width = (rect[2] - rect[0]) as f32;
    let height = (rect[3] - rect[1]) as f32;
    if ![left, top, width, height]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 1_000_000.0)
    {
        return Err(Fault::Budget(
            "scene rectangle exceeds the coordinate limit".into(),
        ));
    }
    let mut element = Element::new("scene", left, top);
    element.id = id;
    element.x = left;
    element.y = top;
    element.w = width;
    element.h = height;
    element.label = label;
    element.author = Some(Author::Import);
    element.scene = Some(SceneSettings {
        order,
        hold: None,
        speed: None,
        transition,
        show_for: None,
        notes,
        narration: None,
    });
    Ok(element)
}

fn frame_rect(frame: &Element) -> Result<[f64; 4], Fault> {
    if ![frame.x, frame.y, frame.w, frame.h]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(Fault::Malformed(
            "a frame element has non-finite bounds".into(),
        ));
    }
    let x = f64::from(frame.x);
    let y = f64::from(frame.y);
    let rect = [
        x.min(x + f64::from(frame.w)),
        y.min(y + f64::from(frame.h)),
        x.max(x + f64::from(frame.w)),
        y.max(y + f64::from(frame.h)),
    ];
    validate_rect(rect)?;
    Ok(rect)
}

fn validate_rect(rect: [f64; 4]) -> Result<(), Fault> {
    if !rect.iter().all(|v| v.is_finite()) || rect[2] < rect[0] || rect[3] < rect[1] {
        return Err(Fault::Malformed(
            "scene rectangles must be finite with non-negative extents".into(),
        ));
    }
    Ok(())
}

/// Convenience helper for tests and callers: world rects from a layout's placements.
pub fn unit_scene_rects(
    sizes: &[[f64; 2]],
    layout: &Layout,
    anchor: [f64; 2],
) -> Result<Vec<[f64; 4]>, Fault> {
    let positions = super::layout::place(sizes, layout, anchor)?;
    super::layout::placed_rects(&positions, sizes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_import::plan::ids::IdAllocator;
    use crate::doc_import::plan::layout::place;
    use crate::doc_import::types::{FramesPolicy, Layout, PlanOptions, SceneMode, UnitKey};
    use crate::scene::Document;

    fn unit(key: &str, rect: [f64; 4], notes: Option<&str>) -> SceneUnit {
        SceneUnit {
            key: UnitKey::new(key).unwrap(),
            label: format!("Title {key}"),
            rect,
            notes: notes.map(str::to_owned),
        }
    }

    fn frame(id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
        let mut e = Element::new("frame", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e.label = Some(label.into());
        e
    }

    fn opts(mode: SceneMode, frames: FramesPolicy, notes: bool) -> PlanOptions {
        PlanOptions {
            units: Vec::new(),
            scenes: mode,
            layout: Layout::default(),
            anchor: [0.0, 0.0],
            notes,
            include_charts: false,
            destination: crate::doc_import::types::Destination::Current,
            frames,
        }
    }

    #[test]
    fn frames_only_base_is_preserved_with_equivalent_cameras_before_new_scenes() {
        let mut base = Document::default();
        base.elements
            .push(frame("f1", 0.0, 0.0, 400.0, 300.0, "First frame"));
        base.elements
            .push(frame("f2", 500.0, 0.0, 400.0, 300.0, "Second frame"));
        let mut allocator = IdAllocator::new([3; 16], base.elements.iter().map(|e| e.id.clone()));
        let units = vec![
            unit("s1", [0.0, 500.0, 400.0, 800.0], Some("notes one")),
            unit("s2", [480.0, 500.0, 880.0, 800.0], None),
        ];
        let added = scene_elements(
            &base,
            &mut allocator,
            &units,
            &opts(SceneMode::Scenes, FramesPolicy::Preserve, true),
        )
        .unwrap();
        assert_eq!(added.migrated_frames, 2);
        assert_eq!(added.imported_scenes, 2);
        assert_eq!(added.existing_scenes, 0);
        assert!(added.frame_fallback_suppressed);
        assert_eq!(added.elements.len(), 4);
        // Existing frames and their labels/content are untouched in the base document.
        assert_eq!(base.elements.len(), 2);
        assert_eq!(base.elements[0].kind, "frame");
        // Migrated cameras are equivalent to the frames.
        let first = &added.elements[0];
        assert_eq!(first.kind, "scene");
        assert_ne!(first.id, "f1");
        assert_eq!(
            (first.x, first.y, first.w, first.h),
            (0.0, 0.0, 400.0, 300.0)
        );
        assert_eq!(first.label.as_deref(), Some("First frame"));
        assert_eq!(first.scene.as_ref().unwrap().order, 1);
        assert_eq!(first.scene.as_ref().unwrap().transition, Transition::Glide);
        let second = &added.elements[1];
        assert_eq!(
            (second.x, second.y, second.w, second.h),
            (500.0, 0.0, 400.0, 300.0)
        );
        assert_eq!(second.scene.as_ref().unwrap().order, 2);
        // Imported scenes follow with Cut transitions and source-sized cameras.
        let third = &added.elements[2];
        assert_eq!(third.scene.as_ref().unwrap().order, 3);
        assert_eq!(third.scene.as_ref().unwrap().transition, Transition::Slide);
        assert_eq!(
            third.scene.as_ref().unwrap().notes.as_deref(),
            Some("notes one")
        );
        assert_eq!(third.label.as_deref(), Some("Title s1"));
        let fourth = &added.elements[3];
        assert_eq!(fourth.scene.as_ref().unwrap().order, 4);
        assert_eq!(fourth.scene.as_ref().unwrap().notes, None);
        // All scene IDs are fresh and distinct.
        let ids: std::collections::HashSet<_> =
            added.elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn explicit_scenes_keep_their_numbers_and_new_scenes_append_after_the_max() {
        let mut base = Document::default();
        let mut s = Element::new("scene", 0.0, 0.0);
        s.id = "existing".into();
        s.scene = Some(SceneSettings {
            order: 7,
            ..SceneSettings::default()
        });
        base.elements.push(s);
        let mut allocator = IdAllocator::new([1; 16], ["existing".to_owned()]);
        let units = vec![
            unit("a", [0.0, 0.0, 100.0, 100.0], None),
            unit("b", [200.0, 0.0, 300.0, 100.0], None),
        ];
        let added = scene_elements(
            &base,
            &mut allocator,
            &units,
            &opts(SceneMode::Scenes, FramesPolicy::Preserve, false),
        )
        .unwrap();
        assert_eq!(added.existing_scenes, 1);
        assert_eq!(added.migrated_frames, 0);
        assert_eq!(
            added
                .elements
                .iter()
                .map(|e| e.scene.as_ref().unwrap().order)
                .collect::<Vec<_>>(),
            vec![8, 9]
        );
        assert_eq!(base.elements[0].scene.as_ref().unwrap().order, 7);
    }

    #[test]
    fn scene_policies_off_no_scenes_and_new_drawing_behave_as_documented() {
        let mut base = Document::default();
        base.elements.push(frame("f1", 0.0, 0.0, 100.0, 100.0, "F"));
        let units = vec![unit("a", [0.0, 200.0, 100.0, 300.0], None)];
        let mut allocator = IdAllocator::new([0; 16], std::iter::empty());
        let off = scene_elements(
            &base,
            &mut allocator,
            &units,
            &opts(SceneMode::Off, FramesPolicy::Preserve, false),
        )
        .unwrap();
        assert!(off.elements.is_empty());
        assert_eq!(off.migrated_frames, 0);
        let none = scene_elements(
            &base,
            &mut allocator,
            &units,
            &opts(SceneMode::Scenes, FramesPolicy::NoScenes, false),
        )
        .unwrap();
        assert!(none.elements.is_empty());
        assert!(!none.frame_fallback_suppressed);
        let new = scene_elements(
            &base,
            &mut allocator,
            &units,
            &opts(SceneMode::Scenes, FramesPolicy::NewDrawing, false),
        )
        .unwrap();
        assert_eq!(new.migrated_frames, 0);
        assert_eq!(new.imported_scenes, 1);
        assert_eq!(new.elements[0].scene.as_ref().unwrap().order, 1);
    }

    #[test]
    fn notes_are_only_included_when_requested_and_overlong_notes_are_refused() {
        let base = Document::default();
        let mut allocator = IdAllocator::new([0; 16], std::iter::empty());
        let long = "n".repeat(MAX_SCENE_NOTES + 1);
        let units = vec![unit("a", [0.0, 0.0, 10.0, 10.0], Some(&long))];
        let omitted = scene_elements(
            &base,
            &mut allocator,
            &units,
            &opts(SceneMode::Scenes, FramesPolicy::Preserve, false),
        )
        .unwrap();
        assert_eq!(omitted.elements[0].scene.as_ref().unwrap().notes, None);
        assert!(matches!(
            scene_elements(
                &base,
                &mut allocator,
                &units,
                &opts(SceneMode::Scenes, FramesPolicy::Preserve, true),
            ),
            Err(Fault::Budget(_))
        ));
        let empty_label = SceneUnit {
            label: "   ".into(),
            ..unit("b", [0.0, 0.0, 10.0, 10.0], None)
        };
        let defaulted = scene_elements(
            &base,
            &mut allocator,
            &[empty_label],
            &opts(SceneMode::Scenes, FramesPolicy::Preserve, false),
        )
        .unwrap();
        assert_eq!(defaulted.elements[0].label.as_deref(), Some("Scene 1"));
    }

    #[test]
    fn layout_and_scene_rects_share_the_same_deterministic_placement() {
        let sizes = [[100.0, 50.0], [100.0, 80.0]];
        let rects = unit_scene_rects(&sizes, &Layout::Vertical, [0.0, 0.0]).unwrap();
        assert_eq!(
            rects,
            vec![[0.0, 0.0, 100.0, 50.0], [0.0, 130.0, 100.0, 210.0]]
        );
        let positions = place(&sizes, &Layout::Grid { columns: 2 }, [0.0, 0.0]).unwrap();
        assert_eq!(positions[1], [180.0, 0.0]);
    }
}
