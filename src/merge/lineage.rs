//! Drawing lineage (meta.lineage): which drawing a copy came from, the state it was copied from, and
//! the merges made into it. Design: docs/next/merge-drawings.md, section 3.
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use super::hash;
use crate::scene::Document;

/// Merges kept in a drawing's history.
pub const MERGE_HISTORY: usize = 20;
/// An encoded base snapshot above this size is not embedded; the manifest alone is kept.
pub const SNAPSHOT_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Lineage {
    /// "d_" and twelve hex characters, made once when a drawing is first copied or merged.
    #[serde(default)]
    pub drawing_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<Fork>,
    /// The state at the fork: what every element, the order, the meta and each library entry hashed to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Manifest>,
    /// The base state itself: deflate (miniz_oxide) then base64. Checked against the manifest before use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_doc: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<MergeRecord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fork {
    /// The drawing id of the drawing this was copied from.
    pub from: String,
    /// The content hash of that drawing when it was copied.
    pub at: String,
    pub unix_ms: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub how: ForkHow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForkHow {
    SaveAs,
    LiveCopy,
    Download,
    ImportCopy,
    Offline,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Element id to content hash.
    #[serde(default)]
    pub elements: BTreeMap<String, String>,
    /// The element ids in z-order.
    #[serde(default)]
    pub order: Vec<String>,
    /// The hash of the meta (without lineage).
    #[serde(default)]
    pub meta: String,
    /// "component:<id>", "token:<name>" or "style:<id>" to content hash.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub library: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MergeRecord {
    /// The drawing id of the copy merged in ("" when it had none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// The content hash of the drawing after the merge.
    pub at: String,
    pub unix_ms: u64,
    /// Conflict hunks the merge had.
    pub conflicts: u32,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// "d_" and twelve hex characters.
pub fn new_drawing_id() -> String {
    let hex = uuid::Uuid::new_v4().simple().to_string();
    format!("d_{}", &hex[..12])
}

/// The drawing's id, made and kept on first use.
pub fn ensure_drawing_id(doc: &mut Document) -> String {
    let lineage = doc.meta.lineage.get_or_insert_with(Lineage::default);
    if lineage.drawing_id.is_empty() {
        lineage.drawing_id = new_drawing_id();
    }
    lineage.drawing_id.clone()
}

/// The content hashes of a drawing, as a manifest.
pub fn manifest(doc: &Document) -> Manifest {
    let mut library = BTreeMap::new();
    for c in &doc.components {
        library.insert(format!("component:{}", c.id), hash::of(c));
    }
    for t in &doc.tokens {
        library.insert(format!("token:{}", t.name), hash::of(t));
    }
    for s in &doc.named_styles {
        library.insert(format!("style:{}", s.id), hash::of(s));
    }
    Manifest {
        elements: doc
            .elements
            .iter()
            .map(|e| (e.id.clone(), hash::element(e)))
            .collect(),
        order: doc.elements.iter().map(|e| e.id.clone()).collect(),
        meta: hash::meta(&doc.meta),
        library,
    }
}

/// The base state of a drawing as deflated JSON and base64, or None when it is too large to embed.
/// The drawing's own lineage is left out of the snapshot.
pub fn snapshot(doc: &Document) -> Option<String> {
    let mut copy = doc.clone();
    copy.meta.lineage = None;
    copy.embedded_assets.clear();
    let json = serde_json::to_vec(&copy).ok()?;
    let packed = miniz_oxide::deflate::compress_to_vec(&json, 6);
    let text = base64::engine::general_purpose::STANDARD.encode(packed);
    (text.len() <= SNAPSHOT_LIMIT).then_some(text)
}

/// The embedded base state, if it decodes and its manifest is the one the lineage records.
pub fn base_snapshot(lineage: &Lineage) -> Option<Document> {
    let text = lineage.base_doc.as_ref()?;
    let packed = base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()?;
    let json =
        miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, 4 * SNAPSHOT_LIMIT).ok()?;
    let doc: Document = serde_json::from_slice(&json).ok()?;
    let expected = lineage.base.as_ref()?;
    (manifest(&doc) == *expected).then_some(doc)
}

/// A copy of the drawing that records where it came from. The source keeps its id; the copy keeps
/// it too (it is a fork of the same drawing), and carries the source's state as its base.
pub fn fork(source: &mut Document, how: ForkHow, by: &str, unix_ms: u64) -> Document {
    let id = ensure_drawing_id(source);
    let at = hash::document(source);
    let base = manifest(source);
    let base_doc = snapshot(source);
    let merges = source
        .meta
        .lineage
        .as_ref()
        .map(|l| l.merges.clone())
        .unwrap_or_default();
    let mut copy = source.clone();
    copy.meta.lineage = Some(Lineage {
        drawing_id: id.clone(),
        fork: Some(Fork {
            from: id,
            at,
            unix_ms,
            by: by.to_string(),
            how,
        }),
        base: Some(base),
        base_doc,
        merges,
    });
    copy
}

/// Appends a merge to the drawing's history (the last MERGE_HISTORY are kept).
pub fn record_merge(doc: &mut Document, from: &str, conflicts: u32, unix_ms: u64) {
    let at = hash::document(doc);
    let lineage = doc.meta.lineage.get_or_insert_with(Lineage::default);
    lineage.merges.push(MergeRecord {
        from: from.to_string(),
        at,
        unix_ms,
        conflicts,
    });
    let excess = lineage.merges.len().saturating_sub(MERGE_HISTORY);
    lineage.merges.drain(..excess);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Element;

    fn sample() -> Document {
        let mut d = Document::default();
        d.elements.push(Element {
            id: "rect-1".into(),
            kind: "rect".into(),
            w: 10.0,
            h: 10.0,
            ..Default::default()
        });
        d
    }

    #[test]
    fn drawing_ids_have_the_documented_shape() {
        let id = new_drawing_id();
        assert_eq!(id.len(), 14);
        assert!(id.starts_with("d_"));
        assert!(id[2..].chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn fork_keeps_the_id_and_embeds_a_verified_base() {
        let mut source = sample();
        let copy = fork(&mut source, ForkHow::SaveAs, "Ana", 42);
        let copy_lineage = copy.meta.lineage.clone().expect("the copy has lineage");
        let source_id = source.meta.lineage.as_ref().unwrap().drawing_id.clone();
        assert_eq!(copy_lineage.drawing_id, source_id);
        let fork = copy_lineage.fork.clone().expect("the fork is recorded");
        assert_eq!(fork.from, source_id);
        assert_eq!(fork.how, ForkHow::SaveAs);
        assert_eq!(fork.by, "Ana");
        assert_eq!(base_snapshot(&copy_lineage), Some(sample()));
    }

    #[test]
    fn a_base_that_does_not_match_its_manifest_is_refused() {
        let mut source = sample();
        let copy = fork(&mut source, ForkHow::Download, "", 1);
        let mut lineage = copy.meta.lineage.unwrap();
        lineage.base.as_mut().unwrap().meta = "0000000000000000".into();
        assert_eq!(base_snapshot(&lineage), None);
    }

    #[test]
    fn merge_history_keeps_the_last_twenty() {
        let mut doc = sample();
        for n in 0..25 {
            record_merge(&mut doc, "d_x", n, 0);
        }
        let merges = &doc.meta.lineage.unwrap().merges;
        assert_eq!(merges.len(), MERGE_HISTORY);
        assert_eq!(merges[0].conflicts, 5);
    }
}
