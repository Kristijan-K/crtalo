//! The region demo: the script drives the real toolbar, and Tidy changes only what the region holds.
use std::process::Command;

fn snap(dir: &std::path::Path, mark: &str) -> image::RgbImage {
    let root = env!("CARGO_MANIFEST_DIR");
    let out = dir.join(format!("{mark}.png"));
    let result = Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .arg("--headless-document")
        .arg(format!(
            "{root}/demo/region/checkout-messy.rune-canvas.json"
        ))
        .arg("--script")
        .arg(format!("{root}/demo/region/region-tidy.script.json"))
        .arg("--snap")
        .arg(&out)
        .args(["--at", &format!("mark:{mark}")])
        .args(["--size", "1280x800", "--scale", "1", "--theme", "light"])
        .env("HOME", dir)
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
    image::open(&out).unwrap().to_rgb8()
}

fn crop(image: &image::RgbImage, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    image::imageops::crop_imm(image, x, y, w, h)
        .to_image()
        .into_raw()
}

#[test]
fn tidy_in_the_marked_region_leaves_the_rest_of_the_picture_untouched() {
    let dir =
        std::env::temp_dir().join(format!("opendraw-region-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("runtime")).unwrap();
    let marked = snap(&dir, "region-marked");
    let tidied = snap(&dir, "tidied");
    assert_eq!(marked.dimensions(), (1280, 800));
    // The region is outlined in the accent colour.
    let outline = marked
        .pixels()
        .filter(|p| {
            p[0].abs_diff(0x55) < 12 && p[1].abs_diff(0x41) < 12 && p[2].abs_diff(0xbf) < 12
        })
        .count();
    assert!(
        outline > 400,
        "expected the dashed region outline, saw {outline} pixels"
    );
    // Inside the region the picture changed; the lower cluster, outside it, did not move.
    assert_ne!(
        crop(&marked, 320, 190, 640, 140),
        crop(&tidied, 320, 190, 640, 140),
        "the region was tidied"
    );
    assert_eq!(
        crop(&marked, 330, 440, 600, 130),
        crop(&tidied, 330, 440, 600, 130),
        "outside the region nothing changed"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
