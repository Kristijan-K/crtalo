//! Lightweight checks for the standalone tutorial catalog. The module is included by path so
//! the catalog can be tested without the app's UI, GPU, model, or service.

#[path = "../src/tutorials.rs"]
mod tutorials;

use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn assert_one_sentence(summary: &str) {
    assert!(
        summary.ends_with('.'),
        "summary needs a full stop: {summary}"
    );
    assert!(
        !summary[..summary.len() - 1].contains(". "),
        "summary should be one sentence: {summary}"
    );
}

#[test]
fn every_card_has_complete_typed_content() {
    assert!(!tutorials::TUTORIALS.is_empty());
    assert_eq!(tutorials::all().len(), tutorials::TUTORIALS.len());

    for card in tutorials::TUTORIALS {
        assert!(!card.id.is_empty(), "a card has no id");
        assert!(!card.title.trim().is_empty(), "{} has no title", card.id);
        assert!(
            !card.summary.trim().is_empty(),
            "{} has no summary",
            card.id
        );
        assert_one_sentence(card.summary);
        assert!(!card.icon.trim().is_empty(), "{} has no icon", card.id);
        assert!(
            tutorials::ICON_KEYS.contains(&card.icon),
            "{} uses undeclared icon {}",
            card.id,
            card.icon
        );
        assert!(
            (3..=6).contains(&card.steps.len()),
            "{} has {} steps, expected 3 to 6",
            card.id,
            card.steps.len()
        );
        for step in card.steps {
            assert!(!step.trim().is_empty(), "{} has an empty step", card.id);
        }
        assert!(!card.keywords.is_empty(), "{} has no keywords", card.id);
        for keyword in card.keywords {
            assert!(
                !keyword.trim().is_empty(),
                "{} has an empty keyword",
                card.id
            );
        }
        if let Some(video) = card.video {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(video);
            assert!(path.is_file(), "{} points at missing demo {video}", card.id);
        }
    }
}

#[test]
fn ids_are_unique_and_categories_keep_a_stable_order() {
    let mut ids = HashSet::new();
    let mut titles = HashSet::new();
    let mut categories = Vec::new();

    for card in tutorials::TUTORIALS {
        assert!(ids.insert(card.id), "duplicate id {}", card.id);
        assert!(titles.insert(card.title), "duplicate title {}", card.title);
        if categories.last().copied() != Some(card.category) {
            assert!(
                !categories.contains(&card.category),
                "category {} appears in two places",
                card.category
            );
            categories.push(card.category);
        }
    }

    assert_eq!(categories, tutorials::CATEGORIES);
    for category in tutorials::CATEGORIES {
        assert!(
            !tutorials::in_category(category).is_empty(),
            "category {category} has no cards"
        );
    }
}

#[test]
fn search_matches_titles_keywords_categories_and_ids() {
    assert_eq!(tutorials::search("").len(), tutorials::TUTORIALS.len());
    assert_eq!(tutorials::search("   ").len(), tutorials::TUTORIALS.len());

    let ids = |query: &str| -> Vec<&'static str> {
        tutorials::search(query)
            .iter()
            .map(|card| card.id)
            .collect()
    };

    assert!(ids("SwImLaNe").contains(&"swimlanes"));
    assert!(ids("redact").contains(&"image-redact"));
    assert!(ids("privacy").contains(&"ai-privacy"));
    assert!(ids("ctrl+k").contains(&"ai-panel"));
    assert_eq!(ids("First steps").len(), 3);
    assert!(ids("region tidy").contains(&"region-tidy"));
    assert!(ids("timeline").contains(&"timeline"));
    assert!(ids("no-such-topic").is_empty());

    let expected: Vec<&str> = tutorials::TUTORIALS
        .iter()
        .filter(|card| tutorials::search("region").contains(card))
        .map(|card| card.id)
        .collect();
    assert_eq!(ids("region"), expected);
}

#[test]
fn search_matches_summaries_and_shortcuts() {
    let themes = tutorials::find("themes").expect("themes is a topic");
    assert!(themes.summary.to_lowercase().contains("switch"));
    assert!(!themes.title.to_lowercase().contains("switch"));
    assert!(
        !themes
            .keywords
            .iter()
            .any(|keyword| keyword.to_lowercase().contains("switch"))
    );
    assert!(
        tutorials::search("switch")
            .iter()
            .any(|card| card.id == "themes")
    );

    let copy_png = tutorials::find("copy-png").expect("copy-png is a topic");
    assert_eq!(copy_png.shortcut, "Ctrl+Shift+C");
    assert!(
        !copy_png
            .summary
            .to_lowercase()
            .contains(&copy_png.shortcut.to_lowercase())
    );
    assert!(
        !copy_png
            .keywords
            .iter()
            .any(|keyword| keyword.to_lowercase().contains("ctrl+shift+c"))
    );
    assert_eq!(
        tutorials::search("Ctrl+Shift+C")
            .iter()
            .map(|card| card.id)
            .collect::<Vec<_>>(),
        vec!["copy-png"]
    );
    assert!(
        tutorials::search("ctrl+shift+c")
            .iter()
            .any(|card| card.id == "copy-png")
    );

    // AND still applies across different fields: "switch" comes from the summary, "theme" from
    // the title and keywords.
    assert!(
        tutorials::search("switch theme")
            .iter()
            .any(|card| card.id == "themes")
    );
    assert!(tutorials::search("switch no-such-term").is_empty());
}

#[test]
fn topic_lookup_and_category_filter_work() {
    let card = tutorials::find("region-tidy").expect("region-tidy is a topic");
    assert_eq!(card.shortcut, "Z");
    assert_eq!(card.category, "AI & regions");
    assert!(tutorials::find("no-such-topic").is_none());

    let first_steps = tutorials::in_category("First steps");
    assert_eq!(first_steps.len(), 3);
    assert!(
        first_steps
            .iter()
            .all(|card| card.category == "First steps")
    );
}

#[test]
fn catalog_covers_every_skill_the_tutorials_promise() {
    for id in [
        "first-five-minutes",
        "pen-brushes-hands",
        "insert-shapes",
        "connectors-bind",
        "swimlanes",
        "erd-tables",
        "tables",
        "timeline",
        "charts",
        "paste-anything",
        "import-images",
        "image-crop-spotlight",
        "image-redact",
        "image-blur-pixelate",
        "pins",
        "callouts",
        "ai-panel",
        "ai-setup",
        "ai-privacy",
        "region-tidy",
        "region-ai",
        "chat-mcp",
        "live-window",
        "file-dialog",
        "history-versions",
        "autosave-recovery",
        "replay-drawing",
        "present",
        "frames-scenes",
        "export-drawing",
        "export-replay",
        "stamps",
        "templates",
        "merge",
        "conflict-compare",
        "persistent-share",
        "live-connections",
        "paste-as",
        "palette",
        "find-replace",
        "quality-inspector",
        "auto-layout",
        "boolean",
        "default-style",
        "import-ai-redraw",
    ] {
        assert!(tutorials::find(id).is_some(), "missing topic {id}");
    }
}

#[test]
fn documentation_index_matches_the_catalog() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/tutorials.md");
    let generated = tutorials::render_markdown();
    if std::env::var_os("CRTALO_REGEN_TUTORIAL_DOCS").is_some() {
        fs::write(&path, &generated).expect("write docs/tutorials.md");
    }
    let doc = fs::read_to_string(&path).expect("docs/tutorials.md exists");
    assert_eq!(
        doc, generated,
        "docs/tutorials.md is generated from src/tutorials.rs; regenerate it with CRTALO_REGEN_TUTORIAL_DOCS=1 cargo test --locked -j 2 --test tutorial_catalog"
    );

    assert_eq!(
        doc.matches("**ID** `").count(),
        tutorials::TUTORIALS.len(),
        "docs should index every card exactly once"
    );
    for category in tutorials::CATEGORIES {
        assert!(
            doc.contains(&format!("## {category}")),
            "missing heading {category}"
        );
    }
    for card in tutorials::TUTORIALS {
        assert!(
            doc.contains(&format!("**ID** `{}`", card.id)),
            "{} missing from docs",
            card.id
        );
        assert!(
            doc.contains(&format!("### {}", card.title)),
            "{} title missing from docs",
            card.id
        );
        assert!(
            doc.contains(card.summary),
            "{} summary missing from docs",
            card.id
        );
        assert!(
            doc.contains(&format!("**Keywords:** {}", card.keywords.join(", "))),
            "{} keywords missing from docs",
            card.id
        );
        let shortcut = if card.shortcut.is_empty() {
            "—".to_owned()
        } else {
            format!("`{}`", card.shortcut)
        };
        assert!(
            doc.contains(&format!(
                "**ID** `{}` · **Shortcut** {shortcut} · **Icon** `{}`",
                card.id, card.icon
            )),
            "{} header missing from docs",
            card.id
        );
        for (index, step) in card.steps.iter().enumerate() {
            assert!(
                doc.contains(&format!("{}. {step}", index + 1)),
                "{} step {} missing from docs",
                card.id,
                index + 1
            );
        }
        if let Some(video) = card.video {
            assert!(
                doc.contains(&format!("**Demo:** [{video}](../{video})")),
                "{} demo link missing from docs",
                card.id
            );
        }
    }
}

#[test]
fn beginner_workflows_group_is_prominent_and_complete() {
    assert_eq!(tutorials::CATEGORIES[0], "First steps");
    assert_eq!(tutorials::CATEGORIES[1], "Everyday workflows");
    let workflows = tutorials::in_category("Everyday workflows");
    for id in [
        "templates",
        "merge",
        "conflict-compare",
        "paste-as",
        "palette",
        "find-replace",
        "quality-inspector",
        "auto-layout",
        "boolean",
    ] {
        assert!(
            workflows.iter().any(|card| card.id == id),
            "{id} should be in the prominent Everyday workflows group"
        );
    }

    let mut seen = HashSet::new();
    for id in tutorials::BEGINNER_PATH {
        assert!(seen.insert(*id), "beginner path lists {id} twice");
        assert!(
            tutorials::find(id).is_some(),
            "beginner path names missing topic {id}"
        );
    }
    assert_eq!(
        tutorials::beginner_path().len(),
        tutorials::BEGINNER_PATH.len()
    );
    assert_eq!(tutorials::beginner_path()[0].id, "first-five-minutes");
    for id in [
        "palette",
        "templates",
        "paste-as",
        "find-replace",
        "quality-inspector",
        "auto-layout",
        "boolean",
        "merge",
        "conflict-compare",
        "persistent-share",
        "live-connections",
    ] {
        assert!(
            seen.contains(id),
            "the beginner workflow path should include {id}"
        );
    }

    let doc = tutorials::render_markdown();
    assert!(doc.contains("## Beginner workflows"));
    for card in tutorials::beginner_path() {
        assert!(
            doc.contains(card.title),
            "beginner path entry {} missing from docs",
            card.id
        );
    }
}

#[test]
fn shortcuts_are_well_formed_and_documented() {
    let keyboard = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/keyboard-shortcuts.md"),
    )
    .expect("docs/keyboard-shortcuts.md exists");
    let features =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/features.md"))
            .expect("docs/features.md exists");
    let reference = format!("{keyboard}\n{features}");

    let modifiers = ["Ctrl", "Alt", "Shift", "Meta"];
    for card in tutorials::TUTORIALS {
        if card.shortcut.is_empty() {
            continue;
        }
        for alternative in card.shortcut.split(" or ") {
            for part in alternative.split('/').flat_map(|part| part.split(',')) {
                let token = part.trim();
                assert!(
                    !token.is_empty(),
                    "{} has an empty shortcut part in {:?}",
                    card.id,
                    card.shortcut
                );
                if !token.contains('+') {
                    let valid = token == "?"
                        || token == "`"
                        || token == "Tab"
                        || (1..=2).contains(&token.len())
                            && token
                                .chars()
                                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit());
                    assert!(
                        valid,
                        "{} has an unexpected single-key shortcut {token:?}",
                        card.id
                    );
                } else {
                    let pieces: Vec<&str> = token.split('+').map(str::trim).collect();
                    assert!(
                        pieces.len() >= 2 && pieces.iter().all(|piece| !piece.is_empty()),
                        "{} has a malformed shortcut token {token:?}",
                        card.id
                    );
                    let (last, mods) = pieces.split_last().unwrap();
                    assert!(
                        mods.iter().all(|m| modifiers.contains(m)),
                        "{} uses an unknown modifier in {token:?}",
                        card.id
                    );
                    assert!(
                        !last.is_empty()
                            && last
                                .chars()
                                .all(|ch| ch.is_ascii_alphanumeric() || "?=+-".contains(ch)),
                        "{} ends {token:?} with an invalid key",
                        card.id
                    );
                }
                assert!(
                    reference.contains(token),
                    "{} shortcut token {token:?} is not documented in the keyboard or feature reference",
                    card.id
                );
            }
        }
    }
}

#[test]
fn cards_state_current_limits_and_workflows() {
    let card = |id: &str| tutorials::find(id).unwrap_or_else(|| panic!("missing {id}"));
    let text = |id: &str| {
        let c = card(id);
        format!(
            "{} {} {} {}",
            c.title,
            c.summary,
            c.keywords.join(" "),
            c.steps.join(" ")
        )
        .to_lowercase()
    };

    // Replay export lengths and the Slides fallback.
    let replay = text("export-replay");
    assert!(
        replay.contains("2 to 300 seconds"),
        "replay length is 2-300"
    );
    assert!(
        !replay.contains("2 to 60"),
        "old 60-second limit must be gone"
    );
    assert!(replay.contains("slides"), "slides style is documented");
    assert!(
        replay.contains("falls back to draw"),
        "slides without scenes falls back to Draw"
    );

    // Smart Import shows the Original pane only when an original rendering is available.
    let smart = text("smart-import");
    assert!(smart.contains("original pane appears only when"));
    assert!(smart.contains("converted preview"));
    assert!(smart.contains("64 mib"));

    // Share is a chooser between Quick link and Persistent link...
    let share = text("live-share");
    assert!(share.contains("share chooser"));
    assert!(share.contains("quick link") && share.contains("persistent link"));

    // Persistent links: durations, default and expiry notice.
    let persistent = text("persistent-share");
    for needle in [
        "1, 7 or 30 days",
        "30 by default",
        "three days before expiry",
        "no never option",
        "0.14.0",
    ] {
        assert!(
            persistent.contains(needle),
            "persistent share missing {needle:?}"
        );
    }

    // Live connections states and controls.
    let connections = text("live-connections");
    for needle in [
        "active",
        "paused",
        "expired",
        "drawing missing",
        "service offline",
        "stop all",
        "allow persistent links",
        "rotate",
        "revoke",
        "renew",
        "join log",
        "merge a copy",
    ] {
        assert!(
            connections.contains(needle),
            "live connections missing {needle:?}"
        );
    }

    // Job states are queued, running, succeeded or failed (never "done").
    let http_jobs = text("http-jobs");
    assert!(http_jobs.contains("queued, running, succeeded or failed"));
    assert!(!http_jobs.contains("running, or done"));
    assert!(http_jobs.contains("202") && http_jobs.contains("interrupted"));

    // Conflict approval names the exact fields and external_digest.
    let conflict = text("headless-conflict");
    assert!(conflict.contains("external_digest"));
    assert!(conflict.contains("accept_external: true"));
    assert!(conflict.contains("crtalo.open"));
    assert!(conflict.contains("not a merge"));

    // Privacy covers the style board AI pass and agent-specific data paths.
    let privacy = text("ai-privacy");
    assert!(privacy.contains("ai pass"));
    assert!(privacy.contains("style board"));
    assert!(privacy.contains("rules text"));
    assert!(privacy.contains("vision models"));
    assert!(privacy.contains("text only"));

    // Palette mode order: Shift+Tab once Styles, twice Templates.
    for id in ["palette", "templates", "default-style"] {
        let card_text = text(id);
        assert!(
            card_text.contains("shift+tab once") && card_text.contains("twice"),
            "{id} must explain Shift+Tab once Styles and twice Templates"
        );
        assert!(
            card_text.contains("styles") && card_text.contains("templates"),
            "{id} names Styles and Templates"
        );
    }

    // Other fixed limits and promised behaviour.
    let templates = text("templates");
    assert!(templates.contains("16 mib") && templates.contains("60 characters"));
    assert!(templates.contains("no built-in templates") || templates.contains("no compile step"));
    let redraw = text("import-ai-redraw");
    assert!(redraw.contains("8,000 characters"));
    assert!(redraw.contains("automatic result"));
    let layout = text("auto-layout");
    assert!(
        layout.contains("0–1000")
            && layout.contains("alt+shift+l")
            && layout.contains("alt+shift+r")
    );
    let boolean = text("boolean");
    assert!(boolean.contains("64 rings") && boolean.contains("alt+shift+u"));
    let inspector = text("quality-inspector");
    assert!(inspector.contains("alt+i") && inspector.contains("confirm apply"));
    let find = text("find-replace");
    assert!(find.contains("ctrl+f") && find.contains("one undo step"));
    let paste_as = text("paste-as");
    assert!(paste_as.contains("only when that representation is actually present"));
    let merge = text("merge");
    assert!(merge.contains("one undo") && merge.contains("three-way"));
    let compare = text("conflict-compare");
    assert!(
        compare.contains("compare")
            && compare.contains("base")
            && compare.contains("ours")
            && compare.contains("theirs")
    );
}
