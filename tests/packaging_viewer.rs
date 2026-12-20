//! The release and local-install packaging must ship the browser viewer fresh, beside the
//! program, with no runtime download: the release workflow builds it on Linux, macOS and
//! Windows and packs it into the tarball, the DMG bundle and both Windows packages; the
//! local installers build it by default; and the Inno Setup script installs it. These tests
//! read the packaging files as shipped in this checkout and fail if any of those steps go.
use std::fs;
use std::path::Path;

fn shipped(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} should be readable: {e}", path.display()))
}

#[test]
fn release_workflow_builds_and_packs_the_viewer_on_every_platform() {
    let workflow = shipped(".github/workflows/release.yml");
    // One viewer build per platform job (Linux, each macOS arch, Windows).
    assert!(
        workflow.matches("scripts/web-build.sh").count() >= 3,
        "workflow must build the viewer in every job"
    );
    assert!(workflow.contains("Build browser viewer"));
    // Linux tarball: the built viewer sits beside the binary in the stage folder.
    assert!(
        workflow.contains("cp -R target/web"),
        "Linux tarball must contain web/"
    );
    // macOS: the viewer goes inside the app bundle, where the service searches Resources/web.
    assert!(
        workflow.contains("Contents/Resources/web"),
        "DMG bundle must contain Resources/web"
    );
    // Windows portable zip: the built viewer sits beside the exes.
    assert!(
        workflow.contains("Copy-Item -Recurse target\\web"),
        "portable zip must contain web/"
    );
}

#[test]
fn local_installers_build_the_viewer_by_default() {
    let sh = shipped("bin/install");
    assert!(
        sh.contains("scripts/web-build.sh"),
        "bin/install must build the viewer"
    );
    assert!(
        sh.contains("CRTALO_SKIP_WEB_VIEWER"),
        "bin/install must document its opt-out"
    );
    let ps1 = shipped("bin/install.ps1");
    assert!(
        ps1.contains("scripts/web-build.sh"),
        "bin/install.ps1 must build the viewer"
    );
    assert!(
        ps1.contains("CRTALO_SKIP_WEB_VIEWER"),
        "bin/install.ps1 must document its opt-out"
    );
    // The build script itself provisions its prerequisites instead of assuming them.
    let build = shipped("scripts/web-build.sh");
    assert!(build.contains("wasm32-unknown-unknown"));
    assert!(build.contains("wasm-bindgen-cli"));
    // The built folder carries Crtalo's ownership marker, so archives installed without
    // going through `crtalo install` (Windows Setup, a dragged DMG) are still recognised
    // as Crtalo's viewer by later installs, updates and uninstall.
    assert!(build.contains(".crtalo-viewer"), "built viewer must be marked as Crtalo's");
}

#[test]
fn windows_setup_installs_the_viewer_beside_the_program() {
    let iss = shipped("release/windows/crtalo.iss");
    assert!(
        iss.contains("target\\web\\*"),
        "Setup must install the built viewer"
    );
    assert!(
        iss.contains("DestDir: \"{app}\\web\""),
        "viewer must land in {{app}}\\web"
    );
}
