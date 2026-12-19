//! The UML class bar above a selected class and the inline row editor for one member.
use super::{Palette, button, panel};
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

/// The bar shown above one selected class: add attribute/operation, kind picker and source edit.
pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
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
        Some(colour) => rune::color::hex(colour).unwrap_or(p.ink),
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
}
