//! Build script. Embeds the OpenDraw icon in the Windows executable, so Explorer, the taskbar and the
//! Start menu show it. Nothing happens for other targets.

use embed_resource::CompilationResult;
use std::path::PathBuf;

fn main() {
    embed_windows_icon();
}

/// Compiles `assets/icon/opendraw.ico` into the executable as its icon resource (ID 1, which Windows
/// reads for the file). The resource script is written into OUT_DIR with the icon's absolute path, so the
/// resource compiler finds the icon from any working directory. When the resource compiler is missing,
/// as in a type-check cross-compile, this warns and the build goes on without an icon: an icon must
/// never stop the program from building.
fn embed_windows_icon() {
    println!("cargo:rerun-if-changed=build.rs");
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
