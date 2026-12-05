//! Object actions in `revise`: duplicate, group, lock, hide, flip and match size.
//!
//! Every action validates before it changes anything, so a call either applies all of it or
//! none. Locked elements accept only an explicit unlock, and only when the request's scope
//! already covers them; anything else about them needs a separate call after the unlock.
use super::Draft;
use super::args::{Object, Problems, at};
use super::geometry;
use crate::scene::{Author, Document, Element, SceneSettings};
use std::collections::{HashMap, HashSet};

/// Runs the object actions of a revise call against `next`. Problems are collected; the caller
/// commits nothing unless all of them are gone.
pub(super) fn actions(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    duplicated: &mut Vec<(String, String)>,
    problems: &mut Problems,
) {
    duplicate(call, draft, next, touched, duplicated, problems);
    group(call, draft, next, touched, problems);
    ungroup(call, draft, next, touched, problems);
    set_locked(call, draft, next, touched, problems, "lock", true);
    set_locked(call, draft, next, touched, problems, "unlock", false);
    set_visibility(call, draft, next, touched, problems, "hide", true);
    set_visibility(call, draft, next, touched, problems, "show", false);
    flip(call, draft, next, touched, problems);
    match_size(call, draft, next, touched, problems);
}

/// Refuses an element this request may not change, and one that is still locked. Unlocking is
/// handled separately: it is the only change a locked element accepts.
fn editable(draft: &Draft, next: &Document, id: &str, path: &str, problems: &mut Problems) -> bool {
    if !draft.may_edit(id) {
        problems.add(
            path,
            format!(
                "{id} is outside what this request may change: {}",
                draft.scope.describe()
            ),
        );
        return false;
    }
    if next
        .elements
        .iter()
        .find(|e| e.id == id)
        .is_some_and(|e| e.locked)
    {
        problems.add(
            path,
            format!("{id} is locked; unlock it first with revise unlock"),
        );
        return false;
    }
    true
}

fn duplicate(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    duplicated: &mut Vec<(String, String)>,
    problems: &mut Problems,
) {
    for (i, item) in call.list("duplicate", 100, problems).iter().enumerate() {
        let path = at("duplicate", i);
        let object = Object::read(
            item,
            &path,
            &[
                ("ids", &["id", "elements"]),
                ("by", &["offset", "delta"]),
                ("children", &["with_children", "descendants"]),
                ("group", &["name", "into"]),
            ],
            problems,
        );
        let names = object.strings("ids", 200, problems);
        if names.is_empty() {
            object.require("ids", "the elements to duplicate", problems);
            continue;
        }
        let ids = draft.resolve(&names, &object.path("ids"), problems);
        if ids.is_empty() {
            continue;
        }
        if !draft.scope.add {
            problems.add(
                &path,
                format!(
                    "this request may not add elements: {}",
                    draft.scope.describe()
                ),
            );
            continue;
        }
        let children = object.flag("children", problems).unwrap_or(true);
        let by = object.point("by", problems).unwrap_or([20.0, 20.0]);
        let into = object.id("group", problems);
        if let Some(name) = &into
            && (draft.element(name).is_some() || next.elements.iter().any(|e| e.id == *name))
        {
            problems.add(
                object.path("group"),
                format!("{name:?} is an element id; a group needs its own name"),
            );
            continue;
        }
        let wanted: HashSet<String> = if children {
            crate::objects::descendants(next, &ids)
                .into_iter()
                .collect()
        } else {
            ids.iter().cloned().collect()
        };
        let source: Vec<Element> = next
            .elements
            .iter()
            .filter(|e| wanted.contains(&e.id))
            .cloned()
            .collect();
        if source.is_empty() {
            continue;
        }
        let mut fresh: HashMap<String, String> = HashMap::new();
        for e in &source {
            fresh.insert(e.id.clone(), draft.new_id());
        }
        // One fresh group per group copied, kept apart from other drawings on a shared canvas.
        let mut groups: HashMap<String, String> = HashMap::new();
        for group in source.iter().filter_map(|e| e.group.clone()) {
            if groups.contains_key(&group) {
                continue;
            }
            let name = format!("grp_{}", draft.new_id());
            groups.insert(group, draft.group(&name));
        }
        let into_group = into.as_ref().map(|name| draft.group(name));
        let mut made = crate::objects::remap(
            &source,
            by,
            |e| fresh.get(&e.id).cloned().unwrap_or_else(|| e.id.clone()),
            |group| {
                groups
                    .get(group)
                    .cloned()
                    .unwrap_or_else(|| group.to_owned())
            },
            Some(Author::Ai),
        );
        // A copied scene takes the next number, after every scene already in the drawing.
        let mut top = next
            .elements
            .iter()
            .filter_map(|e| e.scene.as_ref())
            .map(|s| s.order)
            .max()
            .unwrap_or(0);
        for e in made.iter_mut().filter(|e| e.kind == "scene") {
            top += 1;
            e.scene.get_or_insert_with(SceneSettings::default).order = top;
        }
        if let Some(group) = into_group {
            for e in &mut made {
                e.group = Some(group.clone());
            }
        }
        for e in &source {
            if let Some(new) = fresh.get(&e.id) {
                duplicated.push((e.id.clone(), new.clone()));
            }
        }
        let new_ids: Vec<String> = made.iter().map(|e| e.id.clone()).collect();
        draft.insert(next, made, None);
        // A copied pin continues its series, as a duplicate from the menu does.
        crate::app::annotate::continue_pins(next, &new_ids);
        touched.extend(new_ids);
    }
}

fn group(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    problems: &mut Problems,
) {
    for (i, item) in call.list("group", 100, problems).iter().enumerate() {
        let path = at("group", i);
        let object = Object::read(
            item,
            &path,
            &[("ids", &["id", "elements"]), ("name", &["group", "label"])],
            problems,
        );
        let names = object.strings("ids", 200, problems);
        if names.is_empty() {
            object.require("ids", "the elements to group", problems);
            continue;
        }
        let ids = draft.resolve(&names, &object.path("ids"), problems);
        if ids.is_empty() {
            continue;
        }
        let name = object.id("name", problems);
        if name.is_none() && ids.len() < 2 {
            problems.add(
                &path,
                "group at least two elements, or name the group to add one to it",
            );
            continue;
        }
        if let Some(name) = &name
            && (draft.element(name).is_some() || next.elements.iter().any(|e| e.id == *name))
        {
            problems.add(
                object.path("name"),
                format!("{name:?} is an element id; a group needs its own name"),
            );
            continue;
        }
        let target = match &name {
            Some(name) => draft.group(name),
            None => {
                let fresh = format!("grp_{}", draft.new_id());
                draft.group(&fresh)
            }
        };
        let ids_path = object.path("ids");
        let mut ok = true;
        for id in &ids {
            ok &= editable(draft, next, id, &ids_path, problems);
        }
        if !ok {
            continue;
        }
        for id in ids {
            if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                if e.group.as_deref() == Some(target.as_str()) {
                    continue;
                }
                e.group = Some(target.clone());
                touched.push(id);
            }
        }
    }
}

fn ungroup(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    problems: &mut Problems,
) {
    let names = call.strings("ungroup", 500, problems);
    if names.is_empty() {
        return;
    }
    let ids = draft.resolve(&names, "ungroup", problems);
    if ids.is_empty() {
        return;
    }
    let groups: HashSet<String> = next
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .filter_map(|e| e.group.clone())
        .collect();
    if groups.is_empty() {
        problems.add("ungroup", "none of these elements is in a group");
        return;
    }
    let affected: Vec<String> = next
        .elements
        .iter()
        .filter(|e| e.group.as_ref().is_some_and(|g| groups.contains(g)))
        .map(|e| e.id.clone())
        .collect();
    let mut ok = true;
    for id in &affected {
        ok &= editable(draft, next, id, "ungroup", problems);
    }
    if !ok {
        return;
    }
    for e in &mut next.elements {
        if e.group.as_ref().is_some_and(|g| groups.contains(g)) {
            e.group = None;
            touched.push(e.id.clone());
        }
    }
}

fn set_locked(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    problems: &mut Problems,
    action: &'static str,
    locked: bool,
) {
    let names = call.strings(action, 500, problems);
    if names.is_empty() {
        return;
    }
    let ids = draft.resolve(&names, action, problems);
    for id in ids {
        let Some(e) = next.elements.iter().find(|e| e.id == id) else {
            continue;
        };
        if e.locked == locked {
            continue;
        }
        if !draft.may_edit(&id) {
            problems.add(
                action,
                format!(
                    "{id} is outside what this request may change: {}",
                    draft.scope.describe()
                ),
            );
            continue;
        }
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            e.locked = locked;
            touched.push(id);
        }
    }
}

fn set_visibility(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    problems: &mut Problems,
    action: &'static str,
    hidden: bool,
) {
    let names = call.strings(action, 500, problems);
    if names.is_empty() {
        return;
    }
    let ids = draft.resolve(&names, action, problems);
    for id in ids {
        let Some(e) = next.elements.iter().find(|e| e.id == id) else {
            continue;
        };
        if e.hidden == hidden {
            continue;
        }
        if !editable(draft, next, &id, action, problems) {
            continue;
        }
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            e.hidden = hidden;
            touched.push(id);
        }
    }
}

fn flip(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    problems: &mut Problems,
) {
    for (i, item) in call.list("flip", 100, problems).iter().enumerate() {
        let path = at("flip", i);
        let object = Object::read(
            item,
            &path,
            &[
                ("ids", &["id", "group", "elements"]),
                ("axis", &["direction"]),
                ("about", &["around", "origin"]),
                ("children", &["with_children", "descendants"]),
            ],
            problems,
        );
        let names = object.strings("ids", 200, problems);
        if names.is_empty() {
            object.require("ids", "the elements to flip", problems);
            continue;
        }
        let ids = draft.resolve(&names, &object.path("ids"), problems);
        let horizontal = object.one_of(
            "axis",
            &["horizontal", "vertical"],
            |a| match a {
                "horizontal" => Some(true),
                "vertical" => Some(false),
                _ => None,
            },
            &[
                ("x", "horizontal"),
                ("left_right", "horizontal"),
                ("y", "vertical"),
                ("top_bottom", "vertical"),
            ],
            problems,
        );
        if !object.require("axis", "horizontal or vertical", problems) {
            continue;
        }
        let Some(horizontal) = horizontal else {
            continue;
        };
        if ids.is_empty() {
            continue;
        }
        let children = object.flag("children", problems).unwrap_or(true);
        let members = if children {
            crate::objects::descendants(next, &ids)
        } else {
            ids.clone()
        };
        let mut whole = None;
        for id in &members {
            if let Some(e) = next.elements.iter().find(|e| e.id == *id) {
                let b = geometry::element_bounds(next, e);
                whole = Some(whole.map_or(b, |all| geometry::union(all, b)));
            }
        }
        let Some(whole) = whole else {
            continue;
        };
        let about = object.point("about", problems);
        let axis = match (about, horizontal) {
            (Some(p), true) => p[0],
            (Some(p), false) => p[1],
            (None, true) => whole[0] + whole[2] / 2.0,
            (None, false) => whole[1] + whole[3] / 2.0,
        };
        let mut ok = true;
        for id in &members {
            ok &= editable(draft, next, id, &path, problems);
        }
        if !ok {
            continue;
        }
        let set: HashSet<String> = members.into_iter().collect();
        for e in &mut next.elements {
            if set.contains(&e.id) {
                crate::objects::flip_element(e, horizontal, axis);
                touched.push(e.id.clone());
            }
        }
    }
}

fn match_size(
    call: &Object,
    draft: &mut Draft,
    next: &mut Document,
    touched: &mut Vec<String>,
    problems: &mut Problems,
) {
    for (i, item) in call.list("match", 100, problems).iter().enumerate() {
        let path = at("match", i);
        let object = Object::read(
            item,
            &path,
            &[
                ("ids", &["id", "group", "elements"]),
                ("of", &["reference", "to", "from"]),
                ("width", &["w"]),
                ("height", &["h"]),
            ],
            problems,
        );
        let names = object.strings("ids", 200, problems);
        if names.is_empty() {
            object.require("ids", "the elements to resize", problems);
            continue;
        }
        let ids = draft.resolve(&names, &object.path("ids"), problems);
        if ids.is_empty() {
            continue;
        }
        let of = object.id("of", problems);
        let reference = match &of {
            Some(name) => {
                let found = draft.resolve(std::slice::from_ref(name), &object.path("of"), problems);
                match found.as_slice() {
                    [one] => one.clone(),
                    [] => continue,
                    _ => {
                        problems.add(
                            object.path("of"),
                            format!("{name:?} is a group of {}; name one element", found.len()),
                        );
                        continue;
                    }
                }
            }
            None => ids[0].clone(),
        };
        let Some(source) = next.elements.iter().find(|e| e.id == reference) else {
            continue;
        };
        let (rw, rh) = (source.w, source.h);
        let width = object.flag("width", problems);
        let height = object.flag("height", problems);
        let (width, height) = match (width, height) {
            (None, None) => (true, true),
            (Some(w), None) => (w, false),
            (None, Some(h)) => (false, h),
            (Some(w), Some(h)) => (w, h),
        };
        if !width && !height {
            problems.add(&path, "give width, height, or neither for both");
            continue;
        }
        if width && rw <= 0.01 {
            problems.add(&path, format!("{reference} has no width to match"));
            continue;
        }
        if height && rh <= 0.01 {
            problems.add(&path, format!("{reference} has no height to match"));
            continue;
        }
        let targets: Vec<String> = ids.iter().filter(|id| **id != reference).cloned().collect();
        if targets.is_empty() {
            problems.add(&path, "needs another element besides the reference");
            continue;
        }
        let mut ok = true;
        for id in &targets {
            ok &= editable(draft, next, id, &path, problems);
        }
        if !ok {
            continue;
        }
        for id in targets {
            if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                let w = if width { rw } else { e.w };
                let h = if height { rh } else { e.h };
                crate::objects::resize(e, w, h);
                touched.push(id);
            }
        }
    }
}
