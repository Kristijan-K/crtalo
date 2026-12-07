//! Inline text editing: click with T to type in place, double-click an existing label to edit
//! it. Enter adds a line; Ctrl+Enter or a press outside commits; Escape cancels (both already
//! wired in `app::keys`/`app::edit`). Replaces the old centred text modal.
use super::Palette;
use crate::app::text::font_family;
use crate::app::{AppState, Modal};
use crate::scene::{Align, Element, Font};
use crate::shortcut_text::shortcut_label;
use rune::{Color, El, Key, col, el, text, text_input};

fn rune_align(align: Align) -> rune::Align {
    match align {
        Align::Left => rune::Align::Start,
        Align::Center => rune::Align::Center,
        Align::Right => rune::Align::End,
    }
}

/// The editor's own keys, heard by the field before it edits: Ctrl/Cmd+Enter saves and Escape
/// cancels. Set with `on_input_key`: a field's `on_key` never runs while the field has focus, and
/// a focused field would otherwise take Escape to blur itself and leave the editor open.
fn editor_key(s: &mut AppState, key: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    match key.key {
        Key::Enter if key.mods.cmd || key.mods.ctrl => s.finish_text(false),
        Key::Escape => s.finish_text(true),
        _ => return false,
    }
    true
}

/// The editor for a Markdown card's source. It covers the card, so the rendered text does not show
/// through, and it is set in the card's own text size and inset.
fn markdown_source(root: El, s: &AppState, target: &Element, w: f32, h: f32, p: &Palette) -> El {
    let zoom = s.store.document.viewport.zoom;
    let [x, y] = s.world_to_screen(target.x, target.y);
    let pad = crate::geometry::MARKDOWN_PAD * zoom;
    let width = (target.w * zoom).max(60.0);
    let inner = (width - 2.0 * pad).max(40.0);
    let size = crate::geometry::MARKDOWN_BODY * zoom;
    let fill = match target.style.fill.as_str() {
        "auto" => crate::render::code_theme(p.dark).card,
        fill => rune::color::hex(fill).unwrap_or(p.panel),
    };
    let scrim = el()
        .key("inline-text-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .on_press(|s: &mut AppState| s.finish_text(false));
    let field = text_input(
        &s.edit,
        rune::tok::TextStyle::new(size, 400.0)
            .family(font_family(Font::Sans))
            .lh(size * crate::geometry::MARKDOWN_BODY_LINE),
    )
    .key("inline-text-input")
    .label("Markdown source · Ctrl+Enter saves")
    .align(rune::Align::Start)
    .color(p.ink)
    .caret(p.accent, p.accent.alpha(0.25))
    .w(inner)
    .min_h(size * 1.5)
    .on_edit(|s: &mut AppState| &mut s.edit)
    .on_submit(|s: &mut AppState, _| {
        s.edit.insert(
            "
",
        )
    })
    .on_input_key(editor_key);
    root.child(scrim).child(
        el().key("inline-text")
            .absolute(x, y)
            .size(width, (target.h * zoom).max(size * 3.0))
            .fill(fill)
            .padding(pad)
            .child(field),
    )
}

/// The inline editor, drawn over the canvas in place of the centred text modal.
pub(super) fn inline_text(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.modal != Modal::Text {
        return root;
    }
    let Some(target) = s.editing_target() else {
        return root;
    };
    if target.markdown.is_some() {
        return markdown_source(root, s, target, w, h, p);
    }
    let zoom = s.store.document.viewport.zoom;
    let [x, y] = s.world_to_screen(target.x, target.y);
    let width = (target.w.max(120.0) * zoom).max(60.0);
    let font = target.style.font.unwrap_or(Font::Sans);
    let erd = crate::architecture::editor_text(target).is_some();
    let timeline = target.kind == "timeline";
    let code = target.code.is_some();
    let table = target.table.as_ref().is_some_and(|t| t.row_ids.is_empty());
    // Source text is set like an ERD table's: small, left aligned, one line per statement.
    let source = erd || timeline || code || table;
    let font = if code { Font::Mono } else { font };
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
    } else if code {
        "Code source · Ctrl+Enter saves"
    } else if table {
        "Table: one row per line, | between cells · Ctrl+Enter saves"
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
    .on_input_key(editor_key);

    if source {
        let hint = if timeline {
            "One statement per line: start, move, split, merge, end or event. Ctrl+Enter saves."
        } else if code {
            "Edit the source. Highlighted lines must exist. Ctrl+Enter saves."
        } else if table {
            "Keep the --- line under the header. A row needs as many cells as the table has columns. Ctrl+Enter saves."
        } else {
            "Keep #number to rename or reorder. New row: + name | type | PK/FK. Ctrl+Enter saves."
        };
        let mut panel = col()
            .key("inline-text")
            .absolute(x, y)
            .fill(p.panel)
            .padding(8.0)
            .gap(6.0)
            .child(
                text(shortcut_label(hint).into_owned())
                    .font(rune::tok::type_::LABEL)
                    .color(p.muted)
                    .w(width)
                    .wrap(),
            );
        // A refused edit stays in the editor with its reason, so nothing typed is lost.
        if let Some(error) = s
            .error
            .as_ref()
            .filter(|_| code || table || erd || timeline)
        {
            panel = panel.child(
                text(error.clone())
                    .font(rune::tok::type_::LABEL)
                    .color(rune::color::hex("#ae303c").unwrap())
                    .w(width)
                    .wrap(),
            );
        }
        root.child(scrim).child(panel.child(field))
    } else {
        root.child(scrim).child(
            el().key("inline-text")
                .absolute(x, y)
                .fill(Color::TRANSPARENT)
                .child(field),
        )
    }
}
