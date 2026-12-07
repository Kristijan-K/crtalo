//! Shortcut text as the person sees it. The app's own strings say `Ctrl+Shift+Z`, which is right on Linux and
//! Windows; on macOS the same key is written with the Command, Option and Shift symbols in Apple's order.
//! Only the labels change: the chords themselves are matched by Rune's `Mods`, where Ctrl and Command both
//! reach the `cmd` flag (see `rune::Mods`), so one binding serves both.
use std::borrow::Cow;

/// The shortcut text for the platform this build runs on: `Ctrl+Shift+Z` becomes `⇧⌘Z` on macOS and is
/// returned unchanged elsewhere, so Linux and Windows labels stay exactly as they were written.
pub fn shortcut_label(text: &str) -> Cow<'_, str> {
    shortcut_label_for(text, cfg!(target_os = "macos"))
}

/// One key of a shortcut, as a keycap: `Ctrl` is `⌘` on macOS. Other keys are returned unchanged.
pub fn keycap_label(key: &str) -> Cow<'_, str> {
    keycap_label_for(key, cfg!(target_os = "macos"))
}

/// The modifier words the app writes, the symbol Apple uses for each, and its place in Apple's order
/// (Option, Shift, Command). Ctrl stands for the primary modifier, which is Command on macOS.
const MODIFIERS: [(&str, &str, u8); 3] = [("Ctrl", "⌘", 3), ("Alt", "⌥", 1), ("Shift", "⇧", 2)];

/// `shortcut_label` for a stated platform, so both platforms can be tested on any machine.
fn shortcut_label_for(text: &str, mac: bool) -> Cow<'_, str> {
    if !mac || !text.contains('+') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut after_word = false;
    while let Some(ch) = rest.chars().next() {
        if !after_word && let Some((symbols, used)) = leading_modifiers(rest) {
            out.push_str(&symbols);
            rest = &rest[used..];
            after_word = false;
            continue;
        }
        out.push(ch);
        after_word = ch.is_alphanumeric();
        rest = &rest[ch.len_utf8()..];
    }
    Cow::Owned(out)
}

/// The symbols for the modifiers at the start of `text` (`Ctrl+Shift+`, say) and how many bytes they take.
/// Only a run followed by a key counts, so a bare `Ctrl+` at the end of a sentence is left alone.
fn leading_modifiers(text: &str) -> Option<(String, usize)> {
    let mut found: Vec<(u8, &str)> = Vec::new();
    let mut used = 0;
    'run: loop {
        for (word, symbol, order) in MODIFIERS {
            let prefix = format!("{word}+");
            if text[used..].starts_with(&prefix) {
                found.push((order, symbol));
                used += prefix.len();
                continue 'run;
            }
        }
        break;
    }
    if found.is_empty() || used >= text.len() || text[used..].starts_with(char::is_whitespace) {
        return None;
    }
    found.sort_by_key(|(order, _)| *order);
    Some((found.iter().map(|(_, symbol)| *symbol).collect(), used))
}

/// `keycap_label` for a stated platform.
fn keycap_label_for(key: &str, mac: bool) -> Cow<'_, str> {
    if !mac {
        return Cow::Borrowed(key);
    }
    match MODIFIERS.iter().find(|(word, _, _)| *word == key) {
        Some((_, symbol, _)) => Cow::Borrowed(*symbol),
        None => Cow::Borrowed(key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_and_windows_labels_are_unchanged() {
        for text in [
            "Ctrl+Shift+Z",
            "Alt+↑ goes up",
            "Press Ctrl+N for a blank canvas",
        ] {
            assert_eq!(shortcut_label_for(text, false), text);
        }
        assert_eq!(keycap_label_for("Ctrl", false), "Ctrl");
    }

    #[test]
    fn macos_labels_use_the_apple_symbols_in_apple_order() {
        assert_eq!(shortcut_label_for("Ctrl+Shift+Z", true), "⇧⌘Z");
        assert_eq!(shortcut_label_for("Ctrl+Alt+S", true), "⌥⌘S");
        assert_eq!(shortcut_label_for("Ctrl+Alt+K", true), "⌥⌘K");
        assert_eq!(shortcut_label_for("Ctrl+Enter", true), "⌘Enter");
        assert_eq!(shortcut_label_for("Ctrl+Z", true), "⌘Z");
    }

    #[test]
    fn macos_labels_change_shortcuts_inside_sentences_only() {
        assert_eq!(
            shortcut_label_for("Press Ctrl+O to open, or Ctrl+Shift+S to save as.", true),
            "Press ⌘O to open, or ⇧⌘S to save as."
        );
        assert_eq!(shortcut_label_for("Alt+↑ goes up", true), "⌥↑ goes up");
        assert_eq!(shortcut_label_for("Shift+click adds", true), "⇧click adds");
        assert_eq!(
            shortcut_label_for("Space+drag pans", true),
            "Space+drag pans"
        );
    }

    #[test]
    fn a_word_ending_in_a_modifier_or_a_bare_modifier_is_not_a_shortcut() {
        assert_eq!(shortcut_label_for("XCtrl+Z", true), "XCtrl+Z");
        assert_eq!(shortcut_label_for("Ctrl and Shift", true), "Ctrl and Shift");
        assert_eq!(shortcut_label_for("Ctrl+ ", true), "Ctrl+ ");
        assert_eq!(shortcut_label_for("Ctrl+", true), "Ctrl+");
    }

    #[test]
    fn keycaps_map_the_three_modifiers_only() {
        assert_eq!(keycap_label_for("Ctrl", true), "⌘");
        assert_eq!(keycap_label_for("Alt", true), "⌥");
        assert_eq!(keycap_label_for("Shift", true), "⇧");
        assert_eq!(keycap_label_for("Z", true), "Z");
        assert_eq!(keycap_label_for("Enter", true), "Enter");
    }
}
