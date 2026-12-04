//! A Markdown note: one markdown card that keeps its source. A plain note keeps its text exactly as
//! written, for text files that should not be read as Markdown.
use super::build::Canvas;
use crate::geometry;
use crate::scene::{Element, Hand, MarkdownData};

/// The width of a new note, in world units.
pub const NOTE_WIDTH: f32 = 520.0;
/// The shortest and tallest a new note starts, in world units.
const NOTE_MIN_HEIGHT: f32 = 120.0;
const NOTE_MAX_HEIGHT: f32 = 640.0;

/// The size a new note of `text` starts at: its content and the card's padding, kept between the
/// shortest and tallest a note starts.
pub fn note_size(text: &str, plain: bool) -> [f32; 2] {
    let mut e = Element::new("markdown", 0.0, 0.0);
    e.w = NOTE_WIDTH;
    e.markdown = Some(MarkdownData {
        text: text.to_owned(),
        plain,
    });
    let wanted = geometry::markdown_height(&e) + 2.0 * geometry::MARKDOWN_PAD;
    [NOTE_WIDTH, wanted.clamp(NOTE_MIN_HEIGHT, NOTE_MAX_HEIGHT)]
}

/// The canvas holding one Markdown note of `text`, placed at the origin.
pub fn canvas(text: &str, hand: Hand, plain: bool) -> Canvas {
    let [w, h] = note_size(text, plain);
    let mut e = Element::new("markdown", 0.0, 0.0);
    (e.w, e.h) = (w, h);
    e.markdown = Some(MarkdownData {
        text: text.to_owned(),
        plain,
    });
    Canvas {
        elements: vec![e],
        hand,
        warnings: Vec::new(),
    }
}
