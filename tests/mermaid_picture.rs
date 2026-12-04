//! The hidden picture mode: `--render-mermaid FILE --snap OUT.png` draws a Mermaid diagram to PNG
//! without opening a window.
use std::process::Command;

#[test]
fn a_mermaid_file_is_drawn_to_png_headless() {
    let dir = std::env::temp_dir().join(format!("opendraw-picture-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("pie.mmd");
    let output = dir.join("pie.png");
    std::fs::write(
        &input,
        "pie showData\n  title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .arg("--render-mermaid")
        .arg(&input)
        .args(["--snap"])
        .arg(&output)
        .args([
            "--size", "800x600", "--scale", "1", "--frames", "1", "--theme", "light",
        ])
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = std::fs::read(&output).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let _ = std::fs::remove_dir_all(&dir);
}
