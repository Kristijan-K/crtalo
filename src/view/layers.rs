//! Layers/object list: order, lock, hide, select, rename. Reordering is by keys (the up/down
//! buttons run `Command::BringForward`/`SendBackward`); keyboard navigation is a `focus_group`
//! list, each row's accessible name its label or kind.
use super::toolbar::icon;
use super::{Palette, button, panel, small};
use crate::app::{AppState, Command};
use rune::tok::type_;
use rune::{Color, El, Tx, col, el, row, text};

/// A row's name: its label if it has one, else the kind's name and its number among elements of
/// that kind ("Stroke 3"), so an unlabelled list still tells rows apart.
fn row_label(kind: &str, label: Option<&str>, number: usize) -> String {
    match label {
        Some(l) if !l.trim().is_empty() => l.trim().to_owned(),
        _ => {
            let title = match kind {
                "freehand" => "Stroke".to_owned(),
                "rect" => "Box".to_owned(),
                "ellipse" => "Ellipse".to_owned(),
                "diamond" => "Diamond".to_owned(),
                "line" => "Line".to_owned(),
                "arrow" => "Arrow".to_owned(),
                "text" => "Text".to_owned(),
                "sticky" => "Sticky".to_owned(),
                "frame" => "Frame".to_owned(),
                "image" => "Image".to_owned(),
                "code" => "Code".to_owned(),
                "markdown" => "Markdown".to_owned(),
                "table" => "Table".to_owned(),
                "ui_button" => "Button".to_owned(),
                "ui_input" => "Input".to_owned(),
                "ui_card" => "Card".to_owned(),
                "ui_modal" => "Modal".to_owned(),
                "ui_navbar" => "Navbar".to_owned(),
                "timeline" => "Timeline".to_owned(),
                other => {
                    let spaced = other.replace('_', " ");
                    let mut c = spaced.chars();
                    c.next().map_or_else(String::new, |f| {
                        f.to_uppercase().collect::<String>() + c.as_str()
                    })
                }
            };
            format!("{title} {number}")
        }
    }
}

fn icon_toggle(key: String, glyph: &str, on: bool, p: &Palette, help: &'static str) -> El {
    row()
        .key(key)
        .center()
        .w(22.0)
        .h(22.0)
        .radius(5.0)
        .fill(if on { p.wash } else { Color::TRANSPARENT })
        .role("button")
        .label(help)
        .focusable(true)
        .help(help)
        .child(icon(glyph, if on { p.accent } else { p.muted }))
}

/// The floating layers panel, toggled by the chrome's "Layers" button.
pub(super) fn panel_view(root: El, s: &AppState, h: f32, p: &Palette) -> El {
    if !s.layers_panel {
        return root;
    }
    let mut list = col()
        .key("layers-list")
        .role("list")
        .label("Layers")
        .focus_group()
        .gap(1.0)
        .w_full();
    // Each element's number among the elements of its kind, in document order.
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let numbers: Vec<usize> = s
        .store
        .document
        .elements
        .iter()
        .map(|e| {
            let n = seen.entry(e.kind.as_str()).or_insert(0);
            *n += 1;
            *n
        })
        .collect();
    for (i, e) in s.store.document.elements.iter().enumerate().rev() {
        // Scenes are listed in the Scenes section, and only while the Scenes layer is shown.
        if e.kind == "scene" {
            continue;
        }
        let id = e.id.clone();
        let id_select = id.clone();
        let id_lock = id.clone();
        let id_hide = id.clone();
        let id_up = id.clone();
        let id_down = id.clone();
        let selected = s.selected.contains(&id);
        let label = e
            .table
            .as_ref()
            .filter(|t| !t.row_ids.is_empty())
            .and_then(|t| t.rows.first())
            .and_then(|row| row.first())
            .map(String::as_str)
            .or(e.label.as_deref());
        let name = match label.map(str::trim) {
            Some(n) if e.pin && !n.is_empty() => format!("Pin {n}"),
            _ => row_label(&e.kind, label, numbers[i]),
        };
        let renaming = s.renaming.as_ref().filter(|(rid, _)| rid == &id);
        let name_el: El = if let Some((_, edit)) = renaming {
            rune::text_input(edit, type_::LABEL)
                .key(format!("layer-rename-{id}"))
                .label("Layer name")
                .single_line()
                .color(p.ink)
                .caret(p.accent, p.wash)
                .w_full()
                .h(20.0)
                .on_edit(|s: &mut AppState| {
                    &mut s.renaming.as_mut().expect("renders only while renaming").1
                })
                .on_submit(move |s: &mut AppState, _| {
                    if let Some((rid, edit)) = s.renaming.take() {
                        s.rename_layer(&rid, &edit.text);
                    }
                })
                .on_input_key(|s: &mut AppState, key, _tx| {
                    if matches!(key.key, rune::Key::Escape) {
                        s.renaming = None;
                        true
                    } else {
                        false
                    }
                })
        } else {
            text(name.clone())
                .key(format!("layer-label-{id}"))
                .font(type_::LABEL)
                .color(if e.hidden { p.muted } else { p.ink })
                .truncate()
        };
        list = list.child(
            row()
                .key(format!("layer-row-{id}"))
                .gap(6.0)
                .items_center()
                .px(6.0)
                .py(4.0)
                .radius(6.0)
                .fill(if selected { p.wash } else { Color::TRANSPARENT })
                .role("option")
                .label(name)
                .focusable(true)
                .child(icon("grip", p.muted))
                .child(
                    rune::el()
                        .key(format!("layer-name-{id}"))
                        .grow(1.0)
                        .min_w(0.0)
                        .child(name_el),
                )
                .child(
                    icon_toggle(
                        format!("layer-up-{id}"),
                        "chevron-up",
                        false,
                        p,
                        "Bring forward",
                    )
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        s.selected = vec![id_up.clone()];
                        s.run(Command::BringForward, tx);
                    }),
                )
                .child(
                    icon_toggle(
                        format!("layer-down-{id}"),
                        "chevron-down",
                        false,
                        p,
                        "Send backward",
                    )
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        s.selected = vec![id_down.clone()];
                        s.run(Command::SendBackward, tx);
                    }),
                )
                .child(
                    icon_toggle(format!("layer-lock-{id}"), "lock", e.locked, p, "Lock")
                        .on_press(move |s: &mut AppState| s.toggle_lock(&id_lock)),
                )
                .child(
                    icon_toggle(
                        format!("layer-hide-{id}"),
                        if e.hidden { "eye-off" } else { "eye" },
                        e.hidden,
                        p,
                        "Hide",
                    )
                    .on_press(move |s: &mut AppState| s.toggle_hide(&id_hide)),
                )
                .on_press(move |s: &mut AppState| s.selected = vec![id_select.clone()])
                .on_double_press({
                    let id = id.clone();
                    move |s: &mut AppState| {
                        let name = s
                            .store
                            .document
                            .elements
                            .iter()
                            .find(|e| e.id == id)
                            .map(|e| e.label.clone().unwrap_or_default())
                            .unwrap_or_default();
                        s.renaming = Some((id.clone(), rune::TextEdit::new(name)));
                    }
                }),
        );
    }
    let count = s
        .store
        .document
        .elements
        .iter()
        .filter(|e| e.kind != "scene")
        .count();
    if count == 0 {
        list = list.child(small(p, "No objects yet"));
    }
    let mut body = col()
        .key("layers-body")
        .gap(6.0)
        .w_full()
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(small(p, "LAYERS"))
                .child(el().grow(1.0))
                .child(
                    button(p, "Scenes", s.scenes_layer)
                        .key("scenes-layer-toggle")
                        .label("Show scenes")
                        .help("Show scenes")
                        .on_press(|s: &mut AppState| s.toggle_scenes_layer()),
                )
                .child(small(p, format!("{count}"))),
        )
        .child(list);
    if s.scenes_layer {
        body = body.child(super::scenes::section(s, p));
    }
    let list = body;
    root.child(
        panel(p)
            .key("layers-panel")
            .pin(None, Some(78.0), Some(20.0), None)
            .w(240.0)
            .max_h((h - 190.0).max(180.0))
            .padding(10.0)
            .child(
                col()
                    .key("layers-scroll")
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(list),
            ),
    )
}
