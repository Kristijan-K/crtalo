//! Drawings with no shared lineage: theirs is placed beside ours as one group in a frame (design
//! section 6), and the content matching that turns a likely copy into a two-way merge.
use std::collections::{BTreeSet, HashMap, HashSet};

use super::engine::{Change, What};
use super::references::{self, IdMap};
use crate::canvas_api::geometry::{content_bounds, element_bounds, union_all};
use crate::scene::{Document, Element};

/// The gap between our content and the placed drawing.
pub const GAP: f32 = 160.0;
/// The room the frame leaves around theirs.
const PAD: f32 = 24.0;

pub struct Composed {
    pub doc: Document,
    pub changes: Vec<Change>,
    pub assets_needed: Vec<String>,
    pub assets_copied: Vec<String>,
}

/// An id that is not taken, of the form base-2, base-3, and so on; it is then taken.
pub fn fresh_id(base: &str, taken: &mut HashSet<String>) -> String {
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !taken.contains(&candidate) {
            taken.insert(candidate.clone());
            return candidate;
        }
        n += 1;
    }
}

/// A name not in use yet: the name itself, else "name (2)", "name (3)", and so on; it is then in use.
fn unique_name(used: &mut HashSet<String>, name: &str) -> String {
    if used.insert(name.to_string()) {
        return name.to_string();
    }
    let mut n = 2;
    loop {
        let candidate = format!("{name} ({n})");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

fn content_key(e: &Element) -> String {
    format!(
        "{}|{:?}|{}|{}|{}|{}",
        e.kind,
        e.label,
        e.x.round() as i64,
        e.y.round() as i64,
        e.w.round() as i64,
        e.h.round() as i64
    )
}

/// Theirs' element ids that match exactly one of ours by content (kind, label and geometry), mapped to ours.
pub fn matches(ours: &Document, theirs: &Document) -> HashMap<String, String> {
    let mut by_key: HashMap<String, Vec<&Element>> = HashMap::new();
    for e in &ours.elements {
        by_key.entry(content_key(e)).or_default().push(e);
    }
    let mut out = HashMap::new();
    let mut used: HashSet<&str> = HashSet::new();
    for t in &theirs.elements {
        let Some(candidates) = by_key.get(&content_key(t)) else {
            continue;
        };
        if let [only] = candidates.as_slice()
            && used.insert(only.id.as_str())
        {
            out.insert(t.id.clone(), only.id.clone());
        }
    }
    out
}

/// Theirs with each element that matches one of ours carrying ours' id, so the two-way rules see one element.
pub fn rename_to_ours(ours: &Document, theirs: &Document) -> Document {
    let pairs: HashMap<String, String> = matches(ours, theirs)
        .into_iter()
        .filter(|(t, o)| t != o)
        .collect();
    let mut renamed = theirs.clone();
    if pairs.is_empty() {
        return renamed;
    }
    for e in &mut renamed.elements {
        if let Some(new) = pairs.get(&e.id) {
            e.id = new.clone();
        }
    }
    references::remap_ids(
        &mut renamed.elements,
        &IdMap {
            elements: pairs,
            ..IdMap::default()
        },
    );
    renamed
}

/// The images theirs uses that ours lacks (by name), and those of them that theirs carries in the file.
pub fn assets(ours: &Document, theirs: &Document) -> (Vec<String>, Vec<String>) {
    let used = |d: &Document| -> BTreeSet<String> {
        d.elements
            .iter()
            .chain(d.components.iter().flat_map(|c| c.elements.iter()))
            .filter_map(|e| e.image.as_ref().map(|i| i.asset.clone()))
            .collect()
    };
    let ours_used = used(ours);
    let needed: Vec<String> = used(theirs)
        .into_iter()
        .filter(|a| !ours_used.contains(a) && !ours.embedded_assets.contains_key(a))
        .collect();
    let copied = needed
        .iter()
        .filter(|a| theirs.embedded_assets.contains_key(*a))
        .cloned()
        .collect();
    (needed, copied)
}

/// Copies the named images from theirs' embedded pictures into the document.
pub fn copy_assets(doc: &mut Document, theirs: &Document, names: &[String]) {
    for name in names {
        if let Some(data) = theirs.embedded_assets.get(name) {
            doc.embedded_assets.insert(name.clone(), data.clone());
        }
    }
}

/// Rewrites a token reference (a dollar sign and the token name) when the token was renamed.
fn rewrite_token(value: &mut String, map: &HashMap<String, String>) {
    if let Some(name) = value.strip_prefix('$')
        && let Some(new) = map.get(name)
    {
        *value = format!("{}{}", '$', new);
    }
}

fn rewrite_element_tokens(e: &mut Element, map: &HashMap<String, String>) {
    rewrite_token(&mut e.style.stroke, map);
    rewrite_token(&mut e.style.fill, map);
    if let Some(c) = e.style.text_color.as_mut() {
        rewrite_token(c, map);
    }
    if let Some(link) = e.component.as_mut()
        && let Some(o) = link.overrides.as_mut()
    {
        for slot in [&mut o.stroke, &mut o.fill, &mut o.text_color] {
            if let Some(c) = slot.as_mut() {
                rewrite_token(c, map);
            }
        }
    }
}

/// Theirs placed beside ours. Their ids, groups, components, named styles and tokens that clash with
/// ours are renamed (a clashing token with the same value is shared); pictures they use are copied in.
pub fn place(ours: &Document, theirs: &Document, taken: &mut HashSet<String>) -> Composed {
    let ours_ids: HashSet<&str> = ours.elements.iter().map(|e| e.id.as_str()).collect();
    let ours_groups: HashSet<&str> = ours
        .elements
        .iter()
        .filter_map(|e| e.group.as_deref())
        .collect();
    let mut ids = IdMap::default();
    for e in &theirs.elements {
        if ours_ids.contains(e.id.as_str()) {
            ids.elements.insert(e.id.clone(), fresh_id(&e.id, taken));
        }
    }
    for g in theirs.elements.iter().filter_map(|e| e.group.as_deref()) {
        if (ours_groups.contains(g) || ours_ids.contains(g)) && !ids.groups.contains_key(g) {
            ids.groups.insert(g.to_string(), fresh_id(g, taken));
        }
    }
    let ours_masters: HashSet<&str> = ours.components.iter().map(|m| m.id.as_str()).collect();
    let ours_styles: HashSet<&str> = ours.named_styles.iter().map(|s| s.id.as_str()).collect();
    for m in &theirs.components {
        if ours_masters.contains(m.id.as_str()) {
            ids.masters.insert(m.id.clone(), fresh_id(&m.id, taken));
        }
    }
    for s in &theirs.named_styles {
        if ours_styles.contains(s.id.as_str()) {
            ids.styles.insert(s.id.clone(), fresh_id(&s.id, taken));
        }
    }

    // Names: components and named styles get " (2)" on a clash; a token with the same value is shared.
    let mut component_names: HashSet<String> =
        ours.components.iter().map(|m| m.name.clone()).collect();
    let mut style_names: HashSet<String> =
        ours.named_styles.iter().map(|s| s.name.clone()).collect();
    let mut token_names: HashSet<String> = ours.tokens.iter().map(|t| t.name.clone()).collect();
    let mut token_map: HashMap<String, String> = HashMap::new();
    let mut tokens = ours.tokens.clone();
    for t in &theirs.tokens {
        match ours.tokens.iter().find(|o| o.name == t.name) {
            Some(o) if o.value == t.value => {}
            Some(_) => {
                let name = unique_name(&mut token_names, &t.name);
                token_map.insert(t.name.clone(), name.clone());
                let mut copy = t.clone();
                copy.name = name;
                tokens.push(copy);
            }
            None => {
                token_names.insert(t.name.clone());
                tokens.push(t.clone());
            }
        }
    }

    let mut components = ours.components.clone();
    for m in &theirs.components {
        let mut copy = m.clone();
        if let Some(new) = ids.masters.get(&m.id) {
            copy.id = new.clone();
        }
        copy.name = unique_name(&mut component_names, &m.name);
        for e in &mut copy.elements {
            rewrite_element_tokens(e, &token_map);
            references::remap_one(
                e,
                &IdMap {
                    masters: ids.masters.clone(),
                    styles: ids.styles.clone(),
                    ..IdMap::default()
                },
            );
        }
        components.push(copy);
    }
    let mut styles = ours.named_styles.clone();
    for s in &theirs.named_styles {
        let mut copy = s.clone();
        if let Some(new) = ids.styles.get(&s.id) {
            copy.id = new.clone();
        }
        copy.name = unique_name(&mut style_names, &s.name);
        for slot in [&mut copy.stroke, &mut copy.fill, &mut copy.text_color] {
            if let Some(c) = slot.as_mut() {
                rewrite_token(c, &token_map);
            }
        }
        styles.push(copy);
    }

    let mut moved = theirs.clone();
    for e in &mut moved.elements {
        rewrite_element_tokens(e, &token_map);
        if let Some(new) = ids.elements.get(&e.id) {
            e.id = new.clone();
        }
    }
    references::remap_ids(&mut moved.elements, &ids);

    let mut doc = ours.clone();
    let mut changes = Vec::new();
    let group = fresh_id("merged", taken);
    let rects: Vec<[f32; 4]> = moved
        .elements
        .iter()
        .map(|e| element_bounds(&moved, e))
        .collect();
    if let Some(b) = union_all(rects) {
        let (x0, y0) = match content_bounds(ours) {
            Some(r) => (r[0] + r[2] + GAP, r[1]),
            None => (0.0, 0.0),
        };
        let (dx, dy) = (x0 + PAD - b[0], y0 + PAD - b[1]);
        for e in &mut moved.elements {
            e.x += dx;
            e.y += dy;
            if e.group.is_none() {
                e.group = Some(group.clone());
            }
        }
        let title = if theirs.meta.title.trim().is_empty() {
            "Merged drawing".to_string()
        } else {
            theirs.meta.title.clone()
        };
        let mut frame = Element::new("frame", 0.0, 0.0);
        frame.id = fresh_id("merged-frame", taken);
        frame.x = x0;
        frame.y = y0;
        frame.w = b[2] + 2.0 * PAD;
        frame.h = b[3] + 2.0 * PAD;
        frame.label = Some(title);
        frame.group = Some(group.clone());
        changes.push(Change {
            id: frame.id.clone(),
            what: What::Added,
            fields: Vec::new(),
        });
        doc.elements.push(frame);
    }
    for e in &moved.elements {
        changes.push(Change {
            id: e.id.clone(),
            what: What::Added,
            fields: Vec::new(),
        });
    }
    doc.elements.extend(moved.elements.iter().cloned());
    doc.components = components;
    doc.tokens = tokens;
    doc.named_styles = styles;
    doc.requires = ours.requires.union(&theirs.requires).cloned().collect();
    let (assets_needed, assets_copied) = assets(ours, theirs);
    copy_assets(&mut doc, theirs, &assets_copied);
    Composed {
        doc,
        changes,
        assets_needed,
        assets_copied,
    }
}

/// Adopts `theirs` directly onto a blank `ours` canvas without wrapping in a "Merged drawing" frame.
pub fn adopt_blank(ours: &Document, theirs: &Document) -> Composed {
    let mut doc = theirs.clone();
    doc.viewport = ours.viewport.clone();
    if !ours.meta.title.trim().is_empty() && ours.meta.title.trim() != "Untitled drawing" {
        doc.meta.title = ours.meta.title.clone();
    }
    doc.requires = ours.requires.union(&theirs.requires).cloned().collect();
    let (assets_needed, assets_copied) = assets(ours, theirs);
    copy_assets(&mut doc, theirs, &assets_copied);
    let changes = doc
        .elements
        .iter()
        .map(|e| Change {
            id: e.id.clone(),
            what: What::Added,
            fields: Vec::new(),
        })
        .collect();
    Composed {
        doc,
        changes,
        assets_needed,
        assets_copied,
    }
}
