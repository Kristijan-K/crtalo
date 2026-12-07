//! Records the git commit and the build target so `src/version.rs` can report them.
//!
//! The build never fails because of git: a source tarball or a machine without git still builds, and the
//! commit is then reported as "unknown". Only HEAD and the branch refs are watched, so a plain `git add`
//! does not rebuild the crate.
use std::process::Command;

/// Runs git and returns its trimmed standard output, or None when git is missing or the command fails.
fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn main() {
    let commit = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".into());
    println!("cargo:rustc-env=OPENDRAW_GIT_COMMIT={commit}");
    println!("cargo:rustc-env=OPENDRAW_TARGET={target}");
    println!("cargo:rerun-if-changed=build.rs");
    // In a worktree .git is a file, so ask git where HEAD and the refs really live.
    for name in ["HEAD", "refs/heads", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}
