//! `crtalo update`: finds the newest release (or the tip of main), builds it in the clean build checkout, checks
//! the new program, and only then switches to it under a lock. Nothing the person uses changes before the switch,
//! and a failed migration rolls back to the kept build.

use super::cli::{parse_channel, take_value};
use super::exec::{self, Exec, Output, ServiceCommands, SystemExec};
use super::manifest::{self, Channel, Manifest, Source};
use super::report::{Reporter, ask_yes_no};
use super::rollback;
use crate::migrate;
use crate::paths::{self, Dirs};
use crate::service_manager::{self, Restart};
use crate::setup_assistant;
use crate::version;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests;

const USAGE: &str =
    "Usage: crtalo update [--check] [--channel stable|edge] [--to vX.Y.Z] [--yes] [--json]";
/// The free space the build needs where its target folder lives. A first build with its dependencies takes about 4 GB.
const MIN_FREE_BYTES: u64 = 5 * 1024 * 1024 * 1024;
/// How long a running service job may keep the update waiting before the update goes ahead anyway.
const JOB_WAIT: Duration = Duration::from_secs(120);
/// How long the restarted service may take to report the new version.
const RESTART_WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_secs(1);
/// The longest a build progress line may be held back, so the app is not flooded while cargo compiles.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);
const LOCK_FILE: &str = "update.lock";
const LOG_FILE: &str = "update.log";
const NOTES_LINES: &str = "30";
const NOTES_FALLBACK: &str = "10";
/// Whether the open Crtalo windows must be restarted after an update. They keep running the old code until then.
const RESTART_WINDOWS: bool = true;

/// The options of `crtalo update`, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateArgs {
    pub check: bool,
    pub channel: Option<Channel>,
    /// The exact release tag to install, such as `v0.3.0`.
    pub to: Option<String>,
    pub yes: bool,
    pub json: bool,
}

/// A failed step. `rolled_back` says whether the previous build was put back, so the app can tell the person.
#[derive(Debug, PartialEq, Eq)]
pub struct Failed {
    pub message: String,
    pub rolled_back: bool,
}

impl From<String> for Failed {
    fn from(message: String) -> Self {
        Self {
            message,
            rolled_back: false,
        }
    }
}

type Step<T> = Result<T, Failed>;

const DEFAULT_GITHUB_REPO: &str = "Kristijan-K/crtalo";
const RELEASES_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// A prebuilt release archive published on GitHub Releases along with its checksums file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub sha256_url: String,
}

/// Fetches GitHub release metadata and downloadable release archives. Tests pass an in-memory mock.
pub trait Releases {
    fn list_releases(&self, repo: &str) -> Result<String, String>;
    fn fetch_text(&self, url: &str) -> Result<String, String>;
    fn download(&self, url: &str, dest: &Path) -> Result<(), String>;
}

/// Live GitHub Releases client backed by `reqwest::blocking`.
pub struct GitHubReleases;

impl GitHubReleases {
    fn client(&self, timeout: Duration) -> Result<reqwest::blocking::Client, String> {
        reqwest::blocking::Client::builder()
            .timeout(timeout)
            .user_agent(format!("crtalo/{}", version::VERSION))
            .build()
            .map_err(|e| format!("Could not start the download client: {e}"))
    }
}

impl Releases for GitHubReleases {
    fn list_releases(&self, repo: &str) -> Result<String, String> {
        let url = format!("https://api.github.com/repos/{repo}/releases?per_page=30");
        let response = self
            .client(RELEASES_TIMEOUT)?
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .map_err(|e| format!("Could not reach GitHub releases ({url}): {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "GitHub releases returned HTTP {} for {url}.",
                response.status()
            ));
        }
        response
            .text()
            .map_err(|e| format!("Could not read GitHub releases: {e}"))
    }

    fn fetch_text(&self, url: &str) -> Result<String, String> {
        let response = self
            .client(RELEASES_TIMEOUT)?
            .get(url)
            .send()
            .map_err(|e| format!("Could not fetch {url}: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Download of {url} returned HTTP {}.",
                response.status()
            ));
        }
        response
            .text()
            .map_err(|e| format!("Could not read {url}: {e}"))
    }

    fn download(&self, url: &str, dest: &Path) -> Result<(), String> {
        let mut response = self
            .client(DOWNLOAD_TIMEOUT)?
            .get(url)
            .send()
            .map_err(|e| format!("Could not download {url}: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Download of {url} returned HTTP {}.",
                response.status()
            ));
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
        }
        let part = dest.with_extension("part");
        let result = (|| -> Result<(), String> {
            let mut file = File::create(&part)
                .map_err(|e| format!("Could not create {}: {e}", part.display()))?;
            std::io::copy(&mut response, &mut file)
                .map_err(|e| format!("Could not write {}: {e}", part.display()))?;
            file.sync_all()
                .map_err(|e| format!("Could not flush {}: {e}", part.display()))?;
            fs::rename(&part, dest)
                .map_err(|e| format!("Could not finish {}: {e}", dest.display()))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }
}

/// A newer build that can be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub channel: Channel,
    /// The version the build reports, such as `0.3.0`.
    pub version: String,
    /// The git ref that is built: a release tag, or `origin/main` on edge.
    pub reference: String,
    /// The short commit the ref points at.
    pub commit: String,
    /// The changelog sections (stable) or the commit lines (edge) that the person should read first.
    pub notes: String,
    /// True when the candidate is older than the installed build, which only `--to` can pick.
    pub downgrade: bool,
    /// Present when this update comes from a prebuilt GitHub Release archive instead of building from source.
    pub release: Option<ReleaseAsset>,
}

/// What the updater worked out before it builds anything.
#[derive(Clone, Debug)]
pub struct Plan {
    pub channel: Channel,
    pub build_dir: PathBuf,
    pub from_checkout: bool,
    pub target_launcher: Option<PathBuf>,
    pub candidate: Option<Candidate>,
}

/// Reads the options after `update`. Accepts `--flag value` and `--flag=value`.
pub fn parse_args(args: &[String]) -> Result<UpdateArgs, String> {
    let mut parsed = UpdateArgs::default();
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = match args[i].split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (args[i].clone(), None),
        };
        match flag.as_str() {
            "--check" | "--yes" | "--json" => {
                if inline.is_some() {
                    return Err(format!("{flag} takes no value. {USAGE}"));
                }
                match flag.as_str() {
                    "--check" => parsed.check = true,
                    "--yes" => parsed.yes = true,
                    _ => parsed.json = true,
                }
            }
            "--channel" => {
                let value = take_value(args, &mut i, inline, &flag)?;
                let channel = parse_channel(&value)?;
                if channel == Channel::Checkout {
                    return Err(format!(
                        "A checkout cannot be a channel to update to. Use stable or edge. {USAGE}"
                    ));
                }
                parsed.channel = Some(channel);
            }
            "--to" => {
                let value = take_value(args, &mut i, inline, &flag)?;
                let tag = if value.starts_with('v') {
                    value
                } else {
                    format!("v{value}")
                };
                if parse_tag(&tag).is_none() {
                    return Err(format!(
                        "--to needs a release version such as v0.3.0, not {tag}."
                    ));
                }
                parsed.to = Some(tag);
            }
            _ => return Err(format!("Unknown option {flag}. {USAGE}")),
        }
        i += 1;
    }
    Ok(parsed)
}

/// Reads a release tag: `v` followed by three numbers. Pre-release suffixes such as `v0.3.0-rc1` are not release tags.
pub fn parse_tag(tag: &str) -> Option<(u64, u64, u64)> {
    parse_triple(tag.strip_prefix('v')?)
}

/// Reads an installed version such as `0.2.0` or `0.2.0-dev`. Anything after `-` or `+` is ignored, so a
/// development build compares as the release it came from.
pub fn installed_triple(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.trim_start_matches('v').split(['-', '+']).next()?;
    parse_triple(core)
}

fn parse_triple(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.');
    let major = digits(parts.next()?)?;
    let minor = digits(parts.next()?)?;
    let patch = digits(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn digits(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The newest release tag newer than `installed`, or the one `to` names. `None` means there is nothing to
/// install. A tag that `to` names equal to the installed version is also `None`.
pub fn choose_stable(
    tags: &[String],
    installed: &str,
    to: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(tag) = to {
        if !tags.iter().any(|existing| existing == tag) {
            return Err(format!("There is no release tag {tag} in the repository."));
        }
        let wanted = parse_tag(tag).ok_or_else(|| format!("{tag} is not a release tag."))?;
        return Ok((installed_triple(installed) != Some(wanted)).then(|| tag.to_string()));
    }
    let current = installed_triple(installed);
    let newest = tags
        .iter()
        .filter_map(|tag| parse_tag(tag).map(|triple| (triple, tag)))
        .filter(|(triple, _)| current.is_none_or(|now| *triple > now))
        .max_by_key(|(triple, _)| *triple)
        .map(|(_, tag)| tag.clone());
    Ok(newest)
}

/// A changelog section: its release version and its lines, heading first.
type Section<'a> = ((u64, u64, u64), Vec<&'a str>);

/// The changelog sections for versions after `after` (or all of them when there is no installed version) up
/// to and including `upto`, ordered oldest to newest. A heading is `## [0.3.0] - date` or `## 0.3.0`.
/// Headings without a release version, such as `## [Unreleased]`, are skipped.
pub fn changelog_sections(
    text: &str,
    after: Option<(u64, u64, u64)>,
    upto: (u64, u64, u64),
) -> String {
    let mut sections: Vec<((u64, u64, u64), String)> = Vec::new();
    let mut current: Option<Section<'_>> = None;
    let flush = |current: &mut Option<Section<'_>>,
                 sections: &mut Vec<((u64, u64, u64), String)>| {
        if let Some((triple, lines)) = current.take() {
            let newer = after.is_none_or(|old| triple > old);
            if newer && triple <= upto {
                sections.push((triple, lines.join("\n").trim_end().to_string()));
            }
        }
    };
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            flush(&mut current, &mut sections);
            let token = heading
                .trim_start()
                .trim_start_matches('[')
                .split([']', ' '])
                .next()
                .unwrap_or("");
            if let Some(triple) = parse_triple(token) {
                current = Some((triple, vec![line]));
            }
        } else if let Some((_, lines)) = current.as_mut() {
            lines.push(line);
        }
    }
    flush(&mut current, &mut sections);
    sections.sort_by_key(|(version, _)| *version);
    sections
        .into_iter()
        .map(|(_, section)| section)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Whether a changelog has a concrete published section for this release (not just older entries).
fn changelog_has_section(text: &str, version: (u64, u64, u64)) -> bool {
    text.lines()
        .filter_map(|line| line.strip_prefix("## "))
        .any(|heading| {
            let token = heading
                .trim_start()
                .trim_start_matches('[')
                .split([']', ' '])
                .next()
                .unwrap_or("");
            parse_triple(token) == Some(version)
        })
}

/// The `version` of the `[package]` table in a Cargo.toml text.
pub fn package_version(text: &str) -> Option<String> {
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package
            && let Some(rest) = line.strip_prefix("version")
            && let Some(value) = rest.trim_start().strip_prefix('=')
        {
            return Some(value.trim().trim_matches('"').to_string());
        }
    }
    None
}

/// Whether two commit ids name the same commit. Either one may be a prefix of the other, because a manifest
/// records a short id.
pub fn same_commit(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

/// The lock that serialises every switch. The file is kept; the lock lives as long as the returned handle.
pub fn acquire_lock(dirs: &Dirs) -> Result<File, String> {
    fs::create_dir_all(&dirs.data)
        .map_err(|e| format!("Could not create {}: {e}", dirs.data.display()))?;
    let path = dirs.data.join(LOCK_FILE);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(
            "Another Crtalo update or rollback is running. Wait for it to finish, then try again."
                .to_string(),
        ),
        Err(TryLockError::Error(e)) => Err(format!("Could not lock {}: {e}", path.display())),
    }
}

/// The number of service jobs still queued or running in `jobs`. A job folder whose `job.json` cannot be read is not counted.
pub fn active_jobs(jobs: &Path) -> usize {
    let Ok(entries) = fs::read_dir(jobs) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| fs::read_to_string(entry.path().join("job.json")).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(|job| matches!(job["status"].as_str(), Some("queued" | "running")))
        .count()
}

/// Waits for the active jobs to finish, up to `wait`. Returns how many are still active.
fn wait_for_jobs(jobs: &Path, wait: Duration) -> usize {
    let start = Instant::now();
    loop {
        let active = active_jobs(jobs);
        if active == 0 || start.elapsed() >= wait {
            return active;
        }
        std::thread::sleep(POLL);
    }
}

/// Waits until `<state>/service.json` reports `expected`, up to `wait`. The record is written by the service
/// itself, so it changes only when a new service has started.
fn wait_for_record(state: &Path, expected: &str, wait: Duration) -> bool {
    let start = Instant::now();
    loop {
        if record_version(state).is_some_and(|found| found == expected) {
            return true;
        }
        if start.elapsed() >= wait {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// The version the running service wrote into its record, if the record exists and can be read.
pub fn record_version(state: &Path) -> Option<String> {
    let text = fs::read_to_string(state.join(crate::service::RECORD_FILE)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value["version"].as_str().map(str::to_string)
}

/// Runs `crtalo update`.
pub fn run(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let dirs = paths::current();
    let mut out = std::io::stdout();
    let log = dirs.state.join(LOG_FILE);
    let mut reporter = Reporter::new(parsed.json, &mut out, Some(log));
    if !parsed.check {
        reporter = reporter.streaming();
    }
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let exec = SystemExec;
    let mut ask = |question: &str| ask_yes_no(question);
    run_with(&dirs, &parsed, &exec, &mut reporter, terminal, &mut ask)
}

/// The whole command, with every input passed in: the folders, the program runner, the output and whether
/// a person can answer a question.
pub fn run_with(
    dirs: &Dirs,
    parsed: &UpdateArgs,
    exec: &dyn Exec,
    reporter: &mut Reporter,
    terminal: bool,
    ask: &mut dyn FnMut(&str) -> bool,
) -> Result<(), String> {
    let releases = GitHubReleases;
    run_with_releases(dirs, parsed, exec, &releases, reporter, terminal, ask)
}

/// Same as `run_with`, with an injectable GitHub Releases client for tests.
pub fn run_with_releases(
    dirs: &Dirs,
    parsed: &UpdateArgs,
    exec: &dyn Exec,
    releases: &dyn Releases,
    reporter: &mut Reporter,
    terminal: bool,
    ask: &mut dyn FnMut(&str) -> bool,
) -> Result<(), String> {
    if parsed.check {
        return check(dirs, parsed, exec, releases, reporter);
    }
    let outcome = update(dirs, parsed, exec, releases, reporter, terminal, ask);
    match outcome {
        Ok(()) => Ok(()),
        Err(failed) => {
            if reporter.is_json() {
                reporter.result(
                    &json!({"phase": "error", "message": failed.message, "rolled_back": failed.rolled_back}),
                    &failed.message,
                );
            }
            Err(failed.message)
        }
    }
}

fn load_manifest(dirs: &Dirs) -> Result<Option<Manifest>, String> {
    if let Some(m) = manifest::load(dirs)? {
        return Ok(Some(m));
    }
    Ok(std::env::current_exe()
        .ok()
        .and_then(|exe| super::implicit_manifest(dirs, &exe)))
}

/// `update --check`: reports what is installed and what is available. Builds nothing.
fn check(
    dirs: &Dirs,
    parsed: &UpdateArgs,
    exec: &dyn Exec,
    releases: &dyn Releases,
    reporter: &mut Reporter,
) -> Result<(), String> {
    let manifest = match load_manifest(dirs) {
        Ok(Some(manifest)) => manifest,
        Ok(None) => return check_failed(reporter, None, NOT_INSTALLED.to_string()),
        Err(e) => return check_failed(reporter, None, e),
    };
    match plan(dirs, &manifest, parsed, exec, releases, reporter) {
        Ok(plan) => {
            match &plan.candidate {
                Some(candidate) => {
                    let text = format!(
                        "Crtalo {} is available (you have {}){}{}",
                        candidate.version,
                        manifest.version,
                        if candidate.downgrade {
                            " (an older release)"
                        } else {
                            ""
                        },
                        if candidate.notes.is_empty() {
                            String::new()
                        } else {
                            format!("\n\n{}", candidate.notes)
                        }
                    );
                    reporter.result(&check_json(Some(&manifest), Some(candidate), None), &text);
                }
                None => {
                    let text = format!(
                        "Up to date ({}, {})",
                        manifest.version,
                        manifest.channel.as_str()
                    );
                    reporter.result(&check_json(Some(&manifest), None, None), &text);
                }
            }
            Ok(())
        }
        Err(failed) => check_failed(reporter, Some(&manifest), failed.message),
    }
}

/// Reports a failed check. JSON carries the error in the object and exits 0; text exits 1 with the message.
fn check_failed(
    reporter: &mut Reporter,
    manifest: Option<&Manifest>,
    message: String,
) -> Result<(), String> {
    if reporter.is_json() {
        reporter.result(&check_json(manifest, None, Some(&message)), &message);
        Ok(())
    } else {
        Err(message)
    }
}

const NOT_INSTALLED: &str =
    "Crtalo was not installed with `crtalo install`. Run bin/install in your checkout first.";

/// The JSON of `update --check --json`, as the app reads it.
pub fn check_json(
    installed: Option<&Manifest>,
    candidate: Option<&Candidate>,
    error: Option<&str>,
) -> Value {
    json!({
        "installed": installed.map(|m| json!({
            "version": m.version,
            "commit": m.commit,
            "channel": m.channel.as_str(),
        })),
        "available": candidate.map(|c| json!({
            "version": c.version,
            "ref": c.reference,
            "commit": c.commit,
            "notes": c.notes,
        })),
        "error": error,
    })
}

/// Parses `owner/repo` from a GitHub HTTPS or SSH remote URL.
pub fn github_repo(remote: &str) -> Option<String> {
    let trimmed = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))?;
    let mut parts = path.split('/');
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    if parts.next().is_some() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// The expected GitHub Release archive name for `version` on `(os, arch)`.
pub fn release_asset_name(version: &str, os: &str, arch: &str) -> Option<String> {
    match (os, arch) {
        ("linux", "x86_64") => Some(format!("crtalo-{version}-linux-x86_64.tar.gz")),
        ("macos", "aarch64") => Some(format!("Crtalo-{version}-macos-arm64.dmg")),
        ("macos", "x86_64") => Some(format!("Crtalo-{version}-macos-x86_64.dmg")),
        ("windows", "x86_64") => Some(format!("crtalo-{version}-windows-x86_64.zip")),
        _ => None,
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

/// Picks the newest GitHub Release (or `--to` release) that ships an asset for `(os, arch)` and `SHA256SUMS.txt`.
pub fn find_release_candidate(
    releases_json: &str,
    installed: &str,
    to: Option<&str>,
    os: &str,
    arch: &str,
) -> Result<Option<Candidate>, String> {
    let releases: Vec<GitHubRelease> = serde_json::from_str(releases_json)
        .map_err(|e| format!("Could not read GitHub releases: {e}"))?;
    let mut best: Option<((u64, u64, u64), Candidate)> = None;
    for release in releases {
        if release.draft || release.prerelease {
            continue;
        }
        let Some(triple) = parse_tag(&release.tag_name) else {
            continue;
        };
        if let Some(target_tag) = to {
            if release.tag_name != target_tag {
                continue;
            }
            if installed_triple(installed) == Some(triple) {
                return Ok(None);
            }
        } else if installed_triple(installed).is_some_and(|now| triple <= now) {
            continue;
        }
        let ver = release.tag_name.trim_start_matches('v').to_string();
        let Some(asset_name) = release_asset_name(&ver, os, arch) else {
            continue;
        };
        let Some(asset) = release.assets.iter().find(|a| a.name == asset_name) else {
            continue;
        };
        let Some(sums) = release.assets.iter().find(|a| a.name == "SHA256SUMS.txt") else {
            continue;
        };
        let downgrade = installed_triple(installed).is_some_and(|now| now > triple);
        let notes = release.body.trim().to_string();
        let candidate = Candidate {
            channel: Channel::Stable,
            version: ver,
            reference: release.tag_name.clone(),
            commit: String::new(),
            notes,
            downgrade,
            release: Some(ReleaseAsset {
                name: asset.name.clone(),
                download_url: asset.browser_download_url.clone(),
                sha256_url: sums.browser_download_url.clone(),
            }),
        };
        if best.as_ref().is_none_or(|(prev, _)| triple > *prev) {
            best = Some((triple, candidate));
        }
    }
    Ok(best.map(|(_, candidate)| candidate))
}

/// Cumulative stable notes from the target tag's changelog, with a clearly labelled target-release
/// fallback if the fetch fails or the changelog lacks the target section. Notes never gate installation.
fn release_notes(
    releases: &dyn Releases,
    repo: &str,
    tag: &str,
    installed: &str,
    body: String,
) -> String {
    let display_version = tag.trim_start_matches('v');
    let Some(upto) = parse_tag(tag) else {
        return format!("What's new in Crtalo {display_version}\n\n{body}");
    };
    let url = format!("https://raw.githubusercontent.com/{repo}/{tag}/CHANGELOG.md");
    let fetched = releases.fetch_text(&url);
    let target_missing = fetched
        .as_ref()
        .is_ok_and(|text| !changelog_has_section(text, upto));
    if let Ok(text) = fetched {
        let sections = changelog_sections(&text, installed_triple(installed), upto);
        if !sections.is_empty() && changelog_has_section(&text, upto) {
            return if installed_triple(installed).is_none() {
                format!(
                    "Installed version is unknown; showing all published changelog sections through Crtalo {display_version}.\n\n{sections}"
                )
            } else {
                sections
            };
        }
    }
    // Keep an available release's own notes useful when the cumulative changelog cannot be
    // fetched, but be explicit that these are not guaranteed to cover skipped releases.
    let target = if body.trim().is_empty() {
        format!("No release notes are available for Crtalo {display_version}.")
    } else {
        format!("What's new in Crtalo {display_version}\n\n{}", body.trim())
    };
    let target_warning = if target_missing {
        "The target release is missing from the fetched changelog. "
    } else {
        ""
    };
    if installed_triple(installed).is_none() {
        format!(
            "Installed version is unknown; cumulative notes could not be verified. {target_warning}\n\n{target}"
        )
    } else {
        format!(
            "Could not load the complete changelog since Crtalo {}. {target_warning}Showing target-release notes only.\n\n{target}",
            installed.trim_start_matches('v')
        )
    }
}

/// Extracts the lowercase 64-hex sha256 for `filename` from a `SHA256SUMS.txt` file.
pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        let Some((hash, rest)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let name = rest.trim().trim_start_matches('*').trim_start_matches("./");
        if name == filename && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let mut file =
        File::open(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hasher
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        });
    if actual != expected_hex.to_ascii_lowercase() {
        return Err(format!(
            "Checksum mismatch for {}: expected {expected_hex}, got {actual}.",
            path.display()
        ));
    }
    Ok(())
}

/// Works out the channel and the candidate. For stable installs, prefers prebuilt GitHub Releases and falls
/// back to the source checkout when recorded. Builds nothing.
fn plan(
    dirs: &Dirs,
    manifest: &Manifest,
    parsed: &UpdateArgs,
    exec: &dyn Exec,
    releases: &dyn Releases,
    reporter: &mut Reporter,
) -> Step<Plan> {
    let channel = resolve_channel(manifest, parsed)?;
    if parsed.to.is_some() && channel != Channel::Stable {
        return Err("--to only applies to the stable channel."
            .to_string()
            .into());
    }
    let target_launcher = (!manifest.launcher.as_os_str().is_empty()
        && manifest.launcher != dirs.launcher)
        .then(|| manifest.launcher.clone());

    if channel == Channel::Stable {
        let repo = match &manifest.source {
            Some(source) => github_repo(&source.remote),
            None => Some(DEFAULT_GITHUB_REPO.to_string()),
        };
        if let Some(repo) = repo {
            match releases.list_releases(&repo).and_then(|json| {
                find_release_candidate(
                    &json,
                    &manifest.version,
                    parsed.to.as_deref(),
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                )
            }) {
                Ok(Some(mut candidate)) => {
                    candidate.notes = release_notes(
                        releases,
                        &repo,
                        &candidate.reference,
                        &manifest.version,
                        candidate.notes,
                    );
                    return Ok(Plan {
                        channel,
                        build_dir: manifest
                            .source
                            .as_ref()
                            .map(|s| s.build_dir.clone())
                            .unwrap_or_default(),
                        from_checkout: false,
                        target_launcher,
                        candidate: Some(candidate),
                    });
                }
                // The releases API answered and no published release has a package for this system. A tag
                // pushed before its release is published is not offered, so there is nothing to update to.
                Ok(None) => {
                    if let Some(tag) = parsed.to.as_deref()
                        && installed_triple(&manifest.version) != parse_tag(tag)
                    {
                        return Err(format!(
                            "There is no published release {tag} with a prebuilt package for this system."
                        )
                        .into());
                    }
                    return Ok(Plan {
                        channel,
                        build_dir: PathBuf::new(),
                        from_checkout: false,
                        target_launcher,
                        candidate: None,
                    });
                }
                Err(err) if manifest.source.is_none() => return Err(err.into()),
                Err(err) => reporter.warn(&format!(
                    "Could not check prebuilt releases ({err}); checking source tags instead."
                )),
            }
        }
    }

    let source = manifest.source.clone().ok_or_else(|| {
        "This install has no source to update from. Run bin/install in your checkout again."
            .to_string()
    })?;
    ensure_checkout(exec, &source)?;
    let build = source.build_dir.clone();
    let candidate = find_candidate(
        exec,
        &build,
        manifest,
        channel,
        parsed.to.as_deref(),
        version::has_release_signers(),
        version::ALLOWED_SIGNERS,
        reporter,
    )?;
    Ok(Plan {
        channel,
        build_dir: build,
        from_checkout: true,
        target_launcher,
        candidate,
    })
}

/// The channel to use: `--channel` when given, else the one the install recorded. A checkout install has
/// no channel to fall back on, so it must name one.
pub fn resolve_channel(manifest: &Manifest, parsed: &UpdateArgs) -> Result<Channel, String> {
    match (parsed.channel, manifest.channel) {
        (Some(channel), _) => Ok(channel),
        (None, Channel::Checkout) => Err(
            "Installed from a checkout: run bin/install there again, or use `crtalo update --channel stable` (or edge)."
                .to_string(),
        ),
        (None, channel) => Ok(channel),
    }
}

/// Makes the build checkout exist and fetch from the recorded remote. A missing folder is cloned. An existing
/// one must fetch from the same remote, so a folder that belongs to someone else is never built.
pub fn ensure_checkout(exec: &dyn Exec, source: &Source) -> Step<()> {
    let build = &source.build_dir;
    if !build.exists() {
        if let Some(parent) = build.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
        }
        let args = vec![
            "clone".to_string(),
            source.remote.clone(),
            build.to_string_lossy().into_owned(),
        ];
        let output = exec.run("git", &args, None, &exec::git_env(), &mut |_| {})?;
        if !output.success {
            let _ = fs::remove_dir_all(build);
            return Err(git_failure(&source.remote, &output).into());
        }
        return Ok(());
    }
    let origin = exec::git(exec, build, &["remote", "get-url", "origin"])?;
    if !origin.success || origin.stdout.trim() != source.remote.trim() {
        return Err(format!(
            "The build checkout {} does not fetch from {}, so it was not used. Move that folder aside and run crtalo update again.",
            build.display(),
            source.remote
        )
        .into());
    }
    let fetch = exec::git(
        exec,
        build,
        &["fetch", "--tags", "--force", "--prune", "origin"],
    )?;
    if !fetch.success {
        return Err(git_failure(&source.remote, &fetch).into());
    }
    Ok(())
}

/// The message for a failed git command against the remote. An authentication failure gets its own hint.
fn git_failure(remote: &str, output: &Output) -> String {
    let text = exec::failure_text(output);
    let lower = text.to_ascii_lowercase();
    if lower.contains("authentication")
        || lower.contains("could not read username")
        || lower.contains("terminal prompts disabled")
        || lower.contains("permission denied")
    {
        format!(
            "Git could not sign in to {remote}. Check your git credentials for that address (a private repository needs them), then run crtalo update again. Git said: {text}"
        )
    } else {
        format!("Git could not reach {remote}: {text}")
    }
}

/// Finds the candidate for the channel. Stable reads release tags and checks their signature; edge reads the
/// tip of the default branch and is never signature-checked.
#[allow(clippy::too_many_arguments)]
pub fn find_candidate(
    exec: &dyn Exec,
    build: &Path,
    manifest: &Manifest,
    channel: Channel,
    to: Option<&str>,
    has_signers: bool,
    signers: &str,
    reporter: &mut Reporter,
) -> Step<Option<Candidate>> {
    match channel {
        Channel::Stable => {
            let listing = exec::git(exec, build, &["tag", "--list"])?;
            if !listing.success {
                return Err(format!("Could not list the release tags: {}", exec::failure_text(&listing)).into());
            }
            let tags: Vec<String> = listing.stdout.lines().map(|l| l.trim().to_string()).collect();
            let Some(tag) = choose_stable(&tags, &manifest.version, to)? else {
                return Ok(None);
            };
            verify_release(exec, build, &tag, has_signers, signers, reporter)?;
            let commit = short_commit(exec, build, &format!("{tag}^{{commit}}"))?;
            let triple = parse_tag(&tag).ok_or_else(|| format!("{tag} is not a release tag."))?;
            let version = tag.trim_start_matches('v').to_string();
            let downgrade = installed_triple(&manifest.version).is_some_and(|now| now > triple);
            let notes = stable_notes(exec, build, &tag, &manifest.version, triple);
            Ok(Some(Candidate {
                channel,
                version,
                reference: tag,
                commit,
                notes,
                downgrade,
                release: None,
            }))
        }
        Channel::Edge => {
            let branch = default_branch(exec, build);
            let reference = format!("origin/{branch}");
            let commit = short_commit(exec, build, &reference)?;
            reporter.warn("Edge builds come from the tip of the main branch and are not signature-checked.");
            if same_commit(&commit, &manifest.commit) {
                return Ok(None);
            }
            let cargo_spec = format!("{reference}:Cargo.toml");
            let cargo = exec::git(exec, build, &["show", cargo_spec.as_str()])?;
            let version = package_version(&cargo.stdout).unwrap_or_else(|| manifest.version.clone());
            let notes = edge_notes(exec, build, &manifest.commit, &reference);
            Ok(Some(Candidate {
                channel,
                version,
                reference,
                commit,
                notes,
                downgrade: false,
                release: None,
            }))
        }
        Channel::Checkout => Err(
            "Installed from a checkout: run bin/install there again, or use `crtalo update --channel stable` (or edge)."
                .to_string()
                .into(),
        ),
    }
}

/// The name of the default branch of origin, from its remote HEAD. Falls back to `main`.
fn default_branch(exec: &dyn Exec, build: &Path) -> String {
    exec::git(exec, build, &["symbolic-ref", "refs/remotes/origin/HEAD"])
        .ok()
        .filter(|out| out.success)
        .and_then(|out| {
            out.stdout
                .trim()
                .strip_prefix("refs/remotes/origin/")
                .map(str::to_string)
        })
        .unwrap_or_else(|| "main".to_string())
}

fn short_commit(exec: &dyn Exec, build: &Path, reference: &str) -> Step<String> {
    let out = exec::git(exec, build, &["rev-parse", "--short", reference])?;
    if !out.success {
        return Err(format!("Could not find {reference}: {}", exec::failure_text(&out)).into());
    }
    Ok(out.stdout.trim().to_string())
}

/// The changelog sections between the installed release and the tag. Missing changelog text gives one plain line.
fn stable_notes(
    exec: &dyn Exec,
    build: &Path,
    tag: &str,
    installed: &str,
    upto: (u64, u64, u64),
) -> String {
    let display_version = tag.trim_start_matches('v');
    let spec = format!("{tag}:CHANGELOG.md");
    let show = exec::git(exec, build, &["show", spec.as_str()]);
    let text = show
        .ok()
        .filter(|out| out.success)
        .map(|out| out.stdout)
        .unwrap_or_default();
    if !changelog_has_section(&text, upto) {
        return format!(
            "The target release Crtalo {display_version} has no section in the fetched changelog; cumulative notes are unavailable."
        );
    }
    let sections = changelog_sections(&text, installed_triple(installed), upto);
    if sections.is_empty() {
        "No changelog section for this release.".to_string()
    } else if installed_triple(installed).is_none() {
        format!(
            "Installed version is unknown; showing all published changelog sections through Crtalo {display_version}.\n\n{sections}"
        )
    } else {
        sections
    }
}

/// The commits between the installed commit and the ref, one per line. An unknown installed commit gives the last ten.
fn edge_notes(exec: &dyn Exec, build: &Path, installed: &str, reference: &str) -> String {
    let range = format!("{installed}..{reference}");
    let max = format!("--max-count={NOTES_LINES}");
    let mut out = if installed == "unknown" {
        None
    } else {
        exec::git(
            exec,
            build,
            &["log", "--oneline", max.as_str(), range.as_str()],
        )
        .ok()
        .filter(|out| out.success)
    };
    if out.is_none() {
        out = exec::git(
            exec,
            build,
            &["log", "--oneline", "-n", NOTES_FALLBACK, reference],
        )
        .ok();
    }
    out.map(|o| o.stdout.trim_end().to_string())
        .unwrap_or_default()
}

/// Checks the release tag's signature against the signers compiled into this build. With no signers yet the
/// tag is accepted with a warning. Edge never reaches this function.
pub fn verify_release(
    exec: &dyn Exec,
    build: &Path,
    tag: &str,
    has_signers: bool,
    signers: &str,
    reporter: &mut Reporter,
) -> Step<()> {
    if !has_signers {
        reporter.warn(
            "Release signing is not set up yet: accepting the tag without a signature check.",
        );
        return Ok(());
    }
    let file =
        std::env::temp_dir().join(format!("crtalo-signers-{}-{}", std::process::id(), nanos()));
    fs::write(&file, signers).map_err(|e| format!("Could not write {}: {e}", file.display()))?;
    let args = vec![
        "-C".to_string(),
        build.to_string_lossy().into_owned(),
        "-c".to_string(),
        "gpg.format=ssh".to_string(),
        "-c".to_string(),
        format!("gpg.ssh.allowedSignersFile={}", file.display()),
        "verify-tag".to_string(),
        tag.to_string(),
    ];
    let result = exec.run("git", &args, None, &exec::git_env(), &mut |_| {});
    let _ = fs::remove_file(&file);
    let output = result?;
    if output.success {
        Ok(())
    } else {
        Err(format!(
            "Release {tag} is not signed by a trusted release key, so it was refused. Git said: {}",
            exec::failure_text(&output)
        )
        .into())
    }
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// The consent step. `--yes` always passes. Without it a person must answer at a terminal, and JSON or a
/// pipe has no one to answer.
fn consent(
    parsed: &UpdateArgs,
    terminal: bool,
    ask: &mut dyn FnMut(&str) -> bool,
    question: &str,
) -> Step<()> {
    if parsed.yes {
        return Ok(());
    }
    if parsed.json || !terminal {
        return Err("This needs --yes: there is no terminal to ask in."
            .to_string()
            .into());
    }
    if ask(question) {
        Ok(())
    } else {
        Err("Cancelled. Nothing was changed.".to_string().into())
    }
}

/// The whole install: plan, consent, prepare (phase A) and switch (phase B).
fn update(
    dirs: &Dirs,
    parsed: &UpdateArgs,
    exec: &dyn Exec,
    releases: &dyn Releases,
    reporter: &mut Reporter,
    terminal: bool,
    ask: &mut dyn FnMut(&str) -> bool,
) -> Step<()> {
    let manifest = load_manifest(dirs)?.ok_or_else(|| NOT_INSTALLED.to_string())?;
    reporter.phase("fetch", "Fetching the release list...");
    let plan = plan(dirs, &manifest, parsed, exec, releases, reporter)?;
    let Some(candidate) = plan.candidate.clone() else {
        let text = format!(
            "Up to date ({}, {})",
            manifest.version,
            manifest.channel.as_str()
        );
        reporter.result(
            &json!({"phase": "done", "installed": manifest.version, "reload_chats": false, "restart_windows": RESTART_WINDOWS}),
            &text,
        );
        return Ok(());
    };
    if candidate.downgrade && !parsed.yes {
        return Err(format!("Going back to {} needs --yes.", candidate.version).into());
    }
    if terminal && !parsed.yes && !parsed.json {
        reporter.note(&format!(
            "Crtalo {} is available (you have {}).",
            candidate.version, manifest.version
        ));
        if !candidate.notes.is_empty() {
            reporter.note(&candidate.notes);
        }
    }
    consent(
        parsed,
        terminal,
        ask,
        &format!("Install {}?", candidate.version),
    )?;
    reporter.phase(
        "fetch",
        &format!("Found {} ({}).", candidate.version, candidate.reference),
    );

    let prepared = prepare(dirs, &plan, &candidate, exec, releases, reporter)?;
    let timing = Timing {
        job_wait: JOB_WAIT,
        restart_wait: RESTART_WAIT,
    };
    let done = switch(dirs, &plan, &prepared, exec, reporter, &timing)?;

    let text = format!(
        "Updated Crtalo from {} to {}.\nOpen Crtalo windows are still on {}. They will show \"Restart to update\".{}",
        manifest.version,
        done.installed,
        manifest.version,
        if done.reload_chats {
            "\nMCP tools changed: run /reload in OpenCode chats."
        } else {
            ""
        }
    );
    reporter.result(
        &json!({"phase": "done", "installed": done.installed, "reload_chats": done.reload_chats, "restart_windows": RESTART_WINDOWS}),
        &text,
    );
    Ok(())
}

/// The waits the switch uses. Tests set them to zero.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub job_wait: Duration,
    pub restart_wait: Duration,
}

/// The built and checked binary, ready to switch to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub binary: PathBuf,
    /// The version the new binary reports.
    pub version: String,
}

/// What the switch did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub installed: String,
    pub reload_chats: bool,
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "crtalo.exe"
    } else {
        "crtalo"
    }
}

/// The console command that waits for the install on Windows, beside the new program. Elsewhere it is the program itself.
fn installer_program(binary: &Path) -> PathBuf {
    if cfg!(windows) {
        for name in ["crtalo-cli.exe", "crtalo.com"] {
            let cli = binary.with_file_name(name);
            if cli.is_file() {
                return cli;
            }
        }
    }
    binary.to_path_buf()
}

/// Phase A: downloads and verifies a prebuilt GitHub Release when available, or checks out and builds from
/// source. Nothing the person uses is touched.
pub fn prepare(
    dirs: &Dirs,
    plan: &Plan,
    candidate: &Candidate,
    exec: &dyn Exec,
    releases: &dyn Releases,
    reporter: &mut Reporter,
) -> Step<Prepared> {
    if let Some(asset) = &candidate.release {
        return prepare_release(dirs, plan, candidate, asset, exec, releases, reporter);
    }
    let git_found = setup_assistant::find_program(std::env::var_os("PATH").as_deref(), "git");
    if git_found.is_none() {
        return Err(
            "git was not found on PATH. Install git, then run crtalo update again."
                .to_string()
                .into(),
        );
    }
    if setup_assistant::find_program(std::env::var_os("PATH").as_deref(), "cargo").is_none() {
        return Err(
            "Rust is not installed (cargo was not found). Install Rust from https://rustup.rs, then run crtalo update again."
                .to_string()
                .into(),
        );
    }
    fs::create_dir_all(&dirs.cache)
        .map_err(|e| format!("Could not create {}: {e}", dirs.cache.display()))?;
    match free_bytes(&dirs.cache) {
        Some(free) if free < MIN_FREE_BYTES => {
            return Err(format!(
                "The build needs about 5 GB free in {}, but only {} is free. Free some space and run crtalo update again.",
                dirs.cache.display(),
                human(free)
            )
            .into());
        }
        Some(_) => {}
        None => {
            reporter.warn("Could not check the free disk space, so the build may run out of room.")
        }
    }

    reporter.phase("build", &format!("Checking out {}...", candidate.reference));
    let checkout = exec::git(
        exec,
        &plan.build_dir,
        &[
            "checkout",
            "--force",
            "--detach",
            candidate.reference.as_str(),
        ],
    )?;
    if !checkout.success {
        return Err(format!(
            "Could not check out {}: {}",
            candidate.reference,
            exec::failure_text(&checkout)
        )
        .into());
    }
    let clean = exec::git(exec, &plan.build_dir, &["clean", "-fdx"])?;
    if !clean.success {
        return Err(format!(
            "Could not clean the build checkout: {}",
            exec::failure_text(&clean)
        )
        .into());
    }

    let target = dirs.cache.join("target");
    reporter.phase(
        "build",
        "Building the release (this can take a few minutes)...",
    );
    let mut args: Vec<String> = ["build", "--locked", "--release"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    // Build with the Rust the release pins. A tool such as mise can force another toolchain through
    // RUSTUP_TOOLCHAIN, and rustup's `+toolchain` argument is the one thing that still wins over it.
    let mut pinned: Option<String> = None;
    if let Some(channel) = fs::read_to_string(plan.build_dir.join("rust-toolchain.toml"))
        .ok()
        .and_then(|text| pinned_channel(&text))
        && setup_assistant::find_program(std::env::var_os("PATH").as_deref(), "rustup").is_some()
    {
        let install = exec::plain(
            exec,
            "rustup",
            &[
                "toolchain",
                "install",
                &channel,
                "--profile",
                "minimal",
                "--no-self-update",
            ],
        );
        if install.is_ok_and(|out| out.success) {
            args.insert(0, format!("+{channel}"));
            pinned = Some(channel);
        } else {
            reporter.warn(&format!(
                "Rust {channel}, which this release pins, could not be installed, so the build uses your default Rust."
            ));
        }
    }
    let env = vec![(
        "CARGO_TARGET_DIR".to_string(),
        target.to_string_lossy().into_owned(),
    )];
    let mut pending: Option<String> = None;
    let mut last_emit = Instant::now();
    let output = {
        let mut on_line = |line: &str| {
            let text = line.trim();
            if text.starts_with("Compiling ") {
                pending = Some(text.to_string());
            }
            if last_emit.elapsed() >= PROGRESS_EVERY
                && let Some(message) = pending.take()
            {
                reporter.phase("build", &message);
                last_emit = Instant::now();
            }
        };
        exec.run(
            "cargo",
            &args,
            Some(plan.build_dir.as_path()),
            &env,
            &mut on_line,
        )?
    };
    if !output.success {
        return Err(format!("The build failed:\n{}", exec::tail(&output.stderr, 20)).into());
    }

    let binary = target.join("release").join(exe_name());
    if !binary.is_file() {
        return Err(format!("The build did not produce {}.", binary.display()).into());
    }
    if std::env::var_os("CRTALO_SKIP_WEB_VIEWER").is_none_or(|v| v.is_empty()) {
        build_source_viewer(
            &plan.build_dir,
            &target,
            pinned.as_deref(),
            exec,
            reporter,
        );
    }
    verify_binary(dirs, plan, candidate, &binary, exec, reporter)
}

/// Rebuilds the browser viewer for a source/checkout update and places it at `<target>/web` so
/// `find_viewer_assets` finds it beside the built binary during `switch`. Failures warn and
/// continue rather than aborting the update on offline or minimal machines.
fn build_source_viewer(
    build_dir: &Path,
    target: &Path,
    pinned_toolchain: Option<&str>,
    exec: &dyn Exec,
    reporter: &mut Reporter,
) {
    let built_viewer = build_dir.join("target").join("web");
    let target_viewer = target.join("web");
    if !super::same_dir(&built_viewer, &target_viewer) && target_viewer.exists() {
        let _ = fs::remove_dir_all(&target_viewer);
    }
    let script = build_dir.join("scripts").join("web-build.sh");
    if !script.is_file() {
        reporter.warn("This checkout has no scripts/web-build.sh, so the browser viewer was not rebuilt.");
        return;
    }
    let bash = find_bash();
    reporter.phase("build", "Building the browser viewer...");
    let mut env = vec![(
        "CARGO_TARGET_DIR".to_string(),
        target.to_string_lossy().into_owned(),
    )];
    if let Some(channel) = pinned_toolchain {
        env.push(("RUSTUP_TOOLCHAIN".to_string(), channel.to_string()));
    }
    let output = exec.run(
        &bash,
        &["scripts/web-build.sh".to_string()],
        Some(build_dir),
        &env,
        &mut |_| {},
    );
    match output {
        Ok(out) if out.success => {
            if !super::is_viewer_build_dir(&built_viewer) {
                reporter.warn(&format!(
                    "The browser viewer build finished without index.html and a .wasm in {}; keeping the currently installed viewer.",
                    built_viewer.display()
                ));
                return;
            }
            if !super::same_dir(&built_viewer, &target_viewer)
                && let Err(error) = super::copy_viewer_dir(&built_viewer, &target_viewer)
            {
                reporter.warn(&format!(
                    "Could not stage the rebuilt browser viewer ({error}); keeping the currently installed viewer."
                ));
            }
        }
        Ok(out) => {
            reporter.warn(&format!(
                "Could not rebuild the browser viewer (keeping the currently installed one): {}",
                exec::failure_text(&out)
            ));
        }
        Err(error) => {
            reporter.warn(&format!(
                "Could not run scripts/web-build.sh to rebuild the browser viewer (keeping the currently installed one): {error}"
            ));
        }
    }
}

fn find_bash() -> String {
    #[cfg(windows)]
    {
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            let git_bash = PathBuf::from(program_files).join(r"Git\bin\bash.exe");
            if git_bash.is_file() {
                return git_bash.to_string_lossy().into_owned();
            }
        }
    }
    "bash".to_string()
}

fn prepare_release(
    dirs: &Dirs,
    plan: &Plan,
    candidate: &Candidate,
    asset: &ReleaseAsset,
    exec: &dyn Exec,
    releases: &dyn Releases,
    reporter: &mut Reporter,
) -> Step<Prepared> {
    let stage = dirs.cache.join("releases").join(&candidate.version);
    if stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    fs::create_dir_all(&stage).map_err(|e| format!("Could not create {}: {e}", stage.display()))?;

    reporter.phase("build", &format!("Downloading {}...", asset.name));
    let sums = releases.fetch_text(&asset.sha256_url)?;
    let expected = parse_sha256sums(&sums, &asset.name).ok_or_else(|| {
        format!(
            "SHA256SUMS.txt in {} does not list {}.",
            candidate.reference, asset.name
        )
    })?;
    let archive = stage.join(&asset.name);
    releases.download(&asset.download_url, &archive)?;

    reporter.phase("verify", &format!("Verifying {}...", asset.name));
    verify_file_sha256(&archive, &expected)?;

    let extract = stage.join("extracted");
    fs::create_dir_all(&extract)
        .map_err(|e| format!("Could not create {}: {e}", extract.display()))?;
    let binary = extract_release_asset(&archive, &extract, exec)?;
    verify_binary(dirs, plan, candidate, &binary, exec, reporter)
}

fn extract_release_asset(archive: &Path, extract: &Path, exec: &dyn Exec) -> Step<PathBuf> {
    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if name.ends_with(".tar.gz") {
        let out = exec.run(
            "tar",
            &[
                "-xzf".to_string(),
                archive.to_string_lossy().into_owned(),
                "-C".to_string(),
                extract.to_string_lossy().into_owned(),
            ],
            None,
            &[],
            &mut |_| {},
        )?;
        if !out.success {
            return Err(format!("Could not unpack {name}: {}", exec::failure_text(&out)).into());
        }
    } else if name.ends_with(".zip") {
        let quote = |p: &Path| p.to_string_lossy().replace('\'', "''");
        let script = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            quote(archive),
            quote(extract)
        );
        let out = exec.run(
            "powershell",
            &["-NoProfile".to_string(), "-Command".to_string(), script],
            None,
            &[],
            &mut |_| {},
        )?;
        if !out.success {
            return Err(format!("Could not unpack {name}: {}", exec::failure_text(&out)).into());
        }
    } else if name.ends_with(".dmg") {
        let mount = extract.join("mount");
        fs::create_dir_all(&mount)
            .map_err(|e| format!("Could not create {}: {e}", mount.display()))?;
        let attach = exec.run(
            "hdiutil",
            &[
                "attach".to_string(),
                "-nobrowse".to_string(),
                "-readonly".to_string(),
                "-mountpoint".to_string(),
                mount.to_string_lossy().into_owned(),
                archive.to_string_lossy().into_owned(),
            ],
            None,
            &[],
            &mut |_| {},
        )?;
        if !attach.success {
            return Err(format!("Could not mount {name}: {}", exec::failure_text(&attach)).into());
        }
        let app_bin = mount.join("Crtalo.app/Contents/MacOS").join(exe_name());
        let dest = extract.join(exe_name());
        let copy_result = fs::copy(&app_bin, &dest)
            .map(|_| ())
            .map_err(|e| format!("Could not read {}: {e}", app_bin.display()));
        // The viewer in the bundle's Resources rides along beside the extracted program,
        // where the new build's installer looks for it. An older DMG without one copies
        // nothing and still updates.
        let web_result = copy_dmg_web_viewer(&mount, extract);
        let _ = exec.run(
            "hdiutil",
            &[
                "detach".to_string(),
                mount.to_string_lossy().into_owned(),
                "-force".to_string(),
            ],
            None,
            &[],
            &mut |_| {},
        );
        copy_result?;
        web_result?;
        set_executable(&dest)?;
    } else {
        return Err(format!("Unsupported release archive format: {name}").into());
    }

    find_extracted_binary(extract, exe_name()).ok_or_else(|| {
        format!(
            "The downloaded archive {name} did not contain {}.",
            exe_name()
        )
        .into()
    })
}

/// Copies the browser viewer from a mounted DMG's app bundle to `extract/web`, beside the
/// extracted program. A bundle with no viewer build (an older release) is not an error: the
/// update proceeds exactly as it did before the viewer shipped, simply without one.
fn copy_dmg_web_viewer(mount: &Path, extract: &Path) -> Result<(), String> {
    let viewer = mount
        .join("Crtalo.app")
        .join("Contents")
        .join("Resources")
        .join("web");
    if !super::is_viewer_build_dir(&viewer) {
        return Ok(());
    }
    super::copy_viewer_dir(&viewer, &extract.join("web"))
}

fn find_extracted_binary(dir: &Path, wanted: &str) -> Option<PathBuf> {
    let direct = dir.join(wanted);
    if direct.is_file() {
        return Some(direct);
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && let Some(found) = find_extracted_binary(&path, wanted)
        {
            return Some(found);
        }
    }
    None
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)
        .map_err(|e| format!("Could not read permissions of {}: {e}", path.display()))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms)
        .map_err(|e| format!("Could not mark {} executable: {e}", path.display()))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// The `channel` of a rust-toolchain.toml, when it is a plain toolchain name (letters, digits, dots,
/// dashes and underscores), so it can be passed to cargo as `+channel`.
pub fn pinned_channel(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "channel" {
            return None;
        }
        let value = value.trim().trim_matches('"');
        let plain = !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        plain.then(|| value.to_string())
    })
}

/// The free bytes available where `dir` lives, or `None` when the system does not say.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // The statvfs field types differ between Linux and macOS, so one of these casts is needed.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs reads the NUL-terminated path and writes only into the struct it is given, which is zeroed first.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the pointers are valid for the duration of the call, as described above.
    let rc = unsafe { libc::statvfs(path.as_ptr(), &mut stats) };
    if rc != 0 {
        return None;
    }
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

/// The free bytes available where `dir` lives, or `None` when the system does not say.
#[cfg(windows)]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available: u64 = 0;
    // SAFETY: the path is NUL-terminated and the out pointer is valid for the call; the other pointers are allowed to be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

/// Other platforms have no free-space check here.
#[cfg(not(any(unix, windows)))]
pub fn free_bytes(_dir: &Path) -> Option<u64> {
    None
}

fn human(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

/// Checks the built binary without touching real data: its version, its settings dry run and a headless export
/// of a bundled demo drawing.
fn verify_binary(
    dirs: &Dirs,
    plan: &Plan,
    candidate: &Candidate,
    binary: &Path,
    exec: &dyn Exec,
    reporter: &mut Reporter,
) -> Step<Prepared> {
    reporter.phase("verify", "Checking the new build...");
    let program = binary.to_string_lossy().into_owned();
    let version_out = exec.run(&program, &["--version".to_string()], None, &[], &mut |_| {})?;
    let expected = if candidate.channel == Channel::Stable {
        candidate.version.as_str()
    } else {
        candidate.commit.as_str()
    };
    if !version_out.success || !version_out.stdout.contains(expected) {
        return Err(format!(
            "The new build reports {:?} instead of {expected}, so it was not installed.",
            version_out.stdout.trim()
        )
        .into());
    }
    let version = version_out
        .stdout
        .split_whitespace()
        .nth(1)
        .unwrap_or(candidate.version.as_str())
        .to_string();

    let dry = exec.run(
        &program,
        &[
            "migrate".to_string(),
            "--dry-run".to_string(),
            "--json".to_string(),
        ],
        None,
        &[],
        &mut |_| {},
    )?;
    let report: Value = dry
        .stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or(Value::Null);
    if !dry.success || report["ok"] != Value::Bool(true) {
        let reason = report["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| exec::failure_text(&dry));
        return Err(format!("The new build's settings check failed: {reason}").into());
    }

    let demo = plan
        .build_dir
        .join("demo")
        .join("region")
        .join("checkout-messy.rune-canvas.json");
    if demo.is_file() {
        let smoke_dir = dirs.cache.join("smoke");
        let smoke = smoke_dir.join("smoke.svg");
        let _ = fs::remove_file(&smoke);
        fs::create_dir_all(&smoke_dir)
            .map_err(|e| format!("Could not create {}: {e}", smoke_dir.display()))?;
        let export = exec.run(
            &program,
            &[
                "--headless-document".to_string(),
                demo.to_string_lossy().into_owned(),
                "--export".to_string(),
                smoke.to_string_lossy().into_owned(),
            ],
            None,
            &[],
            &mut |_| {},
        )?;
        if !export.success {
            reporter.warn(&format!(
                "The headless export check did not run here ({}). The build still passed its version and settings checks.",
                exec::failure_text(&export)
            ));
        } else if !fs::metadata(&smoke).is_ok_and(|m| m.len() > 0) {
            return Err(
                "The headless export check finished but wrote nothing, so the build was not installed."
                    .to_string()
                    .into(),
            );
        }
    }
    Ok(Prepared {
        binary: binary.to_path_buf(),
        version,
    })
}

/// Phase B: under the lock, waits for service jobs, installs the new build, migrates, restarts the service
/// and reports whether OpenCode chats need `/reload`. A migration failure rolls back to the kept build.
pub fn switch(
    dirs: &Dirs,
    plan: &Plan,
    prepared: &Prepared,
    exec: &dyn Exec,
    reporter: &mut Reporter,
    timing: &Timing,
) -> Step<Done> {
    let _lock = acquire_lock(dirs)?;
    let runner = ServiceCommands(exec);
    let service_installed = matches!(
        service_manager::status_using(dirs, &runner),
        service_manager::Status::Installed { .. }
    );
    if service_installed {
        reporter.phase("service", "Waiting for running service jobs to finish...");
        let jobs = dirs.data.join("jobs");
        let remaining = wait_for_jobs(&jobs, timing.job_wait);
        if remaining > 0 {
            reporter.warn(&format!(
                "{remaining} service job(s) were still running after two minutes. They will be marked interrupted; submit them again."
            ));
        }
    }

    reporter.phase("switch", &format!("Installing {}...", prepared.version));
    let installer = installer_program(&prepared.binary);
    let mut install_args = vec![
        "install".to_string(),
        "--channel".to_string(),
        plan.channel.as_str().to_string(),
    ];
    if plan.from_checkout {
        install_args.push("--from-checkout".to_string());
        install_args.push(plan.build_dir.to_string_lossy().into_owned());
    }
    if let Some(target_launcher) = &plan.target_launcher
        && target_launcher != &dirs.launcher
    {
        install_args.push("--launcher".to_string());
        install_args.push(target_launcher.to_string_lossy().into_owned());
    }
    let install = exec.run(
        &installer.to_string_lossy(),
        &install_args,
        None,
        &[],
        &mut |_| {},
    )?;
    if !install.success {
        return Err(format!(
            "The new build could not be installed: {}",
            exec::failure_text(&install)
        )
        .into());
    }

    reporter.phase("migrate", "Upgrading your settings and drawings...");
    let launcher = plan
        .target_launcher
        .as_deref()
        .unwrap_or(&dirs.launcher)
        .to_string_lossy()
        .into_owned();
    let migrate = exec.run(
        &launcher,
        &["migrate".to_string(), "--json".to_string()],
        None,
        &[],
        &mut |_| {},
    )?;
    if !migrate.success {
        let reason = exec::failure_text(&migrate);
        let manifest_now =
            manifest::load(dirs)?.ok_or_else(|| "The install manifest is missing.".to_string())?;
        let ctx = migrate::Ctx {
            config: dirs.config.clone(),
            data: dirs.data.clone(),
        };
        return match rollback::roll_back(dirs, exec, &ctx, &manifest_now, reporter) {
            Ok(rolled) => Err(Failed {
                message: format!(
                    "The new build could not upgrade your settings ({reason}). Crtalo went back to {}.",
                    rolled.version
                ),
                rolled_back: true,
            }),
            Err(error) => Err(Failed {
                message: format!(
                    "The new build could not upgrade your settings ({reason}), and going back failed too: {error}"
                ),
                rolled_back: false,
            }),
        };
    }

    reporter.phase("service", "Restarting the service...");
    match service_manager::restart_if_installed_using(dirs, &runner) {
        Ok(Restart::Restarted) => {
            if !wait_for_record(&dirs.state, &prepared.version, timing.restart_wait) {
                reporter.warn("The service did not report the new version in time. Run crtalo service status to check it.");
            }
        }
        Ok(Restart::Skipped(reason)) => {
            reporter.warn(&format!("The service was not restarted: {reason}"))
        }
        Ok(Restart::NotInstalled) => {}
        Err(error) => reporter.warn(&format!(
            "The service could not be restarted: {error}. Run crtalo service restart."
        )),
    }

    let old_digest = version::tools_digest();
    let binary = prepared.binary.to_string_lossy().into_owned();
    let reload_chats = match exec::plain(exec, &binary, &["--mcp-tools-digest"]) {
        Ok(out) if out.success => out.stdout.trim() != old_digest,
        _ => true,
    };
    Ok(Done {
        installed: prepared.version.clone(),
        reload_chats,
    })
}
