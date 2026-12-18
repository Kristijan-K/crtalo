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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// The client name the window sends to the service with each compile.
pub const CLIENT: &str = "Crtalo window";
/// What a rules-only compile says when the service did not run the AI pass.
pub const RULES_ONLY: &str = "The AI pass needs the Crtalo service.";
/// The line shown while the service's AI pass runs after its rules pass answered.
pub const AI_RUNNING: &str = "Compiled (rules) · AI pass running…";
/// The line shown when the person chooses the local rules-only compile.
pub const RULES_ONLY_LOCAL: &str = "Compiled (rules) · local rules only; board not sent to AI";
/// The disclosure shown on the style board bar: what Save & compile sends, and the local alternative.
pub const AI_DISCLOSURE: &str = "Save & compile sends this board to the AI agent for the AI pass. Rules only compiles locally and sends nothing.";
/// A cancelled worker (its board was left) stops quietly; the UI never shows this line.
const CANCELLED: &str = "Compile cancelled";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompileMode {
    Ai,
    RulesOnly,
}

#[derive(Clone, Debug)]
struct PendingCompile {
    slug: String,
    before: Option<String>,
    mode: CompileMode,
}

/// One update from a compile worker: an optional progress line, then the final result.
struct CompileMessage {
    slug: String,
    generation: u64,
    result: Result<String, String>,
    done: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CompileState {
    compiling: bool,
    error: Option<String>,
    by: Option<String>,
}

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
    /// A compile waiting for its save.
    pending: Option<PendingCompile>,
    /// True while the worker thread runs.
    pub busy: bool,
    rx: Option<Receiver<CompileMessage>>,
    /// Moves whenever the board changes or a compile is invalidated, so old workers cannot land.
    generation: u64,
    /// Set when a worker's result is no longer wanted (the board changed).
    cancel: Option<Arc<AtomicBool>>,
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
    /// The service runs the rules pass and starts the AI pass; the status follows that pass to its end.
    pub fn save_and_compile(&mut self) {
        self.begin_compile(CompileMode::Ai);
    }

    /// Rules only on the style board bar: saves, then runs the deterministic rules pass here. Nothing
    /// from the board is sent to the service or the AI.
    pub fn save_and_compile_rules_only(&mut self) {
        self.begin_compile(CompileMode::RulesOnly);
    }

    fn begin_compile(&mut self, mode: CompileMode) {
        let Some((slug, _)) = self.style_bar.board.clone() else {
            return;
        };
        if self.style_bar.busy || self.style_bar.pending.is_some() {
            return;
        }
        self.style_bar.status = Some("Saving…".into());
        self.style_bar.pending = Some(PendingCompile {
            slug,
            before: self.error.clone(),
            mode,
        });
        self.save_drawing();
    }

    /// Once per frame: keeps the board cache in step with the window's file and lands compile updates.
    /// Returns true when something on screen changed.
    pub(crate) fn poll_style_board(&mut self) -> bool {
        let mut changed = self.sync_style_board();
        if let Some(pending) = self.style_bar.pending.clone() {
            if self.error != pending.before && self.error.is_some() {
                self.style_bar.pending = None;
                self.style_bar.status = self.error.clone();
                changed = true;
            } else if !self.saving {
                self.style_bar.pending = None;
                self.style_bar.busy = true;
                self.style_bar.status = Some(match pending.mode {
                    CompileMode::Ai => "Compiling…".into(),
                    CompileMode::RulesOnly => "Compiling (rules only)…".into(),
                });
                self.spawn_style_compile(pending.slug, pending.mode);
                changed = true;
            }
        }
        while let Some(rx) = self.style_bar.rx.as_ref() {
            match rx.try_recv() {
                Ok(message) => {
                    if message.generation != self.style_bar.generation {
                        continue;
                    }
                    let current_slug = self.style_bar.board.as_ref().map(|(s, _)| s.as_str());
                    if current_slug != Some(message.slug.as_str()) {
                        continue;
                    }
                    self.style_bar.status = Some(message.result.unwrap_or_else(|error| error));
                    changed = true;
                    if message.done {
                        self.style_bar.rx = None;
                        self.style_bar.busy = false;
                        self.style_bar.cancel = None;
                        // The compile changed what Ask AI may use: the palette, the picker and the bar all follow it now.
                        self.refresh_style_lists();
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.style_bar.rx = None;
                    self.style_bar.busy = false;
                    self.style_bar.cancel = None;
                    self.style_bar.status = Some("The compile stopped before it finished".into());
                    self.refresh_style_lists();
                    changed = true;
                    break;
                }
            }
        }
        changed
    }

    fn sync_style_board(&mut self) -> bool {
        if self.style_bar.board_file == self.file {
            return false;
        }
        self.style_bar.board_file = self.file.clone();
        // A worker for the previous board must not land on this one: bump the generation, tell it
        // to stop, and drop its channel so a late completion is ignored.
        self.style_bar.generation = self.style_bar.generation.wrapping_add(1);
        if let Some(cancel) = self.style_bar.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.style_bar.rx = None;
        self.style_bar.pending = None;
        self.style_bar.busy = false;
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

    /// Runs the compile on a worker thread: the service (with AI pass tracking) or the local rules pass.
    fn spawn_style_compile(&mut self, slug: String, mode: CompileMode) {
        let (tx, rx) = channel();
        let waker = self.waker.clone();
        let generation = self.style_bar.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.style_bar.rx = Some(rx);
        self.style_bar.cancel = Some(cancel.clone());
        let worker_slug = slug.clone();
        std::thread::spawn(move || {
            let forward = bridge::target(None, None)
                .and_then(|target| bridge::Http::new(&target))
                .ok();
            let mut progress = |line: String| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let _ = tx.send(CompileMessage {
                    slug: worker_slug.clone(),
                    generation,
                    result: Ok(line),
                    done: false,
                });
                crate::ai::wake(&waker);
            };
            let result = match mode {
                CompileMode::RulesOnly => compile_rules_only(&slug),
                CompileMode::Ai => compile_outcome_tracked(
                    forward.as_ref().map(|f| f as &dyn Forward),
                    &slug,
                    Some(&cancel),
                    &mut progress,
                ),
            };
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(CompileMessage {
                slug,
                generation,
                result,
                done: true,
            });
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
/// The result is the bar's final status line: Compiled (rules), Compiled (AI), or the error.
/// When the service starts its background AI pass, this waits for that pass to finish or fail.
#[allow(dead_code)]
pub fn compile_outcome(forward: Option<&dyn Forward>, slug: &str) -> Result<String, String> {
    let mut ignored = |_: String| {};
    compile_outcome_tracked(forward, slug, None, &mut ignored)
}

fn compile_outcome_tracked(
    forward: Option<&dyn Forward>,
    slug: &str,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(String),
) -> Result<String, String> {
    if let Some(forward) = forward
        && let Some(result) = compile_via_tracked(forward, slug, cancel, progress)
    {
        return result;
    }
    styles::compile(slug).map(|_| format!("Compiled (rules). {RULES_ONLY}"))
}

/// Compiles locally with the deterministic rules pass only: no service call, no AI, nothing sent.
/// The result is the bar's status line.
pub fn compile_rules_only(slug: &str) -> Result<String, String> {
    styles::compile(slug).map(|_| RULES_ONLY_LOCAL.to_owned())
}

/// The service's compile as a status line. None when the service cannot run it: it is not reachable, it
/// refuses the token, its tool fails (an older build has no styles), or its answer names no pass. The
/// caller then runs the rules pass here, so a failed service never leaves a board uncompiled.
#[allow(dead_code)]
pub fn compile_via(forward: &dyn Forward, slug: &str) -> Option<String> {
    let mut ignored = |_: String| {};
    compile_via_tracked(forward, slug, None, &mut ignored)
        .map(|result| result.unwrap_or_else(|error| error))
}

fn compile_via_tracked(
    forward: &dyn Forward,
    slug: &str,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(String),
) -> Option<Result<String, String>> {
    if !styles::valid_slug(slug) || slug == DEFAULT {
        return None;
    }
    let code = format!("return crtalo.styles.compile({{slug: '{slug}'}})");
    let answer = service_call(forward, &code)?;
    let by = find_field(&answer, "by")?.to_owned();
    if by == "ai" {
        return Some(Ok("Compiled (AI)".into()));
    }
    match find_field(&answer, "ai") {
        Some("started") | Some("already running") => {
            progress(AI_RUNNING.to_owned());
            if cancelled(cancel) {
                return Some(Err(CANCELLED.into()));
            }
            Some(wait_for_ai_completion(forward, slug, cancel))
        }
        _ => Some(Ok("Compiled (rules)".to_owned())),
    }
}

/// Sends one service-level script program and returns its parsed answer body. None on any transport,
/// tool, script or protocol failure.
fn service_call(forward: &dyn Forward, code: &str) -> Option<Value> {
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
    Some(answer)
}

/// Waits for the background AI pass the service started: polls the style's `compiling`, `error`
/// and `by` until the pass ends, then reports whether the AI wrote `style.md` or failed.
fn wait_for_ai_completion(
    forward: &dyn Forward,
    slug: &str,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    let started = Instant::now();
    loop {
        if cancelled(cancel) {
            return Err(CANCELLED.into());
        }
        let state = current_compile_state(forward, slug);
        match state {
            Some(state) if !state.compiling => {
                if let Some(error) = state.error.filter(|error| !error.is_empty()) {
                    return Err(format!("Compiled (rules), but the AI pass failed: {error}"));
                }
                return Ok(if state.by.as_deref() == Some("ai") {
                    "Compiled (AI)".to_owned()
                } else {
                    "Compiled (rules)".to_owned()
                });
            }
            None if started.elapsed() >= ai_poll_interval() => {
                return Err(
                    "Compiled (rules), but the style is no longer listed to track the AI pass"
                        .into(),
                );
            }
            _ => {}
        }
        if started.elapsed() >= ai_poll_timeout() {
            return Err(
                "Compiled (rules), but the AI pass is still running. Check Styles mode for the result."
                    .into(),
            );
        }
        if !sleep_unless_cancelled(ai_poll_interval(), cancel) {
            return Err(CANCELLED.into());
        }
    }
}

/// The live state of a style's compile. The window and the service share the styles folder, so the
/// local meta.json is the usual source; the service's `crtalo.styles.list()` is asked when the local
/// list has no finished AI result yet (or a fake service in tests answers its own list).
fn current_compile_state(forward: &dyn Forward, slug: &str) -> Option<CompileState> {
    let local = local_compile_state(slug);
    if local.as_ref().is_some_and(|state| {
        !state.compiling && (state.error.is_some() || state.by.as_deref() == Some("ai"))
    }) {
        return local;
    }
    service_compile_state(forward, slug).or(local)
}

fn local_compile_state(slug: &str) -> Option<CompileState> {
    styles::list()
        .into_iter()
        .find(|style| style.slug == slug)
        .map(|style| CompileState {
            compiling: style.compiling,
            error: style.error,
            by: style.by,
        })
}

fn service_compile_state(forward: &dyn Forward, slug: &str) -> Option<CompileState> {
    let answer = service_call(forward, "return crtalo.styles.list()")?;
    let styles = find_styles(&answer)?;
    let entry = styles
        .iter()
        .find(|entry| entry.get("slug").and_then(Value::as_str) == Some(slug))?;
    Some(CompileState {
        compiling: entry.get("compiling").and_then(Value::as_bool)?,
        error: entry
            .get("error")
            .and_then(Value::as_str)
            .filter(|error| !error.is_empty())
            .map(str::to_owned),
        by: entry.get("by").and_then(Value::as_str).map(str::to_owned),
    })
}

fn find_styles(value: &Value) -> Option<&Vec<Value>> {
    match value {
        Value::Object(map) => {
            if let Some(styles) = map.get("styles").and_then(Value::as_array) {
                return Some(styles);
            }
            map.values().find_map(find_styles)
        }
        Value::Array(items) => items.iter().find_map(find_styles),
        _ => None,
    }
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn ai_poll_interval() -> Duration {
    if cfg!(test) {
        Duration::from_millis(5)
    } else {
        Duration::from_millis(250)
    }
}

fn ai_poll_timeout() -> Duration {
    if cfg!(test) {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(600)
    }
}

fn sleep_unless_cancelled(duration: Duration, cancel: Option<&AtomicBool>) -> bool {
    let mut left = duration;
    while !left.is_zero() {
        if cancelled(cancel) {
            return false;
        }
        let step = left.min(Duration::from_millis(25));
        std::thread::sleep(step);
        left = left.saturating_sub(step);
    }
    !cancelled(cancel)
}

/// The first string value with `key` in an answer, at any depth.
fn find_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    match value {
        Value::Object(map) => map
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| map.values().find_map(|value| find_field(value, key))),
        Value::Array(items) => items.iter().find_map(|value| find_field(value, key)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "style_ui_tests.rs"]
mod tests;
