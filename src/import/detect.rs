//! Ranked, bounded recognition of clipboard content.
use super::{Candidate, Format, language, mermaid, sample, unfence};

pub fn detect(text: &str, html: Option<&str>) -> Vec<Candidate> {
    let text = sample(text, 128_000);
    let trimmed = text.trim();
    let html = html.map(|h| sample(h, 128_000));
    if trimmed.is_empty() && html.is_none_or(|h| h.trim().is_empty()) {
        return vec![];
    }
    let (fence, body) = unfence(trimmed);
    let s = body.trim();
    let lower = s.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut add = |format, detail: &str, confidence| {
        out.push(Candidate {
            format,
            detail: detail.into(),
            confidence,
        })
    };
    if let Some(h) = html
        && h.to_ascii_lowercase().contains("<table")
    {
        add(Format::Table, "HTML table", 0.99);
    }
    if lower.starts_with("<svg") || lower.starts_with("<?xml") && lower.contains("<svg") {
        add(Format::Svg, "SVG", 0.99);
    }
    if s.len() <= 128_000
        && (s.starts_with('{') || s.starts_with('['))
        && super::preflight::json(s).is_ok()
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(s)
    {
        if v.get("type")
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.starts_with("excalidraw"))
            || v.get("elements")
                .and_then(|v| v.as_array())
                .is_some_and(|a| a.iter().any(|e| e.get("type").is_some()))
            || v.as_array().is_some_and(|a| {
                !a.is_empty()
                    && a.iter().all(|e| {
                        e.get("type").is_some()
                            && e.get("id").is_some()
                            && e.get("x").is_some()
                            && e.get("y").is_some()
                    })
            })
        {
            add(Format::Excalidraw, "Excalidraw", 1.0);
        } else if v
            .get("elements")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.iter().all(|e| e.get("kind").is_some()))
            || v.as_array()
                .is_some_and(|a| !a.is_empty() && a.iter().all(|e| e.get("kind").is_some()))
        {
            add(Format::OpenDraw, "OpenDraw", 1.0);
        }
        if v.get("openapi").is_some() || v.get("swagger").is_some() {
            add(Format::OpenApi, "OpenAPI / Swagger", 1.0);
        }
    }
    if lower
        .lines()
        .any(|l| l.trim_start().starts_with("openapi:") || l.trim_start().starts_with("swagger:"))
        && lower.contains("paths:")
    {
        add(Format::OpenApi, "OpenAPI / Swagger", 0.99);
    }
    if lower
        .lines()
        .any(|l| l.trim_start().starts_with("services:"))
        && (lower.contains("image:") || lower.contains("build:") || lower.contains("depends_on:"))
    {
        add(Format::Compose, "Docker Compose", 0.98);
    }
    if let Some(kind) = mermaid::looks_like(s) {
        add(Format::Mermaid, kind.name(), 0.99);
    } else if fence.is_some_and(|f| f.eq_ignore_ascii_case("mermaid")) {
        add(Format::Mermaid, "Mermaid", 0.97);
    }
    let words: Vec<_> = lower.split_whitespace().collect();
    let create = words.windows(2).any(|w| w == ["create", "table"])
        || words
            .windows(3)
            .any(|w| w == ["create", "temporary", "table"]);
    let alter = words.windows(2).any(|w| w == ["alter", "table"]);
    if create && s.contains('(') || alter && lower.contains("foreign key") {
        add(Format::Sql, "SQL schema", 0.98);
    }
    let lines: Vec<&str> = s
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(30)
        .collect();
    if lower.contains("<table") && lower.contains("<tr") {
        add(Format::Table, "HTML table", 0.97);
    }
    if lines.len() >= 2 {
        let md = lines[1].trim().trim_matches('|').split('|').all(|cell| {
            let t = cell.trim().trim_matches(':');
            t.len() >= 3 && t.bytes().all(|b| b == b'-')
        }) && lines[0].contains('|');
        if md {
            add(Format::Table, "Markdown table", 0.98);
        }
        for (delim, name) in [('\t', "TSV"), (',', "CSV")] {
            let counts: Vec<usize> = lines
                .iter()
                .take(8)
                .map(|l| l.matches(delim).count())
                .collect();
            if counts.len() >= 2 && counts[0] > 0 && counts.iter().all(|n| *n == counts[0]) {
                add(Format::Table, name, 0.88);
                break;
            }
        }
    }
    if s.len() < 4_096
        && !s.contains(char::is_whitespace)
        && (s.starts_with("https://") || s.starts_with("http://"))
        && reqwest::Url::parse(s).is_ok_and(|url| url.host_str().is_some())
    {
        add(Format::Url, "URL", 0.99);
    }
    if let Some(lang) = language::guess(trimmed) {
        add(
            Format::Code,
            lang,
            if fence.is_some() { 0.94 } else { 0.82 },
        );
    } else if fence.is_some_and(|f| !f.is_empty() && !f.eq_ignore_ascii_case("mermaid")) {
        add(Format::Code, "Code", 0.76);
    }
    let ascii = lines.len() >= 2
        && (s.contains("+--") || s.contains("┌─") || s.contains("|-->") || s.contains("──>"));
    let architecture = [
        "architecture",
        "microservices",
        "data flow",
        "network diagram",
    ]
    .iter()
    .any(|w| lower.contains(w))
        && s.len() > 35;
    if ascii || architecture {
        add(
            Format::Prose,
            if ascii {
                "ASCII diagram"
            } else {
                "Architecture description"
            },
            0.65,
        );
    }
    add(Format::Text, "Plain text", 0.2);
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut seen = std::collections::HashSet::new();
    out.retain(|candidate| seen.insert(candidate.format));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranks_specific_formats_and_leaves_sentences_alone() {
        let cases = [
            ("flowchart LR\nA-->B", Format::Mermaid),
            ("```mermaid\ngraph TD\nA-->B\n```", Format::Mermaid),
            ("CREATE TABLE t (id int);", Format::Sql),
            ("CREATE\nTABLE t (id int);", Format::Sql),
            ("Please create table for our team.", Format::Text),
            ("http://localhost:3000/api", Format::Url),
            (
                r#"[{"type":"rectangle","id":"a","x":0,"y":0}]"#,
                Format::Excalidraw,
            ),
            ("services:\n  web:\n    image: nginx", Format::Compose),
            ("openapi: 3.0.0\npaths: {}", Format::OpenApi),
            ("a,b\n1,2", Format::Table),
            (
                "<svg xmlns='http://www.w3.org/2000/svg'></svg>",
                Format::Svg,
            ),
            ("https://example.com/a", Format::Url),
            ("fn main() { println!(\"ok\"); }", Format::Code),
            ("The graph shows how our team works.", Format::Text),
        ];
        for (input, expected) in cases {
            assert_eq!(detect(input, None)[0].format, expected, "{input}");
        }
    }
}
