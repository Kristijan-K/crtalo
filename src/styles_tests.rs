//! Tests of the styles store and of the rules pass. Each test that touches the styles folder holds it through
//! `test_folder`, so the folder is a temporary one and the tests run one at a time on it.
use super::*;
use crate::persistence::read_document;
use crate::scene::Document;
use std::io::Write;

fn starter_doc() -> Document {
    read_document(starter_board().as_bytes()).expect("the starter board reads")
}

fn default_doc() -> Document {
    read_document(default_board().as_bytes()).expect("the default board reads")
}

fn slugs() -> Vec<String> {
    list().into_iter().map(|style| style.slug).collect()
}

#[test]
fn the_built_in_boards_and_default_style_read_from_the_binary() {
    let folder = test_folder("builtin");
    assert!(read_document(default_board().as_bytes()).is_ok());
    assert!(read_document(starter_board().as_bytes()).is_ok());
    assert!(default_doc().validate().is_ok() && starter_doc().validate().is_ok());
    let style = read(DEFAULT).unwrap();
    assert_eq!((style.name.as_str(), style.builtin), ("Default", true));
    assert!(style.markdown.starts_with("---\nname: Default\n"));
    let first = &list()[0];
    assert_eq!(
        (first.slug.as_str(), first.builtin, first.stale),
        ("default", true, false)
    );
    assert_eq!(slugs(), vec![DEFAULT.to_owned()], "nothing on disk yet");
    drop(folder);
}

#[test]
fn list_puts_default_first_then_the_persons_styles_by_name() {
    let _folder = test_folder("order");
    create("Blueprint", None).unwrap();
    create("alpha", None).unwrap();
    create("Charcoal", Some("default")).unwrap();
    assert_eq!(slugs(), ["default", "alpha", "blueprint", "charcoal"]);
    let charcoal = list().into_iter().find(|s| s.slug == "charcoal").unwrap();
    assert!(!charcoal.builtin && charcoal.stale && !charcoal.compiled);
}

#[test]
fn read_refuses_an_unknown_slug_with_the_list_of_styles() {
    let _folder = test_folder("unknown");
    create("Blueprint", None).unwrap();
    let error = read("nope").unwrap_err();
    assert_eq!(error, "No style 'nope'. Styles: default, blueprint");
    let uncompiled = read("blueprint").unwrap_err();
    assert!(uncompiled.contains("not compiled yet"), "{uncompiled}");
}

#[test]
fn create_takes_the_next_free_suffix_and_titles_the_board_by_its_name() {
    let _folder = test_folder("create");
    let (first, board) = create("Blueprint", None).unwrap();
    let (second, _) = create("  blueprint  ", None).unwrap();
    let (third, _) = create("Blueprint!", None).unwrap();
    assert_eq!(
        (first.as_str(), second.as_str(), third.as_str()),
        ("blueprint", "blueprint-2", "blueprint-3")
    );
    assert!(board.ends_with("blueprint/board.rune-canvas.json"));
    let document = read_document(&std::fs::read(&board).unwrap()).unwrap();
    assert_eq!(document.meta.title, "Blueprint");
    assert_eq!(document.elements.len(), starter_doc().elements.len());
    let meta: Value =
        serde_json::from_slice(&std::fs::read(board.with_file_name("meta.json")).unwrap()).unwrap();
    assert_eq!(meta, json!({"name": "Blueprint"}));
    assert_eq!(board_path("blueprint").unwrap(), board);
}

#[test]
fn create_copies_from_an_existing_style_and_refuses_bad_names() {
    let _folder = test_folder("copy");
    create("Source", None).unwrap();
    let (copy, board) = create("Copy", Some("source")).unwrap();
    assert_eq!(copy, "copy");
    assert_eq!(
        read_document(&std::fs::read(&board).unwrap())
            .unwrap()
            .meta
            .title,
        "Copy"
    );
    let (from_default, _) = create("Made from default", Some("default")).unwrap();
    assert_eq!(from_default, "made-from-default");
    assert!(
        create("Mine", Some("missing"))
            .unwrap_err()
            .starts_with("No style 'missing'")
    );
    for (name, why) in [
        ("Default", "reserved"),
        ("STARTER", "reserved"),
        ("   ", "empty"),
        ("!!!", "letter or digit"),
    ] {
        let error = create(name, None).unwrap_err();
        assert!(!error.is_empty(), "{why}: {error}");
    }
    let long = "a".repeat(61);
    assert!(create(&long, None).unwrap_err().contains("at most 60"));
    assert!(create(&"a".repeat(60), None).is_ok());
}

#[test]
fn slugify_keeps_letters_and_digits_joins_the_rest_and_caps_at_48() {
    assert_eq!(slugify("My Style: v2!"), "my-style-v2");
    assert_eq!(slugify("  --Hand drawn--  "), "hand-drawn");
    assert_eq!(slugify("!!!"), "");
    let long = slugify(&"ab ".repeat(40));
    assert!(long.len() <= 48 && !long.ends_with('-'), "{long}");
    assert!(
        valid_slug("a-1") && !valid_slug("") && !valid_slug("A") && !valid_slug(&"a".repeat(49))
    );
}

#[test]
fn the_styles_folder_comes_from_the_env_var_or_the_data_folder() {
    assert_eq!(dir_from_env(Some("/tmp/x".into())), PathBuf::from("/tmp/x"));
    let data = crate::paths::data_dir().join("styles");
    assert_eq!(dir_from_env(Some("".into())), data);
    assert_eq!(dir_from_env(None), data);
}

#[test]
fn a_symlinked_style_or_board_is_refused_and_never_listed() {
    let folder = test_folder("symlink");
    let (_, board) = create("Real", None).unwrap();
    let elsewhere = folder.dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::copy(&board, elsewhere.join(BOARD_FILE)).unwrap();
    std::fs::write(elsewhere.join(META_FILE), r#"{"name":"Linked"}"#).unwrap();
    std::os::unix::fs::symlink(&elsewhere, styles_dir().join("linked")).unwrap();
    assert_eq!(slugs(), ["default", "real"]);
    assert!(read("linked").is_err());
    assert!(board_path("linked").is_err());
    // A symlinked board file is refused by compile, not followed.
    let (_, other) = create("Other", None).unwrap();
    std::fs::remove_file(&other).unwrap();
    std::os::unix::fs::symlink(elsewhere.join(BOARD_FILE), &other).unwrap();
    assert!(compile("other").is_err());
    assert!(board_path("other").is_err());
}

#[test]
fn compile_writes_style_md_and_meta_then_only_a_changed_board_is_stale() {
    let _folder = test_folder("compile");
    let (slug, board) = create("Blueprint", Some("default")).unwrap();
    let compiled = compile(&slug).unwrap();
    assert_eq!(
        (compiled.slug.as_str(), compiled.by.as_str()),
        ("blueprint", "rules")
    );
    assert_eq!(compiled.bytes, compiled.markdown.len());
    assert!(
        compiled.markdown.contains("# Blueprint\n"),
        "{}",
        compiled.markdown
    );
    let info = list().into_iter().find(|s| s.slug == slug).unwrap();
    assert!(info.compiled && !info.stale);
    assert_eq!(info.by.as_deref(), Some("rules"));
    assert_eq!(read(&slug).unwrap().markdown, compiled.markdown);
    let meta: Value =
        serde_json::from_slice(&std::fs::read(board.with_file_name("meta.json")).unwrap()).unwrap();
    assert!(meta["board_digest"].as_str().is_some_and(|d| d.len() == 64));
    assert!(
        meta["compiled_at"].as_str().is_some()
            && meta["by"] == "rules"
            && meta["name"] == "Blueprint"
    );
    // Editing the board makes the style stale until it is compiled again.
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&board)
        .unwrap();
    writeln!(file).unwrap();
    assert!(list().into_iter().find(|s| s.slug == slug).unwrap().stale);
    compile(&slug).unwrap();
    assert!(!list().into_iter().find(|s| s.slug == slug).unwrap().stale);
    // A missing style.md is stale too.
    std::fs::remove_file(board.with_file_name("style.md")).unwrap();
    let info = list().into_iter().find(|s| s.slug == slug).unwrap();
    assert!(info.stale && !info.compiled);
}

#[test]
fn compile_refuses_the_default_style_and_an_oversize_board() {
    let _folder = test_folder("limits");
    assert!(compile(DEFAULT).unwrap_err().contains("already the style"));
    let (slug, board) = create("Huge", None).unwrap();
    let file = std::fs::File::create(&board).unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    assert!(compile(&slug).unwrap_err().contains("size limit"));
}

#[test]
fn style_md_is_capped_at_a_line_boundary_with_a_line_saying_it_was_cut() {
    let _folder = test_folder("cap");
    let (slug, _) = create("Long", None).unwrap();
    let markdown: String = (0..3000)
        .map(|n| format!("- a line of notes number {n}\n"))
        .collect();
    assert!(markdown.len() > 16 * 1024);
    write_markdown(&slug, &markdown, "ai").unwrap();
    let kept = read(&slug).unwrap().markdown;
    assert!(kept.len() <= 16 * 1024, "{}", kept.len());
    assert!(kept.contains("Cut here: style.md is limited to 16 KiB"));
    let cut_at = kept.find("\n_(Cut here").unwrap();
    assert!(
        markdown.starts_with(&kept[..cut_at]),
        "the kept text is whole lines"
    );
    assert_eq!(
        list()
            .into_iter()
            .find(|s| s.slug == slug)
            .unwrap()
            .by
            .as_deref(),
        Some("ai")
    );
    assert!(write_markdown(&slug, "x", "nobody").is_err());
    assert!(write_markdown(DEFAULT, "x", "ai").is_err());
}

#[test]
fn the_rules_pass_of_the_starter_board_has_six_sections_with_pins_notes_and_do_dont() {
    let out = compile_board(&starter_doc(), "Starter");
    for section in [
        "Lines",
        "Colour",
        "Shapes",
        "Words",
        "Diagrams",
        "Composition",
    ] {
        assert!(
            out.contains(&format!("\n## {section}\n")),
            "{section} missing:\n{out}"
        );
    }
    assert_eq!(
        out.lines().filter(|l| l.starts_with("## ")).count(),
        9,
        "{out}"
    );
    assert_eq!(out.matches("- Pin ").count(), 6, "{out}");
    assert!(out.contains("- Pin 1: Describe the example: what it shows and when to use it. (on freehand, brush ink, #1e1e1e, size 5)"));
    assert!(
        out.contains("## Notes for AI\n- Write what the style is for"),
        "{out}"
    );
    assert!(out.contains("\n## Do\n- freehand, brush ink, #1e1e1e, size 5\n- Long confident curves that meet end to start.\n"), "{out}");
    assert!(
        out.contains("\n## Don't\n- Endless single-loop outlines"),
        "{out}"
    );
    assert!(
        !out.contains("Style board"),
        "the title is not listed:\n{out}"
    );
    assert!(
        out.contains("summary: Write what the style is for"),
        "{out}"
    );
}

#[test]
fn the_rules_pass_of_the_default_board_has_its_sections_and_thirteen_pin_lines() {
    let out = compile_board(&default_doc(), "Default style");
    for section in [
        "Lines",
        "Brushes",
        "Colour",
        "Light and shade",
        "Diagrams",
        "Words",
        "Composition",
        "Annotation",
    ] {
        assert!(
            out.contains(&format!("\n## {section}\n")),
            "{section} missing:\n{out}"
        );
    }
    let legend = out
        .lines()
        .filter(|l| {
            l.starts_with("- Pin ")
                && l.split_whitespace()
                    .nth(2)
                    .is_some_and(|t| t.ends_with('.'))
        })
        .count();
    assert_eq!(legend, 13, "{out}");
    assert!(
        out.contains("- Pin 1. Construction: pencil #8d8f98, size 2–2.6."),
        "{out}"
    );
    assert!(
        out.contains("- Example: ellipse, #e03131, no fill"),
        "{out}"
    );
    assert!(
        out.contains("summary: Crtalo's house style."),
        "the subtitle is the summary:\n{out}"
    );
    assert!(
        out.contains("\n## Do\n- freehand, brush ink, #1e1e1e, size 5\n"),
        "{out}"
    );
}

#[test]
fn the_rules_pass_says_nothing_about_a_board_with_no_sections() {
    let text = r#"{"version":2,"meta":{"title":"T"},"elements":[
        {"id":"a","kind":"text","x":0,"y":0,"w":100,"h":20,"label":"Title"},
        {"id":"b","kind":"text","x":0,"y":30,"w":100,"h":20,"label":"Sub line"},
        {"id":"c","kind":"rect","x":0,"y":60,"w":40,"h":40}]}"#;
    let doc = read_document(text.as_bytes()).unwrap();
    let out = compile_board(&doc, "Plain");
    assert!(out.contains("summary: Sub line"), "{out}");
    assert!(
        out.contains("\n## Other\n- Example: rect, #5541bf, no fill\n"),
        "{out}"
    );
    assert!(!out.contains("- Title"), "the title is not listed:\n{out}");
}

#[test]
fn delete_removes_a_person_style_and_refuses_the_default() {
    let _folder = test_folder("delete");
    let (slug, _) = create("Gone soon", None).unwrap();
    assert!(delete(DEFAULT).unwrap_err().contains("cannot be deleted"));
    delete(&slug).unwrap();
    assert!(!slugs().contains(&slug));
    assert!(read(&slug).is_err());
    assert!(delete(&slug).is_err());
}

#[test]
fn slug_of_board_names_only_a_style_board_in_the_styles_folder() {
    let _folder = test_folder("slug-of");
    let (slug, board) = create("Board", None).unwrap();
    assert_eq!(slug_of_board(&board), Some(slug));
    assert_eq!(
        slug_of_board(&styles_dir().join("board/other.rune-canvas.json")),
        None
    );
    assert_eq!(
        slug_of_board(Path::new("/elsewhere/board/board.rune-canvas.json")),
        None
    );
    assert_eq!(
        slug_of_board(&styles_dir().join("starter/board.rune-canvas.json")),
        None
    );
    assert!(
        board_path(DEFAULT)
            .unwrap_err()
            .contains("no board to edit")
    );
}
