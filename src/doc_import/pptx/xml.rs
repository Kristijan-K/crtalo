//! XML helpers over roxmltree with the PPTX parser budgets applied up front.
//!
//! DTDs are rejected (`allow_dtd: false`), so external entities are never expanded.
//! Node count is capped at parse time. Depth is checked on demand by callers that walk
//! untrusted trees.

use roxmltree::{Document, Node, ParsingOptions};

use super::error::PptxError;

/// Maximum element nesting accepted for shape trees (spec §4.2: depth 128).
pub const MAX_DEPTH: usize = 128;
/// Node budget per XML part (spec §4.2: ≤1M nodes per unit). Applied at parse time.
pub const MAX_XML_NODES: u32 = 1_000_000;

pub const NS_A: &str = "a";
pub const NS_P: &str = "p";
pub const NS_R: &str = "r";
pub const NS_C: &str = "c";

/// Parses one XML part with the reader's budgets.
pub fn parse(text: &str) -> Result<Document<'_>, PptxError> {
    let opts = ParsingOptions { allow_dtd: false, nodes_limit: MAX_XML_NODES };
    Document::parse_with_options(text, opts).map_err(|e| {
        let code = if matches!(e, roxmltree::Error::NodesLimitReached) {
            "budget_exceeded"
        } else {
            "malformed_xml"
        };
        PptxError::new(code, e.to_string())
    })
}

/// Maps a transitional or strict OOXML namespace URI to the canonical prefix
/// (`a`, `p`, `r`, `c`), or `None` for anything else.
pub fn canonical_ns(uri: &str) -> Option<&'static str> {
    Some(match uri {
        "http://schemas.openxmlformats.org/drawingml/2006/main"
        | "http://purl.oclc.org/ooxml/drawingml/main" => NS_A,
        "http://schemas.openxmlformats.org/presentationml/2006/main"
        | "http://purl.oclc.org/ooxml/presentationml/main" => NS_P,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
        | "http://purl.oclc.org/ooxml/officeDocument/relationships" => NS_R,
        "http://schemas.openxmlformats.org/drawingml/2006/chart"
        | "http://purl.oclc.org/ooxml/drawingml/chart" => NS_C,
        _ => return None,
    })
}

/// True when `node` is an element with the given canonical namespace and local name.
pub fn is(node: Node<'_, '_>, ns: &str, local: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == local
        && node.tag_name().namespace().and_then(canonical_ns) == Some(ns)
}

/// Child elements of `node` with the given canonical namespace and local name.
pub fn children<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &'static str,
    local: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(move |n| is(*n, ns, local))
}

/// First child element with the given name, if any.
pub fn child<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &'static str,
    local: &'static str,
) -> Option<Node<'a, 'input>> {
    children(node, ns, local).next()
}

/// Attribute by unqualified local name. Relationship IDs (`r:id`, `r:embed`) are
/// read through `attr_ns` so both transitional and strict namespaces work.
pub fn attr<'a>(node: Node<'a, '_>, local: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == local && a.namespace().and_then(canonical_ns).is_some())
        .or_else(|| node.attributes().find(|a| a.name() == local && a.namespace().is_none()))
        .map(|a| a.value())
}

/// Relationship attribute such as `r:id` or `r:embed`.
pub fn rel_attr<'a>(node: Node<'a, '_>, local: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == local && a.namespace().and_then(canonical_ns) == Some(NS_R))
        .map(|a| a.value())
}

/// Parses an `i64`-compatible attribute. Malformed numbers are reported, not defaulted.
pub fn int_attr(node: Node<'_, '_>, local: &str) -> Result<Option<i64>, PptxError> {
    match attr(node, local) {
        None => Ok(None),
        Some(v) => v
            .trim()
            .parse::<i64>()
            .map(Some)
            .map_err(|_| PptxError::new("malformed_attribute", format!("{local}={v}"))),
    }
}

/// Element depth of `node` below the document root.
pub fn depth(node: Node<'_, '_>) -> usize {
    node.ancestors().filter(roxmltree::Node::is_element).count()
}

/// Rejects trees nested beyond `MAX_DEPTH`.
pub fn check_depth(node: Node<'_, '_>) -> Result<(), PptxError> {
    if depth(node) > MAX_DEPTH {
        return Err(PptxError::new("budget_exceeded", "XML depth"));
    }
    Ok(())
}
