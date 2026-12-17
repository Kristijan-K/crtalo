//! Tests for template boards: creating a blank template board, opening a new drawing
//! from a template (Alt+N), editing (Alt+E), duplicating (Alt+D), deleting (Alt+Delete),
//! the template board bottom bar, and tab fit-on-open.
use super::*;
use crate::app::command_palette::{PaletteMode, TemplateRowKind};
use crate::app::tests::{rect_at, state};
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
        Some((
            "wireframe-starter".into(),
            "Wireframe Starter".into(),
            false
        ))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_template_board_updates_user_templates_and_bar_status() {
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
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn alt_n_opens_new_untitled_drawing_from_template_and_fits_in_second_tab() {
    let dir = temp_dir("alt-n");
    let mut s = state();
    s.template_dir = Some(dir.clone());
    s.fits_opened_drawings = true;
    s.canvas_size = [1200.0, 800.0];

    // Put an element on tab 1 so tab 2 opens as a new tab rather than replacing the blank start.
    let mut first_doc = s.store.document.clone();
    first_doc.elements.push(rect_at("existing", 0.0, 0.0));
    s.commit(first_doc);

    s.open_templates_mode();
    // Row 0 is Flowchart (built-in).
    assert!(press(&mut s, alt('n')));
    assert!(!s.palette_open());
    assert_eq!(s.image_count(), 2);
    assert_eq!(s.active_image(), 1);
    assert!(s.file.is_none(), "new drawing from template is untitled");
    assert!(s.persistence.is_none());
    assert!(!s.store.document.elements.is_empty());
    assert!(
        !s.fit_pending,
        "entered_image applies pending fit immediately when canvas_size is known"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn alt_e_alt_d_and_alt_delete_manage_templates() {
    let dir = temp_dir("manage");
    let mut s = state();
    s.template_dir = Some(dir.clone());
    s.open_templates_mode();

    // Built-in cannot be edited directly.
    assert!(press(&mut s, alt('e')));
    assert!(
        s.command_palette
            .status
            .as_deref()
            .unwrap_or("")
            .contains("Alt+D")
    );

    // Alt+D duplicates built-in Flowchart into My templates and opens its board.
    assert!(press(&mut s, alt('d')));
    assert!(!s.palette_open());
    assert_eq!(s.user_templates.len(), 1);
    assert_eq!(s.user_templates[0].name, "Flowchart copy");
    assert!(s.poll_template_board());
    assert_eq!(
        s.template_bar.board,
        Some(("flowchart-copy".into(), "Flowchart copy".into(), false))
    );

    // Trying to delete the currently open template board is refused on the second press.
    s.open_templates_mode();
    let idx = s
        .template_rows()
        .iter()
        .position(|r| r.kind == TemplateRowKind::User("flowchart-copy".into()))
        .unwrap();
    s.command_palette.selected = idx;
    assert!(press(&mut s, alt_delete()));
    assert!(
        s.command_palette
            .status
            .as_deref()
            .unwrap_or("")
            .contains("Press Alt+Delete again")
    );
    assert!(press(&mut s, alt_delete()));
    assert!(
        s.command_palette
            .status
            .as_deref()
            .unwrap_or("")
            .contains("open in this window")
    );
    assert_eq!(s.user_templates.len(), 1);

    // Switch back to a blank drawing, then delete succeeds on the second press.
    s.close_command_palette();
    s.request_document_action(DocumentAction::New);
    s.open_templates_mode();
    let idx = s
        .template_rows()
        .iter()
        .position(|r| r.kind == TemplateRowKind::User("flowchart-copy".into()))
        .unwrap();
    s.command_palette.selected = idx;
    assert!(press(&mut s, alt_delete()));
    assert!(press(&mut s, alt_delete()));
    assert!(s.user_templates.is_empty());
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
