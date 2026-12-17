//! Presentation-level manifest: root relationship, slide order, size and hidden flags.
//!
//! Order comes from `p:sldIdLst`, never from `slideN.xml` names. Ordinals are the
//! 1-based position in that list and include hidden slides, so labels keep their
//! original numbers when hidden slides are excluded.

use super::error::{Diag, PptxError};
use super::part::{PartCache, PartSource};
use super::rels;
use super::xml::{self, NS_P};

/// Largest slide extent the `.pptx` format allows in either direction (56 inches, in EMU).
pub const MAX_SLIDE_EMU: i64 = 51_206_400;
/// Smallest accepted extent; anything below is malformed.
pub const MIN_SLIDE_EMU: i64 = 914_400; // 1 in

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideRef {
    /// 1-based position in `p:sldIdLst`, including hidden slides.
    pub ordinal: u32,
    /// Normalized slide part name, e.g. `ppt/slides/slide3.xml`.
    pub part: String,
    /// `show="0"` on the slide root.
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deck {
    pub presentation_part: String,
    /// Slide size in EMU, `[width, height]`.
    pub size_emu: [i64; 2],
    pub slides: Vec<SlideRef>,
    pub diags: Vec<Diag>,
}

/// Opens the presentation: root relationship, `sldSz`, and every slide in list order.
pub fn open<S: PartSource>(cache: &mut PartCache<'_, S>) -> Result<Deck, PptxError> {
    let root = rels::load(cache, None)?;
    let presentation_part = root
        .first_target_of_kind("officeDocument")
        .ok_or_else(|| PptxError::new("dependency_missing", "officeDocument relationship"))?
        .to_string();

    // Parse the presentation part into owned values before touching relationships again.
    let (size_emu, slide_ids) = {
        let text = cache.require(&presentation_part)?;
        let doc = xml::parse(text)?;
        let root_el = doc.root_element();
        if !xml::is(root_el, NS_P, "presentation") {
            return Err(PptxError::new("malformed_part", "presentation root"));
        }
        let sz = xml::child(root_el, NS_P, "sldSz")
            .ok_or_else(|| PptxError::new("malformed_part", "missing sldSz"))?;
        let cx = xml::int_attr(sz, "cx")?.unwrap_or(0);
        let cy = xml::int_attr(sz, "cy")?.unwrap_or(0);
        validate_extent(cx, cy)?;
        let mut ids = Vec::new();
        if let Some(list) = xml::child(root_el, NS_P, "sldIdLst") {
            for sld in xml::children(list, NS_P, "sldId") {
                let rid = xml::rel_attr(sld, "id")
                    .ok_or_else(|| PptxError::new("malformed_part", "sldId without r:id"))?;
                ids.push(rid.to_string());
            }
        }
        ([cx, cy], ids)
    };

    let pres_rels = rels::load(cache, Some(&presentation_part))?;
    let mut slides = Vec::with_capacity(slide_ids.len());
    for (i, rid) in slide_ids.iter().enumerate() {
        let ordinal = u32::try_from(i + 1).unwrap_or(u32::MAX);
        let Some(part) = pres_rels.target_of(rid, "slide").map(str::to_string) else {
            cache.warn("slide_relationship_missing", format!("slide {ordinal}"));
            continue;
        };
        let hidden = {
            let text = cache.require(&part)?;
            let doc = xml::parse(text)?;
            doc.root_element().attribute("show") == Some("0")
        };
        slides.push(SlideRef { ordinal, part, hidden });
    }

    let diags = cache.take_diags();
    Ok(Deck { presentation_part, size_emu, slides, diags })
}

fn validate_extent(cx: i64, cy: i64) -> Result<(), PptxError> {
    for v in [cx, cy] {
        if !(MIN_SLIDE_EMU..=MAX_SLIDE_EMU).contains(&v) {
            return Err(PptxError::new("malformed_slide_size", format!("{cx}x{cy} EMU")));
        }
    }
    Ok(())
}

/// Converts EMU to points (12,700 EMU per point).
// Extents are validated to MAX_SLIDE_EMU, far below f64's exact-integer range.
#[allow(clippy::cast_precision_loss)]
pub fn emu_to_pt(emu: i64) -> f64 {
    emu as f64 / 12_700.0
}
