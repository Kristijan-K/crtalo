//! The merge functions the service answers (docs/next/merge-drawings.md section 9): `crtalo.merge.analyze`,
//! and the drawing a merge reads when it names one by id (`canvas.merge.begin({ from: { drawing } })`).
use std::path::Path;

use super::super::Service;
use super::persistence;
use crate::canvas_api::copy_import;
use crate::merge::engine::{self, HunkKind, Kind, Options};
use crate::scene::Document;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// A drawing of this service, read for a merge: its document and its referenced images.
pub(super) fn load_source(
    s: &Service,
    id: &str,
) -> Result<crate::canvas_api::merge_calls::MergeSource, String> {
    let (draft, _job, _dir, _bytes) = persistence::load(s, id).map_err(|e| e.to_string())?;
    let mut names = BTreeSet::new();
    for e in draft
        .document
        .elements
        .iter()
        .chain(draft.document.components.iter().flat_map(|c| c.elements.iter()))
    {
        if let Some(img) = &e.image {
            names.insert(img.asset.clone());
        }
    }
    let mut images = Vec::new();
    for name in names {
        if let Ok(bytes) = crate::assets::load_from(&draft.assets, &name) {
            images.push((name, bytes));
        }
    }
    Ok(((*draft.document).clone(), images))
}

/// `crtalo.merge.analyze({ours, theirs})`: the kind of merge theirs into ours would be, and how many changes
/// apply and conflict. Nothing is started.
pub(super) fn analyze(s: &Service, args: &Value) -> Result<Value, String> {
    let ours = source_of(s, args.get("ours"), "ours")?;
    let theirs = source_of(s, args.get("theirs"), "theirs")?;
    let base = engine::find_base_doc(&ours, &theirs);
    let kind = engine::analyze(&ours, &theirs, base.as_ref());
    let result = engine::merge_with(&ours, &theirs, base.as_ref(), Options::default());
    let disp = engine::disposition(&ours, &result, false);
    let conflicts = result
        .hunks
        .iter()
        .filter(|h| h.kind == HunkKind::Conflict)
        .count();
    let overlaps = result.hunks.len().saturating_sub(conflicts);
    Ok(json!({
        "kind": kind.name(),
        "disposition": disp.name(),
        "same_drawing": kind != Kind::Unrelated,
        "applied_count": result.applied.len(),
        "conflicts_count": conflicts,
        "overlaps_count": overlaps,
    }))
}

/// A drawing id, or an absolute path to a drawing in the import folder (read by copy_import's rules).
fn source_of(s: &Service, value: Option<&Value>, which: &str) -> Result<Document, String> {
    let text = value.and_then(Value::as_str).ok_or_else(|| {
        format!("{which} is a drawing id, or an absolute path to a .rune-canvas.json file in the import folder")
    })?;
    if Path::new(text).is_absolute() {
        let root = s.import_root.as_ref().ok_or(
            "Reading a drawing by path is off: start the service with --import-root <folder>",
        )?;
        let file = copy_import::locate(root, text)?;
        let bytes = copy_import::read_file(&file)?;
        let folder = crate::assets::folder_for(&file);
        Ok(copy_import::plan(&bytes, &folder)?.document)
    } else {
        load_source(s, text).map(|(document, _)| document)
    }
}
