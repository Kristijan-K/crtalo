//! Native `.pptx` reader for Smart Import (`docs/next/smart-import.md` section 5, P10–P14).
//!
//! The package layer stays split: this module owns the public API, the bounded ZIP reader
//! ([`zip::ZipSource`]) supplies package bytes to the existing abstract `PartSource` reader,
//! and [`lower`] turns a slide's IR into ordinary editable Crtalo elements.
//!
//! Public entry points:
//! * [`probe`] / [`PptxFile::manifest`] — slide ordinals, labels, hidden flags and slide size.
//! * [`convert_slide`] / [`PptxFile::convert_slide`] — lower one slide to native Crtalo
//!   elements, a scene element with notes, stored image assets and issues.
//!
//! Older low-level entry points [`open`] and [`read_slide`] remain available for fixtures that
//! supply their own `PartSource`.

pub mod charts;
pub mod color;
pub mod error;
pub mod ir;
mod lower;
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
pub mod zip;

#[cfg(test)]
mod tests;

use crate::assets::Assets;
use crate::scene::Element;

use self::error::{Diag, PptxError};
use self::ir::{Payload, Paragraph, SlideIR};
use self::lower::PT_TO_WORLD;
use self::master::LevelDefaults;
use self::part::{PartCache, PartSource};
use self::xml::NS_P;

/// Longest label kept for a slide, in characters. Longer titles are cut at a character boundary.
const MAX_LABEL_CHARS: usize = 256;

/// Stable severity of a non-fatal import issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    Info,
    Warning,
    Error,
}

/// One reader/lowering issue. Details are diagnostic metadata and never carry slide text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    pub severity: IssueSeverity,
    pub ordinal: Option<u32>,
    pub detail: String,
}

/// One slide in a probed deck manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideInfo {
    /// 1-based position in `p:sldIdLst`, including hidden slides.
    pub ordinal: u32,
    /// Title/centred-title text, else first text line, else `Slide N`.
    pub label: String,
    pub hidden: bool,
}

/// Deck manifest returned by [`probe`]: ordered slides, labels, hidden flags and size.
#[derive(Debug, Clone, PartialEq)]
pub struct DeckManifest {
    /// Slide size in points `[width, height]`.
    pub size_pt: [f64; 2],
    /// Slide size in Crtalo world units (96 units/inch): `pt × 4/3`, 1280×720 for standard 16:9.
    pub world_size: [f32; 2],
    pub slides: Vec<SlideInfo>,
    pub issues: Vec<Issue>,
}

/// Options for lowering one slide.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertOptions {
    /// World position of the slide's top-left corner. Default `[0, 0]`.
    pub origin: [f32; 2],
    /// Scene order written to `SceneSettings::order`. Default `1`.
    pub scene_order: u32,
    /// Put speaker notes into `SceneSettings::notes` when present and within `MAX_SCENE_NOTES`.
    /// Default `true`.
    pub include_notes: bool,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            origin: [0.0, 0.0],
            scene_order: 1,
            include_notes: true,
        }
    }
}

/// An image asset stored through `crate::assets::Assets` for one converted slide.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetRef {
    /// Content-addressed asset name (`sha256-<hex>.<png|jpg|webp|svg>`).
    pub name: String,
    /// Natural pixel dimensions reported by `Assets::add_bytes`.
    pub natural: [f32; 2],
    /// Package part the bytes came from, e.g. `ppt/media/image1.png`.
    pub source_part: String,
}

/// Result of lowering one slide to native Crtalo elements.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideConversion {
    pub ordinal: u32,
    pub label: String,
    pub hidden: bool,
    /// Slide size in points.
    pub size_pt: [f64; 2],
    /// Slide size in world units (`pt × 4/3`).
    pub world_size: [f32; 2],
    /// Scene element carrying `label`, `SceneSettings { order, transition: Cut, notes }`,
    /// `author: Import` and the hidden flag. It is never painted; append it beside `elements`.
    pub scene: Element,
    /// Locked slide-sized background rectangle followed by lowered content in paint order.
    pub elements: Vec<Element>,
    /// Image assets added to the supplied `Assets` during this conversion.
    pub assets: Vec<AssetRef>,
    /// Non-fatal warnings/infos and unsupported-object reports for this slide.
    pub issues: Vec<Issue>,
}

/// Opens a `.pptx` byte buffer once and converts several slides without re-indexing the ZIP.
pub struct PptxFile<'a> {
    source: zip::ZipSource<'a>,
    deck: package::Deck,
}

impl<'a> PptxFile<'a> {
    /// Indexes the archive and reads the presentation manifest.
    pub fn open(bytes: &'a [u8]) -> Result<Self, PptxError> {
        let source = zip::ZipSource::new(bytes)?;
        let deck = {
            let mut cache = PartCache::new(&source);
            package::open(&mut cache)?
        };
        Ok(Self { source, deck })
    }

    /// The opened package deck (slide order, size in EMU, hidden flags and deck diagnostics).
    pub fn deck(&self) -> &package::Deck {
        &self.deck
    }

    /// Probes the deck without lowering any slide to Crtalo elements.
    pub fn manifest(&self) -> Result<DeckManifest, PptxError> {
        let size_pt = [
            package::emu_to_pt(self.deck.size_emu[0]),
            package::emu_to_pt(self.deck.size_emu[1]),
        ];
        let world_size = [
            (size_pt[0] * PT_TO_WORLD) as f32,
            (size_pt[1] * PT_TO_WORLD) as f32,
        ];
        let mut cache = PartCache::new(&self.source);
        let mut slides = Vec::with_capacity(self.deck.slides.len());
        let mut issues = Vec::new();
        for d in &self.deck.diags {
            issues.push(diag_issue(d, None));
        }
        for slide in &self.deck.slides {
            let ir = read_slide(&mut cache, &self.deck, slide)?;
            for d in &ir.diags {
                issues.push(diag_issue(d, Some(ir.ordinal)));
            }
            if ir.hidden {
                issues.push(Issue {
                    code: "hidden_slide_excluded_by_default",
                    severity: IssueSeverity::Info,
                    ordinal: Some(ir.ordinal),
                    detail: format!("hidden slide kept at ordinal {}", ir.ordinal),
                });
            }
            slides.push(SlideInfo {
                ordinal: ir.ordinal,
                label: ir.label,
                hidden: ir.hidden,
            });
        }
        Ok(DeckManifest {
            size_pt,
            world_size,
            slides,
            issues,
        })
    }

    /// Lowers one slide (by 1-based source ordinal) to native Crtalo elements.
    pub fn convert_slide(
        &self,
        ordinal: u32,
        options: &ConvertOptions,
        assets: &Assets,
    ) -> Result<SlideConversion, PptxError> {
        let slide = self
            .deck
            .slides
            .iter()
            .find(|s| s.ordinal == ordinal)
            .ok_or_else(|| PptxError::new("slide_not_found", format!("ordinal {ordinal}")))?;
        let mut cache = PartCache::new(&self.source);
        let ir = read_slide(&mut cache, &self.deck, slide)?;
        lower::lower_slide(&self.source, assets, &self.deck, &ir, options)
    }
}

/// Probes `.pptx` bytes: slide ordinals/labels/hidden flags and slide size in points.
pub fn probe(bytes: &[u8]) -> Result<DeckManifest, PptxError> {
    PptxFile::open(bytes)?.manifest()
}

/// Converts one slide of `.pptx` bytes (by 1-based source ordinal) to native Crtalo elements.
/// Image assets are stored through `assets` (`crate::assets::Assets`) and returned by name.
pub fn convert_slide(
    bytes: &[u8],
    ordinal: u32,
    options: &ConvertOptions,
    assets: &Assets,
) -> Result<SlideConversion, PptxError> {
    PptxFile::open(bytes)?.convert_slide(ordinal, options, assets)
}

fn diag_issue(d: &Diag, ordinal: Option<u32>) -> Issue {
    let severity = match d.code {
        "hidden_slide_excluded_by_default" | "smartart_not_authored" => IssueSeverity::Info,
        _ => IssueSeverity::Warning,
    };
    Issue {
        code: d.code,
        severity,
        ordinal,
        detail: d.detail.clone(),
    }
}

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
    let background = resolve_background(cache, &slide.part, &ctx)?;
    let (nodes, mut diags) = shapes::walk_slide(cache, &slide.part, &ctx, &default_text)?;
    let notes = notes::read(cache, &slide.part)?;
    let label = label_of(&nodes).unwrap_or_else(|| format!("Slide {}", slide.ordinal));
    diags.extend(cache.take_diags());
    Ok(SlideIR {
        ordinal: slide.ordinal,
        hidden: slide.hidden,
        label,
        size_pt: [package::emu_to_pt(deck.size_emu[0]), package::emu_to_pt(deck.size_emu[1])],
        background,
        nodes,
        notes,
        diags,
    })
}

/// Resolves the first solid slide/layout/master background. A background element that is not a
/// solid fill suppresses lower levels and is reported rather than guessed.
fn resolve_background<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    slide_part: &str,
    ctx: &master::SlideContext,
) -> Result<Option<color::Rgba>, PptxError> {
    let mut chain = vec![slide_part.to_string()];
    if let Some(layout) = &ctx.layout_part {
        chain.push(layout.clone());
    }
    chain.push(ctx.master_part.clone());
    for part in chain {
        let text = cache.require(&part)?;
        let doc = xml::parse(text)?;
        let Some(bg) = xml::child(doc.root_element(), NS_P, "cSld")
            .and_then(|c| xml::child(c, NS_P, "bg"))
        else {
            continue;
        };
        let mut found = None;
        if let Some(pr) = xml::child(bg, NS_P, "bgPr") {
            if let Some(fill) = xml::child(pr, xml::NS_A, "solidFill") {
                found = fill
                    .children()
                    .find(roxmltree::Node::is_element)
                    .and_then(|c| color::resolve(c, &ctx.scheme));
            }
        }
        if found.is_none() {
            if let Some(bg_ref) = xml::child(bg, NS_P, "bgRef") {
                found = bg_ref
                    .children()
                    .find(roxmltree::Node::is_element)
                    .and_then(|c| color::resolve(c, &ctx.scheme));
            }
        }
        if found.is_none() {
            cache.warn("background_unsupported", "non-solid background");
        }
        return Ok(found);
    }
    Ok(None)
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
    let has_title_placeholder = nodes.iter().filter(slide_text).any(|n| {
        matches!(&n.payload, Payload::Shape(s) if matches!(s.placeholder.as_deref(), Some("title" | "ctrTitle")))
    });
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
    // An existing but empty title placeholder keeps the neutral "Slide N" label instead of
    // borrowing arbitrary body text.
    let chosen = if has_title_placeholder { title } else { first_line() };
    chosen
        .filter(|t| !t.trim().is_empty())
        .map(|t| t.trim().chars().take(MAX_LABEL_CHARS).collect())
        .filter(|t: &String| !t.is_empty())
}

fn join_paragraphs(paras: &[Paragraph]) -> String {
    paras.iter().map(paragraph_text).collect::<Vec<_>>().join(" ")
}

fn paragraph_text(p: &Paragraph) -> String {
    p.runs.iter().map(|r| r.text.as_str()).collect()
}
