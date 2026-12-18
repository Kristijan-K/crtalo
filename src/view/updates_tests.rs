//! View tests for the update entry points and the Updates dialog. The dialog's state lives in
//! app/updates.rs; these tests check what is on screen and what a press does.
use crate::app::tests::state;
use crate::app::updates::{Available, Check, Run};
use crate::app::{AppState, Modal};
use crate::install::manifest::{Channel, Manifest};
use crate::view;
use crate::view::updates::{NoteBlock, last_checked_text, note_blocks};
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

fn click(rt: &mut Runtime<AppState>, key: &str) {
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))
        .rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.02);
}

fn installed(version: &str) -> Manifest {
    Manifest {
        manifest: 1,
        version: version.into(),
        commit: "a1b2c3d".into(),
        channel: Channel::Stable,
        launcher: "/opt/od/crtalo".into(),
        ..Default::default()
    }
}

fn available(version: &str, notes: &str) -> Available {
    Available {
        version: version.into(),
        reference: format!("v{version}"),
        commit: "e4f5a6b".into(),
        notes: notes.into(),
    }
}

#[test]
fn the_help_card_has_no_update_button() {
    let mut s = state();
    s.modal = Modal::Help;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(
        !has(&rt, "check-updates"),
        "Help should not offer Check for updates"
    );
    assert!(has(&rt, "help-close"));
}

#[test]
fn the_settings_check_opens_the_dialog_and_checks() {
    // No manifest, so the check has no launcher to start and no process runs in the test.
    let mut s = state();
    s.modal = Modal::Settings;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    // Jump to Updates first, as a person does, so the section's buttons are inside
    // the viewport (the dialog scrolls once content exceeds the card).
    click(&mut rt, "settings-jump-updates");
    assert!(has(&rt, "settings-check-updates"));
    click(&mut rt, "settings-check-updates");
    assert_eq!(rt.state.modal, Modal::Updates);
    assert!(has(&rt, "updates-dialog"));
}

#[test]
fn the_settings_switch_toggles_the_launch_check() {
    let mut s = state();
    s.modal = Modal::Settings;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    let before = rt.state.settings.update_check_on_launch;
    // Reach the Updates section through the jump nav first: the dialog scrolls
    // once content exceeds the card, and these buttons sit below the fold.
    click(&mut rt, "settings-jump-updates");
    assert!(has(&rt, "settings-auto-update"));
    click(&mut rt, "settings-auto-update");
    assert_eq!(rt.state.settings.update_check_on_launch, !before);
}

#[test]
fn without_an_installed_manifest_the_dialog_explains_and_offers_no_check() {
    let mut s = state();
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-dialog"));
    assert!(has(&rt, "updates-close"));
    assert!(!has(&rt, "updates-check"), "no check without an install");
}

#[test]
fn with_an_installed_manifest_the_dialog_offers_a_check() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-check"));
    assert!(!has(&rt, "updates-install"));
}

#[test]
fn checking_shows_cancel_and_cancel_closes_the_dialog() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Checking;
    s.modal = Modal::Updates;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-cancel"));
    click(&mut rt, "updates-cancel");
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn up_to_date_says_so_and_closes() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::UpToDate;
    s.modal = Modal::Updates;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-close"));
    click(&mut rt, "updates-close");
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn a_failed_check_offers_try_again() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Failed("The release list is offline.".into());
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-check"));
    assert!(has(&rt, "updates-close"));
}

#[test]
fn an_available_update_shows_its_notes_install_and_cancel() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Available(available("0.5.0", "- Faster ink\n- Fixed export"));
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-notes"));
    assert!(has(&rt, "updates-install"));
    assert!(has(&rt, "updates-cancel"));
    assert!(
        !has(&rt, "updates-skip"),
        "skip is only offered for the launch check"
    );
}

#[test]
fn an_update_from_the_launch_check_can_be_skipped() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Available(available("0.5.0", "- Faster ink"));
    s.updates.auto = true;
    s.modal = Modal::Updates;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-skip"));
    click(&mut rt, "updates-skip");
    assert_eq!(rt.state.modal, Modal::None);
    assert_eq!(rt.state.settings.skipped_update, "0.5.0");
}

#[test]
fn an_available_update_without_notes_says_none_were_published() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Available(available("0.5.0", "  "));
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(!has(&rt, "updates-notes"));
    assert!(has(&rt, "updates-install"));
}

#[test]
fn cancel_on_an_available_update_closes_the_dialog() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Available(available("0.5.0", "- Faster ink"));
    s.modal = Modal::Updates;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    click(&mut rt, "updates-cancel");
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn a_running_update_shows_one_progress_bar() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.installing = Some(available("0.5.0", "- Faster ink"));
    s.updates.run = Run::Running {
        phase: "build".into(),
        message: "Compiling the new build".into(),
    };
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-progress"));
    assert!(!has(&rt, "updates-install"));
    assert!(has(&rt, "updates-close"), "Hide keeps the update running");
}

#[test]
fn a_finished_update_shows_what_is_new_and_restart() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.5.0")));
    s.updates.installing = Some(available("0.5.0", "- Faster ink"));
    s.updates.run = Run::Done {
        installed: "0.5.0".into(),
        reload_chats: false,
        restart_windows: true,
    };
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-whats-new"));
    assert!(has(&rt, "updates-restart"));
    assert!(has(&rt, "updates-close"));
}

#[test]
fn a_finished_update_without_notes_says_it_is_installed() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.5.0")));
    s.updates.run = Run::Done {
        installed: "0.5.0".into(),
        reload_chats: true,
        restart_windows: false,
    };
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(!has(&rt, "updates-whats-new"));
    assert!(has(&rt, "updates-restart"));
}

#[test]
fn a_failed_update_offers_try_again() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.run = Run::Failed {
        message: "The download did not verify.".into(),
        rolled_back: true,
    };
    s.modal = Modal::Updates;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-retry"));
    assert!(has(&rt, "updates-close"));
    click(&mut rt, "updates-retry");
    assert_eq!(
        rt.state.updates.run,
        Run::Idle,
        "a retry clears the failure"
    );
    assert_eq!(rt.state.modal, Modal::Updates);
}

#[test]
fn an_offer_shows_a_pill_that_opens_the_dialog() {
    // No install here: a manifest from another build would show the restart pill instead.
    let mut s = state();
    s.updates.offer = Some("0.5.0".into());
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "update-offer"));
    click(&mut rt, "update-offer");
    assert_eq!(rt.state.modal, Modal::Updates);
    assert_eq!(rt.state.updates.offer, None);
}

#[test]
fn the_restart_pill_hides_the_offer() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.5.0")));
    s.updates.offer = Some("0.6.0".into());
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(
        has(&rt, "restart-to-update"),
        "the restart pill is on the chrome"
    );
    assert!(!has(&rt, "update-offer"), "the offer waits behind it");
}

#[test]
fn a_waiting_update_shows_the_restart_pill() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.5.0")));
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "restart-to-update"), "the pill is on the chrome");
}

#[test]
fn an_install_that_matches_this_build_shows_no_pill() {
    let mut s = state();
    s.updates
        .set_installed(Some(installed(crate::version::VERSION)));
    let mut same = installed(crate::version::VERSION);
    same.commit = crate::version::COMMIT.into();
    s.updates.set_installed(Some(same));
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(!has(&rt, "restart-to-update"));
}

#[test]
fn last_checked_says_today_yesterday_or_the_days() {
    const DAY: u64 = 86_400;
    let now = 10 * DAY;
    assert_eq!(last_checked_text(0, now), None, "never checked");
    assert_eq!(
        last_checked_text(now - 60, now).as_deref(),
        Some("Last checked today.")
    );
    assert_eq!(
        last_checked_text(now - DAY, now).as_deref(),
        Some("Last checked yesterday.")
    );
    assert_eq!(
        last_checked_text(now - 3 * DAY, now).as_deref(),
        Some("Last checked 3 days ago.")
    );
}

fn version(text: &str) -> NoteBlock {
    NoteBlock::Version(text.into())
}

fn bullet(text: &str) -> NoteBlock {
    NoteBlock::Bullet(text.into())
}

#[test]
fn a_single_version_heading_is_dropped() {
    let notes = "## [0.2.2] - 2026-12-12\n\n### Added\n\n- Faster ink.\n";
    assert_eq!(
        note_blocks(notes),
        vec![NoteBlock::Heading("Added".into()), bullet("Faster ink.")]
    );
}

#[test]
fn two_versions_are_both_kept_and_formatted() {
    let notes =
        "## [0.3.0] - 2026-12-20\n\n- New thing\n\n## [0.2.2] - 2026-12-12\n\n- Old thing\n";
    assert_eq!(
        note_blocks(notes),
        vec![
            version("0.3.0 · 2026-12-20"),
            bullet("New thing"),
            version("0.2.2 · 2026-12-12"),
            bullet("Old thing"),
        ]
    );
}

#[test]
fn headings_bullets_and_inline_markup_are_cleaned() {
    let notes = "#### Small\n* **Bold** and `code` and __under__\n- See [the guide](https://example.com/guide) or https://example.com\n";
    assert_eq!(
        note_blocks(notes),
        vec![
            NoteBlock::Heading("Small".into()),
            bullet("Bold and code and under"),
            bullet("See the guide or https://example.com"),
        ]
    );
}

#[test]
fn an_indented_line_joins_the_bullet_above_it() {
    let notes = "- First item that\n  wraps onto a second line\n- Second\n";
    assert_eq!(
        note_blocks(notes),
        vec![
            bullet("First item that wraps onto a second line"),
            bullet("Second"),
        ]
    );
}

#[test]
fn plain_text_with_no_markdown_is_text() {
    let notes = "Nothing special here.\nSecond line.\n\n\n";
    assert_eq!(
        note_blocks(notes),
        vec![
            NoteBlock::Text("Nothing special here.".into()),
            NoteBlock::Text("Second line.".into()),
        ]
    );
}

/// A real Windows install error with a long unbroken path, plus a 200-character path segment.
fn long_install_error() -> String {
    let segment = "x".repeat(200);
    format!(
        "The new build could not be installed: Crtalo install: Could not flush \
         C:\\Users\\Ana\\AppData\\Local\\Crtalo\\data\\versions\\unknown-20261213\\{segment}\\.crtalo.new.exe: \
         Access is denied. (os error 5)"
    )
}

#[test]
fn a_failed_update_keeps_a_long_error_path_inside_the_dialog() {
    for (w, h) in [(1280.0, 800.0), (800.0, 600.0)] {
        let mut s = state();
        s.updates.set_installed(Some(installed("0.4.0")));
        s.updates.run = Run::Failed {
            message: long_install_error(),
            rolled_back: false,
        };
        s.modal = Modal::Updates;
        let rt = rt_sized(s, w, h);
        let dialog = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("updates-dialog"))
            .expect("the update dialog is on screen");
        let card = dialog.rect;
        let prefix = format!("{}/", dialog.path);
        let mut checked = 0;
        for e in rt.elements() {
            if !e.path.starts_with(&prefix) {
                continue;
            }
            checked += 1;
            let [x, y, cw, ch] = e.rect;
            let inside = x >= card[0] - 0.5
                && x + cw <= card[0] + card[2] + 0.5
                && y >= card[1] - 0.5
                && y + ch <= card[1] + card[3] + 0.5;
            assert!(
                inside,
                "{w}x{h}: {:?} {:?} ({:?}) spills out of the dialog {card:?}",
                e.key, e.rect, e.text
            );
        }
        assert!(
            checked > 5,
            "{w}x{h}: only {checked} elements in the dialog"
        );
        // The raw error sits in its own bordered box that scrolls, under a short headline.
        let details = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("updates-error-box"))
            .unwrap_or_else(|| panic!("{w}x{h}: the error has no details box"));
        assert!(
            details.rect[3] <= 160.5,
            "{w}x{h}: details box {:?} is taller than its scroll limit",
            details.rect
        );
        let raw = long_install_error();
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(raw.as_str())),
            "{w}x{h}: the raw error text is not on screen"
        );
    }
}

fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))
        .rect
}

fn text_of(rt: &Runtime<AppState>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("{key} has no text"))
}

#[test]
fn cumulative_notes_put_upgrade_actions_before_the_notes_and_name_each_release() {
    let notes = "## [0.6.0] - 2026-12-22\n\n### Added\n- Big new feature\n\n### Before updating\n- **Restart the Crtalo service.**\n\n## [0.5.0] - 2026-12-20\n\n### Added\n- Skipped feature\n\n### Upgrade notes\n- **Run /reload in OpenCode chats.**\n- Your templates move to a new folder.\n";
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Available(available("0.6.0", notes));
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-upgrade-actions"));
    assert!(has(&rt, "updates-upgrade-summary"));
    assert!(has(&rt, "updates-notes"));
    let actions = rect_of(&rt, "updates-upgrade-actions");
    let notes_rect = rect_of(&rt, "updates-notes");
    assert!(
        actions[1] + actions[3] <= notes_rect[1] + 0.5,
        "upgrade actions sit above the release notes: {actions:?} vs {notes_rect:?}"
    );
    let summary = text_of(&rt, "updates-upgrade-summary");
    assert!(summary.contains("BEFORE UPDATING"), "{summary}");
    assert!(
        summary.contains("3 upgrade actions across 2 releases"),
        "{summary}"
    );
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    for expected in [
        "0.6.0 · 2026-12-22",
        "0.5.0 · 2026-12-20",
        "Restart the Crtalo service.",
        "Run /reload in OpenCode chats.",
        "Your templates move to a new folder.",
    ] {
        assert!(
            texts.iter().any(|t| t.contains(expected)),
            "missing {expected:?}: {texts:?}"
        );
    }
}

#[test]
fn cumulative_notes_with_upgrade_actions_fit_inside_the_dialog_at_small_size() {
    let notes = "## [0.6.0] - 2026-12-22\n\n### Upgrade notes\n- Restart the service.\n\n## [0.5.0] - 2026-12-20\n\n### Upgrade notes\n- Run /reload.\n- Restart Crtalo windows.\n";
    for (w, h) in [(1280.0, 800.0), (800.0, 600.0)] {
        let mut s = state();
        s.updates.set_installed(Some(installed("0.4.0")));
        s.updates.check = Check::Available(available("0.6.0", notes));
        s.modal = Modal::Updates;
        let rt = rt_sized(s, w, h);
        let dialog = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("updates-dialog"))
            .expect("dialog");
        let card = dialog.rect;
        assert!(
            card[0] >= 0.0
                && card[1] >= 0.0
                && card[0] + card[2] <= w + 0.5
                && card[1] + card[3] <= h + 0.5,
            "{w}x{h}: dialog {card:?} spills out of the window"
        );
        let prefix = format!("{}/", dialog.path);
        for e in rt.elements() {
            if !e.path.starts_with(&prefix) {
                continue;
            }
            let [x, y, cw, ch] = e.rect;
            assert!(
                x >= card[0] - 0.5
                    && x + cw <= card[0] + card[2] + 0.5
                    && y >= card[1] - 0.5
                    && y + ch <= card[1] + card[3] + 0.5,
                "{w}x{h}: {:?} {:?} ({:?}) spills out of {card:?}",
                e.key,
                e.rect,
                e.text
            );
        }
        assert!(has(&rt, "updates-install"));
    }
}

#[test]
fn update_preview_without_upgrade_notes_has_no_upgrade_box() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.4.0")));
    s.updates.check = Check::Available(available("0.5.0", "- Faster ink\n- Fixed export"));
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(!has(&rt, "updates-upgrade-actions"));
    assert!(has(&rt, "updates-notes"));
}

#[test]
fn a_finished_update_also_shows_upgrade_notes_before_the_release_notes() {
    let mut s = state();
    s.updates.set_installed(Some(installed("0.5.0")));
    s.updates.installing = Some(available(
        "0.5.0",
        "## [0.5.0] - 2026-12-20\n\n### Added\n- Faster ink\n\n### Upgrade notes\n- Run /reload.\n",
    ));
    s.updates.run = Run::Done {
        installed: "0.5.0".into(),
        reload_chats: true,
        restart_windows: true,
    };
    s.modal = Modal::Updates;
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "updates-upgrade-actions"));
    assert!(has(&rt, "updates-whats-new"));
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t.contains("Run /reload.")));
    assert!(texts.iter().any(|t| t.contains("UPGRADE NOTES")));
}
