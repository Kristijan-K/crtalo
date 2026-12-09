//! The console command for Windows. `crtalo.exe` is a GUI-subsystem program, so a shell does not wait for it
//! and its output would arrive after the prompt. This small console program runs it with the same arguments
//! and the same standard handles, waits for it, and exits with its exit code.
//!
//! `bin\install.ps1` runs this program directly, and the installer copies it beside the launcher as
//! `crtalo.com`, so typing `crtalo` in a terminal runs this shim (PATHEXT tries .COM before .EXE).
//! It shares no code with the main program: it only finds the sibling binary and runs it.

use std::process::{Command, Stdio, exit};

fn main() {
    let sibling = if cfg!(windows) {
        "crtalo.exe"
    } else {
        "crtalo"
    };
    let Some(folder) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
    else {
        eprintln!("Crtalo: could not find the folder this command runs from.");
        exit(1);
    };
    let target = folder.join(sibling);
    if !target.is_file() {
        eprintln!(
            "Crtalo: {} is missing. Reinstall Crtalo with bin\\install.ps1.",
            target.display()
        );
        exit(1);
    }
    let status = Command::new(&target)
        .args(std::env::args_os().skip(1))
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    match status {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("Crtalo: could not start {}: {e}", target.display());
            exit(1);
        }
    }
}
