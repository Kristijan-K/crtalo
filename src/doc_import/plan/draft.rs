//! A small composed planning helper (F11/F12 bridge). It turns already-lowered [`LocalUnit`]s into
//! ordered native additions without touching a reader: placement via [`super::layout`], fresh IDs
//! and remapping via [`super::ids`], camera generation via [`super::scenes`], and the pieces of a
//! [`PreparedImport`]. Full option freezing and the public `api::plan` stub remain the
//! integration row's gap; this function is real, deterministic and tested.

use super::super::api::{BaseSnapshot, HostLimits, LeafEntry, LocalUnit, PreparedImport};
use super::super::types::{
    AssetKey, Fault, Issue, JobId, ObjectKey, OptionHashes, PlanOptions, UnitKey,
};
use super::ids::IdAllocator;
use super::layout::{place, placed_rects, translate_elements};
use super::scenes::{SceneAdditions, SceneUnit, scene_elements};
use crate::geometry::{self, Index};
use crate::scene::{Author, Document, Element};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The planned pieces assembled by [`plan_draft`].
#[derive(Clone, Debug, PartialEq)]
pub struct DraftPlan {
    pub additions: Vec<Element>,
    pub source_map: Vec<(UnitKey, ObjectKey, Vec<String>)>,
    pub coverage: Vec<LeafEntry>,
    pub assets: Vec<AssetKey>,
    pub issues: Vec<Issue>,
    pub bounds_before: Option<[f32; 4]>,
    pub bounds_after: [f32; 4],
    /// Top-left position of each selected unit, in selection/source order.
    pub placements: Vec<[f64; 2]>,
    pub scene_additions: SceneAdditions,
}

impl DraftPlan {
    /// Packages the draft into the frozen `PreparedImport` shape. Callers supply the option hashes
    /// their coordinator froze for the job.
    pub fn into_prepared(
        self,
        base: &BaseSnapshot,
        job: JobId,
        generation: u64,
        options: OptionHashes,
    ) -> PreparedImport {
        PreparedImport {
            job,
            generation,
            base_identity: base.identity.clone(),
            base_revision: base.revision,
            base_digest: base.digest.clone(),
            options,
            additions: self.additions,
            source_map: self.source_map,
            coverage: self.coverage,
            assets: self.assets,
            issues: self.issues,
            bounds_before: self.bounds_before,
            bounds_after: self.bounds_after,
        }
    }
}

/// Composes deterministic placement, ID remapping, scene generation and lineage for `units`.
/// Units are taken in `opts.units` order when that list is non-empty (missing keys are refused),
/// otherwise in the slice order; source order remains the caller's responsibility.
pub fn plan_draft(
    base: &BaseSnapshot,
    units: &[LocalUnit],
    opts: &PlanOptions,
    job: JobId,
) -> Result<DraftPlan, Fault> {
    let ordered = select_units(units, opts)?;
    let sizes: Vec<[f64; 2]> = ordered.iter().map(|unit| unit.world).collect();
    let positions = place(&sizes, &opts.layout, opts.anchor)?;
    let rects = placed_rects(&positions, &sizes)?;

    let mut hasher = Sha256::new();
    hasher.update(b"crtalo-smart-import-plan-seed-v1");
    hasher.update(base.allocator_seed);
    hasher.update(job.0);
    let digest = hasher.finalize();
    let mut seed = [0u8; 16];
    seed.copy_from_slice(&digest[..16]);
    let existing = base
        .document
        .elements
        .iter()
        .flat_map(|element| std::iter::once(element.id.clone()).chain(element.group.clone()));
    let mut allocator = IdAllocator::new(seed, existing);

    let limits = HostLimits::default();
    let mut additions = Vec::new();
    let mut source_map = Vec::new();
    let mut coverage = Vec::new();
    let mut assets: BTreeSet<AssetKey> = BTreeSet::new();
    let mut issues = Vec::new();
    let mut scene_units = Vec::with_capacity(ordered.len());
    for (index, unit) in ordered.iter().enumerate() {
        let remapped = allocator.remap_elements(&unit.elements, &unit.key, Some(Author::Import))?;
        let mut elements = remapped.elements;
        translate_elements(&mut elements, positions[index], &limits)?;
        for entry in &unit.source_map {
            let mut final_ids = Vec::with_capacity(entry.elements.len());
            for provisional in &entry.elements {
                let fresh = remapped.ids.get(provisional).ok_or_else(|| {
                    Fault::Malformed(format!(
                        "source map for {} refers to unknown local element {provisional}",
                        entry.object.as_str()
                    ))
                })?;
                final_ids.push(fresh.clone());
            }
            source_map.push((unit.key.clone(), entry.object.clone(), final_ids));
        }
        coverage.extend(unit.ledger.iter().cloned());
        assets.extend(unit.assets.iter().copied());
        issues.extend(unit.issues.iter().cloned());
        scene_units.push(SceneUnit {
            key: unit.key.clone(),
            label: unit.label.clone(),
            rect: rects[index],
            notes: unit.notes.clone(),
        });
        additions.extend(elements);
    }
    let scene_additions =
        scene_elements(base.document.as_ref(), &mut allocator, &scene_units, opts)?;
    additions.extend(scene_additions.elements.iter().cloned());

    let bounds_before = document_bounds(base.document.as_ref());
    let mut candidate = base.document.as_ref().clone();
    candidate.elements.extend(additions.iter().cloned());
    let bounds_after = candidate_bounds(&candidate, &additions).unwrap_or([0.0; 4]);
    Ok(DraftPlan {
        additions,
        source_map,
        coverage,
        assets: assets.into_iter().collect(),
        issues,
        bounds_before,
        bounds_after,
        placements: positions,
        scene_additions,
    })
}

fn select_units<'a>(
    units: &'a [LocalUnit],
    opts: &PlanOptions,
) -> Result<Vec<&'a LocalUnit>, Fault> {
    if opts.units.is_empty() {
        return Ok(units.iter().collect());
    }
    let by_key: BTreeMap<&str, &LocalUnit> =
        units.iter().map(|unit| (unit.key.as_str(), unit)).collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(opts.units.len());
    for spec in &opts.units {
        if !seen.insert(spec.key.as_str()) {
            return Err(Fault::Malformed(format!(
                "unit {} is selected more than once",
                spec.key.as_str()
            )));
        }
        let unit = by_key.get(spec.key.as_str()).copied().ok_or_else(|| {
            Fault::Malformed(format!(
                "selected unit {} has no local conversion",
                spec.key.as_str()
            ))
        })?;
        out.push(unit);
    }
    Ok(out)
}

fn content_bounds(document: &Document, elements: &[Element]) -> Option<[f32; 4]> {
    let index = Index::new(document);
    let mut bounds: Option<[f32; 4]> = None;
    for element in elements.iter().filter(|element| element.kind != "scene") {
        let rect = geometry::bounds(&index, element);
        bounds = Some(match bounds {
            None => rect,
            Some(current) => geometry::union(current, rect),
        });
    }
    bounds
}

fn document_bounds(document: &Document) -> Option<[f32; 4]> {
    content_bounds(document, &document.elements)
}

fn candidate_bounds(candidate: &Document, additions: &[Element]) -> Option<[f32; 4]> {
    let _ = additions;
    document_bounds(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_import::api::{BaseSnapshot, LeafEntry, LocalUnit, SourceMapEntry};
    use crate::doc_import::publish::validate_prepared;
    use crate::doc_import::types::{
        AiOptions, ConvertOptions, Fidelity, IssueCode, Layout, PlanOptions, SceneMode, UnitKind,
        UnitSpec,
    };
    use crate::scene::{Bindings, Document, Element};
    use std::sync::Arc;

    fn unit_key(key: &str) -> UnitKey {
        UnitKey::new(key).unwrap()
    }

    fn base_with(doc: Document) -> BaseSnapshot {
        BaseSnapshot {
            identity: "dest".into(),
            revision: 2,
            digest: "digest".into(),
            document: Arc::new(doc),
            presentation: false,
            allocator_seed: [4; 16],
        }
    }

    fn local(key: &str, ordinal: u32, x: f32) -> LocalUnit {
        let mut box_e = Element::new("rect", x, 0.0);
        box_e.id = "local-box".into();
        box_e.group = Some("g".into());
        let mut arrow = Element::new("arrow", x + 10.0, 10.0);
        arrow.id = "local-arrow".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("local-box".into()),
            end_id: None,
            ..Default::default()
        });
        let key = unit_key(key);
        let object = ObjectKey::new("shape-1").unwrap();
        LocalUnit {
            key,
            ordinal,
            label: format!("Slide {ordinal}"),
            world: [640.0, 360.0],
            elements: vec![box_e, arrow],
            assets: Vec::new(),
            source_map: vec![SourceMapEntry {
                object: object.clone(),
                elements: vec!["local-box".into(), "local-arrow".into()],
            }],
            ledger: vec![LeafEntry {
                unit: unit_key(&format!("u{ordinal}")),
                object,
                status: Fidelity::Native,
            }],
            issues: Vec::new(),
            notes: Some("speaker note".into()),
        }
    }

    fn opts(keys: &[&str], layout: Layout) -> PlanOptions {
        PlanOptions {
            units: keys
                .iter()
                .map(|key| UnitSpec {
                    key: unit_key(key),
                    mode: Default::default(),
                    conversion: Default::default(),
                    ocr: false,
                    include_hidden: false,
                })
                .collect(),
            scenes: SceneMode::Scenes,
            layout,
            anchor: [0.0, 0.0],
            notes: true,
            include_charts: false,
            destination: Default::default(),
            frames: Default::default(),
        }
    }

    #[test]
    fn plan_draft_places_remaps_generates_scenes_and_validates() {
        let frame = {
            let mut e = Element::new("frame", 0.0, 0.0);
            e.id = "old-frame".into();
            e.x = 0.0;
            e.y = 0.0;
            e.label = Some("Old".into());
            e
        };
        let mut doc = Document::default();
        doc.elements.push(frame);
        let base = base_with(doc);
        let units = vec![local("u1", 1, 0.0), local("u2", 2, 0.0)];
        let job = JobId::random();
        let options = opts(&["u1", "u2"], Layout::Grid { columns: 2 });
        let draft = plan_draft(&base, &units, &options, job).unwrap();
        // Two content elements per unit + 1 migrated frame camera + 2 imported scenes.
        assert_eq!(draft.additions.len(), 7);
        assert_eq!(draft.placements[0], [0.0, 0.0]);
        assert_eq!(draft.placements[1], [720.0, 0.0], "640 + 80 gutter");
        assert_eq!(draft.scene_additions.migrated_frames, 1);
        assert_eq!(draft.scene_additions.imported_scenes, 2);
        assert_eq!(draft.source_map.len(), 2);
        assert_eq!(draft.coverage.len(), 2);
        assert_eq!(draft.bounds_before, Some([0.0, 0.0, 640.0, 400.0]));
        // IDs are fresh and internal connector binding points at the remapped box.
        let ids: BTreeSet<&str> = draft.additions.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), draft.additions.len());
        assert!(!ids.contains("old-frame"));
        let arrow = draft.additions.iter().find(|e| e.kind == "arrow").unwrap();
        let target = arrow
            .bindings
            .as_ref()
            .unwrap()
            .start_id
            .as_deref()
            .unwrap();
        assert!(
            draft
                .additions
                .iter()
                .any(|e| e.id == target && e.kind == "rect")
        );
        // Scene elements are appended after content and carry source-sized cameras.
        let scenes: Vec<&Element> = draft
            .additions
            .iter()
            .filter(|e| e.kind == "scene")
            .collect();
        assert_eq!(scenes.len(), 3);
        assert_eq!(
            scenes
                .iter()
                .map(|s| s.scene.as_ref().unwrap().order)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(
            scenes[2].scene.as_ref().unwrap().notes.as_deref(),
            Some("speaker note")
        );

        let prepared = draft.into_prepared(
            &base,
            job,
            1,
            crate::doc_import::types::OptionHashes::new(
                &ConvertOptions::default(),
                &options,
                &AiOptions::default(),
            ),
        );
        let report = validate_prepared(&base, &prepared, &HostLimits::default()).unwrap();
        assert!(!report.blocked, "{:?}", report.issues);
        assert_eq!(report.additions.elements, 7);
        assert_eq!(report.additions.scenes, 3);
    }

    #[test]
    fn planning_is_deterministic_for_a_job_and_stable_under_selection_order() {
        let base = base_with(Document::default());
        let units = vec![local("u1", 1, 0.0), local("u2", 2, 0.0)];
        let job = JobId::random();
        let options = opts(&["u1", "u2"], Layout::Vertical);
        let a = plan_draft(&base, &units, &options, job).unwrap();
        let b = plan_draft(&base, &units, &options, job).unwrap();
        assert_eq!(a.additions, b.additions);
        assert_eq!(a.source_map, b.source_map);
        // Selection order is opts.units order, not click order.
        let reversed = opts(&["u2", "u1"], Layout::Vertical);
        let c = plan_draft(&base, &units, &reversed, job).unwrap();
        assert_eq!(a.additions[0].id, b.additions[0].id);
        assert_eq!(c.source_map[0].0, unit_key("u2"));
        // Missing selection key and duplicate selection are refused.
        let missing = opts(&["u9"], Layout::Vertical);
        assert!(matches!(
            plan_draft(&base, &units, &missing, job),
            Err(Fault::Malformed(_))
        ));
        let duplicate = opts(&["u1", "u1"], Layout::Vertical);
        assert!(matches!(
            plan_draft(&base, &units, &duplicate, job),
            Err(Fault::Malformed(_))
        ));
        // A different job nonce gives different IDs.
        let d = plan_draft(&base, &units, &options, JobId::random()).unwrap();
        assert_ne!(a.additions[0].id, d.additions[0].id);
        let _ = UnitKind::Slide;
        let _ = IssueCode::Internal;
    }
}
