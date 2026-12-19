//! Edit → Paste as…: the readings the clipboard really offers. Each option is enabled only by a
//! representation that is present, and a disabled option says what is missing. The readings are
//! collected when the menu opens and passed to the same `request_paste_as` hook as every paste.
use super::{Palette, panel, small};
use crate::app::AppState;
use rune::{ClipboardContent, Cursor, El, col, row, text};

pub use crate::app::paste_route::{PasteAsOption, PasteAsTarget};

/// The model rows for the clipboard now, in their fixed order. The app reads them through
/// `paste_route::paste_as_options`; this keeps the view-facing model name for callers and tests.
#[allow(dead_code)]
pub fn options(content: &ClipboardContent) -> Vec<PasteAsOption> {
    crate::app::paste_route::paste_as_options(content)
}

/// The menu itself: only the readings the clipboard has are pressable; the rest stay listed,
/// dimmed, with the reason they cannot be used.
pub(super) fn popover(s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let width = p.sp(260.0).max(200.0).min((w - 16.0).max(140.0));
    let mut body = col()
        .key("paste-as-list")
        .w_full()
        .padding(p.sp(6.0).max(4.0))
        .gap(1.0)
        .child(
            row()
                .px(p.sp(10.0).max(7.0))
                .pt(p.sp(4.0).max(2.0))
                .pb(p.sp(2.0))
                .child(small(p, "PASTE AS")),
        );
    match &s.paste_as_menu {
        None => {
            body = body.child(
                row()
                    .px(p.sp(10.0).max(7.0))
                    .py(p.sp(7.0).max(4.0))
                    .child(small(p, "Reading the clipboard…")),
            )
        }
        Some(options) => {
            for option in options {
                body = body.child(option_row(p, *option));
            }
        }
    }
    let x = ((w - width) / 2.0).max(8.0);
    let y = (h * 0.16).max(20.0);
    panel(p)
        .key("paste-as-menu")
        .absolute(x, y)
        .w(width)
        .max_h((h - y - 10.0).max(60.0))
        .child(body)
}

fn target_key(target: PasteAsTarget) -> &'static str {
    match target {
        PasteAsTarget::Table => "table",
        PasteAsTarget::Picture => "picture",
        PasteAsTarget::Text => "text",
        PasteAsTarget::Code => "code",
    }
}

fn option_row(p: &Palette, option: PasteAsOption) -> El {
    let key = format!("paste-as-{}", target_key(option.target));
    if option.enabled {
        let target = option.target;
        row()
            .key(key)
            .gap(p.sp(8.0).max(5.0))
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(7.0).max(4.0))
            .items_center()
            .radius(p.sp(6.0).max(4.0))
            .cursor(Cursor::Pointer)
            .role("menuitem")
            .label(option.label)
            .focusable(true)
            .child(text(option.label).font(p.font_body()).color(p.ink))
            .child(
                text(match target {
                    PasteAsTarget::Table => "Insert as an editable table",
                    PasteAsTarget::Picture => "Place the picture",
                    PasteAsTarget::Text => "Insert as plain text",
                    PasteAsTarget::Code => "Insert as a code card",
                })
                .font(p.font_label())
                .color(p.muted)
                .truncate(),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.popover = None;
                s.paste_as_menu = None;
                s.request_paste_as(tx, target);
            })
    } else {
        row()
            .key(key)
            .gap(p.sp(8.0).max(5.0))
            .px(p.sp(10.0).max(7.0))
            .py(p.sp(7.0).max(4.0))
            .items_center()
            .radius(p.sp(6.0).max(4.0))
            .role("menuitem")
            .label(option.label)
            .disabled(true)
            .focusable(false)
            .on_press(|_: &mut AppState| {})
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(option.label).font(p.font_body()).color(p.muted))
                    .child(super::muted_wrap(p, option.reason)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(content: &ClipboardContent) -> Vec<(&'static str, bool)> {
        options(content)
            .into_iter()
            .map(|o| (o.label, o.enabled))
            .collect()
    }

    #[test]
    fn only_the_representations_present_are_enabled() {
        let text = ClipboardContent::new("a,b\n1,2");
        assert_eq!(
            enabled(&text),
            vec![
                ("Table", true),
                ("Picture", false),
                ("Text", true),
                ("Code", true)
            ]
        );
    }

    #[test]
    fn an_html_only_table_offers_a_table_and_no_text() {
        let html = ClipboardContent::new("").with_html("<table><tr><td>1</td></tr></table>");
        assert_eq!(
            enabled(&html),
            vec![
                ("Table", true),
                ("Picture", false),
                ("Text", false),
                ("Code", false)
            ]
        );
    }

    #[test]
    fn a_disabled_option_names_what_is_missing() {
        let nothing = ClipboardContent::new("");
        let rows = options(&nothing);
        assert!(rows.iter().all(|o| !o.enabled));
        assert_eq!(rows[1].reason, "No picture on the clipboard");
        assert!(rows.iter().all(|o| !o.enabled));
    }

    #[test]
    fn an_office_table_with_text_and_picture_offers_only_what_it_has() {
        let image = rune::ClipboardImage::from_rgba(2, 2, &[255, 0, 0, 255].repeat(4)).unwrap();
        let content = ClipboardContent::new("Name\tQty\napple\t2")
            .with_html("<table><tr><td>Name</td><td>Qty</td></tr></table>")
            .with_image(image);
        assert_eq!(
            enabled(&content),
            vec![
                ("Table", true),
                ("Picture", true),
                ("Text", true),
                ("Code", true)
            ]
        );
    }

    #[test]
    fn svg_text_and_json_table_enable_picture_and_table() {
        let svg = ClipboardContent::new("<svg width=\"10\" height=\"10\"/>");
        assert_eq!(
            enabled(&svg),
            vec![
                ("Table", false),
                ("Picture", true),
                ("Text", true),
                ("Code", true)
            ]
        );

        let json_table =
            ClipboardContent::new(r#"[{"name":"Alice","age":30},{"name":"Bob","age":25}]"#);
        assert_eq!(
            enabled(&json_table),
            vec![
                ("Table", true),
                ("Picture", false),
                ("Text", true),
                ("Code", true)
            ]
        );
    }
}
