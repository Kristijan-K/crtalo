//! F06: the bounded OPC package reader shared by the PowerPoint and workbook adapters.
//!
//! A [`PartSource`] is opened from a job's read-only [`BlobStore`] and parses the ZIP central
//! directory once. It exposes normalized package part names, bounded part reads, strict XML
//! parsing (no DTDs, node/depth limits), relationships (external targets warned and never fetched)
//! and typed `[Content_Types].xml` / root-relationship checks. It never reads a path and never
//! extracts arbitrary member names onto disk.

pub mod xml;
mod zip;

use super::api::{BlobStore, ReadCtx};
use super::budget::Budget;
use super::types::{BlobId, CancelFlag, Fault, Format, Issue, IssueCode, Severity, Snapshot};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The entries of `[Content_Types].xml`: defaults by extension and overrides by part name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContentTypes {
    defaults: BTreeMap<String, String>,
    overrides: BTreeMap<String, String>,
}

impl ContentTypes {
    pub fn default_for(&self, extension: &str) -> Option<&str> {
        self.defaults
            .get(&extension.trim_start_matches('.').to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn override_for(&self, part: &str) -> Option<&str> {
        self.overrides
            .get(&part.trim_start_matches('/').to_ascii_lowercase())
            .map(String::as_str)
    }

    /// The content type of a part: an override when present, otherwise its extension default.
    pub fn content_type(&self, part: &str) -> Option<&str> {
        let normalized = part.trim_start_matches('/');
        self.override_for(normalized).or_else(|| {
            normalized
                .rsplit_once('.')
                .and_then(|(_, extension)| self.default_for(extension))
        })
    }

    /// The first default, override value or override part name that names macro-enabled or active
    /// content.
    pub fn active_content(&self) -> Option<String> {
        let bad = |text: &str| {
            let lower = text.to_ascii_lowercase();
            [
                "macroenabled",
                "vba",
                "activex",
                "oleobject",
                "ms-office.control",
            ]
            .iter()
            .any(|needle| lower.contains(needle))
        };
        for (extension, content_type) in &self.defaults {
            if bad(extension) || bad(content_type) {
                return Some(format!(".{extension} ({content_type})"));
            }
        }
        for (part, content_type) in &self.overrides {
            if bad(part) || bad(content_type) {
                return Some(format!("{part} ({content_type})"));
            }
        }
        None
    }

    pub fn entries(&self) -> usize {
        self.defaults.len() + self.overrides.len()
    }
}

/// One parsed relationship in an OPC `.rels` part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relationship {
    pub id: String,
    pub rel_type: String,
    pub target: String,
    /// True when `TargetMode="External"`; target is never resolved or fetched.
    pub external: bool,
    /// The normalized package part name for an internal target, or `None` for an external one.
    pub resolved: Option<String>,
}

/// The typed result of validating that a package is an OPC container for the expected format.
#[derive(Clone, Debug, PartialEq)]
pub struct PackageInfo {
    pub format: Format,
    pub main_part: String,
    pub content_types: ContentTypes,
    pub issues: Vec<Issue>,
}

/// Concrete bounded source of OPC package parts. Adapters read parts by normalized member name
/// (`read_part`); no source path or arbitrary ZIP entry is ever exposed.
pub struct PartSource<'a> {
    zip: zip::ZipReader<'a>,
    budget: Arc<Budget>,
    cancel: CancelFlag,
}

impl<'a> PartSource<'a> {
    /// Opens the ZIP directory of `blob`. The budget is shared with the job; opening charges one
    /// member unit per directory entry.
    pub fn open(
        blobs: &'a dyn BlobStore,
        blob: BlobId,
        budget: Arc<Budget>,
        cancel: &CancelFlag,
    ) -> Result<PartSource<'a>, Fault> {
        let zip = zip::ZipReader::open(blobs, blob, &budget, cancel)?;
        Ok(PartSource {
            zip,
            budget,
            cancel: cancel.clone(),
        })
    }

    /// Opens the snapshot's private blob with the context's blob store and cancel flag.
    pub fn from_snapshot(
        snapshot: &Snapshot,
        cx: &ReadCtx<'a>,
        budget: Arc<Budget>,
    ) -> Result<PartSource<'a>, Fault> {
        Self::open(cx.blobs, snapshot.blob, budget, cx.cancel)
    }

    /// Every stored part name, sorted by name (directories are not parts).
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.zip.entries.keys().map(String::as_str)
    }

    pub fn contains(&self, name: &str) -> bool {
        normalize_part_name(name)
            .ok()
            .is_some_and(|name| self.zip.entries.contains_key(&name))
    }

    /// Reads one package part, bounded by the XML-part limit for XML/rels members and by the
    /// package-inflated budget for every member. A missing part is `Ok(None)`.
    pub fn read_part(&self, name: &str) -> Result<Option<Vec<u8>>, Fault> {
        let normalized = normalize_part_name(name)?;
        self.zip.read_entry(&normalized, &self.budget, &self.cancel)
    }

    /// Alias matching the workbook adapter's `PartSource::part` name; returns owned bytes.
    pub fn part(&self, name: &str) -> Result<Option<Vec<u8>>, Fault> {
        self.read_part(name)
    }

    /// Reads and parses an XML part with DTD refusal, node/depth limits and cancellation. The
    /// closure borrows the parsed tree; the bytes stay private to this call.
    pub fn with_xml<T>(
        &self,
        name: &str,
        inspect: impl FnOnce(&roxmltree::Document<'_>) -> Result<T, Fault>,
    ) -> Result<Option<T>, Fault> {
        let normalized = normalize_part_name(name)?;
        let Some(bytes) = self.read_part(&normalized)? else {
            return Ok(None);
        };
        let limits = self.budget.limits();
        let text = xml::decode_xml(&bytes, &normalized, limits)?;
        let doc = xml::parse_xml(&text, &normalized, limits, &self.cancel)?;
        Ok(Some(inspect(&doc)?))
    }

    /// Parses `[Content_Types].xml`, requiring it to exist and be a valid `Types` part.
    pub fn content_types(&self) -> Result<ContentTypes, Fault> {
        match self.with_xml("[Content_Types].xml", parse_content_types_doc)? {
            Some(types) => Ok(types),
            None => Err(Fault::Malformed(
                "the package has no [Content_Types].xml".into(),
            )),
        }
    }

    /// Parses the `.rels` part for `part` (`""` for package root). Missing rels are an empty list.
    pub fn relationships(&self, part: &str) -> Result<Vec<Relationship>, Fault> {
        let source = if part.is_empty() {
            String::new()
        } else {
            normalize_part_name(part)?
        };
        let rels_name = rels_path(&source)?;
        self.relationships_at(&rels_name, &source)
    }

    /// Package-root relationships (`_rels/.rels`).
    pub fn root_relationships(&self) -> Result<Vec<Relationship>, Fault> {
        self.relationships("")
    }

    /// Finds an internal relationship by id in `part`'s rels.
    pub fn relationship(&self, part: &str, id: &str) -> Result<Option<Relationship>, Fault> {
        Ok(self
            .relationships(part)?
            .into_iter()
            .find(|relationship| relationship.id == id))
    }

    fn relationships_at(
        &self,
        rels_name: &str,
        source_part: &str,
    ) -> Result<Vec<Relationship>, Fault> {
        match self.with_xml(rels_name, |doc| parse_relationships_doc(doc, source_part))? {
            Some(list) => Ok(list),
            None => Ok(Vec::new()),
        }
    }

    /// Checks that this package is a valid OPC container for `expected`: `[Content_Types].xml`,
    /// a single internal `officeDocument` root relationship to an existing main part with the
    /// matching content type, and no macro-enabled/active content. External relationships are
    /// ignored with a warning issue; internal relationship targets may use `..` but may not escape
    /// the package root.
    pub fn validate_opc(&self, expected: Format) -> Result<PackageInfo, Fault> {
        if !matches!(expected, Format::Pptx | Format::Xlsx) {
            return Err(Fault::Refused(
                "this package format is not an OPC document".into(),
            ));
        }
        let content_types = self.content_types()?;
        if let Some(active) = content_types.active_content() {
            return Err(Fault::Refused(format!(
                "macro-enabled or active content packages are refused: {active}"
            )));
        }
        let root = self.root_relationships()?;
        let mut office = Vec::new();
        for relationship in &root {
            if relationship.rel_type.rsplit('/').next() == Some("officeDocument") {
                office.push(relationship);
            }
        }
        if office.is_empty() {
            return Err(Fault::Malformed(
                "the package has no officeDocument root relationship".into(),
            ));
        }
        if office.len() > 1 {
            return Err(Fault::Malformed(
                "the package has more than one officeDocument root relationship".into(),
            ));
        }
        let main_rel = office[0];
        if main_rel.external {
            return Err(Fault::Malformed(
                "the officeDocument relationship may not be external".into(),
            ));
        }
        let main_part = main_rel.resolved.clone().ok_or_else(|| {
            Fault::Malformed("the officeDocument relationship has no internal target".into())
        })?;
        if !self.zip.entries.contains_key(&main_part) {
            return Err(Fault::Malformed(format!(
                "the officeDocument part {main_part} is missing"
            )));
        }
        let main_type = content_types.content_type(&main_part).ok_or_else(|| {
            Fault::Malformed(format!("the main part {main_part} has no content type"))
        })?;
        let main_lower = main_type.to_ascii_lowercase();
        let matches = match expected {
            Format::Pptx => main_lower.contains("presentationml.presentation.main+xml"),
            Format::Xlsx => main_lower.contains("spreadsheetml.sheet.main+xml"),
            Format::Pdf => false,
        };
        if !matches {
            return Err(Fault::Malformed(format!(
                "the package content type does not match .{}",
                expected.extension()
            )));
        }
        let mut issues = Vec::new();
        for name in self.names() {
            if !name.ends_with(".rels") {
                continue;
            }
            let Some(source) = source_of_rels(name) else {
                continue;
            };
            let relationships = self.relationships_at(name, &source)?;
            for relationship in relationships {
                if relationship.external {
                    if issues.len() < 100 {
                        issues.push(
                            Issue::new(IssueCode::DependencyMissing, Severity::Warn)
                                .with_detail("external relationship ignored; nothing was fetched"),
                        );
                    }
                }
            }
        }
        Ok(PackageInfo {
            format: expected,
            main_part,
            content_types,
            issues,
        })
    }
}

/// Normalizes a package part name: forward slashes, no leading slash in the result, no `.`/`..`,
/// backslashes, colon, controls, query/fragment or percent-encoded traversal. Empty part names
/// are refused (`""` is only valid as the root source argument to relationships helpers).
pub fn normalize_part_name(name: &str) -> Result<String, Fault> {
    if name.is_empty()
        || name.len() > 4096
        || name.contains('\0')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('?')
        || name.contains('#')
        || name.chars().any(char::is_control)
    {
        return Err(Fault::Malformed(format!(
            "unsafe package part name {name:?}"
        )));
    }
    let body = name.strip_prefix('/').unwrap_or(name);
    if body.is_empty() || body.starts_with('/') || body.contains("//") {
        return Err(Fault::Malformed(format!(
            "unsafe package part name {name:?}"
        )));
    }
    for segment in body.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Fault::Malformed(format!(
                "unsafe package part name {name:?}"
            )));
        }
        if segment.to_ascii_lowercase().contains("%2f")
            || segment.to_ascii_lowercase().contains("%5c")
        {
            return Err(Fault::Malformed(format!(
                "unsafe package part name {name:?}"
            )));
        }
        let decoded = percent_decode(segment);
        if decoded == "." || decoded == ".." || decoded.contains('/') || decoded.contains('\\') {
            return Err(Fault::Malformed(format!(
                "unsafe package part name {name:?}"
            )));
        }
    }
    Ok(body.to_owned())
}

fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hi = (bytes[index + 1] as char).to_digit(16);
            let lo = (bytes[index + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolves an internal relationship target relative to `source_part`. An OPC relative target may
/// contain `..`, but climbing above the package root is refused. A target carrying a scheme
/// (containing `:`) is reported as `None` (external) and must be marked external by the caller.
pub fn resolve_target(source_part: &str, target: &str) -> Result<Option<String>, Fault> {
    if target.is_empty()
        || target.len() > 4096
        || target.contains('\0')
        || target.contains('\\')
        || target.chars().any(char::is_control)
    {
        return Err(Fault::Malformed(format!(
            "unsafe relationship target {target:?}"
        )));
    }
    if target.contains(':') {
        return Ok(None);
    }
    if target.starts_with('#') {
        return Err(Fault::Malformed(
            "a relationship target cannot be only a fragment".into(),
        ));
    }
    let mut segments: Vec<String> = if target.starts_with('/') || source_part.is_empty() {
        Vec::new()
    } else {
        let source = normalize_part_name(source_part)?;
        source
            .rsplit_once('/')
            .map(|(dir, _)| dir.split('/').map(str::to_owned).collect())
            .unwrap_or_default()
    };
    for segment in target.trim_start_matches('/').split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                if segments.pop().is_none() {
                    return Err(Fault::Malformed(format!(
                        "relationship target {target:?} escapes the package root"
                    )));
                }
            }
            other => segments.push(other.to_owned()),
        }
    }
    if segments.is_empty() {
        return Err(Fault::Malformed(format!(
            "relationship target {target:?} names no part"
        )));
    }
    let joined = segments.join("/");
    normalize_part_name(&joined).map(Some)
}

/// The `.rels` part path for a source part (`""` for the package root).
pub fn rels_path(source_part: &str) -> Result<String, Fault> {
    if source_part.is_empty() {
        return Ok("_rels/.rels".into());
    }
    let source = normalize_part_name(source_part)?;
    let (dir, name) = match source.rsplit_once('/') {
        Some((dir, name)) => (Some(dir), name),
        None => (None, source.as_str()),
    };
    if name.is_empty() {
        return Err(Fault::Malformed(format!(
            "unsafe relationship source {source_part:?}"
        )));
    }
    Ok(match dir {
        Some(dir) => format!("{dir}/_rels/{name}.rels"),
        None => format!("_rels/{name}.rels"),
    })
}

fn source_of_rels(path: &str) -> Option<String> {
    if path == "_rels/.rels" {
        return Some(String::new());
    }
    if let Some(rest) = path.strip_prefix("_rels/") {
        return rest.strip_suffix(".rels").map(str::to_owned);
    }
    let (dir, rest) = path.rsplit_once("/_rels/")?;
    let name = rest.strip_suffix(".rels")?;
    if name.is_empty() {
        return None;
    }
    Some(format!("{dir}/{name}"))
}

fn parse_content_types_doc(doc: &roxmltree::Document<'_>) -> Result<ContentTypes, Fault> {
    let root = doc.root_element();
    if root.tag_name().name() != "Types" {
        return Err(Fault::Malformed(
            "[Content_Types].xml is not a Types document".into(),
        ));
    }
    let mut types = ContentTypes::default();
    for node in root.children().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "Default" => {
                let extension = node
                    .attribute("Extension")
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        Fault::Malformed("a Default content type has no Extension".into())
                    })?;
                let content_type = node
                    .attribute("ContentType")
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        Fault::Malformed("a Default content type has no ContentType".into())
                    })?;
                let key = extension.trim_start_matches('.').to_ascii_lowercase();
                if types
                    .defaults
                    .insert(key, content_type.to_owned())
                    .is_some()
                {
                    return Err(Fault::Malformed(format!(
                        "duplicate content type default for {extension}"
                    )));
                }
            }
            "Override" => {
                let part_name = node
                    .attribute("PartName")
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        Fault::Malformed("an Override content type has no PartName".into())
                    })?;
                if !part_name.starts_with('/') {
                    return Err(Fault::Malformed(format!(
                        "content type override {part_name:?} is not an absolute part name"
                    )));
                }
                let normalized = normalize_part_name(part_name)?;
                let content_type = node
                    .attribute("ContentType")
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        Fault::Malformed("an Override content type has no ContentType".into())
                    })?;
                let key = normalized.to_ascii_lowercase();
                if types
                    .overrides
                    .insert(key, content_type.to_owned())
                    .is_some()
                {
                    return Err(Fault::Malformed(format!(
                        "duplicate content type override for {part_name}"
                    )));
                }
            }
            _ => {}
        }
    }
    if types.entries() == 0 {
        return Err(Fault::Malformed(
            "[Content_Types].xml declares no content types".into(),
        ));
    }
    Ok(types)
}

fn parse_relationships_doc(
    doc: &roxmltree::Document<'_>,
    source_part: &str,
) -> Result<Vec<Relationship>, Fault> {
    let root = doc.root_element();
    if root.tag_name().name() != "Relationships" {
        return Err(Fault::Malformed(
            "a relationships part is not a Relationships document".into(),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for node in root.children().filter(|n| n.is_element()) {
        if node.tag_name().name() != "Relationship" {
            continue;
        }
        let id = node
            .attribute("Id")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Fault::Malformed("a relationship has no Id".into()))?
            .to_owned();
        if !seen.insert(id.clone()) {
            return Err(Fault::Malformed(format!("duplicate relationship id {id}")));
        }
        if id.len() > 256 {
            return Err(Fault::Malformed("a relationship id is too long".into()));
        }
        let rel_type = node
            .attribute("Type")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Fault::Malformed("a relationship has no Type".into()))?
            .to_owned();
        let target = node
            .attribute("Target")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Fault::Malformed("a relationship has no Target".into()))?
            .to_owned();
        let external = node
            .attribute("TargetMode")
            .is_some_and(|mode| mode.eq_ignore_ascii_case("External"));
        let resolved = if external {
            None
        } else {
            match resolve_target(source_part, &target)? {
                Some(resolved) => Some(resolved),
                None => {
                    return Err(Fault::Malformed(format!(
                        "relationship {id} has a scheme target without TargetMode=External"
                    )));
                }
            }
        };
        out.push(Relationship {
            id,
            rel_type,
            target,
            external,
            resolved,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
