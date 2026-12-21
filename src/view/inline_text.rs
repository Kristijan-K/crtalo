//! Inline text editing: click with T to type in place, double-click an existing label to edit
//! it. A label or text element is set where the canvas will draw it, in the colour the canvas
//! uses. Enter saves it, Shift+Enter starts a new line, and Ctrl/Cmd+Enter, a press outside or
//! Escape also end the edit (`app::keys`/`app::edit`). Source editors (code, Markdown, table,
//! ERD, timeline, chart) are multi-line by nature, so Enter starts a line there and Ctrl+Enter
//! saves. Replaces the old centred text modal.
use super::Palette;
use crate::app::text::font_family;
use crate::app::{AppState, Modal};
use crate::geometry;
use crate::render::text::{self as typeset, Placed, Type};
use crate::render::{self, Theme};
use crate::scene::{Align, Element, Font};
use crate::shortcut_text::shortcut_label;
use rune::{Color, El, Key, col, el, text, text_input};

/// The accessible name of a label's field: what a person can do with it.
const LABEL_NAME: &str = "Text · Enter saves, Shift+Enter new line";

pub(super) fn rune_align(align: Align) -> rune::Align {
    match align {
        Align::Left => rune::Align::Start,
        Align::Center => rune::Align::Center,
        Align::Right => rune::Align::End,
    }
}

/// The editor's own keys for source text, heard by the field before it edits: Ctrl/Cmd+Enter
/// saves and Escape cancels. Set with `on_input_key`: a field's `on_key` never runs while the
/// field has focus, and a focused field would otherwise take Escape to blur itself and leave the
/// editor open. Plain Enter is left to the field, which starts a line.
fn editor_key(s: &mut AppState, key: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    match key.key {
        Key::Enter if key.mods.cmd || key.mods.ctrl => s.finish_text(false),
        Key::Escape => s.finish_text(true),
        _ => return false,
    }
    true
}

/// The editor's keys for a label or text element. Enter saves and Shift+Enter (or Option+Enter,
/// which the field also reads as a line break) starts a new line. Ctrl/Cmd+Enter saves, and Escape
/// cancels. While an input method is composing, Enter belongs to it: it confirms the composition,
/// so it neither saves nor starts a line.
fn label_key(s: &mut AppState, key: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    match key.key {
        Key::Enter if s.edit.preedit().is_some() => {}
        Key::Enter if (key.mods.shift || key.mods.alt) && !(key.mods.cmd || key.mods.ctrl) => {
            s.edit.insert("\n")
        }
        Key::Enter => s.finish_text(false),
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
        col()
            .key("inline-text")
            .absolute(x, y)
            .size(width, (target.h * zoom).max(size * 3.0))
            .fill(fill)
            .padding(pad)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(field),
    )
}

/// Where a label's text is set and the colour it takes, from the same placement the canvas uses,
/// with the live text in place of the saved one. Returns the world point the box is measured from,
/// the placed text and its colour. A connector's label sits on its line, so its point is the world
/// origin. A frame's and a lane's title is drawn in its own band, and the editor covers that band.
/// Every other label is placed in its element's box. Text that cannot fit at all still gets an
/// editor, one line tall over the element, so nothing typed is lost.
fn label_place(
    s: &AppState,
    target: &Element,
    content: &str,
    theme: &Theme,
) -> ([f32; 2], Placed, Color) {
    let origin = [target.x, target.y];
    if geometry::is_connector(target) {
        let path = geometry::arrow_points(&s.store.document, target);
        if let Some(end) = s.edit_connector_label {
            let index = geometry::Index::new(&s.store.document);
            let points = geometry::connector_end_label_points(Some(&index), target, &path);
            let slot = if end == crate::app::ConnectorLabelEnd::Start {
                0
            } else {
                1
            };
            if let Some(placed) =
                geometry::end_label_placed(target, content, points[slot].0, points[slot].1)
            {
                return ([0.0, 0.0], placed, theme.label(target));
            }
        }
        let middle = geometry::along(&path, geometry::path_length(&path) / 2.0);
        if let Some(placed) = typeset::place_on_line_text(target, content, middle) {
            return ([0.0, 0.0], placed, theme.label(target));
        }
    } else if target.kind == "frame" {
        let placed = render::frame_title_place(target, content);
        return (origin, placed, render::frame_title_color(target, theme));
    } else if target.kind == "lane" {
        let placed = render::lane_title_place(target, content);
        return (origin, placed, render::lane_title_color(target, theme));
    } else if target.kind == "shape"
        && let Some(shape) = target.shape.as_ref()
    {
        return shape_label_place(target, shape, content, theme);
    } else if let Some(placed) = typeset::place_text(target, content) {
        return (origin, placed, theme.label(target));
    }
    let placed = Placed {
        lines: vec![String::new()],
        look: Type {
            font: geometry::font(target),
            size: geometry::font_size(target),
            weight: render::text::weight(target, 550.0),
            italic: render::text::italic(target),
        },
        at: [0.0, 0.0],
        width: target.w.max(120.0),
        align: geometry::align(target),
    };
    (origin, placed, theme.label(target))
}

/// Inline label placement and readable colour for a vector `shape` element, matching
/// `shape::label_child` so typing lands inside `label_box` or right below/above/right of an icon.
fn shape_label_place(
    target: &Element,
    shape: &crate::scene::ShapeData,
    content: &str,
    theme: &Theme,
) -> ([f32; 2], Placed, Color) {
    use crate::packs::format::LabelAt;
    let origin = [target.x, target.y];
    let look = Type {
        font: geometry::font(target),
        size: geometry::font_size(target),
        weight: render::text::weight(target, 550.0),
        italic: render::text::italic(target),
    };
    match shape.label_at {
        LabelAt::Inside => {
            let [bx, by, bw, bh] = shape.label_box.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let box_w = (bw * target.w).max(24.0);
            let box_h = (bh * target.h).max(look.size * typeset::LINE);
            let mut virtual_box = target.clone();
            virtual_box.kind = "rect".into();
            virtual_box.w = box_w;
            virtual_box.h = box_h;
            virtual_box.style.align = Some(target.style.align.unwrap_or(Align::Center));
            let mut placed = typeset::place_text(&virtual_box, content).unwrap_or_else(|| Placed {
                lines: vec![String::new()],
                look,
                at: [0.0, ((box_h - look.size * typeset::LINE) / 2.0).max(0.0)],
                width: box_w,
                align: target.style.align.unwrap_or(Align::Center),
            });
            placed.at[0] += bx * target.w;
            placed.at[1] += by * target.h;
            let color = if let Some(explicit) = target.style.text_color.as_deref() {
                theme.color(explicit)
            } else if let Some(bg) = crate::shape::solid_fill_color(target, theme) {
                theme.on(bg)
            } else {
                theme.ink
            };
            (origin, placed, color)
        }
        LabelAt::Below | LabelAt::Above | LabelAt::Right | LabelAt::None => {
            let width = 240.0_f32.max(target.w);
            let wrapped = typeset::wrap(content, look, width, 8);
            let lines = if wrapped.lines.is_empty() {
                vec![String::new()]
            } else {
                wrapped.lines
            };
            let height = (lines.len().max(1) as f32 * look.size * typeset::LINE)
                .ceil()
                .max(look.size * typeset::LINE);
            let (at, align) = match shape.label_at {
                LabelAt::Above => ([(target.w - width) / 2.0, -6.0 - height], Align::Center),
                LabelAt::Right => ([target.w + 6.0, (target.h - height) / 2.0], Align::Left),
                _ => ([(target.w - width) / 2.0, target.h + 6.0], Align::Center),
            };
            let color = target
                .style
                .text_color
                .as_deref()
                .map(|c| theme.color(c))
                .unwrap_or(theme.ink);
            (
                origin,
                Placed {
                    lines,
                    look,
                    at,
                    width,
                    align,
                },
                color,
            )
        }
    }
}

/// Whether an element's editor is source text: multi-line by nature, so Enter starts a line in it
/// and it keeps the source layout. Charts are source text too: their editor is their data.
fn is_source(e: &Element) -> bool {
    crate::source_element::of(e).is_some_and(|k| k.source(e).is_some())
        || crate::architecture::editor_text(e).is_some()
        || e.code.is_some()
        || e.table.as_ref().is_some_and(|t| t.row_ids.is_empty())
}

/// The editor for a label or text element. Its field has the look, width, align and colour of the
/// canvas's label, so the text does not move when it is saved. The colour is the theme's label
/// colour for the element, the one the canvas draws with, and the caret and selection use it too.
fn label_editor(root: El, s: &AppState, target: &Element, w: f32, h: f32, theme: &Theme) -> El {
    let zoom = s.store.document.viewport.zoom;
    // Saving trims the text, so the editor lays out the same text the canvas will draw.
    let (origin, placed, color) = label_place(s, target, s.edit.text.trim(), theme);
    let [x, y] = s.world_to_screen(origin[0] + placed.at[0], origin[1] + placed.at[1]);
    let width = placed.width * zoom;
    let height = placed.height() * zoom;

    // Commits on a press outside the box; Escape (handled globally in `app::keys`) cancels.
    let scrim = el()
        .key("inline-text-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .on_press(|s: &mut AppState| s.finish_text(false));

    let field = text_input(&s.edit, placed.look.at(zoom))
        .key("inline-text-input")
        .label(LABEL_NAME)
        .align(rune_align(placed.align))
        .color(color)
        .caret(color, color.alpha(0.25))
        .w(width)
        .min_h(height)
        .on_edit(|s: &mut AppState| &mut s.edit)
        .on_submit(|s: &mut AppState, _| s.finish_text(false))
        .on_input_key(label_key);

    root.child(scrim).child(
        el().key("inline-text")
            .absolute(x, y)
            .fill(Color::TRANSPARENT)
            .child(field),
    )
}

/// The inline editor, drawn over the canvas in place of the centred text modal. Labels and text
/// elements use `label_editor`; the source editors and charts keep their own layout and keys.
pub(super) fn inline_text(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    p: &Palette,
    theme: &Theme,
) -> El {
    if s.modal != Modal::Text {
        return root;
    }
    let Some(target) = s.editing_target() else {
        return root;
    };
    if target.markdown.is_some() {
        return markdown_source(root, s, target, w, h, p);
    }
    if !is_source(target) {
        return label_editor(root, s, target, w, h, theme);
    }
    let zoom = s.store.document.viewport.zoom;
    let [x, y] = s.world_to_screen(target.x, target.y);
    let width = (target.w.max(120.0) * zoom).max(60.0);
    let font = target.style.font.unwrap_or(Font::Sans);
    let erd = crate::architecture::editor_text(target).is_some();
    let timeline = target.kind == "timeline";
    let code = target.code.is_some();
    let table = target.table.as_ref().is_some_and(|t| t.row_ids.is_empty());
    let source_kind = crate::source_element::of(target).is_some_and(|k| k.source(target).is_some());
    let chart = target.kind == "chart";
    let diagram = target.kind == "diagram";
    let sequence = target.kind == "uml_sequence";
    // Source text is set like an ERD table's: small, left aligned, one line per statement.
    let source = erd || source_kind || code || table;
    let font = if code || table || diagram || sequence {
        Font::Mono
    } else {
        font
    };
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
        let raw = rune::color::hex(&target.style.stroke).unwrap_or(p.ink);
        if source
            && crate::render::Theme::contrast_ratio(
                crate::render::Theme::composite_over(raw, p.panel),
                p.panel,
            ) < 3.0
        {
            p.ink
        } else {
            raw
        }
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
    } else if diagram {
        "Diagram source · Ctrl+Enter saves"
    } else if sequence {
        "Sequence source · Ctrl+Enter saves"
    } else if chart {
        "Chart source · Ctrl+Enter saves"
    } else {
        "Text"
    })
    .align(rune_align(align))
    .color(color)
    .caret(p.accent, p.accent.alpha(0.25))
    .w(width)
    .min_h(size * 1.3)
    .on_edit(|s: &mut AppState| {
        s.diagram_source_edited();
        s.uml_sequence_source_edited();
        &mut s.edit
    })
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
        } else if erd {
            "Keep #number to rename or reorder. New row: + name | type | PK/FK. Ctrl+Enter saves."
        } else if diagram {
            "Mermaid or D2 source: edits re-lay out the block. Ctrl+Enter saves."
        } else if sequence {
            "Mermaid sequenceDiagram source: participants, messages, fragments and notes. Ctrl+Enter saves."
        } else if chart {
            "Chart source: data lines and options. Ctrl+Enter saves."
        } else {
            "Ctrl+Enter saves."
        };
        let mut panel = col()
            .key("inline-text")
            .absolute(x, y)
            .fill(p.panel)
            .padding(8.0)
            .gap(6.0)
            .child(
                text(shortcut_label(hint).into_owned())
                    .font(p.font_label())
                    .color(p.muted)
                    .w(width)
                    .wrap(),
            );
        // A refused edit or a preview that does not parse stays in the editor with its reason,
        // so nothing typed is lost.
        let shown_error = s
            .diagram
            .preview_error
            .clone()
            .or_else(|| s.uml.sequence_preview_error.clone())
            .or_else(|| {
                s.error
                    .as_ref()
                    .filter(|_| source_kind || code || table || erd)
                    .cloned()
            });
        if let Some(error) = shown_error {
            panel = panel.child(
                text(error)
                    .font(p.font_label())
                    .color(p.danger)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::scene::{CodeData, FillStyle};
    use rune::{Ime, KeyEvent, Mods, Runtime, TextEdit};

    fn element(kind: &str, label: &str) -> Element {
        let mut e = Element::new(kind, 100.0, 80.0);
        e.id = "t".into();
        (e.w, e.h) = (220.0, 120.0);
        e.label = Some(label.into());
        e
    }

    /// Open the editor over `e` on a dark paper, as a double-click opens it: the element is
    /// selected and its text is in the field, focused.
    fn open(e: Element, text: &str) -> Runtime<AppState> {
        let mut s = state();
        s.store.document.meta.paper = Some("#18161f".into());
        let id = e.id.clone();
        s.store.document.elements.push(e);
        s.selected = vec![id.clone()];
        s.edit_id = Some(id);
        s.edit = TextEdit::new(text.to_owned());
        s.edit.focused = true;
        s.modal = Modal::Text;
        let mut rt = rt_for(s);
        rt.frame(0.02);
        rt
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn text_colour(rt: &Runtime<AppState>, key: &str) -> Option<Color> {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .text_color
    }

    fn press(rt: &mut Runtime<AppState>, key: Key, mods: Mods) {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.03);
    }

    fn type_text(rt: &mut Runtime<AppState>, text: &str) {
        press(rt, Key::Text(text.into()), Mods::default());
    }

    fn shift() -> Mods {
        Mods {
            shift: true,
            ..Mods::default()
        }
    }

    fn ctrl() -> Mods {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    }

    fn assert_near(actual: [f32; 4], expected: [f32; 4], what: &str) {
        for (a, e) in actual.iter().zip(expected) {
            assert!(
                (a - e).abs() < 0.5,
                "{what}: {actual:?} is not {expected:?}"
            );
        }
    }

    fn label_of(rt: &Runtime<AppState>) -> Option<String> {
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "t")
            .and_then(|e| e.label.clone())
    }

    #[test]
    fn the_editor_covers_the_label_the_canvas_draws() {
        for (kind, vertical) in [
            ("rect", false),
            ("ellipse", false),
            ("diamond", false),
            ("sticky", false),
            ("text", false),
            ("frame", false),
            ("lane", false),
            ("lane", true),
        ] {
            let mut e = element(kind, "Payment service");
            if kind == "sticky" {
                e.style.fill = "#ffec99".into();
            }
            if vertical {
                e.lane = Some(crate::scene::LaneData {
                    orientation: crate::scene::LaneOrientation::Vertical,
                });
            }
            // A frame and a lane draw their titles in their own bands, with the functions the
            // renderer uses; every other label is placed by `place`, as the canvas places it.
            let saved = match kind {
                "frame" => render::frame_title_place(&e, "Payment service"),
                "lane" => render::lane_title_place(&e, "Payment service"),
                _ => typeset::place(&e).expect("the label fits its box"),
            };
            let rt = open(e.clone(), "Payment service");
            let zoom = rt.state.store.document.viewport.zoom;
            let [x, y] = rt
                .state
                .world_to_screen(e.x + saved.at[0], e.y + saved.at[1]);
            assert_near(
                rect_of(&rt, "inline-text-input"),
                [x, y, saved.width * zoom, saved.height() * zoom],
                &format!("{kind} vertical={vertical}"),
            );
        }
    }

    #[test]
    fn the_editor_lays_out_the_live_text_as_saving_will() {
        let e = element("sticky", "");
        let mut rt = open(e.clone(), "");
        // Empty text is one blank line, where the first line will go.
        let blank = typeset::place_text(&e, "").expect("one line");
        let zoom = rt.state.store.document.viewport.zoom;
        let [x, y] = rt
            .state
            .world_to_screen(e.x + blank.at[0], e.y + blank.at[1]);
        assert_near(
            rect_of(&rt, "inline-text-input"),
            [x, y, blank.width * zoom, blank.height() * zoom],
            "blank",
        );
        type_text(&mut rt, "First line");
        press(&mut rt, Key::Enter, shift());
        type_text(&mut rt, "Second");
        let mut saved = e.clone();
        saved.label = Some("First line\nSecond".into());
        assert_eq!(rt.state.edit.text, "First line\nSecond");
        let placed = typeset::place(&saved).expect("the saved label fits");
        let [x, y] = rt
            .state
            .world_to_screen(e.x + placed.at[0], e.y + placed.at[1]);
        assert_near(
            rect_of(&rt, "inline-text-input"),
            [x, y, placed.width * zoom, placed.height() * zoom],
            "typed",
        );
    }

    #[test]
    fn the_editor_takes_the_label_colour_of_the_canvas() {
        let mut sticky = element("sticky", "Note");
        sticky.style.fill = "#ffec99".into();
        sticky.style.fill_style = FillStyle::Solid;
        let rt = open(sticky, "Note");
        assert_eq!(
            text_colour(&rt, "inline-text-input"),
            rune::color::hex("#282839"),
            "dark text on a yellow sticky"
        );

        let mut rect = element("rect", "Box");
        rect.style.fill_style = FillStyle::None;
        let rt = open(rect, "Box");
        assert_eq!(
            text_colour(&rt, "inline-text-input"),
            Some(Theme::on_paper(Some("#18161f"), true).ink),
            "the theme ink on an unfilled box"
        );

        // A frame's title is the muted ink of the paper, as the canvas draws it.
        let dark = Theme::on_paper(Some("#18161f"), true);
        let rt = open(element("frame", "Flow"), "Flow");
        assert_eq!(
            text_colour(&rt, "inline-text-input"),
            Some(dark.muted),
            "a frame title is muted"
        );

        // A lane's title is the ink that reads on its header band.
        let mut lane = element("lane", "Ops");
        lane.style.fill = "#ffec99".into();
        let rt = open(lane, "Ops");
        assert_eq!(
            text_colour(&rt, "inline-text-input"),
            rune::color::hex("#282839"),
            "dark text on a yellow lane band"
        );
    }

    #[test]
    fn enter_saves_a_label_and_shift_enter_starts_a_new_line() {
        let mut rt = open(element("rect", ""), "");
        type_text(&mut rt, "One");
        press(&mut rt, Key::Enter, shift());
        assert_eq!(rt.state.modal, Modal::Text, "Shift+Enter does not save");
        type_text(&mut rt, "Two");
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(rt.state.modal, Modal::None, "Enter saves");
        assert_eq!(label_of(&rt).as_deref(), Some("One\nTwo"));
    }

    #[test]
    fn ctrl_enter_still_saves_a_label() {
        let mut rt = open(element("rect", "Saved"), "Saved");
        type_text(&mut rt, "!");
        press(&mut rt, Key::Enter, ctrl());
        assert_eq!(rt.state.modal, Modal::None);
        assert_eq!(label_of(&rt).as_deref(), Some("Saved!"));
    }

    #[test]
    fn enter_during_an_input_method_composition_does_not_save() {
        let mut rt = open(element("rect", ""), "");
        type_text(&mut rt, "Ni");
        rt.state
            .edit
            .ime(&Ime::Preedit("hao".into(), None, Vec::new()));
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(
            rt.state.modal,
            Modal::Text,
            "the composition keeps the editor open"
        );
        assert!(rt.state.edit.preedit().is_some());
        assert_eq!(label_of(&rt).as_deref(), Some(""));
    }

    #[test]
    fn enter_in_a_code_card_starts_a_line_and_does_not_save() {
        let mut code = element("code", "");
        code.label = None;
        code.code = Some(CodeData {
            text: "fn a() {}".into(),
            ..Default::default()
        });
        let mut rt = open(code, "fn a() {}");
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(rt.state.modal, Modal::Text, "the source editor stays open");
        assert_eq!(rt.state.edit.text, "fn a() {}\n");
    }

    #[test]
    fn shape_uses_label_editor_while_source_kinds_use_source_editor() {
        let mut shape = element("shape", "Decision");
        shape.shape = Some(crate::scene::ShapeData {
            parts: crate::shape::rect_parts(),
            ..crate::scene::ShapeData::default()
        });
        assert!(!is_source(&shape));

        let mut diagram = element("diagram", "");
        diagram.diagram = Some(crate::scene::DiagramData::default());
        assert!(is_source(&diagram));

        let mut timeline = element("timeline", "");
        timeline.timeline = Some(crate::scene::TimelineData::default());
        assert!(is_source(&timeline));

        let mut chart = element("chart", "");
        chart.chart = Some(crate::scene::ChartData::default());
        assert!(is_source(&chart));

        let mut sequence = element("uml_sequence", "");
        sequence.uml_sequence = Some(crate::scene::SequenceData::default());
        assert!(is_source(&sequence));
    }

    #[test]
    fn shape_inline_editor_places_inside_and_below_labels_and_saves_without_error() {
        use crate::packs::format::LabelAt;
        // Inside label with a custom label_box (like a BPMN task or Boundary)
        let mut boxed = element("shape", "");
        boxed.x = 100.0;
        boxed.y = 100.0;
        boxed.w = 200.0;
        boxed.h = 100.0;
        boxed.style.fill = "#dbeafe".into();
        boxed.style.fill_style = crate::scene::FillStyle::Solid;
        boxed.shape = Some(crate::scene::ShapeData {
            parts: crate::shape::rect_parts(),
            label_at: LabelAt::Inside,
            label_box: Some([0.1, 0.2, 0.8, 0.6]),
            ..crate::scene::ShapeData::default()
        });
        let dark = Theme::on_paper(None, true);
        let (_, placed, color) = shape_label_place(&boxed, boxed.shape.as_ref().unwrap(), "Task", &dark);
        assert!(placed.at[0] >= 20.0, "inside x respects label_box: {:?}", placed.at);
        assert!(placed.at[1] >= 20.0, "inside y respects label_box: {:?}", placed.at);
        let bg = rune::color::hex("#dbeafe").unwrap();
        assert!(
            Theme::contrast_ratio(color, bg) >= 4.5,
            "inline editor text colour contrasts with light fill on dark theme"
        );

        // Below label (like a Tech & Cloud icon)
        let mut icon = element("shape", "");
        icon.id = "srv".into();
        icon.x = 200.0;
        icon.y = 150.0;
        icon.w = 64.0;
        icon.h = 64.0;
        icon.shape = Some(crate::scene::ShapeData {
            parts: crate::shape::rect_parts(),
            keep_aspect: true,
            label_at: LabelAt::Below,
            label_box: None,
        });
        let (_, below_placed, _) = shape_label_place(&icon, icon.shape.as_ref().unwrap(), "Web", &dark);
        assert!(
            (below_placed.at[1] - 70.0).abs() < 0.01,
            "below label starts 6px under the icon: {:?}",
            below_placed.at
        );

        // Full save round-trip through AppState::finish_text must succeed (regression for shape SourceKind bug).
        let mut s = crate::app::tests::state();
        s.store.document.elements.push(icon);
        s.selected = vec!["srv".into()];
        assert!(s.edit_selected_label());
        assert_eq!(s.modal, Modal::Text);
        s.edit = rune::TextEdit::new("Web server");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert!(s.error.is_none(), "{:?}", s.error);
        let saved = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "srv")
            .unwrap();
        assert_eq!(saved.label.as_deref(), Some("Web server"));
    }
}
