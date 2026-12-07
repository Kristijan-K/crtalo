//! Build script. Records the git commit and the build target so `src/version.rs` can report them, and
//! embeds the OpenDraw icon in the Windows executable.
//!
//! Neither step can fail the build. Without git (a source tarball, a machine without git) the commit is
//! reported as "unknown"; without a Windows resource compiler the executable simply has no icon.
use embed_resource::CompilationResult;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    record_version();
    embed_windows_icon();
}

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

/// Sets OPENDRAW_GIT_COMMIT and OPENDRAW_TARGET. Only HEAD and the branch refs are watched, so a plain
/// `git add` does not rebuild the crate.
fn record_version() {
    let commit = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".into());
    println!("cargo:rustc-env=OPENDRAW_GIT_COMMIT={commit}");
    println!("cargo:rustc-env=OPENDRAW_TARGET={target}");
    // In a worktree .git is a file, so ask git where HEAD and the refs really live.
    for name in ["HEAD", "refs/heads", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}

/// Compiles `assets/icon/opendraw.ico` into the executable as its icon resource (ID 1, which Windows
/// reads for the file). The resource script is written into OUT_DIR with the icon's absolute path, so the
/// resource compiler finds the icon from any working directory. When the resource compiler is missing,
/// as in a type-check cross-compile, this warns and the build goes on without an icon: an icon must
/// never stop the program from building.
fn embed_windows_icon() {
    println!("cargo:rerun-if-changed=assets/icon/opendraw.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let icon = manifest.join("assets").join("icon").join("opendraw.ico");
    // Resource scripts read backslashes as escapes, so the path uses forward slashes.
    let script = out.join("opendraw-icon.rc");
    let line = format!(
        "1 ICON \"{}\"\n",
        icon.display().to_string().replace('\\', "/")
    );
    if let Err(error) = std::fs::write(&script, line) {
        println!(
            "cargo:warning=could not write the icon script: {error}; the executable has no icon"
        );
        return;
    }
    match embed_resource::compile(&script, embed_resource::NONE) {
        CompilationResult::NotWindows | CompilationResult::Ok => {}
        CompilationResult::NotAttempted(reason) | CompilationResult::Failed(reason) => {
            println!("cargo:warning=the Windows executable has no icon: {reason}");
        }
    }
}
