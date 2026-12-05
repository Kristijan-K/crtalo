//! The replay bar along the bottom of the window: play, time, pace, a track coloured by stage,
//! a draggable position, and export.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Speed};
use crate::scene::Stage;
use rune::{Color, Drag, El, Tx, el, row};

const BAR_W: f32 = 560.0;
const PAD: f32 = 12.0;
/// Where the style panel's right edge is: its left margin plus its width.
const STYLE_EDGE: f32 = 256.0;

pub(super) fn bar(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(bar) = &s.replay_bar else {
        return root;
    };
    // Centred under the canvas, but never over the style panel on the left.
    let width = BAR_W.min(w - STYLE_EDGE - 36.0);
    let x = ((w - width) / 2.0).max(STYLE_EDGE).min(w - width - 20.0);
    let track_w = width - 2.0 * PAD;
    let track_x = x + PAD;
    let fraction = if bar.duration > 0.0 {
        (bar.position / bar.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut speeds = row().gap(4.0);
    for speed in Speed::ALL {
        speeds = speeds.child(
            button(p, speed_label(speed), speed == bar.speed)
                .key(format!("replay-speed-{}", speed_key(speed)))
                .on_press(move |s: &mut AppState| s.set_replay_speed(speed)),
        );
    }
    let controls = row()
        .gap(8.0)
        .center_y()
        .child(
            button(p, if bar.playing { "Pause" } else { "Play" }, true)
                .key("replay-play")
                .on_press(|s: &mut AppState| s.toggle_replay()),
        )
        .child(small(
            p,
            format!("{} / {}", clock(bar.position), clock(bar.duration)),
        ))
        .child(speeds)
        .child(
            button(p, "Window", bar.with_ui)
                .key("replay-ui")
                .label("Draw the app window around the exported MP4")
                .help(
                    "Draw the app's toolbar and panels around the replay in the exported MP4. \
                     This is a drawn frame, not a screen recording; the drawing is replayed, \
                     not captured.",
                )
                .on_press(|s: &mut AppState| s.toggle_replay_ui()),
        )
        .child(
            button(p, "MP4", false)
                .key("replay-export")
                .label("Export the replay as MP4")
                .help("Render the replay as an MP4. The video redraws the drawing; it does not record your screen.")
                .on_press_tx(|s: &mut AppState, tx: &mut Tx| s.export_replay_mp4(tx)),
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

fn speed_label(speed: Speed) -> &'static str {
    match speed {
        Speed::Natural => "Natural",
        Speed::One => "1×",
        Speed::Two => "2×",
    }
}

fn speed_key(speed: Speed) -> &'static str {
    match speed {
        Speed::Natural => "natural",
        Speed::One => "1x",
        Speed::Two => "2x",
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
