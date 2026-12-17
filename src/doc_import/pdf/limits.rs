//! Resource ceilings for one PDF read. Every parser loop checks these before allocating.

use std::time::Instant;

use super::error::{Fault, Res};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Largest accepted input snapshot.
    pub max_file_bytes: usize,
    /// Largest page tree that will be enumerated.
    pub max_pages: u32,
    /// Indirect objects resolved per document.
    pub max_objects: usize,
    /// Decoded bytes per stream (after all filters).
    pub max_decoded_bytes: usize,
    /// Content-stream operators per page.
    pub max_ops: u64,
    /// Visible glyphs per page.
    pub max_glyphs: usize,
    /// Path, image and rule records per page.
    pub max_objects_per_page: usize,
    /// Nesting depth for form XObjects and annotation appearances.
    pub max_form_depth: u32,
    /// Largest decoded image in pixels (width × height).
    pub max_image_pixels: u64,
    /// Largest encoded image bytes returned per image.
    pub max_image_bytes: usize,
    /// Cross-reference sections followed before giving up.
    pub max_xref_sections: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_file_bytes: 64 << 20,
            max_pages: 2_000,
            max_objects: 400_000,
            max_decoded_bytes: 32 << 20,
            max_ops: 2_000_000,
            max_glyphs: 100_000,
            max_objects_per_page: 100_000,
            max_form_depth: 8,
            max_image_pixels: 48_000_000,
            max_image_bytes: 32 << 20,
            max_xref_sections: 256,
        }
    }
}

/// Optional wall-clock deadline plus a cooperative cancel point.
#[derive(Debug, Clone, Copy, Default)]
pub struct Deadline {
    at: Option<Instant>,
}

impl Deadline {
    pub fn none() -> Self {
        Self { at: None }
    }

    pub fn at(instant: Instant) -> Self {
        Self { at: Some(instant) }
    }

    pub fn check(&self) -> Res<()> {
        match self.at {
            Some(t) if Instant::now() >= t => Err(Fault::Cancelled),
            _ => Ok(()),
        }
    }
}
