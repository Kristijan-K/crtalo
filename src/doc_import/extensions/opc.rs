//! Bounded access to the parts of a ZIP-based package (Visio, Word, ODF). Every read goes
//! through the host's [`PartLookup`], counts toward the package budget, and is addressed by a
//! normalised name. External relationships are reported, never followed.

use super::{MAX_DEPTH, MAX_PACKAGE_READ_BYTES, MAX_PART_BYTES, PartLookup, ReadError};
use std::cell::Cell;

/// XML nodes one parsed part may hold.
const XML_NODE_LIMIT: u32 = 1_000_000;

/// One relationship from a `.rels` part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rel {
    pub id: String,
    /// The full relationship type URI.
    pub ty: String,
    /// The target as written. Resolve with [`resolve`] when internal.
    pub target: String,
    pub external: bool,
}

impl Rel {
    /// Whether the relationship type ends with `suffix`, which matches strict and transitional
    /// namespace variants alike.
    pub fn is(&self, suffix: &str) -> bool {
        self.ty.ends_with(suffix)
    }
}

/// A package being read, with a running budget over every part it asks for.
pub struct Package<'a> {
    parts: &'a dyn PartLookup,
    read: Cell<usize>,
}

impl<'a> Package<'a> {
    pub fn new(parts: &'a dyn PartLookup) -> Self {
        Package {
            parts,
            read: Cell::new(0),
        }
    }

    /// The bytes of a part, or `None` when absent. Enforces the part and package budgets.
    pub fn bytes(&self, name: &str) -> Result<Option<Vec<u8>>, ReadError> {
        let name = normalise_name(name)?;
        let Some(bytes) = self.parts.part(&name, MAX_PART_BYTES)? else {
            return Ok(None);
        };
        if bytes.len() > MAX_PART_BYTES {
            return Err(ReadError::new(
                "part_too_large",
                format!("part {name} exceeds 32 MiB"),
            ));
        }
        let total = self.read.get().saturating_add(bytes.len());
        if total > MAX_PACKAGE_READ_BYTES {
            return Err(ReadError::new(
                "package_too_large",
                "the package exceeds the 256 MiB read budget",
            ));
        }
        self.read.set(total);
        Ok(Some(bytes))
    }

    /// The text of a UTF-8 part, without a byte-order mark.
    pub fn text(&self, name: &str) -> Result<Option<String>, ReadError> {
        let Some(bytes) = self.bytes(name)? else {
            return Ok(None);
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| ReadError::new("not_utf8", format!("part {name} is not UTF-8")))?;
        Ok(Some(
            text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned(),
        ))
    }

    /// The text of a part that must exist.
    pub fn required_text(&self, name: &str) -> Result<String, ReadError> {
        self.text(name)?.ok_or_else(|| {
            ReadError::new("missing_part", format!("the package has no {name} part"))
        })
    }

    /// The relationships of a part, from its `_rels` companion. An absent companion is empty.
    pub fn rels(&self, part: &str) -> Result<Vec<Rel>, ReadError> {
        self.rels_at(&rels_part_name(part))
    }

    /// The package's root relationships from `_rels/.rels`. Absent is empty.
    pub fn root_rels(&self) -> Result<Vec<Rel>, ReadError> {
        self.rels_at("_rels/.rels")
    }

    fn rels_at(&self, name: &str) -> Result<Vec<Rel>, ReadError> {
        let Some(text) = self.text(name)? else {
            return Ok(Vec::new());
        };
        let doc = parse_xml(&text)?;
        let mut out = Vec::new();
        for node in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "Relationship")
        {
            let (Some(id), Some(ty), Some(target)) =
                (attr(node, "Id"), attr(node, "Type"), attr(node, "Target"))
            else {
                continue;
            };
            let external = attr(node, "TargetMode") == Some("External");
            out.push(Rel {
                id: id.to_owned(),
                ty: ty.to_owned(),
                target: target.to_owned(),
                external,
            });
        }
        Ok(out)
    }
}

/// `word/document.xml` → `word/_rels/document.xml.rels`; the root → `_rels/.rels`.
pub fn rels_part_name(part: &str) -> String {
    match part.rfind('/') {
        Some(i) => format!("{}/_rels/{}.rels", &part[..i], &part[i + 1..]),
        None => format!("_rels/{part}.rels"),
    }
}

/// Resolves an internal relationship target against the part that holds it. The result is a
/// normalised part name. Escapes above the package root, external URIs and absolute Windows
/// paths are errors.
pub fn resolve(base_part: &str, target: &str) -> Result<String, ReadError> {
    if target.contains(':') || target.contains('\\') {
        return Err(ReadError::new(
            "external_target",
            "a relationship target is not a package part",
        ));
    }
    let decoded = percent_decode(target);
    let joined = if let Some(absolute) = decoded.strip_prefix('/') {
        absolute.to_owned()
    } else {
        match base_part.rfind('/') {
            Some(i) => format!("{}/{}", &base_part[..i], decoded),
            None => decoded,
        }
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(ReadError::new(
                        "path_escape",
                        "a relationship target leaves the package",
                    ));
                }
            }
            other => segments.push(other),
        }
    }
    let name = segments.join("/");
    normalise_name(&name)
}

/// Checks a part name: non-empty, relative, no backslashes or NULs, bounded length.
pub fn normalise_name(name: &str) -> Result<String, ReadError> {
    if name.is_empty()
        || name.len() > 512
        || name.starts_with('/')
        || name.contains(['\\', '\0'])
        || name.split('/').any(|s| s == ".." || s.is_empty())
    {
        return Err(ReadError::new(
            "bad_part_name",
            "a package part name is not a normal relative path",
        ));
    }
    Ok(name.to_owned())
}

/// Decodes `%XX` escapes. Invalid escapes are kept as written.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// Parses an XML part with DTDs and entity declarations refused, and bounded node count.
pub fn parse_xml(text: &str) -> Result<roxmltree::Document<'_>, ReadError> {
    if text.contains("<!DOCTYPE") || text.contains("<!ENTITY") {
        return Err(ReadError::new(
            "external_entities",
            "XML with a DTD or entity declarations is refused",
        ));
    }
    roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: XML_NODE_LIMIT,
        },
    )
    .map_err(|e| ReadError::new("bad_xml", format!("malformed XML: {e}")))
}

/// The direct element children of `node` whose local name is `name`.
pub fn kids<'a, 'i>(node: roxmltree::Node<'a, 'i>, name: &str) -> Vec<roxmltree::Node<'a, 'i>> {
    node.children()
        .filter(|c| c.is_element() && c.tag_name().name() == name)
        .collect()
}

/// The first direct element child named `name`.
pub fn kid<'a, 'i>(node: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

/// An attribute by local name, ignoring its namespace prefix.
pub fn attr<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name)
        .map(|a| a.value())
}

/// The concatenated text of a node and its descendants, in document order.
pub fn text_of(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect()
}

/// Whether `depth` is still inside the nesting limit.
pub fn within_depth(depth: usize) -> Result<(), ReadError> {
    if depth > MAX_DEPTH {
        Err(ReadError::new(
            "too_deep",
            "the document nests deeper than 128 levels",
        ))
    } else {
        Ok(())
    }
}
