//! Bounded OPC part access and XML helpers.
//!
//! `PartSource` is the lookup contract the shared package reader (F06) will implement. `MemoryParts`
//! serves fixtures. Nothing here touches the file system, and nothing is extracted from arbitrary
//! member names: every lookup goes through `safe_name`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use super::error::{XlsxError, XlsxResult};

/// Largest XML part read. Matches the shared package budget in the design (32 MiB).
pub(crate) const MAX_PART_BYTES: usize = 32 * 1024 * 1024;
/// Node budget per parsed part. roxmltree counts text nodes as well.
pub(crate) const MAX_XML_NODES: u32 = 1_000_000;
/// Element nesting budget per parsed part.
pub(crate) const MAX_XML_DEPTH: usize = 128;
/// Relationships read from one `.rels` part.
pub(crate) const MAX_RELS: usize = 100_000;

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

pub(crate) type XmlNode<'a, 'i> = roxmltree::Node<'a, 'i>;

/// Returns the bytes of one package part by name (no leading slash), or `None` when absent.
pub(crate) trait PartSource {
    fn part(&self, name: &str) -> XlsxResult<Option<Cow<'_, [u8]>>>;
}

/// In-memory package used by fixtures and by callers that already hold decoded parts.
#[derive(Debug, Default, Clone)]
pub(crate) struct MemoryParts {
    parts: BTreeMap<String, Vec<u8>>,
}

impl MemoryParts {
    pub(crate) fn with(mut self, name: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.parts
            .insert(name.trim_start_matches('/').to_owned(), bytes.into());
        self
    }
}

impl PartSource for MemoryParts {
    fn part(&self, name: &str) -> XlsxResult<Option<Cow<'_, [u8]>>> {
        let name = safe_name(name)?;
        Ok(self.parts.get(&name).map(|b| Cow::Borrowed(b.as_slice())))
    }
}

/// Normalizes a package part name and refuses anything that could leave the package.
pub(crate) fn safe_name(name: &str) -> XlsxResult<String> {
    let trimmed = name.strip_prefix('/').unwrap_or(name);
    let bad = trimmed.is_empty()
        || trimmed.contains(['\\', ':'])
        || trimmed
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..");
    if bad {
        return Err(XlsxError::new(
            "unsafe_reference",
            format!("part name {trimmed:?}"),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Fetches one part, enforcing the byte budget before anything is parsed.
pub(crate) fn fetch<'a>(src: &'a dyn PartSource, name: &str) -> XlsxResult<Option<Cow<'a, [u8]>>> {
    let name = safe_name(name)?;
    match src.part(&name)? {
        Some(bytes) if bytes.len() > MAX_PART_BYTES => Err(XlsxError::new(
            "budget_exceeded",
            format!("part {name} is {} bytes", bytes.len()),
        )),
        other => Ok(other),
    }
}

/// Like `fetch`, but a missing part is an error.
pub(crate) fn require<'a>(src: &'a dyn PartSource, name: &str) -> XlsxResult<Cow<'a, [u8]>> {
    fetch(src, name)?.ok_or_else(|| XlsxError::new("missing_part", name.to_owned()))
}

/// Parses one XML part with DTDs refused and node and depth budgets applied, then runs `f` on it.
pub(crate) fn with_xml<T>(
    bytes: &[u8],
    part: &str,
    f: impl FnOnce(&roxmltree::Document<'_>) -> XlsxResult<T>,
) -> XlsxResult<T> {
    if bytes.len() > MAX_PART_BYTES {
        return Err(XlsxError::new(
            "budget_exceeded",
            format!("{part} is {} bytes", bytes.len()),
        ));
    }
    let body = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let text = std::str::from_utf8(body).map_err(|_| malformed(part, "not UTF-8"))?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
    };
    let doc = roxmltree::Document::parse_with_options(text, options).map_err(|err| {
        let code = match err {
            roxmltree::Error::DtdDetected => "dtd_rejected",
            roxmltree::Error::NodesLimitReached => "budget_exceeded",
            _ => "malformed_part",
        };
        XlsxError::new(code, format!("{part}: {err}"))
    })?;
    check_depth(&doc, part)?;
    f(&doc)
}

fn check_depth(doc: &roxmltree::Document<'_>, part: &str) -> XlsxResult<()> {
    // Iterative walk, so a hostile nesting depth cannot exhaust the stack.
    let mut stack = vec![(doc.root(), 0usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_XML_DEPTH {
            return Err(XlsxError::new(
                "budget_exceeded",
                format!("{part} nests deeper than {MAX_XML_DEPTH}"),
            ));
        }
        stack.extend(
            node.children()
                .filter(|c| c.is_element())
                .map(|c| (c, depth + 1)),
        );
    }
    Ok(())
}

pub(crate) fn malformed(part: &str, what: impl Into<String>) -> XlsxError {
    XlsxError::new("malformed_part", format!("{part}: {}", what.into()))
}

/// Child elements with the given local name, in document order.
pub(crate) fn named<'a, 'i>(
    node: XmlNode<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = XmlNode<'a, 'i>> {
    node.children()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

pub(crate) fn child<'a, 'i>(node: XmlNode<'a, 'i>, name: &'static str) -> Option<XmlNode<'a, 'i>> {
    named(node, name).next()
}

/// Concatenated character data of the element's direct text children.
pub(crate) fn text_of(node: XmlNode<'_, '_>) -> String {
    node.children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text())
        .collect()
}

/// An attribute in a relationships namespace (for example `r:id`), by local name.
pub(crate) fn rel_attr(node: XmlNode<'_, '_>, local: &str) -> Option<String> {
    node.attributes()
        .find(|a| a.name() == local && a.namespace().is_some_and(|ns| ns.contains("relationships")))
        .map(|a| a.value().to_owned())
}

/// Parses an unprefixed attribute into any `FromStr` type.
pub(crate) fn num_attr<T: FromStr>(node: XmlNode<'_, '_>, name: &str) -> Option<T> {
    node.attribute(name)?.parse().ok()
}

/// One relationship from a `.rels` part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rel {
    pub(crate) id: String,
    pub(crate) ty: String,
    pub(crate) target: String,
    pub(crate) external: bool,
}

/// Where the relationships for `part` live. The package root has an empty part name.
pub(crate) fn rels_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// Reads the relationships owned by `part`. A missing `.rels` part means no relationships.
pub(crate) fn read_rels(src: &dyn PartSource, part: &str) -> XlsxResult<Vec<Rel>> {
    let name = rels_path(part);
    let Some(bytes) = fetch(src, &name)? else {
        return Ok(Vec::new());
    };
    with_xml(&bytes, &name, |doc| {
        let mut out: Vec<Rel> = Vec::new();
        let mut seen = BTreeSet::new();
        for rel in named(doc.root_element(), "Relationship") {
            if out.len() >= MAX_RELS {
                return Err(XlsxError::new(
                    "budget_exceeded",
                    format!("{name} has more than {MAX_RELS} relationships"),
                ));
            }
            let id = rel
                .attribute("Id")
                .ok_or_else(|| malformed(&name, "relationship without Id"))?;
            if !seen.insert(id.to_owned()) {
                return Err(malformed(&name, "duplicate relationship Id"));
            }
            out.push(Rel {
                id: id.to_owned(),
                ty: rel.attribute("Type").unwrap_or_default().to_owned(),
                target: rel.attribute("Target").unwrap_or_default().to_owned(),
                external: rel.attribute("TargetMode") == Some("External"),
            });
        }
        Ok(out)
    })
}

/// Resolves a relationship target against the part that owns it. Absolute targets start at the
/// package root and relative ones at the owner's folder. Escaping above the root is refused, and so
/// are query and fragment forms.
pub(crate) fn resolve_target(owner: &str, target: &str) -> XlsxResult<String> {
    let bad = |why: &str| {
        XlsxError::new(
            "unsafe_reference",
            format!("{why}: {target:?} from {owner:?}"),
        )
    };
    if target.is_empty() || target.contains(['\\', '?', '#', ':']) {
        return Err(bad("unsupported target"));
    }
    let mut segs: Vec<&str> = Vec::new();
    let owner_dir = if target.starts_with('/') {
        None
    } else {
        owner.rsplit_once('/').map(|(dir, _)| dir)
    };
    if let Some(dir) = owner_dir {
        segs.extend(dir.split('/'));
    }
    for seg in target.trim_start_matches('/').split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if segs.pop().is_none() {
                    return Err(bad("escapes package root"));
                }
            }
            other => segs.push(other),
        }
    }
    if segs.is_empty() {
        return Err(bad("empty target"));
    }
    Ok(segs.join("/"))
}

/// The relationship of `rels` whose Id matches.
pub(crate) fn find_rel<'r>(rels: &'r [Rel], id: &str) -> Option<&'r Rel> {
    rels.iter().find(|r| r.id == id)
}

/// Internal relationships whose type ends with `suffix`.
pub(crate) fn rels_of_type<'r>(rels: &'r [Rel], suffix: &str) -> Vec<&'r Rel> {
    rels.iter()
        .filter(|r| !r.external && r.ty.ends_with(suffix))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_relative_absolute_and_escapes() {
        assert_eq!(
            resolve_target("xl/workbook.xml", "worksheets/sheet1.xml").unwrap(),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(
            resolve_target("xl/worksheets/sheet1.xml", "../drawings/drawing1.xml").unwrap(),
            "xl/drawings/drawing1.xml"
        );
        assert_eq!(
            resolve_target("xl/workbook.xml", "/xl/styles.xml").unwrap(),
            "xl/styles.xml"
        );
        assert!(resolve_target("xl/workbook.xml", "../../etc/passwd").is_err());
        assert!(resolve_target("xl/workbook.xml", "https://example.test/x").is_err());
        assert!(resolve_target("xl/workbook.xml", "a.xml?x=1").is_err());
    }

    #[test]
    fn safe_names_refuse_escape_forms() {
        assert_eq!(safe_name("/xl/workbook.xml").unwrap(), "xl/workbook.xml");
        assert!(safe_name("xl/../../x").is_err());
        assert!(safe_name("xl\\x").is_err());
        assert!(safe_name("").is_err());
        assert!(safe_name("xl//x").is_err());
    }

    #[test]
    fn rels_paths() {
        assert_eq!(rels_path(""), "_rels/.rels");
        assert_eq!(rels_path("xl/workbook.xml"), "xl/_rels/workbook.xml.rels");
    }

    #[test]
    fn dtd_is_rejected_before_entities_resolve() {
        let bytes = br#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]><x>&e;</x>"#;
        let err = with_xml(bytes, "x.xml", |_| Ok(())).unwrap_err();
        assert_eq!(err.code, "dtd_rejected");
    }

    #[test]
    fn deep_nesting_is_bounded() {
        let mut xml = String::from("<r>");
        for _ in 0..(MAX_XML_DEPTH + 5) {
            xml.push_str("<n>");
        }
        for _ in 0..(MAX_XML_DEPTH + 5) {
            xml.push_str("</n>");
        }
        xml.push_str("</r>");
        let err = with_xml(xml.as_bytes(), "deep.xml", |_| Ok(())).unwrap_err();
        assert_eq!(err.code, "budget_exceeded");
    }
}
