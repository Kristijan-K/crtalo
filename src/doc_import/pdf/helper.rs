//! Sandboxed execution of optional local helpers (raster rendering, OCR).
//!
//! What this provides: a trusted absolute program path (fixed directories only, never a `PATH`
//! search), a cleared environment with a fixed `PATH`, a private `0700` working directory that is
//! removed afterwards, no stdin, bounded stdout and stderr, and a hard timeout that kills the
//! child. What it does not provide: a kernel sandbox. No seccomp, namespaces or network filter is
//! applied, so a helper can still read files it can reach. Helper output is untrusted data.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wait_timeout::ChildExt;

use super::error::{Fault, Res};

/// The only directories searched for helper programs.
pub const TRUSTED_DIRS: &[&str] = &["/usr/bin", "/usr/local/bin", "/bin", "/opt/homebrew/bin"];

const STDERR_CAP: usize = 4096;

/// Finds `name` in the trusted directories. Returns the first regular file found.
pub fn locate(name: &str) -> Option<PathBuf> {
    if name.contains('/') || name.is_empty() {
        return None;
    }
    TRUSTED_DIRS
        .iter()
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

/// Accepts an explicitly configured helper only if it is an absolute regular file.
pub fn validate_program(p: &Path) -> Res<PathBuf> {
    if !p.is_absolute() {
        return Err(Fault::Tool("helper path must be absolute"));
    }
    let canon = fs::canonicalize(p).map_err(|_| Fault::Tool("helper not found"))?;
    if !canon.is_file() {
        return Err(Fault::Tool("helper is not a regular file"));
    }
    Ok(canon)
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A private, owner-only working directory removed when dropped.
pub struct PrivateDir {
    path: PathBuf,
}

impl PrivateDir {
    pub fn create(base: &Path) -> Res<Self> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("pdf-helper-{}-{nanos}-{n}", std::process::id()));
        fs::create_dir(&path).map_err(|_| Fault::Tool("private directory"))?;
        restrict(&path, 0o700)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `data` under a simple file name (letters, digits, `.`, `_`, `-`).
    pub fn write(&self, name: &str, data: &[u8]) -> Res<PathBuf> {
        let simple = !name.is_empty()
            && name.len() <= 64
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !simple {
            return Err(Fault::Tool("unsafe file name"));
        }
        let p = self.path.join(name);
        fs::write(&p, data).map_err(|_| Fault::Tool("write private file"))?;
        restrict(&p, 0o600)?;
        Ok(p)
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(unix)]
fn restrict(p: &Path, mode: u32) -> Res<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).map_err(|_| Fault::Tool("permissions"))
}

#[cfg(not(unix))]
fn restrict(_p: &Path, _mode: u32) -> Res<()> {
    Ok(())
}

/// Captured output of one helper run. Both streams are capped.
#[derive(Debug, Default)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `program` with fixed arguments inside `cwd`.
///
/// `env` is the only environment besides a fixed `PATH` and `LANG=C`. Exit status must be success.
pub fn run(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    env: &[(&str, String)],
    timeout: Duration,
    max_stdout: usize,
) -> Res<Output> {
    let program = validate_program(program)?;
    let mut cmd = Command::new(&program);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|_| Fault::Tool("helper did not start"))?;
    let mut out_pipe = child.stdout.take().ok_or(Fault::Tool("helper pipes"))?;
    let mut err_pipe = child.stderr.take().ok_or(Fault::Tool("helper pipes"))?;
    let out_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut out_pipe).take(max_stdout as u64 + 1).read_to_end(&mut buf);
        buf
    });
    let err_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut err_pipe).take(STDERR_CAP as u64).read_to_end(&mut buf);
        buf
    });
    let status = match child.wait_timeout(timeout) {
        Ok(Some(s)) => s,
        Ok(None) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_reader.join();
            let _ = err_reader.join();
            return Err(Fault::Tool("helper timed out"));
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Fault::Tool("helper wait failed"));
        }
    };
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    if stdout.len() > max_stdout {
        return Err(Fault::Budget("helper output size"));
    }
    if !status.success() {
        return Err(Fault::Tool("helper exited with an error"));
    }
    Ok(Output { stdout, stderr })
}
