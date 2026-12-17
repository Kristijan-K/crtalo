//! Import provenance, refresh planning and bounded local source retention.
//!
//! Smart Import §8.3 (H41/H43/H44): imported elements remain ordinary Crtalo elements. This
//! module keeps optional provenance in a standalone manifest keyed by element ID, with a source
//! digest, unit/object keys, fidelity and conversion baseline digest. It never stores paths,
//! source bytes, secrets or tokens. Display filenames live only in an explicit source record.
//!
//! Refresh planning is three-way (last conversion baseline, current drawing unit, freshly
//! lowered unit): local-only edits and notes are preserved, and anything unsafe is reported as a
//! conflict instead of overwriting the drawing. Callers default to appending a new copy when
//! `RefreshPlan::requires_new_copy()` is true.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Schema version of [`OriginManifest`]. Unknown versions are refused by `validate`.
pub const PROVENANCE_SCHEMA_VERSION: u32 = 1;
/// Computed document feature requirement while import provenance is present.
pub const IMPORT_ORIGIN_FEATURE: &str = "import-origin-v1";
pub const MAX_BATCH_BYTES: usize = 36;
pub const MAX_UNIT_KEY_BYTES: usize = 256;
pub const MAX_OBJECT_KEY_BYTES: usize = 128;
pub const MAX_ELEMENT_ID_BYTES: usize = 128;
pub const MAX_DISPLAY_NAME_BYTES: usize = 255;
pub const MAX_FIDELITY_REASON_BYTES: usize = 256;
pub const MAX_REFRESH_KEY_BYTES: usize = 256;
pub const MAX_NOTES_CHARS: usize = 4_000;
/// Snapshot budget from Smart Import §4: one source file is at most 64 MiB.
pub const MAX_RETAINED_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
/// Stored blobs are named `<lowercase sha256>.source`.
pub const SOURCE_FILE_EXTENSION: &str = "source";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OriginError {
    Invalid(String),
    Io(String),
    TooLarge {
        size: u64,
        limit: u64,
    },
    NotFound(ContentDigest),
    DigestMismatch {
        expected: ContentDigest,
        actual: ContentDigest,
    },
}

impl fmt::Display for OriginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(f, "{reason}"),
            Self::Io(reason) => write!(f, "{reason}"),
            Self::TooLarge { size, limit } => {
                write!(f, "source is {size} bytes, over the {limit} byte limit")
            }
            Self::NotFound(digest) => write!(f, "retained source {digest} is missing"),
            Self::DigestMismatch { expected, actual } => {
                write!(f, "source digest is {actual}, expected {expected}")
            }
        }
    }
}

impl std::error::Error for OriginError {}

fn invalid(message: impl Into<String>) -> OriginError {
    OriginError::Invalid(message.into())
}

/// A SHA-256 content digest, serialized as 64 lowercase hex characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentDigest([u8; 32]);

impl ContentDigest {
    pub fn of(bytes: &[u8]) -> Self {
        let digest = Sha256::digest(bytes);
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        Self(out)
    }

    pub fn parse(hex: &str) -> Result<Self, OriginError> {
        if hex.len() != 64 {
            return Err(invalid(
                "content digest must be 64 lowercase hex characters",
            ));
        }
        let mut out = [0u8; 32];
        for (index, pair) in hex.as_bytes().chunks_exact(2).enumerate() {
            let high = hex_nibble(pair[0])?;
            let low = hex_nibble(pair[1])?;
            out[index] = (high << 4) | low;
        }
        Ok(Self(out))
    }

    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Verify reselected or retained bytes against this digest.
    pub fn verify(&self, bytes: &[u8]) -> Result<(), OriginError> {
        let actual = Self::of(bytes);
        if actual == *self {
            Ok(())
        } else {
            Err(OriginError::DigestMismatch {
                expected: *self,
                actual,
            })
        }
    }
}

fn hex_nibble(byte: u8) -> Result<u8, OriginError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err(invalid(
            "content digest must be 64 lowercase hex characters",
        )),
    }
}

impl fmt::Display for ContentDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl std::str::FromStr for ContentDigest {
    type Err = OriginError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl Serialize for ContentDigest {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for ContentDigest {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// Fidelity of a lowered source leaf (Smart Import §3.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fidelity {
    Native,
    Approximated { reason: String },
    Preserved,
    Excluded,
}

impl Fidelity {
    pub fn validate(&self) -> Result<(), OriginError> {
        if let Self::Approximated { reason } = self {
            let trimmed = reason.trim();
            if trimmed.is_empty() {
                return Err(invalid("approximation reason cannot be empty"));
            }
            if reason.len() > MAX_FIDELITY_REASON_BYTES {
                return Err(invalid("approximation reason is too long"));
            }
            if reason.chars().any(char::is_control) {
                return Err(invalid("approximation reason has control characters"));
            }
        }
        Ok(())
    }
}

/// Provenance for one imported element. Keep in a manifest keyed by element ID; if it is later
/// embedded in `Element` behind `import_origin`, this is the bounded payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportOrigin {
    /// UUID of the import batch (one Apply).
    pub batch: String,
    /// SHA-256 of the exact source snapshot.
    pub source_digest: ContentDigest,
    /// Opaque unit key within the source (slide/page/sheet identity), <= 256 UTF-8 bytes.
    pub unit_key: String,
    /// Stable object key within the unit, <= 128 UTF-8 bytes.
    pub object_key: String,
    /// 1-based permanent source unit ordinal.
    pub ordinal: u32,
    pub fidelity: Fidelity,
    /// Digest of the conversion baseline that produced this element.
    pub baseline_digest: ContentDigest,
}

impl ImportOrigin {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        batch: impl Into<String>,
        source_digest: ContentDigest,
        unit_key: impl Into<String>,
        object_key: impl Into<String>,
        ordinal: u32,
        fidelity: Fidelity,
        baseline_digest: ContentDigest,
    ) -> Result<Self, OriginError> {
        let origin = Self {
            batch: batch.into(),
            source_digest,
            unit_key: unit_key.into(),
            object_key: object_key.into(),
            ordinal,
            fidelity,
            baseline_digest,
        };
        origin.validate()?;
        Ok(origin)
    }

    pub fn validate(&self) -> Result<(), OriginError> {
        validate_batch(&self.batch)?;
        validate_key("unit key", &self.unit_key, MAX_UNIT_KEY_BYTES)?;
        validate_key("object key", &self.object_key, MAX_OBJECT_KEY_BYTES)?;
        if self.ordinal == 0 {
            return Err(invalid("ordinal must be 1-based"));
        }
        self.fidelity.validate()
    }
}

/// A fresh batch UUID string.
pub fn new_import_batch() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn validate_batch(batch: &str) -> Result<(), OriginError> {
    if batch.len() > MAX_BATCH_BYTES {
        return Err(invalid("import batch UUID is too long"));
    }
    let parsed =
        uuid::Uuid::parse_str(batch).map_err(|_| invalid("import batch must be a UUID"))?;
    if parsed.to_string() != batch {
        return Err(invalid("import batch must be a canonical lowercase UUID"));
    }
    Ok(())
}

fn validate_key(field: &str, value: &str, limit: usize) -> Result<(), OriginError> {
    if value.is_empty() {
        return Err(invalid(format!("{field} cannot be empty")));
    }
    if value.len() > limit {
        return Err(invalid(format!("{field} is over {limit} bytes")));
    }
    if value.chars().any(char::is_control) {
        return Err(invalid(format!("{field} has control characters")));
    }
    Ok(())
}

pub fn validate_element_id(element_id: &str) -> Result<(), OriginError> {
    validate_key("element id", element_id, MAX_ELEMENT_ID_BYTES)
}

/// Display filename only: no directory separators, drive letters, controls or dot names.
pub fn validate_display_name(name: &str) -> Result<(), OriginError> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(invalid("display name must be a filename"));
    }
    if name.len() > MAX_DISPLAY_NAME_BYTES {
        return Err(invalid("display name is too long"));
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return Err(invalid("display name must be a filename without a path"));
    }
    Ok(())
}

/// Extract just the filename from a picked path for explicit display-name retention.
pub fn display_name_from_path(path: &Path) -> Result<String, OriginError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("source has no displayable filename"))?;
    validate_display_name(name)?;
    Ok(name.to_string())
}

/// Source metadata stored per content digest. `display_name` is opt-in and filename-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRecord {
    pub digest: ContentDigest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

impl SourceRecord {
    pub fn validate(&self) -> Result<(), OriginError> {
        if let Some(name) = &self.display_name {
            validate_display_name(name)?;
        }
        Ok(())
    }
}

/// Identifies an imported unit within a source.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnitRef {
    pub source_digest: ContentDigest,
    pub unit_key: String,
}

/// Standalone provenance manifest keyed by element ID. Optional in documents; absent means an
/// ordinary drawing. Independent copies remove their copied IDs (see `detach_elements`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginManifest {
    #[serde(default = "schema_version_default")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub elements: BTreeMap<String, ImportOrigin>,
}

fn schema_version_default() -> u32 {
    PROVENANCE_SCHEMA_VERSION
}

impl Default for OriginManifest {
    fn default() -> Self {
        Self {
            version: PROVENANCE_SCHEMA_VERSION,
            sources: Vec::new(),
            elements: BTreeMap::new(),
        }
    }
}

impl OriginManifest {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.elements.is_empty() && self.sources.is_empty()
    }

    /// Validate version, bounds, source uniqueness, origin bounds and per-unit ordinal agreement.
    pub fn validate(&self) -> Result<(), OriginError> {
        if self.version != PROVENANCE_SCHEMA_VERSION {
            return Err(invalid("unsupported import provenance version"));
        }
        let mut seen_sources = BTreeSet::new();
        for source in &self.sources {
            if !seen_sources.insert(source.digest) {
                return Err(invalid("duplicate source digest in provenance"));
            }
            source.validate()?;
        }
        let mut unit_ordinals: BTreeMap<(&str, ContentDigest, &str), u32> = BTreeMap::new();
        for (element_id, origin) in &self.elements {
            validate_element_id(element_id)?;
            origin.validate()?;
            let key = (
                origin.batch.as_str(),
                origin.source_digest,
                origin.unit_key.as_str(),
            );
            if let Some(ordinal) = unit_ordinals.get(&key) {
                if *ordinal != origin.ordinal {
                    return Err(invalid("elements of one unit disagree on ordinal"));
                }
            } else {
                unit_ordinals.insert(key, origin.ordinal);
            }
        }
        Ok(())
    }

    /// Add provenance for a new element. Existing element IDs are not overwritten silently.
    pub fn add_element(
        &mut self,
        element_id: impl Into<String>,
        origin: ImportOrigin,
    ) -> Result<(), OriginError> {
        let element_id = element_id.into();
        validate_element_id(&element_id)?;
        origin.validate()?;
        if self.elements.contains_key(&element_id) {
            return Err(invalid("element already has import provenance"));
        }
        for existing in self.elements.values() {
            if existing.batch == origin.batch
                && existing.source_digest == origin.source_digest
                && existing.unit_key == origin.unit_key
                && existing.ordinal != origin.ordinal
            {
                return Err(invalid("elements of one unit disagree on ordinal"));
            }
        }
        self.elements.insert(element_id, origin);
        Ok(())
    }

    pub fn remove_element(&mut self, element_id: &str) -> Option<ImportOrigin> {
        self.elements.remove(element_id)
    }

    /// Strip provenance from copied/independent IDs and prune source records no element references.
    /// Returns how many elements were detached.
    pub fn detach_elements(&mut self, element_ids: &[String]) -> usize {
        let mut removed = 0;
        for id in element_ids {
            if self.elements.remove(id).is_some() {
                removed += 1;
            }
        }
        if removed > 0 {
            let used: BTreeSet<ContentDigest> = self
                .elements
                .values()
                .map(|origin| origin.source_digest)
                .collect();
            self.sources.retain(|source| used.contains(&source.digest));
        }
        removed
    }

    /// Non-mutating copy with provenance detached for the given element IDs.
    pub fn without_elements(&self, element_ids: &[String]) -> Self {
        let mut copy = self.clone();
        copy.detach_elements(element_ids);
        copy
    }

    /// Explicit opt-in display filename retention, or removal with `None`.
    pub fn set_source_name(
        &mut self,
        digest: ContentDigest,
        display_name: Option<&str>,
    ) -> Result<(), OriginError> {
        let position = self
            .sources
            .iter()
            .position(|source| source.digest == digest);
        match display_name {
            Some(name) => {
                validate_display_name(name)?;
                let record = SourceRecord {
                    digest,
                    display_name: Some(name.to_string()),
                };
                match position {
                    Some(index) => self.sources[index] = record,
                    None => self.sources.push(record),
                }
            }
            None => {
                if let Some(index) = position {
                    self.sources.remove(index);
                }
            }
        }
        Ok(())
    }

    pub fn source(&self, digest: ContentDigest) -> Option<&SourceRecord> {
        self.sources.iter().find(|source| source.digest == digest)
    }

    pub fn source_display_name(&self, digest: ContentDigest) -> Option<&str> {
        self.source(digest)?.display_name.as_deref()
    }

    pub fn origin(&self, element_id: &str) -> Option<&ImportOrigin> {
        self.elements.get(element_id)
    }

    pub fn is_member(&self, element_id: &str, source: ContentDigest, unit_key: &str) -> bool {
        self.elements
            .get(element_id)
            .is_some_and(|origin| origin.source_digest == source && origin.unit_key == unit_key)
    }

    /// Element IDs imported from one source unit, sorted deterministically by ID.
    pub fn elements_in_unit(&self, source: ContentDigest, unit_key: &str) -> Vec<&str> {
        self.elements
            .iter()
            .filter(|(_, origin)| origin.source_digest == source && origin.unit_key == unit_key)
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// As `elements_in_unit`, restricted to one import batch (one Apply).
    pub fn elements_in_unit_batch(
        &self,
        batch: &str,
        source: ContentDigest,
        unit_key: &str,
    ) -> Vec<&str> {
        self.elements
            .iter()
            .filter(|(_, origin)| {
                origin.batch == batch
                    && origin.source_digest == source
                    && origin.unit_key == unit_key
            })
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// Distinct (source digest, unit key) pairs present in the manifest, sorted.
    pub fn units(&self) -> Vec<UnitRef> {
        let mut units: BTreeSet<UnitRef> = BTreeSet::new();
        for origin in self.elements.values() {
            units.insert(UnitRef {
                source_digest: origin.source_digest,
                unit_key: origin.unit_key.clone(),
            });
        }
        units.into_iter().collect()
    }

    /// Feature requirements this manifest adds to a document.
    pub fn required_features(&self) -> BTreeSet<String> {
        let mut requires = BTreeSet::new();
        self.add_required_features(&mut requires);
        requires
    }

    /// Add `import-origin-v1` to a document's computed feature requirements when non-empty.
    pub fn add_required_features(&self, requires: &mut BTreeSet<String>) -> bool {
        if !self.is_empty() {
            requires.insert(IMPORT_ORIGIN_FEATURE.to_string());
            true
        } else {
            false
        }
    }
}

/// One element of a unit at one point in time. `key` is the stable alignment key (source object
/// key, or a stable split suffix), never just an ordinal. `element_id` is absent on fresh units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitElement {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_id: Option<String>,
    /// Digest of native element content excluding provenance metadata.
    pub digest: ContentDigest,
    /// Scene IDs and external bindings that must not be replaced or deleted silently.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A lowered or imported unit's element states and user notes. Notes are never overwritten.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitSnapshot {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<UnitElement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

impl UnitSnapshot {
    pub fn validate(&self) -> Result<(), OriginError> {
        if let Some(notes) = &self.notes {
            if notes.chars().count() > MAX_NOTES_CHARS {
                return Err(invalid("unit notes exceed the 4000 character limit"));
            }
        }
        let mut keys = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for element in &self.elements {
            validate_key("refresh key", &element.key, MAX_REFRESH_KEY_BYTES)?;
            if !keys.insert(element.key.as_str()) {
                return Err(invalid("duplicate refresh key in unit snapshot"));
            }
            if let Some(id) = &element.element_id {
                validate_element_id(id)?;
                if !ids.insert(id.as_str()) {
                    return Err(invalid("duplicate element id in unit snapshot"));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RefreshAction {
    Keep {
        key: String,
        element_id: String,
    },
    KeepLocal {
        key: String,
        element_id: String,
    },
    KeepDeleted {
        key: String,
        element_id: String,
    },
    Replace {
        key: String,
        element_id: String,
        digest: ContentDigest,
    },
    Insert {
        key: String,
        digest: ContentDigest,
    },
    Delete {
        key: String,
        element_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefreshConflictKind {
    BothModified,
    LocalDeletedSourceModified,
    LocalModifiedSourceDeleted,
    KeyReused,
    PinnedElement,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshConflict {
    pub key: String,
    pub kind: RefreshConflictKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<ContentDigest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<ContentDigest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh: Option<ContentDigest>,
}

/// Result of comparing baseline, current and freshly lowered units.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshPlan {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<RefreshAction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<RefreshConflict>,
    /// Current notes, preserved verbatim. Fresh lowering never overwrites user notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

impl RefreshPlan {
    /// Conflicted keys have no action and remain untouched; an unsafe plan defaults to a new copy.
    pub fn requires_new_copy(&self) -> bool {
        !self.conflicts.is_empty()
    }

    pub fn safe_to_apply(&self) -> bool {
        self.conflicts.is_empty()
    }

    pub fn has_changes(&self) -> bool {
        self.actions.iter().any(|action| {
            matches!(
                action,
                RefreshAction::Replace { .. }
                    | RefreshAction::Insert { .. }
                    | RefreshAction::Delete { .. }
            )
        })
    }
}

/// Plan a refresh of one unit. Aligns only by stable keys (never ordinal), preserves local edits,
/// local deletions and notes, and reports every ambiguous or pinned change as a conflict.
/// On conflicts the safe default is to append a new copy instead of applying this plan.
pub fn plan_refresh(
    baseline: &UnitSnapshot,
    current: &UnitSnapshot,
    fresh: &UnitSnapshot,
) -> Result<RefreshPlan, OriginError> {
    baseline.validate()?;
    current.validate()?;
    fresh.validate()?;

    let baseline_map = snapshot_map(baseline, true)?;
    let current_map = snapshot_map(current, true)?;
    let fresh_map = snapshot_map(fresh, false)?;

    let keys: BTreeSet<&str> = baseline_map
        .keys()
        .chain(current_map.keys())
        .chain(fresh_map.keys())
        .copied()
        .collect();

    let mut actions = Vec::new();
    let mut conflicts = Vec::new();
    for key in keys {
        let owned = key.to_string();
        let base = baseline_map.get(key).copied();
        let cur = current_map.get(key).copied();
        let new = fresh_map.get(key).copied();
        match (base, cur, new) {
            (Some(base), Some(cur), Some(new)) => {
                let element_id = cur.element_id.clone().unwrap_or_default();
                let pinned = base.pinned || cur.pinned;
                if base.digest == new.digest {
                    if cur.digest == base.digest {
                        actions.push(RefreshAction::Keep {
                            key: owned.clone(),
                            element_id,
                        });
                    } else {
                        actions.push(RefreshAction::KeepLocal {
                            key: owned.clone(),
                            element_id,
                        });
                    }
                } else if cur.digest == new.digest {
                    actions.push(RefreshAction::Keep {
                        key: owned.clone(),
                        element_id,
                    });
                } else if cur.digest == base.digest {
                    if pinned {
                        conflicts.push(RefreshConflict {
                            key: owned.clone(),
                            kind: RefreshConflictKind::PinnedElement,
                            element_id: Some(element_id),
                            baseline: Some(base.digest),
                            current: Some(cur.digest),
                            fresh: Some(new.digest),
                        });
                    } else {
                        actions.push(RefreshAction::Replace {
                            key: owned.clone(),
                            element_id,
                            digest: new.digest,
                        });
                    }
                } else {
                    conflicts.push(RefreshConflict {
                        key: owned.clone(),
                        kind: RefreshConflictKind::BothModified,
                        element_id: Some(element_id),
                        baseline: Some(base.digest),
                        current: Some(cur.digest),
                        fresh: Some(new.digest),
                    });
                }
            }
            (Some(base), None, Some(new)) => {
                let element_id = base.element_id.clone();
                if base.digest == new.digest {
                    actions.push(RefreshAction::KeepDeleted {
                        key: owned.clone(),
                        element_id: element_id.unwrap_or_default(),
                    });
                } else {
                    conflicts.push(RefreshConflict {
                        key: owned.clone(),
                        kind: RefreshConflictKind::LocalDeletedSourceModified,
                        element_id,
                        baseline: Some(base.digest),
                        current: None,
                        fresh: Some(new.digest),
                    });
                }
            }
            (Some(base), Some(cur), None) => {
                let element_id = cur.element_id.clone().unwrap_or_default();
                if cur.digest == base.digest {
                    if base.pinned || cur.pinned {
                        conflicts.push(RefreshConflict {
                            key: owned.clone(),
                            kind: RefreshConflictKind::PinnedElement,
                            element_id: Some(element_id),
                            baseline: Some(base.digest),
                            current: Some(cur.digest),
                            fresh: None,
                        });
                    } else {
                        actions.push(RefreshAction::Delete {
                            key: owned.clone(),
                            element_id,
                        });
                    }
                } else {
                    conflicts.push(RefreshConflict {
                        key: owned.clone(),
                        kind: RefreshConflictKind::LocalModifiedSourceDeleted,
                        element_id: Some(element_id),
                        baseline: Some(base.digest),
                        current: Some(cur.digest),
                        fresh: None,
                    });
                }
            }
            (Some(_), None, None) => {}
            (None, Some(cur), Some(new)) => {
                let element_id = cur.element_id.clone().unwrap_or_default();
                if cur.digest == new.digest {
                    actions.push(RefreshAction::Keep {
                        key: owned.clone(),
                        element_id,
                    });
                } else {
                    conflicts.push(RefreshConflict {
                        key: owned.clone(),
                        kind: RefreshConflictKind::KeyReused,
                        element_id: Some(element_id),
                        baseline: None,
                        current: Some(cur.digest),
                        fresh: Some(new.digest),
                    });
                }
            }
            (None, Some(cur), None) => {
                actions.push(RefreshAction::KeepLocal {
                    key: owned.clone(),
                    element_id: cur.element_id.clone().unwrap_or_default(),
                });
            }
            (None, None, Some(new)) => {
                actions.push(RefreshAction::Insert {
                    key: owned,
                    digest: new.digest,
                });
            }
            (None, None, None) => {}
        }
    }

    Ok(RefreshPlan {
        actions,
        conflicts,
        notes: current.notes.clone(),
    })
}

fn snapshot_map<'a>(
    snapshot: &'a UnitSnapshot,
    require_ids: bool,
) -> Result<BTreeMap<&'a str, &'a UnitElement>, OriginError> {
    let mut map = BTreeMap::new();
    for element in &snapshot.elements {
        if require_ids && element.element_id.is_none() {
            return Err(invalid("baseline/current unit elements need element IDs"));
        }
        map.insert(element.key.as_str(), element);
    }
    Ok(map)
}

/// A `(expected digest, bytes)` verification helper for a reselected source.
pub fn verify_source_bytes(expected: ContentDigest, bytes: &[u8]) -> Result<(), OriginError> {
    expected.verify(bytes)
}

/// Result of retaining one source blob.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetainedSource {
    pub digest: ContentDigest,
    pub size: u64,
}

/// Opt-in local-only source cache in a private directory. Blobs are content-addressed by SHA-256,
/// bounded per file, never shared through drawings, and removed only explicitly or on cache
/// cleanup chosen by the user.
#[derive(Clone, Debug)]
pub struct SourceArchive {
    root: PathBuf,
    limit: u64,
}

impl SourceArchive {
    /// Default per-user cache folder, under the app data directory (`<data>/source-archive`).
    pub fn default_dir() -> PathBuf {
        crate::paths::data_dir().join("source-archive")
    }

    pub fn new(root: impl Into<PathBuf>) -> Result<Self, OriginError> {
        Self::with_limit(root, MAX_RETAINED_SOURCE_BYTES)
    }

    /// Open or create the private archive folder with a per-file byte limit (at most 64 MiB).
    pub fn with_limit(root: impl Into<PathBuf>, limit: u64) -> Result<Self, OriginError> {
        if limit == 0 || limit > MAX_RETAINED_SOURCE_BYTES {
            return Err(invalid(
                "source retention limit must be between 1 byte and 64 MiB",
            ));
        }
        let root = root.into();
        ensure_private_dir(&root)?;
        Ok(Self { root, limit })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn limit(&self) -> u64 {
        self.limit
    }

    /// Store checked bytes (within the limit) and return their digest and size. Idempotent for
    /// identical bytes; a corrupt or mismatched existing file is never overwritten.
    pub fn retain(&self, bytes: &[u8]) -> Result<RetainedSource, OriginError> {
        self.check_size(bytes.len() as u64)?;
        let digest = ContentDigest::of(bytes);
        self.write_checked(digest, bytes)
    }

    /// Read a stream with a hard `limit + 1` bound, then retain it. Oversize input is refused
    /// without writing anything and without unbounded buffering.
    pub fn retain_reader<R: Read>(&self, reader: R) -> Result<RetainedSource, OriginError> {
        let mut bounded = reader.take(self.limit.saturating_add(1));
        let mut bytes = Vec::new();
        bounded
            .read_to_end(&mut bytes)
            .map_err(|error| OriginError::Io(format!("cannot read source: {error}")))?;
        if bytes.len() as u64 > self.limit {
            return Err(OriginError::TooLarge {
                size: self.limit.saturating_add(1),
                limit: self.limit,
            });
        }
        self.retain(&bytes)
    }

    /// True when a regular file for the digest exists (does not verify its bytes).
    pub fn exists(&self, digest: ContentDigest) -> bool {
        let path = self.path_for(digest);
        fs::symlink_metadata(&path)
            .map(|meta| meta.file_type().is_file())
            .unwrap_or(false)
    }

    /// Read a retained blob with a size bound and verify its SHA-256 against the digest.
    pub fn verify(&self, digest: ContentDigest) -> Result<Vec<u8>, OriginError> {
        self.ensure_root()?;
        let path = self.path_for(digest);
        let meta = fs::symlink_metadata(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                OriginError::NotFound(digest)
            } else {
                OriginError::Io(format!("cannot inspect retained source: {error}"))
            }
        })?;
        if !meta.file_type().is_file() {
            return Err(invalid("retained source is not a regular file"));
        }
        self.check_size(meta.len())?;
        let file = File::open(&path)
            .map_err(|error| OriginError::Io(format!("cannot open retained source: {error}")))?;
        let mut bytes = Vec::new();
        file.take(self.limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| OriginError::Io(format!("cannot read retained source: {error}")))?;
        self.check_size(bytes.len() as u64)?;
        digest.verify(&bytes)?;
        Ok(bytes)
    }

    /// Explicit removal of one retained blob. Returns whether a file was removed. Missing is not
    /// an error; other files are never touched.
    pub fn remove(&self, digest: ContentDigest) -> Result<bool, OriginError> {
        self.ensure_root()?;
        let path = self.path_for(digest);
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.file_type().is_file() => {
                return Err(invalid("retained source is not a regular file"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(OriginError::Io(format!(
                    "cannot inspect retained source: {error}"
                )));
            }
        }
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(OriginError::Io(format!(
                "cannot remove retained source: {error}"
            ))),
        }
    }

    fn check_size(&self, size: u64) -> Result<(), OriginError> {
        if size > self.limit {
            return Err(OriginError::TooLarge {
                size,
                limit: self.limit,
            });
        }
        Ok(())
    }

    fn path_for(&self, digest: ContentDigest) -> PathBuf {
        self.root
            .join(format!("{}.{SOURCE_FILE_EXTENSION}", digest.to_hex()))
    }

    fn ensure_root(&self) -> Result<(), OriginError> {
        ensure_private_dir(&self.root)
    }

    fn write_checked(
        &self,
        digest: ContentDigest,
        bytes: &[u8],
    ) -> Result<RetainedSource, OriginError> {
        self.ensure_root()?;
        let path = self.path_for(digest);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_file() {
                return Err(invalid("retained source path is not a regular file"));
            }
            // Never overwrite a pre-existing file, even a corrupt one; verify it matches.
            let existing = self.verify(digest)?;
            if existing != bytes {
                return Err(invalid("retained source bytes differ from stored blob"));
            }
            return Ok(RetainedSource {
                digest,
                size: bytes.len() as u64,
            });
        }

        let temp = self
            .root
            .join(format!(".crtalo-{}.tmp", uuid::Uuid::new_v4().simple()));
        let result = (|| -> Result<(), OriginError> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&temp)
                .map_err(|error| OriginError::Io(format!("cannot create source: {error}")))?;
            file.write_all(bytes)
                .map_err(|error| OriginError::Io(format!("cannot write source: {error}")))?;
            file.sync_all()
                .map_err(|error| OriginError::Io(format!("cannot sync source: {error}")))?;
            drop(file);
            match fs::hard_link(&temp, &path) {
                Ok(()) => {
                    let _ = File::open(&self.root).and_then(|dir| dir.sync_all());
                    Ok(())
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let existing = self.verify(digest)?;
                    if existing == bytes {
                        Ok(())
                    } else {
                        Err(invalid("retained source bytes differ from stored blob"))
                    }
                }
                Err(error) => Err(OriginError::Io(format!(
                    "cannot store retained source: {error}"
                ))),
            }
        })();
        let _ = fs::remove_file(&temp);
        result?;
        Ok(RetainedSource {
            digest,
            size: bytes.len() as u64,
        })
    }
}

/// Create or tighten the archive folder to owner-only access and refuse a symlink or file there.
fn ensure_private_dir(root: &Path) -> Result<(), OriginError> {
    match fs::symlink_metadata(root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(invalid("source archive path is not a private directory"));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(root).map_err(|error| {
                OriginError::Io(format!("cannot create source archive: {error}"))
            })?;
            let meta = fs::symlink_metadata(root).map_err(|error| {
                OriginError::Io(format!("cannot inspect source archive: {error}"))
            })?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(invalid("source archive path is not a private directory"));
            }
        }
        Err(error) => {
            return Err(OriginError::Io(format!(
                "cannot inspect source archive: {error}"
            )));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))
            .map_err(|error| OriginError::Io(format!("cannot secure source archive: {error}")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(byte: u8) -> ContentDigest {
        ContentDigest::of(&[byte; 8])
    }

    const TEST_BATCH: &str = "00000000-0000-4000-8000-000000000001";

    fn origin(source: ContentDigest, unit: &str, object: &str, ordinal: u32) -> ImportOrigin {
        ImportOrigin::new(
            TEST_BATCH,
            source,
            unit,
            object,
            ordinal,
            Fidelity::Native,
            digest(0xbb),
        )
        .unwrap()
    }

    fn unit(entries: &[(&str, &str, u8)]) -> UnitSnapshot {
        UnitSnapshot {
            elements: entries
                .iter()
                .map(|(key, id, byte)| UnitElement {
                    key: (*key).into(),
                    element_id: Some((*id).into()),
                    digest: digest(*byte),
                    pinned: false,
                })
                .collect(),
            notes: None,
        }
    }

    fn temp_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "crtalo-origin-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ))
    }

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn origin_digest_is_sha256_hex_and_validated() {
        let empty = ContentDigest::of(b"");
        assert_eq!(
            empty.to_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(ContentDigest::parse(&empty.to_hex()).unwrap(), empty);
        assert!(ContentDigest::parse(&empty.to_hex().to_uppercase()).is_err());
        assert!(ContentDigest::parse("abc").is_err());
        assert!(ContentDigest::parse(&"g".repeat(64)).is_err());
        empty.verify(b"").unwrap();
        assert!(matches!(
            empty.verify(b"changed"),
            Err(OriginError::DigestMismatch { .. })
        ));
        let json = serde_json::to_string(&empty).unwrap();
        assert_eq!(json, format!("\"{}\"", empty.to_hex()));
        assert_eq!(serde_json::from_str::<ContentDigest>(&json).unwrap(), empty);
    }

    #[test]
    fn origin_manifest_round_trips_and_bounds_fields() {
        let source = digest(1);
        let batch = new_import_batch();
        let mut manifest = OriginManifest::new();
        let element = ImportOrigin::new(
            &batch,
            source,
            "slide:2",
            "shape:4",
            2,
            Fidelity::Approximated {
                reason: "flattened group".into(),
            },
            digest(2),
        )
        .unwrap();
        manifest.add_element("e1", element.clone()).unwrap();
        manifest
            .add_element("e2", origin(source, "slide:2", "shape:5", 2))
            .unwrap();
        manifest.validate().unwrap();
        // Source display name is opt-in and filename-only.
        assert!(manifest.source_display_name(source).is_none());
        manifest
            .set_source_name(source, Some("Quarterly deck.pptx"))
            .unwrap();
        assert_eq!(
            manifest.source_display_name(source),
            Some("Quarterly deck.pptx")
        );
        assert!(
            manifest
                .set_source_name(source, Some("/home/user/deck.pptx"))
                .is_err()
        );
        assert!(
            manifest
                .set_source_name(source, Some("..\\deck.pptx"))
                .is_err()
        );
        assert!(
            manifest
                .set_source_name(source, Some("C:deck.pptx"))
                .is_err()
        );

        let json = serde_json::to_string(&manifest).unwrap();
        let loaded: OriginManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, manifest);
        assert!(loaded.required_features().contains(IMPORT_ORIGIN_FEATURE));
        let mut requires = BTreeSet::new();
        assert!(loaded.add_required_features(&mut requires));
        assert_eq!(
            requires.into_iter().collect::<Vec<_>>(),
            vec![IMPORT_ORIGIN_FEATURE]
        );

        // Empty/older manifests read with version 1 and no feature tag.
        let empty: OriginManifest = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, OriginManifest::new());
        assert!(empty.required_features().is_empty());
        assert_eq!(serde_json::to_string(&empty).unwrap(), r#"{"version":1}"#);

        // Unknown versions are refused, not misread.
        let future: OriginManifest = serde_json::from_str(r#"{"version":2}"#).unwrap();
        assert!(future.validate().is_err());

        // Bounds and uniqueness.
        let mut dupe = manifest.clone();
        dupe.sources.push(SourceRecord {
            digest: source,
            display_name: None,
        });
        assert!(dupe.validate().is_err());
        assert!(
            ImportOrigin::new(
                &batch,
                source,
                "u".repeat(MAX_UNIT_KEY_BYTES + 1),
                "o",
                2,
                Fidelity::Native,
                digest(0xbb),
            )
            .is_err()
        );
        let long = ImportOrigin {
            batch,
            source_digest: source,
            unit_key: "slide:2".into(),
            object_key: "x".repeat(MAX_OBJECT_KEY_BYTES + 1),
            ordinal: 2,
            fidelity: Fidelity::Native,
            baseline_digest: digest(2),
        };
        assert!(long.validate().is_err());
        assert!(
            ImportOrigin {
                ordinal: 0,
                ..element.clone()
            }
            .validate()
            .is_err()
        );
        assert!(manifest.add_element("e1", element.clone()).is_err());
        let mut mismatch = manifest.clone();
        // Adding a different ordinal to the same unit is rejected up front.
        assert!(
            mismatch
                .add_element("e4", origin(source, "slide:2", "shape:6", 3))
                .is_err()
        );
        assert_eq!(mismatch.elements.len(), 2);
        let bad_batch = ImportOrigin {
            batch: "not-a-uuid".into(),
            ..element
        };
        assert!(bad_batch.validate().is_err());
        let bad_fidelity = Fidelity::Approximated {
            reason: "x".repeat(MAX_FIDELITY_REASON_BYTES + 1),
        };
        assert!(bad_fidelity.validate().is_err());
        assert!(
            Fidelity::Approximated {
                reason: "  ".into()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn origin_membership_and_copy_detach() {
        let source = digest(4);
        let other = digest(5);
        let mut manifest = OriginManifest::new();
        manifest
            .add_element("b", origin(source, "sheet:1", "cell:1", 1))
            .unwrap();
        manifest
            .add_element("a", origin(source, "sheet:1", "cell:2", 1))
            .unwrap();
        manifest
            .add_element("c", origin(source, "sheet:2", "cell:1", 2))
            .unwrap();
        manifest
            .add_element("d", origin(other, "sheet:1", "cell:1", 1))
            .unwrap();
        manifest.set_source_name(source, Some("book.xlsx")).unwrap();
        manifest.set_source_name(other, Some("other.xlsx")).unwrap();

        assert_eq!(manifest.elements_in_unit(source, "sheet:1"), vec!["a", "b"]);
        assert_eq!(manifest.elements_in_unit(other, "sheet:1"), vec!["d"]);
        assert!(manifest.is_member("a", source, "sheet:1"));
        assert!(!manifest.is_member("a", source, "sheet:2"));
        assert_eq!(manifest.origin("c").unwrap().ordinal, 2);
        let batch = manifest.origin("a").unwrap().batch.clone();
        assert_eq!(
            manifest.elements_in_unit_batch(&batch, source, "sheet:1"),
            vec!["a", "b"]
        );
        let units = manifest.units();
        assert_eq!(units.len(), 3);
        for expected in [
            UnitRef {
                source_digest: source,
                unit_key: "sheet:1".into(),
            },
            UnitRef {
                source_digest: source,
                unit_key: "sheet:2".into(),
            },
            UnitRef {
                source_digest: other,
                unit_key: "sheet:1".into(),
            },
        ] {
            assert!(units.contains(&expected));
        }
        assert!(units.windows(2).all(|pair| pair[0] < pair[1]));

        let copy = manifest.without_elements(&["a".into(), "d".into()]);
        assert!(copy.origin("a").is_none());
        assert!(copy.origin("d").is_none());
        assert!(copy.origin("b").is_some());
        assert!(copy.source_display_name(source).is_some());
        assert!(copy.source_display_name(other).is_none());
        assert!(manifest.origin("a").is_some());

        let mut detached = manifest.clone();
        assert_eq!(
            detached.detach_elements(&["a".into(), "b".into(), "c".into()]),
            3
        );
        assert!(detached.source(digest(4)).is_none());
        assert!(detached.source(other).is_some());
        assert!(detached.origin("d").is_some());
        detached.validate().unwrap();
        assert!(manifest.is_member("a", source, "sheet:1"));
    }

    #[test]
    fn origin_display_name_from_path_is_filename_only() {
        assert_eq!(
            display_name_from_path(Path::new("/tmp/private/deck.pptx")).unwrap(),
            "deck.pptx"
        );
        assert!(display_name_from_path(Path::new("/")).is_err());
        assert!(validate_display_name("ok name.pdf").is_ok());
        assert!(validate_display_name("bad\nname").is_err());
        assert!(validate_display_name(&"n".repeat(MAX_DISPLAY_NAME_BYTES + 1)).is_err());
    }

    #[test]
    fn origin_refresh_keeps_unchanged_local_and_source_edits() {
        let base = UnitSnapshot {
            notes: Some("baseline notes".into()),
            ..unit(&[("k1", "e1", 1), ("k2", "e2", 2), ("k3", "e3", 3)])
        };
        // k2 was locally edited, k3 untouched; source changed k1 and k3; fresh adds k4.
        let current = UnitSnapshot {
            notes: Some("user notes".into()),
            ..unit(&[("k1", "e1", 1), ("k2", "e2", 22), ("k3", "e3", 3)])
        };
        let fresh = UnitSnapshot {
            notes: Some("source notes must not win".into()),
            elements: vec![
                UnitElement {
                    key: "k1".into(),
                    element_id: None,
                    digest: digest(11),
                    pinned: false,
                },
                UnitElement {
                    key: "k2".into(),
                    element_id: None,
                    digest: digest(2),
                    pinned: false,
                },
                UnitElement {
                    key: "k3".into(),
                    element_id: None,
                    digest: digest(33),
                    pinned: false,
                },
                UnitElement {
                    key: "k4".into(),
                    element_id: None,
                    digest: digest(44),
                    pinned: false,
                },
            ],
        };
        let plan = plan_refresh(&base, &current, &fresh).unwrap();
        assert!(plan.safe_to_apply());
        assert!(!plan.requires_new_copy());
        assert!(plan.has_changes());
        assert_eq!(plan.notes.as_deref(), Some("user notes"));
        assert!(plan.actions.contains(&RefreshAction::Replace {
            key: "k1".into(),
            element_id: "e1".into(),
            digest: digest(11),
        }));
        assert!(plan.actions.contains(&RefreshAction::KeepLocal {
            key: "k2".into(),
            element_id: "e2".into(),
        }));
        assert!(plan.actions.contains(&RefreshAction::Replace {
            key: "k3".into(),
            element_id: "e3".into(),
            digest: digest(33),
        }));
        assert!(plan.actions.contains(&RefreshAction::Insert {
            key: "k4".into(),
            digest: digest(44),
        }));
        let json = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<RefreshPlan>(&json).unwrap(), plan);
    }

    #[test]
    fn origin_refresh_reports_conflicts_and_preserves_current() {
        // k1 both modified differently -> conflict; no action.
        // k2 local edit vs source delete -> conflict, keep current.
        // k3 local delete vs source modify -> conflict, stay deleted.
        // k4 both changed to same digest -> converged keep.
        // k5 source delete while untouched -> Delete.
        let base = unit(&[
            ("k1", "e1", 1),
            ("k2", "e2", 2),
            ("k3", "e3", 3),
            ("k4", "e4", 4),
            ("k5", "e5", 5),
        ]);
        let current = unit(&[
            ("k1", "e1", 10),
            ("k2", "e2", 20),
            ("k4", "e4", 40),
            ("k5", "e5", 5),
        ]);
        let fresh = UnitSnapshot {
            elements: vec![
                UnitElement {
                    key: "k1".into(),
                    element_id: None,
                    digest: digest(11),
                    pinned: false,
                },
                UnitElement {
                    key: "k3".into(),
                    element_id: None,
                    digest: digest(33),
                    pinned: false,
                },
                UnitElement {
                    key: "k4".into(),
                    element_id: None,
                    digest: digest(40),
                    pinned: false,
                },
            ],
            notes: None,
        };
        let plan = plan_refresh(&base, &current, &fresh).unwrap();
        assert!(!plan.safe_to_apply());
        assert!(plan.requires_new_copy());
        let kinds: Vec<_> = plan
            .conflicts
            .iter()
            .map(|c| (c.key.as_str(), &c.kind))
            .collect();
        assert!(kinds.contains(&("k1", &RefreshConflictKind::BothModified)));
        assert!(kinds.contains(&("k2", &RefreshConflictKind::LocalModifiedSourceDeleted)));
        assert!(kinds.contains(&("k3", &RefreshConflictKind::LocalDeletedSourceModified)));
        assert_eq!(plan.conflicts.len(), 3);
        // Conflicted keys never get an action; converged k4 is kept; untouched k5 deleted.
        assert!(!plan.actions.iter().any(|a| matches!(
            a,
            RefreshAction::Replace { key, .. }
                | RefreshAction::Insert { key, .. }
                | RefreshAction::Delete { key, .. }
                if key == "k1" || key == "k2" || key == "k3"
        )));
        assert!(plan.actions.contains(&RefreshAction::Keep {
            key: "k4".into(),
            element_id: "e4".into(),
        }));
        assert!(plan.actions.contains(&RefreshAction::Delete {
            key: "k5".into(),
            element_id: "e5".into(),
        }));
    }

    #[test]
    fn origin_refresh_pins_deletions_and_key_reuse() {
        let mut base = unit(&[("k1", "e1", 1), ("k2", "e2", 2)]);
        base.elements[0].pinned = true;
        let current = unit(&[("k1", "e1", 1), ("k2", "e2", 2), ("local", "e9", 9)]);
        let fresh = UnitSnapshot {
            elements: vec![
                UnitElement {
                    key: "k1".into(),
                    element_id: None,
                    digest: digest(11),
                    pinned: false,
                },
                UnitElement {
                    key: "local".into(),
                    element_id: None,
                    digest: digest(99),
                    pinned: false,
                },
            ],
            notes: None,
        };
        let plan = plan_refresh(&base, &current, &fresh).unwrap();
        assert!(plan.requires_new_copy());
        assert!(
            plan.conflicts
                .iter()
                .any(|c| c.key == "k1" && c.kind == RefreshConflictKind::PinnedElement)
        );
        // No action may replace/delete the pinned element or the colliding local key.
        assert!(!plan.actions.iter().any(|a| match a {
            RefreshAction::Replace { key, .. }
            | RefreshAction::Delete { key, .. }
            | RefreshAction::Insert { key, .. } => key == "k1" || key == "local",
            _ => false,
        }));
        assert!(plan.actions.contains(&RefreshAction::Delete {
            key: "k2".into(),
            element_id: "e2".into(),
        }));
        // Fresh key colliding with a different local element is a conflict, not an overwrite.
        let reused = plan_refresh(
            &unit(&[]),
            &unit(&[("x", "e1", 1)]),
            &UnitSnapshot {
                elements: vec![UnitElement {
                    key: "x".into(),
                    element_id: None,
                    digest: digest(2),
                    pinned: false,
                }],
                notes: None,
            },
        )
        .unwrap();
        assert!(
            reused
                .conflicts
                .iter()
                .any(|c| c.kind == RefreshConflictKind::KeyReused)
        );
        assert!(!reused.has_changes());

        // Local-only extras and deletions are preserved without conflict.
        let local_only = plan_refresh(
            &unit(&[("k1", "e1", 1), ("k2", "e2", 2)]),
            &unit(&[("k2", "e2", 2), ("extra", "e3", 3)]),
            &unit(&[("k1", "e1", 1), ("k2", "e2", 2)]),
        )
        .unwrap();
        assert!(local_only.safe_to_apply());
        assert!(local_only.actions.contains(&RefreshAction::KeepDeleted {
            key: "k1".into(),
            element_id: "e1".into(),
        }));
        assert!(local_only.actions.contains(&RefreshAction::KeepLocal {
            key: "extra".into(),
            element_id: "e3".into(),
        }));
    }

    #[test]
    fn origin_refresh_rejects_invalid_or_ambiguous_snapshots() {
        let dup_key = UnitSnapshot {
            elements: vec![
                UnitElement {
                    key: "k".into(),
                    element_id: Some("e1".into()),
                    digest: digest(1),
                    pinned: false,
                },
                UnitElement {
                    key: "k".into(),
                    element_id: Some("e2".into()),
                    digest: digest(2),
                    pinned: false,
                },
            ],
            notes: None,
        };
        assert!(plan_refresh(&dup_key, &unit(&[]), &unit(&[])).is_err());
        let no_id = UnitSnapshot {
            elements: vec![UnitElement {
                key: "k".into(),
                element_id: None,
                digest: digest(1),
                pinned: false,
            }],
            notes: None,
        };
        assert!(plan_refresh(&no_id, &unit(&[]), &unit(&[])).is_err());
        let long_notes = UnitSnapshot {
            elements: vec![],
            notes: Some("x".repeat(MAX_NOTES_CHARS + 1)),
        };
        assert!(long_notes.validate().is_err());
        let duplicate_id = UnitSnapshot {
            elements: vec![
                UnitElement {
                    key: "a".into(),
                    element_id: Some("e".into()),
                    digest: digest(1),
                    pinned: false,
                },
                UnitElement {
                    key: "b".into(),
                    element_id: Some("e".into()),
                    digest: digest(2),
                    pinned: false,
                },
            ],
            notes: None,
        };
        assert!(duplicate_id.validate().is_err());
    }

    #[test]
    fn origin_archive_retains_verifies_and_removes() {
        let root = temp_root("archive");
        let _cleanup = Cleanup(root.clone());
        let archive = SourceArchive::new(&root).unwrap();
        assert_eq!(archive.limit(), MAX_RETAINED_SOURCE_BYTES);
        let bytes = b"exact source snapshot bytes";
        let expected = ContentDigest::of(bytes);
        let kept = archive.retain(bytes).unwrap();
        assert_eq!(
            kept,
            RetainedSource {
                digest: expected,
                size: bytes.len() as u64
            }
        );
        assert!(archive.exists(expected));
        assert_eq!(archive.verify(expected).unwrap(), bytes);
        // Repeated retain is idempotent and does not replace the existing file.
        assert_eq!(archive.retain(bytes).unwrap(), kept);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = fs::metadata(&root).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            let file = root.join(format!("{}.{SOURCE_FILE_EXTENSION}", expected.to_hex()));
            let file_mode = fs::metadata(file).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600);
        }
        // Explicit removal only; second removal is a no-op, verify reports missing.
        assert!(archive.remove(expected).unwrap());
        assert!(!archive.remove(expected).unwrap());
        assert!(!archive.exists(expected));
        assert_eq!(
            archive.verify(expected),
            Err(OriginError::NotFound(expected))
        );

        // Stale/missing reselection still verifies by digest.
        verify_source_bytes(expected, bytes).unwrap();
        assert!(verify_source_bytes(expected, b"newer source").is_err());
    }

    #[test]
    fn origin_archive_is_bounded_and_detects_tamper() {
        let root = temp_root("bounded");
        let _cleanup = Cleanup(root.clone());
        let archive = SourceArchive::with_limit(&root, 8).unwrap();
        assert_eq!(
            archive.retain(b"123456789").unwrap_err(),
            OriginError::TooLarge { size: 9, limit: 8 }
        );
        assert!(!archive.exists(ContentDigest::of(b"123456789")));
        let kept = archive.retain_reader(&b"12345678"[..]).unwrap();
        assert_eq!(kept.size, 8);
        let over = archive.retain_reader(&b"123456789"[..]).unwrap_err();
        assert_eq!(over, OriginError::TooLarge { size: 9, limit: 8 });
        assert!(SourceArchive::with_limit(&root, 0).is_err());
        assert!(SourceArchive::with_limit(&root, MAX_RETAINED_SOURCE_BYTES + 1).is_err());

        // Tampered bytes are detected and never silently overwritten by another retain.
        let bytes = archive.verify(kept.digest).unwrap();
        let path = root.join(format!("{}.{SOURCE_FILE_EXTENSION}", kept.digest.to_hex()));
        fs::write(&path, b"XXXXXXXX").unwrap();
        assert!(matches!(
            archive.verify(kept.digest),
            Err(OriginError::DigestMismatch { .. })
        ));
        assert!(archive.retain(&bytes).is_err());
        assert!(archive.remove(kept.digest).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn origin_archive_refuses_symlink_root() {
        let base = temp_root("symlink-base");
        let _cleanup = Cleanup(base.clone());
        let target = base.join("target");
        fs::create_dir_all(&target).unwrap();
        let link = base.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(SourceArchive::new(&link).is_err());
    }
}
