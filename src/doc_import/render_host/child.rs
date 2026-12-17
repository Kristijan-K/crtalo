//! Runs one external program with a deadline, bounded captured output and a killable process group.
//!
//! Unix: the child leads its own process group, so a deadline, cancellation or output overflow
//! signals the whole group (the helper and anything it started). SIGTERM, then SIGKILL after the
//! grace period. Elsewhere only the direct child can be killed; the render host reports that as
//! a platform limit before it ever spawns anything (see `render_host::Platform`).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(5);

pub(crate) struct Spec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(OsString, OsString)>,
    /// Start from an empty environment, then apply only `envs`.
    pub env_clear: bool,
    /// Landlock/seccomp/rlimit policy prepared in the parent and installed between fork and
    /// exec. `None` only for processes that never touch untrusted input.
    pub confinement: Option<super::sandbox::Confinement>,
    /// Written to stdin, then stdin is closed. Written from a thread so a child that never reads
    /// cannot block the caller.
    pub stdin: Vec<u8>,
    pub deadline: Duration,
    pub grace: Duration,
    /// Stdout beyond this many bytes stops the child and reports `End::OutputTooLarge`.
    pub max_stdout: usize,
    /// Stderr beyond this is truncated (its head is kept); it never fails the run.
    pub max_stderr: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

impl Exit {
    pub(crate) fn success(self) -> bool {
        self.code == Some(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Exited(Exit),
    Deadline,
    Cancelled,
    OutputTooLarge,
}

#[derive(Debug)]
pub(crate) struct Output {
    pub end: End,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs the program. `Err` only when the process could not be started (for example `NotFound`).
pub(crate) fn run(spec: Spec, cancel: Option<&AtomicBool>) -> std::io::Result<Output> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if spec.env_clear {
        cmd.env_clear();
    }
    for (key, value) in &spec.envs {
        cmd.env(key, value);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        if let Some(confinement) = spec.confinement {
            // SAFETY: `install` only makes raw syscalls and touches plain data prepared in the
            // parent; it does not allocate, format or take locks between fork and exec.
            unsafe {
                cmd.pre_exec(move || confinement.install());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = spec.confinement;
    let mut child = cmd.spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        let input = spec.stdin;
        thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let over = Arc::new(AtomicBool::new(false));
    let ignored = Arc::new(AtomicBool::new(false));
    let (out_tx, out_rx) = mpsc::channel();
    let (err_tx, err_rx) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        let (cap, flag) = (spec.max_stdout, Arc::clone(&over));
        thread::spawn(move || {
            let _ = out_tx.send(read_capped(stdout, cap, &flag));
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let (cap, flag) = (spec.max_stderr, Arc::clone(&ignored));
        thread::spawn(move || {
            let _ = err_tx.send(read_capped(stderr, cap, &flag));
        });
    }

    let started = Instant::now();
    let end = loop {
        if let Some(status) = child.try_wait()? {
            // The leader is gone; sweep anything it left in its group.
            signal_group(child.id(), Signal::Kill);
            // Closing our read end can make the child die of SIGPIPE first; that is an overflow.
            break if over.load(Ordering::Acquire) {
                End::OutputTooLarge
            } else {
                End::Exited(exit_of(status))
            };
        }
        if over.load(Ordering::Acquire) {
            terminate(&mut child, spec.grace);
            break End::OutputTooLarge;
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            terminate(&mut child, spec.grace);
            break End::Cancelled;
        }
        if started.elapsed() >= spec.deadline {
            terminate(&mut child, spec.grace);
            break End::Deadline;
        }
        thread::sleep(POLL);
    };

    // Readers end at EOF. A grandchild that escaped the group could keep a pipe open, so wait
    // only a bounded time and keep whatever arrived.
    let stdout = out_rx.recv_timeout(spec.grace).unwrap_or_default();
    let stderr = err_rx.recv_timeout(spec.grace).unwrap_or_default();
    Ok(Output {
        end,
        stdout,
        stderr,
    })
}

fn read_capped(mut reader: impl Read, cap: usize, overflowed: &AtomicBool) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = cap.saturating_sub(kept.len());
                if n > room {
                    kept.extend_from_slice(&chunk[..room]);
                    overflowed.store(true, Ordering::Release);
                    break;
                }
                kept.extend_from_slice(&chunk[..n]);
            }
        }
    }
    kept
}

#[cfg(unix)]
fn exit_of(status: std::process::ExitStatus) -> Exit {
    use std::os::unix::process::ExitStatusExt;
    Exit {
        code: status.code(),
        signal: status.signal(),
    }
}

#[cfg(not(unix))]
fn exit_of(status: std::process::ExitStatus) -> Exit {
    Exit {
        code: status.code(),
        signal: None,
    }
}

#[derive(Clone, Copy)]
enum Signal {
    Term,
    Kill,
}

/// Stops the child's whole group: SIGTERM, wait out the grace period, then SIGKILL.
fn terminate(child: &mut Child, grace: Duration) {
    #[cfg(unix)]
    {
        signal_group(child.id(), Signal::Term);
        let asked = Instant::now();
        while asked.elapsed() < grace {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            thread::sleep(POLL);
        }
        signal_group(child.id(), Signal::Kill);
    }
    #[cfg(not(unix))]
    {
        let _ = grace;
        let _ = child.kill();
    }
    let _ = child.wait();
}

#[cfg(unix)]
fn signal_group(pid: u32, signal: Signal) {
    let sig = match signal {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    // A negative pid addresses the process group the child created with `process_group(0)`.
    // The result is ignored: the group may already be empty.
    //
    // SAFETY: `kill` has no memory-safety preconditions; the arguments are plain integers.
    unsafe {
        libc::kill(-(pid as libc::pid_t), sig);
    }
}

#[cfg(not(unix))]
fn signal_group(_pid: u32, _signal: Signal) {}
