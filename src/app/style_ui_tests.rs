//! Tests for the style UI: the palette's Styles mode, the board bar's state, the compile fallback and the
//! Ask AI style choice. Every test uses its own styles folder (styles::test_folder), and none needs a running service.
use super::*;
use crate::app::tests::state;
use crate::bridge::Failure;
use crate::styles::test_folder;
use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Mutex;

fn plain(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn with_mods(key: Key, shift: bool, alt: bool) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods {
            shift,
            alt,
            ..Default::default()
        },
    }
}

fn press(s: &mut AppState, ev: KeyEvent) -> bool {
    let mut tx = Tx::default();
    s.palette_key(&ev, &mut tx)
}

fn select_style(s: &mut AppState, slug: &str) {
    let index = s
        .style_rows()
        .iter()
        .position(|row| row.kind == StyleRowKind::Style(slug.into()))
        .expect("the style is listed");
    s.command_palette.selected = index;
}

#[test]
fn tab_reaches_styles_mode_after_templates_and_shift_tab_goes_back() {
    let _folder = test_folder("tab");
    let mut s = state();
    s.open_templates_mode();
    assert!(press(&mut s, plain(Key::Tab)));
    assert_eq!(s.command_palette.mode, PaletteMode::Styles);
    assert!(press(&mut s, plain(Key::Tab)));
    assert_eq!(s.command_palette.mode, PaletteMode::Commands);
    assert!(press(&mut s, with_mods(Key::Tab, true, false)));
    assert_eq!(s.command_palette.mode, PaletteMode::Styles);
    assert_eq!(PaletteMode::Templates.next(), PaletteMode::Styles);
    assert_eq!(PaletteMode::Styles.prev(), PaletteMode::Templates);
    assert_eq!(PaletteMode::ORDER.last(), Some(&PaletteMode::Styles));
}

#[test]
fn rows_list_default_first_a_created_style_with_its_badge_and_new_style_last() {
    let _folder = test_folder("rows");
    styles::create("Blueprint", None).expect("created");
    let mut s = state();
    s.open_styles_mode();
    let rows = s.style_rows();
    assert_eq!(rows[0].kind, StyleRowKind::Style(styles::DEFAULT.into()));
    assert_eq!(rows[0].badge, Some("built-in"));
    assert_eq!(rows[1].title, "Blueprint");
    assert_eq!(
        rows[1].badge,
        Some("needs compile"),
        "a new board is not compiled yet"
    );
    assert_eq!(rows.last().map(|row| &row.kind), Some(&StyleRowKind::New));
    // Search matches the name, and New style… stays findable.
    s.command_palette.query = rune::TextEdit::new("blue");
    assert_eq!(s.style_rows().len(), 1);
}

#[test]
fn new_style_arms_a_name_field_creates_the_style_and_opens_its_board() {
    let _folder = test_folder("new");
    let mut s = state();
    s.open_styles_mode();
    s.command_palette.selected = s.style_rows().len() - 1;
    assert!(press(&mut s, plain(Key::Enter)));
    assert!(
        s.command_palette.style_naming,
        "Enter on New style… arms the name field"
    );
    assert!(s.command_palette.style_name.focused);
    s.command_palette.style_name.text = "Field Notes".into();
    assert!(press(&mut s, plain(Key::Enter)));
    assert!(!s.palette_open(), "the palette closes once the board opens");
    let board = styles::board_path("field-notes").expect("the style was made");
    assert_eq!(s.file.as_deref(), Some(board.as_path()));
    s.poll_style_board();
    assert_eq!(
        s.style_bar.board,
        Some(("field-notes".into(), "Field Notes".into()))
    );
}

#[test]
fn alt_e_on_default_refuses_and_offers_alt_d() {
    let _folder = test_folder("default-edit");
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, styles::DEFAULT);
    assert!(press(&mut s, with_mods(Key::Command('e'), false, true)));
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some("Default can't be edited. Alt+D makes a copy you can change.")
    );
    assert_eq!(s.file, None, "no board opened");
}

#[test]
fn alt_d_on_default_makes_a_copy_and_opens_its_board() {
    let _folder = test_folder("default-copy");
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, styles::DEFAULT);
    assert!(press(&mut s, with_mods(Key::Command('d'), false, true)));
    let copy = styles::list()
        .into_iter()
        .find(|style| style.name == "Default copy")
        .expect("the copy is listed");
    assert!(!copy.builtin);
    assert_eq!(s.file, Some(styles::board_path(&copy.slug).unwrap()));
}

#[test]
fn alt_delete_needs_a_second_press_on_the_same_style() {
    let _folder = test_folder("delete");
    styles::create("Doomed", None).expect("created");
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, "doomed");
    assert!(press(&mut s, with_mods(Key::Delete, false, true)));
    assert!(
        styles::list().iter().any(|style| style.slug == "doomed"),
        "the first press keeps it"
    );
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some("Press Alt+Delete again to delete Doomed")
    );
    assert!(press(&mut s, with_mods(Key::Delete, false, true)));
    assert!(!styles::list().iter().any(|style| style.slug == "doomed"));
}

#[test]
fn default_cannot_be_deleted() {
    let _folder = test_folder("delete-default");
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, styles::DEFAULT);
    assert!(press(&mut s, with_mods(Key::Delete, false, true)));
    assert!(press(&mut s, with_mods(Key::Delete, false, true)));
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some("The built-in default style cannot be deleted")
    );
}

#[test]
fn the_board_bar_state_is_set_only_for_a_style_board_path() {
    let _folder = test_folder("bar");
    let (_, board) = styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    let mut s = state();
    s.file = Some(std::env::temp_dir().join("elsewhere.rune-canvas.json"));
    s.poll_style_board();
    assert_eq!(s.style_bar.board, None);
    s.file = Some(board);
    s.poll_style_board();
    assert_eq!(s.style_bar.board, Some(("ink".into(), "Ink".into())));
}

/// A service that is not running.
struct NotRunning;

impl Forward for NotRunning {
    fn post(&self, _body: &str, _client: Option<&str>) -> Result<Option<String>, Failure> {
        Err(Failure::NotRunning)
    }
}

/// A service that answers with one fixed reply.
struct Answers(String);

impl Forward for Answers {
    fn post(&self, _body: &str, _client: Option<&str>) -> Result<Option<String>, Failure> {
        Ok(Some(self.0.clone()))
    }
}

#[test]
fn without_the_service_the_rules_pass_runs_here_and_says_the_ai_pass_needs_it() {
    let _folder = test_folder("fallback");
    styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    let status = compile_outcome(Some(&NotRunning), "ink");
    assert_eq!(
        status,
        Ok("Compiled (rules). The AI pass needs the Crtalo service.".to_owned())
    );
    assert!(styles::read("ink").is_ok(), "the rules pass wrote style.md");
    assert_eq!(
        compile_outcome(None, "ink"),
        Ok("Compiled (rules). The AI pass needs the Crtalo service.".to_owned())
    );
}

#[test]
fn a_service_answer_names_the_pass_it_ran_and_a_failed_call_is_not_an_answer() {
    let ai = json!({"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text",
        "text": "{\"value\":{\"slug\":\"ink\",\"by\":\"ai\"}}"}]}});
    assert_eq!(
        compile_via(&Answers(ai.to_string()), "ink"),
        Some("Compiled (AI)".to_owned())
    );
    let rules = json!({"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text",
        "text": "{\"slug\":\"ink\",\"by\":\"rules\"}"}]}});
    assert_eq!(
        compile_via(&Answers(rules.to_string()), "ink"),
        Some("Compiled (rules)".to_owned())
    );
    // An older service has no styles: its script fails, so the window compiles here instead.
    let script_error = json!({"jsonrpc":"2.0","id":1,"result":{"isError":false,"content":[{"type":"text",
        "text": "{\"error\":{\"kind\":\"ExecutionFailure\",\"message\":\"TypeError\"},\"ok\":false}"}]}});
    assert_eq!(compile_via(&Answers(script_error.to_string()), "ink"), None);
    let tool_error = json!({"jsonrpc":"2.0","id":1,"result":{"isError":true,"content":[{"type":"text",
        "text": "No style 'gone'. Styles: default"}]}});
    assert_eq!(compile_via(&Answers(tool_error.to_string()), "gone"), None);
    assert_eq!(
        compile_via(&NotRunning, "ink"),
        None,
        "the caller falls back"
    );
}

#[test]
fn a_palette_style_preselects_it_in_ask_ai_and_a_new_ask_resets_to_default() {
    let _folder = test_folder("ask");
    styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, "ink");
    assert!(press(&mut s, plain(Key::Enter)));
    assert!(!s.palette_open());
    assert!(s.ai_panel.open);
    assert_eq!(s.ai_panel.ask_style.as_deref(), Some("ink"));
    s.close_ai_panel();
    s.show_prompt();
    assert_eq!(
        s.ai_panel.ask_style.as_deref(),
        Some("default"),
        "a new ask starts from the default style"
    );
}

#[test]
fn duplicating_default_names_the_copy_after_it() {
    let _folder = test_folder("dup-name");
    let mut s = state();
    let board = s.duplicate_style(styles::DEFAULT).expect("copied");
    assert_eq!(
        styles::slug_of_board(&board).as_deref(),
        Some("default-copy")
    );
    assert_eq!(
        styles::name_of("default-copy").as_deref(),
        Ok("Default copy")
    );
}

#[test]
fn alt_s_makes_the_selected_style_the_default_and_the_row_says_so() {
    let _folder = test_folder("alt-s");
    styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, "ink");
    assert!(press(&mut s, with_mods(Key::Command('s'), false, true)));
    assert_eq!(styles::default_slug(), "ink");
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some(
            "Ink is now the default style. Ask AI and agents use it unless another style is named."
        )
    );
    let rows = s.style_rows();
    let row = |slug: &str| {
        rows.iter()
            .find(|row| row.kind == StyleRowKind::Style(slug.into()))
            .unwrap()
            .clone()
    };
    assert!(row("ink").is_default);
    assert!(!row(styles::DEFAULT).is_default);
    select_style(&mut s, "ink");
    assert!(press(&mut s, with_mods(Key::Command('s'), false, true)));
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some("Ink is already the default style")
    );
}

#[test]
fn alt_s_on_the_built_in_default_puts_it_back() {
    let _folder = test_folder("alt-s-back");
    styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    styles::set_default("ink").unwrap();
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, styles::DEFAULT);
    assert!(press(&mut s, with_mods(Key::Command('s'), false, true)));
    assert_eq!(styles::default_slug(), styles::DEFAULT);
    assert!(
        s.command_palette
            .styles
            .iter()
            .find(|st| st.slug == styles::DEFAULT)
            .unwrap()
            .is_default
    );
}

#[test]
fn ask_ai_opens_on_the_chosen_default_and_its_prompt_line_names_it() {
    let _folder = test_folder("ask-default");
    styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    styles::set_default("ink").unwrap();
    let mut s = state();
    s.show_prompt();
    assert_eq!(
        s.ai_panel.ask_style.as_deref(),
        Some("ink"),
        "a new ask starts with the chosen default"
    );
    let marked: Vec<&str> = s
        .ai_panel
        .styles
        .iter()
        .filter(|style| style.is_default)
        .map(|style| style.name.as_str())
        .collect();
    assert_eq!(marked, ["Ink"], "the picker marks the default");
    let head = crate::ai::prompt_head("Draw a cache.", s.ai_panel.ask_style.as_deref());
    assert!(
        head.ends_with("Style: Ink. Read it before drawing with crtalo.style('ink') and follow it; the request wins where they differ."),
        "{head}"
    );
    s.close_ai_panel();
    s.open_styles_mode();
    select_style(&mut s, styles::DEFAULT);
    assert!(press(&mut s, plain(Key::Enter)));
    assert_eq!(
        s.ai_panel.ask_style.as_deref(),
        Some("default"),
        "a palette Enter preselects its row"
    );
}

#[test]
fn alt_s_on_a_style_not_yet_compiled_says_so_and_changes_nothing() {
    let _folder = test_folder("alt-s-uncompiled");
    styles::create("Ink", None).expect("created");
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, "ink");
    assert!(press(&mut s, with_mods(Key::Command('s'), false, true)));
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some("Ink isn't compiled yet. Save & compile its board first.")
    );
    assert_eq!(styles::default_slug(), styles::DEFAULT);
}

/// A person's style compiled from its board as it is now.
fn compiled_style(name: &str) -> String {
    let slug = styles::create(name, None).expect("created").0;
    styles::compile(&slug).expect("compiled");
    slug
}

/// Changes a style's board bytes after its compile, so the style is stale until it is compiled again.
fn edit_board(slug: &str) {
    let path = styles::board_path(slug).expect("board");
    let mut bytes = std::fs::read(&path).expect("read board");
    bytes.push(b'\n');
    std::fs::write(&path, bytes).expect("write board");
}

#[test]
fn an_uncompiled_style_is_refused_from_the_palette_and_the_picker() {
    let _folder = test_folder("uncompiled-refused");
    styles::create("Ink", None).expect("created");
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, "ink");
    assert!(press(&mut s, plain(Key::Enter)));
    assert!(s.palette_open(), "the palette stays open");
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some("Ink isn't compiled yet. Save & compile its board first.")
    );
    assert_ne!(s.ai_panel.ask_style.as_deref(), Some("ink"));

    s.close_command_palette();
    s.show_prompt();
    s.pick_ask_style("ink");
    assert_eq!(s.ai_panel.ask_style.as_deref(), Some("default"));
    assert_eq!(
        s.error.as_deref(),
        Some("Ink isn't compiled yet. Save & compile its board first.")
    );
}

#[test]
fn a_style_edited_after_its_compile_is_stale_until_compiled_again() {
    let _folder = test_folder("stale-refused");
    let slug = compiled_style("Ink");
    edit_board(&slug);
    let mut s = state();
    s.open_styles_mode();
    select_style(&mut s, &slug);
    assert_eq!(
        s.style_rows()
            .iter()
            .find(|row| row.kind == StyleRowKind::Style(slug.clone()))
            .and_then(|row| row.badge),
        Some("needs compile"),
        "the palette shows the stale status"
    );
    assert!(press(&mut s, plain(Key::Enter)));
    assert_eq!(
        s.command_palette.status.as_deref(),
        Some("Ink changed since its last compile. Save & compile its board first.")
    );
    assert!(s.palette_open());

    styles::compile(&slug).expect("compiled again");
    s.refresh_style_lists();
    select_style(&mut s, &slug);
    assert!(press(&mut s, plain(Key::Enter)));
    assert!(!s.palette_open(), "a compiled style opens Ask AI");
    assert_eq!(s.ai_panel.ask_style.as_deref(), Some(slug.as_str()));
}

#[test]
fn the_bar_hint_names_the_fix_until_the_board_is_compiled() {
    let _folder = test_folder("bar-hint");
    let slug = compiled_style("Ink");
    edit_board(&slug);
    let mut s = state();
    s.style_bar.board = Some((slug.clone(), "Ink".into()));
    s.style_bar.hint = s.style_bar_hint();
    assert_eq!(
        s.style_bar.hint.as_deref(),
        Some("Ink changed since its last compile. Save & compile its board first.")
    );
    styles::compile(&slug).expect("compiled");
    s.refresh_style_lists();
    assert_eq!(s.style_bar.hint, s.style_bar_hint());
    assert_eq!(s.style_bar.hint, None, "a compiled board shows no hint");
}

#[test]
fn an_ask_never_sends_a_stale_style() {
    let _folder = test_folder("ask-stale");
    let slug = compiled_style("Ink");
    edit_board(&slug);
    let mut s = state();
    s.client = Some(crate::ai::Client::dummy_for_test());
    s.show_prompt();
    s.ai_panel.ask_style = Some(slug.clone());
    s.prompt = rune::TextEdit::new("Draw a cache.");
    s.submit_prompt(&mut rune::Tx::default());
    assert_eq!(
        s.error.as_deref(),
        Some("Ink changed since its last compile. Save & compile its board first.")
    );
    assert_eq!(s.prompt.text, "Draw a cache.", "the prompt is kept");
    assert!(s.jobs.is_empty(), "no job is queued");
}

#[test]
fn a_follow_up_carries_the_original_jobs_style_and_keeps_the_session_model() {
    let mut request = crate::ai::Request {
        document: crate::scene::Document::default(),
        revision: 1,
        selection: Vec::new(),
        pointer: [0.0, 0.0],
        window: [1200.0, 800.0],
        dark: false,
        text: "make it red".into(),
        mode: crate::ai::Mode::Draw,
        model: String::new(),
        assets: None,
        region: None,
        style: None,
    };
    crate::app::jobs::carry_job_fields(
        &mut request,
        false,
        "example/other".into(),
        Some("ink".into()),
    );
    assert_eq!(
        request.style.as_deref(),
        Some("ink"),
        "the follow-up names the job's style, so its prompt repeats the style line"
    );
    assert!(
        request.model.is_empty(),
        "a follow-up keeps its session's model"
    );

    crate::app::jobs::carry_job_fields(
        &mut request,
        true,
        "example/fresh".into(),
        Some("default".into()),
    );
    assert_eq!(
        request.model, "example/fresh",
        "a fresh ask takes its per-ask model"
    );
    assert_eq!(request.style.as_deref(), Some("default"));
}

/// A fake service: one compile reply, then queued `crtalo.styles.list()` replies (the last repeats).
struct Scripted {
    compile: String,
    lists: Mutex<VecDeque<String>>,
}

impl Scripted {
    fn new(compile: Value, lists: Vec<Value>) -> Self {
        Self {
            compile: tool_reply(compile),
            lists: Mutex::new(VecDeque::from(
                lists.into_iter().map(tool_reply).collect::<Vec<_>>(),
            )),
        }
    }
}

fn tool_reply(body: Value) -> String {
    json!({"jsonrpc":"2.0","id":1,"result":{"isError":false,"content":[{"type":"text",
        "text": body.to_string()}]}})
    .to_string()
}

fn compile_started(slug: &str) -> Value {
    json!({"ok":true,"value":{"slug":slug,"by":"rules","bytes":12,"ai":"started","job":format!("style:{slug}")}})
}

fn listed(slug: &str, compiling: bool, by: &str, error: Option<&str>) -> Value {
    json!({"ok":true,"value":{"default":"default","styles":[
        {"slug":slug,"name":"Ink","compiling":compiling,"by":by,"error":error}
    ]}})
}

impl Forward for Scripted {
    fn post(&self, body: &str, _client: Option<&str>) -> Result<Option<String>, Failure> {
        let request: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let code = request
            .pointer("/params/arguments/code")
            .and_then(Value::as_str)
            .unwrap_or("");
        if code.contains("styles.list") {
            let mut lists = self.lists.lock().unwrap();
            let next = lists
                .pop_front()
                .unwrap_or_else(|| lists.back().cloned().unwrap_or_default());
            if lists.is_empty() {
                lists.push_back(next.clone());
            }
            Ok(Some(next))
        } else {
            Ok(Some(self.compile.clone()))
        }
    }
}

#[test]
fn ai_pass_tracks_its_background_completion_and_reports_ai() {
    let _folder = test_folder("async-ai-done");
    styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    let forward = Scripted::new(
        compile_started("ink"),
        vec![
            listed("ink", true, "rules", None),
            listed("ink", false, "ai", None),
        ],
    );
    let mut progress = Vec::new();
    let status =
        compile_outcome_tracked(Some(&forward), "ink", None, &mut |line| progress.push(line));
    assert_eq!(status, Ok("Compiled (AI)".to_owned()));
    assert_eq!(progress, vec![AI_RUNNING.to_owned()]);
}

#[test]
fn ai_pass_tracks_its_background_failure_without_losing_the_rules_line() {
    let _folder = test_folder("async-ai-fail");
    styles::create("Ink", None).expect("created");
    styles::compile("ink").unwrap();
    let forward = Scripted::new(
        compile_started("ink"),
        vec![
            listed("ink", true, "rules", None),
            listed(
                "ink",
                false,
                "rules",
                Some("the board changed while the AI pass ran: compile again"),
            ),
        ],
    );
    let error = compile_outcome(Some(&forward), "ink").unwrap_err();
    assert!(error.contains("Compiled (rules)"), "{error}");
    assert!(error.contains("the board changed"), "{error}");
}

#[test]
fn stale_compile_updates_are_ignored_after_switching_board() {
    let _folder = test_folder("stale-updates");
    let (_, board_a) = styles::create("Board A", None).expect("created a");
    let (_, board_b) = styles::create("Board B", None).expect("created b");
    let mut s = state();
    s.file = Some(board_a);
    s.poll_style_board();
    assert_eq!(
        s.style_bar.board.as_ref().map(|b| b.0.as_str()),
        Some("board-a")
    );
    s.style_bar.busy = true;
    s.style_bar.status = Some("Compiling…".into());
    s.style_bar.generation = 7;
    let (tx_old, rx_old) = channel();
    s.style_bar.rx = Some(rx_old);
    // Leaving the board cancels its worker and drops the old channel.
    s.file = Some(board_b);
    s.poll_style_board();
    assert_eq!(
        s.style_bar.board.as_ref().map(|b| b.0.as_str()),
        Some("board-b")
    );
    assert!(!s.style_bar.busy);
    assert!(s.style_bar.rx.is_none());
    assert!(s.style_bar.status.is_none());
    let _ = tx_old.send(CompileMessage {
        slug: "board-a".into(),
        generation: 7,
        result: Ok("Compiled (AI)".into()),
        done: true,
    });
    s.poll_style_board();
    assert!(
        s.style_bar.status.is_none(),
        "the old board's result never lands"
    );
    // A message carrying an old generation or another slug on the current channel is ignored too.
    let (tx, rx) = channel();
    s.style_bar.rx = Some(rx);
    s.style_bar.busy = true;
    s.style_bar.generation = 8;
    let _ = tx.send(CompileMessage {
        slug: "board-b".into(),
        generation: 7,
        result: Ok("stale".into()),
        done: true,
    });
    s.poll_style_board();
    assert!(s.style_bar.status.is_none());
    assert!(
        s.style_bar.busy,
        "a stale update does not finish the current compile"
    );
    let _ = tx.send(CompileMessage {
        slug: "other".into(),
        generation: 8,
        result: Ok("wrong board".into()),
        done: true,
    });
    s.poll_style_board();
    assert!(s.style_bar.status.is_none());
    assert!(s.style_bar.busy);
    let _ = tx.send(CompileMessage {
        slug: "board-b".into(),
        generation: 8,
        result: Ok("Compiled (AI)".into()),
        done: true,
    });
    s.poll_style_board();
    assert_eq!(s.style_bar.status.as_deref(), Some("Compiled (AI)"));
    assert!(!s.style_bar.busy);
}

#[test]
fn a_finished_compile_refreshes_the_hint_and_style_lists() {
    let _folder = test_folder("compile-refreshes-hint");
    let slug = compiled_style("Ink");
    edit_board(&slug);
    let mut s = state();
    s.file = Some(styles::board_path(&slug).expect("board"));
    s.poll_style_board();
    assert!(
        s.style_bar.hint.is_some(),
        "a stale board starts with the compile hint"
    );
    let (tx, rx) = channel();
    s.style_bar.rx = Some(rx);
    s.style_bar.busy = true;
    let generation = s.style_bar.generation;
    styles::compile(&slug).expect("compiled");
    let _ = tx.send(CompileMessage {
        slug: slug.clone(),
        generation,
        result: Ok("Compiled (AI)".into()),
        done: true,
    });
    s.poll_style_board();
    assert_eq!(s.style_bar.status.as_deref(), Some("Compiled (AI)"));
    assert_eq!(
        s.style_bar.hint, None,
        "the finished compile clears the hint"
    );
    assert_eq!(
        s.command_palette
            .styles
            .iter()
            .find(|style| style.slug == slug)
            .map(|style| style.stale),
        Some(false),
        "the palette sees the compiled style at once"
    );
}

#[test]
fn rules_only_compiles_locally_without_contacting_the_service_or_ai() {
    let _folder = test_folder("rules-only-local");
    styles::create("Ink", None).expect("created");
    let status = compile_rules_only("ink").expect("compiled");
    assert_eq!(status, RULES_ONLY_LOCAL);
    assert!(status.contains("Compiled (rules)"));
    assert!(status.contains("local rules only"));
    assert!(status.contains("not sent to AI"));
    assert!(styles::read("ink").is_ok(), "the rules pass wrote style.md");
    assert!(AI_DISCLOSURE.contains("sends this board"));
    assert!(AI_DISCLOSURE.contains("Rules only compiles locally"));
}

#[test]
fn rules_only_save_sets_a_local_pending_compile() {
    let _folder = test_folder("rules-only-pending");
    let (_, board) = styles::create("Ink", None).expect("created");
    let mut s = state();
    s.file = Some(board);
    s.poll_style_board();
    s.save_and_compile_rules_only();
    assert!(
        matches!(
            s.style_bar.pending,
            Some(PendingCompile {
                mode: CompileMode::RulesOnly,
                ..
            })
        ),
        "the bar's Rules only action queues the local rules compile"
    );
    assert_eq!(s.style_bar.status.as_deref(), Some("Saving…"));
}
