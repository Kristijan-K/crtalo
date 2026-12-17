//! Speaker notes: body placeholder text of the notes slide only (spec §5.1 item 3).
//!
//! Slide image, slide number, date, footer and header placeholders are excluded. Notes are
//! returned in full. Length limits are applied by the caller, which decides whether to shorten
//! or exclude, so the reader never truncates silently.

use super::error::PptxError;
use super::part::{PartCache, PartSource};
use super::rels;
use super::xml::{self, NS_A, NS_P};

/// Notes length limit in Unicode scalar values (spec §3.1 / §5.1).
pub const MAX_NOTES_CHARS: usize = 4_000;

/// Notes text of `slide_part`, or `None` when the slide has no notes slide or no body text.
/// Paragraphs are joined with `\n`; empty paragraphs are kept so the layout survives.
pub fn read<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    slide_part: &str,
) -> Result<Option<String>, PptxError> {
    let slide_rels = rels::load(cache, Some(slide_part))?;
    let Some(notes_part) = slide_rels.first_target_of_kind("notesSlide").map(str::to_string) else {
        return Ok(None);
    };
    if !cache.load(&notes_part)? {
        cache.warn("dependency_missing", "notes slide part");
        return Ok(None);
    }
    let doc = xml::parse(cache.text(&notes_part).unwrap_or_default())?;
    let Some(tree) = xml::child(doc.root_element(), NS_P, "cSld").and_then(|c| xml::child(c, NS_P, "spTree")) else {
        return Ok(None);
    };
    let mut paragraphs: Vec<String> = Vec::new();
    for sp in xml::children(tree, NS_P, "sp") {
        if !is_body_placeholder(sp) {
            continue;
        }
        let Some(body) = xml::child(sp, NS_P, "txBody") else { continue };
        for p in xml::children(body, NS_A, "p") {
            paragraphs.push(paragraph_text(p));
        }
    }
    let text = paragraphs.join("\n");
    if text.trim().is_empty() {
        return Ok(None);
    }
    if text.chars().count() > MAX_NOTES_CHARS {
        cache.warn("notes_too_long", format!("{} characters", text.chars().count()));
    }
    Ok(Some(text))
}

/// Body placeholder: type `body`, or no type with `idx="1"` (the notes convention).
fn is_body_placeholder(sp: roxmltree::Node<'_, '_>) -> bool {
    let Some(ph) = xml::child(sp, NS_P, "nvSpPr")
        .and_then(|n| xml::child(n, NS_P, "nvPr"))
        .and_then(|n| xml::child(n, NS_P, "ph"))
    else {
        return false;
    };
    match ph.attribute("type") {
        Some(t) => t == "body",
        None => ph.attribute("idx") == Some("1"),
    }
}

fn paragraph_text(p: roxmltree::Node<'_, '_>) -> String {
    // Plain text only: formatting does not apply to notes.
    xml::children(p, NS_A, "r")
        .chain(xml::children(p, NS_A, "fld"))
        .filter_map(|r| xml::child(r, NS_A, "t").and_then(|t| t.text()))
        .collect::<String>()
}
