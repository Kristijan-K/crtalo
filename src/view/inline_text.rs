//! Inline text editing: click with T to type in place, double-click an existing label to edit
//! it. Enter adds a line; Ctrl+Enter or a press outside commits; Escape cancels (both already
//! wired in `app::keys`/`app::edit`). Replaces the old centred text modal.
use super::Palette;
use crate::app::text::font_family;
use crate::app::{AppState, Modal};
use crate::scene::{Align, Font};
use rune::{Color, El, Key, col, el, text, text_input};

fn rune_align(align: Align) -> rune::Align {
    match align {
        Align::Left => rune::Align::Start,
        Align::Center => rune::Align::Center,
        Align::Right => rune::Align::End,
    }
}

/// The inline editor, drawn over the canvas in place of the centred text modal.
pub(super) fn inline_text(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.modal != Modal::Text {
        return root;
    }
    let Some(target) = s.editing_target() else {
        return root;
    };
    let zoom = s.store.document.viewport.zoom;
    let [x, y] = s.world_to_screen(target.x, target.y);
    let width = (target.w.max(120.0) * zoom).max(60.0);
    let font = target.style.font.unwrap_or(Font::Sans);
    let erd = crate::architecture::editor_text(target).is_some();
    let timeline = target.kind == "timeline";
    // Source text is set like an ERD table's: small, left aligned, one line per statement.
    let source = erd || timeline;
    let size = target
        .style
        .font_size
        .unwrap_or(if source { 14.0 } else { 20.0 })
        * zoom;
    let align = if source {
        Align::Left
    } else {
        target.style.align.unwrap_or_default()
    };
    let color = if target.style.stroke == "auto" {
        p.ink
    } else {
        rune::color::hex(&target.style.stroke).unwrap_or(p.ink)
    };

    // Commits on a press outside the box; Escape (handled globally in `app::keys`) cancels.
    let scrim = el()
        .key("inline-text-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .on_press(|s: &mut AppState| s.finish_text(false));

    let field = text_input(
        &s.edit,
        rune::tok::TextStyle::new(size, 500.0).family(font_family(font)),
    )
    .key("inline-text-input")
    .label(if timeline {
        "Timeline: lanes, then tracks, then events"
    } else if erd {
        "ERD: keep #number on existing rows; + starts a new row"
    } else {
        "Text"
    })
    .align(rune_align(align))
    .color(color)
    .caret(p.accent, p.accent.alpha(0.25))
    .w(width)
    .min_h(size * 1.3)
    .on_edit(|s: &mut AppState| &mut s.edit)
    // Plain Return inserts a line (overriding the field's default submit-on-Return);
    // Ctrl/Cmd+Return commits.
    .on_submit(|s: &mut AppState, _| {
        s.edit.insert(
            "
",
        )
    })
    .on_key(|s: &mut AppState, key, _tx| {
        if matches!(key.key, Key::Enter) && (key.mods.cmd || key.mods.ctrl) {
            s.finish_text(false);
            true
        } else {
            false
        }
    });

    if source {
        let hint = if timeline {
            "One statement per line: start, move, split, merge, end or event. Ctrl+Enter saves."
        } else {
            "Keep #number to rename or reorder. New row: + name | type | PK/FK. Ctrl+Enter saves."
        };
        root.child(scrim).child(
            col()
                .key("inline-text")
                .absolute(x, y)
                .fill(p.panel)
                .padding(8.0)
                .gap(6.0)
                .child(
                    text(hint)
                        .font(rune::tok::type_::LABEL)
                        .color(p.muted)
                        .w(width)
                        .wrap(),
                )
                .child(field),
        )
    } else {
        root.child(scrim).child(
            el().key("inline-text")
                .absolute(x, y)
                .fill(Color::TRANSPARENT)
                .child(field),
        )
    }
}
