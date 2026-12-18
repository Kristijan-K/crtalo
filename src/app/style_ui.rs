//! Styles in the app: the palette's Styles mode and the palette commands that act on styles, the Ask AI
//! style choice, and the style board bar's Save & compile. The store is styles.rs; the running service is
//! reached through bridge.rs. Compiles run on a worker thread and land here once per frame (poll_style_board).
use super::AppState;
use super::command_palette::PaletteMode;
use crate::bridge::{self, Forward};
use crate::styles::{self, DEFAULT};
use rune::{Key, KeyEvent, TextEdit};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The client name the window sends to the service with each compile.
pub const CLIENT: &str = "Crtalo window";
/// What a rules-only compile says when the service did not run the AI pass.
pub const RULES_ONLY: &str = "The AI pass needs the Crtalo service.";

/// What the style board bar shows and waits for.
#[derive(Default)]
pub struct StyleBarState {
    /// The board's style, as (slug, name). Cached here so the bar never reads the styles folder while drawing.
    pub board: Option<(String, String)>,
    /// The file the cache was made for.
    board_file: Option<PathBuf>,
    /// The last compile's line: Compiling…, Compiled (rules), Compiled (AI), or the error.
    pub status: Option<String>,
    /// Why Ask AI cannot use this style yet (not compiled, or changed since its last compile). None when it can.
    pub hint: Option<String>,
    /// A compile waiting for its save: the slug, and the window's error before the save.
    pending: Option<(String, Option<String>)>,
    /// True while the worker thread runs.
    pub busy: bool,
    rx: Option<Receiver<Result<String, String>>>,
}

/// One row of the Styles list: a style, or the New style… row.
#[derive(Clone, Debug, PartialEq)]
pub enum StyleRowKind {
    Style(String),
    New,
}

/// One row of the Styles list as drawn.
#[derive(Clone, Debug)]
pub struct StyleRow {
    pub kind: StyleRowKind,
    pub title: String,
    pub sub: String,
    pub badge: Option<&'static str>,
    /// The default style: drawn with a `default` badge beside the other badge.
    pub is_default: bool,
}

impl AppState {
    /// The Styles list for the current search: Default, the person's styles, then New style….
    pub fn style_rows(&self) -> Vec<StyleRow> {
        let query = self.command_palette.query.text.trim().to_lowercase();
        let matches = |haystacks: &[&str]| {
            query.is_empty()
                || query
                    .split_whitespace()
                    .all(|word| haystacks.iter().any(|h| h.to_lowercase().contains(word)))
        };
        let mut rows = Vec::new();
        for style in &self.command_palette.styles {
            if matches(&[&style.name, &style.summary, &style.slug]) {
                let summary = if style.summary.is_empty() {
                    "No summary yet".to_owned()
                } else {
                    style.summary.clone()
                };
                rows.push(StyleRow {
                    kind: StyleRowKind::Style(style.slug.clone()),
                    title: style.name.clone(),
                    sub: summary,
                    badge: if style.builtin {
                        Some("built-in")
                    } else if style.stale {
                        Some("needs compile")
                    } else {
                        None
                    },
                    is_default: style.is_default,
                });
            }
        }
        if matches(&["new style", "create", "make"]) {
            rows.push(StyleRow {
                kind: StyleRowKind::New,
                title: "New style…".into(),
                sub: "Starts from the starter board and opens it".into(),
                badge: None,
                is_default: false,
            });
        }
        rows
    }

    /// Opens the palette in Styles mode.
    pub fn open_styles_mode(&mut self) {
        self.open_palette(PaletteMode::Styles);
    }

    /// Opens Styles mode with the name field armed, like Save selection as template.
    pub fn open_new_style_mode(&mut self) {
        self.open_palette(PaletteMode::Styles);
        self.arm_new_style();
    }

    pub(crate) fn arm_new_style(&mut self) {
        let palette = &mut self.command_palette;
        palette.style_naming = true;
        palette.style_name = TextEdit::new("");
        palette.style_delete_armed = None;
        palette.query.focused = false;
        palette.replace.focused = false;
        palette.template_name.focused = false;
        palette.style_name.focused = true;
    }

    /// Enter in Styles mode: the name field creates the style; a style opens Ask AI with it chosen;
    /// New style… arms the name field.
    pub(crate) fn style_enter(&mut self) {
        if self.command_palette.style_naming && self.command_palette.style_name.focused {
            self.confirm_new_style();
            return;
        }
        match self.selected_style_row() {
            Some(StyleRow {
                kind: StyleRowKind::New,
                ..
            }) => self.arm_new_style(),
            Some(StyleRow {
                kind: StyleRowKind::Style(slug),
                ..
            }) => self.open_ask_with_style(&slug),
            None => {}
        }
    }

    /// Creates a style from the typed name and opens its board.
    pub(crate) fn confirm_new_style(&mut self) {
        let name = self.command_palette.style_name.text.trim().to_owned();
        if name.is_empty() {
            self.command_palette.status = Some("Give the style a name first".into());
            return;
        }
        match styles::create(&name, None) {
            Ok((_, board)) => self.open_style_board(
                board,
                format!(
                    "Made “{name}”. Rename the board, replace the examples, then Save & compile."
                ),
            ),
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// Opens a style's board in the window through the guarded open path, after closing the palette.
    fn open_style_board(&mut self, board: PathBuf, note: String) {
        self.command_palette.style_naming = false;
        self.command_palette.styles = styles::list();
        self.close_command_palette();
        self.open_recent(board);
        self.status = note;
    }

    /// Opens Ask AI with a style chosen. A new ask starts with the default style, so this changes it to the row's.
    /// A style not compiled since its last edit is refused here: the palette stays open and says what to do.
    pub(crate) fn open_ask_with_style(&mut self, slug: &str) {
        if let Some(message) = style_block(&self.command_palette.styles, slug) {
            self.command_palette.status = Some(message);
            return;
        }
        self.close_command_palette();
        self.show_prompt();
        self.ai_panel.ask_style = Some(slug.to_owned());
    }

    /// Alt+E, Alt+D and Alt+Delete in Styles mode. True when the key was taken.
    pub(crate) fn style_alt_key(&mut self, ev: &KeyEvent) -> bool {
        if self.command_palette.mode != PaletteMode::Styles
            || (self.command_palette.style_naming && self.command_palette.style_name.focused)
        {
            return false;
        }
        if matches!(ev.key, Key::Delete) {
            self.style_delete_selected();
            return true;
        }
        let letter = match &ev.key {
            Key::Command(c) => Some(c.to_ascii_lowercase()),
            Key::Text(c) if c.chars().count() == 1 => {
                c.chars().next().map(|c| c.to_ascii_lowercase())
            }
            _ => None,
        };
        match letter {
            Some('e') => {
                self.style_edit_selected();
                true
            }
            Some('d') => {
                self.style_duplicate_selected();
                true
            }
            Some('s') => {
                self.style_set_default_selected();
                true
            }
            _ => false,
        }
    }

    /// The selected Styles row, with the selection kept inside the list.
    fn selected_style_row(&mut self) -> Option<StyleRow> {
        let rows = self.style_rows();
        if rows.is_empty() {
            self.command_palette.selected = 0;
            return None;
        }
        if self.command_palette.selected >= rows.len() {
            self.command_palette.selected = rows.len() - 1;
        }
        rows.get(self.command_palette.selected).cloned()
    }

    /// The selected style's slug, or a status line saying why the key does nothing.
    fn selected_slug(&mut self, need: &str) -> Option<(String, String)> {
        match self.selected_style_row() {
            Some(StyleRow {
                kind: StyleRowKind::Style(slug),
                title,
                ..
            }) => Some((slug, title)),
            _ => {
                self.command_palette.status = Some(format!("Pick a style first, then {need}"));
                None
            }
        }
    }

    fn style_edit_selected(&mut self) {
        let Some((slug, _)) = self.selected_slug("press Alt+E") else {
            return;
        };
        if slug == DEFAULT {
            self.command_palette.status =
                Some("Default can't be edited. Alt+D makes a copy you can change.".into());
            return;
        }
        match styles::board_path(&slug) {
            Ok(path) => {
                self.close_command_palette();
                self.open_recent(path);
                self.status = "Opened the style board".into();
            }
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// Alt+S in Styles mode: makes the selected style the default. On the default already it says so.
    fn style_set_default_selected(&mut self) {
        let Some((slug, title)) = self.selected_slug("press Alt+S") else {
            return;
        };
        if slug == styles::default_slug() {
            self.command_palette.status = Some(format!("{title} is already the default style"));
            return;
        }
        match styles::set_default(&slug) {
            Ok(()) => {
                self.command_palette.styles = styles::list();
                self.command_palette.status = Some(format!(
                    "{title} is now the default style. Ask AI and agents use it unless another style is named."
                ));
            }
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    fn style_duplicate_selected(&mut self) {
        let Some((slug, _)) = self.selected_slug("press Alt+D") else {
            return;
        };
        match self.duplicate_style(&slug) {
            Ok(board) => self.open_style_board(
                board,
                "Copied the style: its board is open. Change it, then Save & compile.".into(),
            ),
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// Makes a copy of a style (Default included) named "<name> copy" and returns its board's path.
    pub(crate) fn duplicate_style(&mut self, slug: &str) -> Result<PathBuf, String> {
        let name = styles::name_of(slug)?;
        styles::create(&format!("{name} copy"), Some(slug)).map(|(_, board)| board)
    }

    /// Alt+Delete: asks once, deletes on the second press for the same row. Default and an open board are refused.
    fn style_delete_selected(&mut self) {
        let Some((slug, title)) = self.selected_slug("press Alt+Delete") else {
            return;
        };
        if slug == DEFAULT {
            self.command_palette.status =
                Some("The built-in default style cannot be deleted".into());
            return;
        }
        if self.command_palette.style_delete_armed.as_deref() != Some(slug.as_str()) {
            self.command_palette.style_delete_armed = Some(slug);
            self.command_palette.status = Some(format!("Press Alt+Delete again to delete {title}"));
            return;
        }
        self.command_palette.style_delete_armed = None;
        if self
            .file
            .as_deref()
            .and_then(styles::slug_of_board)
            .as_deref()
            == Some(slug.as_str())
        {
            self.command_palette.status =
                Some("Close this style's board first: it is open in this window".into());
            return;
        }
        match styles::delete(&slug) {
            Ok(()) => {
                self.command_palette.styles = styles::list();
                self.command_palette.status = Some(format!("Deleted “{title}”"));
            }
            Err(error) => self.command_palette.status = Some(error),
        }
    }

    /// Palette commands for styles. Edit and Delete need a person's style to exist, and then they open
    /// Styles mode to pick one; Duplicate copies the open style board's style, or Default.
    pub(crate) fn run_style_command(&mut self, command: StyleCommand) {
        match command {
            StyleCommand::New => self.open_new_style_mode(),
            StyleCommand::Open => self.open_styles_mode(),
            StyleCommand::SetDefault => {
                self.open_styles_mode();
                self.command_palette.status =
                    Some("Pick a style, then press Alt+S to make it the default".into());
            }
            StyleCommand::Duplicate => {
                let slug = self
                    .style_bar
                    .board
                    .as_ref()
                    .map_or(DEFAULT.to_owned(), |(s, _)| s.clone());
                match self.duplicate_style(&slug) {
                    Ok(board) => self.open_style_board(
                        board,
                        "Copied the style: its board is open. Change it, then Save & compile."
                            .into(),
                    ),
                    Err(error) => self.status = error,
                }
            }
            StyleCommand::Edit | StyleCommand::Delete => {
                self.open_styles_mode();
                self.command_palette.status = Some(if command == StyleCommand::Edit {
                    "Pick a style, then press Alt+E to open its board".into()
                } else {
                    "Pick a style, then press Alt+Delete twice to delete it".into()
                });
            }
        }
    }

    /// Whether a person's style exists, for the palette's availability (reads the cached list only).
    pub(crate) fn has_person_style(&self) -> bool {
        self.command_palette
            .styles
            .iter()
            .any(|style| !style.builtin)
    }

    /// Save & compile on the style board bar: saves the drawing, then compiles once the save has landed.
    pub fn save_and_compile(&mut self) {
        let Some((slug, _)) = self.style_bar.board.clone() else {
            return;
        };
        if self.style_bar.busy {
            return;
        }
        self.style_bar.status = Some("Saving…".into());
        self.style_bar.pending = Some((slug, self.error.clone()));
        self.save_drawing();
    }

    /// Once per frame: keeps the board cache in step with the window's file and lands finished compiles.
    /// Returns true when something on screen changed.
    pub(crate) fn poll_style_board(&mut self) -> bool {
        let mut changed = self.sync_style_board();
        if let Some((slug, before)) = self.style_bar.pending.clone() {
            if self.error != before && self.error.is_some() {
                self.style_bar.pending = None;
                self.style_bar.status = self.error.clone();
                changed = true;
            } else if !self.saving {
                self.style_bar.pending = None;
                self.style_bar.busy = true;
                self.style_bar.status = Some("Compiling…".into());
                self.spawn_style_compile(slug);
                changed = true;
            }
        }
        let received = self.style_bar.rx.as_ref().map(Receiver::try_recv);
        match received {
            Some(Ok(result)) => {
                self.style_bar.rx = None;
                self.style_bar.busy = false;
                self.style_bar.status = Some(result.unwrap_or_else(|error| error));
                // The compile changed what Ask AI may use: the palette, the picker and the bar all follow it now.
                self.refresh_style_lists();
                changed = true;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.style_bar.rx = None;
                self.style_bar.busy = false;
                self.style_bar.status = Some("The compile stopped before it finished".into());
                changed = true;
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        changed
    }

    fn sync_style_board(&mut self) -> bool {
        if self.style_bar.board_file == self.file {
            return false;
        }
        self.style_bar.board_file = self.file.clone();
        self.style_bar.status = None;
        self.style_bar.board = self
            .file
            .as_deref()
            .and_then(styles::slug_of_board)
            .map(|slug| {
                let name = styles::name_of(&slug).unwrap_or_else(|_| slug.clone());
                (slug, name)
            });
        self.style_bar.hint = self.style_bar_hint();
        true
    }

    /// Reloads the style lists the palette and the Ask AI picker read, and the bar's hint. Runs on a user
    /// action or a finished compile, never while drawing.
    pub(crate) fn refresh_style_lists(&mut self) {
        self.command_palette.styles = styles::list();
        self.ai_panel.styles = styles::list();
        self.style_bar.hint = self.style_bar_hint();
    }

    /// The bar's hint for the open board: why Ask AI cannot use it yet. None when there is no board or it is compiled.
    fn style_bar_hint(&self) -> Option<String> {
        let (slug, _) = self.style_bar.board.as_ref()?;
        style_block(&styles::list(), slug)
    }

    /// Runs the compile on a worker thread: the service first, the rules pass locally when it is not there.
    fn spawn_style_compile(&mut self, slug: String) {
        let (tx, rx) = channel();
        let waker = self.waker.clone();
        self.style_bar.rx = Some(rx);
        std::thread::spawn(move || {
            let forward = bridge::target(None, None)
                .and_then(|target| bridge::Http::new(&target))
                .ok();
            let result = compile_outcome(forward.as_ref().map(|f| f as &dyn Forward), &slug);
            let _ = tx.send(result);
            crate::ai::wake(&waker);
        });
    }
}

impl AppState {
    /// The Ask AI Style picker: expand or collapse it.
    pub fn toggle_style_picker(&mut self) {
        self.ai_panel.style_picker_open = !self.ai_panel.style_picker_open;
    }

    /// Picks the style for this ask only. The built-in Default is picked by its slug `default` like any other.
    /// A style not compiled since its last edit is refused: the picker stays open and the error says what to do.
    pub fn pick_ask_style(&mut self, slug: &str) {
        let styles = styles::list();
        if let Some(message) = style_block(&styles, slug) {
            self.ai_panel.styles = styles;
            self.error = Some(message);
            return;
        }
        self.ai_panel.ask_style = Some(slug.to_owned());
        self.ai_panel.style_picker_open = false;
    }

    /// The style a new ask would carry is usable: None when it is, else the message that says what to do.
    /// Reads the styles folder, so it runs on a submit, never while drawing.
    pub(crate) fn ask_style_block(&self, slug: &str) -> Option<String> {
        style_block(&styles::list(), slug)
    }
}

/// Why Ask AI cannot use a style yet, or None when it can. The built-in Default always can. A person's style
/// needs a compile after its last board change: an uncompiled or stale style is refused with the fix named.
pub fn style_block(styles: &[styles::StyleInfo], slug: &str) -> Option<String> {
    if slug == DEFAULT {
        return None;
    }
    match styles.iter().find(|style| style.slug == slug) {
        None => Some(format!("No style “{slug}”. Pick another style.")),
        Some(style) if !style.compiled => Some(format!(
            "{} isn't compiled yet. Save & compile its board first.",
            style.name
        )),
        Some(style) if style.stale => Some(format!(
            "{} changed since its last compile. Save & compile its board first.",
            style.name
        )),
        Some(_) => None,
    }
}

/// The palette commands that act on styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleCommand {
    New,
    Open,
    SetDefault,
    Duplicate,
    Edit,
    Delete,
}

/// Compiles a person's style through the service when it answers, else with the rules pass here.
/// The result is the bar's status line: Compiled (rules), Compiled (AI), or the error.
pub fn compile_outcome(forward: Option<&dyn Forward>, slug: &str) -> Result<String, String> {
    if let Some(forward) = forward
        && let Some(status) = compile_via(forward, slug)
    {
        return Ok(status);
    }
    styles::compile(slug).map(|_| format!("Compiled (rules). {RULES_ONLY}"))
}

/// The service's compile as a status line. None when the service cannot run it: it is not reachable, it
/// refuses the token, its tool fails (an older build has no styles), or its answer names no pass. The
/// caller then runs the rules pass here, so a failed service never leaves a board uncompiled.
pub fn compile_via(forward: &dyn Forward, slug: &str) -> Option<String> {
    if !styles::valid_slug(slug) || slug == DEFAULT {
        return None;
    }
    let code = format!("return crtalo.styles.compile({{slug: '{slug}'}})");
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": "script", "arguments": {"code": code}},
    })
    .to_string();
    let reply = forward.post(&body, Some(CLIENT)).ok()??;
    let reply: Value = serde_json::from_str(&reply).ok()?;
    if reply["error"].is_object() || reply["result"]["isError"] == true {
        return None;
    }
    let text = reply["result"]["content"][0]["text"].as_str()?;
    let answer: Value = serde_json::from_str(text).ok()?;
    if answer["error"].is_object() {
        return None;
    }
    let by = find_by(&answer)?;
    Some(if by == "ai" {
        "Compiled (AI)".into()
    } else {
        "Compiled (rules)".into()
    })
}

/// The first "by" string in an answer, at any depth.
fn find_by(value: &Value) -> Option<&str> {
    match value {
        Value::Object(map) => map
            .get("by")
            .and_then(Value::as_str)
            .or_else(|| map.values().find_map(find_by)),
        Value::Array(items) => items.iter().find_map(find_by),
        _ => None,
    }
}

#[cfg(test)]
#[path = "style_ui_tests.rs"]
mod tests;
