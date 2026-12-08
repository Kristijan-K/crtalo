//! The picker must read each stamp's images, not the current document's assets.
use image::{ImageBuffer, ImageFormat, Rgb};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::process::Command;
use uuid::Uuid;

#[test]
fn picker_draws_the_saved_stamps_image() {
    let dir = std::env::temp_dir().join(format!("opendraw-preview-{}", Uuid::new_v4().simple()));
    let library = dir.join("data/opendraw/stamps");
    let assets = library.join("photo.assets");
    std::fs::create_dir_all(&assets).unwrap();
    let mut image = Cursor::new(Vec::new());
    ImageBuffer::from_pixel(100, 60, Rgb([239_u8, 24, 32]))
        .write_to(&mut image, ImageFormat::Png)
        .unwrap();
    let bytes = image.into_inner();
    let name = format!("sha256-{:x}.png", Sha256::digest(&bytes));
    std::fs::write(assets.join(&name), bytes).unwrap();
    let stamp = json!({
        "version": 2, "meta": {"title":"Photo"}, "elements": [{
            "id":"photo", "kind":"image", "x":1, "y":1, "w":100, "h":60,
            "style": {"stroke":"transparent", "corner_radius":0},
            "image": {"asset":name, "natural":[100,60]}
        }]
    });
    std::fs::write(library.join("photo.rune-canvas.json"), stamp.to_string()).unwrap();
    let script = dir.join("script.json");
    // At 1200 points the toolbar is wide, so Stamps sits on the bar itself; in a narrow
    // window the same button lives in the More flyout.
    std::fs::write(&script, r#"[{"t":0,"type":"click","key":"tool-stamps"}]"#).unwrap();
    let picture = dir.join("picker.png");
    let result = Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .args(["--script"])
        .arg(&script)
        .args(["--snap"])
        .arg(&picture)
        .args([
            "--size", "1200x800", "--scale", "1", "--theme", "light", "--at", "1",
        ])
        .env("HOME", &dir)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_RUNTIME_DIR", dir.join("runtime"))
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image = image::open(&picture).unwrap().to_rgb8();
    let red = image
        .pixels()
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 70)
        .count();
    assert!(
        red > 100,
        "expected the red image in the stamp preview, saw {red} red pixels"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
