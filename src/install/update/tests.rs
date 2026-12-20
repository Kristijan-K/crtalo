//! Tests for the updater. Every program it would run goes through a scripted `Exec`, so no git, cargo or
//! installed program runs, and no service manager is reached. Folders are scratch folders under the system
//! temporary folder, and no test reads or changes the process environment.

use super::*;
use crate::install::exec::Exec;
use crate::install::manifest::{Manifest, Source};
use crate::install::versions::PreviousBuild;
use crate::paths::{PathEnv, Platform};
use std::cell::RefCell;

/// Answers each run with the first reply whose pattern appears in the command line, and records every command line.
struct Script {
    replies: Vec<(&'static str, Output)>,
    calls: RefCell<Vec<String>>,
}

impl Script {
    fn new(replies: Vec<(&'static str, Output)>) -> Self {
        Self {
            replies,
            calls: RefCell::new(Vec::new()),
        }
    }

    /// The position of the first recorded command line that contains `pattern`.
    fn position(&self, pattern: &str) -> Option<usize> {
        self.calls
            .borrow()
            .iter()
            .position(|call| call.contains(pattern))
    }
}

impl Exec for Script {
    fn run(
        &self,
        program: &str,
        args: &[String],
        _cwd: Option<&Path>,
        _env: &[(String, String)],
        _on_stderr_line: &mut dyn FnMut(&str),
    ) -> Result<Output, String> {
        let line = std::iter::once(program.to_string())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        self.calls.borrow_mut().push(line.clone());
        for (pattern, output) in &self.replies {
            if line.contains(pattern) {
                return Ok(output.clone());
            }
        }
        Ok(Output::default())
    }
}

fn ok(stdout: &str) -> Output {
    Output {
        success: true,
        stdout: stdout.to_string(),
        stderr: String::new(),
    }
}

fn failed(stderr: &str) -> Output {
    Output {
        success: false,
        stdout: String::new(),
        stderr: stderr.to_string(),
    }
}

fn scratch(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "crtalo-update-test-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

fn dirs_in(root: &Path) -> Dirs {
    let env = PathEnv {
        crtalo_home: Some(root.join("home")),
        xdg_runtime_dir: Some(root.join("run")),
        ..PathEnv::default()
    };
    paths::resolve(&env, Platform::Linux).expect("resolve")
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create folder");
    fs::write(path, text).expect("write file");
}

fn manifest_for(
    dirs: &Dirs,
    version: &str,
    commit: &str,
    channel: Channel,
    build: &Path,
) -> Manifest {
    Manifest {
        manifest: manifest::MANIFEST_VERSION,
        version: version.to_string(),
        commit: commit.to_string(),
        channel,
        dirty: false,
        source: Some(Source {
            remote: "/remote.git".to_string(),
            checkout: None,
            build_dir: build.to_path_buf(),
        }),
        launcher: dirs.launcher.clone(),
        previous: Vec::new(),
        installed_at: "2026-12-07T15:00:00Z".to_string(),
    }
}

fn args_for(strings: &[&str]) -> Vec<String> {
    strings.iter().map(|s| s.to_string()).collect()
}

#[test]
fn release_tags_compare_numerically_and_pre_releases_are_ignored() {
    assert_eq!(parse_tag("v0.10.0"), Some((0, 10, 0)));
    assert!(parse_tag("v0.10.0") > parse_tag("v0.9.9"));
    assert_eq!(parse_tag("v0.3.0-rc1"), None);
    assert_eq!(parse_tag("0.3.0"), None);
    assert_eq!(parse_tag("v0.3"), None);
    assert_eq!(parse_tag("v0.3.0.1"), None);
    assert_eq!(installed_triple("0.2.0-dev"), Some((0, 2, 0)));
}

#[test]
fn the_newest_release_newer_than_the_installed_one_is_chosen() {
    let tags: Vec<String> = ["v0.9.9", "v0.10.0", "v0.11.0-rc1", "v0.2.0"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        choose_stable(&tags, "0.2.0", None),
        Ok(Some("v0.10.0".to_string()))
    );
}

#[test]
fn nothing_is_chosen_when_no_release_is_newer_or_only_pre_releases_are() {
    let tags: Vec<String> = ["v0.1.0", "v0.2.0"].iter().map(|s| s.to_string()).collect();
    assert_eq!(choose_stable(&tags, "0.2.0", None), Ok(None));
    let pre: Vec<String> = vec!["v0.3.0-rc1".to_string()];
    assert_eq!(choose_stable(&pre, "0.2.0", None), Ok(None));
}

#[test]
fn to_picks_an_exact_tag_even_an_older_one_and_rejects_unknown_tags() {
    let tags: Vec<String> = ["v0.1.0", "v0.2.0"].iter().map(|s| s.to_string()).collect();
    assert_eq!(
        choose_stable(&tags, "0.2.0", Some("v0.1.0")),
        Ok(Some("v0.1.0".to_string()))
    );
    assert_eq!(choose_stable(&tags, "0.2.0", Some("v0.2.0")), Ok(None));
    assert!(choose_stable(&tags, "0.2.0", Some("v9.9.9")).is_err());
}

#[test]
fn parse_args_reads_every_flag_and_rejects_checkout_as_a_channel() {
    let parsed = parse_args(&args_for(&[
        "--channel=edge",
        "--to",
        "0.3.0",
        "--yes",
        "--json",
        "--check",
    ]))
    .unwrap();
    assert_eq!(parsed.channel, Some(Channel::Edge));
    assert_eq!(parsed.to.as_deref(), Some("v0.3.0"));
    assert!(parsed.yes && parsed.json && parsed.check);
    assert!(parse_args(&args_for(&["--channel", "checkout"])).is_err());
    assert!(parse_args(&args_for(&["--to", "soon"])).is_err());
    assert!(parse_args(&args_for(&["--bogus"])).is_err());
}

#[test]
fn changelog_sections_keep_only_the_versions_between_installed_and_candidate() {
    let text = "# Changelog\n\n## [Unreleased]\n- draft\n\n## [0.3.0] - 2026-12-10\n### Added\n- new thing\n\n## [0.2.0] - 2026-12-01\n- old thing\n\n## 0.1.0\n- older thing\n";
    let between = changelog_sections(text, Some((0, 2, 0)), (0, 3, 0));
    assert!(between.contains("- new thing"));
    assert!(!between.contains("old thing"));
    assert!(!between.contains("draft"));
    let all_up_to_two = changelog_sections(text, None, (0, 2, 0));
    assert!(all_up_to_two.contains("- old thing") && all_up_to_two.contains("- older thing"));
    assert!(!all_up_to_two.contains("new thing"));
}

struct NotesSource(Result<String, String>);

impl Releases for NotesSource {
    fn list_releases(&self, _repo: &str) -> Result<String, String> {
        Ok("[]".into())
    }
    fn fetch_text(&self, _url: &str) -> Result<String, String> {
        self.0.clone()
    }
    fn download(&self, _url: &str, _dest: &Path) -> Result<(), String> {
        unreachable!()
    }
}

const CUMULATIVE_CHANGELOG: &str = "## [Unreleased]\n- draft\n\n## [0.10.0] - today\n- target\n\n## [0.9.0]\n- skipped nine\n\n## [0.4.0]\n- current boundary\n\n## [0.3.0]\n- older\n";

#[test]
fn release_notes_are_cumulative_in_semver_order_and_exclude_both_boundaries() {
    let source = NotesSource(Ok(CUMULATIVE_CHANGELOG.into()));
    let notes = release_notes(
        &source,
        "owner/repo",
        "v0.10.0",
        "0.4.0",
        "target-only".into(),
    );
    assert!(notes.contains("- skipped nine"));
    assert!(notes.contains("- target"));
    assert!(!notes.contains("draft"));
    assert!(!notes.contains("current boundary"));
    assert!(!notes.contains("older"));
    assert!(notes.find("- skipped nine").unwrap() < notes.find("- target").unwrap());
}

#[test]
fn release_notes_unknown_current_include_all_published_sections_but_exclude_after_target() {
    let text = "## 0.12.0\n- after\n\n## 0.10.0\n- target\n\n## 0.9.0\n- prior\n";
    let source = NotesSource(Ok(text.into()));
    let notes = release_notes(
        &source,
        "owner/repo",
        "v0.10.0",
        "unknown",
        "target-only".into(),
    );
    assert!(notes.contains("Installed version is unknown"));
    assert!(notes.contains("- target") && notes.contains("- prior"));
    assert!(!notes.contains("- after"));
}

#[test]
fn release_notes_failure_and_empty_range_have_an_explicit_target_only_fallback() {
    let unavailable = NotesSource(Err("offline".into()));
    let fallback = release_notes(
        &unavailable,
        "owner/repo",
        "v0.10.0",
        "0.4.0",
        "- target only".into(),
    );
    assert!(fallback.contains("complete changelog"));
    assert!(fallback.contains("target-release notes only"));
    assert!(fallback.contains("Crtalo 0.10.0"));
    assert!(fallback.contains("- target only"));

    let partial = NotesSource(Ok("## 0.9.0\n- skipped\n".into()));
    let fallback = release_notes(
        &partial,
        "owner/repo",
        "v0.10.0",
        "0.4.0",
        "- release body".into(),
    );
    assert!(fallback.contains("target release is missing"));
    assert!(fallback.contains("target-release notes only"));
    assert!(fallback.contains("- release body"));

    let no_match = NotesSource(Ok("## 0.3.0\n- old\n".into()));
    let fallback = release_notes(
        &no_match,
        "owner/repo",
        "v0.10.0",
        "0.4.0",
        "- target only".into(),
    );
    assert!(fallback.contains("target-release notes only"));
    assert!(fallback.contains("- target only"));
}

#[test]
fn checkout_changelog_fallback_requires_target_section_and_labels_unknown_current() {
    let root = scratch("stable-notes");
    let target = (0, 10, 0);
    let partial = Script::new(vec![(
        "show v0.10.0:CHANGELOG.md",
        ok("## 0.9.0\n- skipped\n"),
    )]);
    assert!(
        stable_notes(&partial, &root, "v0.10.0", "0.4.0", target)
            .contains("target release Crtalo 0.10.0 has no section")
    );

    let complete = Script::new(vec![(
        "show v0.10.0:CHANGELOG.md",
        ok("## 0.10.0\n- target\n\n## 0.9.0\n- skipped\n"),
    )]);
    let notes = stable_notes(&complete, &root, "v0.10.0", "unknown", target);
    assert!(notes.contains("Installed version is unknown"));
    assert!(notes.contains("- target") && notes.contains("- skipped"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn check_json_and_gui_check_keep_cumulative_notes_for_the_review_ui() {
    let source = NotesSource(Ok(CUMULATIVE_CHANGELOG.into()));
    let notes = release_notes(
        &source,
        "owner/repo",
        "v0.10.0",
        "0.4.0",
        "target-only".into(),
    );
    let candidate = Candidate {
        channel: Channel::Stable,
        version: "0.10.0".into(),
        reference: "v0.10.0".into(),
        commit: "abc".into(),
        notes: notes.clone(),
        downgrade: false,
        release: None,
    };
    let mut json = check_json(None, Some(&candidate), None);
    json["installed"] = json!({
        "version": "0.4.0",
        "commit": "a1b2c3d",
        "channel": "stable"
    });
    assert_eq!(json["available"]["notes"], notes);
    let check = crate::app::updates::check_from(Ok(json.to_string()));
    assert!(
        matches!(check, crate::app::updates::Check::Available(a) if a.notes.contains("- skipped nine") && a.notes.contains("- target"))
    );
}

#[test]
fn package_version_reads_the_package_table_only() {
    let text = "[dependencies]\nversion = \"9.9.9\"\n\n[package]\nname = \"crtalo\"\nversion = \"0.3.0\"\n";
    assert_eq!(package_version(text).as_deref(), Some("0.3.0"));
}

#[test]
fn same_commit_accepts_a_short_prefix() {
    assert!(same_commit("a1b2c3d", "a1b2c3d4e5"));
    assert!(!same_commit("a1b2c3d", "ffffff"));
    assert!(!same_commit("", "a1b2c3d"));
}

#[test]
fn the_check_json_has_exactly_the_shape_the_app_reads() {
    let root = scratch("check-json");
    let dirs = dirs_in(&root);
    let installed = manifest_for(
        &dirs,
        "0.2.0",
        "a1b2c3d",
        Channel::Stable,
        &root.join("build"),
    );
    let candidate = Candidate {
        channel: Channel::Stable,
        version: "0.3.0".to_string(),
        reference: "v0.3.0".to_string(),
        commit: "e4f5a6b".to_string(),
        notes: "- new".to_string(),
        downgrade: false,
        release: None,
    };
    let value = check_json(Some(&installed), Some(&candidate), None);
    let mut top: Vec<String> = value
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    top.sort();
    assert_eq!(top, vec!["available", "error", "installed"]);
    assert_eq!(
        value["installed"],
        json!({"version": "0.2.0", "commit": "a1b2c3d", "channel": "stable"})
    );
    assert_eq!(
        value["available"],
        json!({"version": "0.3.0", "ref": "v0.3.0", "commit": "e4f5a6b", "notes": "- new"})
    );
    assert!(value["error"].is_null());

    let none = check_json(Some(&installed), None, None);
    assert!(none["available"].is_null());
    let error = check_json(None, None, Some("boom"));
    assert!(error["installed"].is_null());
    assert_eq!(error["error"], json!("boom"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_stable_candidate_is_read_from_the_tags_and_its_changelog() {
    let root = scratch("stable-candidate");
    let dirs = dirs_in(&root);
    let build = root.join("build");
    fs::create_dir_all(&build).unwrap();
    let installed = manifest_for(&dirs, "0.2.0", "a1b2c3d", Channel::Stable, &build);
    let script = Script::new(vec![
        ("tag --list", ok("v0.2.0\nv0.3.0\n")),
        ("rev-parse --short v0.3.0^{commit}", ok("e4f5a6b\n")),
        (
            "show v0.3.0:CHANGELOG.md",
            ok("## [0.3.0] - 2026-12-10\n- faster export\n"),
        ),
    ]);
    let mut buf = Vec::new();
    let mut reporter = Reporter::new(true, &mut buf, None);
    let candidate = find_candidate(
        &script,
        &build,
        &installed,
        Channel::Stable,
        None,
        false,
        "",
        &mut reporter,
    )
    .expect("candidate")
    .expect("a newer release");
    assert_eq!(candidate.version, "0.3.0");
    assert_eq!(candidate.reference, "v0.3.0");
    assert_eq!(candidate.commit, "e4f5a6b");
    assert!(candidate.notes.contains("faster export"));
    assert!(!candidate.downgrade);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn an_edge_candidate_is_the_tip_of_the_default_branch_and_none_when_it_is_the_installed_commit() {
    let root = scratch("edge-candidate");
    let dirs = dirs_in(&root);
    let build = root.join("build");
    fs::create_dir_all(&build).unwrap();
    let installed = manifest_for(&dirs, "0.2.0", "a1b2c3d", Channel::Edge, &build);
    let script = Script::new(vec![
        ("symbolic-ref", ok("refs/remotes/origin/main\n")),
        ("rev-parse --short origin/main", ok("d4e5f6a\n")),
        (
            "show origin/main:Cargo.toml",
            ok("[package]\nversion = \"0.3.0\"\n"),
        ),
        ("log --oneline", ok("d4e5f6a Make export faster\n")),
    ]);
    let mut buf = Vec::new();
    let mut reporter = Reporter::new(false, &mut buf, None);
    let candidate = find_candidate(
        &script,
        &build,
        &installed,
        Channel::Edge,
        None,
        true,
        "",
        &mut reporter,
    )
    .expect("candidate")
    .expect("a new commit");
    assert_eq!(candidate.reference, "origin/main");
    assert_eq!(candidate.commit, "d4e5f6a");
    assert_eq!(candidate.version, "0.3.0");
    assert!(candidate.notes.contains("Make export faster"));
    drop(reporter);
    assert!(String::from_utf8_lossy(&buf).contains("not signature-checked"));

    let same = manifest_for(&dirs, "0.2.0", "d4e5f6a", Channel::Edge, &build);
    let mut sink = Vec::new();
    let mut quiet = Reporter::new(true, &mut sink, None);
    let none = find_candidate(
        &script,
        &build,
        &same,
        Channel::Edge,
        None,
        false,
        "",
        &mut quiet,
    )
    .expect("ok");
    assert!(none.is_none());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_release_is_refused_when_signers_are_set_and_the_tag_does_not_verify() {
    let root = scratch("unsigned");
    let build = root.join("build");
    fs::create_dir_all(&build).unwrap();
    let script = Script::new(vec![("verify-tag", failed("error: no signature found"))]);
    let mut buf = Vec::new();
    let mut reporter = Reporter::new(true, &mut buf, None);
    let result = verify_release(
        &script,
        &build,
        "v0.3.0",
        true,
        "ssh-ed25519 AAAA test",
        &mut reporter,
    );
    let failure = result.expect_err("refused");
    assert!(
        failure
            .message
            .contains("not signed by a trusted release key")
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn without_signers_a_release_is_accepted_with_a_warning() {
    let root = scratch("no-signers");
    let build = root.join("build");
    let script = Script::new(Vec::new());
    let mut buf = Vec::new();
    // Text mode prints warnings; JSON mode only logs them, so the text reporter is the one that shows them.
    let mut reporter = Reporter::new(false, &mut buf, None);
    verify_release(&script, &build, "v0.3.0", false, "", &mut reporter).expect("accepted");
    assert!(String::from_utf8_lossy(&buf).contains("Release signing is not set up yet"));
    assert!(script.calls.borrow().is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_checkout_that_fetches_from_another_remote_is_refused_before_anything_is_fetched() {
    let root = scratch("remote");
    let build = root.join("build");
    fs::create_dir_all(&build).unwrap();
    let source = Source {
        remote: "/remote.git".to_string(),
        checkout: None,
        build_dir: build.clone(),
    };
    let script = Script::new(vec![("remote get-url origin", ok("/somewhere-else.git\n"))]);
    let error = ensure_checkout(&script, &source).unwrap_err();
    assert!(error.message.contains("does not fetch from"));
    assert_eq!(script.position("fetch"), None);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_failed_sign_in_gets_a_clear_message() {
    let output = failed(
        "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
    );
    assert!(git_failure("https://github.com/x/y.git", &output).contains("could not sign in"));
}

#[test]
fn active_jobs_counts_only_queued_and_running_jobs() {
    let root = scratch("jobs");
    write(&root.join("jobs/a/job.json"), r#"{"status":"queued"}"#);
    write(&root.join("jobs/b/job.json"), r#"{"status":"running"}"#);
    write(&root.join("jobs/c/job.json"), r#"{"status":"done"}"#);
    write(&root.join("jobs/d/job.json"), "not json");
    assert_eq!(active_jobs(&root.join("jobs")), 2);
    assert_eq!(active_jobs(&root.join("missing")), 0);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_switch_runs_install_then_migrate_then_reports_whether_chats_need_reload() {
    let root = scratch("switch");
    let dirs = dirs_in(&root);
    let build = root.join("build");
    write(&dirs.launcher, "old build");
    let binary = root.join("new/crtalo");
    write(&binary, "new build");
    manifest::save(
        &dirs,
        &manifest_for(&dirs, "0.2.0", "a1b2c3d", Channel::Stable, &build),
    )
    .unwrap();
    let plan = Plan {
        channel: Channel::Stable,
        build_dir: build.clone(),
        from_checkout: true,
        target_launcher: None,
        candidate: None,
    };
    let prepared = Prepared {
        binary: binary.clone(),
        version: "0.3.0".to_string(),
    };
    let script = Script::new(vec![
        ("new/crtalo install --channel stable", ok("Installed")),
        ("bin/crtalo migrate --json", ok("{}")),
        ("new/crtalo --mcp-tools-digest", ok("0123456789abcdef\n")),
    ]);
    let mut buf = Vec::new();
    let mut reporter = Reporter::new(true, &mut buf, None);
    let timing = Timing {
        job_wait: Duration::ZERO,
        restart_wait: Duration::ZERO,
    };
    let done = switch(&dirs, &plan, &prepared, &script, &mut reporter, &timing).expect("switch");
    assert_eq!(done.installed, "0.3.0");
    assert!(
        done.reload_chats,
        "the tool list differs from this build's digest"
    );
    let install = script
        .position("new/crtalo install --channel stable")
        .expect("install ran");
    let migrate = script
        .position("bin/crtalo migrate --json")
        .expect("migrate ran");
    let digest = script
        .position("--mcp-tools-digest")
        .expect("digest checked");
    assert!(
        install < migrate && migrate < digest,
        "install, then migrate, then the digest"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_failed_migration_rolls_back_to_the_kept_build_and_says_so() {
    let root = scratch("rollback-on-migrate");
    let dirs = dirs_in(&root);
    let build = root.join("build");
    write(&dirs.launcher, "old build");
    let kept = dirs.data.join("versions/0.2.0-a1b2c3d/crtalo");
    write(&kept, "kept build");
    let binary = root.join("new/crtalo");
    write(&binary, "new build");
    let mut manifest = manifest_for(&dirs, "0.2.0", "a1b2c3d", Channel::Stable, &build);
    manifest.previous = vec![PreviousBuild {
        version: "0.2.0".to_string(),
        commit: "a1b2c3d".to_string(),
        path: kept.clone(),
        installed_at: "2026-12-06T10:00:00Z".to_string(),
    }];
    manifest::save(&dirs, &manifest).unwrap();
    let plan = Plan {
        channel: Channel::Stable,
        build_dir: build.clone(),
        from_checkout: true,
        target_launcher: None,
        candidate: None,
    };
    let prepared = Prepared {
        binary: binary.clone(),
        version: "0.3.0".to_string(),
    };
    let script = Script::new(vec![
        ("new/crtalo install --channel stable", ok("Installed")),
        ("bin/crtalo migrate --json", failed("migration 2 failed")),
        (
            "versions/0.2.0-a1b2c3d/crtalo migrate --status --json",
            ok(r#"{"known":1}"#),
        ),
        (
            "versions/0.2.0-a1b2c3d/crtalo install --channel stable",
            ok("Installed"),
        ),
    ]);
    let mut buf = Vec::new();
    let mut reporter = Reporter::new(true, &mut buf, None);
    let timing = Timing {
        job_wait: Duration::ZERO,
        restart_wait: Duration::ZERO,
    };
    let failure = switch(&dirs, &plan, &prepared, &script, &mut reporter, &timing).unwrap_err();
    assert!(failure.rolled_back);
    assert!(
        failure.message.contains("went back to 0.2.0"),
        "{}",
        failure.message
    );
    assert!(
        script
            .position("versions/0.2.0-a1b2c3d/crtalo install --channel stable")
            .is_some()
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn progress_writes_that_fail_do_not_stop_the_update() {
    /// A pipe whose reader has gone away.
    struct Closed;
    impl std::io::Write for Closed {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "closed",
            ))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "closed",
            ))
        }
    }
    let mut closed = Closed;
    let mut reporter = Reporter::new(true, &mut closed, None).streaming();
    reporter.phase("build", "Compiling crtalo");
    reporter.warn("something");
    reporter.result(&json!({"phase": "done"}), "done");
}

#[test]
fn every_progress_line_is_also_appended_to_the_log() {
    let root = scratch("log");
    let log = root.join("state/update.log");
    let mut buf = Vec::new();
    let mut reporter = Reporter::new(true, &mut buf, Some(log.clone())).streaming();
    reporter.phase("fetch", "Fetching");
    reporter.phase("verify", "Checking");
    let text = fs::read_to_string(&log).expect("log written");
    assert!(text.contains("[fetch] Fetching") && text.contains("[verify] Checking"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn pinned_channel_reads_a_plain_toolchain_name() {
    let file = "[toolchain]\nchannel = \"1.98.1\"\ncomponents = [\"rustfmt\", \"clippy\"]\n";
    assert_eq!(pinned_channel(file).as_deref(), Some("1.98.1"));
    assert_eq!(
        pinned_channel("[toolchain]\nchannel = \"stable\"\n").as_deref(),
        Some("stable")
    );
    assert_eq!(pinned_channel("[toolchain]\ncomponents = []\n"), None);
    assert_eq!(
        pinned_channel("[toolchain]\nchannel = \"1.98; rm -rf\"\n"),
        None
    );
}

#[test]
fn github_repo_parses_https_and_ssh_remotes() {
    assert_eq!(
        github_repo("https://github.com/Kristijan-K/crtalo.git").as_deref(),
        Some("Kristijan-K/crtalo")
    );
    assert_eq!(
        github_repo("git@github.com:Kristijan-K/crtalo.git").as_deref(),
        Some("Kristijan-K/crtalo")
    );
    assert_eq!(github_repo("/local/repo.git"), None);
}

#[test]
fn find_release_candidate_picks_newest_complete_release_for_platform() {
    let releases = json!([
        {
            "tag_name": "v0.4.0",
            "draft": false,
            "prerelease": true,
            "body": "rc",
            "assets": [
                {"name": "Crtalo-0.4.0-macos-arm64.dmg", "browser_download_url": "https://example.invalid/0.4.0.dmg"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/0.4.0.sha"}
            ]
        },
        {
            "tag_name": "v0.3.1",
            "draft": false,
            "prerelease": false,
            "body": "still uploading",
            "assets": [
                {"name": "Crtalo-0.3.1-macos-arm64.dmg", "browser_download_url": "https://example.invalid/0.3.1.dmg"}
            ]
        },
        {
            "tag_name": "v0.3.0",
            "draft": false,
            "prerelease": false,
            "body": "Bug fixes",
            "assets": [
                {"name": "Crtalo-0.3.0-macos-arm64.dmg", "browser_download_url": "https://example.invalid/0.3.0.dmg"},
                {"name": "crtalo-0.3.0-windows-x86_64.zip", "browser_download_url": "https://example.invalid/0.3.0.zip"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/0.3.0.sha"}
            ]
        }
    ])
    .to_string();

    let mac = find_release_candidate(&releases, "0.2.0", None, "macos", "aarch64")
        .expect("ok")
        .expect("v0.3.0 picked");
    assert_eq!(mac.version, "0.3.0");
    assert_eq!(mac.notes, "Bug fixes");
    assert_eq!(
        mac.release.as_ref().unwrap().name,
        "Crtalo-0.3.0-macos-arm64.dmg"
    );

    let win = find_release_candidate(&releases, "0.2.0", None, "windows", "x86_64")
        .expect("ok")
        .expect("windows zip picked");
    assert_eq!(
        win.release.as_ref().unwrap().name,
        "crtalo-0.3.0-windows-x86_64.zip"
    );

    let same = find_release_candidate(&releases, "0.3.0", None, "windows", "x86_64").expect("ok");
    assert!(same.is_none());
}

#[test]
fn sha256sums_parser_and_file_verifier_enforce_exact_hash() {
    let root = scratch("sha256");
    let file = root.join("crtalo-0.3.0-linux-x86_64.tar.gz");
    write(&file, "abc");
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let sums = format!(
        "0000000000000000000000000000000000000000000000000000000000000000  other.zip\n{digest}  ./crtalo-0.3.0-linux-x86_64.tar.gz\n"
    );
    let parsed = parse_sha256sums(&sums, "crtalo-0.3.0-linux-x86_64.tar.gz").expect("found");
    assert_eq!(parsed, digest);
    verify_file_sha256(&file, &parsed).expect("matches");
    let bad = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    assert!(verify_file_sha256(&file, bad).is_err());
    let _ = fs::remove_dir_all(root);
}

struct MockReleases {
    releases_json: String,
    sha256sums: String,
    archive_bytes: Vec<u8>,
    /// The CHANGELOG.md text served for URLs ending in `/CHANGELOG.md`. `None` makes that fetch fail.
    changelog: Option<String>,
}

impl Releases for MockReleases {
    fn list_releases(&self, _repo: &str) -> Result<String, String> {
        Ok(self.releases_json.clone())
    }
    fn fetch_text(&self, url: &str) -> Result<String, String> {
        if url.ends_with("/CHANGELOG.md") {
            return self
                .changelog
                .clone()
                .ok_or_else(|| format!("Could not fetch {url}"));
        }
        Ok(self.sha256sums.clone())
    }
    fn download(&self, _url: &str, dest: &Path) -> Result<(), String> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(dest, &self.archive_bytes).map_err(|e| e.to_string())
    }
}

#[test]
fn release_without_source_checkout_checks_and_updates_via_github_releases() {
    let root = scratch("release-update");
    let dirs = dirs_in(&root);
    write(&dirs.launcher, "old");
    let manifest = Manifest {
        manifest: 1,
        version: "0.2.0".to_string(),
        commit: "a1b2c3d".to_string(),
        channel: Channel::Stable,
        dirty: false,
        source: None,
        launcher: dirs.launcher.clone(),
        previous: Vec::new(),
        installed_at: "2026-12-09T10:00:00Z".to_string(),
    };
    manifest::save(&dirs, &manifest).unwrap();

    let asset_name =
        release_asset_name("0.3.0", std::env::consts::OS, std::env::consts::ARCH).expect("asset");
    let archive_bytes = b"fake-archive".to_vec();
    let digest =
        Sha256::digest(&archive_bytes)
            .iter()
            .fold(String::with_capacity(64), |mut out, b| {
                let _ = write!(out, "{b:02x}");
                out
            });
    let releases = MockReleases {
        releases_json: json!([{
            "tag_name": "v0.3.0",
            "draft": false,
            "prerelease": false,
            "body": "Faster updates",
            "assets": [
                {"name": asset_name, "browser_download_url": "https://example.invalid/pkg"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/sums"}
            ]
        }])
        .to_string(),
        sha256sums: format!("{digest}  {asset_name}\n"),
        archive_bytes,
        changelog: None,
    };

    let check_args = UpdateArgs {
        check: true,
        json: true,
        ..Default::default()
    };
    let script = Script::new(Vec::new());
    let mut out = Vec::new();
    let mut reporter = Reporter::new(true, &mut out, None);
    let mut ask = |_: &str| true;
    run_with_releases(
        &dirs,
        &check_args,
        &script,
        &releases,
        &mut reporter,
        false,
        &mut ask,
    )
    .expect("check");
    drop(reporter);
    let report: Value = serde_json::from_slice(&out).expect("json");
    assert_eq!(report["available"]["version"], "0.3.0");
    let notes = report["available"]["notes"].as_str().expect("notes");
    assert!(notes.contains("complete changelog"), "{notes}");
    assert!(notes.contains("target-release notes only"), "{notes}");
    assert!(notes.contains("Faster updates"), "{notes}");

    let _ = fs::remove_dir_all(root);
}

#[test]
fn implicit_manifest_only_applies_to_installed_release_paths() {
    let root = scratch("implicit-manifest");
    let dirs = dirs_in(&root);
    write(&dirs.launcher, "bin");
    assert!(
        crate::install::implicit_manifest_for(&dirs, &dirs.launcher, false, false).is_none(),
        "debug builds never synthesize a manifest"
    );
    let m = crate::install::implicit_manifest_for(&dirs, &dirs.launcher, true, false)
        .expect("installed launcher gets stable fallback");
    assert_eq!(m.channel, Channel::Stable);
    assert_eq!(m.launcher, dirs.launcher);

    let checkout_bin = root.join("target/release/crtalo");
    write(&checkout_bin, "bin");
    assert!(
        crate::install::implicit_manifest_for(&dirs, &checkout_bin, true, false).is_none(),
        "uninstalled target binary gets no manifest"
    );

    let mac_app = root.join("Applications/Crtalo.app/Contents/MacOS/crtalo");
    write(&mac_app, "bin");
    assert!(
        crate::install::implicit_manifest_for(&dirs, &mac_app, true, true).is_some(),
        "macOS .app bundle gets stable fallback"
    );
    let _ = fs::remove_dir_all(root);
}

const CHANGELOG_TEXT: &str = "# Changelog

## [Unreleased]

## [0.2.3] - 2026-12-10
### Fixed
- Export keeps layers.

## [0.2.2] - 2026-12-09
### Added
- Pen presets.

## [0.2.1] - 2026-12-08
### Fixed
- Old fix.

## [0.2.0] - 2026-12-01
- Base.
";

/// One published stable release with a platform archive and `SHA256SUMS.txt`, as the GitHub API returns it.
fn stable_release(tag: &str, body: &str) -> Value {
    let version = tag.trim_start_matches('v');
    let asset =
        release_asset_name(version, std::env::consts::OS, std::env::consts::ARCH).expect("asset");
    json!({
        "tag_name": tag,
        "draft": false,
        "prerelease": false,
        "body": body,
        "assets": [
            {"name": asset, "browser_download_url": "https://example.invalid/pkg"},
            {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.invalid/sums"}
        ]
    })
}

/// Runs `update --check --json` for a stable install at `installed`, against fake releases and CHANGELOG.md,
/// and returns the report. Nothing is downloaded or built by a check.
fn check_report(name: &str, installed: &str, releases: Value, changelog: Option<&str>) -> Value {
    let root = scratch(name);
    let dirs = dirs_in(&root);
    write(&dirs.launcher, "old");
    let manifest = Manifest {
        manifest: 1,
        version: installed.to_string(),
        commit: "a1b2c3d".to_string(),
        channel: Channel::Stable,
        dirty: false,
        source: None,
        launcher: dirs.launcher.clone(),
        previous: Vec::new(),
        installed_at: "2026-12-09T10:00:00Z".to_string(),
    };
    manifest::save(&dirs, &manifest).unwrap();
    let mock = MockReleases {
        releases_json: releases.to_string(),
        sha256sums: String::new(),
        archive_bytes: Vec::new(),
        changelog: changelog.map(str::to_string),
    };
    let check_args = UpdateArgs {
        check: true,
        json: true,
        ..Default::default()
    };
    let script = Script::new(Vec::new());
    let mut out = Vec::new();
    let mut reporter = Reporter::new(true, &mut out, None);
    let mut ask = |_: &str| true;
    run_with_releases(
        &dirs,
        &check_args,
        &script,
        &mock,
        &mut reporter,
        false,
        &mut ask,
    )
    .expect("check");
    drop(reporter);
    let _ = fs::remove_dir_all(root);
    serde_json::from_slice(&out).expect("json")
}

#[test]
fn update_notes_come_from_changelog_when_release_body_is_generated() {
    let body = "## What's Changed\n* Fix export by @kk in https://github.com/Kristijan-K/crtalo/pull/9\n\n**Full Changelog**: https://github.com/Kristijan-K/crtalo/compare/v0.2.1...v0.2.3";
    let report = check_report(
        "notes-generated",
        "0.2.1",
        json!([stable_release("v0.2.3", body)]),
        Some(CHANGELOG_TEXT),
    );
    assert_eq!(report["available"]["version"], "0.2.3");
    let notes = report["available"]["notes"].as_str().expect("notes");
    assert!(notes.contains("Export keeps layers."), "{notes}");
    assert!(
        notes.contains("Pen presets."),
        "the skipped 0.2.2 section is listed: {notes}"
    );
    assert!(
        !notes.contains("Old fix."),
        "the installed 0.2.1 section is not repeated: {notes}"
    );
    assert!(!notes.contains("Full Changelog"), "{notes}");
}

#[test]
fn update_notes_prefer_cumulative_changelog_over_hand_written_release_body() {
    let report = check_report(
        "notes-hand-written",
        "0.2.1",
        json!([stable_release("v0.2.3", "Faster exports and a new pen.")]),
        Some(CHANGELOG_TEXT),
    );
    let notes = report["available"]["notes"].as_str().expect("notes");
    assert!(notes.contains("Export keeps layers."), "{notes}");
    assert!(notes.contains("Pen presets."), "{notes}");
    assert!(!notes.contains("Faster exports and a new pen."), "{notes}");
}

#[test]
fn update_notes_keep_generated_body_when_changelog_fetch_fails() {
    let body = "**Full Changelog**: https://github.com/Kristijan-K/crtalo/compare/v0.2.1...v0.2.3";
    let report = check_report(
        "notes-fetch-fails",
        "0.2.1",
        json!([stable_release("v0.2.3", body)]),
        None,
    );
    assert_eq!(report["available"]["version"], "0.2.3");
    let notes = report["available"]["notes"].as_str().expect("notes");
    assert!(notes.contains("complete changelog"), "{notes}");
    assert!(notes.contains("target-release notes only"), "{notes}");
    assert!(notes.contains("What's new in Crtalo 0.2.3"), "{notes}");
    assert!(notes.contains(body), "{notes}");
}

/// Releases that cannot be reached, so a stable check's releases lookup fails.
struct UnreachableReleases;

impl Releases for UnreachableReleases {
    fn list_releases(&self, _repo: &str) -> Result<String, String> {
        Err("GitHub is unreachable".to_string())
    }
    fn fetch_text(&self, url: &str) -> Result<String, String> {
        Err(format!("Could not fetch {url}"))
    }
    fn download(&self, url: &str, _dest: &Path) -> Result<(), String> {
        Err(format!("Could not download {url}"))
    }
}

/// The GitHub remote the stable source tests install from. Only GitHub remotes consult the releases API.
const SOURCE_REMOTE: &str = "https://github.com/example/crtalo.git";

/// The git replies a stable check with a source needs: a build checkout that fetches from SOURCE_REMOTE, and the
/// tags v0.2.0 and v0.3.0, where v0.3.0 is signed and has a changelog entry.
fn source_replies() -> Vec<(&'static str, Output)> {
    vec![
        ("remote get-url origin", ok(&format!("{SOURCE_REMOTE}\n"))),
        ("fetch --tags", ok("")),
        ("tag --list", ok("v0.2.0\nv0.3.0\n")),
        ("verify-tag", ok("")),
        ("rev-parse --short v0.3.0^{commit}", ok("e4f5a6b\n")),
        (
            "show v0.3.0:CHANGELOG.md",
            ok("## [0.3.0] - 2026-12-10\n- faster export\n"),
        ),
    ]
}

/// Runs `update --check` for a stable install of `installed` that keeps a source checkout (so its manifest has a
/// source), against the given releases and the source_replies git replies. Returns the report text and every
/// command line that ran.
fn stable_source_check(
    name: &str,
    installed: &str,
    releases: &dyn Releases,
    to: Option<&str>,
    json: bool,
) -> (String, Vec<String>) {
    let root = scratch(name);
    let dirs = dirs_in(&root);
    write(&dirs.launcher, "old");
    let build = root.join("build");
    fs::create_dir_all(&build).unwrap();
    let mut manifest = manifest_for(&dirs, installed, "a1b2c3d", Channel::Stable, &build);
    manifest.source.as_mut().expect("source").remote = SOURCE_REMOTE.to_string();
    manifest::save(&dirs, &manifest).unwrap();
    let script = Script::new(source_replies());
    let check_args = UpdateArgs {
        check: true,
        json,
        to: to.map(str::to_string),
        ..Default::default()
    };
    let mut out = Vec::new();
    let mut reporter = Reporter::new(json, &mut out, None);
    let mut ask = |_: &str| true;
    run_with_releases(
        &dirs,
        &check_args,
        &script,
        releases,
        &mut reporter,
        false,
        &mut ask,
    )
    .expect("check");
    drop(reporter);
    let calls = script.calls.borrow().clone();
    let _ = fs::remove_dir_all(root);
    (String::from_utf8(out).expect("utf8"), calls)
}

fn mock_with_releases(releases: Vec<Value>) -> MockReleases {
    MockReleases {
        releases_json: Value::Array(releases).to_string(),
        sha256sums: String::new(),
        archive_bytes: Vec::new(),
        changelog: None,
    }
}

fn ran_tag_listing_or_fetch(calls: &[String]) -> bool {
    calls
        .iter()
        .any(|call| call.contains("tag --list") || call.contains("fetch --tags"))
}

#[test]
fn a_stable_install_with_a_source_does_not_offer_a_tag_whose_release_is_not_published() {
    let asset =
        release_asset_name("0.3.0", std::env::consts::OS, std::env::consts::ARCH).expect("asset");
    let cases = [
        (
            "only the installed release is listed",
            vec![stable_release("v0.2.0", "")],
        ),
        (
            "a newer release has no assets yet",
            vec![
                stable_release("v0.2.0", ""),
                json!({"tag_name": "v0.3.0", "draft": false, "prerelease": false, "body": "", "assets": []}),
            ],
        ),
        (
            "a newer release has its archive but no SHA256SUMS.txt yet",
            vec![
                stable_release("v0.2.0", ""),
                json!({"tag_name": "v0.3.0", "draft": false, "prerelease": false, "body": "",
                    "assets": [{"name": asset, "browser_download_url": "https://example.invalid/pkg"}]}),
            ],
        ),
    ];
    for (label, releases) in cases {
        let mock = mock_with_releases(releases);
        let (text, calls) = stable_source_check("unpublished-tag", "0.2.0", &mock, None, true);
        let report: Value = serde_json::from_str(&text).expect("json");
        assert!(
            report["available"].is_null(),
            "{label}: offered {}",
            report["available"]
        );
        assert!(report["error"].is_null(), "{label}: {}", report["error"]);
        assert!(
            !ran_tag_listing_or_fetch(&calls),
            "{label}: planned a source build: {calls:?}"
        );
    }
}

#[test]
fn a_stable_install_with_a_source_takes_a_newer_published_release_not_a_source_build() {
    let mock = mock_with_releases(vec![
        stable_release("v0.2.0", ""),
        stable_release("v0.3.0", "Faster updates"),
    ]);
    let (text, calls) = stable_source_check("published-release", "0.2.0", &mock, None, true);
    let report: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(report["available"]["version"], json!("0.3.0"));
    assert_eq!(report["available"]["ref"], json!("v0.3.0"));
    let notes = report["available"]["notes"].as_str().expect("notes");
    assert!(notes.contains("complete changelog"), "{notes}");
    assert!(notes.contains("target-release notes only"), "{notes}");
    assert!(notes.contains("Faster updates"), "{notes}");
    assert!(
        !ran_tag_listing_or_fetch(&calls),
        "planned a source build: {calls:?}"
    );
}

#[test]
fn a_stable_install_with_a_source_falls_back_to_the_tags_when_the_releases_api_fails() {
    let (text, calls) = stable_source_check("api-down", "0.2.0", &UnreachableReleases, None, false);
    assert!(
        text.contains("Could not check prebuilt releases"),
        "no warning: {text}"
    );
    assert!(text.contains("checking source tags instead"), "{text}");
    assert!(text.contains("Crtalo 0.3.0 is available"), "{text}");
    assert!(
        ran_tag_listing_or_fetch(&calls),
        "did not read the tags: {calls:?}"
    );
}

#[test]
fn dmg_viewer_is_copied_beside_the_extracted_program() {
    let root = scratch("dmg-viewer");
    let mount = root.join("mount");
    let viewer = mount.join("Crtalo.app/Contents/Resources/web");
    std::fs::create_dir_all(viewer.join("snippets")).expect("viewer in bundle");
    std::fs::write(viewer.join("index.html"), "viewer page").expect("page");
    std::fs::write(viewer.join("app_bg.wasm"), "wasm bytes").expect("wasm");
    std::fs::write(viewer.join("snippets/boot.js"), "boot").expect("boot");
    let extract = root.join("extract");
    std::fs::create_dir_all(&extract).expect("extract folder");

    copy_dmg_web_viewer(&mount, &extract).expect("copy the viewer");

    assert_eq!(
        std::fs::read(extract.join("web/index.html")).expect("copied page"),
        b"viewer page"
    );
    assert!(extract.join("web/snippets/boot.js").is_file());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn dmg_without_a_viewer_copies_nothing_and_is_not_an_error() {
    let root = scratch("dmg-no-viewer");
    let mount = root.join("mount");
    // An older release's bundle: Resources holds the icon, and no viewer at all.
    let resources = mount.join("Crtalo.app/Contents/Resources");
    std::fs::create_dir_all(&resources).expect("resources");
    std::fs::write(resources.join("crtalo.icns"), "icon").expect("icon");
    let extract = root.join("extract");
    std::fs::create_dir_all(&extract).expect("extract folder");

    copy_dmg_web_viewer(&mount, &extract).expect("an older DMG still updates");

    assert!(!extract.join("web").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn dmg_web_folder_that_is_not_a_build_copies_nothing() {
    let root = scratch("dmg-web-not-build");
    let mount = root.join("mount");
    let viewer = mount.join("Crtalo.app/Contents/Resources/web");
    std::fs::create_dir_all(&viewer).expect("web folder");
    std::fs::write(viewer.join("index.html"), "sources only").expect("page");
    let extract = root.join("extract");
    std::fs::create_dir_all(&extract).expect("extract folder");

    copy_dmg_web_viewer(&mount, &extract).expect("a non-build web folder is skipped");

    assert!(!extract.join("web").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn to_an_unpublished_release_is_refused_with_a_source_too() {
    let mock = mock_with_releases(vec![stable_release("v0.2.0", "")]);
    let (text, calls) = stable_source_check("to-unpublished", "0.2.0", &mock, Some("v0.3.0"), true);
    let report: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(
        report["error"],
        json!("There is no published release v0.3.0 with a prebuilt package for this system.")
    );
    assert!(report["available"].is_null());
    assert!(
        !ran_tag_listing_or_fetch(&calls),
        "planned a source build: {calls:?}"
    );
}

#[test]
fn source_viewer_build_stages_the_viewer_beside_target_and_warns_on_failure() {
    let root = scratch("source-viewer");
    let build_dir = root.join("checkout");
    let target = root.join("cache/target");
    write(&build_dir.join("scripts/web-build.sh"), "#!/usr/bin/env bash\n");
    write(&build_dir.join("target/web/index.html"), "fresh viewer");
    write(&build_dir.join("target/web/crtalo_bg.wasm"), "wasm");
    write(&target.join("web/index.html"), "old viewer");
    write(&target.join("web/old.wasm"), "old wasm");

    let script = Script::new(vec![("scripts/web-build.sh", ok("built"))]);
    let mut buf = Vec::new();
    let mut reporter = Reporter::new(false, &mut buf, None);
    build_source_viewer(&build_dir, &target, None, &script, &mut reporter);

    assert_eq!(
        fs::read_to_string(target.join("web/index.html")).expect("staged page"),
        "fresh viewer"
    );
    assert!(target.join("web/crtalo_bg.wasm").is_file());
    assert!(!target.join("web/old.wasm").exists());

    // On failure, stale target/web is cleared and the update warns instead of aborting.
    let fail_script = Script::new(vec![("scripts/web-build.sh", failed("no wasm-bindgen"))]);
    let mut warn_buf = Vec::new();
    let mut warn_reporter = Reporter::new(false, &mut warn_buf, None);
    build_source_viewer(&build_dir, &target, None, &fail_script, &mut warn_reporter);

    assert!(!target.join("web").exists());
    assert!(String::from_utf8_lossy(&warn_buf).contains("Could not rebuild the browser viewer"));
    let _ = fs::remove_dir_all(root);
}
