//! Render real marker fills: their painted area, not just their centrelines, must be contained.
use image::RgbImage;
use serde_json::json;
use std::{fs, path::PathBuf, process::Command};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn marker_colour_does_not_escape_regions_or_enter_holes() {
    let dir =
        Scratch(std::env::temp_dir().join(format!("opendraw-marker-{}", uuid::Uuid::new_v4())));
    fs::create_dir_all(&dir.0).unwrap();
    let style = json!({"stroke":"transparent", "stroke_width":1,
        "fill":"#ef7f27", "fill_style":"marker", "corner_radius":0});
    let doc = json!({"version":2, "meta":{"title":"marker test", "paper":"#ffffff"},
        "viewport":{"pan_x":0,"pan_y":0,"zoom":1}, "elements":[
        {"id":"rectangle","kind":"rect","x":40,"y":40,"w":160,"h":120,"style":style},
        {"id":"circle","kind":"ellipse","x":280,"y":40,"w":120,"h":120,"style":style},
        {"id":"bar","kind":"rect","x":40,"y":210,"w":200,"h":10,"style":style},
        {"id":"concave","kind":"freehand","x":300,"y":210,"w":190,"h":150,
         "d":"M0 0 L190 0 L190 50 L70 50 L70 150 L0 150 Z", "closed":true,
         "hand":"loose", "brush":"ink", "style":style},
        {"id":"ring","kind":"freehand","x":40,"y":280,"w":180,"h":140,
         "d":"M0 0 L180 0 L180 140 L0 140 Z M50 40 L50 100 L130 100 L130 40 Z",
         "closed":true,"hand":"loose","brush":"ink","style":style},
        {"id":"thin-freehand","kind":"freehand","x":280,"y":390,"w":210,"h":3,
         "d":"M0 0 L210 0 L210 3 L0 3 Z", "closed":true,
         "hand":"loose", "brush":"marker", "style":{"stroke":"transparent",
         "stroke_width":12,"fill":"#ef7f27","fill_style":"marker"}}
    ]});
    let input = dir.0.join("doc.json");
    let output = dir.0.join("output.png");
    fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_DATA_HOME", dir.0.join("data"))
        .env("XDG_CONFIG_HOME", dir.0.join("config"))
        .env("XDG_CACHE_HOME", dir.0.join("cache"))
        .args([
            "--headless-document",
            input.to_str().unwrap(),
            "--canvas-only",
            "--plain",
            "--view",
            "0,0,520,460",
            "--snap",
            output.to_str().unwrap(),
            "--size",
            "520x460",
            "--scale",
            "1",
            "--frames",
            "1",
            "--theme",
            "light",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image: RgbImage = image::open(output).unwrap().to_rgb8();
    let orange = |x: u32, y: u32| {
        let [r, g, b] = image.get_pixel(x, y).0;
        r > 200 && g < 247 && b < 230
    };
    // Ignore a 2-pixel antialiasing margin around the mathematical boundary.
    let mut leaks = Vec::new();
    for y in 0..460 {
        for x in 0..520 {
            let (xf, yf) = (x as f32 + 0.5, y as f32 + 0.5);
            let rect = (38.0..=202.0).contains(&xf) && (38.0..=162.0).contains(&yf);
            let circle = (xf - 340.0).hypot(yf - 100.0) <= 62.0;
            let bar = (38.0..=242.0).contains(&xf) && (208.0..=222.0).contains(&yf);
            let concave = ((298.0..=492.0).contains(&xf) && (208.0..=262.0).contains(&yf))
                || ((298.0..=372.0).contains(&xf) && (208.0..=362.0).contains(&yf));
            let ring = (38.0..=222.0).contains(&xf)
                && (278.0..=422.0).contains(&yf)
                && !(xf > 92.0 && xf < 168.0 && yf > 322.0 && yf < 378.0);
            let thin = (278.0..=492.0).contains(&xf) && (388.0..=395.0).contains(&yf);
            if orange(x, y) && !(rect || circle || bar || concave || ring || thin) {
                leaks.push((x, y));
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "{} orange pixels beyond the regions: {:?}",
        leaks.len(),
        &leaks[..leaks.len().min(20)]
    );
    for (x, y) in [(120, 100), (340, 100), (140, 215), (330, 300), (70, 300)] {
        assert!(orange(x, y), "marker missing at {x},{y}");
    }
    // The light marker wash reaches close to outlines, including concavities and the hole.
    // A wide nominal marker on a three-unit bar must not make that region disappear.
    for (x, y) in [
        (330, 212),
        (305, 250),
        (367, 310),
        (440, 258),
        (42, 315),
        (88, 340),
        (130, 318),
        (350, 391),
    ] {
        let [r, _, b] = image.get_pixel(x, y).0;
        assert!(r.saturating_sub(b) >= 5, "white gap at {x},{y}");
    }
}

#[test]
fn replayed_marker_fill_is_clipped_before_the_fill_finishes() {
    let dir = Scratch(
        std::env::temp_dir().join(format!("opendraw-marker-replay-{}", uuid::Uuid::new_v4())),
    );
    fs::create_dir_all(&dir.0).unwrap();
    let doc = json!({"version":2,"meta":{"title":"marker replay","paper":"#ffffff"},
    "viewport":{"pan_x":0,"pan_y":0,"zoom":1},"elements":[{
        "id":"fill","kind":"freehand","x":100,"y":100,"w":200,"h":200,
        "points":[[0,0],[200,0],[200,200],[0,200],[0,0]],"closed":true,
        "hand":"clean","brush":"marker",
        "style":{"stroke":"transparent","stroke_width":12,
            "fill":"#ef7f27","fill_style":"marker"}
    }]});
    let input = dir.0.join("doc.json");
    let output = dir.0.join("output.png");
    fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_DATA_HOME", dir.0.join("data"))
        .env("XDG_CONFIG_HOME", dir.0.join("config"))
        .env("XDG_CACHE_HOME", dir.0.join("cache"))
        .args([
            "--headless-document",
            input.to_str().unwrap(),
            "--canvas-only",
            "--plain",
            "--view",
            "0,0,400,400",
            "--until",
            "3.0",
            "--snap",
            output.to_str().unwrap(),
            "--size",
            "400x400",
            "--scale",
            "1",
            "--frames",
            "1",
            "--theme",
            "light",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image = image::open(output).unwrap().to_rgb8();
    let (mut painted, mut leaked) = (0, 0);
    for (x, y, pixel) in image.enumerate_pixels() {
        let [r, g, b] = pixel.0;
        if r > 200 && g < 247 && b < 230 {
            painted += 1;
            if !(98..=302).contains(&x) || !(98..=302).contains(&y) {
                leaked += 1;
            }
        }
    }
    assert!(
        painted > 100,
        "the intermediate frame contains marker colour"
    );
    assert_eq!(leaked, 0, "marker pixels outside the region during replay");
}

#[test]
fn marker_colour_is_laid_in_passes_that_build_up_and_leave_streaks() {
    // A hand-drawn colour area is several passes, each composited on its own: where two overlap
    // the colour deepens, and paper shows between them as streaks. One flat tint has neither.
    // The body is the fox's outline from the prototype, which splits into several passes.
    let dir = Scratch(
        std::env::temp_dir().join(format!("opendraw-marker-passes-{}", uuid::Uuid::new_v4())),
    );
    fs::create_dir_all(&dir.0).unwrap();
    let body = json!([
        [566, 384],
        [606, 330],
        [664, 298],
        [728, 296],
        [786, 322],
        [828, 372],
        [848, 434],
        [846, 500],
        [800, 540],
        [736, 520],
        [688, 546],
        [626, 564],
        [540, 568],
        [470, 562],
        [440, 552],
        [500, 534],
        [552, 508],
        [566, 440]
    ]);
    let doc = json!({"version":2,"meta":{"title":"marker passes","paper":"#ffffff"},
    "viewport":{"pan_x":0,"pan_y":0,"zoom":1},"elements":[{
        "id":"body","kind":"freehand","x":0,"y":0,"w":900,"h":700,
        "points":body,"closed":true,
        "hand":"sketch","brush":"marker",
        "style":{"stroke":"transparent","stroke_width":12,
            "fill":"#e9772c","fill_style":"marker"}
    }]});
    let input = dir.0.join("doc.json");
    let output = dir.0.join("output.png");
    fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_DATA_HOME", dir.0.join("data"))
        .env("XDG_CONFIG_HOME", dir.0.join("config"))
        .env("XDG_CACHE_HOME", dir.0.join("cache"))
        .args([
            "--headless-document",
            input.to_str().unwrap(),
            "--canvas-only",
            "--plain",
            "--view",
            "320,280,560,400",
            "--snap",
            output.to_str().unwrap(),
            "--size",
            "560x400",
            "--scale",
            "1",
            "--frames",
            "1",
            "--theme",
            "light",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image = image::open(output).unwrap().to_rgb8();
    // World x 640..780, y 400..500 sits inside the body, clear of its outline.
    let greens: Vec<u8> = (400..500)
        .flat_map(|y| (640..780).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x - 320, y - 280).0[1])
        .collect();
    let share = |test: &dyn Fn(u8) -> bool| {
        greens.iter().filter(|&&g| test(g)).count() as f32 / greens.len() as f32
    };
    // Paper shows between passes (the prototype has about 4% there) and passes that overlap
    // deepen (about 0.7%, a thin band along each overlap).
    let streaks = share(&|g| g >= 240);
    let overlaps = share(&|g| g <= 170);
    assert!(
        streaks >= 0.01,
        "the body is one flat tint: only {:.2}% of it shows paper between passes",
        streaks * 100.0
    );
    assert!(
        overlaps >= 0.001,
        "no pass overlaps another: only {:.2}% of the body is deeper colour",
        overlaps * 100.0
    );
}

#[test]
fn a_marker_region_too_intricate_to_clip_is_a_solid_wash_not_nothing() {
    // 1,600 teeth: the passes cannot be clipped within the budget, so the region is painted as one
    // solid wash. Its lower part is inside the region whatever the teeth do.
    let dir = Scratch(
        std::env::temp_dir().join(format!("opendraw-marker-comb-{}", uuid::Uuid::new_v4())),
    );
    fs::create_dir_all(&dir.0).unwrap();
    let mut d = String::from("M0 0");
    for i in 1..=1_600 {
        d.push_str(&format!(" L{} {}", i as f32 * 0.5, (i % 2) * 100));
    }
    d.push_str(" L800 200 L0 200 Z");
    let doc = json!({"version":2,"meta":{"title":"comb","paper":"#ffffff"},
    "viewport":{"pan_x":0,"pan_y":0,"zoom":1},"elements":[{
        "id":"comb","kind":"freehand","x":20,"y":20,"w":800,"h":200,"d":d,"closed":true,
        "hand":"clean","brush":"marker",
        "style":{"stroke":"transparent","stroke_width":12,"fill":"#ef7f27","fill_style":"marker"}
    }]});
    let input = dir.0.join("doc.json");
    let output = dir.0.join("output.png");
    fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_opendraw"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_DATA_HOME", dir.0.join("data"))
        .env("XDG_CONFIG_HOME", dir.0.join("config"))
        .env("XDG_CACHE_HOME", dir.0.join("cache"))
        .args([
            "--headless-document",
            input.to_str().unwrap(),
            "--canvas-only",
            "--plain",
            "--view",
            "0,0,440,240",
            "--snap",
            output.to_str().unwrap(),
            "--size",
            "440x240",
            "--scale",
            "1",
            "--frames",
            "1",
            "--theme",
            "light",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image: RgbImage = image::open(output).unwrap().to_rgb8();
    for (x, y) in [(220, 170), (60, 190), (380, 150)] {
        let [r, g, b] = image.get_pixel(x, y).0;
        assert!(
            r > 200 && g < 230 && b < 200,
            "no colour at {x},{y}: {r},{g},{b}"
        );
    }
}
