//! Sandbox self-check, run under the exact confinement a Poppler child gets.
//!
//! The helper runs this canary before it reports rendering available or starts a backend
//! process. The canary must see every action outside its grants denied (filesystem reads, writes,
//! removals, directory listings, sockets and execs) while a write inside its scratch directory
//! still succeeds. A kernel without Landlock/seccomp, or a broken policy, makes the canary fail
//! and the helper reports `Fault::Unavailable` instead of running the backend unconfined.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(target_os = "linux")]
use super::super::child::{self, End, Spec};
#[cfg(target_os = "linux")]
use super::CANARY_DIR_ENV;
#[cfg(target_os = "linux")]
use std::io;

/// Hidden argument that makes the crtalo binary run `canary_main` (production entry).
pub(crate) const CANARY_ARG: &str = "--render-sandbox-canary";
/// Test builds re-enter the test binary through this environment variable instead of the hidden
/// argument, because the Rust test harness owns the command line.
#[cfg(test)]
pub(crate) const CANARY_TEST_ENV: &str = "CRTALO_SANDBOX_CANARY_TEST";
/// First token of the canary's verdict line on stdout.
const VERDICT_PREFIX: &str = "CRTALO-SANDBOX-CANARY ";
const FORBIDDEN_CONTENT: &[u8] = b"crtalo-sandbox-canary-forbidden";

/// How the helper starts the canary process.
#[derive(Debug, Clone)]
pub(crate) struct Invocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(OsString, OsString)>,
}

/// Paths the canary tries to touch outside its scratch directory. The helper creates the
/// forbidden file so a denial is always distinguishable from a missing path.
#[cfg(target_os = "linux")]
fn canary_paths(scratch: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let name = scratch
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "scratch".to_owned());
    let parent = scratch.parent().unwrap_or_else(|| Path::new("/"));
    (
        parent.join(format!("{name}.canary-forbidden")),
        parent.join(format!("{name}.canary-escape")),
        parent.join(format!("{name}.canary-mkdir")),
    )
}

#[cfg(target_os = "linux")]
fn denied(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::EACCES) | Some(libc::EPERM))
}

/// Entry point for the canary process. Prints one verdict line and returns the exit code.
#[cfg(target_os = "linux")]
pub(crate) fn canary_main() -> i32 {
    let failures = match check() {
        Ok(()) => {
            let ok = write_verdict("OK");
            return if ok { 0 } else { 1 };
        }
        Err(failures) => failures,
    };
    let _ = write_verdict(&format!("FAIL {}", failures.join("; ")));
    1
}

/// Entry point on platforms without confinement: the canary always fails, so nothing reports
/// the sandbox available.
#[cfg(not(target_os = "linux"))]
pub(crate) fn canary_main() -> i32 {
    let _ = write_verdict("FAIL Poppler confinement is only implemented on Linux");
    1
}

fn write_verdict(verdict: &str) -> bool {
    use std::io::Write;
    let line = format!("{VERDICT_PREFIX}{verdict}\n");
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(line.as_bytes())
        .and_then(|()| stdout.flush())
        .is_ok()
}

#[cfg(target_os = "linux")]
fn check() -> Result<(), Vec<String>> {
    let mut failures = Vec::new();
    let Some(scratch) = std::env::var_os(CANARY_DIR_ENV)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    else {
        return Err(vec![format!(
            "{CANARY_DIR_ENV} is missing or not an absolute path"
        )]);
    };

    // SAFETY: PR_GET_NO_NEW_PRIVS takes no pointer arguments.
    let no_new_privs = unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) };
    if no_new_privs != 1 {
        failures.push(format!(
            "no_new_privs is not set (prctl returned {no_new_privs})"
        ));
    }

    // The scratch directory is the one place the child may write.
    let allowed = scratch.join(format!("canary-allowed-{}", std::process::id()));
    match std::fs::write(&allowed, b"ok") {
        Ok(()) => match std::fs::read(&allowed) {
            Ok(bytes) if bytes == b"ok" => {}
            Ok(_) => failures.push("scratch write read back different bytes".to_owned()),
            Err(e) => failures.push(format!("cannot read back scratch write: {e}")),
        },
        Err(e) => failures.push(format!("allowed write inside scratch failed: {e}")),
    }
    let _ = std::fs::remove_file(&allowed);

    let (forbidden, escape_file, escape_dir) = canary_paths(&scratch);

    match std::fs::read(&forbidden) {
        Ok(_) => failures.push("reading a file outside the sandbox grants was allowed".to_owned()),
        Err(e) if denied(&e) => {}
        Err(e) => failures.push(format!("forbidden read failed with unexpected error: {e}")),
    }
    match std::fs::remove_file(&forbidden) {
        Ok(()) => {
            failures.push("removing a file outside the sandbox grants was allowed".to_owned())
        }
        Err(e) if denied(&e) => {}
        Err(e) => failures.push(format!(
            "forbidden unlink failed with unexpected error: {e}"
        )),
    }
    match std::fs::write(&escape_file, b"escaped") {
        Ok(()) => {
            let _ = std::fs::remove_file(&escape_file);
            failures.push("writing outside the sandbox grants was allowed".to_owned());
        }
        Err(e) if denied(&e) => {}
        Err(e) => failures.push(format!("forbidden write failed with unexpected error: {e}")),
    }
    match std::fs::create_dir(&escape_dir) {
        Ok(()) => {
            let _ = std::fs::remove_dir(&escape_dir);
            failures.push("creating a directory outside the sandbox grants was allowed".to_owned());
        }
        Err(e) if denied(&e) => {}
        Err(e) => failures.push(format!("forbidden mkdir failed with unexpected error: {e}")),
    }
    if let Some(parent) = scratch.parent() {
        match std::fs::read_dir(parent) {
            Ok(mut entries) => {
                let _ = entries.next();
                failures
                    .push("listing a directory outside the sandbox grants was allowed".to_owned());
            }
            Err(e) if denied(&e) => {}
            Err(e) => failures.push(format!(
                "forbidden directory listing failed with unexpected error: {e}"
            )),
        }
    }

    check_sockets(&mut failures);
    if let Err(reason) = check_exec_denied() {
        failures.push(reason);
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures)
    }
}

#[cfg(target_os = "linux")]
fn check_sockets(failures: &mut Vec<String>) {
    // SAFETY: socket has no memory preconditions; fds returned are closed below.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd >= 0 {
        // SAFETY: fd is a live descriptor returned by socket.
        unsafe { libc::close(fd) };
        failures.push("creating a socket was allowed".to_owned());
    } else {
        let errno = io::Error::last_os_error().raw_os_error();
        if errno != Some(libc::EPERM) {
            failures.push(format!(
                "socket failed with errno {errno:?}, expected EPERM from seccomp"
            ));
        }
    }

    let mut pair = [-1i32; 2];
    // SAFETY: pair points to two writable integers.
    let made = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
            pair.as_mut_ptr(),
        )
    };
    if made == 0 {
        // SAFETY: pair holds two live descriptors returned by socketpair.
        unsafe {
            libc::close(pair[0]);
            libc::close(pair[1]);
        }
        failures.push("creating a socketpair was allowed".to_owned());
    } else {
        let errno = io::Error::last_os_error().raw_os_error();
        if errno != Some(libc::EPERM) {
            failures.push(format!(
                "socketpair failed with errno {errno:?}, expected EPERM from seccomp"
            ));
        }
    }
}

/// Forks a child that tries to execute `/bin/sh`, which is not granted by the canary policy.
/// The child reports the errno it got on a pipe; an EOF means exec succeeded.
#[cfg(target_os = "linux")]
fn check_exec_denied() -> Result<(), String> {
    if !Path::new("/bin/sh").is_file() {
        return Err("cannot test exec denial: /bin/sh is missing".to_owned());
    }
    let mut pipe = [-1i32; 2];
    // SAFETY: pipe points to two writable integers.
    if unsafe { libc::pipe(pipe.as_mut_ptr()) } != 0 {
        return Err(format!(
            "cannot create pipe for exec check: {}",
            io::Error::last_os_error()
        ));
    }
    // SAFETY: fork duplicates this process; the child below uses raw syscalls only.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        let error = io::Error::last_os_error();
        // SAFETY: both descriptors are open in the parent.
        unsafe {
            libc::close(pipe[0]);
            libc::close(pipe[1]);
        }
        return Err(format!("cannot fork for exec check: {error}"));
    }
    if pid == 0 {
        // SAFETY: raw libc calls only between fork and _exit; no allocation or locks.
        unsafe {
            libc::close(pipe[0]);
            let path = b"/bin/sh\0";
            let argv = [path.as_ptr() as *const libc::c_char, std::ptr::null()];
            let envp = [std::ptr::null::<libc::c_char>()];
            libc::execve(
                path.as_ptr() as *const libc::c_char,
                argv.as_ptr(),
                envp.as_ptr(),
            );
            let errno = *libc::__errno_location();
            let bytes = errno.to_ne_bytes();
            let _ = libc::write(pipe[1], bytes.as_ptr().cast(), bytes.len());
            libc::close(pipe[1]);
            libc::_exit(0);
        }
    }

    // SAFETY: parent uses the read end and reaps the child; all pointers are valid.
    unsafe {
        libc::close(pipe[1]);
        let mut buffer = [0u8; 4];
        let mut filled = 0usize;
        while filled < buffer.len() {
            let n = libc::read(
                pipe[0],
                buffer[filled..].as_mut_ptr().cast(),
                buffer.len() - filled,
            );
            if n < 0 {
                if *libc::__errno_location() == libc::EINTR {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }
            filled += n as usize;
        }
        libc::close(pipe[0]);
        let mut status = 0i32;
        while libc::waitpid(pid, &mut status, 0) < 0 {
            if *libc::__errno_location() != libc::EINTR {
                break;
            }
        }
        if filled == buffer.len() {
            let errno = i32::from_ne_bytes(buffer);
            if errno == libc::EACCES || errno == libc::EPERM {
                Ok(())
            } else {
                Err(format!(
                    "exec of /bin/sh failed with unexpected errno {errno}"
                ))
            }
        } else {
            Err("exec of /bin/sh was not denied by the sandbox".to_owned())
        }
    }
}

/// Runs the canary under the canary policy for `scratch` and requires every forbidden action to
/// be denied. The helper must call this before reporting the sandbox available.
#[cfg(target_os = "linux")]
pub(crate) fn run(
    invocation: &Invocation,
    scratch: &Path,
    deadline: Duration,
) -> Result<(), String> {
    let policy = super::canary_policy(&invocation.program, scratch);
    let confinement = super::prepare(&policy)?;

    let (forbidden, escape_file, escape_dir) = canary_paths(scratch);
    let _ = std::fs::remove_file(&escape_file);
    let _ = std::fs::remove_dir_all(&escape_dir);
    std::fs::write(&forbidden, FORBIDDEN_CONTENT)
        .map_err(|e| format!("cannot create canary forbidden file: {e}"))?;

    let mut envs = super::confined_env(scratch);
    envs.push((
        OsString::from(CANARY_DIR_ENV),
        scratch.as_os_str().to_owned(),
    ));
    envs.extend(invocation.envs.iter().cloned());
    let spec = Spec {
        program: invocation.program.clone(),
        args: invocation.args.clone(),
        envs,
        env_clear: true,
        confinement: Some(confinement),
        stdin: Vec::new(),
        deadline,
        grace: Duration::from_secs(2),
        max_stdout: 32 * 1024,
        max_stderr: 4096,
    };
    let result = match child::run(spec, None) {
        Ok(output) => match output.end {
            End::Deadline => Err("sandbox self-check timed out".to_owned()),
            End::Cancelled => Err("sandbox self-check was cancelled".to_owned()),
            End::OutputTooLarge => Err("sandbox self-check printed too much".to_owned()),
            End::Exited(exit) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let verdict = stdout.lines().rev().find_map(|line| {
                    line.find(VERDICT_PREFIX)
                        .map(|at| &line[at + VERDICT_PREFIX.len()..])
                });
                match verdict {
                    Some("OK") if exit.success() => Ok(()),
                    Some("OK") => Err(format!(
                        "sandbox self-check printed OK but exited with {exit:?}"
                    )),
                    Some(other) => Err(other
                        .strip_prefix("FAIL ")
                        .unwrap_or(other)
                        .trim()
                        .to_owned()),
                    None => {
                        let stderr = String::from_utf8_lossy(&output.stderr);
                        Err(format!(
                            "sandbox self-check printed no verdict ({exit:?}): {}",
                            stderr.trim()
                        ))
                    }
                }
            }
        },
        Err(e) => Err(format!("cannot start sandbox self-check: {e}")),
    };

    let forbidden_intact = std::fs::read(&forbidden)
        .map(|bytes| bytes == FORBIDDEN_CONTENT)
        .unwrap_or(false);
    let escaped = escape_file.exists() || escape_dir.exists();
    let _ = std::fs::remove_file(&forbidden);
    let _ = std::fs::remove_file(&escape_file);
    let _ = std::fs::remove_dir_all(&escape_dir);

    match result {
        Ok(()) if escaped => Err("sandbox self-check left files outside scratch".to_owned()),
        Ok(()) if !forbidden_intact => {
            Err("sandbox self-check modified its forbidden file".to_owned())
        }
        other => other,
    }
}

/// No confinement off Linux, so the canary cannot pass and the helper fails closed.
#[cfg(not(target_os = "linux"))]
pub(crate) fn run(
    _invocation: &Invocation,
    _scratch: &Path,
    _deadline: Duration,
) -> Result<(), String> {
    Err("Poppler confinement is only implemented on Linux".to_owned())
}
