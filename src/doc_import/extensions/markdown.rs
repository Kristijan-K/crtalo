//! A small Markdown block reader for Marp slides and notebook cells. It finds structure
//! (headings, lists, fenced code, images, paragraphs). It never renders HTML and never follows
//! a link: image sources are returned as written, for the caller to decide.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading { level: u8, text: String },
    Paragraph(String),
    List(Vec<String>),
    Code { lang: Option<String>, text: String },
    Image { alt: String, src: String },
}

/// The blocks of a Markdown fragment, in source order.
pub fn blocks(src: &str) -> Vec<Block> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let mut list: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if let Some(fence) = fence_of(trimmed) {
            flush(&mut out, &mut para, &mut list);
            let info = trimmed[fence.len..].trim();
            let lang = info
                .split_whitespace()
                .next()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() && !closes(lines[i].trim_start(), &fence) {
                body.push(lines[i]);
                i += 1;
            }
            // The closing fence (when present) is consumed too.
            i += 1;
            out.push(Block::Code {
                lang,
                text: body.join("\n"),
            });
            continue;
        }
        if trimmed.is_empty() {
            flush(&mut out, &mut para, &mut list);
        } else if let Some((level, text)) = heading(trimmed) {
            flush(&mut out, &mut para, &mut list);
            out.push(Block::Heading {
                level,
                text: inline(text),
            });
        } else if let Some(item) = list_item(trimmed) {
            if !para.is_empty() {
                flush_para(&mut out, &mut para);
            }
            list.push(inline(item));
        } else {
            if !list.is_empty() {
                flush_list(&mut out, &mut list);
            }
            let quoted = trimmed.strip_prefix('>').map_or(trimmed, str::trim_start);
            let (text, images) = split_images(quoted);
            if !text.trim().is_empty() {
                para.push(inline(&text));
            }
            if !images.is_empty() {
                flush_para(&mut out, &mut para);
            }
            for (alt, src) in images {
                out.push(Block::Image { alt, src });
            }
        }
        i += 1;
    }
    flush(&mut out, &mut para, &mut list);
    out
}

struct Fence {
    ch: char,
    len: usize,
}

fn fence_of(trimmed: &str) -> Option<Fence> {
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some(Fence { ch, len })
}

fn closes(trimmed: &str, open: &Fence) -> bool {
    let len = trimmed.chars().take_while(|c| *c == open.ch).count();
    len >= open.len && trimmed[len..].trim().is_empty()
}

fn heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some((hashes as u8, rest.trim().trim_end_matches('#').trim_end()))
}

fn list_item(trimmed: &str) -> Option<&str> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some(rest.trim());
        }
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits < 10 {
        let rest = &trimmed[digits..];
        if let Some(item) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(item.trim());
        }
    }
    None
}

fn flush(out: &mut Vec<Block>, para: &mut Vec<String>, list: &mut Vec<String>) {
    flush_para(out, para);
    flush_list(out, list);
}

fn flush_para(out: &mut Vec<Block>, para: &mut Vec<String>) {
    if !para.is_empty() {
        out.push(Block::Paragraph(para.join(" ")));
        para.clear();
    }
}

fn flush_list(out: &mut Vec<Block>, list: &mut Vec<String>) {
    if !list.is_empty() {
        out.push(Block::List(std::mem::take(list)));
    }
}

/// Removes the image syntax from a line and returns it with the `(alt, src)` pairs found.
fn split_images(line: &str) -> (String, Vec<(String, String)>) {
    let mut text = String::new();
    let mut images = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("![") {
        text.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let parsed = after.find("](").and_then(|mid| {
            let alt = &after[..mid];
            let tail = &after[mid + 2..];
            let end = tail.find(')')?;
            Some((
                alt.to_owned(),
                tail[..end].trim().to_owned(),
                &tail[end + 1..],
            ))
        });
        match parsed {
            Some((alt, src, remainder)) => {
                images.push((alt, src));
                rest = remainder;
            }
            None => {
                text.push_str("![");
                rest = after;
            }
        }
    }
    text.push_str(rest);
    (text, images)
}

/// Inline Markdown reduced to its text: emphasis and code markers and link targets removed.
pub fn inline(text: &str) -> String {
    let mut s = text.replace("**", "").replace("__", "").replace('`', "");
    // [label](target) keeps the label only; the target is never followed or shown.
    while let Some(open) = s.find('[') {
        let Some(mid) = s[open..].find("](").map(|m| open + m) else {
            break;
        };
        let Some(close) = s[mid..].find(')').map(|c| mid + c) else {
            break;
        };
        let label = s[open + 1..mid].to_owned();
        s.replace_range(open..=close, &label);
    }
    crate::doc_import::extensions::markup::plain(&s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structure_headings_lists_and_fences() {
        let src =
            "# Title\n\nSome *text* and **bold**.\n\n- one\n- two\n\n```rust\nlet x = 1;\n```\n";
        let b = blocks(src);
        assert_eq!(
            b,
            vec![
                Block::Heading {
                    level: 1,
                    text: "Title".into()
                },
                Block::Paragraph("Some *text* and bold.".into()),
                Block::List(vec!["one".into(), "two".into()]),
                Block::Code {
                    lang: Some("rust".into()),
                    text: "let x = 1;".into()
                },
            ]
        );
    }

    #[test]
    fn images_are_split_and_links_keep_their_label_only() {
        let b = blocks("See [the docs](https://example.test/x) ![logo](media/a.png)");
        assert_eq!(
            b,
            vec![
                Block::Paragraph("See the docs".into()),
                Block::Image {
                    alt: "logo".into(),
                    src: "media/a.png".into()
                },
            ]
        );
    }

    #[test]
    fn unclosed_fence_runs_to_the_end() {
        let b = blocks("```\nabc\n");
        assert_eq!(
            b,
            vec![Block::Code {
                lang: None,
                text: "abc".into()
            }]
        );
    }
}
