//! Native `.pptx` reader for Smart Import (`docs/next/smart-import.md` section 5, P10–P14).
//!
//! Standalone while the shared core (F00/F06) is pending: it depends only on `roxmltree`
//! and std, takes an abstract `PartSource` instead of a ZIP handle, and defines no imports
//! from `crate::`. The shared core adapts `PartSource` to its bounded OPC reader and maps
//! `SlideIR` onto `UnitIR`.
//!
//! Entry points: [`open`] reads the presentation manifest (slide order, size, hidden flags).
//! [`read_slide`] builds one slide's IR, which is the unit of conversion.

pub mod charts;
pub mod color;
pub mod error;
pub mod ir;
pub mod master;
pub mod notes;
pub mod package;
pub mod part;
pub mod rels;
pub mod render;
pub mod shapes;
pub mod tables;
pub mod text;
pub mod theme;
pub mod transform;
pub mod xml;

#[cfg(test)]
mod tests;

use self::ir::{Payload, Paragraph, SlideIR};
use self::error::PptxError;
use self::master::LevelDefaults;
use self::part::{PartCache, PartSource};
use self::xml::NS_P;

/// Longest label kept for a slide, in characters. Longer titles are cut at a character boundary.
const MAX_LABEL_CHARS: usize = 256;

/// Opens the presentation manifest: slide order, size and hidden flags.
pub fn open<S: PartSource>(cache: &mut PartCache<'_, S>) -> Result<package::Deck, PptxError> {
    package::open(cache)
}

/// Builds the IR for one slide of an opened deck. Parts are read through `cache`; nothing is
/// written and no part is read twice.
pub fn read_slide<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    deck: &package::Deck,
    slide: &package::SlideRef,
) -> Result<SlideIR, PptxError> {
    let ctx = master::resolve(cache, &slide.part)?;
    let default_text = default_text_levels(cache, &deck.presentation_part, &ctx.scheme)?;
    let (nodes, mut diags) = shapes::walk_slide(cache, &slide.part, &ctx, &default_text)?;
    let notes = notes::read(cache, &slide.part)?;
    let label = label_of(&nodes).unwrap_or_else(|| format!("Slide {}", slide.ordinal));
    diags.extend(cache.take_diags());
    Ok(SlideIR {
        ordinal: slide.ordinal,
        hidden: slide.hidden,
        label,
        size_pt: [package::emu_to_pt(deck.size_emu[0]), package::emu_to_pt(deck.size_emu[1])],
        nodes,
        notes,
        diags,
    })
}

/// `p:presentation/p:defaultTextStyle` levels, the base for text boxes. Colours resolve
/// through the slide's own scheme. A presentation without the element yields no levels.
fn default_text_levels<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    presentation_part: &str,
    scheme: &color::Scheme,
) -> Result<Vec<LevelDefaults>, PptxError> {
    let text = cache.require(presentation_part)?;
    let doc = xml::parse(text)?;
    Ok(master::levels(xml::child(doc.root_element(), NS_P, "defaultTextStyle"), scheme))
}

/// Visible label: the title placeholder's text, else the first non-empty text line, else `None`.
/// Only slide-origin objects are considered, never layout or master decoration.
fn label_of(nodes: &[ir::Node]) -> Option<String> {
    let slide_text = |n: &&ir::Node| n.origin == ir::Origin::Slide;
    let title = nodes.iter().filter(slide_text).find_map(|n| match &n.payload {
        Payload::Shape(s) if matches!(s.placeholder.as_deref(), Some("title" | "ctrTitle")) => {
            Some(join_paragraphs(s.text.as_deref().unwrap_or_default()))
        }
        _ => None,
    });
    let first_line = || {
        nodes.iter().filter(slide_text).find_map(|n| match &n.payload {
            Payload::Shape(s) => s
                .text
                .as_deref()?
                .iter()
                .map(paragraph_text)
                .find(|t| !t.trim().is_empty()),
            _ => None,
        })
    };
    title
        .filter(|t| !t.trim().is_empty())
        .or_else(first_line)
        .map(|t| t.trim().chars().take(MAX_LABEL_CHARS).collect())
        .filter(|t: &String| !t.is_empty())
}

fn join_paragraphs(paras: &[Paragraph]) -> String {
    paras.iter().map(paragraph_text).collect::<Vec<_>>().join(" ")
}

fn paragraph_text(p: &Paragraph) -> String {
    p.runs.iter().map(|r| r.text.as_str()).collect()
}
