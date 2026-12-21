//! The UML class and sequence bars above a selected element, and the inline editors for one
//! class member row or one sequence message label.
use super::{Palette, button, panel, small};
use crate::app::text::font_family;
use crate::app::{AppState, Modal};
use crate::scene::{ClassKind, Font};
use rune::{El, Key, el, text_input};

/// Room the bar takes above the class's top-left corner, in screen points.
const CLEARANCE: f32 = 52.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
const BAR_WIDTH: f32 = 760.0;

fn kind_label(kind: ClassKind) -> String {
    let name = kind.name();
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

fn row_key(s: &mut AppState, key: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    match key.key {
        Key::Enter if key.mods.cmd || key.mods.ctrl => s.finish_text(false),
        Key::Escape => s.finish_text(true),
        _ => return false,
    }
    true
}

fn inline_edit(s: &mut AppState) -> &mut rune::TextEdit {
    &mut s
        .uml
        .inline_member
        .as_mut()
        .expect("the inline row editor is open")
        .text
}

fn inline_save(s: &mut AppState) {
    s.finish_text(false);
}

/// The bar shown above one selected class or sequence.
pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    if s.versions.preview.is_some() {
        return None;
    }
    class_bar(s, w, p).or_else(|| sequence_bar(s, w, p))
}

/// The bar shown above one selected class: add attribute/operation, kind picker and source edit.
fn class_bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    if s.versions.preview.is_some() {
        return None;
    }
    let e = s.selected_uml_class()?;
    if e.locked {
        return None;
    }
    let data = e.uml_class.as_ref()?;
    let anchor = s.world_to_screen(e.x, e.y);
    let bar_w = BAR_WIDTH.min((w - 16.0).max(280.0));
    let x = anchor[0].min(w - bar_w - 8.0).max(8.0);
    let bottom = s.world_to_screen(e.x, e.y + e.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };

    let mut kinds = rune::row().key("uml-kinds").gap(2.0).items_center();
    for &kind in ClassKind::ALL {
        let active = data.kind == kind;
        kinds = kinds.child(
            button(p, kind_label(kind), active)
                .key(format!("uml-kind-{}", kind.name()))
                .help(format!("Class kind: {}", kind_label(kind)))
                .on_press(move |s: &mut AppState| s.uml_set_kind(kind)),
        );
    }
    let controls = rune::row()
        .key("uml-bar-list")
        .padding(6.0)
        .gap(4.0)
        .items_center()
        .child(
            button(p, "+ Attribute", false)
                .key("uml-add-attribute")
                .help("Add an attribute row to this class")
                .on_press(|s: &mut AppState| s.uml_add_member(false)),
        )
        .child(
            button(p, "+ Operation", false)
                .key("uml-add-operation")
                .help("Add an operation row to this class")
                .on_press(|s: &mut AppState| s.uml_add_member(true)),
        )
        .child(kinds)
        .child(
            button(p, "Edit source", false)
                .key("uml-edit-source")
                .help("Edit the class text, or double-click a member to edit one row")
                .on_press(|s: &mut AppState| {
                    s.edit_selected_source();
                }),
        );
    Some(
        panel(p)
            .key("uml-bar")
            .absolute(x, y)
            .w(bar_w)
            .child(controls),
    )
}

/// The bar shown above one selected sequence: participant/message additions and autonumber.
fn sequence_bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    let e = s.selected_uml_sequence()?;
    if e.locked {
        return None;
    }
    let data = e.uml_sequence.as_ref()?;
    let anchor = s.world_to_screen(e.x, e.y);
    let bar_w = BAR_WIDTH.min((w - 16.0).max(280.0));
    let x = anchor[0].min(w - bar_w - 8.0).max(8.0);
    let bottom = s.world_to_screen(e.x, e.y + e.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };
    let add_active = s.sequence_add_active();
    let numbered = crate::uml::sequence::autonumber_enabled(&data.text);
    let mut controls = rune::row()
        .key("uml-sequence-bar-list")
        .padding(6.0)
        .gap(4.0)
        .items_center()
        .child(
            button(p, "+ Participant", false)
                .key("uml-add-participant")
                .help("Append a participant declaration to the sequence")
                .on_press(|s: &mut AppState| s.uml_sequence_add_participant()),
        )
        .child(
            button(p, "+ Message", add_active)
                .key("uml-add-message")
                .help("Click the sender's lifeline, then the recipient's, and type the label")
                .on_press(|s: &mut AppState| s.uml_sequence_begin_message()),
        )
        .child(
            button(p, "Autonumber", numbered)
                .key("uml-autonumber")
                .help("Add or remove the autonumber line in the sequence source")
                .on_press(|s: &mut AppState| s.uml_sequence_toggle_autonumber()),
        );
    if let Some(hint) = s.sequence_add_hint() {
        controls = controls.child(
            small(p, hint)
                .key("uml-sequence-hint")
                .help("Cancel with Escape or by pressing + Message again"),
        );
    }
    Some(
        panel(p)
            .key("uml-sequence-bar")
            .absolute(x, y)
            .w(bar_w)
            .child(controls),
    )
}

/// The inline editor for one message label (an existing message or a new one from the bar).
pub(super) fn inline_sequence_label(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.modal != Modal::Text {
        return root;
    }
    let Some(inline) = s.uml.inline_message.as_ref() else {
        return root;
    };
    let zoom = s.store.document.viewport.zoom;
    let target = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == inline.sequence_id && crate::app::uml::is_editable_sequence(e));
    let (x, y, width, height, size) = match &inline.target {
        crate::app::uml::SequenceLabelTarget::Existing(index) => {
            let Some(rect) = target
                .and_then(crate::app::uml::sequence_proxy)
                .and_then(|proxy| crate::uml::sequence::message_label_rect(&proxy, *index))
            else {
                return root;
            };
            let [sx, sy] = s.world_to_screen(rect[0], rect[1]);
            (
                sx,
                sy,
                (rect[2] * zoom).max(140.0),
                (rect[3] * zoom).max(24.0),
                (crate::uml::sequence::LABEL_SIZE * zoom).max(11.0),
            )
        }
        crate::app::uml::SequenceLabelTarget::NewMessage { from, to } => {
            let _ = (from, to);
            let [ax, ay] = s.world_to_screen(inline.at[0], inline.at[1]);
            (
                ax - 100.0,
                ay - 16.0,
                200.0_f32.max(180.0 * zoom),
                28.0,
                14.0,
            )
        }
    };
    let x = x.clamp(8.0, (w - 100.0).max(8.0));
    let y = y.clamp(8.0, (h - 40.0).max(8.0));
    let scrim = el()
        .key("uml-sequence-label-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .on_press(|s: &mut AppState| s.finish_text(false));
    let field = text_input(
        &inline.text,
        rune::tok::TextStyle::new(size, 500.0).family(font_family(Font::Sans)),
    )
    .key("uml-sequence-label-input")
    .label("Message label · Enter saves")
    .single_line()
    .align(rune::Align::Start)
    .color(p.ink)
    .caret(p.accent, p.accent.alpha(0.25))
    .w(width - 8.0)
    .min_h(height)
    .fill(p.panel)
    .border(1.0, p.accent)
    .radius(3.0)
    .on_edit(|s: &mut AppState| match s.uml.inline_message.as_mut() {
        Some(inline) => &mut inline.text,
        None => &mut s.edit,
    })
    .on_submit(|s: &mut AppState, _| s.finish_text(false))
    .on_input_key(
        |s: &mut AppState, key: &rune::KeyEvent, _tx: &mut rune::Tx| match key.key {
            Key::Enter if key.mods.cmd || key.mods.ctrl => {
                s.finish_text(false);
                true
            }
            Key::Escape => {
                s.finish_text(true);
                true
            }
            _ => false,
        },
    );
    root.child(scrim).child(
        el().key("uml-sequence-label-editor")
            .absolute(x, y)
            .fill(p.panel)
            .padding(4.0)
            .child(field),
    )
}

/// The inline editor drawn over one member row while a double-click row edit is open.
pub(super) fn inline_row(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if s.modal != Modal::Text {
        return root;
    }
    let Some(inline) = s.uml.inline_member.as_ref() else {
        return root;
    };
    let Some(target) = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == inline.class_id)
    else {
        return root;
    };
    let Some(rect) = crate::uml::class::member_row(target, &inline.member_id) else {
        return root;
    };
    let zoom = s.store.document.viewport.zoom;
    let [x, y] = s.world_to_screen(rect[0], rect[1]);
    let width = (rect[2] * zoom).max(80.0);
    let height = (rect[3] * zoom).max(20.0);
    let size = (crate::uml::class::MEMBER_SIZE * zoom).max(10.5);
    let colour = match target.style.text_color.as_deref() {
        None | Some("auto") => p.ink,
        Some(colour) => {
            let raw = rune::color::hex(colour).unwrap_or(p.ink);
            if crate::render::Theme::contrast_ratio(
                crate::render::Theme::composite_over(raw, p.panel),
                p.panel,
            ) < 3.0
            {
                p.ink
            } else {
                raw
            }
        }
    };
    let italic = target
        .uml_class
        .as_ref()
        .and_then(|data| data.members().find(|m| m.id == inline.member_id))
        .is_some_and(|m| m.is_abstract);
    let mut text_style = rune::tok::TextStyle::new(size, 500.0)
        .family(font_family(target.style.font.unwrap_or(Font::Sans)));
    if italic {
        text_style = text_style.italic();
    }

    let scrim = el()
        .key("uml-row-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .on_press(|s: &mut AppState| s.finish_text(false));
    let field = text_input(&inline.text, text_style)
        .key("uml-row-input")
        .label("Class member · Enter saves")
        .single_line()
        .align(rune::Align::Start)
        .color(colour)
        .caret(p.accent, p.accent.alpha(0.25))
        .w(width - 8.0)
        .min_h(height)
        .fill(p.panel)
        .border(1.0, p.accent)
        .radius(3.0)
        .on_edit(inline_edit)
        .on_submit(|s: &mut AppState, _| inline_save(s))
        .on_input_key(row_key);

    root.child(scrim).child(
        el().key("uml-row-editor")
            .absolute(x, y)
            .fill(p.panel)
            .padding(4.0)
            .child(field),
    )
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{rt_for, state};
    use crate::app::{AppState, Modal};
    use crate::scene::{ClassKind, Element, Member, UmlClassData};
    use rune::{Runtime, TextEdit};

    fn class_state() -> AppState {
        let mut s = state();
        let mut e = Element::new("uml_class", 420.0, 300.0);
        e.id = "c1".into();
        e.w = 240.0;
        e.uml_class = Some(UmlClassData {
            name: "Order".into(),
            kind: ClassKind::Class,
            stereotypes: vec!["entity".into()],
            attributes: vec![Member {
                id: "m_11111111".into(),
                text: "- id: OrderId".into(),
                is_static: false,
                is_abstract: false,
            }],
            operations: vec![Member {
                id: "m_22222222".into(),
                text: "+ place(): void".into(),
                is_static: false,
                is_abstract: false,
            }],
            literals: Vec::new(),
            hide_empty: true,
        });
        crate::uml::class::sync_height(&mut e);
        s.store.document.elements.push(e);
        s.selected = vec!["c1".into()];
        s
    }

    fn sequence_state() -> AppState {
        let mut s = state();
        let mut e = Element::new("uml_sequence", 420.0, 360.0);
        e.id = "q1".into();
        e.uml_sequence = Some(crate::scene::SequenceData {
            text: crate::uml::sequence::EXAMPLE.into(),
            reveal: None,
        });
        crate::uml::sequence::sync_size(&mut e);
        e.x = 360.0;
        e.y = 120.0;
        s.store.document.elements.push(e);
        s.selected = vec!["q1".into()];
        s
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect_of(rt, key);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    #[test]
    fn class_bar_adds_members_and_changes_kind_as_one_undo_each() {
        let mut rt = rt_for(class_state());
        rt.frame(0.02);
        assert!(rect_of(&rt, "uml-bar").len() == 4);
        for key in [
            "uml-add-attribute",
            "uml-add-operation",
            "uml-kind-class",
            "uml-kind-abstract",
            "uml-kind-interface",
            "uml-kind-enum",
            "uml-kind-record",
        ] {
            rect_of(&rt, key);
        }
        click(&mut rt, "uml-add-attribute");
        assert_eq!(
            rt.state.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .attributes
                .len(),
            2
        );
        rt.state.undo(false);
        assert_eq!(
            rt.state.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .attributes
                .len(),
            1
        );
        rt.state.selected = vec!["c1".into()];
        rt.frame(0.02);
        click(&mut rt, "uml-add-operation");
        assert_eq!(
            rt.state.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .operations
                .len(),
            2
        );
        click(&mut rt, "uml-kind-interface");
        assert_eq!(
            rt.state.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .kind,
            ClassKind::Interface
        );
        rt.state.undo(false);
        assert_eq!(
            rt.state.store.document.elements[0]
                .uml_class
                .as_ref()
                .unwrap()
                .kind,
            ClassKind::Class
        );
    }

    #[test]
    fn the_insert_menu_uml_submenu_offers_class() {
        let mut rt = rt_for(state());
        rt.frame(0.0);
        click(&mut rt, "diagram-menu-trigger");
        click(&mut rt, "insert-uml");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("insert-uml-class")),
            "the UML submenu offers Class"
        );
        click(&mut rt, "insert-uml-class");
        assert!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.kind == "uml_class")
        );
        assert_eq!(rt.state.popover, None);
    }

    #[test]
    fn abstract_kind_and_inline_edits_keep_italic_styling_and_the_class_font() {
        let mut s = class_state();
        s.store.document.elements[0].style.font = Some(crate::scene::Font::Mono);
        s.store.document.elements[0]
            .uml_class
            .as_mut()
            .unwrap()
            .operations[0]
            .is_abstract = true;
        let mut rt = rt_for(s);
        rt.frame(0.02);
        click(&mut rt, "uml-kind-abstract");
        let children = crate::uml::class::expand(&rt.state.store.document.elements[0]).unwrap();
        let name = children.iter().find(|c| c.id == "c1/name").unwrap();
        let op = children
            .iter()
            .find(|c| c.id == "c1/member/m_22222222")
            .unwrap();
        let attr = children
            .iter()
            .find(|c| c.id == "c1/member/m_11111111")
            .unwrap();
        assert!(name.style.italic && name.style.font == Some(crate::scene::Font::Mono));
        assert!(op.style.italic && op.style.font == Some(crate::scene::Font::Mono));
        assert!(!attr.style.italic && attr.style.font == Some(crate::scene::Font::Mono));

        let row = crate::uml::class::member_row(&rt.state.store.document.elements[0], "m_22222222")
            .expect("the operation row");
        let [sx, sy] = rt
            .state
            .world_to_screen(row[0] + row[2] / 2.0, row[1] + row[3] / 2.0);
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.03);
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.05);
        assert_eq!(rt.state.modal, Modal::Text);
        assert_eq!(
            rt.state
                .uml
                .inline_member
                .as_ref()
                .map(|m| m.member_id.as_str()),
            Some("m_22222222")
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("uml-row-input")),
            "the inline row editor draws over the abstract operation"
        );
        rt.state.uml.inline_member.as_mut().unwrap().text =
            rune::TextEdit::new("+ find(id: Id): T");
        rt.state.finish_text(false);
        let e = &rt.state.store.document.elements[0];
        let op = &e.uml_class.as_ref().unwrap().operations[0];
        assert_eq!(op.text, "+ find(id: Id): T");
        assert!(op.is_abstract, "the inline row edit keeps the italic flag");
        let children = crate::uml::class::expand(e).unwrap();
        let op = children
            .iter()
            .find(|c| c.id == "c1/member/m_22222222")
            .unwrap();
        assert!(op.style.italic && op.style.font == Some(crate::scene::Font::Mono));
        assert!(
            op.label
                .as_deref()
                .is_some_and(|label| label.contains("find"))
        );
    }

    #[test]
    fn double_click_on_a_member_row_edits_only_that_row_inline() {
        let mut rt = rt_for(class_state());
        rt.frame(0.02);
        let row = crate::uml::class::member_row(&rt.state.store.document.elements[0], "m_11111111")
            .expect("the attribute row");
        let [sx, sy] = rt
            .state
            .world_to_screen(row[0] + row[2] / 2.0, row[1] + row[3] / 2.0);
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.02);
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.05);
        assert_eq!(rt.state.modal, Modal::Text);
        assert!(rt.state.uml.inline_member.is_some());
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("uml-row-input")),
            "the row editor draws over the member"
        );
        rt.state.uml.inline_member.as_mut().unwrap().text = TextEdit::new("- id: Renamed");
        rt.state.finish_text(false);
        rt.frame(0.02);
        let data = rt.state.store.document.elements[0]
            .uml_class
            .as_ref()
            .unwrap();
        assert_eq!(data.attributes[0].text, "- id: Renamed");
        assert_eq!(data.operations[0].text, "+ place(): void");
        assert_eq!(rt.state.modal, Modal::None);
    }
    #[test]
    fn the_insert_menu_uml_submenu_offers_sequence() {
        let mut rt = rt_for(state());
        rt.frame(0.0);
        click(&mut rt, "diagram-menu-trigger");
        click(&mut rt, "insert-uml");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("insert-uml-sequence")),
            "the UML submenu offers Sequence"
        );
        click(&mut rt, "insert-uml-sequence");
        assert!(
            rt.state.store.document.elements.iter().any(|e| {
                e.kind == "diagram"
                    && e.diagram
                        .as_ref()
                        .is_some_and(|d| d.text.trim_start().starts_with("sequenceDiagram"))
            })
        );
        assert_eq!(rt.state.popover, None);
    }

    #[test]
    fn sequence_bar_adds_participants_autonumbers_and_picks_message_ends() {
        let mut rt = rt_for(sequence_state());
        rt.frame(0.02);
        assert_eq!(rect_of(&rt, "uml-sequence-bar").len(), 4);
        for key in ["uml-add-participant", "uml-add-message", "uml-autonumber"] {
            rect_of(&rt, key);
        }
        let source = |rt: &Runtime<AppState>| {
            rt.state.store.document.elements[0]
                .uml_sequence
                .as_ref()
                .unwrap()
                .text
                .clone()
        };
        let before = source(&rt);
        click(&mut rt, "uml-add-participant");
        assert!(source(&rt).contains("participant P1 as Participant 1"));
        rt.state.undo(false);
        assert_eq!(source(&rt), before);
        rt.state.selected = vec!["q1".into()];
        rt.frame(0.02);
        click(&mut rt, "uml-autonumber");
        assert!(crate::uml::sequence::autonumber_enabled(&source(&rt)));
        rt.state.undo(false);
        rt.state.selected = vec!["q1".into()];
        rt.frame(0.02);
        click(&mut rt, "uml-add-message");
        rect_of(&rt, "uml-sequence-hint");
        let (a, b) = {
            let e = &rt.state.store.document.elements[0];
            let ctx = crate::source_element::Ctx::new(Some(&rt.state.store.document), false);
            let children = crate::source_element::of(e)
                .unwrap()
                .expand(e, &ctx, None)
                .unwrap();
            let centre = |id: &str| {
                let child = children.iter().find(|c| c.id == id).unwrap();
                [child.x + child.w / 2.0, child.y + child.h / 2.0]
            };
            (centre("q1/life/A"), centre("q1/life/B"))
        };
        let [ax, ay] = rt.state.world_to_screen(a[0], a[1]);
        let [bx, by] = rt.state.world_to_screen(b[0], b[1]);
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(0.02);
        rt.pointer_down(bx, by);
        rt.pointer_up(bx, by);
        rt.frame(0.02);
        rt.pointer_move(1.0, 1.0);
        rt.frame(0.02);
        assert_eq!(rt.state.modal, Modal::Text);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("uml-sequence-label-input")),
            "the label editor draws after both lifeline picks"
        );
        rt.state.uml.inline_message.as_mut().unwrap().text = TextEdit::new("Hello");
        rt.state.finish_text(false);
        rt.frame(0.02);
        assert!(source(&rt).contains("A->>B: Hello"), "{}", source(&rt));
        rt.state.undo(false);
        assert_eq!(source(&rt), before);
    }

    #[test]
    fn inline_message_label_editor_draws_over_the_selected_message() {
        let mut rt = rt_for(sequence_state());
        rt.frame(0.02);
        let rect =
            crate::uml::sequence::message_label_rect(&rt.state.store.document.elements[0], 1)
                .expect("first message label");
        let [lx, ly] = rt
            .state
            .world_to_screen(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        rt.pointer_move(lx, ly);
        rt.frame(0.02);
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(0.02);
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(0.05);
        assert_eq!(rt.state.modal, Modal::Text);
        assert!(rt.state.uml.inline_message.is_some());
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("uml-sequence-label-input"))
        );
        rt.state.uml.inline_message.as_mut().unwrap().text = TextEdit::new("Renamed");
        rt.state.finish_text(false);
        rt.frame(0.02);
        let text = rt.state.store.document.elements[0]
            .uml_sequence
            .as_ref()
            .unwrap()
            .text
            .clone();
        assert!(text.contains("A->>B: Renamed"), "{text}");
        assert!(text.contains("B-->>A: Hi"), "{text}");
        assert_eq!(rt.state.modal, Modal::None);
    }
}
