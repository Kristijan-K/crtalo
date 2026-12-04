//! Iterative, allocation-bounded guards before recursive parsers and expensive graph layout.
//! These limits also bound recursive destruction of parsed JSON/YAML values.
const MAX_DEPTH: usize = 48;
const MAX_LAYOUT_NODES: usize = 120;
const MAX_LAYOUT_EDGES: usize = 200;
const MAX_LAYOUT_WORK: usize = 10_000;

/// JSON strings may contain arbitrary brackets, escapes, and UTF-8. Only structural bytes count.
pub fn json(s: &str) -> Result<(), String> {
    let mut depth = 0usize;
    let (mut quote, mut escape) = (false, false);
    for b in s.bytes() {
        if quote {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                quote = false;
            }
        } else {
            match b {
                b'"' => quote = true,
                b'[' | b'{' => {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err("JSON nesting exceeds 48 levels".into());
                    }
                }
                b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    Ok(())
}

fn find(bytes: &[u8], start: usize, end: &[u8]) -> Option<usize> {
    bytes
        .get(start..)?
        .windows(end.len())
        .position(|v| v == end)
        .map(|p| p + start)
}

/// Inspect markup without parsing entities, recursing, or allocating a tree.
pub fn xml(s: &str) -> Result<(), String> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"<!--") {
            i = find(b, i + 4, b"-->").ok_or("Unclosed XML comment")? + 3;
            continue;
        }
        if b[i..].starts_with(b"<![CDATA[") {
            i = find(b, i + 9, b"]]>").ok_or("Unclosed XML CDATA")? + 3;
            continue;
        }
        if b[i..].starts_with(b"<!") {
            return Err("XML declarations and entity definitions are not allowed".into());
        }
        if b[i..].starts_with(b"<?") {
            i = find(b, i + 2, b"?>").ok_or("Unclosed XML processing instruction")? + 2;
            continue;
        }
        let closing = b.get(i + 1) == Some(&b'/');
        let mut j = i + 1;
        let mut quote = 0;
        while j < b.len() {
            let c = b[j];
            if quote != 0 {
                if c == quote {
                    quote = 0;
                }
            } else if c == b'\'' || c == b'"' {
                quote = c;
            } else if c == b'>' {
                break;
            }
            j += 1;
        }
        if j == b.len() {
            return Err("Unclosed XML tag".into());
        }
        let mut last = j;
        while last > i && b[last - 1].is_ascii_whitespace() {
            last -= 1;
        }
        let self_closing = last > i && b[last - 1] == b'/';
        if closing {
            depth = depth.saturating_sub(1);
        } else if !self_closing {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err("XML nesting exceeds 48 levels".into());
            }
        }
        i = j + 1;
    }
    Ok(())
}

/// Reject aliases rather than risk unbounded expansion. Indentation, flow and inline sequences
/// are all counted before serde_yaml creates any recursively owned value.
pub fn yaml(s: &str) -> Result<(), String> {
    let mut indents = vec![0usize];
    let mut flow = 0usize;
    let mut quote = 0u8;
    let mut escape = false;
    let mut block_indent: Option<usize> = None;
    for line in s.lines() {
        let bytes = line.as_bytes();
        let indent = bytes.iter().take_while(|&&b| b == b' ').count();
        let rest = &bytes[indent..];
        if rest.is_empty() || rest[0] == b'#' {
            continue;
        }
        if let Some(base) = block_indent {
            if indent > base {
                continue;
            }
            block_indent = None;
        }
        if quote == 0 {
            while indents.last().is_some_and(|&n| n > indent) {
                indents.pop();
            }
            if indents.last().is_none_or(|&n| n < indent) {
                indents.push(indent);
            }
            let mut cursor = 0;
            let mut sequence = 0;
            while rest.get(cursor) == Some(&b'-')
                && rest.get(cursor + 1).is_some_and(u8::is_ascii_whitespace)
            {
                sequence += 1;
                cursor += 2;
                while rest.get(cursor) == Some(&b' ') {
                    cursor += 1;
                }
                if sequence + indents.len() + flow > MAX_DEPTH {
                    return Err("YAML nesting exceeds 48 levels".into());
                }
            }
            if indents.len() + sequence + flow > MAX_DEPTH {
                return Err("YAML nesting exceeds 48 levels".into());
            }
        }
        let mut i = 0;
        while i < bytes.len() {
            let c = bytes[i];
            if quote == b'"' {
                if escape {
                    escape = false;
                } else if c == b'\\' {
                    escape = true;
                } else if c == b'"' {
                    quote = 0;
                }
            } else if quote == b'\'' {
                if c == b'\'' && bytes.get(i + 1) == Some(&b'\'') {
                    i += 1;
                } else if c == b'\'' {
                    quote = 0;
                }
            } else {
                match c {
                    b'#' if i == 0 || bytes[i - 1].is_ascii_whitespace() => break,
                    b'"' | b'\'' => {
                        // Quotes inside an unquoted scalar (e.g. "let's") are not delimiters.
                        // A quoted scalar can start at a line or after a YAML separator.
                        let previous = bytes[..i]
                            .iter()
                            .rev()
                            .copied()
                            .find(|c| !c.is_ascii_whitespace());
                        if previous.is_none_or(|p| b":[{,-?".contains(&p)) {
                            quote = c;
                        }
                    }
                    b'[' | b'{' => {
                        flow += 1;
                        if flow + indents.len() > MAX_DEPTH {
                            return Err("YAML nesting exceeds 48 levels".into());
                        }
                    }
                    b']' | b'}' => flow = flow.saturating_sub(1),
                    b'&' | b'*'
                        if (i == 0
                            || bytes[i - 1].is_ascii_whitespace()
                            || b"[{,:?-".contains(&bytes[i - 1]))
                            && bytes
                                .get(i + 1)
                                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') =>
                    {
                        return Err("YAML anchors and aliases are not supported; expand them before importing".into());
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        if quote == 0 && flow == 0 {
            let plain = line.split('#').next().unwrap_or("").trim_end();
            if plain.ends_with(": |")
                || plain.ends_with(": >")
                || plain.ends_with(": |-")
                || plain.ends_with(": >-")
                || plain.ends_with(": |+")
                || plain.ends_with(": >+")
            {
                block_indent = Some(indent);
            }
        }
    }
    Ok(())
}

/// Keep high-depth SQL and excessive schema counts away from tokenization and layout.
pub fn sql(s: &str) -> Result<(), String> {
    let mut depth = 0usize;
    let mut quote = 0u8;
    let mut line_comment = false;
    let mut block_comment = false;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied();
        if line_comment {
            if c == b'\n' {
                line_comment = false;
            }
        } else if block_comment {
            if c == b'*' && next == Some(b'/') {
                block_comment = false;
                i += 1;
            }
        } else if quote != 0 {
            if c == quote {
                if next == Some(quote) {
                    i += 1;
                } else {
                    quote = 0;
                }
            }
        } else if c == b'-' && next == Some(b'-') {
            line_comment = true;
            i += 1;
        } else if c == b'/' && next == Some(b'*') {
            block_comment = true;
            i += 1;
        } else if c == b'\'' || c == b'"' || c == b'`' {
            quote = c;
        } else if c == b'(' {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err("SQL nesting exceeds 48 levels".into());
            }
        } else if c == b')' {
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    if s.to_ascii_lowercase()
        .matches("create table")
        .take(MAX_LAYOUT_NODES + 1)
        .count()
        > MAX_LAYOUT_NODES
    {
        return Err("SQL schema has too many tables to lay out safely".into());
    }
    Ok(())
}

/// Guard parser and layout costs even when all shapes are on one line.
pub fn mermaid(s: &str) -> Result<(), String> {
    let mut depth = 0usize;
    let mut lines = 0usize;
    let mut links = 0usize;
    for line in s.lines() {
        lines += 1;
        if lines > 1_000 {
            return Err("Mermaid diagram has too many statements".into());
        }
        let t = line.trim();
        if t.starts_with("subgraph ") || t == "subgraph" {
            depth += 1;
            if depth > super::graph::MAX_DEPTH {
                return Err("Mermaid subgraph nesting exceeds 24 levels".into());
            }
        } else if t == "end" {
            depth = depth.saturating_sub(1);
        }
        links += line.matches("--").take(MAX_LAYOUT_EDGES + 1).count()
            + line.matches("==").take(MAX_LAYOUT_EDGES + 1).count()
            + line.matches("-.").take(MAX_LAYOUT_EDGES + 1).count();
        if links > MAX_LAYOUT_EDGES {
            return Err("Mermaid diagram has too many connections to lay out safely".into());
        }
    }
    Ok(())
}
pub fn graph(nodes: usize, edges: usize) -> Result<(), String> {
    if nodes > MAX_LAYOUT_NODES
        || edges > MAX_LAYOUT_EDGES
        || nodes.saturating_mul(edges) > MAX_LAYOUT_WORK
    {
        return Err("Diagram is too large or dense to lay out safely".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_structures_and_quoted_non_structures() {
        assert!(json(&"[".repeat(49)).is_err());
        assert!(json(r#"{"text":"[[[[[\"]]]"}"#).is_ok());
        assert!(
            xml(&format!(
                "<svg>{}{}</svg>",
                "<g>".repeat(49),
                "</g>".repeat(49)
            ))
            .is_err()
        );
        assert!(xml("<svg><!-- <g><g> --><path d='M1>2'/></svg>").is_ok());
        assert!(xml("<!DOCTYPE svg [<!ENTITY x 'boom'>]><svg/>").is_err());
        assert!(yaml(&"[".repeat(200_000)).is_err());
        assert!(yaml(&"- ".repeat(1_000)).is_err());
        assert!(yaml("a: &a [1]\nb: *a").is_err());
        assert!(yaml("note: Let's review this\na: &a [1]\nb: *a").is_err());
        assert!(yaml("a: \"*not_an_alias\"\nb: '[[[['").is_ok());
        assert!(sql(&format!("CREATE TABLE t {}", "(".repeat(1_000))).is_err());
    }
}
