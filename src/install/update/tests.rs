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
        "opendraw-update-test-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

fn dirs_in(root: &Path) -> Dirs {
    let env = PathEnv {
        opendraw_home: Some(root.join("home")),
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

#[test]
fn package_version_reads_the_package_table_only() {
    let text = "[dependencies]\nversion = \"9.9.9\"\n\n[package]\nname = \"opendraw\"\nversion = \"0.3.0\"\n";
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
    let binary = root.join("new/opendraw");
    write(&binary, "new build");
    manifest::save(
        &dirs,
        &manifest_for(&dirs, "0.2.0", "a1b2c3d", Channel::Stable, &build),
    )
    .unwrap();
    let plan = Plan {
        channel: Channel::Stable,
        build_dir: build.clone(),
        candidate: None,
    };
    let prepared = Prepared {
        binary: binary.clone(),
        version: "0.3.0".to_string(),
    };
    let script = Script::new(vec![
        ("new/opendraw install --channel stable", ok("Installed")),
        ("bin/opendraw migrate --json", ok("{}")),
        ("new/opendraw --mcp-tools-digest", ok("0123456789abcdef\n")),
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
        .position("new/opendraw install --channel stable")
        .expect("install ran");
    let migrate = script
        .position("bin/opendraw migrate --json")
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
    let kept = dirs.data.join("versions/0.2.0-a1b2c3d/opendraw");
    write(&kept, "kept build");
    let binary = root.join("new/opendraw");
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
        candidate: None,
    };
    let prepared = Prepared {
        binary: binary.clone(),
        version: "0.3.0".to_string(),
    };
    let script = Script::new(vec![
        ("new/opendraw install --channel stable", ok("Installed")),
        ("bin/opendraw migrate --json", failed("migration 2 failed")),
        (
            "versions/0.2.0-a1b2c3d/opendraw migrate --status --json",
            ok(r#"{"known":1}"#),
        ),
        (
            "versions/0.2.0-a1b2c3d/opendraw install --channel stable",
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
            .position("versions/0.2.0-a1b2c3d/opendraw install --channel stable")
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
    reporter.phase("build", "Compiling opendraw");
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
