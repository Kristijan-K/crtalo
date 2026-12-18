//! View tests for Help's tabs and the offline What's new view.
use crate::app::tests::state;
use crate::app::{AppState, Modal};
use crate::changelog;
use crate::version;
use crate::view;
use rune::{Env, Runtime};

fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
    let mut rt = Runtime::new(
        s,
        view::view,
        (w, h),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    rt
}

fn has(rt: &Runtime<AppState>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))
        .rect
}

fn click(rt: &mut Runtime<AppState>, key: &str) {
    let [x, y, w, h] = rect_of(rt, key);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.02);
}

fn texts(rt: &Runtime<AppState>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

fn text_of(rt: &Runtime<AppState>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("{key} has no text"))
}

fn inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

#[test]
fn help_opens_on_shortcuts_and_whats_new_shows_the_installed_release_offline() {
    let mut s = state();
    s.open_help();
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "help-scroll"));
    assert!(has(&rt, "help-tab-shortcuts"));
    assert!(has(&rt, "help-tab-whats-new"));
    for key in ["help-tutorials", "help-tour", "help-setup", "help-close"] {
        assert!(has(&rt, key), "{key} stays in the fixed Help footer");
    }
    click(&mut rt, "help-tab-whats-new");
    for key in [
        "help-whats-new-scroll",
        "whats-new-installed",
        "whats-new-date",
        "whats-new-highlights",
        "whats-new-release-0.13.1",
        "whats-new-full",
        "whats-new-unreleased",
        "help-tutorials",
        "help-tour",
        "help-setup",
        "help-close",
    ] {
        assert!(has(&rt, key), "{key} is on the What's new tab");
    }
    assert!(
        !has(&rt, "updates-check"),
        "Help does not check for updates"
    );
    let sections = changelog::bundled();
    let installed = changelog::installed_section(sections, version::VERSION)
        .expect("bundled changelog has the installed release");
    let date = installed.date().expect("installed release has a date");
    assert!(
        text_of(&rt, "whats-new-date").contains(date),
        "the installed release's date is shown"
    );
    assert!(
        texts(&rt)
            .iter()
            .any(|t| t.contains(&format!("What's new in Crtalo {}", version::VERSION))),
        "the installed version is shown"
    );
    let highlights = changelog::highlights(installed);
    assert!(!highlights.is_empty());
    let all = texts(&rt);
    assert!(
        all.iter().any(|t| t.contains(&highlights[0])),
        "the installed highlight is shown: {highlights:?}"
    );
}

#[test]
fn previous_releases_unreleased_and_full_changelog_navigate_and_unreleased_is_distinct() {
    let mut s = state();
    s.modal = Modal::Help;
    s.help.tab = crate::app::help::HelpTab::WhatsNew;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    click(&mut rt, "whats-new-release-0.13.1");
    assert!(has(&rt, "whats-new-back"));
    assert!(has(&rt, "whats-new-release-detail"));
    assert!(has(&rt, "whats-new-release-notes"));
    let all = texts(&rt);
    assert!(all.iter().any(|t| t.contains("Crtalo 0.13.1")));
    assert!(all.iter().any(|t| t.contains("2026-12-15")));
    click(&mut rt, "whats-new-back");
    assert!(has(&rt, "whats-new-installed"));

    click(&mut rt, "whats-new-open-unreleased");
    assert!(has(&rt, "whats-new-unreleased-detail"));
    let all = texts(&rt);
    assert!(
        all.iter()
            .any(|t| t.contains("UNRELEASED · IN DEVELOPMENT (NOT YET RELEASED)")),
        "unreleased notes say they are not released and have no date"
    );
    assert!(all.iter().any(|t| t.contains("Unreleased changes")));
    assert!(
        !all.iter()
            .any(|t| t.contains("Released 2026") && t.contains("Unreleased"))
    );
    click(&mut rt, "whats-new-back");

    click(&mut rt, "whats-new-full");
    for key in [
        "whats-new-full-title",
        "whats-new-unreleased-section",
        "whats-new-full-0.14.0",
        "whats-new-full-0.13.1",
        "whats-new-back",
    ] {
        assert!(has(&rt, key), "{key} is in the full changelog");
    }
    let all = texts(&rt);
    assert!(
        all.iter()
            .any(|t| t.contains("UNRELEASED · IN DEVELOPMENT (NOT YET RELEASED)")),
        "the full changelog separates Unreleased from dated releases"
    );
    assert!(
        all.iter().any(|t| t.contains("No release date yet")),
        "unreleased has no release date"
    );
    click(&mut rt, "whats-new-back");
    assert!(has(&rt, "whats-new-installed"));
}

#[test]
fn whats_new_tutorial_and_tour_navigation_works_from_the_tab() {
    let mut s = state();
    s.open_whats_new();
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "whats-new-installed"));
    click(&mut rt, "help-tutorials");
    assert_eq!(rt.state.modal, Modal::Tutorials);

    let mut s = state();
    s.guide.testing = false;
    s.open_whats_new();
    let mut rt = rt_sized(s, 1440.0, 900.0);
    click(&mut rt, "help-tour");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(
        rt.state.guide.tour.is_some(),
        "the tour starts from What's new"
    );
}

#[test]
fn whats_new_scrolls_readably_and_stays_inside_the_dialog_at_small_sizes() {
    for (w, h) in [(1440.0, 900.0), (1000.0, 640.0), (800.0, 600.0)] {
        let mut s = state();
        s.modal = Modal::Help;
        s.help.tab = crate::app::help::HelpTab::WhatsNew;
        s.help.view = crate::app::help::WhatsNewView::Full;
        let mut rt = rt_sized(s, w, h);
        let card = rect_of(&rt, "help-dialog");
        assert!(inside(card, [0.0, 0.0, w, h]), "card {card:?} in {w}x{h}");
        let scroll = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("help-whats-new-scroll"))
            .expect("the What's new body scrolls");
        assert!(
            inside(scroll.rect, card),
            "scroll {:?} inside card",
            scroll.rect
        );
        assert!(
            scroll.scroll_axes[1],
            "the What's new body scrolls vertically at {w}x{h}"
        );
        let close = rect_of(&rt, "help-close");
        assert!(
            inside(close, card),
            "Close stays inside the card at {w}x{h}"
        );
        assert!(
            scroll.rect[1] + scroll.rect[3] <= rect_of(&rt, "help-tutorials")[1] + 0.5,
            "the scroll area does not cover the tutorial footer at {w}x{h}"
        );
        // Wheel scrolling moves content inside the viewport without moving the dialog.
        let before = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("Persistent Live Share"))
            })
            .map(|e| e.rect[1])
            .expect("release text is present");
        rt.wheel(
            scroll.rect[0] + scroll.rect[2] / 2.0,
            scroll.rect[1] + scroll.rect[3] / 2.0,
            -600.0,
        );
        rt.frame(0.12);
        let after = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("Persistent Live Share"))
            })
            .map(|e| e.rect[1])
            .expect("release text is present after scrolling");
        assert!(
            after < before,
            "wheel scrolled the full changelog downward at {w}x{h}: {before} -> {after}"
        );
        assert_eq!(rect_of(&rt, "help-dialog"), card, "dialog stays put");
        // Scrolled content is clipped by the scroll viewport and stays horizontally inside the card.
        assert!(
            scroll.clips,
            "the scroll viewport clips its overflowing content"
        );
        let prefix = format!(
            "{}/",
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("help-dialog"))
                .expect("dialog")
                .path
        );
        for el in rt.elements() {
            if !el.path.starts_with(&prefix) {
                continue;
            }
            let [x, _, cw, _] = el.rect;
            assert!(
                x >= card[0] - 0.5 && x + cw <= card[0] + card[2] + 0.5,
                "{w}x{h}: {:?} {:?} ({:?}) runs past the card horizontally",
                el.key,
                el.rect,
                el.text
            );
        }
    }
}
