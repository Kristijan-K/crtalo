//! X50: Marp Markdown decks. A deck is recognized only by its `marp: true` front matter, so
//! ordinary Markdown with horizontal rules is never auto-converted. Top-level `---`/`***`/`___`
//! separators outside fenced code split scenes; headings, lists, fences and data-URI images lower
//! through the shared Markdown block reader.

use super::build::{self, Flow, Out};
use super::markdown::{self, Block};
use super::{MAX_ASSET_BYTES, Options, ReadError, ReadUnit, UnitKind};
use base64::Engine;
use std::collections::HashMap;

const DEFAULT_SIZE: [f32; 2] = [1280.0, 720.0];
const MARGIN: f32 = 64.0;

struct FrontMatter {
    directives: HashMap<String, String>,
    body_start: usize,
}

pub fn looks_like(text: &str) -> bool {
    front_matter(text).is_some_and(|f| f.directives.get("marp").is_some_and(|v| is_true(v)))
}

pub fn read(text: &str, _options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let front = front_matter(text)
        .ok_or_else(|| ReadError::new("not_marp", "the file has no Marp front matter"))?;
    if !front.directives.get("marp").is_some_and(|v| is_true(v)) {
        return Err(ReadError::new(
            "not_marp",
            "Marp front matter must declare marp: true",
        ));
    }
    let size = deck_size(front.directives.get("size"));
    let body = &text[front.body_start..];
    let slides = split_slides(body);
    if slides.len() > super::MAX_UNITS {
        return Err(ReadError::new(
            "too_many_units",
            format!("the deck has more than {} slides", super::MAX_UNITS),
        ));
    }
    let mut units = Vec::with_capacity(slides.len());
    for (index, source) in slides.into_iter().enumerate() {
        let ordinal = index as u32 + 1;
        let key = format!("slide-{ordinal}");
        let blocks = markdown::blocks(source);
        let title = blocks
            .iter()
            .find_map(|b| match b {
                Block::Heading { text, .. } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })
            .map(|t| build::clip(&t, 200))
            .unwrap_or_else(|| format!("Slide {ordinal}"));
        let mut out = Out::new("x50", &key);
        let mut flow = Flow::new(MARGIN, MARGIN, (size[0] - 2.0 * MARGIN).max(120.0));
        for block in blocks {
            match block {
                Block::Heading { level, text } => flow.heading(&mut out, &text, level)?,
                Block::Paragraph(text) => flow.paragraph(&mut out, &text)?,
                Block::List(items) => {
                    if items.is_empty() {
                        continue;
                    }
                    let text = items
                        .iter()
                        .map(|item| format!("- {item}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    flow.markdown(&mut out, &text, false)?;
                }
                Block::Code { lang, text } => flow.code(&mut out, &text, lang.as_deref())?,
                Block::Image { alt, src } => {
                    if let Some((asset, natural)) = marp_image(&mut out, &src) {
                        flow.image(&mut out, &asset, natural, Some(&alt))?;
                    }
                }
            }
        }
        let mut unit = out.unit(&key, ordinal, &title, UnitKind::Scene, Some(size));
        unit.notes = None;
        units.push(unit);
    }
    Ok(units)
}

fn is_true(value: &str) -> bool {
    matches!(
        value
            .trim()
            .trim_matches(['"', '\''])
            .to_ascii_lowercase()
            .as_str(),
        "true" | "yes" | "1" | "on"
    )
}

fn deck_size(value: Option<&String>) -> [f32; 2] {
    let Some(value) = value else {
        return DEFAULT_SIZE;
    };
    let v = value.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
    match v.as_str() {
        "4:3" => [1024.0, 768.0],
        "16:9" => DEFAULT_SIZE,
        "16:10" => [1280.0, 800.0],
        _ => {
            if let Some((w, h)) = v.split_once(['x', ':'])
                && let (Ok(w), Ok(h)) = (
                    w.trim().trim_end_matches("px").parse::<f32>(),
                    h.trim().trim_end_matches("px").parse::<f32>(),
                )
                && w.is_finite()
                && h.is_finite()
                && w >= 120.0
                && h >= 120.0
                && w <= 100_000.0
                && h <= 100_000.0
            {
                return [w, h];
            }
            DEFAULT_SIZE
        }
    }
}

fn front_matter(text: &str) -> Option<FrontMatter> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim() != "---" {
        return None;
    }
    let mut directives = HashMap::new();
    let mut offset = first.len();
    for line in lines {
        offset += line.len();
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            return Some(FrontMatter {
                directives,
                body_start: offset,
            });
        }
        let content = trimmed.trim_start_matches('#').trim();
        if let Some((key, value)) = content.split_once(':') {
            let value = value.trim();
            let value = value.split(" #").next().unwrap_or(value).trim();
            directives.insert(key.trim().to_ascii_lowercase(), value.to_owned());
        }
    }
    None
}

fn split_slides(body: &str) -> Vec<&str> {
    let mut slides: Vec<&str> = Vec::new();
    let mut start = 0usize;
    let mut offset = 0usize;
    let mut fence: Option<(char, usize)> = None;
    for line in body.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let trimmed = content.trim();
        if let Some((ch, len)) = fence {
            let run = trimmed.chars().take_while(|c| *c == ch).count();
            if run >= len && trimmed[run..].trim().is_empty() {
                fence = None;
            }
        } else if let Some(open) = fence_open(trimmed) {
            fence = Some(open);
        } else if is_separator(trimmed) {
            slides.push(body[start..offset].trim_matches('\n'));
            start = offset + line.len();
            offset = start;
            continue;
        }
        offset += line.len();
    }
    slides.push(body[start..].trim_matches('\n'));
    slides
}

fn fence_open(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((ch, len))
}

fn is_separator(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let Some(first) = trimmed.chars().next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && trimmed.chars().all(|c| c == first) && trimmed.len() >= 3
}

fn marp_image(out: &mut Out, src: &str) -> Option<(String, [f32; 2])> {
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    let Some(rest) = src.strip_prefix("data:") else {
        if src.contains("://") || src.starts_with("//") {
            out.warn("external_image_skipped", "an image URL was not loaded");
        } else {
            out.warn(
                "image_unavailable",
                "a relative image cannot be read from a standalone Markdown file",
            );
        }
        return None;
    };
    let Some((meta, data)) = rest.split_once(',') else {
        out.warn("unsupported_image", "a data image URI is malformed");
        return None;
    };
    let mime = meta
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !matches!(
        mime.as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp"
    ) {
        out.warn(
            "unsupported_image",
            "only PNG, JPEG and WebP data images are supported",
        );
        return None;
    }
    if !meta
        .split(';')
        .skip(1)
        .any(|p| p.trim().eq_ignore_ascii_case("base64"))
    {
        out.warn("unsupported_image", "only base64 data images are decoded");
        return None;
    }
    if data.len() > MAX_ASSET_BYTES * 2 {
        out.warn("asset_too_large", "a data image exceeds the asset limit");
        return None;
    }
    let encoded: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded.as_bytes()) else {
        out.warn("image_unreadable", "a data image is not valid base64");
        return None;
    };
    out.asset(&bytes)
}
