//! Tests for the install flow. Each test builds its own scratch `OPENDRAW_HOME` under the system temporary
//! folder, passes every input as a parameter, and never reads or changes the process environment.

use super::cli::{check_build_allowed, is_installed_copy, parse_install_args, path_contains};
use super::integrate::{self, MANAGED_MARKER, desktop_entry, install_skill, shortcut_script};
use super::manifest::{self, Channel, Manifest, Source};
use super::swap::{replace_dir, replace_file, stale_name};
use super::versions::{self, parse_version_line};
use super::{InstallOptions, bundle_root, info_plist, install, place_macos_bundle};
use crate::canvas_api::skill;
use crate::paths::{Dirs, PathEnv, Platform, resolve};
use crate::version;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A fresh folder under the system temporary folder, unique per call.
fn scratch(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "opendraw-install-test-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch folder");
    dir
}

/// The folders of a scratch `OPENDRAW_HOME` on this platform.
fn dirs_in(home: &Path) -> Dirs {
    let env = PathEnv {
        opendraw_home: Some(home.to_path_buf()),
        temp_dir: Some(std::env::temp_dir()),
        ..Default::default()
    };
    resolve(&env, Platform::current()).expect("scratch layout resolves")
}

fn fake_binary(dir: &Path, name: &str, text: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("create folder");
    let path = dir.join(name);
    fs::write(&path, text).expect("write fake binary");
    path
}

fn options(source: PathBuf) -> InstallOptions {
    InstallOptions {
        source,
        shim: None,
        from_checkout: None,
        channel: None,
        integration: false,
        live: false,
    }
}

#[test]
fn first_install_places_the_program_and_writes_the_manifest() {
    let home = scratch("first");
    let dirs = dirs_in(&home);
    let source = fake_binary(&home.join("build"), "opendraw-build", "build one");

    let outcome = install(&dirs, &options(source)).expect("install");

    assert_eq!(fs::read(&dirs.launcher).expect("launcher"), b"build one");
    assert!(outcome.kept.is_none(), "a first install keeps nothing");
    let saved = manifest::load(&dirs)
        .expect("load")
        .expect("manifest written");
    assert_eq!(saved.version, version::VERSION);
    assert_eq!(saved.commit, version::COMMIT);
    assert_eq!(saved.channel, Channel::Stable);
    assert!(!saved.dirty);
    assert!(saved.source.is_none());
    assert_eq!(saved.launcher, dirs.launcher);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn second_install_keeps_the_previous_build_for_rollback() {
    let home = scratch("second");
    let dirs = dirs_in(&home);
    let first = fake_binary(&home.join("build"), "one", "build one");
    install(&dirs, &options(first)).expect("first install");
    let second = fake_binary(&home.join("build"), "two", "build two");

    let outcome = install(&dirs, &options(second)).expect("second install");

    assert_eq!(fs::read(&dirs.launcher).expect("launcher"), b"build two");
    let kept = outcome.kept.expect("the first build is kept");
    assert_eq!(kept.version, version::VERSION);
    assert_eq!(fs::read(&kept.path).expect("kept copy"), b"build one");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn keeping_builds_prunes_to_the_newest_two() {
    let home = scratch("prune");
    let dirs = dirs_in(&home);
    fs::create_dir_all(dirs.launcher.parent().expect("parent")).expect("bin folder");
    for (version, commit) in [
        ("0.1.0", "aaa1111"),
        ("0.2.0", "bbb2222"),
        ("0.3.0", "ccc3333"),
    ] {
        fs::write(&dirs.launcher, format!("build {version}")).expect("launcher");
        versions::keep_previous(&dirs, &dirs.launcher, version, commit).expect("keep");
    }

    let builds = versions::list(&dirs);
    let versions_kept: Vec<&str> = builds.iter().map(|b| b.version.as_str()).collect();
    assert_eq!(versions_kept, ["0.3.0", "0.2.0"]);
    assert!(!dirs.data.join("versions").join("0.1.0-aaa1111").exists());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn manifest_round_trips_and_a_newer_manifest_is_refused() {
    let home = scratch("manifest");
    let dirs = dirs_in(&home);
    let record = Manifest {
        manifest: manifest::MANIFEST_VERSION,
        version: "0.2.0".into(),
        commit: "abc1234".into(),
        channel: Channel::Edge,
        dirty: true,
        source: Some(Source {
            remote: "https://example.invalid/opendraw.git".into(),
            checkout: None,
            build_dir: home.join("source"),
        }),
        launcher: dirs.launcher.clone(),
        previous: Vec::new(),
        installed_at: "2026-12-07T15:00:00Z".into(),
    };
    fs::create_dir_all(&dirs.data).expect("data folder");
    manifest::save(&dirs, &record).expect("save");
    assert_eq!(manifest::load(&dirs).expect("load"), Some(record.clone()));

    fs::write(
        manifest::path(&dirs),
        r#"{"manifest": 99, "version": "9.0.0"}"#,
    )
    .expect("newer file");
    assert!(
        manifest::load(&dirs).is_err(),
        "a newer manifest is refused"
    );
    assert!(
        manifest::save(&dirs, &record).is_err(),
        "a newer manifest is not overwritten"
    );
    assert!(
        fs::read_to_string(manifest::path(&dirs))
            .expect("still there")
            .contains("99")
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn desktop_entry_names_the_launcher_and_carries_the_marker() {
    let text = desktop_entry(Path::new("/home/u/.local/bin/opendraw"));
    assert!(text.contains("Exec=\"/home/u/.local/bin/opendraw\" --file %F"));
    assert!(text.contains("Icon=opendraw"));
    assert!(text.contains("X-OpenDraw-Managed=true"));
    assert!(
        text.lines()
            .next()
            .is_some_and(|first| first.contains(MANAGED_MARKER))
    );
}

#[test]
fn desktop_entry_quotes_paths_with_spaces_and_doubles_percent() {
    let text = desktop_entry(Path::new("/home/u/My Apps/50%/opendraw"));
    assert!(text.contains("Exec=\"/home/u/My Apps/50%%/opendraw\" --file %F"));
}

#[cfg(target_os = "linux")]
#[test]
fn customised_desktop_entry_is_left_alone() {
    let home = scratch("customised");
    let dirs = dirs_in(&home);
    let desktop = dirs.applications.join("opendraw.desktop");
    fs::create_dir_all(&dirs.applications).expect("applications");
    let original = "[Desktop Entry]\nName=My OpenDraw\nExec=/usr/bin/mine\n";
    fs::write(&desktop, original).expect("own entry");

    let report = integrate::integrate(&dirs, false);

    assert_eq!(fs::read_to_string(&desktop).expect("still there"), original);
    assert_eq!(report.skipped_customised, vec![desktop]);
    let _ = fs::remove_dir_all(home);
}

#[cfg(target_os = "linux")]
#[test]
fn legacy_desktop_entry_from_the_old_script_is_adopted() {
    let home = scratch("legacy");
    let dirs = dirs_in(&home);
    let desktop = dirs.applications.join("opendraw.desktop");
    fs::create_dir_all(&dirs.applications).expect("applications");
    let legacy = format!(
        "[Desktop Entry]\nType=Application\nName=OpenDraw\nExec={} --file %F\nIcon=opendraw\n",
        dirs.launcher.display()
    );
    fs::write(&desktop, &legacy).expect("legacy entry");

    let report = integrate::integrate(&dirs, false);

    let text = fs::read_to_string(&desktop).expect("entry");
    assert!(
        text.contains("X-OpenDraw-Managed=true"),
        "the legacy entry is rewritten"
    );
    assert!(report.written.contains(&desktop));
    assert!(report.skipped_customised.is_empty());
    let _ = fs::remove_dir_all(home);
}

#[cfg(target_os = "linux")]
#[test]
fn managed_desktop_entry_is_replaced_and_icons_are_written() {
    let home = scratch("managed");
    let dirs = dirs_in(&home);
    let desktop = dirs.applications.join("opendraw.desktop");
    fs::create_dir_all(&dirs.applications).expect("applications");
    fs::write(
        &desktop,
        "# old\n[Desktop Entry]\nName=OpenDraw\nX-OpenDraw-Managed=true\n",
    )
    .expect("old");

    let report = integrate::integrate(&dirs, false);

    assert!(
        fs::read_to_string(&desktop)
            .expect("entry")
            .contains(&format!("Exec=\"{}\"", dirs.launcher.display()))
    );
    assert!(dirs.icons.join("scalable/apps/opendraw.svg").is_file());
    assert!(dirs.icons.join("256x256/apps/opendraw.png").is_file());
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn skill_install_writes_every_file_and_replaces_only_its_folder() {
    let home = scratch("skill");
    let dirs = dirs_in(&home);
    let skills = dirs.opencode_config.join("skills");
    fs::create_dir_all(skills.join("opendraw")).expect("old skill folder");
    fs::write(skills.join("opendraw").join("stale.md"), "old").expect("stale file");
    fs::create_dir_all(skills.join("other")).expect("other skill");
    fs::write(skills.join("other").join("SKILL.md"), "keep").expect("other file");

    let target = install_skill(&dirs).expect("install skill");

    for file in skill::FILES {
        assert_eq!(
            fs::read_to_string(target.join(file.path)).expect(file.path),
            file.text
        );
    }
    assert_eq!(
        fs::read_to_string(target.join("VERSION")).expect("VERSION"),
        version::long()
    );
    assert!(
        !target.join("stale.md").exists(),
        "the old folder is replaced"
    );
    assert!(!skills.join("opendraw.new").exists());
    assert_eq!(
        fs::read_to_string(skills.join("other").join("SKILL.md")).expect("other"),
        "keep"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn integration_notes_when_opencode_is_not_installed() {
    let home = scratch("no-opencode");
    let dirs = dirs_in(&home);
    let report = integrate::integrate(&dirs, false);
    assert!(
        report
            .notes
            .iter()
            .any(|n| n.contains("OpenCode is not installed"))
    );
    assert!(!dirs.opencode_config.join("skills").exists());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn info_plist_carries_the_version_and_the_bundle_identity() {
    let text = info_plist("0.2.0");
    assert!(text.contains("<key>CFBundleShortVersionString</key><string>0.2.0</string>"));
    assert!(text.contains("<string>dev.opendraw.OpenDraw</string>"));
    assert!(text.contains("<key>LSMinimumSystemVersion</key><string>11.0</string>"));
    assert!(text.contains("<key>NSHighResolutionCapable</key><true/>"));
    assert!(text.contains("<key>CFBundleExecutable</key><string>opendraw</string>"));
}

#[test]
fn macos_bundle_is_assembled_and_swapped_in_twice() {
    let home = scratch("bundle");
    let bundle = home.join("Applications").join("OpenDraw.app");
    let first = fake_binary(&home, "one", "bundle one");
    let second = fake_binary(&home, "two", "bundle two");

    let warnings = place_macos_bundle(&bundle, &first, "opendraw", "0.2.0", false).expect("first");
    assert!(warnings.is_empty());
    place_macos_bundle(&bundle, &second, "opendraw", "0.3.0", false).expect("second");

    assert_eq!(
        fs::read(bundle.join("Contents/MacOS/opendraw")).expect("binary"),
        b"bundle two"
    );
    assert!(
        fs::read_to_string(bundle.join("Contents/Info.plist"))
            .expect("plist")
            .contains("<string>0.3.0</string>")
    );
    assert!(bundle.join("Contents/Resources/opendraw.icns").is_file());
    assert!(!home.join("Applications").join("OpenDraw.app.new").exists());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn bundle_root_finds_the_app_folder_around_the_launcher() {
    assert_eq!(
        bundle_root(Path::new(
            "/Users/u/Applications/OpenDraw.app/Contents/MacOS/opendraw"
        )),
        Some(PathBuf::from("/Users/u/Applications/OpenDraw.app"))
    );
    assert_eq!(bundle_root(Path::new("/home/u/.local/bin/opendraw")), None);
}

#[test]
fn replace_file_swaps_the_content_and_removes_the_staged_copy() {
    let home = scratch("replace-file");
    let target = fake_binary(&home, "app", "old");
    let staged = fake_binary(&home, "app.staged", "new");

    replace_file(&staged, &target).expect("replace");

    assert_eq!(fs::read(&target).expect("target"), b"new");
    assert!(!staged.exists());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn replace_dir_swaps_the_folder_and_leaves_no_old_copy() {
    let home = scratch("replace-dir");
    let target = home.join("app");
    fs::create_dir_all(&target).expect("target");
    fs::write(target.join("old.txt"), "old").expect("old file");
    let staged = home.join("app.new");
    fs::create_dir_all(&staged).expect("staged");
    fs::write(staged.join("new.txt"), "new").expect("new file");

    replace_dir(&staged, &target).expect("replace");

    assert!(target.join("new.txt").is_file());
    assert!(!target.join("old.txt").exists());
    let leftovers: Vec<_> = fs::read_dir(&home)
        .expect("home")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".old-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn stale_names_match_only_old_launcher_copies() {
    assert!(stale_name("opendraw.old.exe", "opendraw"));
    assert!(stale_name("opendraw.old-2.exe", "opendraw"));
    assert!(stale_name("opendraw.old.com", "opendraw"));
    assert!(!stale_name("opendraw.exe", "opendraw"));
    assert!(!stale_name("opendraw-cli.exe", "opendraw"));
    assert!(!stale_name("other.old.exe", "opendraw"));
}

#[test]
fn shortcut_script_doubles_single_quotes() {
    let script = shortcut_script(
        Path::new("C:\\Users\\O'Neil\\Start\\OpenDraw.lnk"),
        Path::new("C:\\Users\\O'Neil\\opendraw.exe"),
    );
    assert!(script.contains("'C:\\Users\\O''Neil\\Start\\OpenDraw.lnk'"));
    assert!(script.contains("$s.IconLocation = 'C:\\Users\\O''Neil\\opendraw.exe,0'"));
}

#[test]
fn version_line_parses_and_a_missing_one_falls_back() {
    assert_eq!(
        parse_version_line("opendraw 0.1.0 (abc1234, linux-x86_64)\n"),
        Some(("0.1.0".to_string(), "abc1234".to_string()))
    );
    assert_eq!(parse_version_line("something else"), None);

    let home = scratch("describe");
    let not_a_program = fake_binary(&home, "opendraw", "not runnable");
    let (version, commit) = versions::describe(&not_a_program);
    assert_eq!(version, "unknown");
    assert_eq!(commit.len(), 8, "the fallback commit is a YYYYMMDD date");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn debug_builds_are_refused_unless_a_scratch_home_is_set() {
    assert!(check_build_allowed(true, false).is_err());
    assert!(check_build_allowed(true, true).is_ok());
    assert!(check_build_allowed(false, false).is_ok());
}

#[test]
fn the_installed_copy_is_recognised_and_other_programs_are_not() {
    let home = scratch("installed-copy");
    let launcher = fake_binary(&home, "launcher", "x");
    let other = fake_binary(&home, "other", "y");
    assert!(is_installed_copy(&launcher, &launcher));
    assert!(!is_installed_copy(&other, &launcher));
    assert!(!is_installed_copy(&launcher, &home.join("missing")));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn install_arguments_accept_both_flag_forms_and_reject_unknown_ones() {
    let args: Vec<String> = [
        "--from-checkout",
        "/src/opendraw",
        "--channel=edge",
        "--skip-integration",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let parsed = parse_install_args(&args).expect("parses");
    assert_eq!(parsed.from_checkout, Some(PathBuf::from("/src/opendraw")));
    assert_eq!(parsed.channel, Some(Channel::Edge));
    assert!(parsed.skip_integration);

    let bad: Vec<String> = vec!["--frobnicate".into()];
    assert!(parse_install_args(&bad).is_err());
    let missing: Vec<String> = vec!["--channel".into()];
    assert!(parse_install_args(&missing).is_err());
    let bad_channel: Vec<String> = vec!["--channel".into(), "nightly".into()];
    assert!(parse_install_args(&bad_channel).is_err());
}

#[test]
fn windows_path_lookup_ignores_case_and_trailing_slashes() {
    let dir = Path::new(r"C:\Users\u\AppData\Local\Programs\OpenDraw");
    assert!(path_contains(
        r"C:\Windows;c:\users\u\appdata\local\programs\opendraw\;D:\x",
        dir
    ));
    assert!(!path_contains(r"C:\Windows;D:\x", dir));
}

#[test]
fn a_checkout_install_records_the_checkout_in_the_manifest() {
    let home = scratch("checkout");
    let dirs = dirs_in(&home);
    let source = fake_binary(&home.join("build"), "opendraw", "built");
    let mut opts = options(source);
    opts.from_checkout = Some(home.join("not-a-git-checkout"));

    install(&dirs, &opts).expect("install");

    let saved = manifest::load(&dirs).expect("load").expect("manifest");
    assert_eq!(saved.channel, Channel::Checkout);
    let source = saved.source.expect("checkout recorded");
    assert_eq!(source.checkout, Some(home.join("not-a-git-checkout")));
    assert_eq!(source.build_dir, dirs.data.join("source"));
    assert!(
        saved.dirty,
        "a folder that is not a git checkout is treated as dirty"
    );
    let _ = fs::remove_dir_all(home);
}
