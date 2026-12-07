//! Measured targets on real plans, and pictures to judge by eye.
//!
//! `cargo test --locked ink::proof::pictures -- --ignored` writes SVGs to `target/ink-proof`
//! (or `INK_PROOF_DIR`); `rsvg-convert` turns them into PNGs.
use super::{fill::fill_hand, letter::letter, *};
use crate::scene::{Arrowhead, Brush, Hand, Stage};
use serde::Deserialize;
use std::fmt::Write;

/// Timing tests must not contend with one another.
static PERF_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Deserialize)]
struct Planned {
    id: String,
    stage: Stage,
    group: String,
    brush: Brush,
    hand: Hand,
    color: String,
    size: f32,
    points: Vec<[f32; 2]>,
    #[serde(default)]
    closed: bool,
    fill: Option<PlannedFill>,
}

#[derive(Deserialize)]
struct PlannedFill {
    spacing: f32,
    angle: f32,
}

#[derive(Deserialize)]
struct Old {
    id: String,
    points: Vec<[f32; 2]>,
}

/// A stroke ready to paint.
struct Drawn {
    stroke: InkStroke,
    brush: Brush,
    color: String,
    stage: Stage,
    group: String,
    /// The fill or element this stroke belongs to.
    layer: String,
}

fn draw(
    points: &[[f32; 2]],
    brush: Brush,
    hand: &HandProfile,
    size: f32,
    closed: bool,
    seed: &str,
) -> InkStroke {
    ink(&StrokeInput {
        points,
        d: None,
        closed,
        brush,
        hand,
        size,
        pressure: &[],
        tilt: &[],
        time_ms: &[],
        seed,
        natural: false,
    })
}

fn staged() -> Vec<Drawn> {
    let plan: Vec<Planned> =
        serde_json::from_str(include_str!("../../tests/fixtures/fox-staged.json")).unwrap();
    let mut out = Vec::new();
    for p in &plan {
        let hand = profile(p.hand);
        let add = |stroke, layer: &str| Drawn {
            stroke,
            brush: p.brush,
            color: p.color.clone(),
            stage: p.stage,
            group: p.group.clone(),
            layer: layer.into(),
        };
        let Some(fill) = &p.fill else {
            out.push(add(
                draw(&p.points, p.brush, &hand, p.size, p.closed, &p.id),
                &p.id,
            ));
            continue;
        };
        let area = region(&p.points, None).remove(0);
        let options = Hatch {
            angle: fill.angle,
            spacing: fill.spacing,
            ..Hatch::marker(p.size)
        };
        let hand = fill_hand(&hand);
        for (i, line) in hatch(&area, &options, &p.id).iter().enumerate() {
            let seed = format!("{}-{i}", p.id);
            out.push(add(draw(line, p.brush, &hand, p.size, false, &seed), &p.id));
        }
    }
    out
}

fn old() -> Vec<(String, InkStroke)> {
    let plan: Vec<Old> =
        serde_json::from_str(include_str!("../../tests/fixtures/fox-old.json")).unwrap();
    plan.into_iter()
        .map(|o| {
            let s = draw(
                &o.points,
                Brush::Ink,
                &profile(Hand::Sketch),
                4.5,
                false,
                &o.id,
            );
            (o.id, s)
        })
        .collect()
}

fn replay(drawn: &[Drawn], target: Option<f32>) -> Timeline {
    let timed: Vec<Timed> = drawn
        .iter()
        .map(|d| Timed {
            stroke: &d.stroke,
            brush: d.brush,
            colour: d.color.bytes().map(usize::from).sum(),
            stage: d.stage,
            group: &d.group,
            gesture: false,
        })
        .collect();
    timeline(&timed, target, "replay")
}

fn measured(drawn: &[Drawn], keep: impl Fn(&Drawn) -> bool, time: &Timeline) -> Metrics {
    let strokes: Vec<InkStroke> = drawn
        .iter()
        .filter(|d| keep(d))
        .map(|d| d.stroke.clone())
        .collect();
    metrics(&strokes, time)
}

#[test]
fn the_staged_fox_meets_the_targets() {
    let drawn = staged();
    let time = replay(&drawn, None);
    let lines = measured(
        &drawn,
        |d| matches!(d.stage, Stage::Construct | Stage::Contour),
        &time,
    );
    let contour = measured(&drawn, |d| d.stage == Stage::Contour, &time);
    let all = measured(&drawn, |_| true, &time);
    println!("lines {lines:?}\ncontour {contour:?}\nall {all:?}");
    println!("natural {} s, {} strokes", time.natural, drawn.len());
    for d in &drawn {
        let m = metrics(std::slice::from_ref(&d.stroke), &time);
        if m.worst_turn > 10.0 {
            println!(
                "{} {:?} {} {}",
                d.layer,
                d.stage,
                m.worst_turn,
                d.stroke.length()
            );
        }
    }
    assert!(contour.turn < 2.0 && all.turn < 4.0);
    assert!(all.worst_turn < 15.0);
    for m in [lines, contour] {
        assert!(
            (-0.40..=-0.25).contains(&m.speed_slope),
            "{}",
            m.speed_slope
        );
    }
    assert!(all.gap_variation > 0.3);
    assert!(contour.width_variation > 0.12);
    // A person takes a minute or so over this, not seconds and not an hour.
    assert!((25.0..120.0).contains(&time.natural));
    // Fitting it into 18 seconds changes none of that.
    let short = replay(&drawn, Some(18.0));
    assert!((short.duration - 18.0).abs() < 1e-3);
    assert!(metrics(&[], &short).gap_variation > 0.3);
}

#[test]
fn the_old_fox_becomes_smooth() {
    let strokes: Vec<InkStroke> = old().into_iter().map(|(_, s)| s).collect();
    let timed: Vec<Timed> = strokes
        .iter()
        .map(|stroke| Timed {
            stroke,
            brush: Brush::Ink,
            colour: 0,
            stage: Stage::Contour,
            group: "fox",
            gesture: false,
        })
        .collect();
    let m = metrics(&strokes, &timeline(&timed, None, "old"));
    println!("old {m:?}");
    assert!(m.turn < 2.0);
    assert!(m.worst_turn < 15.0);
    assert!(
        (-0.40..=-0.25).contains(&m.speed_slope),
        "{}",
        m.speed_slope
    );
    assert!(m.gap_variation > 0.3);
}

#[test]
fn a_typical_stroke_is_few_segments_without_steps() {
    let points = [
        [0.0, 0.0],
        [60.0, 50.0],
        [130.0, 60.0],
        [200.0, 20.0],
        [270.0, 30.0],
    ];
    for &brush in Brush::ALL {
        let stroke = draw(
            &points,
            brush,
            &profile(Hand::Sketch),
            4.6,
            false,
            "typical",
        );
        assert!(stroke.length() > 290.0);
        let segments = stroke.segments(0.0);
        let pieces: usize = segments.iter().map(|s| s.points.len() - 1).sum();
        println!(
            "{brush:?}: {} runs, {pieces} pieces, {} samples",
            segments.len(),
            stroke.samples.len()
        );
        assert!(pieces < 60, "{brush:?} {pieces}");
        for w in segments.windows(2) {
            assert_eq!(w[0].points.last(), w[1].points.first());
            assert!((w[0].width - w[1].width).abs() < 0.9, "{brush:?}");
        }
        // Every sample is within the painted line of some piece.
        for s in &stroke.samples {
            let q = [f64::from(s.x), f64::from(s.y)];
            let near = segments
                .iter()
                .flat_map(|g| g.points.windows(2))
                .map(|w| {
                    let wide = |p: [f32; 2]| [f64::from(p[0]), f64::from(p[1])];
                    super::profile::segment_distance(q, wide(w[0]), wide(w[1]))
                })
                .fold(f64::MAX, f64::min);
            assert!(near < 0.2, "{brush:?} {near}");
        }
    }
}

/// Winding number of a polygon at a point.
fn wound(polygon: &[[f32; 2]], q: [f32; 2]) -> i32 {
    (0..polygon.len())
        .map(|i| {
            let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
            if (a[1] <= q[1]) == (b[1] <= q[1]) {
                return 0;
            }
            let x = a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            match (x > q[0], b[1] > a[1]) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => -1,
            }
        })
        .sum()
}

#[test]
fn the_outline_polygon_covers_the_line_and_nothing_else() {
    let shapes: [&[[f32; 2]]; 4] = [
        &[[0.0, 0.0], [60.0, 50.0], [130.0, 60.0], [200.0, 20.0]],
        // Sharp corners and a loop tighter than the line is wide.
        &[[0.0, 0.0], [40.0, 4.0], [2.0, 8.0], [40.0, 12.0]],
        &[
            [0.0, 0.0],
            [6.0, 4.0],
            [4.0, 10.0],
            [-2.0, 6.0],
            [2.0, -4.0],
            [30.0, 0.0],
        ],
        &[[5.0, 5.0]],
    ];
    for points in shapes {
        for &brush in Brush::ALL {
            let stroke = draw(points, brush, &profile(Hand::Loose), 12.0, false, "outline");
            let polygon = stroke.outline_polygon();
            for s in &stroke.samples {
                let w = wound(&polygon, [s.x + 0.013, s.y + 0.017]);
                assert_ne!(w, 0, "{brush:?} hole at {s:?}");
                for k in 0..8 {
                    let a = k as f32 * std::f32::consts::TAU / 8.0;
                    let r = s.width * 0.5 * 0.9;
                    let q = [s.x + r * a.cos(), s.y + r * a.sin()];
                    // Allow the sliver where the width changes faster than the line advances.
                    let near = stroke
                        .samples
                        .iter()
                        .any(|o| (o.x - q[0]).hypot(o.y - q[1]) < o.width * 0.5 * 0.8);
                    assert!(wound(&polygon, q) != 0 || !near, "{brush:?} {s:?} {k}");
                }
            }
            let b = stroke.bounds().unwrap();
            for p in &polygon {
                assert!(p[0] >= b[0] - 0.01 && p[0] <= b[2] + 0.01);
                assert!(p[1] >= b[1] - 0.01 && p[1] <= b[3] + 0.01);
            }
        }
    }
}

#[test]
fn clean_is_exact_and_hands_are_repeatable_but_different() {
    let points = [[0.0, 0.0], [100.0, 0.0], [100.0, 80.0], [0.0, 80.0]];
    let clean = draw(&points, Brush::Ink, &profile(Hand::Clean), 3.0, true, "a");
    assert_eq!(
        clean,
        draw(&points, Brush::Ink, &profile(Hand::Clean), 3.0, true, "a")
    );
    assert_eq!(
        clean.samples.first().map(|s| [s.x, s.y]),
        clean.samples.last().map(|s| [s.x, s.y])
    );
    for s in &clean.samples {
        assert_eq!(s.width, 3.0);
        let edge = s.x.min(100.0 - s.x).min(s.y).min(80.0 - s.y);
        assert!(edge.abs() < 1e-4);
    }
    let tap = draw(
        &[[3.0, 4.0]],
        Brush::Ink,
        &profile(Hand::Clean),
        3.0,
        false,
        "a",
    );
    assert!(
        tap.samples
            .iter()
            .all(|s| [s.x, s.y, s.width] == [3.0, 4.0, 3.0])
    );
    assert_eq!(
        tap,
        draw(
            &[[3.0, 4.0]],
            Brush::Ink,
            &profile(Hand::Clean),
            3.0,
            false,
            "b"
        )
    );
    let sketch = profile(Hand::Sketch);
    let a = draw(&points, Brush::Ink, &sketch, 3.0, true, "a");
    assert_eq!(a, draw(&points, Brush::Ink, &sketch, 3.0, true, "a"));
    assert_ne!(a, draw(&points, Brush::Ink, &sketch, 3.0, true, "b"));
}

#[test]
fn recorded_strokes_keep_their_shape_time_and_pressure() {
    let n = 200u32;
    let points: Vec<[f32; 2]> = (0..n)
        .map(|i| {
            let x = i as f32 * 1.4;
            [x.round(), (40.0 + 30.0 * (x * 0.03).sin()).round()]
        })
        .collect();
    let pressure: Vec<f32> = (0..n).map(|i| 0.2 + 0.7 * (i as f32 / n as f32)).collect();
    let time: Vec<u32> = (0..n)
        .map(|i| 5_000 + i * 8 + if i > 100 { 500 } else { 0 })
        .collect();
    let input = StrokeInput {
        points: &points,
        d: None,
        closed: false,
        brush: Brush::Ink,
        hand: &profile(Hand::Loose),
        size: 4.0,
        pressure: &pressure,
        tilt: &[],
        time_ms: &time,
        seed: "mine",
        natural: true,
    };
    let stroke = ink(&input);
    assert!((stroke.duration - (199.0 * 0.008 + 0.5)).abs() < 1e-3);
    assert!(stroke.samples.windows(2).all(|w| w[0].t <= w[1].t));
    for s in &stroke.samples {
        let true_y = 40.0 + 30.0 * (s.x * 0.03).sin();
        assert!((s.y - true_y).abs() < 1.3, "smoothed, never wobbled: {s:?}");
    }
    let at = |k: f32| stroke.samples[(stroke.samples.len() as f32 * k) as usize].width;
    assert!(at(0.3) < at(0.6) && at(0.6) < at(0.9));
    let m = metrics(std::slice::from_ref(&stroke), &Timeline::default());
    assert!(m.turn < 2.0 && m.worst_turn < 15.0, "{m:?}");
    // The seed is irrelevant to a person's own line.
    let other = ink(&StrokeInput {
        seed: "else",
        pressure: &[],
        tilt: &[],
        ..input
    });
    assert_eq!(other.samples[50].x, stroke.samples[50].x);
    // Pressure steps in from the part before a pause too.
    assert!(stroke.slice(0.4).samples.len() < stroke.samples.len());
}

#[test]
fn constant_recorded_pressure_is_not_replaced_by_simulated_pressure() {
    let points = [[0.0, 0.0], [100.0, 0.0], [200.0, 0.0]];
    let hand = profile(Hand::Loose);
    let input = StrokeInput {
        points: &points,
        d: None,
        closed: false,
        brush: Brush::Ink,
        hand: &hand,
        size: 4.0,
        pressure: &[0.25; 3],
        tilt: &[],
        time_ms: &[0, 100, 200],
        seed: "first",
        natural: true,
    };
    let light = ink(&input);
    let firm = ink(&StrokeInput {
        pressure: &[0.8; 3],
        tilt: &[],
        ..input
    });
    let other_seed = ink(&StrokeInput {
        seed: "other",
        ..input
    });
    assert_eq!(
        light, other_seed,
        "recorded pressure must not depend on a seed"
    );
    let middle = light.samples.len() / 2;
    assert!(firm.samples[middle].width > light.samples[middle].width * 1.5);
    assert!((light.duration - 0.2).abs() < 1e-5);

    let tap_points = [[3.0, 4.0]];
    let tap = ink(&StrokeInput {
        points: &tap_points,
        pressure: &[0.25],
        tilt: &[],
        time_ms: &[100],
        ..input
    });
    let heavy_tap = ink(&StrokeInput {
        points: &tap_points,
        pressure: &[0.8],
        tilt: &[],
        time_ms: &[100],
        seed: "other",
        ..input
    });
    assert!(tap.samples.iter().all(|s| [s.x, s.y] == tap_points[0]));
    assert!(heavy_tap.samples[0].width > tap.samples[0].width * 1.5);
    assert_eq!(tap.duration, heavy_tap.duration);
}

#[test]
fn tiny_strokes_and_hostile_input_are_safe() {
    let hand = profile(Hand::Loose);
    let big: Vec<[f32; 2]> = (0..50_000)
        .map(|i| [(i as f32 * 1.7).sin() * 1e6, (i as f32 * 0.9).cos() * 1e6])
        .collect();
    let cases: Vec<Vec<[f32; 2]>> = vec![
        vec![],
        vec![[3.0, 4.0]],
        vec![[3.0, 4.0], [3.0, 4.0]],
        vec![[3.0, 4.0], [3.4, 4.2]],
        vec![[3.0, 4.0], [4.0, 5.0], [3.0, 4.0]],
        vec![[f32::NAN, f32::INFINITY]],
        vec![[f32::MAX, f32::MIN], [0.0, 0.0]],
        big,
    ];
    for points in &cases {
        for &brush in Brush::ALL {
            for closed in [false, true] {
                for natural in [false, true] {
                    let stroke = ink(&StrokeInput {
                        points,
                        d: None,
                        closed,
                        brush,
                        hand: &hand,
                        size: if closed { f32::NAN } else { 6.0 },
                        pressure: &vec![f32::NAN; points.len()],
                        tilt: &[],
                        time_ms: &vec![u32::MAX; points.len()],
                        seed: "",
                        natural,
                    });
                    assert!(stroke.samples.len() <= MAX_SAMPLES + 8);
                    for s in &stroke.samples {
                        assert!(s.x.is_finite() && s.y.is_finite() && s.t.is_finite());
                        assert!(s.width.is_finite() && s.width > 0.0);
                    }
                    assert!(stroke.samples.windows(2).all(|w| w[0].t <= w[1].t));
                    assert_eq!(
                        stroke.samples.is_empty(),
                        points.iter().all(|p| p[0].is_nan())
                    );
                    assert!(
                        stroke
                            .outline_polygon()
                            .iter()
                            .flatten()
                            .all(|v| v.is_finite())
                    );
                    stroke.segments(f32::NAN);
                    stroke.slice(f32::NAN);
                }
            }
        }
    }
    // A dot is a dab, not a blob.
    let dot = draw(&[[3.0, 4.0]], Brush::Ink, &hand, 4.0, false, "dot");
    let b = dot.bounds().unwrap();
    assert!(b[2] - b[0] < 6.5 && b[3] - b[1] < 6.5);
    let path = format!("M0 0{}", "C9e5 0 0 9e5 5 5".repeat(10_000));
    let stroke = ink(&StrokeInput {
        points: &[],
        d: Some(&path),
        closed: false,
        brush: Brush::Ink,
        hand: &hand,
        size: 4.0,
        pressure: &[],
        tilt: &[],
        time_ms: &[],
        seed: "d",
        natural: false,
    });
    assert!(stroke.samples.len() <= MAX_SAMPLES + 8);
}

#[test]
fn several_subpaths_are_one_stroke_with_pen_ups() {
    let stroke = ink(&StrokeInput {
        points: &[],
        d: Some("M0 0 L40 0 M60 30 L100 30"),
        closed: false,
        brush: Brush::Ink,
        hand: &profile(Hand::Clean),
        size: 2.0,
        pressure: &[],
        tilt: &[],
        time_ms: &[],
        seed: "d",
        natural: false,
    });
    assert_eq!(stroke.samples.iter().filter(|s| s.width == 0.0).count(), 2);
    assert!((stroke.length() - 80.0).abs() < 1e-3);
    assert_eq!(stroke.segments(0.0).len(), 2);
    let polygon = stroke.outline_polygon();
    assert_eq!(wound(&polygon, [50.0, 15.0]), 0);
    assert_ne!(wound(&polygon, [20.0, 0.1]), 0);
    assert_ne!(wound(&polygon, [80.0, 30.1]), 0);
    assert!(stroke.samples.windows(2).all(|w| w[0].t <= w[1].t));
}

#[test]
fn five_hundred_strokes_are_quick() {
    let _guard = PERF_LOCK.lock().unwrap();
    let hand = profile(Hand::Sketch);
    let points: Vec<Vec<[f32; 2]>> = (0..500)
        .map(|i| {
            (0..8)
                .map(|k| [k as f32 * 42.0, (i as f32 + k as f32 * 1.3).sin() * 40.0])
                .collect()
        })
        .collect();
    let start = std::time::Instant::now();
    let samples: usize = points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            draw(p, Brush::Ink, &hand, 4.0, false, &i.to_string())
                .samples
                .len()
        })
        .sum();
    let took = start.elapsed();
    println!("500 strokes, {samples} samples: {took:?}");
    assert!(samples > 80_000);
    // Release builds take about a twentieth of this.
    assert!(took.as_millis() < if cfg!(debug_assertions) { 4_000 } else { 100 });
}

#[test]
fn five_hundred_dense_recordings_fit_quickly_in_release() {
    if cfg!(debug_assertions) {
        return;
    }
    let _guard = PERF_LOCK.lock().unwrap();
    let recordings: Vec<Vec<[f32; 2]>> = (0..500)
        .map(|i| {
            (0..200)
                .map(|k| {
                    let x = k as f32 * 1.5;
                    [x, 35.0 * (x * 0.025 + i as f32 * 0.1).sin()]
                })
                .collect()
        })
        .collect();
    let start = std::time::Instant::now();
    let fitted: usize = recordings
        .iter()
        .map(|p| {
            let f = fit::fit(std::hint::black_box(p), false, fit::Mode::Recorded);
            std::hint::black_box(fit::resample(&f, 4.0, MAX_SAMPLES))
                .p
                .len()
        })
        .sum();
    let elapsed = start.elapsed();
    println!("500 dense recordings (200 inputs each), {fitted} fitted samples: {elapsed:?}");
    assert!(elapsed.as_millis() < 100, "dense fit took {elapsed:?}");
}

// ---- pictures ----

struct Svg(String, bool);

impl Svg {
    fn new(w: u32, h: u32) -> Self {
        Self::on(w, h, "#fbf8f1", false)
    }

    fn on(w: u32, h: u32, paper: &str, dark: bool) -> Self {
        Svg(
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><defs><filter id="grain" x="-5%" y="-5%" width="110%" height="110%"><feTurbulence type="fractalNoise" baseFrequency="0.8" numOctaves="2" seed="3"/><feColorMatrix values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 -0.9 1.15"/><feComposite in="SourceGraphic" operator="in"/></filter></defs><rect width="{w}" height="{h}" fill="{paper}"/>"##
            ),
            dark,
        )
    }

    fn polygons(
        &mut self,
        polygons: &[Vec<[f32; 2]>],
        color: &str,
        opacity: f32,
        blend: Blend,
        grain: bool,
    ) {
        let mut d = String::new();
        for p in polygons {
            for (i, q) in p.iter().enumerate() {
                let _ = write!(
                    d,
                    "{}{:.2} {:.2}",
                    if i == 0 { "M" } else { "L" },
                    q[0],
                    q[1]
                );
            }
            d.push('Z');
        }
        let blend = match blend {
            Blend::Over => "",
            Blend::Multiply => "style=\"mix-blend-mode:multiply\"",
            Blend::Screen => "style=\"mix-blend-mode:screen\"",
        };
        let filter = if grain { "filter=\"url(#grain)\"" } else { "" };
        let _ = write!(
            self.0,
            r#"<path d="{d}" fill="{color}" opacity="{opacity}" {blend} {filter}/>"#
        );
    }

    fn strokes(&mut self, strokes: &[InkStroke], brush: Brush, color: &str) {
        let look = look(brush);
        // Opacity is applied once per stroke, not once for a whole fill: separate
        // marker passes naturally build colour where the hand goes over them.
        for stroke in strokes {
            self.polygons(
                &[stroke.outline_polygon()],
                color,
                look.opacity,
                look.blend_on(self.1),
                look.grain > 0.3,
            );
        }
    }

    /// As the app paints it: capsules from `segments`.
    fn capsules(&mut self, strokes: &[InkStroke], brush: Brush, color: &str) {
        let look = look(brush);
        let _ = write!(
            self.0,
            r#"<g stroke="{color}" fill="none" stroke-linecap="round" stroke-linejoin="round" opacity="{}">"#,
            look.opacity
        );
        for g in strokes.iter().flat_map(|s| s.segments(0.0)) {
            let points: Vec<String> = g
                .points
                .iter()
                .map(|p| format!("{:.2},{:.2}", p[0], p[1]))
                .collect();
            let _ = write!(
                self.0,
                r#"<polyline points="{}" stroke-width="{:.2}"/>"#,
                points.join(" "),
                g.width
            );
        }
        self.0.push_str("</g>");
    }

    fn text(&mut self, x: f32, y: f32, text: &str, size: f32, hand: Hand, color: &str) {
        let l = letter(text, size);
        let strokes: Vec<InkStroke> = l
            .strokes
            .iter()
            .enumerate()
            .map(|(i, s)| lettered(&s.d, l.pen, hand, &format!("{text}{i}")))
            .collect();
        let _ = write!(self.0, r#"<g transform="translate({x} {y})">"#);
        self.strokes(&strokes, Brush::Ink, color);
        self.0.push_str("</g>");
    }

    fn save(mut self, name: &str) {
        self.0.push_str("</svg>");
        let dir = std::env::var("INK_PROOF_DIR").unwrap_or_else(|_| "target/ink-proof".into());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/{name}.svg"), self.0).unwrap();
    }
}

fn lettered(d: &str, pen: f32, hand: Hand, seed: &str) -> InkStroke {
    ink(&StrokeInput {
        points: &[],
        d: Some(d),
        closed: false,
        brush: Brush::Ink,
        hand: &profile(hand),
        size: pen,
        pressure: &[],
        tilt: &[],
        time_ms: &[],
        seed,
        natural: false,
    })
}

const INKY: &str = "#2b2320";
const HANDS: [Hand; 4] = [Hand::Clean, Hand::Careful, Hand::Sketch, Hand::Loose];

fn at(points: &[[f32; 2]], x: f32, y: f32) -> Vec<[f32; 2]> {
    points.iter().map(|p| [p[0] + x, p[1] + y]).collect()
}

#[test]
#[ignore = "writes pictures"]
fn pictures() {
    brushes();
    shapes();
    alphabet();
    dark();
    old_fox();
    staged_fox();
}

fn dark() {
    let mut svg = Svg::on(1200, 660, "#22242e", true);
    svg.text(
        35.0,
        20.0,
        "Dark paper: brushes, hatching, čćžšđ",
        38.0,
        Hand::Careful,
        "#ede9f2",
    );
    let wave = [
        [0.0, 30.0],
        [45.0, 5.0],
        [95.0, 16.0],
        [145.0, 42.0],
        [195.0, 38.0],
        [245.0, 12.0],
        [300.0, 15.0],
    ];
    for (i, &brush) in Brush::ALL.iter().enumerate() {
        let y = 110.0 + i as f32 * 88.0;
        let color = match brush {
            Brush::Marker => "#f3a15a",
            Brush::Highlighter => "#f2d13d",
            _ => "#e4e0ea",
        };
        svg.text(35.0, y, brush.name(), 26.0, Hand::Careful, "#ddd9e4");
        for (k, &hand) in HANDS.iter().enumerate() {
            let points: Vec<_> = wave
                .iter()
                .map(|p| [p[0] * 0.72 + 170.0 + k as f32 * 245.0, p[1] + y])
                .collect();
            let stroke = draw(
                &points,
                brush,
                &profile(hand),
                if i < 2 { 4.0 } else { 10.0 },
                false,
                &format!("dark-{i}-{k}"),
            );
            svg.strokes(&[stroke], brush, color);
        }
    }
    let area = [[40.0, 570.0], [260.0, 570.0], [260.0, 625.0], [40.0, 625.0]];
    let passes: Vec<_> = hatch(&area, &Hatch::marker(12.0), "dark-fill")
        .iter()
        .enumerate()
        .map(|(i, line)| {
            draw(
                line,
                Brush::Marker,
                &fill_hand(&profile(Hand::Sketch)),
                12.0,
                false,
                &format!("dark-fill-{i}"),
            )
        })
        .collect();
    svg.strokes(&passes, Brush::Marker, "#f3a15a");
    svg.text(
        310.0,
        565.0,
        "The quick brown fox  •  ČĆŽŠĐ",
        35.0,
        Hand::Sketch,
        "#ede9f2",
    );
    svg.save("dark");
}

fn brushes() {
    let mut svg = Svg::new(1500, 900);
    let wave = [
        [0.0, 55.0],
        [28.0, 30.0],
        [65.0, 18.0],
        [100.0, 26.0],
        [145.0, 52.0],
        [180.0, 57.0],
        [220.0, 37.0],
        [250.0, 32.0],
    ];
    let zigzag = [
        [0.0, 120.0],
        [40.0, 80.0],
        [70.0, 125.0],
        [110.0, 82.0],
        [150.0, 124.0],
    ];
    let curl = [
        [175.0, 130.0],
        [200.0, 90.0],
        [235.0, 84.0],
        [248.0, 108.0],
        [225.0, 125.0],
        [205.0, 108.0],
        [225.0, 92.0],
        [262.0, 100.0],
    ];
    for (row, &brush) in Brush::ALL.iter().enumerate() {
        let size = match brush {
            Brush::Pencil => 3.0,
            Brush::Ink => 4.5,
            Brush::Brush => 9.0,
            Brush::Marker => 13.0,
            Brush::Highlighter => 18.0,
        };
        for (column, &hand) in HANDS.iter().enumerate() {
            let (x, y) = (60.0 + column as f32 * 360.0, 30.0 + row as f32 * 170.0);
            for (i, points) in [&wave[..], &zigzag, &curl].iter().enumerate() {
                let seed = format!("{row}{column}{i}");
                let s = draw(&at(points, x, y), brush, &profile(hand), size, false, &seed);
                let color = match brush {
                    Brush::Marker => "#e9772c",
                    Brush::Highlighter => "#f5c518",
                    Brush::Pencil => "#55565e",
                    _ => INKY,
                };
                if row == 0 && column % 2 == 1 {
                    svg.capsules(&[s], brush, color);
                } else {
                    svg.strokes(&[s], brush, color);
                }
            }
        }
    }
    svg.save("brushes");
}

fn shapes() {
    let mut svg = Svg::new(1500, 1000);
    for (column, &hand) in HANDS.iter().enumerate() {
        let x = 40.0 + column as f32 * 365.0;
        let kinds = [
            (Shape::Rect, 0.0),
            (Shape::Rect, 16.0),
            (Shape::Ellipse, 0.0),
            (Shape::Diamond, 0.0),
        ];
        for (i, (shape, radius)) in kinds.into_iter().enumerate() {
            let (w, h) = (140.0, 78.0);
            let (x, y) = (x + (i % 2) as f32 * 175.0, 40.0 + (i / 2) as f32 * 115.0);
            let lines: Vec<Vec<[f32; 2]>> = outline(shape, w, h, radius)
                .iter()
                .map(|l| at(l, x, y))
                .collect();
            let fills = [Some("#ffd9a8"), Some("#b9d7ff"), Some("#cbeecf"), None];
            if let Some(color) = fills[i] {
                let area = match shape {
                    Shape::Rect => at(&[[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]], x, y),
                    _ => lines.concat(),
                };
                let passes: Vec<InkStroke> = hatch(
                    &area,
                    &Hatch::marker(marker_size(&area).min(10.0)),
                    &format!("f{i}{column}"),
                )
                .iter()
                .enumerate()
                .map(|(k, l)| {
                    draw(
                        l,
                        Brush::Marker,
                        &fill_hand(&profile(hand)),
                        10.0,
                        false,
                        &format!("{k}{column}"),
                    )
                })
                .collect();
                svg.strokes(&passes, Brush::Marker, color);
            }
            let strokes: Vec<InkStroke> = lines
                .iter()
                .enumerate()
                .map(|(k, l)| {
                    draw(
                        l,
                        Brush::Ink,
                        &profile(hand),
                        2.6,
                        false,
                        &format!("s{i}{k}{column}"),
                    )
                })
                .collect();
            svg.strokes(&strokes, Brush::Ink, "#2f3a66");
        }
    }
    // Arrowheads.
    for (i, &style) in Arrowhead::ALL.iter().enumerate() {
        for (row, hand) in [Hand::Clean, Hand::Sketch].into_iter().enumerate() {
            let (x, y) = (50.0 + i as f32 * 180.0, 320.0 + row as f32 * 55.0);
            let (from, tip) = ([x, y + 20.0], [x + 120.0, y]);
            let head = arrowhead(tip, from, style, 17.0);
            let shaft = [
                from,
                [x + 60.0, y + 4.0],
                super::outline::shorten(tip, [x + 60.0, y + 4.0], head.inset),
            ];
            let mut strokes = vec![draw(
                &shaft,
                Brush::Ink,
                &HandProfile {
                    overshoot: 0.0,
                    ..profile(hand)
                },
                2.6,
                false,
                &format!("a{i}"),
            )];
            strokes.extend(head.strokes.iter().enumerate().map(|(k, l)| {
                draw(
                    l,
                    Brush::Ink,
                    &profile(hand),
                    2.6,
                    false,
                    &format!("h{i}{k}"),
                )
            }));
            svg.strokes(&strokes, Brush::Ink, INKY);
            if let Some(fill) = head.fill {
                svg.polygons(&[fill], INKY, 1.0, Blend::Over, false);
            }
        }
    }
    // Fills.
    let blob = region(
        &[
            [0.0, 90.0],
            [60.0, 10.0],
            [170.0, 40.0],
            [250.0, 5.0],
            [290.0, 130.0],
            [190.0, 120.0],
            [120.0, 200.0],
            [20.0, 170.0],
        ],
        None,
    )
    .remove(0);
    let ring = vec![[0.0, 0.0], [240.0, 0.0], [240.0, 190.0], [0.0, 190.0]];
    let hole = vec![[80.0, 60.0], [160.0, 60.0], [160.0, 130.0], [80.0, 130.0]];
    let cases = [
        (
            blob.clone(),
            Hatch::marker(14.0),
            Brush::Marker,
            14.0,
            "#e9772c",
        ),
        (
            blob.clone(),
            Hatch {
                spacing: 9.0,
                ..Hatch::marker(3.0)
            },
            Brush::Pencil,
            3.0,
            "#6b6c75",
        ),
        (blob.clone(), Hatch::pen(2.2), Brush::Ink, 2.2, INKY),
        (
            blob.clone(),
            Hatch {
                style: HatchStyle::Cross,
                ..Hatch::pen(1.8)
            },
            Brush::Ink,
            1.8,
            INKY,
        ),
        (
            ring.clone(),
            Hatch {
                holes: vec![hole.clone()],
                angle: -30.0,
                ..Hatch::marker(12.0)
            },
            Brush::Marker,
            12.0,
            "#2f9e44",
        ),
        (
            ring.clone(),
            Hatch {
                holes: vec![hole],
                ..Hatch::pen(2.0)
            },
            Brush::Ink,
            2.0,
            "#5541bf",
        ),
        (
            blob.clone(),
            Hatch {
                spacing: 20.0,
                ..Hatch::marker(18.0)
            },
            Brush::Highlighter,
            18.0,
            "#f5c518",
        ),
        (
            blob.clone(),
            Hatch {
                spacing: 10.0,
                angle: 20.0,
                ..Hatch::marker(8.0)
            },
            Brush::Brush,
            8.0,
            "#1971c2",
        ),
    ];
    for (i, (area, options, brush, size, color)) in cases.iter().enumerate() {
        let (x, y) = (
            40.0 + (i % 4) as f32 * 365.0,
            460.0 + (i / 4) as f32 * 270.0,
        );
        let area = at(area, x, y);
        let options = Hatch {
            holes: options.holes.iter().map(|h| at(h, x, y)).collect(),
            ..options.clone()
        };
        let passes: Vec<InkStroke> = hatch(&area, &options, &format!("c{i}"))
            .iter()
            .enumerate()
            .map(|(k, l)| {
                draw(
                    l,
                    *brush,
                    &fill_hand(&profile(Hand::Sketch)),
                    *size,
                    false,
                    &format!("{i}-{k}"),
                )
            })
            .collect();
        svg.strokes(&passes, *brush, color);
        let edge = draw(&area, Brush::Ink, &profile(Hand::Clean), 1.0, true, "edge");
        svg.strokes(&[edge], Brush::Ink, "#b5b2bd");
    }
    svg.save("shapes");
}

fn alphabet() {
    let mut svg = Svg::new(1500, 1080);
    let lines = [
        "abcdefghijklmnopqrstuvwxyz",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "0123456789 .,:;!? '\" ()[]{} /\\| -_+= *#@&%^~`<>$",
        "čćžšđ ČĆŽŠĐ áàâäãåæçéèêëíìîïñóòôöõøœßúùûü ąęłńśźż ďťľ ğış",
        "→ ← ↑ ↓ ↔ ⇒ – — … “quoted” „low“ «g» € £ ° × ÷ ± ≤ ≥ ≠ ✓ ✗ • ½",
    ];
    for (i, line) in lines.iter().enumerate() {
        svg.text(
            30.0,
            10.0 + i as f32 * 62.0,
            line,
            46.0,
            Hand::Careful,
            INKY,
        );
    }
    let pangrams = "The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs!\nGojazni đačić s biciklom drži hmelj i finu vatu u džepu nošnje. ČĆŽŠĐ";
    svg.text(30.0, 330.0, pangrams, 30.0, Hand::Careful, "#2f3a66");
    svg.text(30.0, 430.0, pangrams, 18.0, Hand::Careful, INKY);
    svg.text(
        30.0,
        490.0,
        "rename to Orders?   Client   API   Queue   Worker   retry",
        40.0,
        Hand::Sketch,
        "#d6336c",
    );
    svg.text(
        30.0,
        560.0,
        "TODO: idempotency key  (see retry.rs:42)  AV To We LT WAVE 1,024 x 768",
        30.0,
        Hand::Sketch,
        "#5541bf",
    );
    // The mock's lettering sizes, and large.
    svg.text(30.0, 620.0, "Checkout API", 120.0, Hand::Sketch, INKY);
    svg.text(760.0, 620.0, "Řehoř & Žofia", 100.0, Hand::Loose, "#2b8a4a");
    // Points instead of paths, as plain freehand elements would store them.
    let l = letter("Written from points: agkmRS&8@", 44.0);
    let strokes: Vec<InkStroke> = l
        .strokes
        .iter()
        .enumerate()
        .map(|(i, s)| {
            draw(
                &at(&s.points, 30.0, 790.0),
                Brush::Ink,
                &profile(Hand::Careful),
                l.pen,
                false,
                &format!("p{i}"),
            )
        })
        .collect();
    svg.strokes(&strokes, Brush::Ink, INKY);
    svg.text(
        30.0,
        870.0,
        "Clean hand: exact, uniform width. 漢",
        44.0,
        Hand::Clean,
        INKY,
    );
    svg.text(
        30.0,
        950.0,
        "small print at eleven pixels: the five boxing wizards jump quickly, 0123456789",
        11.0,
        Hand::Careful,
        INKY,
    );
    svg.text(
        30.0,
        980.0,
        "fourteen pixels: the five boxing wizards jump quickly, 0123456789 (čćžšđ)",
        14.0,
        Hand::Careful,
        INKY,
    );
    svg.save("alphabet");
}

fn old_fox() {
    let mut svg = Svg::new(1200, 800);
    for (id, stroke) in old() {
        let body = id.contains("tail") || id == "body" || id == "back-curve";
        svg.strokes(
            &[stroke],
            Brush::Ink,
            if body { "#c25a16" } else { "#3b2314" },
        );
    }
    svg.save("fox-old");
}

fn paint(svg: &mut Svg, drawn: &[Drawn]) {
    let mut i = 0;
    while i < drawn.len() {
        let mut j = i;
        while j < drawn.len() && drawn[j].layer == drawn[i].layer {
            j += 1;
        }
        let strokes: Vec<InkStroke> = drawn[i..j].iter().map(|d| d.stroke.clone()).collect();
        svg.strokes(&strokes, drawn[i].brush, &drawn[i].color);
        i = j;
    }
}

fn staged_fox() {
    let drawn = staged();
    let time = replay(&drawn, Some(18.0));
    let mut svg = Svg::new(1200, 800);
    paint(&mut svg, &drawn);
    svg.save("fox");
    // Four moments, half size, with the pen.
    let mut svg = Svg::new(1200, 800);
    for (k, t) in [2.2f32, 6.5, 11.0, 15.5].into_iter().enumerate() {
        let pose = time.at(t);
        let mut shown: Vec<Drawn> = Vec::new();
        for (i, d) in drawn.iter().enumerate() {
            let stroke = if i < pose.finished {
                d.stroke.clone()
            } else if let Some(c) = pose.current.filter(|c| c.stroke == i) {
                d.stroke.slice(c.time)
            } else {
                continue;
            };
            shown.push(Drawn {
                stroke,
                color: d.color.clone(),
                group: d.group.clone(),
                layer: d.layer.clone(),
                ..*d
            });
        }
        let _ = write!(
            svg.0,
            r#"<g transform="translate({} {}) scale(0.5)">"#,
            (k % 2) * 600,
            (k / 2) * 400
        );
        paint(&mut svg, &shown);
        let (x, y) = (pose.x + 2.0 * pose.lift, pose.y - 9.0 * pose.lift);
        let _ = write!(
            svg.0,
            r##"<g transform="translate({x} {y}) rotate({})"><path d="M0 0L20 -6L20 6Z" fill="#eacb9e"/><rect x="20" y="-6" width="120" height="12" fill="#3b4866"/></g></g>"##,
            pose.angle.to_degrees()
        );
    }
    svg.save("fox-moments");
}

/// Tilt widens the round nibs of a pencil where the pen leans, and changes nothing otherwise.
#[test]
fn tilt_widens_a_pencil_only_where_the_pen_leans() {
    let points: Vec<[f32; 2]> = (0..40).map(|i| [i as f32 * 6.0, 0.0]).collect();
    let widths = |brush: Brush, tilt: &[[f32; 2]]| -> Vec<f32> {
        let hand = profile(Hand::Clean);
        let stroke = ink(&StrokeInput {
            points: &points,
            d: None,
            closed: false,
            brush,
            hand: &hand,
            size: 4.0,
            pressure: &[],
            tilt,
            time_ms: &[],
            seed: "tilt",
            natural: false,
        });
        stroke.samples.iter().map(|s| s.width).collect()
    };
    let plain = widths(Brush::Pencil, &[]);
    assert!(!plain.is_empty());
    assert_eq!(
        widths(Brush::Pencil, &[[0.0, 0.0]; 40]),
        plain,
        "an upright pen is the same as no tilt"
    );
    let leaning = widths(Brush::Pencil, &[[0.6, 0.8]; 40]);
    assert_eq!(leaning.len(), plain.len());
    for (w, base) in leaning.iter().zip(&plain) {
        // A lean of 1 (the magnitude of 0.6 and 0.8 is exactly 1) widens the pencil by 35 per cent.
        assert!((w / base - 1.35).abs() < 1e-4, "{w} against {base}");
    }
    assert_eq!(
        widths(Brush::Ink, &[[0.6, 0.8]; 40]),
        widths(Brush::Ink, &[]),
        "the ink nib keeps its width"
    );
    assert_eq!(
        widths(Brush::Pencil, &[[0.6, 0.8]; 3]),
        plain,
        "a tilt that does not match the points is ignored"
    );
}
