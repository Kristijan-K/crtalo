//! Relationship parts (`.rels`) for one source part, indexed by `Id`.
//!
//! External relationships are recorded but never fetched. Relationship types are
//! compared by their final path segment so strict and transitional namespaces match.

use std::collections::HashMap;

use super::error::{Diag, PptxError};
use super::part::{resolve_target, PartCache, PartSource};
use super::xml;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    /// Final segment of the relationship type URI, e.g. `slide`, `image`, `chart`.
    pub kind: String,
    /// Resolved, normalized package part name. `None` for external targets.
    pub target: Option<String>,
}

/// Relationships declared by one source part.
#[derive(Debug, Default, Clone)]
pub struct Rels {
    by_id: HashMap<String, Relationship>,
}

impl Rels {
    pub fn get(&self, id: &str) -> Option<&Relationship> {
        self.by_id.get(id)
    }

    /// Resolved target of `id` when its kind matches `kind`.
    pub fn target_of(&self, id: &str, kind: &str) -> Option<&str> {
        self.get(id)
            .filter(|r| r.kind == kind)
            .and_then(|r| r.target.as_deref())
    }

    /// Every resolved internal target of `kind`, sorted for deterministic preloading.
    pub fn targets_of_kind(&self, kind: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .by_id
            .values()
            .filter(|r| r.kind == kind)
            .filter_map(|r| r.target.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The single resolved target of `kind`. Ambiguous (several distinct targets) returns `None`
    /// rather than picking one arbitrarily.
    pub fn first_target_of_kind(&self, kind: &str) -> Option<&str> {
        let mut found: Option<&str> = None;
        for rel in self.by_id.values().filter(|r| r.kind == kind) {
            if let Some(t) = rel.target.as_deref() {
                if found.is_some_and(|f| f != t) {
                    return None; // ambiguous: refuse rather than pick arbitrarily
                }
                found = Some(t);
            }
        }
        found
    }
}

/// Name of the `.rels` part for `source_part`, e.g. `ppt/slides/_rels/slide1.xml.rels`.
/// The package root uses `_rels/.rels`.
pub fn rels_part_for(source_part: Option<&str>) -> String {
    match source_part {
        None => "_rels/.rels".to_string(),
        Some(p) => match p.rfind('/') {
            Some(i) => format!("{}/_rels/{}.rels", &p[..i], &p[i + 1..]),
            None => format!("_rels/{p}.rels"),
        },
    }
}

/// Loads and indexes the relationships of `source_part` (`None` = package root).
/// A missing `.rels` part is an empty set, not an error.
pub fn load<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    source_part: Option<&str>,
) -> Result<Rels, PptxError> {
    let rels_name = rels_part_for(source_part);
    if !cache.load(&rels_name)? {
        return Ok(Rels::default());
    }
    let base = source_part.unwrap_or("");
    let mut rels = Rels::default();
    let mut warnings: Vec<Diag> = Vec::new();
    {
        let text = cache.text(&rels_name).unwrap_or_default();
        let doc = xml::parse(text)?;
        for node in doc.root_element().children().filter(roxmltree::Node::is_element) {
            if node.tag_name().name() != "Relationship" {
                continue;
            }
            let (Some(id), Some(ty), Some(raw)) =
                (node.attribute("Id"), node.attribute("Type"), node.attribute("Target"))
            else {
                warnings.push(Diag::warn("malformed_relationship", rels_name.clone()));
                continue;
            };
            let external = node.attribute("TargetMode") == Some("External");
            let kind = ty.rsplit('/').next().unwrap_or("").to_string();
            let target = if external { None } else { resolve_target(base, raw)? };
            // Duplicate IDs are malformed; keep the first and report the rest.
            if rels.by_id.contains_key(id) {
                warnings.push(Diag::warn("duplicate_relationship_id", id.to_string()));
                continue;
            }
            rels.by_id.insert(id.to_string(), Relationship { kind, target });
        }
    }
    for d in warnings {
        cache.warn(d.code, d.detail);
    }
    Ok(rels)
}

/// Convenience used by the package layer: report external relationships once.
pub fn note_externals(rels: &Rels, diags: &mut Vec<Diag>) {
    let n = rels.by_id.values().filter(|r| r.target.is_none()).count();
    if n > 0 {
        diags.push(Diag::warn("external_relationship_ignored", format!("{n} external")));
    }
}
