//! View tests for the update entry points and the Updates dialog. The dialog's state lives in
//! app/updates.rs; these tests check what is on screen and what a press does.
use crate::app::tests::state;
use crate::app::{AppState, Modal};
use crate::install::manifest::{Channel, Manifest};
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
        launcher: "/opt/od/opendraw".into(),
        ..Default::default()
    }
}

#[test]
fn the_help_card_offers_check_for_updates_and_opens_the_dialog() {
    let mut s = state();
    s.modal = Modal::Help;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(
        has(&rt, "check-updates"),
        "Help has no Check for updates button"
    );
    click(&mut rt, "check-updates");
    assert_eq!(rt.state.modal, Modal::Updates);
    assert!(has(&rt, "updates-dialog"));
}

#[test]
fn settings_offers_check_for_updates() {
    let mut s = state();
    s.modal = Modal::Settings;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "settings-check-updates"));
    click(&mut rt, "settings-check-updates");
    assert_eq!(rt.state.modal, Modal::Updates);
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
