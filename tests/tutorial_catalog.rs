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
        "single-file",
        "history-versions",
        "autosave-recovery",
        "replay-drawing",
        "present",
        "frames-scenes",
        "export-drawing",
        "export-replay",
        "stamps",
    ] {
        assert!(tutorials::find(id).is_some(), "missing topic {id}");
    }
}

#[test]
fn documentation_index_matches_the_catalog() {
    let doc = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/tutorials.md"))
        .expect("docs/tutorials.md exists");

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
            doc.contains(card.title),
            "{} title missing from docs",
            card.id
        );
        assert!(
            doc.contains(card.summary),
            "{} summary missing from docs",
            card.id
        );
    }
}
