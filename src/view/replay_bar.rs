//! The replay bar along the bottom of the window: play, time, pace, a track coloured by stage,
//! a draggable position, and export.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Speed};
use crate::scene::Stage;
use crate::scene_plan::Style;
use rune::{Color, Drag, El, Tx, el, row};

const BAR_W: f32 = 680.0;
/// A replay that follows scenes also has the Draw and Slides chip, so its bar is wider.
const BAR_W_SCENES: f32 = 820.0;
const PAD: f32 = 12.0;
/// Where the style panel's right edge is: its left margin plus its width.
const STYLE_EDGE: f32 = 256.0;
/// Where the view controls at the bottom left end (zoom, undo, Layers, Map), so the bar clears them.
const VIEW_CONTROLS_EDGE: f32 = 400.0;

pub(super) fn bar(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(bar) = &s.replay_bar else {
        return root;
    };
    // Centred under the canvas, but never over the style panel or the view controls.
    let wanted = if bar.scene_plan.is_some() {
        BAR_W_SCENES
    } else {
        BAR_W
    };
    let width = wanted.min(w - STYLE_EDGE - 36.0);
    let x = ((w - width) / 2.0)
        .max(VIEW_CONTROLS_EDGE)
        .min(w - width - 20.0);
    let track_w = width - 2.0 * PAD;
    let track_x = x + PAD;
    let fraction = if bar.duration > 0.0 {
        (bar.position / bar.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut controls = row()
        .gap(8.0)
        .center_y()
        .child(
            button(p, if bar.playing { "Pause" } else { "Play" }, true)
                .key("replay-play")
                .on_press(|s: &mut AppState| s.toggle_replay()),
        )
        .child(
            small(
                p,
                format!("{} / {}", clock(bar.position), clock(bar.duration)),
            )
            .key("replay-clock"),
        );
    // Speed only changes how fast ink is drawn, so the presets are offered in Draw alone.
    if bar.scene_plan.is_some() {
        controls = controls.child(style_chips(bar, p));
    }
    if bar.style == Style::Draw {
        let mut speeds = row().gap(4.0).key("replay-speeds");
        for speed in Speed::ALL {
            speeds = speeds.child(
                button(p, speed_label(speed), speed == bar.speed)
                    .key(format!("replay-speed-{}", speed_key(speed)))
                    .on_press(move |s: &mut AppState| s.set_replay_speed(speed)),
            );
        }
        controls = controls.child(speeds);
    }
    if bar.scene_plan.is_some() {
        let (label, own) = match bar.style {
            Style::Draw => ("Hold", "Reset to each scene's own hold"),
            Style::Slides => ("Slide time", "Reset to each scene's own slide time"),
        };
        let value = bar
            .scene_hold
            .map_or_else(|| "auto".to_owned(), |h| format!("{h:.1}s"));
        controls = controls
            .child(
                button(p, "−", false)
                    .key("replay-hold-less")
                    .label(format!("Shorter {} on every scene", label.to_lowercase()))
                    .on_press(|s: &mut AppState| s.step_replay_hold(-1)),
            )
            .child(
                button(p, format!("{label}: {value}"), bar.scene_hold.is_some())
                    .key("replay-hold-reset")
                    .label(own)
                    .on_press(|s: &mut AppState| s.set_replay_hold(None)),
            )
            .child(
                button(p, "+", false)
                    .key("replay-hold-more")
                    .label(format!("Longer {} on every scene", label.to_lowercase()))
                    .on_press(|s: &mut AppState| s.step_replay_hold(1)),
            );
    }
    if bar.scene_plan.is_some() && !bar.following {
        controls = controls.child(
            button(p, "Follow", true)
                .key("replay-follow")
                .label("Follow the scenes again")
                .help("The camera stopped following the scenes when you panned or zoomed. Follow takes it back.")
                .on_press(|s: &mut AppState| s.resume_replay_follow()),
        );
    }
    let controls = controls
        .child(

            button(p, "Export", false)
                .key("replay-export")
                .label("Export this replay")
                .help("Choose MP4 or GIF, the replay length, theme, crop, output size and the drawn app-window frame. The video redraws the drawing; it does not record your screen.")
                .on_press(|s: &mut AppState| s.open_replay_export()),

        )
        .child(
            button(p, "Close", false)
                .key("replay-close")
                .on_press(|s: &mut AppState| s.close_replay()),
        );

    let mut track = el().key("replay-track").w(track_w).h(22.0).on_drag(
        move |s: &mut AppState, d: &mut Drag, _tx: &mut Tx| {
            let f = ((d.x - track_x) / track_w).clamp(0.0, 1.0);
            let duration = s.replay_bar.as_ref().map_or(0.0, |b| b.duration);
            s.seek_replay(f * duration);
        },
    );
    if bar.duration > 0.0 {
        for range in &bar.stages {
            let left = track_w * range.start / bar.duration;
            let len = track_w * (range.end - range.start) / bar.duration;
            track = track.child(
                el().absolute(left, 8.0)
                    .w(len.max(1.0))
                    .h(6.0)
                    .radius(3.0)
                    .fill(stage_colour(range.stage)),
            );
        }
    }
    track = track.child(
        el().key("replay-head")
            .absolute(track_w * fraction - 6.0, 3.0)
            .size(12.0, 16.0)
            .radius(6.0)
            .fill(p.panel)
            .border(2.0, p.accent),
    );

    // A numbered tick on the scrubber where each scene's camera move starts.
    for (index, start) in bar.scene_starts() {
        let left = track_w * start / bar.duration.max(f32::EPSILON);
        track = track.child(
            el().key(format!("replay-scene-tick-{}", index + 1))
                .absolute(left, 0.0)
                .w(2.0)
                .h(22.0)
                .fill(p.accent),
        );
        track = track.child(small(p, (index + 1).to_string()).absolute(left + 4.0, 0.0));
    }

    root.child(
        panel(p)
            .key("replay-bar")
            .absolute(x, h - 96.0)
            .w(width)
            .padding(PAD)
            .gap(8.0)
            .child(controls)
            .child(track),
    )
}

/// Draw or Slides: whether the pen draws each scene, or the finished drawing is shown on slides.
fn style_chips(bar: &crate::app::ReplayBar, p: &Palette) -> El {
    let mut chips = row().gap(4.0).key("replay-style");
    for (style, label, key) in [
        (Style::Draw, "Draw", "replay-style-draw"),
        (Style::Slides, "Slides", "replay-style-slides"),
    ] {
        chips = chips.child(
            button(p, label, bar.style == style)
                .key(key)
                .label(format!("Replay as {}", label.to_lowercase()))
                .help(match style {
                    Style::Draw => "The pen draws each scene, then the camera holds on it.",
                    Style::Slides => {
                        "Each scene shows its finished drawing and stays on screen for its slide time. Nothing is drawn."
                    }
                })
                .on_press(move |s: &mut AppState| s.set_replay_style(style)),
        );
    }
    chips
}

fn speed_label(speed: Speed) -> &'static str {
    match speed {
        Speed::Half => "0.5×",
        Speed::One => "1×",
        Speed::OneHalf => "1.5×",
        Speed::Two => "2×",
        Speed::Four => "4×",
    }
}

fn speed_key(speed: Speed) -> &'static str {
    match speed {
        Speed::Half => "half",
        Speed::One => "1x",
        Speed::OneHalf => "1_5x",
        Speed::Two => "2x",
        Speed::Four => "4x",
    }
}

/// Seconds as m:ss.
fn clock(seconds: f32) -> String {
    let whole = seconds.max(0.0).round() as u32;
    format!("{}:{:02}", whole / 60, whole % 60)
}

fn stage_colour(stage: Stage) -> Color {
    let hex = match stage {
        Stage::Construct => "#9d96b8",
        Stage::Contour => "#5541bf",
        Stage::Detail => "#2f8f83",
        Stage::Colour => "#e0a040",
        Stage::Shade => "#6b6480",
        Stage::Finish => "#3c9d5d",
    };
    rune::color::hex(hex).unwrap()
}
