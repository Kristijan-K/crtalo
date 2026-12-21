//! Tests for the install flow. Each test builds its own scratch `CRTALO_HOME` under the system temporary
//! folder, passes every input as a parameter, and never reads or changes the process environment.

use super::cli::{check_build_allowed, is_installed_copy, parse_install_args, path_contains};
use super::integrate::{
    self, MANAGED_MARKER, SkillLink, SkillOutcome, desktop_entry, install_skill, shortcut_script,
};
use super::manifest::{self, Channel, Manifest, Source};
use super::swap::{replace_dir, replace_file, stale_name};
use super::versions::{self, parse_version_line};
use super::{InstallOptions, bundle_root, info_plist, install, place_macos_bundle};
use crate::agents::{self, Agent};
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
        "crtalo-install-test-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch folder");
    dir
}

/// The folders of a scratch `CRTALO_HOME` on this platform.
fn dirs_in(home: &Path) -> Dirs {
    let env = PathEnv {
        crtalo_home: Some(home.to_path_buf()),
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
    let source = fake_binary(&home.join("build"), "crtalo-build", "build one");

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
            remote: "https://example.invalid/crtalo.git".into(),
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
    let text = desktop_entry(Path::new("/home/u/.local/bin/crtalo"));
    assert!(text.contains("Exec=\"/home/u/.local/bin/crtalo\" --file %F"));
    assert!(text.contains("Icon=crtalo"));
    assert!(text.contains("X-Crtalo-Managed=true"));
    assert!(
        text.lines()
            .next()
            .is_some_and(|first| first.contains(MANAGED_MARKER))
    );
}

#[test]
fn desktop_entry_quotes_paths_with_spaces_and_doubles_percent() {
    let text = desktop_entry(Path::new("/home/u/My Apps/50%/crtalo"));
    assert!(text.contains("Exec=\"/home/u/My Apps/50%%/crtalo\" --file %F"));
}

#[cfg(target_os = "linux")]
#[test]
fn customised_desktop_entry_is_left_alone() {
    let home = scratch("customised");
    let dirs = dirs_in(&home);
    let desktop = dirs.applications.join("crtalo.desktop");
    fs::create_dir_all(&dirs.applications).expect("applications");
    let original = "[Desktop Entry]\nName=My Crtalo\nExec=/usr/bin/mine\n";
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
    let desktop = dirs.applications.join("crtalo.desktop");
    fs::create_dir_all(&dirs.applications).expect("applications");
    let legacy = format!(
        "[Desktop Entry]\nType=Application\nName=Crtalo\nExec={} --file %F\nIcon=crtalo\n",
        dirs.launcher.display()
    );
    fs::write(&desktop, &legacy).expect("legacy entry");

    let report = integrate::integrate(&dirs, false);

    let text = fs::read_to_string(&desktop).expect("entry");
    assert!(
        text.contains("X-Crtalo-Managed=true"),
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
    let desktop = dirs.applications.join("crtalo.desktop");
    fs::create_dir_all(&dirs.applications).expect("applications");
    fs::write(
        &desktop,
        "# old\n[Desktop Entry]\nName=Crtalo\nX-Crtalo-Managed=true\n",
    )
    .expect("old");

    let report = integrate::integrate(&dirs, false);

    assert!(
        fs::read_to_string(&desktop)
            .expect("entry")
            .contains(&format!("Exec=\"{}\"", dirs.launcher.display()))
    );
    assert!(dirs.icons.join("scalable/apps/crtalo.svg").is_file());
    assert!(dirs.icons.join("256x256/apps/crtalo.png").is_file());
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn skill_install_writes_every_file_and_replaces_only_the_shared_copy() {
    let home = scratch("skill");
    let dirs = dirs_in(&home);
    let canonical = agents::canonical_skill_dir(&dirs);
    fs::create_dir_all(&canonical).expect("old shared copy");
    fs::write(canonical.join("stale.md"), "old").expect("stale file");
    let other = dirs.opencode_config.join("skills").join("other");
    fs::create_dir_all(&other).expect("other skill");
    fs::write(other.join("SKILL.md"), "keep").expect("other file");

    let target = install_skill(&dirs).expect("install skill");

    assert_eq!(target, canonical);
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
        "the old copy is replaced"
    );
    assert!(!canonical.with_file_name("crtalo.new").exists());
    assert_eq!(
        fs::read_to_string(other.join("SKILL.md")).expect("other"),
        "keep"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn integration_links_nothing_when_no_agent_is_set_up() {
    let home = scratch("no-agents");
    let dirs = dirs_in(&home);
    let report = integrate::integrate(&dirs, false);
    assert_eq!(report.skills.len(), 5);
    assert!(
        report
            .skills
            .iter()
            .all(|link| link.outcome == SkillOutcome::Skipped)
    );
    assert!(agents::canonical_skill_dir(&dirs).join("VERSION").is_file());
    for agent in Agent::ALL {
        assert!(!agent.skills_dir(&dirs).exists(), "{}", agent.slug());
    }
    let _ = fs::remove_dir_all(home);
}

/// The outcome for each agent, by slug, so the tests can read a report at a glance.
fn outcome_of(links: &[SkillLink], agent: Agent) -> SkillOutcome {
    links
        .iter()
        .find(|link| link.agent == agent)
        .map(|link| link.outcome)
        .expect("every agent has a line")
}

#[cfg(unix)]
fn is_link_to(path: &Path, target: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
        && fs::read_link(path).expect("link") == target
}

#[cfg(unix)]
#[test]
fn skill_links_go_only_to_present_agents() {
    let home = scratch("present-only");
    let dirs = dirs_in(&home);
    install_skill(&dirs).expect("shared copy");
    let present = |agent: Agent| matches!(agent, Agent::Claude | Agent::Codex);

    let (links, warnings) = integrate::link_skills(&dirs, &present, false);

    assert!(warnings.is_empty(), "{warnings:?}");
    let canonical = agents::canonical_skill_dir(&dirs);
    assert!(is_link_to(&Agent::Claude.skill_path(&dirs), &canonical));
    assert!(is_link_to(&Agent::Codex.skill_path(&dirs), &canonical));
    assert_eq!(outcome_of(&links, Agent::Claude), SkillOutcome::Linked);
    assert_eq!(outcome_of(&links, Agent::Codex), SkillOutcome::Linked);
    for agent in [Agent::OpenCode, Agent::Agy, Agent::Gemini] {
        assert_eq!(outcome_of(&links, agent), SkillOutcome::Skipped);
        assert!(
            !agent.skills_dir(&dirs).exists(),
            "an absent agent gets no folder: {}",
            agent.slug()
        );
    }
    let _ = fs::remove_dir_all(home);
}

#[cfg(unix)]
#[test]
fn every_agent_shares_one_copy_and_a_rerun_changes_nothing() {
    let home = scratch("shared");
    let dirs = dirs_in(&home);
    install_skill(&dirs).expect("shared copy");
    let everyone = |_: Agent| true;
    let canonical = agents::canonical_skill_dir(&dirs);

    // Codex's folder is the shared ~/.agents/skills, read by OpenCode and Gemini CLI too. Each
    // target in the table is listed once, and every one links to the same copy.
    let paths: Vec<PathBuf> = agents::skill_targets(&dirs)
        .into_iter()
        .map(|(_, path)| path)
        .collect();
    assert_eq!(
        paths.iter().collect::<std::collections::HashSet<_>>().len(),
        paths.len()
    );
    assert!(paths.contains(&dirs.agent_home.join(".agents/skills/crtalo")));

    let (first, _) = integrate::link_skills(&dirs, &everyone, false);
    for agent in Agent::ALL {
        assert_eq!(outcome_of(&first, agent), SkillOutcome::Linked);
        assert!(is_link_to(&agent.skill_path(&dirs), &canonical));
    }

    let (second, warnings) = integrate::link_skills(&dirs, &everyone, false);
    assert!(warnings.is_empty());
    for agent in Agent::ALL {
        assert_eq!(outcome_of(&second, agent), SkillOutcome::AlreadyLinked);
    }
    let _ = fs::remove_dir_all(home);
}

#[cfg(unix)]
#[test]
fn a_persons_own_crtalo_folder_or_link_is_left_alone_and_reported_shadowed() {
    let home = scratch("shadowed");
    let dirs = dirs_in(&home);
    install_skill(&dirs).expect("shared copy");
    let mine = Agent::Claude.skill_path(&dirs);
    fs::create_dir_all(&mine).expect("own folder");
    fs::write(mine.join("SKILL.md"), "mine").expect("own file");
    let elsewhere = home.join("my-skills/crtalo");
    fs::create_dir_all(&elsewhere).expect("own target");
    let linked_away = Agent::Codex.skill_path(&dirs);
    fs::create_dir_all(linked_away.parent().unwrap()).expect("codex skills");
    std::os::unix::fs::symlink(&elsewhere, &linked_away).expect("own link");
    let present = |agent: Agent| matches!(agent, Agent::Claude | Agent::Codex);

    let (links, warnings) = integrate::link_skills(&dirs, &present, false);

    assert!(warnings.is_empty());
    assert_eq!(outcome_of(&links, Agent::Claude), SkillOutcome::Shadowed);
    assert_eq!(outcome_of(&links, Agent::Codex), SkillOutcome::Shadowed);
    assert_eq!(
        fs::read_to_string(mine.join("SKILL.md")).expect("own file kept"),
        "mine"
    );
    assert!(is_link_to(&linked_away, &elsewhere), "own link kept");
    let line = links
        .iter()
        .find(|l| l.agent == Agent::Claude)
        .unwrap()
        .line();
    assert!(line.contains("left") && line.contains("your own"), "{line}");
    let _ = fs::remove_dir_all(home);
}

#[cfg(unix)]
#[test]
fn the_legacy_managed_opencode_copy_is_replaced_by_a_link() {
    let home = scratch("legacy");
    let dirs = dirs_in(&home);
    install_skill(&dirs).expect("shared copy");
    let legacy = Agent::OpenCode.skill_path(&dirs);
    fs::create_dir_all(&legacy).expect("legacy folder");
    fs::write(legacy.join("VERSION"), "0.4.0").expect("legacy VERSION");
    fs::write(legacy.join("SKILL.md"), "old copy").expect("legacy file");
    let present = |agent: Agent| agent == Agent::OpenCode;

    let (links, warnings) = integrate::link_skills(&dirs, &present, false);

    assert!(warnings.is_empty());
    assert_eq!(outcome_of(&links, Agent::OpenCode), SkillOutcome::Replaced);
    assert!(is_link_to(&legacy, &agents::canonical_skill_dir(&dirs)));
    let _ = fs::remove_dir_all(home);
}

#[cfg(unix)]
#[test]
fn a_dangling_link_to_the_shared_copy_is_recreated() {
    let home = scratch("dangling");
    let dirs = dirs_in(&home);
    let canonical = agents::canonical_skill_dir(&dirs);
    let path = Agent::Claude.skill_path(&dirs);
    fs::create_dir_all(path.parent().unwrap()).expect("claude skills");
    std::os::unix::fs::symlink(&canonical, &path).expect("dangling link");
    let present = |agent: Agent| agent == Agent::Claude;

    let (links, _) = integrate::link_skills(&dirs, &present, false);

    assert_eq!(outcome_of(&links, Agent::Claude), SkillOutcome::Linked);
    assert!(is_link_to(&path, &canonical));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn copies_are_made_where_links_are_not_used() {
    let home = scratch("copy");
    let dirs = dirs_in(&home);
    install_skill(&dirs).expect("shared copy");
    let present = |agent: Agent| agent == Agent::Gemini;

    let (links, warnings) = integrate::link_skills(&dirs, &present, true);

    assert!(warnings.is_empty());
    assert_eq!(outcome_of(&links, Agent::Gemini), SkillOutcome::Copied);
    let copied = Agent::Gemini.skill_path(&dirs);
    assert!(copied.is_dir());
    assert!(fs::symlink_metadata(&copied).unwrap().file_type().is_dir());
    for file in skill::FILES {
        assert_eq!(
            fs::read_to_string(copied.join(file.path)).expect(file.path),
            file.text
        );
    }
    let _ = fs::remove_dir_all(home);
}

#[test]
fn info_plist_carries_the_version_and_the_bundle_identity() {
    let text = info_plist("0.2.0");
    assert!(text.contains("<key>CFBundleShortVersionString</key><string>0.2.0</string>"));
    assert!(text.contains("<string>app.crtalo.Crtalo</string>"));
    assert!(text.contains("<key>LSMinimumSystemVersion</key><string>11.0</string>"));
    assert!(text.contains("<key>NSHighResolutionCapable</key><true/>"));
    assert!(text.contains("<key>CFBundleExecutable</key><string>crtalo</string>"));
}

#[test]
fn macos_bundle_is_assembled_and_swapped_in_twice() {
    let home = scratch("bundle");
    let bundle = home.join("Applications").join("Crtalo.app");
    let first = fake_binary(&home, "one", "bundle one");
    let second = fake_binary(&home, "two", "bundle two");

    let warnings =
        place_macos_bundle(&bundle, &first, "crtalo", "0.2.0", false, None).expect("first");
    assert!(warnings.is_empty());
    place_macos_bundle(&bundle, &second, "crtalo", "0.3.0", false, None).expect("second");

    assert_eq!(
        fs::read(bundle.join("Contents/MacOS/crtalo")).expect("binary"),
        b"bundle two"
    );
    assert!(
        fs::read_to_string(bundle.join("Contents/Info.plist"))
            .expect("plist")
            .contains("<string>0.3.0</string>")
    );
    assert!(bundle.join("Contents/Resources/crtalo.icns").is_file());
    assert!(!home.join("Applications").join("Crtalo.app.new").exists());
    let _ = fs::remove_dir_all(home);
}

/// A minimal browser viewer build: the shell page, a wasm beside it and a file in a subfolder.
fn fake_viewer(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir.join("snippets")).expect("viewer folder");
    fs::write(dir.join("index.html"), "viewer page").expect("viewer page");
    fs::write(dir.join("app_bg.wasm"), "wasm bytes").expect("viewer wasm");
    fs::write(dir.join("snippets/boot.js"), "boot").expect("viewer boot");
    dir.to_path_buf()
}

/// Sets a file's modification time an hour ago, so freshness tests do not depend on
/// write-order timestamps surviving parallel test load.
fn backdate(path: &Path) {
    let file = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open to backdate");
    let ago = SystemTime::now() - std::time::Duration::from_secs(3600);
    file.set_times(fs::FileTimes::new().set_modified(ago))
        .expect("backdate");
}

#[test]
fn install_copies_the_viewer_beside_the_source_to_beside_the_launcher() {
    let home = scratch("viewer-beside");
    let dirs = dirs_in(&home);
    let build = home.join("stage");
    let source = fake_binary(&build, "crtalo", "build one");
    let viewer = fake_viewer(&build.join("web"));

    let outcome = install(&dirs, &options(source)).expect("install");

    let dest = dirs.launcher.parent().expect("launcher folder").join("web");
    assert_eq!(outcome.web_assets.as_deref(), Some(dest.as_path()));
    assert_eq!(
        fs::read(dest.join("index.html")).expect("page"),
        b"viewer page"
    );
    assert!(dest.join("app_bg.wasm").is_file());
    assert!(
        dest.join(".crtalo-viewer").is_file(),
        "installed viewer is marked as Crtalo's"
    );
    assert_eq!(
        fs::read(dest.join("snippets/boot.js")).expect("subfolder file"),
        b"boot"
    );
    assert_eq!(
        fs::read(viewer.join("index.html")).expect("source page"),
        b"viewer page"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn install_without_a_viewer_keeps_the_installed_one() {
    let home = scratch("viewer-keep");
    let dirs = dirs_in(&home);
    let dest = dirs.launcher.parent().expect("launcher folder").join("web");
    fake_viewer(&dest);
    let source = fake_binary(&home.join("stage"), "crtalo", "build one");

    let outcome = install(&dirs, &options(source)).expect("install from a viewer-less build");

    assert!(outcome.web_assets.is_none());
    assert_eq!(
        fs::read(dest.join("index.html")).expect("page"),
        b"viewer page"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn install_ignores_a_web_folder_that_is_not_a_viewer_build() {
    let home = scratch("viewer-not-build");
    let dirs = dirs_in(&home);
    let build = home.join("stage");
    let source = fake_binary(&build, "crtalo", "build one");
    // A page with no wasm beside it (the repo's web/ sources have this shape) is not a build.
    fs::create_dir_all(build.join("web")).expect("web folder");
    fs::write(build.join("web/index.html"), "sources only").expect("page");

    let outcome = install(&dirs, &options(source)).expect("install");

    assert!(outcome.web_assets.is_none());
    assert!(!dirs.launcher.parent().expect("folder").join("web").exists());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn stale_checkout_viewer_is_skipped_fresh_one_is_installed() {
    // Stale: the viewer was built before a source changed.
    let home = scratch("viewer-stale");
    let dirs = dirs_in(&home);
    let checkout = home.join("checkout");
    let source = fake_binary(&checkout.join("target/release"), "crtalo", "build one");
    fake_viewer(&checkout.join("target/web"));
    backdate(&checkout.join("target/web/index.html"));
    fs::create_dir_all(checkout.join("src")).expect("src folder");
    fs::write(checkout.join("src/lib.rs"), "changed after the build").expect("source");
    let mut opts = options(source.clone());
    opts.from_checkout = Some(checkout.clone());

    let outcome = install(&dirs, &opts).expect("install with a stale viewer");

    assert!(outcome.web_assets.is_none());
    assert!(!dirs.launcher.parent().expect("folder").join("web").exists());
    assert!(outcome.warnings.iter().any(|w| w.contains("predates")));

    // Fresh: the same layout, built after the sources, installs.
    let home = scratch("viewer-fresh");
    let dirs = dirs_in(&home);
    let checkout = home.join("checkout");
    let source = fake_binary(&checkout.join("target/release"), "crtalo", "build one");
    fs::create_dir_all(checkout.join("src")).expect("src folder");
    fs::write(checkout.join("src/lib.rs"), "the real sources").expect("source");
    backdate(&checkout.join("src/lib.rs"));
    fake_viewer(&checkout.join("target/web"));
    let mut opts = options(source);
    opts.from_checkout = Some(checkout);

    let outcome = install(&dirs, &opts).expect("install with a fresh viewer");

    assert!(outcome.web_assets.is_some());
    assert!(
        dirs.launcher
            .parent()
            .expect("folder")
            .join("web/index.html")
            .is_file()
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn viewer_beside_the_source_is_not_stale_checked_against_an_unrelated_checkout() {
    // A kept build reinstalling its own viewer on rollback passes --from-checkout for the
    // manifest's recorded source, but the viewer beside the kept program belongs to that
    // build: newer checkout sources must not skip it.
    let home = scratch("viewer-kept-not-stale");
    let dirs = dirs_in(&home);
    let stage = home.join("kept");
    let source = fake_binary(&stage, "crtalo", "kept build");
    fake_viewer(&stage.join("web"));
    let checkout = home.join("checkout");
    fs::create_dir_all(checkout.join("src")).expect("src folder");
    fs::write(
        checkout.join("src/lib.rs"),
        "edited long after the kept build",
    )
    .expect("source");
    let mut opts = options(source);
    opts.from_checkout = Some(checkout);

    let outcome = install(&dirs, &opts).expect("rollback-style install");

    assert!(outcome.web_assets.is_some());
    assert!(
        dirs.launcher
            .parent()
            .expect("folder")
            .join("web/index.html")
            .is_file()
    );
    let _ = fs::remove_dir_all(home);
}

/// Marks a folder as Crtalo's own viewer install, as `install_viewer_dir` leaves it.
fn mark_owned(dir: &Path) {
    fs::write(
        dir.join(".crtalo-viewer"),
        "Installed by Crtalo for the browser viewer. Safe for Crtalo to replace or remove.\n",
    )
    .expect("marker");
}

#[test]
fn keeping_a_build_keeps_its_viewer_from_the_data_folder() {
    // On the default Linux layout the installed viewer lives in <data>/web, not beside the
    // launcher: keeping a build must still carry that build's viewer for rollback.
    let home = scratch("keep-viewer-data");
    let env = PathEnv {
        home: Some(home.join("user")),
        temp_dir: Some(std::env::temp_dir()),
        ..Default::default()
    };
    let dirs = resolve(&env, Platform::Linux).expect("Linux layout");
    fs::create_dir_all(dirs.launcher.parent().expect("bin folder")).expect("bin folder");
    fs::write(&dirs.launcher, "build one").expect("launcher");
    fake_viewer(&dirs.data.join("web"));

    versions::keep_previous(&dirs, &dirs.launcher, "0.1.0", "aaa1111").expect("keep");

    let kept_web = dirs.data.join("versions/0.1.0-aaa1111/web/index.html");
    assert_eq!(
        fs::read(kept_web).expect("kept viewer page"),
        b"viewer page"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn linux_default_layout_installs_the_viewer_in_the_data_folder_not_the_bin_folder() {
    // The default Linux layout is the shared-bin-folder hazard: ~/.local/bin/web is a generic
    // name in a shared folder. The service already searches <data>/crtalo/web from there,
    // so the viewer goes in Crtalo's dedicated data folder instead.
    let home = scratch("viewer-linux-data");
    let env = PathEnv {
        home: Some(home.join("user")),
        temp_dir: Some(std::env::temp_dir()),
        ..Default::default()
    };
    let dirs = resolve(&env, Platform::Linux).expect("Linux layout");
    let build = home.join("stage");
    let source = fake_binary(&build, "crtalo", "build one");
    fake_viewer(&build.join("web"));

    let outcome = install(&dirs, &options(source)).expect("install");

    let dest = dirs.data.join("web");
    assert_eq!(outcome.web_assets.as_deref(), Some(dest.as_path()));
    assert!(dest.join("index.html").is_file());
    assert!(
        dest.join(".crtalo-viewer").is_file(),
        "installed viewer is marked"
    );
    assert!(!dirs.launcher.parent().expect("folder").join("web").exists());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn unmarked_web_build_at_the_destination_is_not_overwritten() {
    // A web/ folder Crtalo did not install (the person's own build in a shared folder)
    // must survive an install untouched, and must not be served as Crtalo's viewer.
    let home = scratch("viewer-unmarked");
    let dirs = dirs_in(&home);
    let dest = dirs.launcher.parent().expect("folder").join("web");
    fake_viewer(&dest);
    fs::write(dest.join("mine.txt"), "my own files").expect("sentinel");
    let build = home.join("stage");
    let source = fake_binary(&build, "crtalo", "build one");
    fake_viewer(&build.join("web"));
    fs::write(build.join("web/index.html"), "new page").expect("new page");

    let outcome = install(&dirs, &options(source)).expect("install");

    assert!(outcome.web_assets.is_none());
    assert_eq!(
        fs::read(dest.join("index.html")).expect("page"),
        b"viewer page"
    );
    assert_eq!(
        fs::read(dest.join("mine.txt")).expect("sentinel"),
        b"my own files"
    );
    assert!(
        outcome
            .warnings
            .iter()
            .any(|w| w.contains("not installed by Crtalo"))
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn marked_viewer_at_the_destination_is_replaced() {
    let home = scratch("viewer-marked");
    let dirs = dirs_in(&home);
    let dest = dirs.launcher.parent().expect("folder").join("web");
    fake_viewer(&dest);
    mark_owned(&dest);
    fs::write(dest.join("index.html"), "old page").expect("old page");
    let build = home.join("stage");
    let source = fake_binary(&build, "crtalo", "build one");
    fake_viewer(&build.join("web"));
    fs::write(build.join("web/index.html"), "new page").expect("new page");

    let outcome = install(&dirs, &options(source)).expect("install");

    assert_eq!(outcome.web_assets.as_deref(), Some(dest.as_path()));
    assert_eq!(
        fs::read(dest.join("index.html")).expect("page"),
        b"new page"
    );
    assert!(dest.join(".crtalo-viewer").is_file());
    let _ = fs::remove_dir_all(home);
}

#[cfg(unix)]
#[test]
fn symlink_at_the_destination_is_refused_and_left_alone() {
    let home = scratch("viewer-symlink");
    let dirs = dirs_in(&home);
    let dest = dirs.launcher.parent().expect("folder").join("web");
    fs::create_dir_all(dest.parent().expect("folder")).expect("bin folder");
    let elsewhere = fake_viewer(&home.join("elsewhere"));
    fs::write(elsewhere.join("mine.txt"), "my own files").expect("sentinel");
    std::os::unix::fs::symlink(&elsewhere, &dest).expect("symlink dest");
    let build = home.join("stage");
    let source = fake_binary(&build, "crtalo", "build one");
    fake_viewer(&build.join("web"));

    let outcome = install(&dirs, &options(source)).expect("install");

    assert!(outcome.web_assets.is_none());
    assert!(
        fs::symlink_metadata(&dest)
            .expect("dest")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(elsewhere.join("mine.txt")).expect("sentinel"),
        b"my own files"
    );
    assert_eq!(
        fs::read(elsewhere.join("index.html")).expect("page"),
        b"viewer page"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn file_at_the_destination_is_refused_and_left_alone() {
    let home = scratch("viewer-file");
    let dirs = dirs_in(&home);
    let dest = dirs.launcher.parent().expect("folder").join("web");
    fs::create_dir_all(dest.parent().expect("folder")).expect("bin folder");
    fs::write(&dest, "my own file").expect("dest file");
    let build = home.join("stage");
    let source = fake_binary(&build, "crtalo", "build one");
    fake_viewer(&build.join("web"));

    let outcome = install(&dirs, &options(source)).expect("install");

    assert!(outcome.web_assets.is_none());
    assert_eq!(fs::read(&dest).expect("dest file"), b"my own file");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn macos_bundle_carries_the_viewer_in_its_resources() {
    let home = scratch("bundle-viewer");
    let bundle = home.join("Applications").join("Crtalo.app");
    let source = fake_binary(&home, "one", "bundle one");
    let viewer = fake_viewer(&home.join("viewer"));

    place_macos_bundle(&bundle, &source, "crtalo", "0.2.0", false, Some(&viewer))
        .expect("bundle with viewer");
    let web = bundle.join("Contents/Resources/web");
    assert_eq!(
        fs::read(web.join("index.html")).expect("page"),
        b"viewer page"
    );
    assert!(web.join("snippets/boot.js").is_file());
    assert!(
        web.join(".crtalo-viewer").is_file(),
        "bundled viewer is marked as Crtalo's"
    );

    // A bundle rebuilt without a viewer does not keep the old one.
    place_macos_bundle(&bundle, &source, "crtalo", "0.3.0", false, None).expect("bundle again");
    assert!(!web.exists());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn keeping_a_build_keeps_its_viewer_beside_it() {
    let home = scratch("keep-viewer");
    let dirs = dirs_in(&home);
    fs::create_dir_all(dirs.launcher.parent().expect("bin folder")).expect("bin folder");
    fs::write(&dirs.launcher, "build one").expect("launcher");
    fake_viewer(&dirs.launcher.parent().expect("bin folder").join("web"));

    versions::keep_previous(&dirs, &dirs.launcher, "0.1.0", "aaa1111").expect("keep");

    let kept_web = dirs.data.join("versions/0.1.0-aaa1111/web/index.html");
    assert_eq!(
        fs::read(kept_web).expect("kept viewer page"),
        b"viewer page"
    );
    let _ = fs::remove_dir_all(home);
}

#[test]
fn bundle_root_finds_the_app_folder_around_the_launcher() {
    assert_eq!(
        bundle_root(Path::new(
            "/Users/u/Applications/Crtalo.app/Contents/MacOS/crtalo"
        )),
        Some(PathBuf::from("/Users/u/Applications/Crtalo.app"))
    );
    assert_eq!(bundle_root(Path::new("/home/u/.local/bin/crtalo")), None);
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
    assert!(stale_name("crtalo.old.exe", "crtalo"));
    assert!(stale_name("crtalo.old-2.exe", "crtalo"));
    assert!(stale_name("crtalo.old.com", "crtalo"));
    assert!(!stale_name("crtalo.exe", "crtalo"));
    assert!(!stale_name("crtalo-cli.exe", "crtalo"));
    assert!(!stale_name("other.old.exe", "crtalo"));
}

#[test]
fn shortcut_script_doubles_single_quotes() {
    let script = shortcut_script(
        Path::new("C:\\Users\\O'Neil\\Start\\Crtalo.lnk"),
        Path::new("C:\\Users\\O'Neil\\crtalo.exe"),
    );
    assert!(script.contains("'C:\\Users\\O''Neil\\Start\\Crtalo.lnk'"));
    assert!(script.contains("$s.IconLocation = 'C:\\Users\\O''Neil\\crtalo.exe,0'"));
}

#[test]
fn version_line_parses_and_a_missing_one_falls_back() {
    assert_eq!(
        parse_version_line("crtalo 0.1.0 (abc1234, linux-x86_64)\n"),
        Some(("0.1.0".to_string(), "abc1234".to_string()))
    );
    assert_eq!(parse_version_line("something else"), None);

    let home = scratch("describe");
    let not_a_program = fake_binary(&home, "crtalo", "not runnable");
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
        "/src/crtalo",
        "--channel=edge",
        "--skip-integration",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let parsed = parse_install_args(&args).expect("parses");
    assert_eq!(parsed.from_checkout, Some(PathBuf::from("/src/crtalo")));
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
    let dir = Path::new(r"C:\Users\u\AppData\Local\Programs\Crtalo");
    assert!(path_contains(
        r"C:\Windows;c:\users\u\appdata\local\programs\crtalo\;D:\x",
        dir
    ));
    assert!(!path_contains(r"C:\Windows;D:\x", dir));
}

#[test]
fn a_checkout_install_records_the_checkout_in_the_manifest() {
    let home = scratch("checkout");
    let dirs = dirs_in(&home);
    let source = fake_binary(&home.join("build"), "crtalo", "built");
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

#[test]
fn viewer_is_stale_when_assets_packs_changes_after_build() {
    let home = scratch("viewer-stale-packs");
    let checkout = home.join("checkout");
    let viewer = fake_viewer(&checkout.join("target/web"));
    backdate(&viewer.join("index.html"));
    fs::create_dir_all(checkout.join("assets/packs")).expect("packs folder");
    fs::write(checkout.join("assets/packs/custom.pack.json"), "{}").expect("pack file");

    assert!(super::is_stale_for_checkout(&checkout, &viewer));
    let _ = fs::remove_dir_all(home);
}

#[cfg(unix)]
#[test]
fn viewer_marker_must_be_a_regular_non_symlink_file() {
    let home = scratch("viewer-symlink-marker");
    let viewer = fake_viewer(&home.join("web"));
    let real_marker = home.join("outside-marker");
    fs::write(&real_marker, super::VIEWER_MARKER_CONTENT).expect("write marker");
    std::os::unix::fs::symlink(&real_marker, viewer.join(super::VIEWER_MARKER))
        .expect("symlink marker");

    assert!(
        !super::is_owned_viewer_dir(&viewer),
        "a symlinked .crtalo-viewer must not count as owned"
    );
    let _ = fs::remove_dir_all(home);
}
