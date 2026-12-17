//! Bounded XML decoding and parsing for OPC parts (§4.2). DTDs and external entities are refused,
//! node and element-depth ceilings are enforced before the tree is handed to an adapter, and every
//! refusal names whether the bytes are malformed or over budget.

use super::super::budget::Limits;
use super::super::types::{CancelFlag, Fault};
use std::borrow::Cow;

/// Decodes a package XML part to text. UTF-8 (with or without a BOM) is borrowed; UTF-16 with a
/// BOM is decoded strictly. Other encodings and invalid bytes are malformed, never lossily decoded.
pub fn decode_xml<'a>(bytes: &'a [u8], part: &str, limits: &Limits) -> Result<Cow<'a, str>, Fault> {
    if bytes.len() as u64 > limits.xml_part {
        return Err(Fault::Budget(format!(
            "XML part {part} is larger than the limit of {} bytes",
            limits.xml_part
        )));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest)
            .map(Cow::Borrowed)
            .map_err(|_| Fault::Malformed(format!("{part} is not valid UTF-8")));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let little = bytes.starts_with(&[0xFF, 0xFE]);
        let body = &bytes[2..];
        if !body.len().is_multiple_of(2) {
            return Err(Fault::Malformed(format!(
                "{part} has an odd UTF-16 byte length"
            )));
        }
        let units = body.chunks_exact(2).map(|pair| {
            if little {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        });
        let text = char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|_| Fault::Malformed(format!("{part} is not valid UTF-16")))?;
        return Ok(Cow::Owned(text));
    }
    std::str::from_utf8(bytes)
        .map(Cow::Borrowed)
        .map_err(|_| Fault::Malformed(format!("{part} is not valid UTF-8")))
}

/// Parses XML text with DTDs refused, a node ceiling, and an iterative element-depth check. The
/// document borrows `text`; callers keep the decoded text alive while inspecting nodes.
pub fn parse_xml<'a>(
    text: &'a str,
    part: &str,
    limits: &Limits,
    cancel: &CancelFlag,
) -> Result<roxmltree::Document<'a>, Fault> {
    if cancel.is_set() {
        return Err(Fault::Cancelled);
    }
    let nodes_limit = limits.unit_nodes.min(u64::from(u32::MAX)) as u32;
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit,
    };
    let doc =
        roxmltree::Document::parse_with_options(text, options).map_err(|error| match error {
            roxmltree::Error::DtdDetected => {
                Fault::Malformed(format!("{part} contains a DTD, which is refused"))
            }
            roxmltree::Error::NodesLimitReached => Fault::Budget(format!(
                "{part} exceeds the XML node limit of {nodes_limit}"
            )),
            other => Fault::Malformed(format!("{part} is not well-formed XML: {other}")),
        })?;
    // roxmltree's parser already bounds nesting for stack safety, but the design's configured
    // ceiling is lower than its default; walk iteratively so no hostile depth recurses here.
    let mut stack = vec![(doc.root(), 0u64)];
    let mut seen = 0u64;
    while let Some((node, depth)) = stack.pop() {
        if cancel.is_set() {
            return Err(Fault::Cancelled);
        }
        seen += 1;
        if seen > limits.unit_nodes {
            return Err(Fault::Budget(format!(
                "{part} exceeds the XML node limit of {}",
                limits.unit_nodes
            )));
        }
        if node.is_element() && depth > limits.xml_depth {
            return Err(Fault::Budget(format!(
                "{part} nests deeper than the limit of {} elements",
                limits.xml_depth
            )));
        }
        let next = if node.is_element() { depth + 1 } else { depth };
        for child in node.children().rev() {
            stack.push((child, if node.is_element() { next } else { depth }));
        }
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_import::budget::Limits;

    #[test]
    fn utf8_and_utf16_decode_and_bad_bytes_are_malformed() {
        let limits = Limits::default();
        assert_eq!(decode_xml(b"<a/>", "a.xml", &limits).unwrap(), "<a/>");
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("<a/>".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode_xml(&utf16, "a.xml", &limits).unwrap(), "<a/>");
        assert!(matches!(
            decode_xml(b"<a>\xff</a>", "a.xml", &limits),
            Err(Fault::Malformed(_))
        ));
    }

    #[test]
    fn dtds_are_refused() {
        let limits = Limits::default();
        let cancel = CancelFlag::new();
        let err = parse_xml(
            "<!DOCTYPE x [<!ENTITY e SYSTEM 'file:///etc/passwd'>]><x>&e;</x>",
            "x.xml",
            &limits,
            &cancel,
        )
        .unwrap_err();
        assert!(
            matches!(err, Fault::Malformed(ref text) if text.contains("DTD")),
            "{err}"
        );
    }

    #[test]
    fn depth_and_cancellation_are_bounded() {
        let limits = Limits {
            xml_depth: 2,
            ..Limits::default()
        };
        let cancel = CancelFlag::new();
        let deep = "<a><b><c><d/></c></b></a>";
        assert!(matches!(
            parse_xml(deep, "deep.xml", &limits, &cancel),
            Err(Fault::Budget(_))
        ));
        cancel.cancel();
        assert!(matches!(
            parse_xml("<a/>", "a.xml", &Limits::default(), &cancel),
            Err(Fault::Cancelled)
        ));
    }

    #[test]
    fn an_oversize_part_is_refused_before_parsing() {
        let limits = Limits {
            xml_part: 4,
            ..Limits::default()
        };
        assert!(matches!(
            decode_xml(b"<long/>", "long.xml", &limits),
            Err(Fault::Budget(_))
        ));
    }
}
