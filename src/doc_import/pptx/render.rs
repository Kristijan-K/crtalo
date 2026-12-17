//! Reference rendering contract (P13). Native extraction never needs this module.
//!
//! Rendering is optional: thumbnails and comparison references come from an isolated helper
//! (R10). Without one, the result is an explicit `Unavailable`, never a blank image reported
//! as success. Whole-deck exports also need a slide-to-page mapping, and that mapping has to
//! account for hidden slides, which some exporters skip.

use super::package::Deck;

/// Why a reference image cannot be produced. Codes are stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// No isolated renderer is configured or it failed its capability probe.
    MissingRenderer,
    /// The slide ordinal is not part of the deck, or is hidden and was not exported.
    NotExported,
}

impl Unavailable {
    pub fn code(self) -> &'static str {
        match self {
            Self::MissingRenderer => "missing_renderer",
            Self::NotExported => "slide_not_exported",
        }
    }
}

/// Whether an isolated renderer is usable. Supplied by the host after R10 probes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Available,
    Missing,
}

/// Request for one slide's reference image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderRequest {
    /// 1-based source ordinal.
    pub ordinal: u32,
    /// Longest edge in pixels (spec §4.2: 256 thumbnail, 1,600 reference).
    pub long_edge_px: u32,
}

/// Resolves a render request against the capability. Without a helper this is `Unavailable`,
/// so the caller shows a capability warning instead of a placeholder.
pub fn check(cap: Capability, req: RenderRequest, deck: &Deck, hidden_exported: bool) -> Result<usize, Unavailable> {
    if cap == Capability::Missing {
        return Err(Unavailable::MissingRenderer);
    }
    page_index(deck, req.ordinal, hidden_exported).ok_or(Unavailable::NotExported)
}

/// Zero-based PDF page index for a 1-based slide ordinal.
///
/// If the exporter writes hidden slides, page = ordinal − 1. If it skips them, the page is the
/// number of visible slides that come before the target. A hidden target has no page.
pub fn page_index(deck: &Deck, ordinal: u32, hidden_exported: bool) -> Option<usize> {
    let target = deck.slides.iter().find(|s| s.ordinal == ordinal)?;
    if hidden_exported {
        return usize::try_from(ordinal.checked_sub(1)?).ok();
    }
    if target.hidden {
        return None;
    }
    let before = deck
        .slides
        .iter()
        .filter(|s| s.ordinal < ordinal && !s.hidden)
        .count();
    Some(before)
}
