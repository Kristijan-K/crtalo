//! Deterministic fresh IDs and remapping (F11 helper). Fresh IDs are derived from the base's
//! allocator seed, a namespace (usually the unit key), a local index and a collision salt, and are
//! checked against every existing element/group ID plus everything allocated before. Remapping
//! preserves order and rewires parents, groups, connector bindings and chart table links only to
//! fresh copies; dangling outside targets are dropped or refused, never bound to an existing ID.

use crate::doc_import::api::BaseSnapshot;
use crate::doc_import::types::{Fault, UnitKey, to_hex};
use crate::scene::{Author, Element};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

pub const DEFAULT_MAX_ID_BYTES: usize = 128;

/// Allocates fresh identifiers while avoiding existing and previously allocated ones.
#[derive(Clone, Debug)]
pub struct IdAllocator {
    seed: [u8; 16],
    max_bytes: usize,
    used: HashSet<String>,
}

/// Fresh elements plus the provisional-to-final ID map for source lineage.
#[derive(Clone, Debug, PartialEq)]
pub struct Remapped {
    pub elements: Vec<Element>,
    pub ids: BTreeMap<String, String>,
}

impl IdAllocator {
    /// Creates an allocator seeded with `seed`, avoiding all IDs in `existing`.
    pub fn new(seed: [u8; 16], existing: impl IntoIterator<Item = String>) -> Self {
        IdAllocator {
            seed,
            max_bytes: DEFAULT_MAX_ID_BYTES,
            used: existing.into_iter().filter(|id| !id.is_empty()).collect(),
        }
    }

    /// Like [`IdAllocator::new`], with a tightened host ID byte limit (capped at the live max 128).
    pub fn with_max_bytes(
        seed: [u8; 16],
        existing: impl IntoIterator<Item = String>,
        max_id_bytes: usize,
    ) -> Self {
        let mut allocator = Self::new(seed, existing);
        allocator.max_bytes = max_id_bytes.min(DEFAULT_MAX_ID_BYTES);
        allocator
    }

    /// Creates an allocator for an import into `base`, avoiding every live element and group ID.
    pub fn from_base(base: &BaseSnapshot) -> Self {
        let existing =
            base.document.elements.iter().flat_map(|element| {
                std::iter::once(element.id.clone()).chain(element.group.clone())
            });
        Self::new(base.allocator_seed, existing)
    }

    /// Reserves an additional ID (for example a deleted/lineage or reserved ID from the host).
    pub fn reserve(&mut self, id: impl Into<String>) {
        let id = id.into();
        if !id.is_empty() {
            self.used.insert(id);
        }
    }

    pub fn is_used(&self, id: &str) -> bool {
        self.used.contains(id)
    }

    /// A fresh element ID for `local_index` in `unit`, deterministic from seed, unit and index.
    pub fn fresh_id(&mut self, unit: &UnitKey, local_index: u32) -> Result<String, Fault> {
        self.allocate("el", unit.as_str(), local_index)
    }

    /// A fresh scene ID. `tag` is usually a unit key or `frame` for migrated frame cameras.
    pub fn fresh_scene(&mut self, tag: &str, index: u32) -> Result<String, Fault> {
        self.allocate("scene", tag, index)
    }

    /// A fresh group ID derived from an old group name; collisions retry with a salt.
    pub fn fresh_group(&mut self, old_group: &str) -> Result<String, Fault> {
        self.allocate("grp", old_group, 0)
    }

    fn allocate(&mut self, prefix: &str, namespace: &str, index: u32) -> Result<String, Fault> {
        let fixed = prefix.len() + 1;
        if self.max_bytes < fixed + 2 {
            return Err(Fault::Refused(format!(
                "the host allows at most {} bytes for an element ID, too short for a fresh ID",
                self.max_bytes
            )));
        }
        let hex_chars = (self.max_bytes - fixed).min(32).min(64);
        for salt in 0u32..1_000_000 {
            let mut hasher = Sha256::new();
            hasher.update(b"crtalo-smart-import-id-v1\0");
            hasher.update(self.seed);
            hasher.update((prefix.len() as u32).to_le_bytes());
            hasher.update(prefix.as_bytes());
            hasher.update((namespace.len() as u64).to_le_bytes());
            hasher.update(namespace.as_bytes());
            hasher.update(index.to_le_bytes());
            hasher.update(salt.to_le_bytes());
            let digest = hasher.finalize();
            let hex = to_hex(&digest);
            let candidate = format!("{prefix}_{}", &hex[..hex_chars.min(hex.len())]);
            if self.used.insert(candidate.clone()) {
                return Ok(candidate);
            }
        }
        Err(Fault::Internal(
            "could not allocate a unique element ID".into(),
        ))
    }

    /// Allocates fresh IDs for `elements` in order and rewires internal references. Parent,
    /// binding and chart-table targets outside `elements` are not bound to existing drawings:
    /// parents/bindings are dropped and an outside chart table link is refused.
    pub fn remap_elements(
        &mut self,
        elements: &[Element],
        unit: &UnitKey,
        author: Option<Author>,
    ) -> Result<Remapped, Fault> {
        let mut ids: BTreeMap<String, String> = BTreeMap::new();
        let mut fresh_ids = Vec::with_capacity(elements.len());
        for (index, element) in elements.iter().enumerate() {
            if element.id.is_empty() {
                return Err(Fault::Malformed(
                    "a local element has an empty provisional id".into(),
                ));
            }
            if ids.contains_key(&element.id) {
                return Err(Fault::Malformed(format!(
                    "duplicate provisional element id {}",
                    element.id
                )));
            }
            let fresh = self.fresh_id(unit, index as u32)?;
            ids.insert(element.id.clone(), fresh.clone());
            fresh_ids.push(fresh);
        }
        let mut out = Vec::with_capacity(elements.len());
        let mut groups: BTreeMap<String, String> = BTreeMap::new();
        for (index, original) in elements.iter().enumerate() {
            let mut element = original.clone();
            element.id = fresh_ids[index].clone();
            if let Some(group) = element.group.take() {
                let fresh = match groups.get(&group) {
                    Some(fresh) => fresh.clone(),
                    None => {
                        let fresh = self.fresh_group(&group)?;
                        groups.insert(group, fresh.clone());
                        fresh
                    }
                };
                element.group = Some(fresh);
            }
            element.parent = element.parent.take().and_then(|id| ids.get(&id).cloned());
            if let Some(bindings) = &mut element.bindings {
                bindings.start_id = bindings
                    .start_id
                    .take()
                    .and_then(|id| ids.get(&id).cloned());
                bindings.end_id = bindings.end_id.take().and_then(|id| ids.get(&id).cloned());
                if bindings.start_id.is_none() && bindings.end_id.is_none() {
                    element.bindings = None;
                }
            }
            if let Some(table) = crate::chart_source::linked_table(&element) {
                let Some(fresh_table) = ids.get(&table) else {
                    return Err(Fault::Refused(format!(
                        "chart {} links to table {table} outside the imported elements",
                        original.id
                    )));
                };
                if let Some(chart) = &mut element.chart {
                    chart.text = crate::chart_source::relink(&chart.text, fresh_table);
                }
            }
            element.author = author;
            out.push(element);
        }
        Ok(Remapped { elements: out, ids })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_import::api::BaseSnapshot;
    use crate::scene::{Bindings, ChartData, Document};

    fn unit(key: &str) -> UnitKey {
        UnitKey::new(key).unwrap()
    }

    fn element(id: &str) -> Element {
        let mut e = Element::new("rect", 10.0, 20.0);
        e.id = id.into();
        e
    }

    fn base_with(document: Document) -> BaseSnapshot {
        BaseSnapshot {
            identity: "d".into(),
            revision: 1,
            digest: "0".into(),
            document: std::sync::Arc::new(document),
            presentation: false,
            allocator_seed: [7; 16],
        }
    }

    #[test]
    fn fresh_ids_are_deterministic_and_avoid_existing_ids() {
        let mut doc = Document::default();
        doc.elements
            .push(element("el_00000000000000000000000000000001"));
        let base = base_with(doc);
        let mut a = IdAllocator::from_base(&base);
        let mut b = IdAllocator::from_base(&base);
        let first = a.fresh_id(&unit("slide-1"), 0).unwrap();
        let second = a.fresh_id(&unit("slide-1"), 1).unwrap();
        assert_ne!(first, second);
        assert_eq!(first, b.fresh_id(&unit("slide-1"), 0).unwrap());
        assert!(first.len() <= 128);
        assert!(first.starts_with("el_"));
        assert!(!a.is_used("not-allocated"));
        // A colliding host ID already reserved cannot be produced even with a crafted seed; the
        // allocator uses the full seed in its hash and re-salts on collision.
        let mut reserved = IdAllocator::from_base(&base);
        let candidate = reserved.fresh_id(&unit("slide-1"), 0).unwrap();
        let mut again = IdAllocator::new(base.allocator_seed, [candidate.clone()]);
        let different = again.fresh_id(&unit("slide-1"), 0).unwrap();
        assert_ne!(candidate, different);
    }

    #[test]
    fn remapping_rewires_internal_links_and_never_binds_existing_targets() {
        let mut doc = Document::default();
        doc.elements.push(element("box"));
        let base = base_with(doc);
        let mut allocator = IdAllocator::from_base(&base);
        let mut box_e = element("local-box");
        box_e.group = Some("g".into());
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "local-arrow".into();
        arrow.parent = Some("missing-parent".into());
        arrow.bindings = Some(Bindings {
            start_id: Some("local-box".into()),
            end_id: Some("box".into()),
            ..Bindings::default()
        });
        let elements = vec![box_e, arrow];
        let remapped = allocator
            .remap_elements(&elements, &unit("u1"), Some(Author::Import))
            .unwrap();
        assert_eq!(remapped.elements.len(), 2);
        assert_eq!(remapped.elements[0].id, remapped.ids["local-box"]);
        assert_ne!(remapped.elements[0].id, "box");
        assert!(remapped.elements[0].group.is_some());
        assert_eq!(remapped.elements[1].parent, None);
        let bindings = remapped.elements[1].bindings.as_ref().unwrap();
        assert_eq!(
            bindings.start_id.as_deref(),
            Some(remapped.ids["local-box"].as_str())
        );
        assert_eq!(bindings.end_id, None, "an outside target is dropped");
        assert_eq!(remapped.elements[0].author, Some(Author::Import));
    }

    #[test]
    fn duplicate_provisional_ids_and_outside_chart_links_are_refused() {
        let base = base_with(Document::default());
        let mut allocator = IdAllocator::from_base(&base);
        let dup = vec![element("a"), element("a")];
        assert!(matches!(
            allocator.remap_elements(&dup, &unit("u1"), None),
            Err(Fault::Malformed(_))
        ));
        let mut chart = Element::new("chart", 0.0, 0.0);
        chart.id = "chart".into();
        chart.chart = Some(ChartData {
            text: "chart bar\ndata_from existing-table\n".into(),
            ..ChartData::default()
        });
        assert!(matches!(
            allocator.remap_elements(&[chart], &unit("u1"), None),
            Err(Fault::Refused(_))
        ));
    }

    #[test]
    fn chart_table_links_among_copied_elements_are_relinked() {
        let base = base_with(Document::default());
        let mut allocator = IdAllocator::from_base(&base);
        let mut table = Element::new("table", 0.0, 0.0);
        table.id = "t".into();
        let mut chart = Element::new("chart", 0.0, 0.0);
        chart.id = "c".into();
        chart.chart = Some(ChartData {
            text: "chart bar\ndata_from t\n".into(),
            ..ChartData::default()
        });
        let remapped = allocator
            .remap_elements(&[table, chart], &unit("u1"), Some(Author::Import))
            .unwrap();
        let linked = crate::chart_source::linked_table(&remapped.elements[1]).unwrap();
        assert_eq!(linked, remapped.ids["t"]);
    }
}
