//! Layers/object list: order, lock, hide, select, rename. Reordering is by keys (the up/down
//! buttons run `Command::BringForward`/`SendBackward`); keyboard navigation is a `focus_group`
//! list, each row's accessible name its label or kind.
use super::toolbar::icon;
use super::{Palette, button, panel, small};
use crate::app::{AppState, Command};
use rune::{Color, El, Tx, col, el, row, text};

const PANEL_W: f32 = 240.0;

pub(super) fn panel_width(scale: f32) -> f32 {
    (PANEL_W * scale).round().max(200.0)
}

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

/// Estimated height of one row, before layout measures the mounted ones.
const ROW_HEIGHT: f32 = 30.0;

/// One listed element: its index in the document and its number among the elements of its kind.
#[derive(Clone, Copy)]
struct RowSlot {
    index: usize,
    number: usize,
}

/// The rows the panel lists, top first: the last element is drawn on top, so it is listed first.
/// Scenes are left out; they have their own section.
fn row_slots(s: &AppState) -> Vec<RowSlot> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut slots: Vec<RowSlot> = s
        .store
        .document
        .elements
        .iter()
        .enumerate()
        .map(|(index, e)| {
            let n = seen.entry(e.kind.as_str()).or_insert(0);
            *n += 1;
            RowSlot { index, number: *n }
        })
        .collect();
    slots.retain(|slot| s.store.document.elements[slot.index].kind != "scene");
    slots.reverse();
    slots
}

/// A colour as its bits, so a memo version can hash it (`Color` itself isn't `Hash`).
fn color_bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

/// The palette a row is drawn with, as hashable bits.
fn palette_bits(p: &Palette) -> [[u32; 4]; 7] {
    [
        p.ink, p.muted, p.accent, p.border, p.wash, p.shadow, p.panel,
    ]
    .map(color_bits)
}

/// The name a row's text shows: a pin's label with "Pin" in front, else the element's name.
fn name_of(s: &AppState, slot: RowSlot) -> String {
    let e = &s.store.document.elements[slot.index];
    let label = e
        .table
        .as_ref()
        .filter(|t| !t.row_ids.is_empty())
        .and_then(|t| t.rows.first())
        .and_then(|row| row.first())
        .map(String::as_str)
        .or(e.label.as_deref());
    match label.map(str::trim) {
        Some(n) if e.pin && !n.is_empty() => format!("Pin {n}"),
        _ => row_label(&e.kind, label, slot.number),
    }
}

/// The name cell of a row: the rename field while this element is being renamed, else its name.
fn name_cell(s: &AppState, p: &Palette, slot: RowSlot, name: &str) -> El {
    let e = &s.store.document.elements[slot.index];
    let id = e.id.as_str();
    let renaming = s.renaming.as_ref().filter(|(rid, _)| rid == id);
    let name_el: El = if let Some((_, edit)) = renaming {
        rune::text_input(edit, p.font_label())
            .key(format!("layer-rename-{id}"))
            .label("Layer name")
            .single_line()
            .color(p.ink)
            .caret(p.accent, p.wash)
            .w_full()
            .h(p.sp(20.0).max(16.0))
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
        text(name.to_owned())
            .key(format!("layer-label-{id}"))
            .font(p.font_label())
            .color(if e.hidden { p.muted } else { p.ink })
            .truncate()
    };
    rune::el()
        .key(format!("layer-name-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .child(name_el)
}

/// One row of the list. Memoised by everything it shows or captures, so a frame that changes
/// nothing about it reuses the row. Its handlers capture the element's id, never its row index.
fn layer_row(s: &AppState, p: &Palette, slot: RowSlot) -> El {
    let e = &s.store.document.elements[slot.index];
    let id = e.id.clone();
    let selected = s.selected.contains(&id);
    let name = name_of(s, slot);
    let renaming = s
        .renaming
        .as_ref()
        .filter(|(rid, _)| rid == &id)
        .map(|(_, edit)| edit);
    let version = (
        name.as_str(),
        selected,
        e.locked,
        e.hidden,
        e.pin,
        renaming,
        palette_bits(p),
        p.dark,
        p.scale.to_bits(),
    );
    rune::memo(format!("layer-row-{id}"), version, || {
        let id_select = id.clone();
        let id_lock = id.clone();
        let id_hide = id.clone();
        let id_up = id.clone();
        let id_down = id.clone();
        let name_el = name_cell(s, p, slot, &name);
        row()
            .key(format!("layer-row-{id}"))
            .gap(6.0)
            .items_center()
            .px(6.0)
            .py(4.0)
            .radius(6.0)
            .fill(if selected { p.wash } else { Color::TRANSPARENT })
            .role("option")
            .label(name.clone())
            .focusable(true)
            .child(icon("grip", p.muted))
            .child(name_el)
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
            })
    })
}

/// The floating layers panel, toggled by the chrome's "Layers" button.
pub(super) fn panel_view(
    root: El,
    s: &AppState,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
    canvas: Option<crate::themes::Chrome>,
) -> El {
    if !s.layers_panel {
        return root;
    }
    // Shared by the row keys and builders, which the list calls with the state of this commit.
    let rows = std::rc::Rc::new(row_slots(s));
    let count = rows.len();
    let key_rows = rows.clone();
    let build_rows = rows.clone();
    let palette = *p;
    let list = col()
        .key("layers-list")
        .role("list")
        .label("Layers")
        .focus_group()
        .gap(1.0)
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            count,
            ROW_HEIGHT,
            move |s: &AppState, i: usize| {
                let id = &s.store.document.elements[key_rows[i].index].id;
                std::borrow::Cow::Owned(format!("layer-row-{id}"))
            },
            move |s: &AppState, i: usize| layer_row(s, &palette, build_rows[i]),
        );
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
    if count == 0 {
        body = body.child(small(p, "No objects yet"));
    }
    if s.scenes_layer {
        body = body.child(super::scenes::section(s, p, canvas));
    }
    let list = body;
    let panel_w = panel_width(p.scale);
    let bottom_reserve = if minimap_shown {
        20.0 + super::minimap::MINIMAP_H + 12.0
    } else {
        76.0
    };
    let max_h = (h - 78.0 - bottom_reserve).max(120.0);
    root.child(
        panel(p)
            .key("layers-panel")
            .pin(None, Some(78.0), Some(20.0), None)
            .w(panel_w)
            .max_h(max_h)
            .padding(p.sp(10.0).max(8.0))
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
