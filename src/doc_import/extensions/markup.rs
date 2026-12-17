//! A tolerant HTML tokenizer for the HTML and draw.io label readers. It never fetches, runs or
//! interprets anything: comments and declarations are dropped, raw-text elements (script, style
//! and embedded content) are skipped whole, and attribute values are data, not instructions.

use super::ReadError;

/// Tokens one document may produce.
const TOKEN_LIMIT: usize = 500_000;

/// Elements whose content is never text the reader should show.
const RAW: &[&str] = &[
    "script", "style", "template", "noscript", "iframe", "object", "embed", "svg", "math",
    "textarea", "head",
];

/// Block elements that end a line in plain text.
const BLOCK: &[&str] = &[
    "p",
    "div",
    "li",
    "tr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "pre",
    "ul",
    "ol",
    "table",
    "section",
    "article",
    "header",
    "footer",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    /// An opening tag, with lower-case name and raw attribute values. `empty` is `<x/>`.
    Open {
        name: String,
        attrs: Vec<(String, String)>,
        empty: bool,
    },
    Close(String),
    /// Text with character references decoded.
    Text(String),
}

impl Token {
    /// The value of attribute `name` on an opening tag.
    pub fn attr(&self, name: &str) -> Option<&str> {
        match self {
            Token::Open { attrs, .. } => attrs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str()),
            _ => None,
        }
    }
}

/// Splits markup into tokens. Malformed input degrades to text; nothing is ever fetched.
pub fn tokenize(src: &str) -> Result<Vec<Token>, ReadError> {
    let mut out: Vec<Token> = Vec::new();
    let mut text = String::new();
    let mut rest = src;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            text.push_str(rest);
            break;
        };
        text.push_str(&rest[..lt]);
        rest = &rest[lt..];
        if out.len() > TOKEN_LIMIT {
            return Err(ReadError::new("too_many_tokens", "the markup is too large"));
        }
        if rest.starts_with("<!--") {
            flush(&mut text, &mut out);
            rest = rest[4..].find("-->").map_or("", |end| &rest[end + 7..]);
            continue;
        }
        let next = rest.as_bytes().get(1).copied().unwrap_or(b' ');
        if next == b'!' || next == b'?' {
            flush(&mut text, &mut out);
            rest = skip_past(rest, '>');
        } else if next == b'/' {
            flush(&mut text, &mut out);
            let body = &rest[2..];
            let end = body.find('>').unwrap_or(body.len());
            let name: String = body[..end]
                .chars()
                .take_while(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            out.push(Token::Close(name));
            rest = &body[(end + 1).min(body.len())..];
        } else if next.is_ascii_alphabetic() {
            flush(&mut text, &mut out);
            let (token, remainder) = open_tag(rest);
            rest = remainder;
            let Token::Open { name, empty, .. } = &token else {
                unreachable!()
            };
            let (name, empty) = (name.clone(), *empty);
            out.push(token);
            if RAW.contains(&name.as_str()) && !empty {
                rest = skip_raw(rest, &name);
            }
        } else {
            text.push('<');
            rest = &rest[1..];
        }
    }
    flush(&mut text, &mut out);
    Ok(out)
}

/// Parses an opening tag at the start of `src` (which begins with `<` and a letter). Returns the
/// token and the text after the tag.
fn open_tag(src: &str) -> (Token, &str) {
    let body = &src[1..];
    let name_end = body
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(body.len());
    let name = body[..name_end].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut rest = &body[name_end..];
    let mut empty = false;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix('>') {
            rest = after;
            break;
        }
        if let Some(after) = rest.strip_prefix("/>") {
            empty = true;
            rest = after;
            break;
        }
        if rest.starts_with('/') {
            rest = &rest[1..];
            continue;
        }
        let key_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len())
            .max(1);
        let key = rest[..key_end].to_ascii_lowercase();
        rest = rest[key_end..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            rest = after.trim_start();
            let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'');
            if let Some(q) = quote {
                let inner = &rest[1..];
                let end = inner.find(q).unwrap_or(inner.len());
                value = decode_entities(&inner[..end]);
                rest = &inner[(end + 1).min(inner.len())..];
            } else {
                let end = rest
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(rest.len());
                value = decode_entities(&rest[..end]);
                rest = &rest[end..];
            }
        }
        if !key.is_empty() && attrs.len() < 256 {
            attrs.push((key, value));
        }
    }
    (Token::Open { name, attrs, empty }, rest)
}

/// Skips to just past the next `end` character, or to the end.
fn skip_past(src: &str, end: char) -> &str {
    src.find(end).map_or("", |i| &src[i + end.len_utf8()..])
}

/// Skips the content of a raw-text element up to and including its closing tag.
fn skip_raw<'a>(src: &'a str, name: &str) -> &'a str {
    let lower = src.to_ascii_lowercase();
    let needle = format!("</{name}");
    match lower.find(&needle) {
        Some(i) => skip_past(&src[i..], '>'),
        None => "",
    }
}

fn flush(text: &mut String, out: &mut Vec<Token>) {
    if !text.is_empty() {
        let decoded = decode_entities(text);
        out.push(Token::Text(decoded));
        text.clear();
    }
}

/// Decodes the common named and numeric character references. Unknown ones are kept as written.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest[1..].find(';').filter(|i| *i <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..=semi];
        match decode_one(name) {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 2..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_one(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse::<u32>().ok()?,
        };
        let c = char::from_u32(code)?;
        return (!c.is_control() || c == '\n').then_some(c);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "copy" => '©',
        "reg" => '®',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "lsquo" | "rsquo" => '’',
        "ldquo" | "rdquo" => '”',
        "bull" => '•',
        _ => return None,
    })
}

/// The plain text of a markup fragment: tags removed, `<br>` and block ends as line breaks,
/// runs of spaces collapsed. Used for labels that may contain HTML.
pub fn plain(html: &str) -> String {
    let tokens = match tokenize(html) {
        Ok(t) => t,
        Err(_) => return super::build::clean(html, super::MAX_LABEL_BYTES),
    };
    let mut out = String::new();
    for token in tokens {
        match token {
            Token::Open { name, .. } if name == "br" => out.push('\n'),
            Token::Open { name, .. } | Token::Close(name) if BLOCK.contains(&name.as_str()) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Token::Text(t) => {
                for ch in t.chars() {
                    if ch == '\n' || ch == '\r' {
                        out.push('\n');
                    } else if ch.is_whitespace() {
                        if !out.ends_with([' ', '\n']) {
                            out.push(' ');
                        }
                    } else {
                        out.push(ch);
                    }
                }
            }
            _ => {}
        }
    }
    super::build::clean(out.trim(), super::MAX_LABEL_BYTES)
}
