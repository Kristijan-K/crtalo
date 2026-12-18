//! Tests for template boards: empty state, creating a blank template board,
//! saving via bar & Ctrl+S, pasting (Enter / Alt+I), opening a new drawing (Ctrl+Enter),
//! editing (Alt+E), duplicating (Alt+D), deleting (Alt+Delete, including parked-tab refusal),
//! and tab fit-on-open.
use super::*;
use crate::app::command_palette::{PaletteMode, TemplateRowKind};
use crate::app::tests::{rect_at, state};
use crate::scene::Document;
use rune::{Key, KeyEvent, Mods, Tx};

fn plain(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn alt(c: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            alt: true,
            ..Default::default()
        },
    }
}

fn alt_delete() -> KeyEvent {
    KeyEvent {
        key: Key::Delete,
        mods: Mods {
            alt: true,
            ..Default::default()
        },
    }
}

fn press(s: &mut AppState, ev: KeyEvent) -> bool {
    let mut tx = Tx::default();
    s.palette_key(&ev, &mut tx)
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-template-ui-{tag}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn empty_templates_mode_shows_only_new_template_row() {
    let dir = temp_dir("empty");
    let mut s = state();
    s.template_dir = Some(dir.clone());
    s.open_templates_mode();
    let rows = s.template_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, TemplateRowKind::New);
    assert!(press(&mut s, alt('i')));
    assert!(
        s.command_palette
            .status
            .as_deref()
            .unwrap_or("")
            .contains("Alt+I")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_template_creates_blank_board_opens_tab_and_skips_recents() {
    let dir = temp_dir("new-board");
    let mut s = state();
    s.template_dir = Some(dir.clone());
    s.open_templates_mode();
    let rows = s.template_rows();
    assert_eq!(rows.last().map(|r| &r.kind), Some(&TemplateRowKind::New));

    s.command_palette.selected = rows.len() - 1;
    assert!(press(&mut s, plain(Key::Enter)));
    assert!(s.command_palette.template_naming);
    assert!(s.command_palette.template_name.focused);

    s.command_palette.template_name.text = "Wireframe Starter".into();
    assert!(press(&mut s, plain(Key::Enter)));

    assert!(!s.palette_open());
    assert!(s.store.document.elements.is_empty(), "new template starts blank");
    assert_eq!(s.store.document.meta.title, "Wireframe Starter");
    assert!(s.file.as_ref().is_some_and(|p| p.starts_with(&dir)));
    assert!(
        s.recents.files.is_empty(),
        "internal template boards do not pollute Recent drawings"
    );

    assert!(s.poll_template_board());
    assert_eq!(
        s.template_bar.board,
        Some(("wireframe-starter".into(), "Wireframe Starter".into()))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_template_board_and_ctrl_s_update_user_templates_and_bar_status() {
    let dir = temp_dir("save-board");
    let mut s = state();
    s.template_dir = Some(dir.clone());
    s.open_new_template_mode();
    s.command_palette.template_name = rune::TextEdit::new("Team Grid");
    s.confirm_new_template_board();
    s.poll_template_board();

    let mut doc = s.store.document.clone();
    doc.elements.push(rect_at("box1", 0.0, 0.0));
    s.commit(doc);
    s.save_template_board();
    assert!(s.poll_template_board());
    assert_eq!(s.template_bar.status.as_deref(), Some("Saved template"));
    assert_eq!(s.user_templates.len(), 1);
    assert_eq!(s.user_templates[0].elements, 1);

    // Normal Ctrl+S save also updates meta.json and refreshes user_templates.
    let mut doc2 = s.store.document.clone();
    doc2.meta.title = "Team Grid v2".into();
    doc2.elements.push(rect_at("box2", 120.0, 0.0));
    s.commit(doc2);
    s.template_bar.status = None;
    s.save_drawing();
    assert!(s.poll_template_board());
    assert_eq!(s.template_bar.status.as_deref(), Some("Saved template"));
    assert_eq!(s.user_templates[0].elements, 2);
    assert_eq!(s.user_templates[0].name, "Team Grid v2");
    assert_eq!(
        s.template_bar.board,
        Some(("team-grid".into(), "Team Grid v2".into()))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn ctrl_enter() -> KeyEvent {
    KeyEvent {
        key: Key::Enter,
        mods: Mods {
            ctrl: true,
            ..Default::default()
        },
    }
}

#[test]
fn enter_pastes_ctrl_enter_opens_new_drawing_and_alt_i_pastes() {
    let dir = temp_dir("enter-and-ctrl-enter");
    let mut s = state();
    s.template_dir = Some(dir.clone());
    s.fits_opened_drawings = true;
    s.canvas_size = [1200.0, 800.0];

    // Create a template with one element.
    let mut tdoc = Document::default();
    tdoc.elements.push(rect_at("tpl-box", 0.0, 0.0));
    crate::templates::create_from_document_in(&dir, "Starter", tdoc, None).unwrap();

    // Put an element on tab 1 so tab 2 opens as a new tab rather than replacing the blank start.
    let mut first_doc = s.store.document.clone();
    first_doc.elements.push(rect_at("existing", 0.0, 0.0));
    s.commit(first_doc);

    // Enter pastes the selected template into the current drawing.
    s.open_templates_mode();
    assert_eq!(
        s.template_rows()[0].kind,
        TemplateRowKind::Template("starter".into())
    );
    assert!(press(&mut s, plain(Key::Enter)));
    assert!(!s.palette_open());
    assert_eq!(s.image_count(), 1);
    assert_eq!(s.store.document.elements.len(), 2);

    // Ctrl+Enter starts a new untitled drawing from the selected template.
    s.open_templates_mode();
    assert!(press(&mut s, ctrl_enter()));
    assert!(!s.palette_open());
    assert_eq!(s.image_count(), 2);
    assert_eq!(s.active_image(), 1);
    assert!(s.file.is_none(), "new drawing from template is untitled");
    assert!(s.persistence.is_none());
    assert_eq!(s.store.document.elements.len(), 1);
    assert!(
        !s.fit_pending,
        "entered_image applies pending fit immediately when canvas_size is known"
    );

    // Alt+I still pastes the selected template into the current drawing as an alias.
    s.open_templates_mode();
    assert!(press(&mut s, alt('i')));
    assert!(!s.palette_open());
    assert_eq!(s.image_count(), 2);
    assert_eq!(s.store.document.elements.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn alt_e_alt_d_and_alt_delete_manage_templates_including_parked_tabs() {
    let dir = temp_dir("manage");
    let mut s = state();
    s.template_dir = Some(dir.clone());

    let mut tdoc = Document::default();
    tdoc.elements.push(rect_at("tpl-box", 0.0, 0.0));
    crate::templates::create_from_document_in(&dir, "Grid", tdoc, None).unwrap();

    s.open_templates_mode();

    // Alt+E opens the template's board for editing.
    assert!(press(&mut s, alt('e')));
    assert!(!s.palette_open());
    assert!(s.poll_template_board());
    assert_eq!(
        s.template_bar.board,
        Some(("grid".into(), "Grid".into()))
    );

    // Alt+D duplicates Grid into "Grid copy" and opens its board in a new tab.
    s.open_templates_mode();
    assert!(press(&mut s, alt('d')));
    assert!(!s.palette_open());
    assert_eq!(s.user_templates.len(), 2);
    assert!(s.poll_template_board());
    assert_eq!(
        s.template_bar.board,
        Some(("grid-copy".into(), "Grid copy".into()))
    );

    // Trying to delete the currently open template board is refused on the second press.
    s.open_templates_mode();
    let idx = s
        .template_rows()
        .iter()
        .position(|r| r.kind == TemplateRowKind::Template("grid-copy".into()))
        .unwrap();
    s.command_palette.selected = idx;
    assert!(press(&mut s, alt_delete()));
    assert!(
        s.command_palette
            .status
            .as_deref()
            .unwrap_or("")
            .contains("Alt+Delete again")
    );
    assert!(press(&mut s, alt_delete()));
    assert!(
        s.command_palette
            .status
            .as_deref()
            .unwrap_or("")
            .contains("open in this window")
    );
    assert_eq!(s.user_templates.len(), 2);

    // Switch to a blank drawing (so "grid-copy" is now in a parked tab): deleting it is still refused!
    s.close_command_palette();
    s.request_document_action(DocumentAction::New);
    s.open_templates_mode();
    let idx = s
        .template_rows()
        .iter()
        .position(|r| r.kind == TemplateRowKind::Template("grid-copy".into()))
        .unwrap();
    s.command_palette.selected = idx;
    assert!(press(&mut s, alt_delete()));
    assert!(press(&mut s, alt_delete()));
    assert!(
        s.command_palette
            .status
            .as_deref()
            .unwrap_or("")
            .contains("open in this window")
    );
    assert_eq!(s.user_templates.len(), 2);

    // Close the parked tab holding "grid-copy", then delete succeeds on the second press.
    s.close_command_palette();
    let parked_idx = (0..s.image_count())
        .find(|&i| {
            s.image_path(i)
                .and_then(|p| s.slug_of_user_board(p))
                .as_deref()
                == Some("grid-copy")
        })
        .unwrap();
    s.close_image(parked_idx);
    s.open_templates_mode();
    let idx = s
        .template_rows()
        .iter()
        .position(|r| r.kind == TemplateRowKind::Template("grid-copy".into()))
        .unwrap();
    s.command_palette.selected = idx;
    assert!(press(&mut s, alt_delete()));
    assert!(press(&mut s, alt_delete()));
    assert_eq!(s.user_templates.len(), 1);
    assert_eq!(s.user_templates[0].slug, "grid");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tab_cycles_all_four_palette_modes_including_templates() {
    let mut s = state();
    s.open_templates_mode();
    assert_eq!(s.command_palette.mode, PaletteMode::Templates);
    assert!(press(&mut s, plain(Key::Tab)));
    assert_eq!(s.command_palette.mode, PaletteMode::Styles);
}
