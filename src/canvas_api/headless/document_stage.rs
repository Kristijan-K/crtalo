//! The service side of `canvas.documents` (docs/next/smart-import.md sections 10 and 8.2): the resolver a
//! drawing run uses to read a prepared plan, and the limits a backend's answers must meet before the
//! service keeps them. Nothing here writes a file or a drawing.
use super::super::Service;
use super::document_tickets::{Store, owner, store_for};
use crate::canvas_api::doc_backend::{self, PreparedImport, Probed};
use std::sync::Arc;
use std::time::SystemTime;

/// Most units one source may enumerate (smart-import.md section 4.2).
const MAX_UNITS: usize = 2_000;
/// Longest unit key, in bytes.
const MAX_KEY: usize = 256;
/// Largest encoded asset, in bytes (smart-import.md section 8.2: per image 32 MiB).
const MAX_ASSET: usize = 32 * 1024 * 1024;
/// Largest total of an import's assets, in bytes (256 MiB).
const MAX_ASSETS_TOTAL: usize = 256 * 1024 * 1024;

/// The frozen plan `plan` names, for a drawing run that imports into `drawing`. The caller is this
/// service's owner, so another client's plan is refused as unknown.
pub(super) fn resolve(
    s: &Service,
    plan: &str,
    drawing: &str,
) -> Result<Arc<PreparedImport>, String> {
    let shared = store_for(&s.root);
    let mut store: std::sync::MutexGuard<'_, Store> =
        shared.lock().unwrap_or_else(|e| e.into_inner());
    store.plan(&owner(), plan, drawing, SystemTime::now())
}

/// Checks a backend's probe answer before it is shown: units number 1 to n in order, keys are short
/// and distinct (a key names one unit within its source).
pub(super) fn check_probed(probed: &Probed) -> Result<(), String> {
    if probed.units.len() > MAX_UNITS {
        return Err(format!(
            "budget_exceeded: the source has {} units; the limit is {MAX_UNITS}. Import it in parts.",
            probed.units.len()
        ));
    }
    let mut keys = std::collections::BTreeSet::new();
    for (index, unit) in probed.units.iter().enumerate() {
        if unit.ordinal as usize != index + 1 {
            return Err("reader_error: unit ordinals must run 1 to n in source order".into());
        }
        if unit.key.len() > MAX_KEY {
            return Err("reader_error: a unit key is longer than 256 bytes".into());
        }
        if !keys.insert(unit.key.as_str()) {
            return Err("reader_error: two units share the same key".into());
        }
    }
    Ok(())
}

/// Checks a backend's prepared import before it is frozen: element and asset budgets, in-range unit
/// ranges, and no scene or frame elements (the import makes those, not the reader).
pub(super) fn check_prepared(data: &PreparedImport) -> Result<(), String> {
    if data.elements.len() > doc_backend::MAX_PREPARED_ELEMENTS {
        return Err(format!(
            "budget_exceeded: the conversion has {} elements; the limit is {}. Select fewer units.",
            data.elements.len(),
            doc_backend::MAX_PREPARED_ELEMENTS
        ));
    }
    for unit in &data.units {
        if unit.first + unit.count > data.elements.len() {
            return Err("reader_error: a unit's element range is outside the conversion".into());
        }
    }
    if data
        .elements
        .iter()
        .any(|e| e.kind == "scene" || e.kind == "frame")
    {
        return Err(
            "reader_error: scenes and frames are made by the import, not by the reader".into(),
        );
    }
    let mut total = 0usize;
    let mut keys = std::collections::BTreeSet::new();
    for asset in &data.assets {
        if !keys.insert(asset.key.as_str()) {
            return Err("reader_error: two assets share a key".into());
        }
        if asset.bytes.len() > MAX_ASSET {
            return Err("budget_exceeded: an asset is larger than 32 MiB".into());
        }
        total += asset.bytes.len();
    }
    if total > MAX_ASSETS_TOTAL {
        return Err("budget_exceeded: the assets total more than 256 MiB".into());
    }
    Ok(())
}
