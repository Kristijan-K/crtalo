//! Keyboard shortcuts: every one goes through AppState::run with a Command, or a direct call
//! for things Command does not cover (the dialogs, AI prompt and modal-specific keys).
use super::action_registry::{UiAction, execute_ui};
use super::command::{Align2, Command, Tool};
use super::{AppState, ExportFormat, InsertKind, Modal, Popover};
use crate::boolean_ops::BooleanOp;
use crate::scene::{Brush, LaneOrientation};
use rune::{Key, KeyEvent, Tx};

const NUDGE: f32 = 1.0;
const NUDGE_FAST: f32 = 10.0;
const ZOOM_STEP: f32 = 1.2;

fn has_cmd(ev: &KeyEvent) -> bool {
    ev.mods.cmd || ev.mods.ctrl
}

fn unmodified(ev: &KeyEvent) -> bool {
    !ev.mods.shift && !ev.mods.alt && !has_cmd(ev)
}

fn shift_only(ev: &KeyEvent) -> bool {
    ev.mods.shift && !ev.mods.alt && !has_cmd(ev)
}

fn alt_only(ev: &KeyEvent) -> bool {
    ev.mods.alt && !ev.mods.shift && !has_cmd(ev)
}

fn alt_shift(ev: &KeyEvent) -> bool {
    ev.mods.alt && ev.mods.shift && !has_cmd(ev)
}

/// Shift+0 is 100%. Its symbol depends on the keyboard layout (")" on US, "=" on German), so the
/// physical key decides whenever the platform reports one; without one, the symbol alone is used.
fn shift_zero(ev: &KeyEvent, text: &str, tx: &Tx) -> bool {
    shift_only(ev)
        && match tx.physical_key() {
            Some(code) => matches!(code, rune::PhysicalKeyCode::Digit0),
            None => matches!(text, ")" | "0"),
        }
}

fn toggle_popover(s: &mut AppState, target: Popover, open: impl FnOnce(&mut AppState)) {
    if s.popover == Some(target) {
        s.popover = None;
    } else {
        open(s);
    }
}

fn diagram_menu_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.modal != Modal::None {
        return false;
    }
    if s.popover != Some(Popover::DiagramMenu) {
        s.uml.submenu_open = false;
        return false;
    }
    if s.uml.submenu_open {
        let Key::Text(c) = &ev.key else {
            return false;
        };
        if !unmodified(ev) {
            return false;
        }
        match c.as_str() {
            "c" => {
                s.popover = None;
                s.uml.submenu_open = false;
                s.insert("uml_class");
            }
            "s" => {
                s.popover = None;
                s.uml.submenu_open = false;
                s.insert_sequence_diagram();
            }
            "a" => {
                s.popover = None;
                s.uml.submenu_open = false;
                s.open_shapes_panel_pack("uml");
            }
            "y" | "b" => s.uml.submenu_open = false,
            _ => return false,
        }
        return true;
    }
    if matches!(&ev.key, Key::Text(c) if c.as_bytes() == [0x60]) && !ev.mods.alt && !has_cmd(ev) {
        s.popover = None;
        s.insert("code");
        return true;
    }
    let Key::Text(c) = &ev.key else {
        return false;
    };
    if !unmodified(ev) {
        return false;
    }
    match c.as_str() {
        "/" => s.popover = None,
        "h" => s.configure_insert(InsertKind::Lanes(LaneOrientation::Horizontal)),
        "v" => s.configure_insert(InsertKind::Lanes(LaneOrientation::Vertical)),
        "d" => {
            s.popover = None;
            s.insert("database");
        }
        "e" => s.configure_insert(InsertKind::Erd),
        "t" => s.configure_insert(InsertKind::Table),
        "l" => s.configure_insert(InsertKind::Timeline),
        "c" => {
            s.popover = None;
            s.insert_chart();
        }
        "m" => {
            s.popover = None;
            s.insert_markdown();
        }
        "g" => {
            s.popover = None;
            s.insert("diagram");
        }
        "y" => s.uml.submenu_open = true,
        "s" => {
            s.popover = None;
            s.open_shapes_panel();
        }
        "i" => {
            s.popover = None;
            s.run(Command::ImportImage, tx);
        }
        _ => return false,
    }
    true
}

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.note_flow_activity();
    if s.gesture.is_some() {
        if matches!(ev.key, Key::Escape) {
            s.cancel_gesture();
        } else {
            s.update_gesture_mods(ev.mods);
        }
        return true;
    }
    // The Open and Save As dialog keeps its own keys while it is open.
    if s.modal == Modal::Files {
        return s.files_key(ev, tx);
    }
    // Smart Import keeps the keyboard while it is open: Escape backs out or cancels, Enter runs its
    // primary action when that is enabled, and the drawing's shortcuts never see the rest.
    if s.modal == Modal::DocImport {
        if matches!(ev.key, Key::Escape) {
            s.doc_import_escape();
            return true;
        }
        if matches!(ev.key, Key::Enter) && !has_cmd(ev) {
            return s.doc_import_primary();
        }
        // Typing and editing keys fall through to the range and instruction fields; every other key stops here.
        let editing = matches!(
            ev.key,
            Key::Text(_)
                | Key::Backspace
                | Key::Delete
                | Key::Left
                | Key::Right
                | Key::Home
                | Key::End
        );
        return !editing || has_cmd(ev);
    }
    // The command palette keeps its own keys while it is open: navigation, modes, and
    // typing into its fields (which fall through when palette_key returns false).
    if s.modal == Modal::CommandPalette {
        return s.palette_key(ev, tx);
    }
    if s.modal == Modal::LinkEditor {
        if matches!(ev.key, Key::Escape) {
            s.close_link_editor();
            return true;
        }
        if matches!(ev.key, Key::Enter) && !has_cmd(ev) {
            s.save_link_editor();
            return true;
        }
        return false;
    }
    if s.modal == Modal::ConfirmOpenLink {
        if matches!(ev.key, Key::Escape) {
            s.cancel_open_link();
            return true;
        }
        if matches!(ev.key, Key::Enter) && !has_cmd(ev) {
            s.confirm_open_link(tx);
            return true;
        }
        return true;
    }
    // Escape leaves the tour before a canvas shortcut sees it; the tour never traps the
    // keyboard, so the real controls stay usable while it is open.
    if s.modal == Modal::None
        && s.guide.tour.is_some()
        && matches!(ev.key, Key::Escape)
        && !shift_only(ev)
    {
        s.skip_tour();
        return true;
    }
    if matches!(ev.key, Key::Escape) {
        // Plain Escape never cancels AI jobs so habitual Escape presses while drawing or
        // deselecting cannot kill a running job; Shift+Escape stops the newest working job.
        if shift_only(ev) && s.modal == Modal::None && !s.presenting() {
            if s.working_jobs() > 0 {
                s.stop_newest_job();
            }
            return true;
        }
        if s.paste_choice.take().is_some() {
            return true;
        }
        // Escape first clears suggested scenes, leaving the drawing as it was.
        if s.discard_scene_suggestions() {
            return true;
        }
        // Esc first ends a connector a click started, leaving the document as it was.
        if s.cancel_connector() {
            return true;
        }
        if s.cancel_armed_stencil() {
            s.status.clear();
            return true;
        }
        if s.clear_image_tool() {
            return true;
        }
        if s.modal == Modal::None && s.popover.is_none() && s.clear_diagram_inner() {
            return true;
        }
        if s.modal == Modal::None && s.popover.is_none() && s.cancel_sequence_add() {
            return true;
        }
        // Escape closes the inspector before the AI panel and the region, once
        // dialogs and presentations (handled below) are out of the way.
        if s.modal == Modal::None
            && s.popover.is_none()
            && s.versions.preview.is_none()
            && !s.presenting()
            && s.close_inspect_panel()
        {
            return true;
        }
        match s.modal {
            Modal::Text => s.finish_text(true),
            Modal::Replay => s.close_replay(),
            Modal::Export => s.close_export(),
            Modal::Calibrate => s.close_calibration(),
            Modal::StampName => s.close_stamp_name(),
            Modal::StampPalette => s.close_stamp_palette(),
            Modal::InsertOptions => s.cancel_insert_options(),
            Modal::Timeline => s.close_timeline_edit(),
            Modal::Chart => s.close_chart_edit(),
            Modal::Table => s.finish_table_edit(true),
            Modal::SceneFlows => s.close_scene_flows(),
            Modal::Tutorials if s.tutorials.selected.is_some() => s.tutorials.back(),
            Modal::Tutorials => s.close_tutorial_library(),
            // Escape first closes the expanded model picker, then the guide.
            Modal::Setup if s.model_picker_open => s.setup_toggle_model_picker(),
            Modal::Setup => s.close_setup_guide(),
            Modal::ConfirmDiscard => s.cancel_document_action(),
            Modal::CopyChoice => s.stay_in_live_session(),
            Modal::DiscardEdits => s.keep_reviewing(),
            Modal::DropChoice => s.cancel_dropped_drawing(),
            Modal::ShareChoice | Modal::PersistentLink | Modal::LiveConnections => {
                s.modal = Modal::None
            }
            Modal::Welcome => s.welcome_skip(),
            Modal::None if s.popover.take().is_some() => {
                s.shapes_panel.query.focused = false;
                s.shapes_panel.manager_open = false;
                s.shapes_panel.replace_mode = false;
            }
            Modal::None if s.merge.as_ref().is_some_and(|r| r.edit.is_some()) => {
                s.merge_cancel_edit()
            }
            Modal::None if s.merge.as_ref().is_some_and(|r| r.compare_hunk.is_some()) => {
                s.merge_close_compare()
            }
            Modal::None if s.merge.is_some() => s.request_cancel_merge(),
            Modal::None if s.versions.preview.is_some() => s.end_preview(),
            // Escape first drops a layout preview, then closes its panel.
            Modal::None if s.layoutui.open && s.layoutui.preview_doc.is_some() => {
                s.discard_layout_preview()
            }
            Modal::None if s.layoutui.open => s.close_auto_layout(),
            Modal::None if s.presenting() => s.stop_presenting(tx),
            Modal::None if s.automation.open => s.close_automation_panel(),
            // Escape first drops the Ask model picker, then closes the panel.
            Modal::None if s.ai_panel.open && s.ai_panel.ask_picker_open => {
                s.ai_panel.ask_picker_open = false;
                s.ai_panel.ask_search = rune::TextEdit::new("");
            }
            Modal::None if s.ai_panel.open => s.close_ai_panel(),
            Modal::None if s.region.is_some() => s.clear_region(),
            // Escape deselects first and keeps the tool, so a line or arrow tool can go on drawing;
            // with nothing selected it returns to the Select tool.
            Modal::None if !s.selected.is_empty() => s.selected.clear(),
            Modal::None if s.tool != Tool::Select => s.run(Command::SelectTool(Tool::Select), tx),
            Modal::None => {}
            _ => {
                s.modal = Modal::None;
                s.prompt.focused = false;
                tx.blur();
            }
        }
        return true;
    }
    // The replay is read-only: only its own keys reach the app while it is open.
    if s.modal == Modal::Replay {
        match &ev.key {
            Key::Text(c) if c == " " => s.toggle_replay(),
            Key::Text(c) if c == "]" => s.step_scene(1),
            Key::Text(c) if c == "[" => s.step_scene(-1),
            Key::Text(c) => {
                if let Some(number) = c.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) {
                    s.jump_to_scene(number - 1);
                }
            }
            _ => {}
        }
        return true;
    }
    if s.modal == Modal::Picker
        && let Key::Text(c) = &ev.key
    {
        let kind = match c.as_str() {
            "b" => Some("ui_button"),
            "i" => Some("ui_input"),
            "k" => Some("ui_card"),
            "n" => Some("ui_navbar"),
            "m" => Some("ui_modal"),
            _ => None,
        };
        if let Some(kind) = kind {
            s.modal = Modal::None;
            s.insert(kind);
            return true;
        }
    }
    // Finish a label before a document command so the visible text is included
    // in the save, or retained with its drawing when opening another.
    if s.modal == Modal::Text && matches!(ev.key, Key::Command('s' | 'n' | 'o')) {
        s.finish_text(false);
        if s.modal == Modal::Text {
            return true;
        }
    }
    if s.modal == Modal::Table && matches!(ev.key, Key::Command('s' | 'n' | 'o')) {
        s.finish_table_edit(false);
        if s.modal == Modal::Table {
            return true;
        }
    }
    if s.modal != Modal::None {
        return false;
    }
    // While presenting, every key stays in the presentation: navigation, replay and the laser.
    if s.presenting() {
        return s.present_key(ev);
    }
    // Space held pans on a drag. Space typed into a text field is still a space.
    if matches!(&ev.key, Key::Text(c) if c == " ")
        && !ev.mods.cmd
        && !ev.mods.ctrl
        && !s.text_focused()
    {
        s.space_held = true;
        return true;
    }
    // Typing in the AI prompt belongs to its text field, not to the canvas shortcuts.
    if s.ai_panel.open && (s.prompt.focused || s.ai_panel.follow_up.focused) {
        return false;
    }
    // Typing in the Automation panel (script, library, search, recipe form) likewise.
    if s.automation.open && s.automation_text_focused() {
        return false;
    }
    // Handle modified Tab before plain Tab can cycle the canvas selection.
    let image_action = match ev.key {
        Key::Tab if has_cmd(ev) && !ev.mods.alt => Some(if ev.mods.shift {
            UiAction::PreviousImage
        } else {
            UiAction::NextImage
        }),
        Key::Command(digit @ '1'..='9') if !ev.mods.alt && !ev.mods.shift => {
            Some(UiAction::SwitchImage(digit as usize - '1' as usize))
        }
        Key::Command('w') if !ev.mods.alt && !ev.mods.shift => Some(UiAction::CloseImage),
        _ => None,
    };
    if let Some(action) = image_action {
        if s.text_focused() {
            return false;
        }
        execute_ui(s, action, tx);
        return true;
    }
    if diagram_menu_key(s, ev, tx) {
        return true;
    }
    match &ev.key {
        Key::Command('z') if ev.mods.shift => {
            s.run(Command::Redo, tx);
            true
        }
        Key::Command('z') => {
            s.run(Command::Undo, tx);
            true
        }
        Key::Command('y') if !ev.mods.alt && !ev.mods.shift => {
            s.run(Command::Redo, tx);
            true
        }
        Key::Command('k') if ev.mods.alt => {
            s.run(Command::SaveStamp, tx);
            true
        }
        Key::Command('k') => {
            s.show_prompt();
            true
        }
        Key::Command('p') if ev.mods.shift && !ev.mods.alt => {
            s.toggle_command_palette();
            true
        }
        Key::Command('f') if !ev.mods.alt && !ev.mods.shift => {
            s.open_find_mode();
            true
        }
        Key::Command('a') if ev.mods.alt && !ev.mods.shift => {
            // While the Automation UI is hidden there is no editor entry point at all:
            // Ctrl+Alt+A neither opens the panel nor falls through to select-all.
            if crate::app::automation::SHOW_AUTOMATION_UI {
                s.run(Command::ToggleAutomation, tx);
            }
            true
        }
        // Ctrl+Alt+Shift+S is left unbound, so it neither saves nor opens Save As.
        Key::Command('s') if ev.mods.alt && !ev.mods.shift => {
            s.save_version_now();
            true
        }
        Key::Command('s') if ev.mods.shift && !ev.mods.alt => {
            s.save_as(tx);
            true
        }
        Key::Command('s') if !ev.mods.alt && !ev.mods.shift => {
            s.save_drawing();
            true
        }
        Key::Command('0') => {
            s.run(Command::ZoomTo(1.0), tx);
            true
        }
        Key::Command('=' | '+') if !ev.mods.alt => {
            s.run(Command::ZoomBy(ZOOM_STEP), tx);
            true
        }
        Key::Command('-') if !ev.mods.alt && !ev.mods.shift => {
            s.run(Command::ZoomBy(1.0 / ZOOM_STEP), tx);
            true
        }
        Key::Command(',') if !ev.mods.alt && !ev.mods.shift => {
            s.popover = None;
            s.open_settings();
            true
        }
        Key::Command('n') => {
            s.new_document();
            true
        }
        Key::Command('o') => {
            s.open_file(tx);
            true
        }
        Key::Command('r') if !ev.mods.alt && !ev.mods.shift => {
            s.popover = None;
            s.open_replay();
            true
        }
        Key::Command('l') if !ev.mods.shift && !ev.mods.alt => {
            s.run(Command::EditLink, tx);
            true
        }
        Key::Enter if has_cmd(ev) && !ev.mods.shift && !ev.mods.alt && s.can_open_link() => {
            s.run(Command::OpenLink, tx);
            true
        }
        Key::Command('l') if ev.mods.shift && !ev.mods.alt => {
            let any_unlocked = s.selected.iter().any(|id| {
                s.store
                    .document
                    .elements
                    .iter()
                    .any(|e| &e.id == id && !e.locked)
            });
            s.run(
                if any_unlocked {
                    Command::Lock
                } else {
                    Command::Unlock
                },
                tx,
            );
            true
        }
        Key::Command('h') if ev.mods.alt && !ev.mods.shift => {
            s.run(Command::MatchHeight, tx);
            true
        }
        Key::Command('h') if ev.mods.shift && !ev.mods.alt => {
            let any_visible = s.selected.iter().any(|id| {
                s.store
                    .document
                    .elements
                    .iter()
                    .any(|e| &e.id == id && !e.hidden)
            });
            s.run(
                if any_visible {
                    Command::Hide
                } else {
                    Command::Show
                },
                tx,
            );
            true
        }
        Key::Command('h') if !ev.mods.alt && !ev.mods.shift => {
            s.popover = None;
            s.open_history();
            true
        }
        Key::Command('w') if ev.mods.alt && !ev.mods.shift => {
            s.run(Command::MatchWidth, tx);
            true
        }
        Key::Command('m') if ev.mods.alt && !ev.mods.shift => {
            s.run(Command::MatchSize, tx);
            true
        }
        Key::Command('m') if ev.mods.alt && ev.mods.shift => {
            s.run(Command::CreateComponent, tx);
            true
        }
        Key::Command('u') if ev.mods.alt && ev.mods.shift => {
            s.run(Command::UpdateComponents, tx);
            true
        }
        Key::Command('a') if ev.mods.alt && ev.mods.shift => {
            s.run(Command::UpdateAllComponents, tx);
            true
        }
        Key::Command('d') if ev.mods.alt && ev.mods.shift => {
            s.run(Command::DetachComponent, tx);
            true
        }
        Key::Command('l') if ev.mods.alt && ev.mods.shift => {
            s.run(Command::ComponentLibrary, tx);
            true
        }
        Key::Enter if ev.mods.alt && ev.mods.shift && !has_cmd(ev) => {
            s.run(Command::InsertLane { after: false }, tx);
            true
        }
        Key::Enter if ev.mods.alt && !has_cmd(ev) => {
            s.run(Command::InsertLane { after: true }, tx);
            true
        }
        Key::Enter if s.crop_draft().is_some() => {
            s.apply_crop_draft();
            true
        }
        Key::Enter if unmodified(ev) => {
            if s.can(&Command::EditPinNote) {
                s.run(Command::EditPinNote, tx);
                true
            } else if s.can(&Command::EditSource) {
                s.run(Command::EditSource, tx);
                true
            } else {
                s.edit_selected_label()
            }
        }
        Key::Delete | Key::Backspace if ev.mods.shift => {
            s.delete_selected_shell_only();
            true
        }
        Key::Delete | Key::Backspace => {
            s.run(Command::Delete, tx);
            true
        }
        // Copy, cut, paste and duplicate. Plain Ctrl+V never reaches here in the real
        // windowed app (Rune reads the clipboard itself and calls the root paste hook), but
        // headless scripts and tests have no such interception, so it is handled the same way.
        Key::Command('c') if ev.mods.shift && has_cmd(ev) => {
            super::annotate::copy_as_png(s, tx);
            true
        }
        Key::Command('c') if ev.mods.alt => {
            s.run(Command::CopyStyle, tx);
            true
        }
        Key::Command('c') => {
            s.run(Command::Copy, tx);
            true
        }
        Key::Command('x') => {
            s.run(Command::Cut, tx);
            true
        }
        Key::Command('v') if ev.mods.alt => {
            s.run(Command::PasteStyle, tx);
            true
        }
        Key::Command('v') if ev.mods.shift => {
            s.run(Command::PasteInPlace, tx);
            true
        }
        Key::Command('v') => {
            s.run(Command::Paste, tx);
            true
        }
        Key::Command('d') => {
            s.run(Command::Duplicate, tx);
            true
        }
        Key::Command('e') if ev.mods.shift && !ev.mods.alt => {
            s.popover = None;
            s.open_export(ExportFormat::Png);
            true
        }
        Key::Command('e') => {
            s.run(Command::EditSource, tx);
            true
        }
        Key::Command('a') => {
            s.run(Command::SelectAll, tx);
            true
        }
        Key::Command('g') if ev.mods.shift => {
            s.run(Command::Ungroup, tx);
            true
        }
        Key::Command('g') => {
            s.run(Command::Group, tx);
            true
        }
        Key::Command(']') if ev.mods.shift => {
            s.run(Command::BringToFront, tx);
            true
        }
        Key::Command(']') => {
            s.run(Command::BringForward, tx);
            true
        }
        Key::Command('[') if ev.mods.shift => {
            s.run(Command::SendToBack, tx);
            true
        }
        Key::Command('[') => {
            s.run(Command::SendBackward, tx);
            true
        }
        // A US layout types Ctrl+Shift+] and Ctrl+Shift+[ as } and {.
        Key::Command('}') if !ev.mods.alt => {
            s.run(Command::BringToFront, tx);
            true
        }
        Key::Command('{') if !ev.mods.alt => {
            s.run(Command::SendToBack, tx);
            true
        }
        Key::Tab => {
            s.run(
                Command::CycleSelection {
                    backward: ev.mods.shift,
                },
                tx,
            );
            true
        }
        Key::Left | Key::Right | Key::Up | Key::Down if alt_only(ev) => {
            if s.selected.len() == 1 {
                let later = matches!(ev.key, Key::Right | Key::Down);
                if s.can(&Command::MoveLane { later }) {
                    s.run(Command::MoveLane { later }, tx);
                    return true;
                }
            }
            let align = match ev.key {
                Key::Left => Align2::Left,
                Key::Right => Align2::Right,
                Key::Up => Align2::Top,
                _ => Align2::Bottom,
            };
            s.run(Command::Align(align), tx);
            true
        }
        Key::Left | Key::Right | Key::Up | Key::Down if !s.selected.is_empty() => {
            let step = if ev.mods.shift { NUDGE_FAST } else { NUDGE };
            let (dx, dy) = match ev.key {
                Key::Left => (-step, 0.0),
                Key::Right => (step, 0.0),
                Key::Up => (0.0, -step),
                _ => (0.0, step),
            };
            if s.nudge_diagram_node(dx, dy) {
                return true;
            }
            s.run(Command::Nudge { dx, dy }, tx);
            true
        }
        // Fallback when Ctrl+, / Ctrl+= / Ctrl+- arrive as Key::Text with a command modifier.
        Key::Text(c) if c == "," && has_cmd(ev) && !ev.mods.alt && !ev.mods.shift => {
            s.popover = None;
            s.open_settings();
            true
        }
        Key::Text(c) if shift_zero(ev, c, tx) => {
            s.run(Command::ZoomTo(1.0), tx);
            true
        }
        Key::Text(c) if matches!(c.as_str(), "=" | "+") && !ev.mods.alt => {
            s.run(Command::ZoomBy(ZOOM_STEP), tx);
            true
        }
        Key::Text(c) if c == "-" && !ev.mods.alt && !ev.mods.shift => {
            s.run(Command::ZoomBy(1.0 / ZOOM_STEP), tx);
            true
        }
        // Shift turns the digit into a symbol that depends on the keyboard layout.
        Key::Text(c)
            if (c == "!" || (c == "1" && ev.mods.shift)) && !ev.mods.alt && !has_cmd(ev) =>
        {
            s.run(Command::Fit { selection: false }, tx);
            true
        }
        Key::Text(c)
            if (c == "@"
                || (c == "\""
                    && matches!(tx.physical_key(), Some(rune::PhysicalKeyCode::Digit2)))
                || (c == "2" && ev.mods.shift))
                && !ev.mods.alt
                && !has_cmd(ev) =>
        {
            s.run(Command::Fit { selection: true }, tx);
            true
        }
        Key::Text(c) if shift_only(ev) => match c.to_ascii_lowercase().as_str() {
            "d" => {
                s.popover = None;
                s.insert("database");
                true
            }
            "e" => {
                s.configure_insert(InsertKind::Erd);
                true
            }
            "t" => {
                s.configure_insert(InsertKind::Table);
                true
            }
            "m" => {
                s.popover = None;
                s.insert_markdown();
                true
            }
            "h" => {
                s.run(Command::FlipHorizontal, tx);
                true
            }
            "v" => {
                s.run(Command::FlipVertical, tx);
                true
            }
            "l" => {
                s.layers_panel = !s.layers_panel;
                true
            }
            "s" => {
                s.popover = None;
                s.open_shapes_panel();
                true
            }
            "x" => {
                s.toggle_scenes_layer();
                true
            }
            "g" => {
                s.popover = None;
                s.insert("diagram");
                true
            }
            "u" => {
                s.popover = Some(Popover::DiagramMenu);
                s.uml.submenu_open = true;
                true
            }
            _ => false,
        },
        Key::Text(c) if alt_shift(ev) => match c.to_ascii_lowercase().as_str() {
            "c" => {
                s.run(Command::ChartThis, tx);
                true
            }
            "h" => {
                s.run(Command::Align(Align2::CenterH), tx);
                true
            }
            "v" => {
                s.run(Command::Align(Align2::CenterV), tx);
                true
            }
            "l" => {
                s.run(Command::ToggleAutoLayout, tx);
                true
            }
            "r" => {
                s.run(Command::RerouteConnectors, tx);
                true
            }
            "x" => {
                s.run(Command::DistributeHorizontal, tx);
                true
            }
            "y" => {
                s.run(Command::DistributeVertical, tx);
                true
            }
            "u" => {
                s.run(Command::Boolean(BooleanOp::Union), tx);
                true
            }
            "i" => {
                s.run(Command::Boolean(BooleanOp::Intersect), tx);
                true
            }
            "s" => {
                s.run(Command::Boolean(BooleanOp::Subtract), tx);
                true
            }
            "o" => {
                s.run(Command::Boolean(BooleanOp::Xor), tx);
                true
            }
            "n" => {
                s.run(Command::ToggleSmartSnap, tx);
                true
            }
            "g" => {
                s.run(Command::ToggleHoldToShape, tx);
                true
            }
            _ => false,
        },
        Key::Text(c) if alt_only(ev) => match c.to_ascii_lowercase().as_str() {
            "h" => {
                s.configure_insert(InsertKind::Lanes(LaneOrientation::Horizontal));
                true
            }
            "v" => {
                s.configure_insert(InsertKind::Lanes(LaneOrientation::Vertical));
                true
            }
            "t" => {
                s.configure_insert(InsertKind::Timeline);
                true
            }
            "c" => {
                s.popover = None;
                s.insert_chart();
                true
            }
            "f" => {
                toggle_popover(s, Popover::FileMenu, AppState::open_file_menu);
                true
            }
            "m" => {
                s.run(Command::ToggleMinimap, tx);
                true
            }
            "i" => {
                s.popover = None;
                s.run(Command::ToggleInspect, tx);
                true
            }
            "j" if s.inspect.open => {
                s.run(Command::InspectNext, tx);
                true
            }
            "k" if s.inspect.open => {
                s.run(Command::InspectPrev, tx);
                true
            }
            "d" => {
                if !s.changes.is_empty() {
                    s.toggle_changes();
                    true
                } else {
                    false
                }
            }
            "n" => {
                s.run(Command::RenumberPins, tx);
                true
            }
            "x" => {
                s.run(Command::StopTracing, tx);
                true
            }
            _ => false,
        },
        // The backtick key, written by byte to avoid an unescaped backtick in this source file.
        Key::Text(c) if c.as_bytes() == [0x60] && !ev.mods.alt && !has_cmd(ev) => {
            s.run(Command::SelectTool(Tool::Code), tx);
            s.run(Command::Insert, tx);
            true
        }
        Key::Text(c) if c == "?" && !ev.mods.alt && !has_cmd(ev) => {
            if s.modal == Modal::None {
                s.open_help();
            } else {
                s.modal = Modal::Help;
            }
            true
        }
        Key::Text(c) if unmodified(ev) => match c.as_str() {
            "r" => {
                s.run(Command::SelectTool(Tool::Rect), tx);
                s.run(Command::Insert, tx);
                true
            }
            "o" | "c" => {
                s.run(Command::SelectTool(Tool::Ellipse), tx);
                s.run(Command::Insert, tx);
                true
            }
            "g" => {
                s.run(Command::SelectTool(Tool::Diamond), tx);
                s.run(Command::Insert, tx);
                true
            }
            "u" => {
                s.run(Command::SelectTool(Tool::Triangle), tx);
                s.run(Command::Insert, tx);
                true
            }
            "l" => {
                s.run(Command::SelectTool(Tool::Line), tx);
                true
            }
            "p" | "d" => {
                s.run(Command::SelectTool(Tool::Pen), tx);
                true
            }
            "m" => {
                s.run(Command::SelectTool(Tool::Highlighter), tx);
                true
            }
            "e" => {
                s.run(Command::SelectTool(Tool::Eraser), tx);
                true
            }
            "h" => {
                s.run(Command::SelectTool(Tool::Hand), tx);
                true
            }
            "a" => {
                s.run(Command::SelectTool(Tool::Arrow), tx);
                true
            }
            "v" => {
                s.run(Command::SelectTool(Tool::Select), tx);
                true
            }
            "s" => {
                s.run(Command::SelectTool(Tool::Sticky), tx);
                s.run(Command::Insert, tx);
                true
            }
            "f" => {
                s.run(Command::SelectTool(Tool::Frame), tx);
                s.run(Command::Insert, tx);
                true
            }
            "i" => {
                s.run(Command::ImportImage, tx);
                true
            }
            "n" => {
                s.run(Command::SelectTool(Tool::Pin), tx);
                true
            }
            "k" => {
                s.run(Command::SelectTool(Tool::Callout), tx);
                true
            }
            "z" => {
                s.run(Command::SelectTool(Tool::Region), tx);
                true
            }
            "y" => {
                s.run(Command::SelectTool(Tool::Eyedropper), tx);
                true
            }
            "q" => {
                s.run(Command::SelectTool(Tool::Laser), tx);
                true
            }
            "x" => {
                s.run(Command::SelectTool(Tool::Scene), tx);
                true
            }
            "b" => {
                toggle_popover(s, Popover::Stamps, AppState::open_stamps);
                true
            }
            "/" => {
                toggle_popover(s, Popover::DiagramMenu, |s| {
                    s.popover = Some(Popover::DiagramMenu);
                    s.uml.submenu_open = false;
                });
                if s.popover != Some(Popover::DiagramMenu) {
                    s.uml.submenu_open = false;
                }
                true
            }
            "[" => {
                s.step_width(-1.0);
                true
            }
            "]" => {
                s.step_width(1.0);
                true
            }
            "1" => {
                s.set_brush(Brush::Pencil);
                true
            }
            "2" => {
                s.set_brush(Brush::Ink);
                true
            }
            "3" => {
                s.set_brush(Brush::Marker);
                true
            }
            "t" => {
                s.run(Command::SelectTool(Tool::Text), tx);
                s.run(Command::OpenText, tx);
                true
            }
            _ => false,
        },
        Key::Function(1) if unmodified(ev) => {
            s.open_tutorial_library();
            true
        }
        Key::Function(5) => {
            if ev.mods.shift {
                s.start_presenting_from_selection(tx);
            } else {
                s.start_presenting(tx);
            }
            true
        }
        _ => false,
    }
}

impl AppState {
    /// Whether a text field has the keyboard, so that Space types a space instead of panning.
    pub(super) fn text_focused(&self) -> bool {
        (self.ai_panel.open && (self.prompt.focused || self.ai_panel.follow_up.focused))
            || self.edit.focused
            || self.table_edit.cell_text.focused
            || self.renaming.as_ref().is_some_and(|(_, text)| text.focused)
            || self.stroke_hex.borrow().focused
            || self.fill_hex.borrow().focused
            || self.flow_hex.borrow().focused
            || self.stamp_name.focused
            || self
                .stamp_palette_edit
                .iter()
                .any(|(name, colour)| name.focused || colour.focused)
            || self.stamp_hex.borrow().focused
            || self.layoutui.h_gap_text.focused
            || self.layoutui.v_gap_text.focused
            || self.settings_model.focused
            || self.settings_server.focused
            || self.tutorials.query.focused
            || self.command_palette.query.focused
            || self.command_palette.replace.focused
            || self.command_palette.template_name.focused
            || (self.popover == Some(Popover::Shapes) && self.shapes_panel.query.focused)
            || self.automation_text_focused()
    }

    /// The window gained or lost the keyboard. A Space released in another window never arrives
    /// here, so losing focus ends the pan it held.
    pub fn window_focus(&mut self, focused: bool) {
        if !focused {
            self.space_held = false;
            self.space_pan = None;
            self.minimap_dragging = false;
            self.end_stylus_on_focus_loss();
        }
    }

    /// A key was released. Releasing Space ends the pan it held. Returns whether it took the key.
    pub fn key_up(&mut self, ev: &KeyEvent) -> bool {
        self.note_flow_activity();
        if self.gesture.is_some() {
            self.update_gesture_mods(ev.mods);
        }
        if matches!(&ev.key, Key::Text(c) if c == " ") {
            self.space_held = false;
            self.space_pan = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    fn press(s: &mut AppState, key: Key, shift: bool) -> bool {
        on_key(
            s,
            &KeyEvent {
                key,
                mods: rune::Mods {
                    cmd: true,
                    shift,
                    ..Default::default()
                },
            },
            &mut Tx::default(),
        )
    }

    #[test]
    fn image_keys_wrap_jump_and_close_the_active_image() {
        let mut s = crate::app::tests::state();
        s.new_document();
        assert_eq!((s.image_count(), s.active_image()), (2, 1));
        assert!(press(&mut s, Key::Tab, false));
        assert_eq!(s.active_image(), 0);
        assert!(press(&mut s, Key::Tab, true));
        assert_eq!(s.active_image(), 1);
        s.new_document();
        assert!(press(&mut s, Key::Tab, true));
        assert_eq!(s.active_image(), 1);
        assert!(press(&mut s, Key::Command('1'), false));
        assert_eq!(s.active_image(), 0);
        assert!(press(&mut s, Key::Command('9'), false));
        assert_eq!(s.active_image(), 0);
        assert!(press(&mut s, Key::Command('w'), false));
        assert_eq!(s.image_count(), 2);
    }

    #[test]
    fn image_keys_leave_dialogs_and_focused_fields_alone() {
        let mut s = crate::app::tests::state();
        s.new_document();
        for modal in [Modal::Text, Modal::None] {
            s.modal = modal;
            s.edit.focused = modal == Modal::None;
            for key in [Key::Tab, Key::Command('1'), Key::Command('w')] {
                assert!(!press(&mut s, key, false));
                assert_eq!((s.image_count(), s.active_image()), (2, 1));
            }
        }
    }
}
