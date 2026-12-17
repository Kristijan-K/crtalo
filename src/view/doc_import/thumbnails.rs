//! Unit thumbnails: a tile of the unit's page shape with its number, drawn without rendering the
//! source. Rendered previews replace these when a backend provides them; until then the tile says what
//! it is, and never pretends to be the original.
use crate::app::doc_import::bridge::UnitInfo;
use crate::view::Palette;
use rune::{El, col, text};

/// A tile `width` points wide, shaped like the unit (16:9 when the unit reports no size).
pub(super) fn tile(p: &Palette, unit: &UnitInfo, width: f32) -> El {
    let [w, h] = unit
        .size_pt
        .filter(|[w, h]| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
        .unwrap_or([16.0, 9.0]);
    let height = (width * h / w).clamp(24.0, 160.0);
    col()
        .w(width)
        .h(height)
        .radius(3.0)
        .fill(p.wash)
        .border(1.0, if unit.hidden { p.muted } else { p.border })
        .center()
        .child(
            text(unit.ordinal.to_string())
                .font(p.font_label())
                .color(p.muted),
        )
}
