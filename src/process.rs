//! Conservative process liveness for recovery, live-window discovery and jobs.
//! An inaccessible or unsupported process is *not* proof it has exited: treating unknown as
//! alive prevents stealing another window's recovery or interrupting a still-running job.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Liveness {
    Running,
    Dead,
    Unknown,
}

impl Liveness {
    fn may_be_running(self) -> bool {
        self != Self::Dead
    }
}

pub(crate) fn running(pid: u32) -> bool {
    pid != 0 && probe(pid).may_be_running()
}

/// The program to run for a child of this one: the renderer, the headless service or the editor.
/// On Linux `current_exe` reads the link `/proc/self/exe`, which reads `(deleted)` once an update
/// has replaced the binary, so a child started then cannot be found. `/proc/self/exe` itself
/// resolves to the build that is running, so it is used there; elsewhere `current_exe` is.
pub(crate) fn this_program() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let running = std::path::PathBuf::from("/proc/self/exe");
        if running.exists() {
            return Ok(running);
        }
    }
    std::env::current_exe()
}

/// Hides the console window for a background child on Windows.
///
/// `crtalo.exe` is a GUI-subsystem program, so any console-subsystem child
/// (opencode, agent CLIs, bun/node, ffmpeg, the renderer) would otherwise flash
/// its own visible console window on every spawn. No-op on other platforms.
pub(crate) fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

#[cfg(test)]
mod program_tests {
    use super::this_program;

    #[test]
    fn a_child_runs_this_build_through_proc_on_linux() {
        let program = this_program().unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(program, std::path::PathBuf::from("/proc/self/exe"));
        // Whatever the path, it must start this program: the same file as the running one.
        assert!(std::fs::metadata(&program).is_ok(), "{program:?}");
    }
}

#[cfg(unix)]
fn unix_result(result: Result<(), i32>) -> Liveness {
    match result {
        Ok(()) | Err(libc::EPERM) => Liveness::Running,
        Err(libc::ESRCH) => Liveness::Dead,
        Err(_) => Liveness::Unknown,
    }
}

#[cfg(unix)]
fn probe(pid: u32) -> Liveness {
    // Keep Linux's inexpensive /proc path, but never infer death from an inaccessible or
    // unmounted procfs. kill(pid, 0) works on macOS and other Unix systems too.
    #[cfg(target_os = "linux")]
    if std::fs::metadata(format!("/proc/{pid}")).is_ok() {
        return Liveness::Running;
    }
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        // A pid outside the platform's signed pid_t range cannot exist.
        return Liveness::Dead;
    };
    // SAFETY: Signal 0 only queries existence/permission; it never sends a signal. pid is
    // strictly positive (running() rejected zero), so this cannot query a process group.
    if unsafe { libc::kill(pid, 0) } == 0 {
        unix_result(Ok(()))
    } else {
        let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        unix_result(Err(errno))
    }
}

#[cfg(windows)]
fn windows_open_error(error: u32) -> Liveness {
    use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
    match error {
        // OpenProcess documents this for nonexistent process IDs. Access denied and all
        // other failures are deliberately unknown, including protected live processes.
        ERROR_INVALID_PARAMETER => Liveness::Dead,
        _ => Liveness::Unknown,
    }
}

#[cfg(windows)]
fn probe(pid: u32) -> Liveness {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // SAFETY: OpenProcess creates a handle to an existing pid or returns null. No handle is
    // inherited; the returned handle is closed exactly once after querying its exit status.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        // SAFETY: GetLastError reads this thread's most recent Windows error immediately.
        return windows_open_error(unsafe { GetLastError() });
    }
    let mut exit_code = 0;
    // SAFETY: handle is a valid process handle and exit_code points to writable memory.
    let queried = unsafe { GetExitCodeProcess(handle, &mut exit_code) } != 0;
    // SAFETY: the handle came from OpenProcess and is no longer used afterwards.
    unsafe { CloseHandle(handle) };
    if !queried {
        Liveness::Unknown
    } else if exit_code == STILL_ACTIVE as u32 {
        Liveness::Running
    } else {
        Liveness::Dead
    }
}

#[cfg(not(any(unix, windows)))]
fn probe(_pid: u32) -> Liveness {
    // Without a reliable native query, retain recovery rather than steal a live window's work.
    Liveness::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_liveness_is_never_treated_as_dead() {
        assert!(Liveness::Unknown.may_be_running());
        assert!(Liveness::Running.may_be_running());
        assert!(!Liveness::Dead.may_be_running());
        assert!(running(std::process::id()));
        assert!(!running(0));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_real_child_is_live_until_it_exits() {
        use std::io::Read;
        use std::process::{Command, Stdio};

        const CHILD: &str = "CRTALO_LIVENESS_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            // The parent keeps stdin open while checking this process, then closes it.
            let _ = std::io::stdin().read(&mut [0u8]);
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "process::tests::a_real_child_is_live_until_it_exits",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(running(pid));
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        assert!(!running(pid));
    }

    #[cfg(unix)]
    #[test]
    fn permission_errors_do_not_mark_a_process_dead() {
        assert_eq!(unix_result(Ok(())), Liveness::Running);
        assert_eq!(unix_result(Err(libc::EPERM)), Liveness::Running);
        assert_eq!(unix_result(Err(libc::ESRCH)), Liveness::Dead);
        assert_eq!(unix_result(Err(libc::EINVAL)), Liveness::Unknown);
        assert!(!running(u32::MAX));
    }

    #[cfg(windows)]
    #[test]
    fn only_a_missing_windows_pid_is_dead() {
        use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER};
        assert_eq!(windows_open_error(ERROR_ACCESS_DENIED), Liveness::Unknown);
        assert_eq!(windows_open_error(ERROR_INVALID_PARAMETER), Liveness::Dead);
        assert!(!running(u32::MAX));
    }
}
