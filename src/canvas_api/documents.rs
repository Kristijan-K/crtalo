//! `canvas.documents({op, …})`: the drawing side of document import (docs/next/smart-import.md section 10).
//!
//! A drawing run never reads a file, calls a network service or starts an AI job here. It takes a plan
//! that `crtalo.documents.prepare` froze (through the host's resolver, [`Host::document_plan`]) and either
//! returns one unit's reference picture (`reference`) or adds the plan's elements as one additions-only
//! edit (`import`). The edit goes through the same `stage → insert → accept` path that every placement
//! uses, so preview, workspaces, undo and the revision rules apply unchanged.
//!
//! Layout. Each selected unit is placed in a grid of `columns` (default `min(4, N)`; `1` is a vertical
//! list), with 80 world units between tracks; a track is as wide or tall as its largest unit. The block
//! starts at `at`, or right of the drawing's content. If the block would touch existing content it moves
//! to the right of all of it and the answer says so. A block is never placed over content silently.
//!
//! Scenes. A plan with scenes adds one scene per unit, numbered after the drawing's last scene. A drawing
//! whose only presentation is its frames must say what happens to them: `on_frames: 'preserve'` keeps them
//! as the first scenes (explicit cameras with the frames' own rectangles), `'none'` imports without scenes.
//! Adding scenes is a whole-drawing act: a run limited to part of the drawing is refused by name.
use super::geometry;
use super::script::{MAX_PICTURES, Progress};
use super::{Draft, Host, Picture};
use crate::canvas_api::doc_backend::{PreparedImport, PreparedUnit};
use crate::scene::{Element, SceneSettings};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};

/// The gap between units and from the drawing's content, in world units.
const GAP: f32 = 80.0;
/// The most columns a grid takes beside the default of four.
const DEFAULT_COLUMNS: usize = 4;
/// Largest absolute coordinate an element may take (the document's coordinate limit).
const LIMIT: f32 = 1_000_000.0;
/// Most object facts one reference reports.
const MAX_OBJECTS: usize = 100;
/// Most issues one report lists; the total is always given.
const MAX_ISSUES: usize = 100;
/// Most element ids one unit lists in the answer.
const MAX_IDS: usize = 200;

const USAGE: &str = "canvas.documents takes {op: 'reference', plan, unit} or {op: 'import', plan, at?, columns?, on_frames?}: canvas.documents({op: 'import', plan: '<plan id>', columns: 2})";
const NO_PLAN: &str =
    "canvas.documents needs plan: the plan id that crtalo.documents.status reports as ready";

/// Answers one `canvas.documents` call. The call is already counted against the run.
pub(super) fn call(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    args: &Value,
) -> Result<Value, String> {
    let map = args.as_object().ok_or(USAGE)?;
    match map.get("op").and_then(Value::as_str) {
        Some("reference") => {
            check_keys(map, &["op", "plan", "unit"])?;
            reference(progress, host, map)
        }
        Some("import") => {
            check_keys(map, &["op", "plan", "at", "columns", "on_frames"])?;
            if progress.read_only {
                let why = match &progress.busy {
                    Some(job) => format!(
                        "background script job {job} is running on this drawing, so this program only reads the last saved revision ({})",
                        draft.revision
                    ),
                    None => format!(
                        "this program only reads the drawing, because it named a revision other than the current {}",
                        draft.revision
                    ),
                };
                return Err(format!(
                    "documents: {why}. Nothing was changed. Repeat the program with revision {} to import the plan.",
                    draft.revision
                ));
            }
            import(draft, host, map)
        }
        _ => Err(USAGE.into()),
    }
}

fn check_keys(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match map.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!(
            "canvas.documents does not take {key} for this op: it takes {}",
            allowed.join(", ")
        )),
        None => Ok(()),
    }
}

fn plan_id(map: &Map<String, Value>) -> Result<&str, String> {
    map.get("plan")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| NO_PLAN.into())
}

fn unit_of<'a>(data: &'a PreparedImport, ordinal: u64) -> Result<&'a PreparedUnit, String> {
    data.units
        .iter()
        .find(|u| u64::from(u.ordinal) == ordinal)
        .ok_or_else(|| {
            let selected: Vec<String> = data.units.iter().map(|u| u.ordinal.to_string()).collect();
            format!(
                "unit {ordinal} is not selected in that plan (its units are {})",
                selected.join(", ")
            )
        })
}

/// `op: 'reference'`: the unit's reference picture (through the picture channel) and bounded facts.
fn reference(
    progress: &mut Progress,
    host: &mut dyn Host,
    map: &Map<String, Value>,
) -> Result<Value, String> {
    let data = host.document_plan(plan_id(map)?)?;
    let ordinal = map
        .get("unit")
        .and_then(Value::as_u64)
        .filter(|n| *n >= 1)
        .ok_or("unit is the 1-based ordinal of a selected unit: canvas.documents({op: 'reference', plan, unit: 1})")?;
    let unit = unit_of(&data, ordinal)?;
    let picture = unit.reference.as_ref().ok_or_else(|| {
        let reason = data
            .issues
            .iter()
            .find(|issue| {
                issue.get("unit").and_then(Value::as_str) == Some(unit.key.as_str())
                    && matches!(
                        issue.get("code").and_then(Value::as_str),
                        Some("reference_unavailable" | "reference_failed")
                    )
            })
            .and_then(|issue| issue.get("detail").and_then(Value::as_str));
        match reason {
            Some(detail) => format!("unit {ordinal} has no reference picture: {detail}"),
            None => format!("unit {ordinal} has no reference picture: its conversion did not render one. Prepare it again with a backend that renders references."),
        }
    })?;
    let mime = match picture.extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        other => {
            return Err(format!(
                "reference picture type {other} is not one a picture can show"
            ));
        }
    };
    progress.pictures.push(Picture {
        mime,
        bytes: picture.bytes.clone(),
    });
    let overflow = progress.pictures.len().saturating_sub(MAX_PICTURES);
    if overflow > 0 {
        progress.pictures.drain(..overflow);
        progress.pictures_dropped += overflow;
    }
    let objects: Vec<Value> = unit.objects.iter().take(MAX_OBJECTS).cloned().collect();
    Ok(json!({
        "unit": ordinal,
        "label": unit.label,
        "extent_pt": [unit.extent[0] * 0.75, unit.extent[1] * 0.75],
        "objects": objects,
        "objects_omitted": unit.objects.len().saturating_sub(MAX_OBJECTS),
        "picture": "attached",
    }))
}

/// `op: 'import'`: adds the plan's elements (and scenes) as one additions-only edit of the draft.
fn import(
    draft: &mut Draft,
    host: &mut dyn Host,
    map: &Map<String, Value>,
) -> Result<Value, String> {
    if !draft.scope.covers_whole_drawing() {
        return Err("scope_denied: canvas.documents import needs a whole-drawing run. This run is limited to part of the drawing; run it without a region or selection.".into());
    }
    let data = host.document_plan(plan_id(map)?)?;
    let count = data.units.len();
    if count == 0 {
        return Err("the plan has no units to import".into());
    }
    let columns = match map.get("columns") {
        None | Some(Value::Null) => count.min(DEFAULT_COLUMNS),
        Some(v) => v
            .as_u64()
            .filter(|n| *n >= 1 && *n as usize <= count)
            .ok_or_else(|| {
                format!("columns is a whole number from 1 (a vertical list) to {count}")
            })? as usize,
    };
    let on_frames = match map.get("on_frames") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s == "preserve" || s == "none" => Some(s.as_str()),
        Some(_) => return Err("on_frames is 'preserve' (keep the frames as the first scenes) or 'none' (import without scenes)".into()),
    };
    let mut warnings: Vec<Value> = vec![];
    let mut next_order: u32;
    let mut frame_scenes: Vec<Element> = vec![];
    let scenes_wanted = data.scenes;
    let existing_scenes: Vec<u32> = draft
        .document
        .elements
        .iter()
        .filter(|e| e.kind == "scene")
        .map(|e| e.scene.as_ref().map_or(0, |s| s.order))
        .collect();
    // Owned copies: the frame scenes below take new ids from the draft while they are read.
    let frames: Vec<Element> = draft
        .document
        .elements
        .iter()
        .filter(|e| e.kind == "frame")
        .cloned()
        .collect();
    if scenes_wanted && existing_scenes.is_empty() && !frames.is_empty() {
        match on_frames {
            None => {
                return Err(format!(
                    "needs_frames_decision: Your {} frames currently form the presentation. Keep them as the first {} scenes? Pass on_frames: 'preserve' to keep them, or on_frames: 'none' to import without scenes.",
                    frames.len(),
                    frames.len()
                ));
            }
            Some("preserve") => {
                for (index, frame) in frames.iter().enumerate() {
                    let mut scene = Element::new("scene", frame.x, frame.y);
                    scene.id = draft.new_id();
                    scene.x = frame.x;
                    scene.y = frame.y;
                    scene.w = frame.w;
                    scene.h = frame.h;
                    scene.label = frame.label.clone();
                    scene.scene = Some(SceneSettings {
                        order: index as u32 + 1,
                        ..SceneSettings::default()
                    });
                    frame_scenes.push(scene);
                }
                next_order = frames.len() as u32;
            }
            Some(_) => {
                warnings.push(json!({"code": "frames_kept_without_scenes", "count": frames.len(), "detail": "the drawing's frames stay the presentation; the import adds no scenes"}));
                next_order = 0;
            }
        }
    } else {
        if on_frames.is_some() && !existing_scenes.is_empty() {
            warnings.push(json!({"code": "on_frames_unused", "detail": "the drawing already has scenes, so its frames are not its presentation"}));
        }
        next_order = existing_scenes.iter().copied().max().unwrap_or(0);
    }
    // Frames-only with 'none' is the one case that adds no scenes by choice (the other frames case was
    // answered above, and 'preserve' adds the frame scenes plus the new ones).
    let no_scenes_by_choice =
        existing_scenes.is_empty() && !frames.is_empty() && on_frames == Some("none");
    let scenes_added = scenes_wanted && !no_scenes_by_choice;

    // Layout: track sizes from the largest unit in each row and column.
    let extents: Vec<[f32; 2]> = data.units.iter().map(|u| u.extent).collect();
    let (offsets, block) = layout(&extents, columns);
    let content = geometry::union_all(draft.document.elements.iter().map(|e| [e.x, e.y, e.w, e.h]));
    let right_of_content = content.map_or(0.0, |[l, _, w, _]| l + w);
    let mut origin = match map.get("at") {
        None | Some(Value::Null) => match content {
            Some([_, top, _, _]) => [right_of_content + GAP, top],
            None => [0.0, 0.0],
        },
        Some(Value::Array(a)) if a.len() == 2 => {
            let x = a[0]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or("at is [x, y] in world units")? as f32;
            let y = a[1]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or("at is [x, y] in world units")? as f32;
            [x, y]
        }
        Some(_) => return Err("at is [x, y] in world units".into()),
    };
    let clashes = |origin: [f32; 2]| {
        let block_rect = [origin[0], origin[1], block[0], block[1]];
        draft
            .document
            .elements
            .iter()
            .any(|e| overlaps(block_rect, [e.x, e.y, e.w, e.h]))
    };
    if clashes(origin) {
        origin = [right_of_content + GAP, origin[1]];
        warnings.push(json!({"code": "moved_clear_of_content", "detail": "the block would have covered existing content, so it was placed to the right of all of it"}));
    }
    if origin.iter().any(|v| !v.is_finite() || v.abs() > LIMIT)
        || (origin[0] + block[0]).abs() > LIMIT
        || (origin[1] + block[1]).abs() > LIMIT
    {
        return Err(
            "the block would fall outside the drawing's coordinate limit; choose a nearer at"
                .into(),
        );
    }

    // Referenced assets are placed once, through the host, so they belong to this edit's staging.
    let mut asset_names: HashMap<String, String> = HashMap::new();
    for e in data.elements.iter() {
        if let Some(image) = &e.image {
            if asset_names.contains_key(&image.asset) {
                continue;
            }
            let asset = data
                .assets
                .iter()
                .find(|a| a.key == image.asset)
                .ok_or_else(|| {
                    format!(
                        "asset_missing: element {} needs asset {} that the plan does not carry",
                        e.id, image.asset
                    )
                })?;
            let name = host.place_image(&asset.bytes, &asset.extension)?;
            asset_names.insert(image.asset.clone(), name);
        }
    }

    let theme = crate::render::Theme::on_paper(
        draft
            .document
            .meta
            .paper
            .as_deref()
            .or(draft.paper.as_deref()),
        draft.dark,
    );
    let mut new_elements: Vec<Element> = vec![];
    let mut per_unit: Vec<(u32, String, String, Vec<String>)> = vec![];
    for (index, unit) in data.units.iter().enumerate() {
        let [dx, dy] = [origin[0] + offsets[index][0], origin[1] + offsets[index][1]];
        let slice = &data.elements[unit.first..unit.first + unit.count];
        // Local element and group names belong to one unit: the same source name in another unit
        // is a different element or group, and each gets its own fresh id.
        let mut local_ids = BTreeSet::new();
        let mut local_map: HashMap<String, String> = HashMap::new();
        for source in slice {
            if !local_ids.insert(source.id.as_str()) {
                return Err(format!(
                    "the plan has two elements with the id {} in {}",
                    source.id, unit.label
                ));
            }
            let fresh = draft.new_id();
            local_map.insert(source.id.clone(), fresh);
        }
        let mut new_groups: HashMap<String, String> = HashMap::new();
        let mut ids = Vec::with_capacity(slice.len());
        let mut imported = Vec::with_capacity(slice.len());
        for source in slice {
            let mut e = source.clone();
            e.id = local_map
                .get(&source.id)
                .cloned()
                .unwrap_or_else(|| draft.new_id());
            e.x += dx;
            e.y += dy;
            if let Some(group) = source.group.clone() {
                let stored = match new_groups.get(&group) {
                    Some(stored) => stored.clone(),
                    None => {
                        let stored = draft.new_group(&group);
                        new_groups.insert(group.clone(), stored.clone());
                        stored
                    }
                };
                e.group = Some(stored);
            }
            if let Some(parent) = source.parent.clone() {
                e.parent = local_map.get(&parent).cloned();
                if e.parent.is_none() {
                    return Err(format!(
                        "unsupported_links: element {} in {} has parent {parent} outside its unit",
                        source.id, unit.label
                    ));
                }
            }
            if let Some(bindings) = source.bindings.as_ref() {
                let mut b = bindings.clone();
                if let Some(start) = b.start_id.take() {
                    b.start_id = local_map.get(&start).cloned();
                    if b.start_id.is_none() {
                        return Err(format!(
                            "unsupported_links: element {} in {} binds to {start} outside its unit",
                            source.id, unit.label
                        ));
                    }
                }
                if let Some(end) = b.end_id.take() {
                    b.end_id = local_map.get(&end).cloned();
                    if b.end_id.is_none() {
                        return Err(format!(
                            "unsupported_links: element {} in {} binds to {end} outside its unit",
                            source.id, unit.label
                        ));
                    }
                }
                e.bindings = if b.start_id.is_none() && b.end_id.is_none() {
                    None
                } else {
                    Some(b)
                };
            }
            if let Some(table) = crate::chart_source::linked_table(source) {
                let Some(fresh_table) = local_map.get(&table) else {
                    return Err(format!(
                        "unsupported_links: chart {} in {} links to table {table} outside its unit",
                        source.id, unit.label
                    ));
                };
                if let Some(chart) = e.chart.as_mut() {
                    chart.text = crate::chart_source::relink(&chart.text, fresh_table);
                }
            }
            if let Some(image) = e.image.as_mut() {
                image.asset = asset_names.get(&image.asset).cloned().unwrap_or_default();
            }
            ids.push(e.id.clone());
            imported.push(e);
        }
        crate::contrast::adapt_imported_elements(&mut imported, &theme);
        new_elements.extend(imported);
        per_unit.push((unit.ordinal, unit.key.clone(), unit.label.clone(), ids));
    }

    let mut scene_ids = vec![];
    if scenes_added {
        for (index, unit) in data.units.iter().enumerate() {
            let [dx, dy] = [origin[0] + offsets[index][0], origin[1] + offsets[index][1]];
            let mut scene = Element::new("scene", dx, dy);
            scene.id = draft.new_id();
            scene.x = dx;
            scene.y = dy;
            scene.w = unit.extent[0];
            scene.h = unit.extent[1];
            scene.label = Some(unit.label.clone());
            next_order += 1;
            scene.scene = Some(SceneSettings {
                order: next_order,
                notes: unit.notes.clone(),
                ..SceneSettings::default()
            });
            scene_ids.push(scene.id.clone());
            new_elements.push(scene);
        }
    }
    let frame_ids: Vec<String> = frame_scenes.iter().map(|e| e.id.clone()).collect();
    new_elements.extend(frame_scenes);

    let added_ids: Vec<String> = new_elements.iter().map(|e| e.id.clone()).collect();
    let mut next = draft.stage();
    draft.insert(&mut next, new_elements, None);
    draft.accept(next, None, host).map_err(|p| p.to_string())?;

    let placed = geometry::union_all(
        draft
            .document
            .elements
            .iter()
            .filter(|e| added_ids.contains(&e.id))
            .map(|e| [e.x, e.y, e.w, e.h]),
    );
    let units: Vec<Value> = per_unit
        .iter()
        .map(|(ordinal, key, label, ids)| {
            json!({
                "ordinal": ordinal,
                "key": key,
                "label": label,
                "ids": ids.iter().take(MAX_IDS).collect::<Vec<_>>(),
                "ids_omitted": ids.len().saturating_sub(MAX_IDS),
            })
        })
        .collect();
    let issues_total = data.issues.len();
    Ok(json!({
        "added": added_ids.len(),
        "plan": map.get("plan"),
        "columns": columns,
        "units": units,
        "scenes": scene_ids,
        "frame_scenes": frame_ids,
        "bounds": placed.map(geometry::report),
        "warnings": warnings,
        "report": {
            "issues_total": issues_total,
            "issues": data.issues.iter().take(MAX_ISSUES).cloned().collect::<Vec<_>>(),
        },
    }))
}

/// Grid offsets (per unit, from the block's origin) and the block's size. Rows and columns take their
/// largest unit; a 1-column grid is a vertical list.
fn layout(extents: &[[f32; 2]], columns: usize) -> (Vec<[f32; 2]>, [f32; 2]) {
    let rows = extents.len().div_ceil(columns);
    let mut col_w = vec![0.0f32; columns];
    let mut row_h = vec![0.0f32; rows];
    for (i, [w, h]) in extents.iter().enumerate() {
        col_w[i % columns] = col_w[i % columns].max(*w);
        row_h[i / columns] = row_h[i / columns].max(*h);
    }
    let x_at: Vec<f32> = (0..columns)
        .scan(0.0, |acc, c| {
            let at = *acc;
            *acc += col_w[c] + GAP;
            Some(at)
        })
        .collect();
    let y_at: Vec<f32> = (0..rows)
        .scan(0.0, |acc, r| {
            let at = *acc;
            *acc += row_h[r] + GAP;
            Some(at)
        })
        .collect();
    let offsets = (0..extents.len())
        .map(|i| [x_at[i % columns], y_at[i / columns]])
        .collect();
    let width = col_w.iter().sum::<f32>() + GAP * (columns.saturating_sub(1)) as f32;
    let height = row_h.iter().sum::<f32>() + GAP * (rows.saturating_sub(1)) as f32;
    (offsets, [width, height])
}

/// Whether two `[x, y, w, h]` rectangles share an area (touching edges do not count).
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_places_row_major_with_track_sizes_and_gaps() {
        let (offsets, block) = layout(&[[100.0, 50.0], [80.0, 60.0], [120.0, 40.0]], 2);
        assert_eq!(
            offsets,
            vec![[0.0, 0.0], [120.0 + GAP, 0.0], [0.0, 60.0 + GAP]]
        );
        assert_eq!(block, [120.0 + GAP + 80.0, 60.0 + GAP + 40.0]);
    }

    #[test]
    fn one_column_is_a_vertical_list() {
        let (offsets, _) = layout(&[[10.0, 10.0], [10.0, 20.0]], 1);
        assert_eq!(offsets, vec![[0.0, 0.0], [0.0, 10.0 + GAP]]);
    }

    #[test]
    fn touching_edges_do_not_overlap() {
        assert!(!overlaps([0.0, 0.0, 10.0, 10.0], [10.0, 0.0, 5.0, 5.0]));
        assert!(overlaps([0.0, 0.0, 10.0, 10.0], [9.0, 9.0, 5.0, 5.0]));
    }
}
