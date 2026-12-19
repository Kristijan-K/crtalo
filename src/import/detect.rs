//! Ranked, bounded recognition of clipboard content.
use super::{Candidate, Format, language, mermaid, sample, unfence};
use crate::scene::DiagramLang;
use std::collections::HashSet;

/// Fields of a delimited line, splitting on `delim` only outside double quotes. The quoting is
/// approximate (no escape handling) because this is a detection heuristic, not the real parser.
fn cells_outside_quotes(line: &str, delim: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in line.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == delim && !quoted {
            out.push(line[start..i].trim());
            start = i + c.len_utf8();
        }
    }
    out.push(line[start..].trim());
    out
}

/// Cells that read as table data rather than as a sentence that happens to contain the
/// delimiter: short, and with no sentence-ending punctuation inside a cell.
fn looks_tabular(cells: &[&str]) -> bool {
    cells.iter().all(|c| {
        c.split_whitespace().count() <= 6
            && c.len() <= 80
            && !c.contains(". ")
            && !c.contains("? ")
            && !c.contains("! ")
    })
}

/// A first row that reads as column labels: at least one column has no digit in its first-row
/// cell while most of that column's data cells do have one (`name,age` above `Ana,30`).
fn header_like_first_row(rows: &[Vec<&str>]) -> bool {
    let Some(head) = rows.first() else {
        return false;
    };
    let has_digit = |s: &str| s.chars().any(|c| c.is_ascii_digit());
    let data = &rows[1..];
    if data.is_empty() {
        return false;
    }
    (0..head.len()).any(|c| {
        !has_digit(head[c])
            && data
                .iter()
                .filter(|r| r.get(c).is_some_and(|v| has_digit(v)))
                .count()
                * 2
                >= data.len()
    })
}

/// A two-column, two-or-three-line list (an address, a tiny schedule) is at best a weak Table
/// guess: real tabular data has either more columns, more rows, or a header row that visibly
/// differs in shape from the data below it.
fn table_evidence(rows: &[Vec<&str>]) -> bool {
    let cols = rows.first().map_or(0, Vec::len);
    (cols >= 3 && rows.len() >= 3) || cols >= 4 || rows.len() >= 4 || header_like_first_row(rows)
}

const SYSTEM_NOUNS: &[&str] = &[
    "api",
    "apis",
    "service",
    "services",
    "server",
    "servers",
    "database",
    "databases",
    "db",
    "postgres",
    "postgresql",
    "mysql",
    "mongo",
    "mongodb",
    "redis",
    "kafka",
    "rabbitmq",
    "sqs",
    "sns",
    "queue",
    "queues",
    "worker",
    "workers",
    "frontend",
    "backend",
    "client",
    "clients",
    "gateway",
    "cache",
    "microservice",
    "microservices",
    "lambda",
    "cluster",
    "container",
    "containers",
    "pipeline",
    "pipelines",
    "endpoint",
    "endpoints",
    "webhook",
    "webhooks",
    "topic",
    "topics",
    "bus",
    "broker",
    "storage",
    "bucket",
    "s3",
    "cdn",
    "proxy",
    "nginx",
    "grpc",
    "graphql",
    "oauth",
    "consumer",
    "consumers",
    "producer",
    "producers",
    "event",
    "events",
    "stream",
    "streams",
    "job",
    "jobs",
    "cron",
    "scheduler",
];
const RELATION_VERBS: &[&str] = &[
    "calls",
    "called",
    "writes",
    "wrote",
    "writing",
    "reads",
    "read",
    "reading",
    "publishes",
    "published",
    "publishing",
    "consumes",
    "consumed",
    "consuming",
    "sends",
    "sent",
    "sending",
    "receives",
    "received",
    "queries",
    "queried",
    "stores",
    "stored",
    "connects",
    "connected",
    "talks",
    "talked",
    "depends",
    "depended",
    "subscribes",
    "subscribed",
    "triggers",
    "triggered",
    "deploys",
    "deployed",
    "hosts",
    "hosted",
    "serves",
    "served",
    "routes",
    "routed",
    "forwards",
    "forwarded",
    "proxies",
    "proxied",
    "streams",
    "streamed",
    "notifies",
    "notified",
    "polls",
    "polled",
    "fetches",
    "fetched",
    "invokes",
    "invoked",
    "processes",
    "processed",
    "exposes",
    "exposed",
    "requests",
    "requested",
];

/// Function words common enough in ordinary English and Croatian sentences that a weak code
/// or structure guess should not win against them; almost never appear in real code or config.
const STOPWORDS: &[&str] = &[
    "a", "an", "the", "is", "are", "was", "were", "be", "been", "am", "i", "you", "he", "she",
    "it", "we", "they", "me", "him", "her", "us", "them", "my", "your", "his", "its", "our",
    "their", "this", "that", "these", "those", "to", "of", "in", "on", "at", "for", "with", "from",
    "by", "about", "into", "over", "after", "before", "if", "then", "else", "when", "where", "how",
    "what", "who", "whom", "why", "which", "and", "or", "but", "so", "because", "as", "than",
    "not", "no", "yes", "please", "thanks", "thank", "hi", "hello", "hey", "let", "let's", "want",
    "know", "will", "would", "can", "could", "should", "may", "might", "must", "do", "does", "did",
    "have", "has", "had", "meet", "any", "some", "all", "just", "very", "more", "most", "also",
    "there", "here", "works", "side", "day", "ja", "ti", "on", "ona", "mi", "vi", "oni", "one",
    "je", "su", "sam", "si", "smo", "ste", "biti", "da", "ne", "li", "ali", "ili", "pa", "jer",
    "kao", "sto", "što", "koji", "koja", "koje", "ovaj", "ova", "ovo", "taj", "ta", "to", "ovu",
    "u", "za", "od", "sa", "se", "bi", "ce", "će", "molim", "hvala", "pozdrav", "bok", "mozes",
    "možeš", "moze", "može", "mozemo", "možemo", "treba", "trebamo", "hocemo", "hoćemo", "kad",
    "gdje", "zasto", "zašto", "kako",
];

/// The fraction of whitespace-separated tokens that are common function words: high for an
/// ordinary sentence, near zero for real code, config or data (identifiers, numbers, symbols).
/// Whether a text reads as Markdown first: several Markdown signals, not Mermaid, and not a single
/// fenced block or a Markdown table alone (those stay code and a table).
pub fn markdown_first(text: &str) -> bool {
    let t = text.trim();
    let (fence, body) = super::unfence(t);
    let whole_fence = fence.is_some() && (t.starts_with("```") || t.starts_with("~~~"));
    let mermaid_fence = fence.is_some_and(|f| f.eq_ignore_ascii_case("mermaid"));
    reads_as_markdown(t)
        && !whole_fence
        && !mermaid_fence
        && mermaid::looks_like(body.trim()).is_none()
        && !table_only(t)
}

/// Whether the paste chooser offers Markdown for a text: when it reads as Markdown, or is a table.
pub fn markdown_offered(text: &str) -> bool {
    let t = text.trim();
    let body = super::unfence(t).1;
    (reads_as_markdown(t) && mermaid::looks_like(body.trim()).is_none()) || table_only(t)
}

/// Whether a text has at least two different Markdown signals.
fn reads_as_markdown(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    let signals = [
        lines.iter().any(|l| is_heading(l)),
        lines.iter().any(|l| is_bullet(l)),
        lines.iter().any(|l| is_numbered(l)),
        lines.iter().any(|l| l.trim_start().starts_with("```")),
        has_bold(text),
        has_link(text),
    ];
    signals.iter().filter(|s| **s).count() >= 2
}

/// A Markdown table and nothing else: every non-blank line is a row, and one is the separator.
fn table_only(text: &str) -> bool {
    let rows: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    rows.len() >= 2
        && rows.iter().all(|l| l.contains('|'))
        && rows.iter().any(|l| is_table_separator(l))
}

fn is_table_separator(line: &str) -> bool {
    let t = line.trim().trim_matches('|');
    let cells: Vec<&str> = t.split('|').collect();
    cells.iter().all(|cell| {
        let c = cell.trim().trim_matches(':');
        !c.is_empty() && c.bytes().all(|b| b == b'-')
    })
}

/// An ATX heading: one to six `#`, a space, then text.
fn is_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&hashes)
        && line
            .get(hashes..)
            .and_then(|rest| rest.strip_prefix(' '))
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| !c.is_whitespace())
}

/// A bulleted item: `-`, `*` or `+`, a space, then text.
fn is_bullet(line: &str) -> bool {
    let mut chars = line.trim_start().chars();
    matches!(chars.next(), Some('-' | '*' | '+'))
        && chars.next() == Some(' ')
        && chars.next().is_some_and(|c| !c.is_whitespace())
}

/// A numbered item: digits, a full stop, a space, then text.
fn is_numbered(line: &str) -> bool {
    let t = line.trim_start();
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0
        && t.get(digits..)
            .and_then(|rest| rest.strip_prefix(". "))
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| !c.is_whitespace())
}

/// Bold text: a `**` pair with words between.
fn has_bold(text: &str) -> bool {
    let parts: Vec<&str> = text.split("**").collect();
    parts.len() >= 3
        && parts
            .iter()
            .enumerate()
            .any(|(i, part)| i % 2 == 1 && i + 1 < parts.len() && !part.trim().is_empty())
}

/// A link: `[text](address)`, with text between the brackets and a closing parenthesis after.
fn has_link(text: &str) -> bool {
    text.match_indices("](").any(|(i, _)| {
        let label = text[..i].rsplit_once('[').map_or("", |(_, label)| label);
        !label.is_empty() && !label.contains(']') && text[i + 2..].contains(')')
    })
}

fn prose_signal(text: &str) -> f32 {
    let tokens: Vec<&str> = text.split_whitespace().take(300).collect();
    if tokens.len() < 4 {
        return 0.0;
    }
    let hits = tokens
        .iter()
        .filter(|t| {
            let core: String = t
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
                .to_ascii_lowercase();
            STOPWORDS.contains(&core.as_str())
        })
        .count();
    hits as f32 / tokens.len() as f32
}

/// Prose describing how system components relate, by vocabulary rather than a fixed phrase.
fn architecture_description(lower: &str) -> bool {
    let tokens: HashSet<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if tokens.len() < 8 {
        return false;
    }
    let nouns = SYSTEM_NOUNS.iter().filter(|n| tokens.contains(*n)).count();
    let verb = RELATION_VERBS.iter().any(|v| tokens.contains(v));
    nouns >= 2 && verb
}

const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;

pub(crate) fn is_json_object_array_table_value(v: &serde_json::Value) -> bool {
    let Some(arr) = v.as_array() else {
        return false;
    };
    if arr.len() < 2 {
        return false;
    }
    let mut keys = HashSet::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            return false;
        };
        for k in obj.keys() {
            keys.insert(k.as_str());
            if keys.len() > 500 {
                return false;
            }
        }
    }
    !keys.is_empty()
}

/// Whether `text` is a valid JSON array of >= 2 objects with 1..=500 distinct keys total.
pub fn is_json_object_array_table(text: &str) -> bool {
    let t = text.trim();
    if t.len() > MAX_JSON_BYTES || !t.starts_with('[') {
        return false;
    }
    if super::preflight::json(t).is_err() {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(t)
        .is_ok_and(|v| is_json_object_array_table_value(&v))
}

/// A D2 bare identifier, quoted or unquoted.
fn d2_identifier(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    if let Some(inner) = t.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        return !inner.trim().is_empty();
    }
    let mut chars = t.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// A D2 line without its comment, keeping `#` inside quoted strings.
fn d2_without_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

/// Whether one line is a D2 edge between bare identifiers: `a -> b`, `a <-> b`, `a <- b`,
/// chains, and a label after the final node.
fn d2_edge_line(line: &str) -> bool {
    let t = d2_without_comment(line).trim();
    if t.is_empty() {
        return false;
    }
    let bytes = t.as_bytes();
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quoted = false;
    while i < bytes.len() {
        if !t.is_char_boundary(i) {
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            quoted = !quoted;
            i += 1;
            continue;
        }
        if !quoted {
            if t[i..].starts_with("<->") {
                segments.push(&t[start..i]);
                i += 3;
                start = i;
                continue;
            }
            if t[i..].starts_with("->")
                && (i == 0 || bytes[i - 1] != b'-')
                && bytes.get(i + 2).is_none_or(|b| !matches!(*b, b'>' | b'-'))
            {
                segments.push(&t[start..i]);
                i += 2;
                start = i;
                continue;
            }
            if t[i..].starts_with("<-")
                && (i == 0 || bytes[i - 1] != b'<')
                && bytes.get(i + 2).is_none_or(|b| !matches!(*b, b'<' | b'-'))
            {
                segments.push(&t[start..i]);
                i += 2;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    if segments.is_empty() || quoted {
        return false;
    }
    segments.push(&t[start..]);
    if segments.len() < 2 {
        return false;
    }
    let last = segments.len() - 1;
    segments.iter().enumerate().all(|(index, segment)| {
        let mut text = segment.trim();
        if index == last {
            text = text.split([':', '{']).next().unwrap_or("").trim();
        }
        d2_identifier(text)
    })
}

/// Whether a line starts with a D2-only key (`shape:`, `direction:`, `style.`) or a dotted form
/// like `users.shape:` / `a.style.fill:`.
fn d2_key_line(line: &str) -> bool {
    let t = d2_without_comment(line).trim();
    if t.is_empty() {
        return false;
    }
    if [
        "shape:",
        "direction:",
        "style.",
        "style:",
        "classes:",
        "vars:",
        "layers:",
    ]
    .iter()
    .any(|key| t.starts_with(key))
    {
        return true;
    }
    let first = t.split_whitespace().next().unwrap_or("");
    [".shape:", ".style.", ".style:", ".direction:"]
        .iter()
        .any(|key| first.contains(key))
}

/// Whether text looks like D2: an edge between bare identifiers or D2-only keys.
pub(crate) fn looks_like_d2(text: &str) -> bool {
    let mut key = false;
    for line in text.lines().take(400) {
        if d2_edge_line(line) {
            return true;
        }
        if d2_key_line(line) {
            key = true;
        }
    }
    key
}

pub fn detect(text: &str, html: Option<&str>) -> Vec<Candidate> {
    let full_trimmed = text.trim();
    let html = html.map(|h| sample(h, 128_000));
    if full_trimmed.is_empty() && html.is_none_or(|h| h.trim().is_empty()) {
        return vec![];
    }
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
    if full_trimmed.len() <= crate::assets::MAX_SVG_BYTES
        && super::svg::extract_svg(full_trimmed).is_some()
    {
        add(Format::Svg, "SVG", 0.99);
    }
    if super::svg::decode_data_image_uri(full_trimmed).is_some() {
        add(Format::Picture, "Image data URI", 0.99);
    }
    let (_, full_body) = unfence(full_trimmed);
    let full_s = full_body.trim();
    if let Some(first_line) = full_s.lines().find(|l| !l.trim().is_empty()) {
        let mut words = first_line.split_whitespace();
        if words.next() == Some("chart")
            && words
                .next()
                .is_some_and(|w| crate::chart::Kind::parse(w).is_some())
            && crate::chart::parse(full_s).is_ok()
        {
            add(Format::Chart(None), "Chart", 0.99);
        }
    }
    if full_s.len() <= MAX_JSON_BYTES
        && (full_s.starts_with('{') || full_s.starts_with('['))
        && super::preflight::json(full_s).is_ok()
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(full_s)
    {
        if v.get("type")
            .and_then(|v| v.as_str())
            .is_some_and(|t| t == "excalidraw/clipboard" || t.starts_with("excalidraw"))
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
            add(Format::Crtalo, "Crtalo", 1.0);
        } else if is_json_object_array_table_value(&v) {
            add(Format::Table, "JSON table", 0.96);
        }
        if v.get("openapi").is_some() || v.get("swagger").is_some() {
            add(Format::OpenApi, "OpenAPI / Swagger", 1.0);
        }
    }

    let text = sample(text, 128_000);
    let trimmed = text.trim();
    let (fence, body) = unfence(trimmed);
    let s = body.trim();
    let lower = s.to_ascii_lowercase();
    // A timeline's source opens with its own word on the first line.
    if s.lines()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.trim().eq_ignore_ascii_case("timeline"))
    {
        add(Format::Timeline, "Timeline", 0.99);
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
    // A fence is "embedded" when the pasted text is more than just that one block: the detail
    // says so, and the surrounding prose is left for the Prose/Text candidates below.
    let embedded = fence.is_some() && !trimmed.starts_with("```") && !trimmed.starts_with("~~~");
    let note = |base: &str| -> String {
        if embedded {
            format!("{base} (extracted from a fenced block)")
        } else {
            base.to_owned()
        }
    };
    if let Some(kind) = mermaid::looks_like(s) {
        add(Format::Mermaid, &note(kind.name()), 0.99);
    } else if fence.is_some_and(|f| f.eq_ignore_ascii_case("mermaid")) {
        add(Format::Mermaid, &note("Mermaid"), 0.97);
    }
    if fence.is_some_and(|f| f.eq_ignore_ascii_case("d2")) {
        add(Format::DiagramBlock(DiagramLang::D2), &note("D2"), 0.97);
    } else if looks_like_d2(s) {
        add(
            Format::DiagramBlock(DiagramLang::D2),
            &note("D2 diagram"),
            0.90,
        );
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
        let md = lines.windows(2).any(|w| {
            w[0].contains('|')
                && w[1].trim().trim_matches('|').split('|').all(|cell| {
                    let t = cell.trim().trim_matches(':');
                    !t.is_empty() && t.bytes().all(|b| b == b'-')
                })
        });
        if md {
            add(Format::Table, "Markdown table", 0.98);
        }
        let sample: Vec<&&str> = lines.iter().take(8).collect();
        for (delim, name) in [('\t', "TSV"), (',', "CSV"), (';', "CSV"), ('|', "CSV")] {
            let rows: Vec<Vec<&str>> = sample
                .iter()
                .map(|l| cells_outside_quotes(l, delim))
                .collect();
            let counts: Vec<usize> = rows.iter().map(Vec::len).collect();
            if counts.len() >= 2
                && counts[0] > 1
                && counts.iter().all(|n| *n == counts[0])
                && rows.iter().all(|r| looks_tabular(r))
                && table_evidence(&rows)
            {
                add(Format::Table, name, 0.88);
                if super::chart::has_numeric_column(&rows) {
                    add(Format::Chart(None), "Chart", 0.86);
                }
                break;
            }
        }
    }
    /// Whether `web` is an `http(s)://` address with a host: the check this paste
    /// detection made with reqwest's `Url` parser, spelled out so the module also
    /// builds for the browser viewer (which links no HTTP client).
    fn has_http_host(web: &str) -> bool {
        let Some(rest) = web
            .strip_prefix("https://")
            .or_else(|| web.strip_prefix("http://"))
        else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        let (host, port) = match host.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host, None),
        };
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            && port.is_none_or(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
    }

    // A bare `www.` address is a web link too; it is opened as https.
    let web = if s.starts_with("www.") {
        format!("https://{s}")
    } else {
        s.to_owned()
    };
    if s.len() < 4_096
        && !s.contains(char::is_whitespace)
        && (web.starts_with("https://") || web.starts_with("http://"))
        && has_http_host(&web)
    {
        add(Format::Url, "URL", 0.99);
    }
    if let Some(lang) = language::guess(trimmed) {
        // An unfenced guess from a weak, keyword-shaped rule is still worth keeping (a UI can
        // offer it), but must not outrank Text when the paste reads as an ordinary sentence.
        // A few guesses are recognisable boilerplate (a diff header, a Dockerfile's FROM line,
        // a traceback, valid JSON) and stay confident regardless of incidental stopwords.
        let unambiguous = matches!(lang, "diff" | "dockerfile" | "json" | "text")
            || language::strong_shape(trimmed);
        let confidence = if fence.is_some() || unambiguous {
            0.94
        } else if prose_signal(s) >= 0.3 {
            0.15
        } else {
            0.82
        };
        add(Format::Code, &note(lang), confidence);
    } else if fence.is_some_and(|f| !f.is_empty() && !f.eq_ignore_ascii_case("mermaid")) {
        add(Format::Code, &note("Code"), 0.76);
    }
    let ascii = lines.len() >= 2
        && (s.contains("+--") || s.contains("┌─") || s.contains("|-->") || s.contains("──>"));
    let keyword_architecture = [
        "architecture",
        "microservices",
        "data flow",
        "network diagram",
    ]
    .iter()
    .any(|w| lower.contains(w))
        && s.len() > 35;
    if ascii || keyword_architecture || architecture_description(&lower) {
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
    if markdown_first(text) {
        add(Format::Markdown, "Markdown", 0.995);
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

    #[test]
    fn code_shapes_without_braces_and_bare_www_links_are_recognised() {
        let code = [
            ("for name in names:\n    print(name)", "python"),
            ("if ready:\n    start()\nelse:\n    wait()", "python"),
            ("while retries > 0:\n    retries -= 1", "python"),
            ("for i in range(3):\n\tprint(i)", "python"),
            ("git status", "shell"),
            ("cargo build --release", "shell"),
            ("docker run -it ubuntu bash", "shell"),
            ("kubectl get pods -n prod\nkubectl logs api-0", "shell"),
            ("2026-12-04T05:59:17Z ERROR api: request failed", "log"),
            ("2026-12-04 05:59:18 WARN worker: retrying job 42", "log"),
            (
                "[2026-12-04T05:59:19Z] INFO server listening on :8080",
                "log",
            ),
            ("<?php echo 'hi'; ?>", "php"),
            ("<?php\necho 'hi';\n?>", "php"),
            ("<?= $name ?>", "php"),
        ];
        for (input, lang) in code {
            let top = &detect(input, None)[0];
            assert_eq!(top.format, Format::Code, "{input:?} is code: {top:?}");
            assert_eq!(top.detail, lang, "{input:?}");
        }
        for input in [
            "www.example.com/path",
            "www.example.org",
            "www.docs.rs/serde/latest",
        ] {
            assert_eq!(detect(input, None)[0].format, Format::Url, "{input}");
        }
        // Sentences that happen to start with those words stay text.
        for input in [
            "Git is a version control system used by many teams.",
            "For each name in the list, send a reminder to the team.",
            "Docker and Kubernetes are tools that many teams use.",
            "The log says that the server started and then stopped.",
        ] {
            assert_eq!(detect(input, None)[0].format, Format::Text, "{input}");
        }
    }

    #[test]
    fn d2_sources_and_fences_detect_as_diagram_blocks() {
        for source in [
            "a -> b",
            "client -> server: request",
            "a <-> b",
            "a -> b -> c",
            "direction: right\na -> b",
            "users.shape: sql_table\nid: int",
            "a: {\n  style.fill: red\n}\na -> b",
        ] {
            let top = &detect(source, None)[0];
            assert_eq!(
                top.format,
                Format::DiagramBlock(DiagramLang::D2),
                "{source}: {top:?}"
            );
            assert!((top.confidence - 0.90).abs() < 0.001, "{source}: {top:?}");
        }
        let fenced = "```d2\nclient -> server: request\n```";
        let top = &detect(fenced, None)[0];
        assert_eq!(top.format, Format::DiagramBlock(DiagramLang::D2));
        assert!((top.confidence - 0.97).abs() < 0.001, "{top:?}");
        // Prose arrows with words on either side are not D2.
        assert_ne!(
            detect("Send the request -> get the answer back", None)[0].format,
            Format::DiagramBlock(DiagramLang::D2)
        );
    }

    #[test]
    fn detects_large_svg_and_json_above_128kb_and_new_formats() {
        let big_svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><rect x='0' y='0' width='10' height='10'/><!-- {} --></svg>",
            "a".repeat(150_000)
        );
        assert_eq!(detect(&big_svg, None)[0].format, Format::Svg);

        let big_excalidraw = format!(
            r#"{{"type":"excalidraw/clipboard","elements":[{{"type":"rectangle","id":"1","x":0,"y":0,"text":"{}"}}]}}"#,
            "b".repeat(150_000)
        );
        assert_eq!(detect(&big_excalidraw, None)[0].format, Format::Excalidraw);

        let data_uri = "data:image/png;base64,iVBORw0KGgo=";
        assert_eq!(detect(data_uri, None)[0].format, Format::Picture);

        let chart_dsl = "chart bar\ntitle \"Sales\"\ndata\n  Q, Rev\n  Q1, 10\n  Q2, 20\n";
        assert_eq!(detect(chart_dsl, None)[0].format, Format::Chart(None));

        let json_table = r#"[{"name":"Alice","score":10},{"name":"Bob","score":20}]"#;
        assert!(is_json_object_array_table(json_table));
        assert_eq!(detect(json_table, None)[0].format, Format::Table);
        assert!(!is_json_object_array_table(r#"[{"name":"Alice"}]"#));
        assert!(!is_json_object_array_table("[{}, {}]"));
    }
}

#[test]
fn markdown_reads_first_csv_and_tables_stay_tables_and_sentences_stay_text() {
    let readme = "# Project\n\nA small tool.\n\n## Install\n\n- one\n- two\n\nSee [the docs](https://example.com).";
    assert_eq!(detect(readme, None)[0].format, Format::Markdown);
    assert!(markdown_first(readme) && markdown_offered(readme));
    let csv = "name,qty\napple,2\npear,3";
    assert_eq!(detect(csv, None)[0].format, Format::Table);
    assert!(
        !detect(csv, None)
            .iter()
            .any(|c| c.format == Format::Markdown)
    );
    assert!(!markdown_offered(csv), "CSV never offers Markdown");
    let table = "| a | b |\n|---|---|\n| 1 | 2 |";
    assert_eq!(detect(table, None)[0].format, Format::Table);
    assert!(!markdown_first(table) && markdown_offered(table));
    let flow = "flowchart LR\nA-->B";
    assert_eq!(detect(flow, None)[0].format, Format::Mermaid);
    assert!(!markdown_offered(flow));
    let sentence = "The graph shows how our team works.";
    assert_eq!(detect(sentence, None)[0].format, Format::Text);
    assert!(!markdown_offered(sentence));
    let fenced = "```rust\n# not markdown\nfn main() {}\n```";
    assert!(!markdown_first(fenced), "a single fenced block stays code");
}
