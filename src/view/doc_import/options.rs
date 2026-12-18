//! The options that shape the result, and where it goes. In Select they can be changed; in Review the
//! conversion choices are shown as they were made, and only the arrangement (placement) can still move.
use crate::app::AppState;
use crate::app::doc_import::bridge::{PdfMode, SourceFormat};
use crate::app::doc_import::controller::Arrange;
use crate::view::Palette;
use rune::{El, col, row, text};

use super::{checkbox, chip, count_words, note, wrapped_note};

/// The options panel. `editable` is true while selecting; false in the review.
pub(super) fn options(s: &AppState, p: &Palette, editable: bool) -> El {
    let d = &s.doc_import;
    let units = d.units().len();
    let kind = d.units().first().map(|u| u.kind);
    let noun = kind.map_or("slide", |k| k.noun());
    let mut panel = col().w_full().gap(6.0).child(note(p, "OPTIONS", false));

    let scenes_label = format!("One scene per {noun}");
    if editable {
        panel = panel.child(checkbox(
            p,
            "doc-import-scenes",
            scenes_label,
            d.options.scenes,
            |s: &mut AppState| {
                let on = s.doc_import.options.scenes;
                s.doc_import.set_scenes(!on);
            },
        ));
        panel = panel.child(checkbox(
            p,
            "doc-import-notes",
            "Speaker notes into scene notes",
            d.options.notes,
            |s: &mut AppState| {
                let on = s.doc_import.options.notes;
                s.doc_import.set_notes(!on);
            },
        ));
        if d.probe
            .as_ref()
            .is_some_and(|probe| probe.format == SourceFormat::Pdf)
        {
            let editable_pdf = d.options.pdf_mode == PdfMode::Editable;
            panel = panel.child(note(p, "PDF mode", false)).child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(chip(
                        p,
                        "doc-import-pdf-editable",
                        "Editable",
                        editable_pdf,
                        true,
                        |s: &mut AppState| s.doc_import.set_pdf_mode(PdfMode::Editable),
                    ))
                    .child(chip(
                        p,
                        "doc-import-pdf-images",
                        "Page images",
                        !editable_pdf,
                        true,
                        |s: &mut AppState| s.doc_import.set_pdf_mode(PdfMode::PageImages),
                    )),
            );
        }
    } else {
        panel = panel.child(
            text(format!(
                "{}: {}",
                scenes_label,
                if d.options.scenes { "on" } else { "off" }
            ))
            .font(p.font_body())
            .color(p.ink),
        );
        panel = panel.child(
            text(format!(
                "Speaker notes: {}",
                if d.options.notes { "on" } else { "off" }
            ))
            .font(p.font_body())
            .color(p.ink),
        );
        if d.probe
            .as_ref()
            .is_some_and(|probe| probe.format == SourceFormat::Pdf)
        {
            panel = panel.child(
                text(format!(
                    "PDF mode: {}",
                    match d.options.pdf_mode {
                        PdfMode::Editable => "Editable",
                        PdfMode::PageImages => "Page images",
                    }
                ))
                .font(p.font_body())
                .color(p.ink),
            );
        }
    }

    // Placement applies in every phase: it only moves finished units.
    let grid_active = d.options.arrange == Arrange::Grid;
    panel = panel.child(
        row()
            .w_full()
            .gap(6.0)
            .child(chip(
                p,
                "doc-import-grid",
                "Grid",
                grid_active,
                true,
                |s: &mut AppState| s.doc_import.set_arrange(Arrange::Grid),
            ))
            .child(chip(
                p,
                "doc-import-vertical",
                "Vertical",
                !grid_active,
                true,
                |s: &mut AppState| s.doc_import.set_arrange(Arrange::Vertical),
            )),
    );
    if grid_active {
        let columns = d.options.grid_columns(units);
        panel = panel.child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(note(p, format!("Columns: {columns}"), false))
                .child(chip(
                    p,
                    "doc-import-columns-minus",
                    "−",
                    false,
                    columns > 1,
                    |s: &mut AppState| {
                        let total = s.doc_import.units().len();
                        let now = s.doc_import.options.grid_columns(total);
                        s.doc_import.set_columns(Some(now.saturating_sub(1).max(1)));
                    },
                ))
                .child(chip(
                    p,
                    "doc-import-columns-plus",
                    "+",
                    false,
                    (columns as usize) < units.max(1),
                    |s: &mut AppState| {
                        let total = s.doc_import.units().len();
                        let now = s.doc_import.options.grid_columns(total);
                        s.doc_import.set_columns(Some((now + 1).min(8)));
                    },
                )),
        );
    }

    // Destination: only the current drawing is offered in this build.
    panel = panel.child(note(p, "DESTINATION", false));
    panel = panel.child(chip(
        p,
        "doc-import-dest-current",
        "Current drawing",
        true,
        false,
        |_: &mut AppState| {},
    ));
    panel = panel.child(wrapped_note(
        p,
        format!(
            "{} will be added to this drawing as one undo step. A new drawing is not available in this build yet.",
            count_words(units, kind)
        ),
        false,
    ));
    panel
}
