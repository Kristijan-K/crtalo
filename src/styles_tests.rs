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

/// Every line that starts a bullet, asserted unique: a board never lists the same line twice.
fn assert_no_repeated_lines(out: &str) {
    let mut seen = std::collections::HashSet::new();
    for line in out.lines().filter(|l| l.starts_with("- ")) {
        assert!(seen.insert(line), "repeated line {line:?} in:\n{out}");
    }
}

/// The ## headings of a compiled style, in order.
fn headings(out: &str) -> Vec<&str> {
    out.lines().filter_map(|l| l.strip_prefix("## ")).collect()
}

#[test]
fn the_rules_pass_of_the_starter_board_is_six_sections_one_pin_each_and_one_notes_section() {
    let out = compile_board(&starter_doc(), "Starter");
    assert_eq!(
        headings(&out),
        [
            "Lines & brushes",
            "Stages",
            "Colour",
            "Diagrams",
            "Text",
            "Composition",
            "Notes for AI"
        ],
        "{out}"
    );
    for n in 1..=6 {
        assert_eq!(
            out.matches(&format!("\n- Pin {n}: Describe")).count(),
            1,
            "pin {n}:\n{out}"
        );
    }
    assert_eq!(out.matches("- Pin ").count(), 6, "{out}");
    assert!(out.contains("\n- Pin 1: Describe the line: brush, size, colour (on freehand, brush ink, #1e1e1e, size 5)\n"), "{out}");
    assert!(out.contains("\n- Labels: Title, Body text\n"), "{out}");
    assert!(
        out.contains("\n## Notes for AI\n- Write a general rule for the AI here\n"),
        "{out}"
    );
    // The placeholder sticky is not the summary: the board's subtitle is.
    assert!(
        out.starts_with("---\nname: Starter\nsummary: Rename this board, replace each example, and write a note on each pin."),
        "{out}"
    );
    assert_no_repeated_lines(&out);
}

#[test]
fn the_rules_pass_of_the_default_board_attaches_each_legend_and_lists_nothing_twice() {
    let out = compile_board(&default_doc(), "Default style");
    assert_eq!(
        headings(&out),
        [
            "Lines & brushes",
            "Stages",
            "Colour",
            "Diagrams",
            "Text",
            "Composition",
            "Notes for AI"
        ],
        "no Pin notes section, and one Notes section:\n{out}"
    );
    // Pins 1 to 13 each appear once, with their legend text as their note.
    for n in 1..=13 {
        let lines: Vec<&str> = out
            .lines()
            .filter(|l| l.starts_with(&format!("- Pin {n}: ")))
            .collect();
        assert_eq!(lines.len(), 1, "pin {n}:\n{out}");
    }
    assert!(out.contains("\n- Pin 1: Construction: pencil #8d8f98, size 2–2.6, loose ovals and axes. Stays faintly visible under the ink. (on freehand, brush pencil, #8d8f98, size 2.3)\n"), "{out}");
    assert!(out.contains("\n- Pin 13: Composition: one focal point, drawing spans 60–90% of the page, margin 40–80 units. (on freehand, brush ink, #1e1e1e, size 4)\n"), "{out}");
    assert!(
        !out.contains("Pin 1. Construction"),
        "a legend is not listed again:\n{out}"
    );
    // Pins sit under their own section, in number order.
    let stages = &out[out.find("\n## Stages\n").unwrap()..out.find("\n## Colour\n").unwrap()];
    let (p5, p6, p7) = (
        stages.find("- Pin 5:").unwrap(),
        stages.find("- Pin 6:").unwrap(),
        stages.find("- Pin 7:").unwrap(),
    );
    assert!(p5 < p6 && p6 < p7, "{stages}");
    let diagrams = &out[out.find("\n## Diagrams\n").unwrap()..out.find("\n## Text\n").unwrap()];
    assert!(diagrams.contains("- Pin 10: Spacing"), "{diagrams}");
    // Notes: the five stickies, in the one Notes section.
    let notes = &out[out.find("\n## Notes for AI\n").unwrap()..];
    assert_eq!(notes.matches("\n- ").count(), 5, "{notes}");
    assert!(
        out.contains(
            "- Draw in stages and look between them. Never a whole picture in one program.\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "summary: Draw in stages and look between them. Never a whole picture in one program.\n"
        ),
        "{out}"
    );
    // Examples: identical ones collapse with a count, and the labels are one line when short.
    assert!(
        out.contains("\n- Example: freehand, brush ink, #1e1e1e, size 1.2 (×3)\n"),
        "{out}"
    );
    assert!(
        out.contains("\n- Labels: ink, pencil, marker, highlighter\n"),
        "{out}"
    );
    assert_no_repeated_lines(&out);
}

#[test]
fn the_rules_pass_applies_legends_order_captions_examples_and_do_dont_on_a_small_board() {
    let text = r##"{"version":2,"meta":{"title":"T"},"elements":[
        {"id":"title","kind":"text","x":0,"y":-120,"w":300,"h":30,"label":"Synthetic"},
        {"id":"sub","kind":"text","x":0,"y":-90,"w":300,"h":20,"label":"Subtitle here"},
        {"id":"rules","kind":"rect","x":0,"y":0,"w":400,"h":300},
        {"id":"rules_h","kind":"text","x":10,"y":10,"w":380,"h":30,"label":"Rules"},
        {"id":"pin3","kind":"ellipse","x":40,"y":32,"w":20,"h":20,"label":"3","pin":true,"group":"g3"},
        {"id":"pin2","kind":"ellipse","x":40,"y":112,"w":20,"h":20,"label":"2","pin":true,"group":"g2"},
        {"id":"pin1","kind":"ellipse","x":40,"y":192,"w":20,"h":20,"label":"1","pin":true,"group":"g1"},
        {"id":"note1","kind":"text","x":70,"y":192,"w":200,"h":20,"label":"Own note","group":"g1"},
        {"id":"short","kind":"text","x":200,"y":40,"w":150,"h":20,"label":"Short label"},
        {"id":"long","kind":"text","x":200,"y":70,"w":180,"h":20,"label":"A much longer plain text line here"},
        {"id":"r0","kind":"rect","x":10,"y":240,"w":10,"h":10,"style":{"stroke":"#000000","fill":"transparent"}},
        {"id":"r1","kind":"rect","x":42,"y":240,"w":10,"h":10,"style":{"stroke":"#000001","fill":"transparent"}},
        {"id":"r2","kind":"rect","x":74,"y":240,"w":10,"h":10,"style":{"stroke":"#000002","fill":"transparent"}},
        {"id":"r3","kind":"rect","x":106,"y":240,"w":10,"h":10,"style":{"stroke":"#000003","fill":"transparent"}},
        {"id":"r4","kind":"rect","x":138,"y":240,"w":10,"h":10,"style":{"stroke":"#000004","fill":"transparent"}},
        {"id":"r5","kind":"rect","x":170,"y":240,"w":10,"h":10,"style":{"stroke":"#000005","fill":"transparent"}},
        {"id":"r6","kind":"rect","x":202,"y":240,"w":10,"h":10,"style":{"stroke":"#000006","fill":"transparent"}},
        {"id":"r7","kind":"rect","x":234,"y":240,"w":10,"h":10,"style":{"stroke":"#000007","fill":"transparent"}},
        {"id":"r8","kind":"rect","x":266,"y":240,"w":10,"h":10,"style":{"stroke":"#000008","fill":"transparent"}},
        {"id":"r9","kind":"rect","x":298,"y":240,"w":10,"h":10,"style":{"stroke":"#000009","fill":"transparent"}},
        {"id":"r10","kind":"rect","x":330,"y":240,"w":10,"h":10,"style":{"stroke":"#00000a","fill":"transparent"}},
        {"id":"r11","kind":"rect","x":362,"y":240,"w":10,"h":10,"style":{"stroke":"#00000b","fill":"transparent"}},
        {"id":"do","kind":"rect","x":600,"y":0,"w":200,"h":100,"label":"Do"},
        {"id":"do_text","kind":"text","x":620,"y":30,"w":160,"h":20,"label":"Use bold ink"},
        {"id":"dont","kind":"rect","x":600,"y":120,"w":200,"h":80,"label":"Don't"},
        {"id":"legend2","kind":"text","x":600,"y":400,"w":300,"h":20,"label":"Pin 2. Two note"},
        {"id":"notes","kind":"rect","x":0,"y":500,"w":400,"h":200},
        {"id":"notes_h","kind":"text","x":10,"y":510,"w":380,"h":30,"label":"Notes for AI"},
        {"id":"s1","kind":"sticky","x":20,"y":550,"w":150,"h":80,"label":"Keep lines loose"},
        {"id":"s2","kind":"sticky","x":600,"y":600,"w":150,"h":80,"label":"Second note"}]}"##;
    let doc = read_document(text.as_bytes()).unwrap();
    let out = compile_board(&doc, "Small");
    assert!(
        out.starts_with("---\nname: Small\nsummary: Keep lines loose\n"),
        "{out}"
    );
    assert_eq!(headings(&out), ["Rules", "Notes for AI", "Do"], "{out}");
    // Pins in number order; the legend of pin 2 is its note and is not listed again; pin 3 has no text.
    let rules = &out[out.find("\n## Rules\n").unwrap()..out.find("\n## Notes for AI\n").unwrap()];
    let (p1, p2, p3) = (
        rules.find("- Pin 1: Own note").unwrap(),
        rules.find("- Pin 2: Two note").unwrap(),
        rules.find("- Pin 3 (on").unwrap(),
    );
    assert!(p1 < p2 && p2 < p3, "{rules}");
    assert!(!out.contains("Pin 2. Two note"), "{out}");
    // Plain texts are not all short, so each is its own line.
    assert!(
        rules.contains("\n- Short label\n- A much longer plain text line here\n"),
        "{rules}"
    );
    // Examples: at most 8 lines, then the rest counted.
    assert_eq!(rules.matches("- Example: ").count(), 8, "{rules}");
    assert!(rules.contains("- … and "), "{rules}");
    assert!(rules.contains("more examples"), "{rules}");
    // Do lists what it holds; Don't holds nothing and makes no section; the Notes section takes every sticky.
    assert!(out.contains("\n## Do\n- Use bold ink\n"), "{out}");
    assert!(!out.contains("Don't"), "{out}");
    assert_eq!(out.matches("## Notes for AI").count(), 1, "{out}");
    assert!(
        out.contains("\n## Notes for AI\n- Keep lines loose\n- Second note\n"),
        "{out}"
    );
    assert!(!out.contains("## Other"), "{out}");
    assert_no_repeated_lines(&out);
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

#[test]
fn the_default_is_the_built_in_style_until_a_person_sets_another() {
    let _folder = test_folder("default-slug");
    assert_eq!(default_slug(), DEFAULT);
    create("Blueprint", None).unwrap();
    compile("blueprint").unwrap();
    set_default("blueprint").unwrap();
    assert_eq!(default_slug(), "blueprint");
    assert!(
        settings_path().is_file(),
        "the choice is kept in settings.json"
    );
    let listed = list();
    assert_eq!(
        listed
            .iter()
            .filter(|s| s.is_default)
            .map(|s| s.slug.as_str())
            .collect::<Vec<_>>(),
        ["blueprint"]
    );
    assert!(
        !listed[0].is_default,
        "the built-in one is no longer the default"
    );
    set_default(DEFAULT).unwrap();
    assert_eq!(default_slug(), DEFAULT);
    assert!(
        !settings_path().exists(),
        "setting default removes the override"
    );
    assert!(list()[0].is_default);
}

#[test]
fn set_default_refuses_an_unknown_slug_with_the_list_and_writes_nothing() {
    let _folder = test_folder("default-unknown");
    create("Blueprint", None).unwrap();
    let error = set_default("nope").unwrap_err();
    assert_eq!(error, "No style 'nope'. Styles: default, blueprint");
    assert!(!settings_path().exists());
    assert_eq!(default_slug(), DEFAULT);
}

#[test]
fn a_default_that_no_longer_exists_falls_back_and_delete_resets_the_default() {
    let _folder = test_folder("default-gone");
    create("Blueprint", None).unwrap();
    compile("blueprint").unwrap();
    set_default("blueprint").unwrap();
    fs::write(settings_path(), br#"{"default": "ghost"}"#).unwrap();
    assert_eq!(
        default_slug(),
        DEFAULT,
        "a missing style is not the default"
    );
    set_default("blueprint").unwrap();
    delete("blueprint").unwrap();
    assert!(!settings_path().exists(), "deleting the default resets it");
    create("Blueprint", None).unwrap();
    assert_eq!(
        default_slug(),
        DEFAULT,
        "a style made again under that slug is not the default"
    );
}

#[test]
fn a_symlinked_settings_file_is_never_read_or_written() {
    let folder = test_folder("default-link");
    create("Blueprint", None).unwrap();
    compile("blueprint").unwrap();
    let target = folder.dir.join("elsewhere.json");
    fs::write(&target, br#"{"default": "blueprint"}"#).unwrap();
    std::os::unix::fs::symlink(&target, settings_path()).unwrap();
    assert_eq!(
        default_slug(),
        DEFAULT,
        "a symlinked settings file is not read"
    );
    let error = set_default("default").unwrap_err();
    assert!(error.contains("not a plain file"), "{error}");
    let error = set_default("blueprint").unwrap_err();
    assert!(error.contains("not a plain file"), "{error}");
    assert_eq!(
        fs::read(&target).unwrap(),
        br#"{"default": "blueprint"}"#,
        "the target is untouched"
    );
}

#[test]
fn set_default_refuses_a_style_that_is_not_compiled_and_a_deleted_style_md_falls_back() {
    let _folder = test_folder("default-compiled");
    create("Blueprint", None).unwrap();
    let error = set_default("blueprint").unwrap_err();
    assert_eq!(
        error,
        "Blueprint isn't compiled yet. Save & compile its board first."
    );
    assert!(!settings_path().exists(), "nothing is written");
    compile("blueprint").unwrap();
    set_default("blueprint").unwrap();
    assert_eq!(default_slug(), "blueprint");
    fs::remove_file(folder_of("blueprint").join(STYLE_FILE)).unwrap();
    assert_eq!(
        default_slug(),
        DEFAULT,
        "a default without a readable style.md is not used"
    );
    assert!(read(DEFAULT).unwrap().builtin);
}
