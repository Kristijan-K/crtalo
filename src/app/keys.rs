//! Keyboard shortcuts.
use super::{AppState, Modal, Mode};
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
            Modal::None => {
                s.selected.clear();
                s.mode = Mode::Select;
            }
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
            s.undo(ev.mods.shift);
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
            s.zoom_to(1.0);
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
            s.fit(false);
            true
        }
        Key::Text(c) if matches!(c.as_str(), "@" | "\"") || (c == "2" && ev.mods.shift) => {
            s.fit(true);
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
            s.mode = Mode::Pen;
            true
        }
        Key::Text(c) if c == "a" => {
            s.mode = Mode::Arrow;
            true
        }
        Key::Text(c) if c == "v" => {
            s.mode = Mode::Select;
            true
        }
        Key::Text(c) if c == "t" => {
            s.open_text();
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
