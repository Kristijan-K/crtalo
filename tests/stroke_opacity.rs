//! A pen stroke must paint at its slider opacity straight after the slider moves, in whatever hand
//! and smoothing it is drawn with. A hand-look chart's line must paint at its wrapper's opacity once,
//! not twice. The cached freehand paint (src/render/ink.rs `freehand_parts`) must follow the opacity.
//! These tests drive the real window: they select the stroke, drag the OPACITY slider, click the HAND
//! and SMOOTHING choices, and read the painted alpha back from a PNG of the window. Each checkpoint is a
//! separate run of the binary, since a snapshot is taken once, at the end of the script.
use image::RgbaImage;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use uuid::Uuid;

/// The window in logical points. A snapshot is the window times its pixel scale (2 for a retina window).
const WINDOW: (f64, f64) = (1400.0, 900.0);
/// How far the painted alpha may sit from the slider's value: antialiasing and the slider's steps.
const TOLERANCE: f64 = 0.06;
/// The pen stroke's paper colour, and the chart line's (e03131).
const ORANGE: [u8; 3] = [240, 140, 0];
const RED: [u8; 3] = [224, 49, 49];

/// A new folder for one test, with HOME and the XDG directories inside it, so a run never sees the
/// user's recovery files or settings.
fn workspace() -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("crtalo-stroke-opacity-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&root).unwrap();
    root
}

/// Runs the binary on `document` with an optional UI script and writes a PNG of the window to `png`.
/// No display reaches the child, as in the service's render path (tests/headless_render.rs).
fn run(root: &Path, document: &Path, script: Option<&Path>, png: &Path) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_crtalo"));
    command
        .arg("--file")
        .arg(document)
        .arg("--snap")
        .arg(png)
        .args(["--size", "1400x900"]);
    if let Some(script) = script {
        command.arg("--script").arg(script);
    }
    command
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap()
}

/// The window as the binary paints it, after `script` has run (or at rest when it is empty).
fn snapshot(root: &Path, name: &str, document: &Path, script: &[Value]) -> RgbaImage {
    let png = root.join(format!("{name}.png"));
    let script_path = root.join(format!("{name}-script.json"));
    let script_arg = (!script.is_empty()).then(|| {
        fs::write(&script_path, serde_json::to_vec(script).unwrap()).unwrap();
        script_path.as_path()
    });
    let output = run(root, document, script_arg, &png);
    assert!(
        output.status.success(),
        "the binary failed for {name} ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    image::open(&png)
        .unwrap_or_else(|e| panic!("{} is not a PNG: {e}", png.display()))
        .to_rgba8()
}

/// The alpha a pixel shows of `colour` over white paper: each channel gives one estimate of it,
/// and the estimates must agree, which rejects text, grid lines and the selection outline.
fn alpha_of(pixel: &image::Rgba<u8>, colour: [u8; 3]) -> Option<f64> {
    let estimates: Vec<f64> = (0..3)
        .map(|c| (255.0 - pixel[c] as f64) / (255.0 - colour[c] as f64))
        .collect();
    let low = estimates.iter().copied().fold(f64::INFINITY, f64::min);
    let high = estimates.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mean = estimates.iter().sum::<f64>() / 3.0;
    (high - low <= 0.12 && (-0.03..=1.03).contains(&mean)).then_some(mean)
}

/// The paint the window shows most of `colour` in the logical rectangle `[x0, y0, x1, y1]`: the most
/// common exact colour among the pixels that are a blend of `colour` over white, with its alpha. The
/// solid core of a line is the common colour; antialiased fringes and overlaps are not, so one of them
/// cannot stand for the line. Paper (alpha 0) and the pixels that are not blends are left out.
fn most_painted(picture: &RgbaImage, rect: [f64; 4], colour: [u8; 3]) -> Option<(f64, [u8; 3])> {
    let scale = picture.width() as f64 / WINDOW.0;
    let x0 = (rect[0] * scale).floor() as u32;
    let y0 = (rect[1] * scale).floor() as u32;
    let x1 = ((rect[2] * scale).ceil() as u32).min(picture.width() - 1);
    let y1 = ((rect[3] * scale).ceil() as u32).min(picture.height() - 1);
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let pixel = picture.get_pixel(x, y);
            if alpha_of(pixel, colour).is_some_and(|alpha| alpha > 0.05) {
                *counts.entry([pixel[0], pixel[1], pixel[2]]).or_insert(0) += 1;
            }
        }
    }
    // Ties break on the colour, so the result does not depend on the map's order.
    let (rgb, count) = counts
        .into_iter()
        .max_by_key(|&(rgb, count)| (count, rgb))?;
    if count < 10 {
        return None;
    }
    let pixel = image::Rgba([rgb[0], rgb[1], rgb[2], 255]);
    alpha_of(&pixel, colour).map(|alpha| (alpha, rgb))
}

/// The pen stroke: a wave drawn with the ink brush in the careful hand, as the window shows it.
fn stroke_document(root: &Path) -> PathBuf {
    let points: Vec<Value> = (0..=40)
        .map(|i| json!([i as f64 * 12.0, 60.0 + 50.0 * (i as f64 / 5.0).sin()]))
        .collect();
    let document = json!({
        "version": 2,
        "meta": {"title": "t", "paper": "#ffffff"},
        "elements": [{
            "id": "s1",
            "kind": "freehand",
            "x": 500.0,
            "y": 350.0,
            "w": 480.0,
            "h": 120.0,
            "points": points,
            "brush": "ink",
            "hand": "careful",
            "style": {"stroke": "#f08c00", "fill": "transparent", "stroke_width": 14.0, "opacity": 1.0}
        }]
    });
    let path = root.join("stroke.crtalo");
    fs::write(&path, document.to_string()).unwrap();
    path
}

/// A chart in the sketch hand at half opacity, with one red series.
fn chart_document(root: &Path) -> PathBuf {
    let document = json!({
        "version": 2,
        "meta": {"title": "chart", "paper": "#ffffff"},
        "elements": [{
            "id": "c1",
            "kind": "chart",
            "x": 400.0,
            "y": 200.0,
            "w": 600.0,
            "h": 400.0,
            "hand": "sketch",
            "brush": "ink",
            "chart": {"text": "chart line\nlook hand\nseries A #e03131\ndata\nQ,A\nq1,1\nq2,3\nq3,2\n"},
            "style": {"stroke": "auto", "fill": "transparent", "stroke_width": 2.0, "opacity": 0.5}
        }]
    });
    let path = root.join("chart.crtalo");
    fs::write(&path, document.to_string()).unwrap();
    path
}

/// One gesture on the window, in logical points. The slider is at y 527, the hand choices at y 427
/// and the smoothing choices at y 370.
#[derive(Clone, Copy)]
enum Step {
    /// Selects the pen stroke (two clicks on it, as the window expects).
    Select,
    /// Drags the OPACITY thumb from `x` by `dx`.
    Drag { x: f64, dx: f64 },
    /// Clicks a HAND choice at `x`.
    Hand(f64),
    /// Clicks a SMOOTHING choice at `x`.
    Smoothing(f64),
}

const TO_TWENTY: Step = Step::Drag {
    x: 197.0,
    dx: -131.0,
};
const TO_SEVENTY_FIVE: Step = Step::Drag { x: 69.0, dx: 93.0 };
const SKETCH: Step = Step::Hand(120.0);
const CAREFUL: Step = Step::Hand(84.0);
const SMOOTHING_OFF: Step = Step::Smoothing(49.0);
const SMOOTHING_ON: Step = Step::Smoothing(85.0);

/// The UI script for `steps`: one event a second, so each gesture settles before the next.
fn script(steps: &[Step]) -> Vec<Value> {
    let mut events = Vec::new();
    let mut t = 0.5;
    let mut push = |events: &mut Vec<Value>, event: Value| {
        let mut event = event;
        event["t"] = json!(t);
        events.push(event);
        t += 1.0;
    };
    for step in steps {
        match *step {
            Step::Select => {
                push(
                    &mut events,
                    json!({"type": "click", "x": 740.0, "y": 401.0}),
                );
                push(
                    &mut events,
                    json!({"type": "click", "x": 740.0, "y": 405.0}),
                );
            }
            Step::Drag { x, dx } => push(
                &mut events,
                json!({"type": "drag", "x": x, "y": 527.0, "dx": dx, "dy": 0.0, "dur": 0.4}),
            ),
            Step::Hand(x) => push(&mut events, json!({"type": "click", "x": x, "y": 427.0})),
            Step::Smoothing(x) => push(&mut events, json!({"type": "click", "x": x, "y": 370.0})),
        }
    }
    events
}

/// The stroke's core at the bottom of its wave, where the wave is flat.
const STROKE_AT: [f64; 4] = [776.0, 352.0, 792.0, 368.0];

#[test]
fn a_pen_stroke_paints_at_its_slider_opacity_after_every_change() {
    let root = workspace();
    let document = stroke_document(&root);
    use Step::*;
    let cases: Vec<(&str, Vec<Step>, f64)> = vec![
        ("careful, dragged to 20%", vec![Select, TO_TWENTY], 0.20),
        (
            "sketch, after the drag to 20%",
            vec![Select, TO_TWENTY, SKETCH],
            0.20,
        ),
        (
            "sketch, after the drag up to 75%",
            vec![Select, TO_TWENTY, SKETCH, TO_SEVENTY_FIVE],
            0.75,
        ),
        (
            "careful again, after the drag up to 75%",
            vec![Select, TO_TWENTY, SKETCH, TO_SEVENTY_FIVE, CAREFUL],
            0.75,
        ),
        (
            "smoothing off, at 20%",
            vec![Select, TO_TWENTY, SMOOTHING_OFF],
            0.20,
        ),
        (
            "smoothing on, at 20%",
            vec![Select, TO_TWENTY, SMOOTHING_OFF, SMOOTHING_ON],
            0.20,
        ),
        (
            "smoothing off again, at 20%",
            vec![
                Select,
                TO_TWENTY,
                SMOOTHING_OFF,
                SMOOTHING_ON,
                SMOOTHING_OFF,
            ],
            0.20,
        ),
    ];
    let mut failures = Vec::new();
    for (index, (name, steps, expected)) in cases.iter().enumerate() {
        let picture = snapshot(&root, &format!("stroke-{index}"), &document, &script(steps));
        match most_painted(&picture, STROKE_AT, ORANGE) {
            None => failures.push(format!("{name}: no stroke pixel found in the window")),
            Some((alpha, rgb)) if (alpha - expected).abs() > TOLERANCE => failures.push(format!(
                "{name}: painted alpha {alpha:.3} (pixel {rgb:?}), expected {expected:.2}"
            )),
            Some(_) => {}
        }
    }
    assert!(
        failures.is_empty(),
        "the pen stroke does not paint at its slider opacity:\n{}",
        failures.join("\n")
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_hand_look_chart_paints_its_line_at_the_opacity_of_its_wrapper_once() {
    let root = workspace();
    let document = chart_document(&root);
    let picture = snapshot(&root, "chart", &document, &[]);
    // The chart box: the line is somewhere inside it.
    let found = most_painted(&picture, [400.0, 200.0, 1000.0, 600.0], RED);
    let (alpha, rgb) = found.expect("no red chart line pixel found in the chart box");
    assert!(
        (alpha - 0.5).abs() <= TOLERANCE,
        "the chart line paints at alpha {alpha:.3} (pixel {rgb:?}), expected 0.50 once (about (239,151,151)); \
         0.25 (about (247,203,203)) means the line is faded twice, by its baked paint and its wrapper"
    );
    let _ = fs::remove_dir_all(&root);
}
