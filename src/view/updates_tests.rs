//! View tests for the update entry points and the Updates dialog. The dialog's state lives in
//! app/updates.rs; these tests check what is on screen and what a press does.
use crate::app::tests::state;
use crate::app::updates::{Available, Check, Run};
use crate::app::{AppState, Modal};
use crate::install::manifest::{Channel, Manifest};
use crate::view;
use crate::view::updates::last_checked_text;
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
