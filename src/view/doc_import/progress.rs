//! Progress (U12): probing, converting and applying, with each unit's state, a spinner and Cancel.
//! Cancel stops the work and leaves the drawing as it was. Applying cannot be cancelled: its commit is
//! already in progress.
use crate::app::AppState;
use crate::app::doc_import::Phase;
use crate::app::doc_import::controller::UnitStatus;
use crate::view::Palette;
use rune::{El, col, el, row, text};

use super::{action, card_size, footer, header, note, shell, status_line, unit_name};

const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];

/// The progress card for the current phase.
pub(super) fn card(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let d = &s.doc_import;
    let (width, height) = card_size(w, h, 640.0, 520.0);
    let name = d
        .probe
        .as_ref()
        .map(|p| p.name.clone())
        .or_else(|| {
            d.path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "document".into());
    let (kicker, heading, working) = match d.phase {
        Phase::Probing => ("READING", format!("Reading {name}"), "Reading the file"),
        Phase::Applying => (
            "IMPORTING",
            "Adding to the drawing".into(),
            "Making one change",
        ),
        _ => ("CONVERTING", format!("Converting {name}"), "Working"),
    };
    let spin = SPINNER[s.spinner % SPINNER.len()];

    let mut list = col().w_full().gap(4.0);
    for key in d.selected_keys() {
        let Some(unit) = d.units().iter().find(|u| u.key == key) else {
            continue;
        };
        let status = d.status_of(&key);
        let failed = matches!(
            status,
            Some(UnitStatus::Failed(_)) | Some(UnitStatus::RedrawFailed(_))
        );
        list = list.child(
            row()
                .key(format!("doc-import-progress-{}", unit.ordinal))
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text(unit_name(unit)).font(p.font_body()).color(p.ink).truncate()),
                )
                .child(note(p, status_line(status), failed)),
        );
    }

    let cancellable = d.phase != Phase::Applying;
    shell(p, "doc-import-progress", width, height)
        .child(header(p, kicker, heading))
        .child(note(p, format!("{spin}  {working}"), false))
        .child(el().h(4.0))
        .child(list)
        .child(footer(
            vec![action(
                p,
                "doc-import-cancel",
                "Cancel",
                cancellable,
                false,
                |s: &mut AppState| s.cancel_doc_import(),
            )],
            vec![],
        ))
}

/// The card for a probe that could not read the file.
pub(super) fn failed(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let (width, height) = card_size(w, h, 560.0, 260.0);
    let message = s
        .doc_import
        .notice
        .clone()
        .unwrap_or_else(|| "This file could not be read.".into());
    shell(p, "doc-import-failed", width, height)
        .child(header(
            p,
            "COULD NOT IMPORT",
            "This file cannot be imported",
        ))
        .child(note(p, message, true))
        .child(footer(
            vec![action(
                p,
                "doc-import-close",
                "Close",
                true,
                true,
                |s: &mut AppState| s.close_doc_import(),
            )],
            vec![],
        ))
}
