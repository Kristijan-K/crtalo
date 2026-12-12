//! Text-box measurement and the Style constructors shared by the timeline drawing
//! passes. Moved mechanically from timeline.rs; items are pub(super) and re-imported
//! by the parent with a glob use, so call sites are unchanged.

use crate::scene::{Align, Style};

use super::{
    BACKING_CORNER, BACKING_PAD_X, BACKING_PAD_Y, Band, GLYPH_EM, LINE_HEIGHT, PAPER_BAND,
};

/// The estimated width of one line of text, in local units.
pub(super) fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * GLYPH_EM
}

/// The box a line of text fills, for its background: its estimated width at the label's
/// alignment, and its line height, centred on `y`.
pub(super) fn ink_box(
    rect: [f32; 4],
    width: f32,
    align_right: bool,
    y: f32,
    size: f32,
) -> [f32; 4] {
    let (left, right) = if align_right {
        (rect[2] - width, rect[2])
    } else {
        (rect[0], rect[0] + width)
    };
    let half = size * LINE_HEIGHT / 2.0;
    [left, y - half, right, y + half]
}

/// A background that covers text, padded a little, as `ink` says.
pub(super) fn pad(ink: [f32; 4]) -> [f32; 4] {
    [
        ink[0] - BACKING_PAD_X,
        ink[1] - BACKING_PAD_Y,
        ink[2] + BACKING_PAD_X,
        ink[3] + BACKING_PAD_Y,
    ]
}

/// The fill of the lane band nearest an x position, the paper-safe fill when there are no lanes.
pub(super) fn band_at(bands: &[Band], x: f32) -> &'static str {
    match bands.iter().position(|b| x < b.rect[2]) {
        Some(i) => bands[i].fill,
        None => bands.last().map_or(PAPER_BAND, |b| b.fill),
    }
}

/// A background for text: opaque, with rounded corners and no outline.
pub(super) fn backing_style(fill: &str) -> Style {
    Style {
        corner_radius: BACKING_CORNER,
        ..fill_style(fill)
    }
}

pub(super) fn fill_style(fill: &str) -> Style {
    Style {
        stroke: "transparent".into(),
        fill: fill.into(),
        stroke_width: 0.0,
        corner_radius: 0.0,
        ..Style::default()
    }
}

pub(super) fn line_style(colour: &str, width: f32) -> Style {
    Style {
        stroke: colour.into(),
        fill: "transparent".into(),
        stroke_width: width,
        corner_radius: 0.0,
        ..Style::default()
    }
}

pub(super) fn dot_style(colour: &str) -> Style {
    Style {
        stroke: colour.into(),
        fill: colour.into(),
        stroke_width: 1.0,
        corner_radius: 0.0,
        ..Style::default()
    }
}

/// The style of a text child. For text, the stroke is the ink, so it is `auto` (the theme's ink)
/// unless the child names its own colour.
pub(super) fn text_style(size: f32, align: Align, colour: Option<&str>) -> Style {
    Style {
        stroke: "auto".into(),
        fill: "transparent".into(),
        stroke_width: 0.0,
        font_size: Some(size),
        align: Some(align),
        text_color: colour.map(str::to_owned),
        ..Style::default()
    }
}
