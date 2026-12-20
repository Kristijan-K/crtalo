//! The replay bar along the bottom of the window: play, time, pace, a track coloured by stage,
//! a draggable position, and export.
//!
//! Beside the bottom-left view controls the bar is one row of controls over the track. Where the
//! window is too narrow for that, the bar takes the full width and sits above the view controls
//! and the status chip, in two or three rows of controls over the track, so nothing runs past an edge.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Speed};
use crate::scene::Stage;
use crate::scene_plan::Style;
use rune::{Color, Drag, El, Tx, col, el, row};

const BAR_W: f32 = 800.0;
/// A replay that follows scenes also has the Draw and Slides chip, so its bar is wider.
const BAR_W_SCENES: f32 = 980.0;
const PAD: f32 = 12.0;
/// Where the view controls at the bottom left end (zoom, undo, Layers, Projects, Map), so the
/// bar clears them.
const VIEW_CONTROLS_EDGE: f32 = 454.0;
/// The gap kept between a bar beside the view controls and the window's right edge.
const RIGHT_MARGIN: f32 = 20.0;
/// A narrow window: the bar keeps this much clear on each side, at most NARROW_MAX wide.
const NARROW_MARGIN: f32 = 12.0;
const NARROW_MAX: f32 = 900.0;
/// A narrow bar's height: two rows of controls, then the track.
const NARROW_H: f32 = 124.0;
/// A very narrow bar separates speed from holds and pencil so their controls never run together.
const VERY_NARROW_H: f32 = 164.0;
/// A narrow bar's bottom edge sits this far above the window's bottom, clear of the view controls
/// and the status chip, which both end near the bottom edge.
const NARROW_BOTTOM: f32 = 66.0;

pub(super) fn bar(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(bar) = &s.replay_bar else {
        return root;
    };
    let scenes = bar.scene_plan.is_some();
    let wanted = if scenes { BAR_W_SCENES } else { BAR_W };
    // Beside the view controls when there is room for the whole bar to its right; otherwise the
    // narrow form, which never reaches the view controls or the status chip.
    let beside = w >= VIEW_CONTROLS_EDGE + wanted + RIGHT_MARGIN;
    let (x, y, width, narrow_height) = if beside {
        let x = ((w - wanted) / 2.0)
            .max(VIEW_CONTROLS_EDGE)
            .min(w - wanted - RIGHT_MARGIN);
        (x, h - 96.0, wanted, 0.0)
    } else {
        let width = (w - 2.0 * NARROW_MARGIN).clamp(0.0, NARROW_MAX);
        let height = if width < 600.0 {
            VERY_NARROW_H
        } else {
            NARROW_H
        };
        ((w - width) / 2.0, h - NARROW_BOTTOM - height, width, height)
    };
    let track_w = width - 2.0 * PAD;
    let track_x = x + PAD;
    let fraction = if bar.duration > 0.0 {
        (bar.position / bar.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let play = button(p, if bar.playing { "Pause" } else { "Play" }, true)
        .key("replay-play")
        .on_press(|s: &mut AppState| s.toggle_replay());
    let clock_text = small(
        p,
        format!("{} / {}", clock(bar.position), clock(bar.duration)),
    )
    .key("replay-clock");
    let chips = scenes.then(|| style_chips(bar, p));
    // Speed only changes how fast ink is drawn, so the presets are offered in Draw alone.
    let speeds = (bar.style == Style::Draw).then(|| speed_presets(bar, p));
    let hold = if scenes {
        hold_stepper(bar, p)
    } else {
        Vec::new()
    };
    let follow = (scenes && !bar.following).then(|| follow_button(p));
    let show_tip = bar.show_tip;
    let pencil = button(
        p,
        if show_tip { "Pencil on" } else { "Pencil off" },
        show_tip,
    )
    .key("replay-pencil")
    .label(if show_tip {
        "Hide replay pencil"
    } else {
        "Show replay pencil"
    })
    .help("Show or hide the pencil cursor; the drawing animation continues either way.")
    .on_press(move |s: &mut AppState| s.set_replay_show_tip(!show_tip));
    let export = button(p, "Export", false)
        .key("replay-export")
        .label("Export this replay")
        .help("Choose MP4 or GIF, the replay length, theme, crop, output size and the drawn app-window frame. The video redraws the drawing; it does not record your screen.")
        .on_press(|s: &mut AppState| s.open_replay_export());
    let close = button(p, "Close", false)
        .key("replay-close")
        .on_press(|s: &mut AppState| s.close_replay());

    let controls = if beside {
        // One row, in the order the controls have always had.
        let mut line = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(play)
            .child(clock_text);
        line = line.children(chips);
        line = line.children(speeds);
        line = line.children(hold);
        line = line.children(follow);
        line = line.child(pencil);
        line.child(export).child(close)
    } else {
        // Very narrow windows split pace and holds/pencil into separate rows; at wider sizes the
        // compact controls share a second row.
        let mut first = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(play)
            .child(clock_text);
        first = first.children(chips);
        first = first.children(follow);
        let first = first.child(export).child(close);
        if width < 600.0 {
            let second = row().w_full().gap(8.0).center_y().children(speeds);
            let third = row()
                .w_full()
                .gap(8.0)
                .center_y()
                .children(hold)
                .child(pencil);
            col()
                .w_full()
                .gap(8.0)
                .child(first)
                .child(second)
                .child(third)
        } else {
            let mut second = row().w_full().gap(8.0).center_y();
            second = second.children(speeds);
            second = second.children(hold);
            second = second.child(pencil);
            col().w_full().gap(8.0).child(first).child(second)
        }
    };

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

    let frame = panel(p)
        .key("replay-bar")
        .absolute(x, y)
        .w(width)
        .padding(PAD)
        .gap(8.0)
        .child(controls)
        .child(track);
    root.child(if beside {
        frame
    } else {
        frame.h(narrow_height)
    })
}

/// The Pace presets, Draw only: 0.5× to 10×.
fn speed_presets(bar: &crate::app::ReplayBar, p: &Palette) -> El {
    let mut speeds = row().gap(4.0).key("replay-speeds");
    for speed in Speed::ALL {
        speeds = speeds.child(
            button(p, speed_label(speed), speed == bar.speed)
                .key(format!("replay-speed-{}", speed_key(speed)))
                .on_press(move |s: &mut AppState| s.set_replay_speed(speed)),
        );
    }
    speeds
}

/// The hold (Draw) or slide time (Slides) stepper, as its − / value / + buttons.
fn hold_stepper(bar: &crate::app::ReplayBar, p: &Palette) -> Vec<El> {
    let (label, own) = match bar.style {
        Style::Draw => ("Hold", "Reset to each scene's own hold"),
        Style::Slides => ("Slide time", "Reset to each scene's own slide time"),
    };
    let value = bar
        .scene_hold
        .map_or_else(|| "auto".to_owned(), |h| format!("{h:.1}s"));
    vec![
        button(p, "−", false)
            .key("replay-hold-less")
            .label(format!("Shorter {} on every scene", label.to_lowercase()))
            .on_press(|s: &mut AppState| s.step_replay_hold(-1)),
        button(p, format!("{label}: {value}"), bar.scene_hold.is_some())
            .key("replay-hold-reset")
            .label(own)
            .on_press(|s: &mut AppState| s.set_replay_hold(None)),
        button(p, "+", false)
            .key("replay-hold-more")
            .label(format!("Longer {} on every scene", label.to_lowercase()))
            .on_press(|s: &mut AppState| s.step_replay_hold(1)),
    ]
}

/// Takes the camera back to the scenes after the person panned or zoomed.
fn follow_button(p: &Palette) -> El {
    button(p, "Follow", true)
        .key("replay-follow")
        .label("Follow the scenes again")
        .help("The camera stopped following the scenes when you panned or zoomed. Follow takes it back.")
        .on_press(|s: &mut AppState| s.resume_replay_follow())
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
        Speed::Eight => "8×",
        Speed::Ten => "10×",
    }
}

fn speed_key(speed: Speed) -> &'static str {
    match speed {
        Speed::Half => "half",
        Speed::One => "1x",
        Speed::OneHalf => "1_5x",
        Speed::Two => "2x",
        Speed::Four => "4x",
        Speed::Eight => "8x",
        Speed::Ten => "10x",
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
