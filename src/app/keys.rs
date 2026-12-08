//! Keyboard shortcuts: every one goes through AppState::run with a Command, or a direct call
//! for things Command does not cover (the dialogs, AI prompt and modal-specific keys).
use super::command::{Command, Tool};
use super::{AppState, Modal};
use rune::{Key, KeyEvent, Tx};

const NUDGE: f32 = 1.0;
const NUDGE_FAST: f32 = 10.0;

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.gesture.is_some() {
        if matches!(ev.key, Key::Escape) {
            s.cancel_gesture();
        }
        return true;
    }
    // The Open and Save As dialog keeps its own keys while it is open.
    if s.modal == Modal::Files {
        return s.files_key(ev, tx);
    }
    // Escape leaves the tour before a canvas shortcut sees it; the tour never traps the
    // keyboard, so the real controls stay usable while it is open.
    if s.modal == Modal::None && s.guide.tour.is_some() && matches!(ev.key, Key::Escape) {
        s.skip_tour();
        return true;
    }
    if matches!(ev.key, Key::Escape) {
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
        if s.clear_image_tool() {
            return true;
        }
        match s.modal {
            Modal::Text => s.finish_text(true),
            Modal::Replay => s.close_replay(),
            Modal::Export => s.close_export(),
            Modal::Calibrate => s.close_calibration(),
            Modal::StampName => s.close_stamp_name(),
            Modal::InsertOptions => s.cancel_insert_options(),
            Modal::Timeline => s.close_timeline_edit(),
            Modal::Chart => s.close_chart_edit(),
            Modal::Tutorials if s.tutorials.selected.is_some() => s.tutorials.back(),
            Modal::Tutorials => s.close_tutorial_library(),
            Modal::Setup => s.close_setup_guide(),
            Modal::ConfirmDiscard => s.cancel_document_action(),
            Modal::Welcome => s.welcome_skip(),
            Modal::None if s.versions.preview.is_some() => s.end_preview(),
            Modal::None if s.presenting() => s.stop_presenting(tx),
            Modal::None if s.ai_panel.open => s.close_ai_panel(),
            Modal::None if s.working_jobs() > 0 => s.stop_newest_job(),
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
    // in the save, or in the unsaved-changes confirmation for New/Open.
    if s.modal == Modal::Text && matches!(ev.key, Key::Command('s' | 'n' | 'o')) {
        s.finish_text(false);
        if s.modal == Modal::Text {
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
    match &ev.key {
        Key::Command('z') if ev.mods.shift => {
            s.run(Command::Redo, tx);
            true
        }
        Key::Command('z') => {
            s.run(Command::Undo, tx);
            true
        }
        Key::Command('k') if ev.mods.alt => {
            s.run(Command::SaveStamp, tx);
            true
        }
        Key::Command('k') => {
            s.show_prompt(false);
            true
        }
        Key::Command('s') if ev.mods.alt => {
            s.save_version_now();
            true
        }
        Key::Command('s') if ev.mods.shift => {
            s.save_as(tx);
            true
        }
        Key::Command('s') => {
            s.save_drawing();
            true
        }
        Key::Command('0') => {
            s.run(Command::ZoomTo(1.0), tx);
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
        Key::Enter if s.crop_draft().is_some() => {
            s.apply_crop_draft();
            true
        }
        Key::Enter if ev.mods.cmd || ev.mods.ctrl => {
            s.show_prompt(true);
            true
        }
        Key::Delete | Key::Backspace => {
            s.run(Command::Delete, tx);
            true
        }
        Key::Text(c)
            if c.eq_ignore_ascii_case("c")
                && ev.mods.shift
                && !ev.mods.alt
                && !ev.mods.cmd
                && !ev.mods.ctrl =>
        {
            s.show_prompt(true);
            true
        }
        // Copy, cut, paste and duplicate. Plain Ctrl+V never reaches here in the real
        // windowed app (Rune reads the clipboard itself and calls the root paste hook), but
        // headless scripts and tests have no such interception, so it is handled the same way.
        Key::Command('c') if ev.mods.shift && (ev.mods.cmd || ev.mods.ctrl) => {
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
        Key::Tab => {
            s.run(
                Command::CycleSelection {
                    backward: ev.mods.shift,
                },
                tx,
            );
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
            s.run(Command::Nudge { dx, dy }, tx);
            true
        }
        // Shift turns the digit into a symbol that depends on the keyboard layout.
        Key::Text(c) if c == "!" || (c == "1" && ev.mods.shift) => {
            s.run(Command::Fit { selection: false }, tx);
            true
        }
        Key::Text(c) if matches!(c.as_str(), "@" | "\"") || (c == "2" && ev.mods.shift) => {
            s.run(Command::Fit { selection: true }, tx);
            true
        }
        Key::Text(c) if c == "r" => {
            s.run(Command::SelectTool(Tool::Rect), tx);
            s.run(Command::Insert, tx);
            true
        }
        Key::Text(c) if c == "o" || c == "c" => {
            s.run(Command::SelectTool(Tool::Ellipse), tx);
            s.run(Command::Insert, tx);
            true
        }
        Key::Text(c) if c == "g" => {
            s.run(Command::SelectTool(Tool::Diamond), tx);
            s.run(Command::Insert, tx);
            true
        }
        Key::Text(c) if c == "l" => {
            s.run(Command::SelectTool(Tool::Line), tx);
            true
        }
        Key::Text(c) if c == "p" || c == "d" => {
            s.run(Command::SelectTool(Tool::Pen), tx);
            true
        }
        Key::Text(c) if c == "m" => {
            s.run(Command::SelectTool(Tool::Highlighter), tx);
            true
        }
        Key::Text(c) if c == "e" => {
            s.run(Command::SelectTool(Tool::Eraser), tx);
            true
        }
        Key::Text(c) if c == "h" => {
            s.run(Command::SelectTool(Tool::Hand), tx);
            true
        }
        Key::Text(c) if c == "a" => {
            s.run(Command::SelectTool(Tool::Arrow), tx);
            true
        }
        Key::Text(c) if c == "v" => {
            s.run(Command::SelectTool(Tool::Select), tx);
            true
        }
        Key::Text(c) if c == "s" => {
            s.run(Command::SelectTool(Tool::Sticky), tx);
            s.run(Command::Insert, tx);
            true
        }
        Key::Text(c) if c == "f" => {
            s.run(Command::SelectTool(Tool::Frame), tx);
            s.run(Command::Insert, tx);
            true
        }
        // The backtick key, written by byte to avoid an unescaped backtick in this source file.
        Key::Text(c) if c.as_bytes() == [0x60] => {
            s.run(Command::SelectTool(Tool::Code), tx);
            s.run(Command::Insert, tx);
            true
        }
        Key::Text(c) if c == "i" => {
            s.run(Command::ImportImage, tx);
            true
        }
        Key::Text(c) if c == "n" => {
            s.run(Command::SelectTool(Tool::Pin), tx);
            true
        }
        Key::Text(c) if c == "k" && !ev.mods.cmd && !ev.mods.ctrl => {
            s.run(Command::SelectTool(Tool::Callout), tx);
            true
        }
        Key::Text(c) if c == "z" && !ev.mods.cmd && !ev.mods.ctrl => {
            s.run(Command::SelectTool(Tool::Region), tx);
            true
        }
        Key::Text(c) if c == "y" => {
            s.run(Command::SelectTool(Tool::Eyedropper), tx);
            true
        }
        Key::Text(c) if c == "q" => {
            s.run(Command::SelectTool(Tool::Laser), tx);
            true
        }
        Key::Text(c) if c == "t" => {
            s.run(Command::SelectTool(Tool::Text), tx);
            s.run(Command::OpenText, tx);
            true
        }
        Key::Text(c) if c == "u" => {
            s.run(Command::SelectTool(Tool::Ui), tx);
            s.modal = Modal::Picker;
            true
        }
        Key::Text(c) if c == "?" => {
            s.modal = Modal::Help;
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
            || self.renaming.as_ref().is_some_and(|(_, text)| text.focused)
            || self.stroke_hex.borrow().focused
            || self.fill_hex.borrow().focused
            || self.stamp_name.focused
            || self.settings_model.focused
            || self.settings_server.focused
            || self.tutorials.query.focused
    }

    /// The window gained or lost the keyboard. A Space released in another window never arrives
    /// here, so losing focus ends the pan it held.
    pub fn window_focus(&mut self, focused: bool) {
        if !focused {
            self.space_held = false;
            self.space_pan = None;
        }
    }

    /// A key was released. Releasing Space ends the pan it held. Returns whether it took the key.
    pub fn key_up(&mut self, ev: &KeyEvent) -> bool {
        if matches!(&ev.key, Key::Text(c) if c == " ") {
            self.space_held = false;
            self.space_pan = None;
            return true;
        }
        false
    }
}
