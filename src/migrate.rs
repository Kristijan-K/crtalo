//! Upgrades the settings and data that OpenDraw keeps between versions, and refuses to write user
//! files when a newer build has been here first.
//!
//! The config folder's `schema.json` records the data version that its files were written for. A
//! missing file means version 1, today's layout. A build that finds an older version takes an
//! exclusive lock, copies the user's settings to a snapshot, applies each step in order and records
//! the new version after every step. A build that finds a newer version writes no user file, so it
//! can never undo what the newer build saved.

use crate::paths;
use crate::persistence::atomic_write;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cmp::Ordering;
use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use uuid::Uuid;

/// The data version this build writes. Production has no migration steps yet, so this is today's
/// layout, and a missing `schema.json` means version 1.
pub const DATA_VERSION: u32 = 1;

/// The migration steps this build runs. Each pair is the version a step starts from, so the step
/// moves the data from that version to the next. Production has none yet.
const STEPS: &[(u32, Step)] = &[];

/// Files directly in the data folder that are this large or larger are left out of a snapshot, so
/// a snapshot stays small.
const SNAPSHOT_FILE_LIMIT: u64 = 5 * 1024 * 1024;

/// The number of snapshots kept. Older ones are deleted after a new snapshot is made.
const KEPT_SNAPSHOTS: usize = 3;

/// The data folders a snapshot copies in full. Everything else in the data folder is either large,
/// rebuildable or the snapshots themselves.
const SNAPSHOT_FOLDERS: &[&str] = &["stamps", "recovery"];

/// The lock that serialises upgrades between the window and the service.
const LOCK_FILE: &str = "upgrade.lock";

/// The file that records the data version.
const SCHEMA_FILE: &str = "schema.json";

/// The error of the first upgrade that failed in this process. Set once at startup; writers check it
/// through `write_allowed`.
static STARTUP_FAILURE: OnceLock<String> = OnceLock::new();

/// The two folders a migration works on. Tests build one from temporary folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ctx {
    pub config: PathBuf,
    pub data: PathBuf,
}

impl Ctx {
    /// The folders of this process, from the environment.
    pub fn current() -> Self {
        let dirs = paths::current();
        Self {
            config: dirs.config,
            data: dirs.data,
        }
    }
}

/// Moves the data from version N to N+1. A step must be idempotent, so running it on data it has
/// already converted changes nothing.
pub type Step = fn(&Ctx) -> Result<(), String>;

/// Where the files stand compared with this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The files are at the version this build writes.
    Current,
    /// The files are older and an upgrade will run.
    Behind { from: u32, to: u32 },
    /// The files were written by a newer build, which this one must not change.
    Ahead { found: u32, known: u32 },
}

/// What an upgrade did. `from` and `to` are equal when nothing needed doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub from: u32,
    pub to: u32,
    /// The snapshot taken before the first step, when a step ran.
    pub snapshot: Option<PathBuf>,
}

/// The contents of `schema.json`.
#[derive(Serialize, Deserialize)]
struct Schema {
    data_version: u32,
    #[serde(default)]
    written_by: String,
}

/// Where the files stand compared with the version this build writes.
///
/// A schema file that cannot be read counts as current here, because nothing can be decided from
/// it. `ensure_current` reports such a file as an error before it changes anything.
pub fn state(ctx: &Ctx) -> State {
    found(ctx).map_or(State::Current, |found| classify(found, DATA_VERSION))
}

/// Brings the settings and data to the version this build writes. Runs the steps, taking a snapshot
/// first and restoring it if a step fails. Does nothing when the files are already current.
pub fn ensure_current(ctx: &Ctx) -> Result<Outcome, String> {
    ensure_current_with(ctx, STEPS, DATA_VERSION)
}

/// Brings the files to `target` by running `steps`, which must cover every version from the found
/// one up to `target`.
///
/// The fast path only reads `schema.json`. An upgrade takes the lock, checks the state again in
/// case another process finished first, takes a snapshot and then runs each step, recording the new
/// version after each one. A step that fails restores the snapshot and returns the error. A newer
/// version is refused before anything is touched.
pub fn ensure_current_with(
    ctx: &Ctx,
    steps: &[(u32, Step)],
    target: u32,
) -> Result<Outcome, String> {
    let initial = found(ctx)?;
    if upgrade_needed(initial, target)?.is_none() {
        return Ok(unchanged(initial));
    }
    fs::create_dir_all(&ctx.data).map_err(|e| io_err(&ctx.data, e))?;
    let lock_path = ctx.data.join(LOCK_FILE);
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| io_err(&lock_path, e))?;
    lock.lock().map_err(|e| io_err(&lock_path, e))?;

    // Another process may have finished the upgrade while this one waited for the lock.
    let current = found(ctx)?;
    let Some(from) = upgrade_needed(current, target)? else {
        return Ok(unchanged(current));
    };
    // Every step must exist before anything is written, so a gap changes nothing.
    for version in from..target {
        if !steps.iter().any(|(step_from, _)| *step_from == version) {
            return Err(format!(
                "This build has no migration from data version {version} to {}.",
                version + 1
            ));
        }
    }

    let snapshot = make_snapshot(ctx, from, target)?;
    for version in from..target {
        let step = steps
            .iter()
            .find(|(step_from, _)| *step_from == version)
            .map(|(_, step)| *step)
            .ok_or_else(|| format!("No migration from data version {version}."))?;
        let applied = step(ctx).and_then(|()| write_schema(ctx, version + 1));
        if let Err(error) = applied {
            let detail = match restore(&snapshot, ctx) {
                Ok(()) => "Your previous settings were restored.".to_owned(),
                Err(restore_error) => format!(
                    "Restoring the snapshot failed too: {restore_error}. The snapshot is at {}.",
                    snapshot.display()
                ),
            };
            return Err(format!(
                "Upgrade step {version} to {} failed: {error}. {detail}",
                version + 1
            ));
        }
    }
    drop(lock);
    Ok(Outcome {
        from,
        to: target,
        snapshot: Some(snapshot),
    })
}

/// Runs the upgrade on a copy of the snapshot set in a temporary folder, so the real folders are
/// never changed. The copy is deleted afterwards. The outcome has no snapshot path.
pub fn dry_run(ctx: &Ctx) -> Result<Outcome, String> {
    dry_run_with(ctx, STEPS, DATA_VERSION)
}

fn dry_run_with(ctx: &Ctx, steps: &[(u32, Step)], target: u32) -> Result<Outcome, String> {
    let found = found(ctx)?;
    if upgrade_needed(found, target)?.is_none() {
        return Ok(unchanged(found));
    }
    let scratch = std::env::temp_dir().join(format!(
        "opendraw-migrate-dry-run-{}",
        Uuid::new_v4().simple()
    ));
    let copy = Ctx {
        config: scratch.join("config"),
        data: scratch.join("data"),
    };
    let result = create_private_dir(&scratch)
        .and_then(|()| copy_snapshot_set(ctx, &scratch))
        .and_then(|()| ensure_current_with(&copy, steps, target))
        .map(|outcome| Outcome {
            snapshot: None,
            ..outcome
        });
    let _ = fs::remove_dir_all(&scratch);
    result
}

/// The snapshots under the data folder, newest first. The names start with the time, so a name sort
/// is a time sort.
pub fn snapshots(data: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(data.join("backups")) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    found
}

/// Puts back the state that a snapshot recorded.
///
/// The config folder is replaced: anything in it that the snapshot does not have is deleted, so a
/// failed upgrade leaves the settings exactly as they were. The data files directly in the data
/// folder are copied back over their current versions. The stamps and recovery folders are merged
/// instead: their files are copied back, but files made after the snapshot are kept, so a stamp saved
/// after the snapshot is never lost. Nothing else in the data folder is deleted.
pub fn restore(snapshot: &Path, ctx: &Ctx) -> Result<(), String> {
    let config_source = snapshot.join("config");
    if !config_source.is_dir() {
        return Err(format!(
            "The snapshot {} has no config folder, so nothing was restored.",
            snapshot.display()
        ));
    }
    create_private_dir(&ctx.config)?;
    for entry in entries(&ctx.config)? {
        remove_path(&entry.path())?;
    }
    copy_tree(&config_source, &ctx.config)?;

    let data_source = snapshot.join("data");
    create_private_dir(&ctx.data)?;
    if data_source.is_dir() {
        for entry in entries(&data_source)? {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = fs::symlink_metadata(&path)
                .map_err(|e| io_err(&path, e))?
                .file_type();
            if kind.is_file() {
                fs::copy(&path, ctx.data.join(&name)).map_err(|e| io_err(&path, e))?;
            } else if kind.is_dir() && SNAPSHOT_FOLDERS.contains(&name.as_str()) {
                copy_tree(&path, &ctx.data.join(&name))?;
            }
        }
    }
    Ok(())
}

/// The forward guard. Every writer of a user file calls this first and stops when it fails.
///
/// The decision is `decide` applied to the version on disk and the failure of this process's
/// startup upgrade. An unreadable schema file is treated as the version this build knows, so it
/// does not block a save; the startup upgrade reports the bad file instead.
pub fn write_allowed() -> Result<(), String> {
    let found = found(&Ctx::current()).unwrap_or(DATA_VERSION);
    decide(
        found,
        DATA_VERSION,
        STARTUP_FAILURE.get().map(String::as_str),
    )
}

/// Upgrades the files before the window or the service starts. A failure is printed and recorded,
/// so the process keeps running but its writers refuse to change the user's files.
pub fn on_startup() {
    if let Err(error) = ensure_current(&Ctx::current()) {
        eprintln!("OpenDraw: {error}");
        let _ = STARTUP_FAILURE.set(error);
    }
}

/// The `opendraw migrate` command, or None when the arguments are for another command. The
/// arguments exclude the program name.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("migrate") {
        return None;
    }
    Some(run_migrate(&args[1..]))
}

fn run_migrate(flags: &[String]) -> Result<(), String> {
    let (mut status, mut dry, mut json) = (false, false, false);
    for flag in flags {
        match flag.as_str() {
            "--status" => status = true,
            "--dry-run" => dry = true,
            "--json" => json = true,
            other => {
                return Err(format!(
                    "Unknown option {other}. Use --status, --dry-run or --json."
                ));
            }
        }
    }
    let ctx = Ctx::current();
    if status {
        return report_status(&ctx, json);
    }
    let result = if dry {
        dry_run(&ctx)
    } else {
        ensure_current(&ctx)
    };
    report_run(result, dry, json)
}

fn report_status(ctx: &Ctx, json: bool) -> Result<(), String> {
    let found = found(ctx)?;
    let state = state(ctx);
    let label = match state {
        State::Current => "current",
        State::Behind { .. } => "behind",
        State::Ahead { .. } => "ahead",
    };
    let snapshots: Vec<String> = snapshots(&ctx.data)
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    if json {
        println!(
            "{}",
            json!({
                "data_version": found,
                "known": DATA_VERSION,
                "state": label,
                "snapshots": snapshots,
            })
        );
        return Ok(());
    }
    println!("Data version: {found} (this build knows {DATA_VERSION})");
    match state {
        State::Current => println!("State: current"),
        State::Behind { from, to } => {
            println!("State: behind (the next start upgrades from {from} to {to})")
        }
        State::Ahead { found, known } => println!(
            "State: ahead (saved by a newer build at data version {found}; this build knows {known})"
        ),
    }
    if snapshots.is_empty() {
        println!("Snapshots: none");
    } else {
        println!("Snapshots (newest first):");
        for snapshot in &snapshots {
            println!("  {snapshot}");
        }
    }
    Ok(())
}

fn report_run(result: Result<Outcome, String>, dry: bool, json: bool) -> Result<(), String> {
    if json {
        let value = match &result {
            Ok(outcome) => {
                json!({"ok": true, "from": outcome.from, "to": outcome.to, "error": null})
            }
            Err(error) => json!({"ok": false, "from": null, "to": null, "error": error}),
        };
        println!("{value}");
    }
    let outcome = result?;
    if json {
        return Ok(());
    }
    if outcome.from == outcome.to {
        println!("Settings are already at data version {}.", outcome.to);
    } else if dry {
        println!(
            "Dry run: the upgrade from data version {} to {} works on a copy. Nothing was changed.",
            outcome.from, outcome.to
        );
    } else {
        let snapshot = outcome
            .snapshot
            .as_ref()
            .map_or("none".to_owned(), |path| path.display().to_string());
        println!(
            "Upgraded settings from data version {} to {}. Snapshot: {snapshot}",
            outcome.from, outcome.to
        );
    }
    Ok(())
}

/// The guard's decision. A newer version wins over a failed upgrade, because the newer build owns
/// the files. A failure stops writes for the rest of this process. Otherwise writes are allowed.
fn decide(found: u32, known: u32, failure: Option<&str>) -> Result<(), String> {
    if found > known {
        return Err(ahead_message(found, known));
    }
    if let Some(error) = failure {
        return Err(format!(
            "Settings could not be upgraded: {error}. Your previous settings are unchanged; run `opendraw migrate --status`."
        ));
    }
    Ok(())
}

fn ahead_message(found: u32, known: u32) -> String {
    format!(
        "These settings were saved by a newer OpenDraw (data version {found}; this build knows {known}). Update OpenDraw, or run `opendraw rollback`, to change them."
    )
}

/// Reads the data version. A missing file means version 1.
fn found(ctx: &Ctx) -> Result<u32, String> {
    let path = ctx.config.join(SCHEMA_FILE);
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Schema>(&bytes)
            .map(|schema| schema.data_version)
            .map_err(|e| format!("{} is not a valid schema file: {e}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(1),
        Err(error) => Err(io_err(&path, error)),
    }
}

/// Compares a found version with the target.
fn classify(found: u32, target: u32) -> State {
    match found.cmp(&target) {
        Ordering::Less => State::Behind {
            from: found,
            to: target,
        },
        Ordering::Equal => State::Current,
        Ordering::Greater => State::Ahead {
            found,
            known: target,
        },
    }
}

/// The version an upgrade starts from, or None when nothing needs doing. A newer version is an
/// error, so the caller stops.
fn upgrade_needed(found: u32, target: u32) -> Result<Option<u32>, String> {
    match classify(found, target) {
        State::Current => Ok(None),
        State::Behind { from, .. } => Ok(Some(from)),
        State::Ahead { found, known } => Err(ahead_message(found, known)),
    }
}

fn unchanged(version: u32) -> Outcome {
    Outcome {
        from: version,
        to: version,
        snapshot: None,
    }
}

fn write_schema(ctx: &Ctx, version: u32) -> Result<(), String> {
    let schema = Schema {
        data_version: version,
        written_by: crate::version::VERSION.to_owned(),
    };
    let bytes = serde_json::to_vec_pretty(&schema).map_err(|e| e.to_string())?;
    atomic_write(&ctx.config.join(SCHEMA_FILE), &bytes)
}

/// Takes a snapshot named after the time and the versions, then deletes all but the newest few.
/// The folder is private to the person on Unix.
fn make_snapshot(ctx: &Ctx, from: u32, to: u32) -> Result<PathBuf, String> {
    let backups = ctx.data.join("backups");
    create_private_dir(&backups)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base = format!("{stamp}-d{from}-to-d{to}");
    let mut name = base.clone();
    let mut number = 2;
    while backups.join(&name).exists() {
        name = format!("{base}-{number}");
        number += 1;
    }
    let root = backups.join(name);
    create_private_dir(&root)?;
    if let Err(error) = copy_snapshot_set(ctx, &root) {
        let _ = fs::remove_dir_all(&root);
        return Err(error);
    }
    for old in snapshots(&ctx.data).into_iter().skip(KEPT_SNAPSHOTS) {
        // A snapshot that cannot be deleted is kept, and the next upgrade tries again.
        let _ = fs::remove_dir_all(old);
    }
    Ok(root)
}

/// Copies the config folder in full and the data files that a snapshot keeps, into `root`. Symbolic
/// links are never followed.
fn copy_snapshot_set(ctx: &Ctx, root: &Path) -> Result<(), String> {
    if ctx.config.is_dir() {
        copy_tree(&ctx.config, &root.join("config"))?;
    } else {
        create_private_dir(&root.join("config"))?;
    }
    let data = root.join("data");
    create_private_dir(&data)?;
    if !ctx.data.is_dir() {
        return Ok(());
    }
    for entry in entries(&ctx.data)? {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = fs::symlink_metadata(&path).map_err(|e| io_err(&path, e))?;
        if meta.is_file() {
            // The lock is never part of a snapshot, and neither is any file this large.
            if name == LOCK_FILE || meta.len() >= SNAPSHOT_FILE_LIMIT {
                continue;
            }
            fs::copy(&path, data.join(&name)).map_err(|e| io_err(&path, e))?;
        } else if meta.is_dir() && SNAPSHOT_FOLDERS.contains(&name.as_str()) {
            copy_tree(&path, &data.join(&name))?;
        }
    }
    Ok(())
}

/// Copies a folder tree, preserving file permissions. Symbolic links are skipped, because a link
/// could point at someone else's files. Files already in `to` are overwritten and extra files stay.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    create_private_dir(to)?;
    for entry in entries(from)? {
        let path = entry.path();
        let target = to.join(entry.file_name());
        let kind = fs::symlink_metadata(&path)
            .map_err(|e| io_err(&path, e))?
            .file_type();
        if kind.is_dir() {
            copy_tree(&path, &target)?;
        } else if kind.is_file() {
            fs::copy(&path, &target).map_err(|e| io_err(&path, e))?;
        }
    }
    Ok(())
}

fn remove_path(path: &Path) -> Result<(), String> {
    let kind = fs::symlink_metadata(path)
        .map_err(|e| io_err(path, e))?
        .file_type();
    let removed = if kind.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    removed.map_err(|e| io_err(path, e))
}

/// Creates a folder and any missing parents, private to the person on Unix.
fn create_private_dir(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|e| io_err(path, e))
}

fn entries(dir: &Path) -> Result<Vec<DirEntry>, String> {
    fs::read_dir(dir)
        .map_err(|e| io_err(dir, e))?
        .map(|entry| entry.map_err(|e| io_err(dir, e)))
        .collect()
}

fn io_err(path: &Path, error: std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    /// A temporary config and data folder, removed when the test ends.
    struct Scratch {
        root: PathBuf,
        ctx: Ctx,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "opendraw-migrate-{name}-{}",
                Uuid::new_v4().simple()
            ));
            let ctx = Ctx {
                config: root.join("config"),
                data: root.join("data"),
            };
            Self { root, ctx }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = entries(dir)
            .unwrap()
            .iter()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Renames `old_key` to `new_key` in settings.json. A file that is already converted is left alone.
    fn rename_key(ctx: &Ctx) -> Result<(), String> {
        let path = ctx.config.join("settings.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(());
        };
        let mut value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if let Some(object) = value.as_object_mut()
            && let Some(old) = object.remove("old_key")
        {
            object.insert("new_key".into(), old);
        }
        let bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
        atomic_write(&path, &bytes)
    }

    static COUNTED_RUNS: AtomicUsize = AtomicUsize::new(0);

    fn counted_rename(ctx: &Ctx) -> Result<(), String> {
        COUNTED_RUNS.fetch_add(1, AtomicOrdering::SeqCst);
        rename_key(ctx)
    }

    static SLOW_RUNS: AtomicUsize = AtomicUsize::new(0);

    fn slow_rename(ctx: &Ctx) -> Result<(), String> {
        SLOW_RUNS.fetch_add(1, AtomicOrdering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(150));
        rename_key(ctx)
    }

    /// Changes files in both folders, then fails, so the restore has to undo all of it.
    fn breaking(ctx: &Ctx) -> Result<(), String> {
        fs::write(ctx.config.join("settings.json"), b"{\"changed\":true}")
            .map_err(|e| e.to_string())?;
        fs::write(ctx.config.join("extra.json"), b"extra").map_err(|e| e.to_string())?;
        fs::write(ctx.data.join("recent.json"), b"changed").map_err(|e| e.to_string())?;
        Err("disk on fire".to_owned())
    }

    #[test]
    fn without_a_schema_file_the_version_is_one_and_nothing_is_written() {
        let s = Scratch::new("fresh");
        assert_eq!(found(&s.ctx).unwrap(), 1);
        assert_eq!(state(&s.ctx), State::Current);
        assert_eq!(
            ensure_current_with(&s.ctx, &[], 1).unwrap(),
            Outcome {
                from: 1,
                to: 1,
                snapshot: None
            }
        );
        assert!(!s.ctx.config.exists());
        assert!(!s.ctx.data.exists());
    }

    #[test]
    fn an_upgrade_snapshots_the_settings_and_runs_the_step() {
        let s = Scratch::new("upgrade");
        let c = &s.ctx;
        write(
            &c.config.join("settings.json"),
            r#"{"old_key":3,"model":"m"}"#,
        );
        write(&c.data.join("recent.json"), "{}");
        write(&c.data.join("stamps/a.json"), "stamp");
        write(&c.data.join("recovery/r.json"), "recovery");
        write(&c.data.join("jobs/job.json"), "job");
        write(&c.data.join("thumbnails/t.png"), "thumb");
        fs::write(
            c.data.join("big.bin"),
            vec![0u8; SNAPSHOT_FILE_LIMIT as usize],
        )
        .unwrap();

        let steps: &[(u32, Step)] = &[(1, rename_key)];
        let out = ensure_current_with(c, steps, 2).unwrap();
        assert_eq!((out.from, out.to), (1, 2));
        let snap = out.snapshot.clone().unwrap();
        let name = snap.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with("-d1-to-d2"), "{name}");

        let settings: serde_json::Value =
            serde_json::from_str(&read(&c.config.join("settings.json"))).unwrap();
        assert_eq!(settings["new_key"], 3);
        assert!(settings.get("old_key").is_none());
        let schema: serde_json::Value =
            serde_json::from_str(&read(&c.config.join(SCHEMA_FILE))).unwrap();
        assert_eq!(schema["data_version"], 2);
        assert_eq!(schema["written_by"], crate::version::VERSION);

        assert_eq!(
            read(&snap.join("config/settings.json")),
            r#"{"old_key":3,"model":"m"}"#
        );
        assert_eq!(read(&snap.join("data/recent.json")), "{}");
        assert_eq!(read(&snap.join("data/stamps/a.json")), "stamp");
        assert_eq!(read(&snap.join("data/recovery/r.json")), "recovery");
        assert!(!snap.join("data/jobs").exists());
        assert!(!snap.join("data/thumbnails").exists());
        assert!(!snap.join("data/big.bin").exists());
        assert!(!snap.join("data").join(LOCK_FILE).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&snap).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn a_second_run_does_nothing() {
        let s = Scratch::new("idempotent");
        let c = &s.ctx;
        write(&c.config.join("settings.json"), r#"{"old_key":1}"#);
        let steps: &[(u32, Step)] = &[(1, counted_rename)];
        let first = ensure_current_with(c, steps, 2).unwrap();
        assert_eq!((first.from, first.to), (1, 2));
        let second = ensure_current_with(c, steps, 2).unwrap();
        assert_eq!(
            second,
            Outcome {
                from: 2,
                to: 2,
                snapshot: None
            }
        );
        assert_eq!(COUNTED_RUNS.load(AtomicOrdering::SeqCst), 1);
        assert_eq!(snapshots(&c.data).len(), 1);
    }

    #[test]
    fn a_failing_step_restores_the_snapshot_exactly() {
        let s = Scratch::new("failing");
        let c = &s.ctx;
        let original = r#"{"old_key":3}"#;
        write(&c.config.join("settings.json"), original);
        write(&c.data.join("recent.json"), r#"{"files":[]}"#);

        let steps: &[(u32, Step)] = &[(1, breaking)];
        let error = ensure_current_with(c, steps, 2).unwrap_err();
        assert!(error.contains("disk on fire"), "{error}");
        assert!(error.contains("1 to 2"), "{error}");

        assert_eq!(read(&c.config.join("settings.json")), original);
        assert_eq!(names(&c.config), vec!["settings.json".to_owned()]);
        assert_eq!(read(&c.data.join("recent.json")), r#"{"files":[]}"#);
        assert!(!c.config.join(SCHEMA_FILE).exists());
    }

    #[test]
    fn a_newer_version_is_refused_and_nothing_is_written() {
        let s = Scratch::new("ahead");
        let c = &s.ctx;
        let schema = r#"{"data_version":5,"written_by":"9.9.9"}"#;
        write(&c.config.join(SCHEMA_FILE), schema);
        let steps: &[(u32, Step)] = &[(1, rename_key)];
        let error = ensure_current_with(c, steps, 1).unwrap_err();
        assert!(error.contains("newer OpenDraw"), "{error}");
        assert_eq!(read(&c.config.join(SCHEMA_FILE)), schema);
        assert!(!c.data.exists());
    }

    #[test]
    fn only_the_newest_three_snapshots_are_kept() {
        let s = Scratch::new("prune");
        let c = &s.ctx;
        write(&c.config.join("settings.json"), "{}");
        for _ in 0..5 {
            make_snapshot(c, 1, 2).unwrap();
        }
        assert_eq!(snapshots(&c.data).len(), 3);
    }

    #[test]
    fn restore_replaces_config_and_merges_stamps_and_recovery() {
        let s = Scratch::new("restore");
        let c = &s.ctx;
        write(&c.config.join("settings.json"), "old-settings");
        write(&c.data.join("stamps/a.json"), "old");
        write(&c.data.join("recovery/r.json"), "old-r");
        let snap = make_snapshot(c, 1, 2).unwrap();

        write(&c.config.join("settings.json"), "new-settings");
        write(&c.config.join("extra.json"), "extra");
        write(&c.data.join("stamps/a.json"), "new");
        write(&c.data.join("stamps/b.json"), "after");
        write(&c.data.join("recovery/later.json"), "later");
        write(&c.data.join("recent.json"), "made later");

        restore(&snap, c).unwrap();
        assert_eq!(read(&c.config.join("settings.json")), "old-settings");
        assert!(!c.config.join("extra.json").exists());
        assert_eq!(read(&c.data.join("stamps/a.json")), "old");
        assert_eq!(read(&c.data.join("stamps/b.json")), "after");
        assert_eq!(read(&c.data.join("recovery/r.json")), "old-r");
        assert_eq!(read(&c.data.join("recovery/later.json")), "later");
        assert_eq!(read(&c.data.join("recent.json")), "made later");
    }

    #[test]
    fn two_threads_run_the_step_once() {
        let s = Scratch::new("threads");
        let c = s.ctx.clone();
        write(&c.config.join("settings.json"), r#"{"old_key":1}"#);
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let c = c.clone();
                std::thread::spawn(move || {
                    let steps: &[(u32, Step)] = &[(1, slow_rename)];
                    ensure_current_with(&c, steps, 2)
                })
            })
            .collect();
        let outcomes: Vec<Outcome> = handles
            .into_iter()
            .map(|h| h.join().unwrap().unwrap())
            .collect();
        assert_eq!(SLOW_RUNS.load(AtomicOrdering::SeqCst), 1);
        assert_eq!(outcomes.iter().filter(|o| o.snapshot.is_some()).count(), 1);
        assert!(outcomes.iter().all(|o| o.to == 2));
    }

    #[test]
    fn a_dry_run_changes_only_a_copy() {
        let s = Scratch::new("dry");
        let c = &s.ctx;
        let original = r#"{"old_key":7}"#;
        write(&c.config.join("settings.json"), original);
        let steps: &[(u32, Step)] = &[(1, rename_key)];
        let out = dry_run_with(c, steps, 2).unwrap();
        assert_eq!((out.from, out.to), (1, 2));
        assert!(out.snapshot.is_none());
        assert_eq!(read(&c.config.join("settings.json")), original);
        assert!(!c.config.join(SCHEMA_FILE).exists());
        assert!(!c.data.join("backups").exists());
    }

    #[test]
    fn the_guard_decides_from_the_versions_and_the_failure() {
        assert!(decide(1, 1, None).is_ok());
        assert!(decide(1, 2, None).is_ok());
        assert_eq!(
            decide(2, 1, None).unwrap_err(),
            "These settings were saved by a newer OpenDraw (data version 2; this build knows 1). Update OpenDraw, or run `opendraw rollback`, to change them."
        );
        assert_eq!(
            decide(1, 1, Some("disk on fire")).unwrap_err(),
            "Settings could not be upgraded: disk on fire. Your previous settings are unchanged; run `opendraw migrate --status`."
        );
        // A newer build owns the files, so its message wins over a failure recorded here.
        assert!(
            decide(3, 1, Some("x"))
                .unwrap_err()
                .starts_with("These settings")
        );
        assert_eq!(classify(1, 2), State::Behind { from: 1, to: 2 });
        assert_eq!(classify(2, 2), State::Current);
        assert_eq!(classify(3, 2), State::Ahead { found: 3, known: 2 });
    }

    #[test]
    fn only_the_migrate_command_is_dispatched_here() {
        assert!(run_cli(&["--serve".to_owned()]).is_none());
        assert!(run_cli(&[]).is_none());
    }
}
