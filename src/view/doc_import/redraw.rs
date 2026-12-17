//! The AI redraw controls (A12): the agent and model in use, what would leave the device, the style and
//! content choices, the layout and image choices, bounded instructions and the run button. Everything here
//! is frozen when a run starts; changing it drops the redraws it shaped, never the automatic results.
//! The controls are shown only when the backend can redraw; otherwise they say how to enable them.
use rune::tok::type_;
use rune::{El, TextEdit, col, row, text_input};

use crate::app::AppState;
use crate::app::doc_import::bridge::{
    ContentChoice, ImageChoice, LayoutChoice, MAX_INSTRUCTIONS, StyleChoice,
};
use crate::view::Palette;

use super::{action, chip, note, wrapped_note};

/// The instructions field, for on_edit.
pub(super) fn instructions_edit(s: &mut AppState) -> &mut TextEdit {
    &mut s.doc_import.instructions
}

/// The AI section for the unit in focus. `focus` is the unit's key, when there is one.
pub(super) fn section(s: &AppState, p: &Palette, focus: Option<&str>) -> El {
    let d = &s.doc_import;
    let mut body = col().w_full().gap(6.0).child(note(p, "AI REDRAW", false));
    if !d.backend.redraw_available() {
        return body.child(wrapped_note(
            p,
            "AI redraw is not available here. Set up an agent in Settings, then redraw slides from this review.",
            false,
        ));
    }
    let model = if d.redraw.model.is_empty() {
        "default model".to_owned()
    } else {
        d.redraw.model.clone()
    };
    body = body
        .child(wrapped_note(
            p,
            format!("Agent: {} · {model}", d.redraw.agent),
            false,
        ))
        .child(wrapped_note(
            p,
            "Sent: this unit's text and object list, and the choices below. Not sent: speaker notes, hidden slides, other slides.",
            false,
        ));

    let style = d.redraw.style.clone();
    body = body.child(choice_row(
        p,
        "Style",
        vec![
            chip(
                p,
                "doc-import-style-original",
                "Original",
                style == StyleChoice::Original,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_style(StyleChoice::Original),
            ),
            chip(
                p,
                "doc-import-style-clean",
                "Clean",
                style == StyleChoice::Clean,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_style(StyleChoice::Clean),
            ),
            chip(
                p,
                "doc-import-style-hand",
                "Hand-drawn",
                style == StyleChoice::Hand,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_style(StyleChoice::Hand),
            ),
        ],
    ));

    let content = d.redraw.content;
    body = body.child(choice_row(
        p,
        "Content",
        vec![
            chip(
                p,
                "doc-import-content-preserve",
                "Preserve exactly",
                content == ContentChoice::Preserve,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_content(ContentChoice::Preserve),
            ),
            chip(
                p,
                "doc-import-content-simplify",
                "Simplify",
                content == ContentChoice::Simplify,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_content(ContentChoice::Simplify),
            ),
            chip(
                p,
                "doc-import-content-rewrite",
                "Rewrite",
                content == ContentChoice::Rewrite,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_content(ContentChoice::Rewrite),
            ),
        ],
    ));

    let layout = d.redraw.layout;
    body = body.child(choice_row(
        p,
        "Layout",
        vec![
            chip(
                p,
                "doc-import-layout-preserve",
                "Preserve",
                layout == LayoutChoice::Preserve,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_layout(LayoutChoice::Preserve),
            ),
            chip(
                p,
                "doc-import-layout-improve",
                "Improve",
                layout == LayoutChoice::Improve,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_layout(LayoutChoice::Improve),
            ),
            chip(
                p,
                "doc-import-layout-redesign",
                "Redesign",
                layout == LayoutChoice::Redesign,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_layout(LayoutChoice::Redesign),
            ),
        ],
    ));

    let images = d.redraw.images;
    body = body.child(choice_row(
        p,
        "Images",
        vec![
            chip(
                p,
                "doc-import-images-reuse",
                "Reuse",
                images == ImageChoice::Reuse,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_images(ImageChoice::Reuse),
            ),
            chip(
                p,
                "doc-import-images-redraw",
                "Redraw",
                images == ImageChoice::Redraw,
                true,
                |s: &mut AppState| s.doc_import.set_redraw_images(ImageChoice::Redraw),
            ),
        ],
    ));

    let used = d.instructions.text.chars().count();
    body = body
        .child(note(
            p,
            format!("Instructions ({used}/{MAX_INSTRUCTIONS})"),
            used > MAX_INSTRUCTIONS,
        ))
        .child(
            text_input(&d.instructions, type_::BODY)
                .key("doc-import-instructions")
                .label("AI instructions")
                .single_line()
                .caret(p.accent, p.wash)
                .color(p.ink)
                .h(34.0)
                .padding(7.0)
                .radius(7.0)
                .fill(p.wash)
                .on_edit(instructions_edit),
        );

    let run_key = focus.unwrap_or_default().to_owned();
    body.child(action(
        p,
        "doc-import-run-redraw",
        "Run AI redraw for this unit",
        focus.is_some(),
        false,
        move |s: &mut AppState| s.doc_import_run_redraw(&run_key),
    ))
}

/// One labelled row of choices, each already built as a chip.
fn choice_row(p: &Palette, label: &str, chips: Vec<El>) -> El {
    let mut line = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(note(p, label.to_owned(), false));
    for chip in chips {
        line = line.child(chip);
    }
    line
}
