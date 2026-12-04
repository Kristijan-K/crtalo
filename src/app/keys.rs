//! Keyboard shortcuts.
use super::{AppState, Command, Modal, Tool};
use rune::{Key, KeyEvent, Tx};

pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.gesture.is_some() {
        if matches!(ev.key, Key::Escape) {
            s.cancel_gesture();
        }
        return true;
    }
    if matches!(ev.key, Key::Escape) && (s.popover.is_some() || s.context_menu.is_some()) {
        s.popover = None;
        s.context_menu = None;
        return true;
    }
    if matches!(ev.key, Key::Escape) {
        match s.modal {
            Modal::Text => s.finish_text(true),
            Modal::ConfirmDiscard => s.cancel_document_action(),
            Modal::None if s.active_session.is_some() => s.cancel_ai(),
            Modal::None => s.run(Command::Deselect, tx),
            _ => {
                s.modal = Modal::None;
                s.prompt.focused = false;
                tx.blur();
            }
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
    match &ev.key {
        Key::Command('z') => {
            s.run(
                if ev.mods.shift {
                    Command::Redo
                } else {
                    Command::Undo
                },
                tx,
            );
            true
        }
        Key::Command('a') => {
            s.run(Command::SelectAll, tx);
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
        Key::Command('d') => {
            s.run(Command::Duplicate, tx);
            true
        }
        Key::Command('v') if ev.mods.alt => {
            s.request_paste_style(tx);
            true
        }
        Key::Command('v') if ev.mods.shift => {
            s.run(Command::PasteInPlace, tx);
            true
        }
        Key::Command('k') => {
            s.show_prompt(false);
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
        Key::Enter if ev.mods.cmd || ev.mods.ctrl => {
            s.show_prompt(true);
            true
        }
        Key::Delete | Key::Backspace => {
            s.delete_selected();
            true
        }
        Key::Text(c) if c.eq_ignore_ascii_case("c") && ev.mods.shift => {
            s.show_prompt(true);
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
            s.insert("rect");
            true
        }
        Key::Text(c) if c == "o" || c == "c" => {
            s.insert("ellipse");
            true
        }
        Key::Text(c) if c == "p" || c == "d" => {
            s.run(Command::SelectTool(Tool::Pen), tx);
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
        Key::Text(c) if c == "t" => {
            s.run(Command::OpenText, tx);
            true
        }
        Key::Text(c) if c == "u" => {
            s.modal = Modal::Picker;
            true
        }
        Key::Text(c) if c == "?" => {
            s.modal = Modal::Help;
            true
        }
        _ => false,
    }
}
