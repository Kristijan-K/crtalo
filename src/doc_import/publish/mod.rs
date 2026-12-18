//! Result validation (F12 helper). [`validate_candidate`] checks fresh additions against the
//! frozen base and host limits; [`validate_prepared`] additionally checks the frozen base identity
//! and carries prepared/unit issues. Neither mutates the base or promotes assets.

use super::api::{BaseSnapshot, Counts, HostLimits, LeafEntry, PreparedImport, Report};
use super::types::{AssetKey, Fault, Fidelity, Issue, IssueCode, ObjectKey, Severity, UnitKey};
use crate::scene::{Document, Element};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const HIGH_UNIT_ELEMENTS_WARN: usize = 200;
const HIGH_ASSET_COUNT_WARN: usize = 64;

/// Validates one candidate addition set against `base` and `limits`. Candidate content problems
/// are returned as blocking issues in the [`Report`]; only an internal failure (for example a
/// serialization failure) is an `Err`.
pub fn validate_candidate(
    base: &BaseSnapshot,
    additions: &[Element],
    source_map: &[(UnitKey, ObjectKey, Vec<String>)],
    coverage: &[LeafEntry],
    assets: &[AssetKey],
    limits: &HostLimits,
) -> Result<Report, Fault> {
    let (issues, counts, document_bytes) =
        candidate_issues(base, additions, source_map, coverage, assets, limits)?;
    Ok(report_from(issues, counts, document_bytes))
}

/// Validates a frozen [`PreparedImport`] against `base` and `limits`, checking stale base identity
/// as well as the candidate document, lineage and assets.
pub fn validate_prepared(
    base: &BaseSnapshot,
    prepared: &PreparedImport,
    limits: &HostLimits,
) -> Result<Report, Fault> {
    let mut issues = Vec::new();
    if prepared.base_identity != base.identity
        || prepared.base_revision != base.revision
        || prepared.base_digest != base.digest
    {
        issues.push(
            Issue::new(IssueCode::StaleBase, Severity::Block)
                .with_detail("the destination drawing changed since this import was planned"),
        );
    }
    issues.extend(prepared.issues.iter().cloned());
    let (candidate, counts, document_bytes) = candidate_issues(
        base,
        &prepared.additions,
        &prepared.source_map,
        &prepared.coverage,
        &prepared.assets,
        limits,
    )?;
    issues.extend(candidate);
    Ok(report_from(issues, counts, document_bytes))
}

fn report_from(mut issues: Vec<Issue>, counts: Counts, document_bytes: u64) -> Report {
    issues.sort_by_key(|issue| match issue.severity {
        Severity::Block => 0,
        Severity::Warn => 1,
        Severity::Info => 2,
    });
    let blocked = issues.iter().any(|issue| issue.severity == Severity::Block);
    if issues.len() > 100 {
        issues.truncate(100);
    }
    Report {
        additions: counts,
        issues,
        blocked,
        document_bytes,
    }
}

fn candidate_issues(
    base: &BaseSnapshot,
    additions: &[Element],
    source_map: &[(UnitKey, ObjectKey, Vec<String>)],
    coverage: &[LeafEntry],
    assets: &[AssetKey],
    limits: &HostLimits,
) -> Result<(Vec<Issue>, Counts, u64), Fault> {
    let mut issues = Vec::new();
    let block = |issues: &mut Vec<Issue>, code: IssueCode, detail: String| {
        issues.push(Issue::new(code, Severity::Block).with_detail(&detail));
    };
    if limits.read_only {
        block(
            &mut issues,
            IssueCode::ScopeDenied,
            "the destination drawing is read-only".into(),
        );
    }
    let coord_limit = limits.max_coord.min(1_000_000.0);
    let id_limit = limits.max_id_bytes.min(128);
    let label_limit = limits.max_label_bytes.min(50_000);
    let notes_limit = limits.max_notes_chars.min(crate::scene::MAX_SCENE_NOTES);

    let base_ids: HashSet<&str> = base
        .document
        .elements
        .iter()
        .map(|element| element.id.as_str())
        .collect();
    if base.document.elements.len().saturating_add(additions.len()) > limits.max_elements {
        block(
            &mut issues,
            IssueCode::BudgetExceeded,
            format!(
                "the drawing would have {} elements, over the limit of {}",
                base.document.elements.len().saturating_add(additions.len()),
                limits.max_elements
            ),
        );
    }
    let mut addition_ids: HashSet<&str> = HashSet::new();
    for element in additions {
        if element.id.is_empty()
            || element.id.len() > id_limit
            || base_ids.contains(element.id.as_str())
            || !addition_ids.insert(element.id.as_str())
        {
            block(
                &mut issues,
                IssueCode::Internal,
                format!(
                    "the imported element id {:?} is missing, duplicated, too long or already in the drawing",
                    element.id
                ),
            );
        }
        if ![
            element.x,
            element.y,
            element.w,
            element.h,
            element.style.stroke_width,
            element.style.corner_radius,
            element.style.roughness,
        ]
        .iter()
        .all(|value| value.is_finite() && f64::from(value.abs()) <= coord_limit)
            || element.w < 0.0
            || element.h < 0.0
        {
            block(
                &mut issues,
                IssueCode::BudgetExceeded,
                format!(
                    "element {} has a non-finite, negative or over-limit coordinate",
                    element.id
                ),
            );
        }
        if element
            .label
            .as_ref()
            .is_some_and(|label| label.len() > label_limit)
        {
            block(
                &mut issues,
                IssueCode::BudgetExceeded,
                format!(
                    "element {} has a label longer than the limit of {label_limit} bytes",
                    element.id
                ),
            );
        }
        if element
            .scene
            .as_ref()
            .and_then(|scene| scene.notes.as_ref())
            .is_some_and(|notes| notes.chars().count() > notes_limit)
        {
            block(
                &mut issues,
                IssueCode::BudgetExceeded,
                format!(
                    "element {} has notes longer than the limit of {notes_limit} characters",
                    element.id
                ),
            );
        }
    }
    // References from imported elements must stay inside the imported addition set; they must
    // never silently bind to an existing drawing element with a matching ID.
    for element in additions {
        if let Some(parent) = element.parent.as_deref() {
            if !addition_ids.contains(parent) {
                block(
                    &mut issues,
                    IssueCode::Internal,
                    format!(
                        "element {} has a parent outside the imported elements",
                        element.id
                    ),
                );
            }
        }
        if let Some(bindings) = &element.bindings {
            for target in [&bindings.start_id, &bindings.end_id].into_iter().flatten() {
                if !addition_ids.contains(target.as_str()) {
                    block(
                        &mut issues,
                        IssueCode::Internal,
                        format!(
                            "connector {} binds to a target outside the imported elements",
                            element.id
                        ),
                    );
                }
            }
        }
        if let Some(table) = crate::chart_source::linked_table(element) {
            if !addition_ids.contains(table.as_str()) {
                block(
                    &mut issues,
                    IssueCode::Internal,
                    format!(
                        "chart {} links to a table outside the imported elements",
                        element.id
                    ),
                );
            }
        }
    }
    // Every image addition must name a staged asset key.
    let asset_keys: BTreeSet<String> = assets.iter().map(AssetKey::hex).collect();
    for element in additions {
        if let Some(image) = &element.image {
            let hash = asset_hash(&image.asset);
            if !hash.is_some_and(|hash| asset_keys.contains(hash)) {
                block(
                    &mut issues,
                    IssueCode::DependencyMissing,
                    format!("image {} is not backed by a staged asset", element.id),
                );
            }
        }
    }
    // Source lineage and fidelity ledger checks.
    let mut source_objects: HashSet<(String, String)> = HashSet::new();
    for (unit, object, element_ids) in source_map {
        source_objects.insert((unit.as_str().to_owned(), object.as_str().to_owned()));
        for id in element_ids {
            if !addition_ids.contains(id.as_str()) {
                block(
                    &mut issues,
                    IssueCode::Internal,
                    format!(
                        "source map for {} refers to an element that is not in the candidate",
                        object.as_str()
                    ),
                );
            }
        }
    }
    let mut coverage_seen: HashMap<(String, String), usize> = HashMap::new();
    for entry in coverage {
        let key = (
            entry.unit.as_str().to_owned(),
            entry.object.as_str().to_owned(),
        );
        *coverage_seen.entry(key).or_default() += 1;
    }
    for ((unit, object), count) in &coverage_seen {
        if *count > 1 {
            block(
                &mut issues,
                IssueCode::Internal,
                format!(
                    "fidelity ledger has {count} entries for {object} in {unit}; each leaf must map exactly once"
                ),
            );
        }
    }
    for (unit, object) in &source_objects {
        if !coverage_seen.contains_key(&(unit.clone(), object.clone())) {
            block(
                &mut issues,
                IssueCode::Internal,
                format!("source object {object} in {unit} has no fidelity entry"),
            );
        }
    }
    for entry in coverage {
        if !matches!(entry.status, Fidelity::Excluded { .. }) {
            let key = (
                entry.unit.as_str().to_owned(),
                entry.object.as_str().to_owned(),
            );
            if !source_objects.contains(&key) {
                block(
                    &mut issues,
                    IssueCode::Internal,
                    format!(
                        "fidelity entry for {} in {} has no produced elements",
                        entry.object.as_str(),
                        entry.unit.as_str()
                    ),
                );
            }
        }
    }

    let mut candidate: Document = base.document.as_ref().clone();
    candidate.elements.extend(additions.iter().cloned());
    if let Err(error) = candidate.validate() {
        block(
            &mut issues,
            IssueCode::Internal,
            format!("the combined drawing does not validate: {error}"),
        );
    }
    let serialized = serde_json::to_vec(&candidate)
        .map_err(|error| Fault::Internal(format!("cannot serialize the candidate: {error}")))?;
    let document_bytes = serialized.len() as u64;
    if document_bytes > limits.max_document_bytes {
        block(
            &mut issues,
            IssueCode::BudgetExceeded,
            format!(
                "the candidate drawing is {document_bytes} bytes, over the limit of {}",
                limits.max_document_bytes
            ),
        );
    }
    if !candidate.embedded_assets.is_empty() {
        let embedded: u64 = candidate
            .embedded_assets
            .values()
            .map(|encoded| {
                use base64::Engine;
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map(|bytes| bytes.len() as u64)
                    .unwrap_or(encoded.len() as u64)
            })
            .sum();
        if embedded > limits.max_embedded_bytes {
            block(
                &mut issues,
                IssueCode::BudgetExceeded,
                format!(
                    "the candidate embeds {embedded} bytes, over the limit of {}",
                    limits.max_embedded_bytes
                ),
            );
        }
    }
    add_high_complexity_warnings(&mut issues, additions, source_map, &asset_keys);
    let counts = Counts {
        elements: additions.len(),
        scenes: additions
            .iter()
            .filter(|element| element.kind == "scene")
            .count(),
        assets: asset_keys.len(),
    };
    Ok((issues, counts, document_bytes))
}

fn add_high_complexity_warnings(
    issues: &mut Vec<Issue>,
    additions: &[Element],
    source_map: &[(UnitKey, ObjectKey, Vec<String>)],
    asset_keys: &BTreeSet<String>,
) {
    let by_id: HashMap<&str, &Element> = additions
        .iter()
        .map(|element| (element.id.as_str(), element))
        .collect();
    let mut unit_elements: BTreeMap<&str, (&UnitKey, HashSet<&str>)> = BTreeMap::new();
    let mut unit_assets: BTreeMap<&str, HashSet<&str>> = BTreeMap::new();
    for (unit, _, element_ids) in source_map {
        let (_, elems) = unit_elements
            .entry(unit.as_str())
            .or_insert_with(|| (unit, HashSet::new()));
        let assets = unit_assets.entry(unit.as_str()).or_default();
        for id in element_ids {
            elems.insert(id.as_str());
            if let Some(element) = by_id.get(id.as_str())
                && let Some(image) = &element.image
            {
                assets.insert(image.asset.as_str());
            }
        }
    }
    let mut warned_assets = false;
    for (unit_str, (unit_key, elems)) in &unit_elements {
        if elems.len() > HIGH_UNIT_ELEMENTS_WARN {
            issues.push(
                Issue::new(IssueCode::BudgetExceeded, Severity::Warn)
                    .in_unit(unit_key)
                    .with_detail(&format!(
                        "unit {unit_str} produced {} elements (over {HIGH_UNIT_ELEMENTS_WARN}); consider Page images mode or narrowing the page range",
                        elems.len()
                    )),
            );
        }
        let img_count = unit_assets.get(unit_str).map_or(0, HashSet::len);
        if img_count > HIGH_ASSET_COUNT_WARN {
            warned_assets = true;
            issues.push(
                Issue::new(IssueCode::BudgetExceeded, Severity::Warn)
                    .in_unit(unit_key)
                    .with_detail(&format!(
                        "unit {unit_str} produced {img_count} unique image assets (over {HIGH_ASSET_COUNT_WARN}); consider Page images mode or narrowing the page range"
                    )),
            );
        }
    }
    if source_map.is_empty() && additions.len() > HIGH_UNIT_ELEMENTS_WARN {
        issues.push(
            Issue::new(IssueCode::BudgetExceeded, Severity::Warn).with_detail(&format!(
                "this import produced {} elements (over {HIGH_UNIT_ELEMENTS_WARN}); consider Page images mode or narrowing the page range",
                additions.len()
            )),
        );
    }
    if !warned_assets && asset_keys.len() > HIGH_ASSET_COUNT_WARN {
        issues.push(
            Issue::new(IssueCode::BudgetExceeded, Severity::Warn).with_detail(&format!(
                "this import produced {} unique image assets (over {HIGH_ASSET_COUNT_WARN}); consider Page images mode or narrowing the page range",
                asset_keys.len()
            )),
        );
    }
}

fn asset_hash(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("sha256-")?;
    let (hash, extension) = rest.rsplit_once('.')?;
    if hash.len() == 64
        && matches!(extension, "png" | "jpg" | "webp" | "svg")
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Some(hash)
    } else {
        None
    }
}

/// The existing `api::validate` entry point, wired to the real candidate validator. The full
/// planner still has an explicit `Unsupported` stub in [`super::plan`].
pub fn validate(
    base: &BaseSnapshot,
    prepared: &PreparedImport,
    limits: &HostLimits,
) -> Result<Report, Fault> {
    validate_prepared(base, prepared, limits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_import::api::{HostLimits, LeafEntry, PreparedImport};
    use crate::doc_import::types::{
        AiOptions, AssetKey, ConvertOptions, Fidelity, Issue, IssueCode, JobId, ObjectKey,
        OptionHashes, PlanOptions, Severity, UnitKey,
    };
    use crate::scene::{Document, Element, ImageData};
    use std::sync::Arc;

    fn base(doc: Document) -> BaseSnapshot {
        BaseSnapshot {
            identity: "drawing-1".into(),
            revision: 4,
            digest: "digest-a".into(),
            document: Arc::new(doc),
            presentation: false,
            allocator_seed: [9; 16],
        }
    }

    fn rect(id: &str, x: f32) -> Element {
        let mut e = Element::new("rect", x, 0.0);
        e.id = id.into();
        e
    }

    fn unit(key: &str) -> UnitKey {
        UnitKey::new(key).unwrap()
    }
    fn object(key: &str) -> ObjectKey {
        ObjectKey::new(key).unwrap()
    }

    fn prepared(
        base: &BaseSnapshot,
        additions: Vec<Element>,
        source_map: Vec<(UnitKey, ObjectKey, Vec<String>)>,
        coverage: Vec<LeafEntry>,
        assets: Vec<AssetKey>,
    ) -> PreparedImport {
        PreparedImport {
            job: JobId::random(),
            generation: 1,
            base_identity: base.identity.clone(),
            base_revision: base.revision,
            base_digest: base.digest.clone(),
            options: OptionHashes::new(
                &ConvertOptions::default(),
                &PlanOptions {
                    units: Vec::new(),
                    scenes: crate::doc_import::types::SceneMode::Scenes,
                    layout: Default::default(),
                    anchor: [0.0, 0.0],
                    notes: false,
                    include_charts: false,
                    destination: Default::default(),
                    frames: Default::default(),
                },
                &AiOptions::default(),
            ),
            additions,
            source_map,
            coverage,
            assets,
            issues: Vec::new(),
            bounds_before: None,
            bounds_after: [0.0, 0.0, 0.0, 0.0],
        }
    }

    #[test]
    fn a_valid_candidate_reports_counts_and_is_not_blocked() {
        let base = base(Document::default());
        let additions = vec![rect("a", 0.0), rect("b", 200.0)];
        let source_map = vec![
            (unit("u1"), object("o1"), vec!["a".into()]),
            (unit("u1"), object("o2"), vec!["b".into()]),
        ];
        let coverage = vec![
            LeafEntry {
                unit: unit("u1"),
                object: object("o1"),
                status: Fidelity::Native,
            },
            LeafEntry {
                unit: unit("u1"),
                object: object("o2"),
                status: Fidelity::Approximated {
                    reason: IssueCode::FontSubstituted,
                },
            },
        ];
        let report = validate_candidate(
            &base,
            &additions,
            &source_map,
            &coverage,
            &[],
            &HostLimits::default(),
        )
        .unwrap();
        assert!(!report.blocked, "{:?}", report.issues);
        assert_eq!(report.additions.elements, 2);
        assert_eq!(report.additions.scenes, 0);
        assert_eq!(report.additions.assets, 0);
        assert!(report.document_bytes > 0);
    }

    #[test]
    fn candidate_limits_ids_bindings_assets_and_ledger_are_checked() {
        let mut doc = Document::default();
        doc.elements.push(rect("existing", 0.0));
        let base = base(doc);
        // Duplicate existing id and bad coordinates.
        let mut dup = rect("existing", 0.0);
        dup.x = f32::NAN;
        let report =
            validate_candidate(&base, &[dup], &[], &[], &[], &HostLimits::default()).unwrap();
        assert!(report.blocked);
        assert!(report.issues.iter().any(|i| i.code == IssueCode::Internal));

        // Binding to an existing base element is refused.
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow".into();
        arrow.bindings = Some(crate::scene::Bindings {
            start_id: Some("existing".into()),
            end_id: None,
            ..Default::default()
        });
        let report =
            validate_candidate(&base, &[arrow], &[], &[], &[], &HostLimits::default()).unwrap();
        assert!(report.blocked);

        // Read-only and tight limits block with named codes.
        let additions = vec![rect("fresh", 0.0)];
        let limits = HostLimits {
            read_only: true,
            max_elements: 1,
            max_document_bytes: 1,
            max_coord: 0.1,
            max_id_bytes: 2,
            max_label_bytes: 1,
            ..HostLimits::default()
        };
        let mut labelled = additions.clone();
        labelled[0].label = Some("long label".into());
        let report = validate_candidate(&base, &labelled, &[], &[], &[], &limits).unwrap();
        assert!(report.blocked);
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.code == IssueCode::ScopeDenied)
        );
        assert!(
            report
                .issues
                .iter()
                .filter(|i| i.code == IssueCode::BudgetExceeded)
                .count()
                >= 3
        );

        // Image asset must be staged.
        let mut image = Element::new("image", 0.0, 0.0);
        image.id = "img".into();
        let bytes = b"image-bytes";
        let asset = AssetKey::of(bytes);
        image.image = Some(ImageData {
            asset: crate::assets::name_for(bytes, "svg"),
            natural: [10.0, 10.0],
            ..ImageData::default()
        });
        let missing = validate_candidate(
            &base,
            &[image.clone()],
            &[],
            &[],
            &[],
            &HostLimits::default(),
        )
        .unwrap();
        assert!(missing.blocked);
        assert!(
            missing
                .issues
                .iter()
                .any(|i| i.code == IssueCode::DependencyMissing)
        );
        let staged =
            validate_candidate(&base, &[image], &[], &[], &[asset], &HostLimits::default())
                .unwrap();
        assert!(!staged.blocked, "{:?}", staged.issues);
        assert_eq!(staged.additions.assets, 1);

        // Duplicate ledger and unknown source-map element block.
        let report = validate_candidate(
            &base,
            &[rect("new", 0.0)],
            &[(unit("u"), object("o"), vec!["unknown".into()])],
            &[
                LeafEntry {
                    unit: unit("u"),
                    object: object("o"),
                    status: Fidelity::Native,
                },
                LeafEntry {
                    unit: unit("u"),
                    object: object("o"),
                    status: Fidelity::Native,
                },
            ],
            &[],
            &HostLimits::default(),
        )
        .unwrap();
        assert!(report.blocked);
        assert!(report.issues.len() >= 2);
    }

    #[test]
    fn validate_prepared_checks_stale_base_and_prepared_issues() {
        let base = base(Document::default());
        let mut p = prepared(&base, vec![rect("a", 0.0)], vec![], vec![], vec![]);
        let report = validate_prepared(&base, &p, &HostLimits::default()).unwrap();
        assert!(!report.blocked);
        p.base_revision += 1;
        let report = validate_prepared(&base, &p, &HostLimits::default()).unwrap();
        assert!(report.blocked);
        assert_eq!(report.issues[0].code, IssueCode::StaleBase);

        let mut p = prepared(&base, vec![rect("b", 0.0)], vec![], vec![], vec![]);
        p.issues
            .push(Issue::new(IssueCode::UnreadableText, Severity::Block));
        let report = validate_prepared(&base, &p, &HostLimits::default()).unwrap();
        assert!(report.blocked);
        // The existing api::validate alias uses the same real validator.
        assert!(validate(&base, &p, &HostLimits::default()).unwrap().blocked);
    }

    #[test]
    fn high_element_or_asset_count_emits_non_blocking_warning() {
        let base = base(Document::default());

        // > 200 elements in one unit emits a non-blocking Warn issue.
        let additions: Vec<Element> = (0..205)
            .map(|i| rect(&format!("r{i}"), i as f32 * 10.0))
            .collect();
        let source_map: Vec<(UnitKey, ObjectKey, Vec<String>)> = (0..205)
            .map(|i| (unit("page:1"), object(&format!("o{i}")), vec![format!("r{i}")]))
            .collect();
        let coverage: Vec<LeafEntry> = (0..205)
            .map(|i| LeafEntry {
                unit: unit("page:1"),
                object: object(&format!("o{i}")),
                status: Fidelity::Native,
            })
            .collect();
        let report = validate_candidate(
            &base,
            &additions,
            &source_map,
            &coverage,
            &[],
            &HostLimits::default(),
        )
        .unwrap();
        assert!(!report.blocked, "{:?}", report.issues);
        assert!(
            report.issues.iter().any(|i| {
                i.severity == Severity::Warn
                    && i.code == IssueCode::BudgetExceeded
                    && i.detail.contains("Page images")
            }),
            "expected high-element warning, got {:?}",
            report.issues
        );

        // > 64 unique image assets emits a non-blocking Warn issue.
        let mut img_elements = Vec::new();
        let mut img_assets = Vec::new();
        let mut img_source_map = Vec::new();
        let mut img_coverage = Vec::new();
        for i in 0..66u32 {
            let bytes = format!("img-{i}").into_bytes();
            let key = AssetKey::of(&bytes);
            let mut el = Element::new("image", i as f32 * 20.0, 0.0);
            el.id = format!("img{i}");
            el.image = Some(ImageData {
                asset: crate::assets::name_for(&bytes, "png"),
                natural: [10.0, 10.0],
                ..ImageData::default()
            });
            img_elements.push(el);
            img_assets.push(key);
            img_source_map.push((unit("page:1"), object(&format!("io{i}")), vec![format!("img{i}")]));
            img_coverage.push(LeafEntry {
                unit: unit("page:1"),
                object: object(&format!("io{i}")),
                status: Fidelity::Native,
            });
        }
        let img_report = validate_candidate(
            &base,
            &img_elements,
            &img_source_map,
            &img_coverage,
            &img_assets,
            &HostLimits::default(),
        )
        .unwrap();
        assert!(!img_report.blocked, "{:?}", img_report.issues);
        assert!(
            img_report.issues.iter().any(|i| {
                i.severity == Severity::Warn
                    && i.code == IssueCode::BudgetExceeded
                    && i.detail.contains("66 unique image assets")
            }),
            "expected high-asset warning, got {:?}",
            img_report.issues
        );
    }
}
