//! What a presentation shows on top of its slide: the soft matte around the focused scene, the
//! auto-hiding presenter HUD, and the replay's and hidden-bar hints. The matte is drawn with
//! `canvas`, so it is purely visual and never blocks a click or a drag from reaching the drawing.
use super::{Palette, button, panel, small};
use crate::app::{AppState, HudClock, Modal, click_highlight_button_label};
use crate::scene::{ClickHighlight, PresentControls};
use rune::tok::type_;
use rune::{Color, El, Shape, canvas, col, el, row, text};
use std::time::Instant;

/// The HUD's widest width, height, and how far its bottom sits above the window's bottom edge.
const HUD_WIDTH: f32 = 820.0;
/// The Pages bar holds only the slide navigation and the cycle button, so it is narrower.
const PAGES_WIDTH: f32 = 340.0;
/// The width of the "Presenter bar hidden" hint's panel.
const HIDDEN_HINT_WIDTH: f32 = 300.0;
const HUD_HEIGHT: f32 = 44.0;
const HUD_BOTTOM: f32 = 20.0;
/// The HUD keeps this much clear on each side of a narrow window.
const HUD_MARGIN: f32 = 12.0;
/// Below this width the scene's label leaves the counter, which then shows only "n / m". The
/// fixed controls of the full bar need about 540 px, so the label only ever gets the room that is
/// left over. The Pages bar always shows the label and truncates it.
const HUD_LABEL_MIN: f32 = 680.0;

/// The HUD's width in a window of width w: its widest for the bar shown, or the window less a
/// margin each side.
fn hud_width(w: f32, pages: bool) -> f32 {
    let widest = if pages { PAGES_WIDTH } else { HUD_WIDTH };
    widest.min(w - 2.0 * HUD_MARGIN).max(0.0)
}

/// Four dimming strips around `rect`, plus a subtle border on the scene itself. Everything outside
/// the focused scene fades back so the scene pops; nothing here takes input.
fn matte(rect: [f32; 4], w: f32, h: f32, p: &Palette) -> Option<El> {
    let x0 = rect[0].clamp(0.0, w);
    let y0 = rect[1].clamp(0.0, h);
    let x1 = rect[2].clamp(0.0, w);
    let y1 = rect[3].clamp(0.0, h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let color = Color::BLACK.alpha(if p.dark { 0.55 } else { 0.42 });
    let quad = |a: f32, b: f32, c: f32, d: f32| vec![[a, b], [c, b], [c, d], [a, d]];
    let mut shape = Shape::new()
        .fill(quad(0.0, 0.0, w, y0), color)
        .fill(quad(0.0, y1, w, h), color)
        .fill(quad(0.0, y0, x0, y1), color)
        .fill(quad(x1, y0, w, y1), color);
    // A crisp hairline where the matte meets the scene, so its edge reads cleanly.
    if x1 > x0 && y1 > y0 {
        shape = shape.stroke(
            vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]],
            1.0,
            p.border.alpha(0.7),
        );
    }
    Some(
        canvas(shape)
            .key("present-matte")
            .size(w, h)
            .absolute(0.0, 0.0),
    )
}

/// A HUD button: a glyph or short label, muted (and inert-looking) at an end of the deck, and
/// marked active while it is on, as Play and Loop are.
fn hud_button(
    p: &Palette,
    label: &str,
    key: &str,
    active: bool,
    enabled: bool,
    help: &'static str,
) -> El {
    button(p, label, active)
        .key(key)
        .label(help)
        .help(help)
        .opacity(if enabled { 1.0 } else { 0.4 })
}

/// A line of hint text centred just above where the HUD sits, fading with alpha.
fn hint(p: &Palette, key: &str, text: &str, w: f32, hud_y: f32, alpha: f32) -> El {
    col()
        .key(key)
        .absolute(w / 2.0 - 170.0, hud_y - 36.0)
        .w(340.0)
        .center()
        .opacity(alpha)
        .child(small(p, text))
}

/// The previous-slide button, enabled after the first slide.
fn prev_button(p: &Palette, index: usize) -> El {
    hud_button(p, "◀", "present-prev", false, index > 0, "Previous scene")
        .on_press(|s: &mut AppState| s.present_previous())
}

/// The next-slide button, enabled before the last slide.
fn next_button(p: &Palette, index: usize, count: usize) -> El {
    hud_button(
        p,
        "▶",
        "present-next",
        false,
        index + 1 < count,
        "Next scene",
    )
    .on_press(|s: &mut AppState| s.present_next())
}

/// The counter takes what the fixed controls leave and truncates, so a long scene label can never
/// push the other controls out of the HUD.
fn counter_text(p: &Palette, counter: String) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .center()
        .child(text(counter).font(type_::LABEL).color(p.muted).truncate())
}

/// The ▾ button that moves the presenter bar on to its next mode, the same as H.
fn cycle_button(p: &Palette, controls: PresentControls) -> El {
    let help = match controls {
        PresentControls::Pages => "Hide the presenter bar (H)",
        _ => "Show only slide navigation (H)",
    };
    hud_button(p, "▾", "present-controls", false, true, help)
        .on_press(|s: &mut AppState| s.cycle_present_controls())
}

/// The full presenter bar: slide navigation, play, slide time, Loop, Replay, the cycle button and
/// Exit.
fn full_bar(
    p: &Palette,
    index: usize,
    count: usize,
    counter: String,
    clock: HudClock,
    click_mode: ClickHighlight,
    alpha: f32,
) -> El {
    let playing = clock.auto_advance && !clock.paused && !clock.ended;
    let play_help = if clock.ended {
        "The show has ended"
    } else if !clock.auto_advance {
        "Auto-advance on and play (P)"
    } else if clock.paused {
        "Resume auto-advance (P)"
    } else {
        "Pause auto-advance (P)"
    };
    row()
        .gap(4.0)
        .items_center()
        .px(8.0)
        .py(6.0)
        .w_full()
        .child(prev_button(p, index))
        .child(counter_text(p, counter))
        .child(next_button(p, index, count))
        .child(el().w(1.0).h(18.0).fill(p.border.alpha(alpha)))
        .child(
            hud_button(
                p,
                if playing { "⏸" } else { "⏵" },
                "present-play",
                playing,
                !clock.ended,
                play_help,
            )
            .on_press(|s: &mut AppState| s.toggle_pause()),
        )
        .child(
            hud_button(
                p,
                "−",
                "present-time-less",
                false,
                true,
                "Shorter slide time",
            )
            .on_press(|s: &mut AppState| s.step_slide_time(false)),
        )
        .child(
            // A slide with its own time says so; the − and + then change that slide only.
            col().center().w(96.0).child(
                text(if clock.own_time {
                    format!("{} s · slide", clock.seconds)
                } else {
                    format!("{} s", clock.seconds)
                })
                .font(type_::LABEL)
                .color(if clock.own_time { p.accent } else { p.muted }),
            ),
        )
        .child(
            hud_button(
                p,
                "+",
                "present-time-more",
                false,
                true,
                "Longer slide time",
            )
            .on_press(|s: &mut AppState| s.step_slide_time(true)),
        )
        .child(
            hud_button(
                p,
                "Notes",
                "present-notes-toggle",
                clock.show_notes,
                clock.has_notes,
                "Show or hide speaker notes on this screen; the audience here can see them too (N)",
            )
            .on_press(|s: &mut AppState| s.toggle_present_notes()),
        )
        .child(
            hud_button(
                p,
                "Loop",
                "present-loop",
                clock.looping,
                true,
                "Loop back to the first slide after the last",
            )
            .on_press(|s: &mut AppState| s.toggle_loop()),
        )
        .child(el().w(1.0).h(18.0).fill(p.border.alpha(alpha)))
        .child(
            hud_button(
                p,
                "Replay",
                "present-replay",
                false,
                true,
                "Replay this scene (R)",
            )
            .on_press(|s: &mut AppState| s.replay_slide()),
        )
        .child(
            hud_button(
                p,
                click_highlight_button_label(click_mode),
                "present-click-highlight",
                click_mode != ClickHighlight::Off,
                true,
                "Cycle click highlight mode: Pulse, Glow, Pin, Off (C; Shift+C clears)",
            )
            .on_press(|s: &mut AppState| s.cycle_click_highlight()),
        )
        .child(cycle_button(p, PresentControls::Full))
        .child(
            hud_button(
                p,
                "Exit",
                "present-exit",
                false,
                true,
                "Exit presentation (Esc)",
            )
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.stop_presenting(tx)),
        )
}

/// The Pages presenter bar: only the slide navigation, with the cycle button to bring the full
/// bar back or hide it.
fn pages_bar(p: &Palette, index: usize, count: usize, counter: String, alpha: f32) -> El {
    row()
        .gap(4.0)
        .items_center()
        .px(8.0)
        .py(6.0)
        .w_full()
        .child(prev_button(p, index))
        .child(counter_text(p, counter))
        .child(next_button(p, index, count))
        .child(el().w(1.0).h(18.0).fill(p.border.alpha(alpha)))
        .child(cycle_button(p, PresentControls::Pages))
}

pub(super) fn overlay(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let now = Instant::now();
    let mut root = root;
    if let Some(rect) = s.presented_focus_rect([w, h], now)
        && let Some(matte) = matte(rect, w, h, p)
    {
        root = root.child(matte);
    }
    // Speaker notes: private by default, shown only when the presenter deliberately turned
    // them on for this presentation (N, the HUD Notes button, or the saved default). They are
    // drawn on this screen, so everyone on this screen, the audience included, can see them
    // while they show; they are never part of the slide picture, any export or any recording
    // of the slide, and this card says so where the presenter reads it.
    if s.presenting_notes_shown()
        && let Some(notes) = s.current_slide_notes()
    {
        let notes_w = 360.0_f32.min((w - 24.0).max(120.0));
        root = root.child(
            panel(p)
                .key("present-notes")
                .absolute(12.0, (h - 190.0).max(12.0))
                .w(notes_w)
                .max_h(170.0)
                .child(
                    col()
                        .w_full()
                        .px(12.0)
                        .py(10.0)
                        .gap(4.0)
                        .child(
                            text("Speaker notes · N hides")
                                .font(type_::LABEL)
                                .color(p.accent),
                        )
                        .child(small(p, "Everyone on this screen can see these"))
                        .child(small(p, notes)),
                ),
        );
    }
    let hud_y = h - HUD_HEIGHT - HUD_BOTTOM;
    if s.modal == Modal::Replay {
        root = root.child(hint(
            p,
            "present-hint",
            "Replay · Space pauses · Esc stops",
            w,
            hud_y,
            1.0,
        ));
    } else if let Some(toast) = s.click_toast(now) {
        root = root.child(hint(p, "present-click-toast", toast, w, hud_y, 1.0));
    }
    // The hidden bar's hint sits where the bar was, on a small panel of its own so it reads over
    // any slide. A replay's own hint takes that place while the replay is open.
    if s.modal != Modal::Replay
        && let Some(alpha) = s.hidden_hint_alpha(now)
    {
        let hint_w = HIDDEN_HINT_WIDTH.min(w - 2.0 * HUD_MARGIN).max(0.0);
        root = root.child(
            panel(p)
                .key("present-hidden-hint")
                .absolute((w - hint_w) / 2.0, hud_y)
                .w(hint_w)
                .fill(p.panel.alpha(alpha))
                .border(1.0, p.border.alpha(alpha))
                .child(
                    col().w_full().px(12.0).py(10.0).center().child(
                        text("Presenter bar hidden · H shows it")
                            .font(type_::LABEL)
                            .color(p.muted.alpha(alpha))
                            .truncate(),
                    ),
                ),
        );
    }
    let Some(alpha) = s.hud_alpha(now) else {
        if let Some(presenting) = s.slideshow.as_ref() {
            presenting.hud_rect.set(None);
        }
        return root;
    };
    let Some((index, count, label)) = s.slide_position() else {
        return root;
    };
    let controls = s
        .slideshow
        .as_ref()
        .map_or(PresentControls::Full, |p| p.controls);
    let pages = controls == PresentControls::Pages;
    let hud_w = hud_width(w, pages);
    let hud_x = (w - hud_w) / 2.0;
    if let Some(presenting) = s.slideshow.as_ref() {
        presenting
            .hud_rect
            .set(Some([hud_x, hud_y, hud_x + hud_w, hud_y + HUD_HEIGHT]));
    }
    let counter = match label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        Some(label) if pages || hud_w >= HUD_LABEL_MIN => {
            format!("{} / {} · {}", index + 1, count, label)
        }
        _ => format!("{} / {}", index + 1, count),
    };
    let clock = s.hud_clock(now);
    let counter = match clock {
        Some(c) if c.ended => "End · Esc to exit".to_string(),
        _ => counter,
    };
    let clock = clock.unwrap_or(HudClock {
        auto_advance: false,
        paused: false,
        looping: false,
        ended: false,
        seconds: 5.0,
        own_time: false,
        progress: None,
        show_notes: false,
        has_notes: false,
    });
    let click_mode = s.current_click_highlight();
    let bar = if pages {
        pages_bar(p, index, count, counter, alpha)
    } else {
        full_bar(p, index, count, counter, clock, click_mode, alpha)
    };
    // A thin strip along the HUD's foot shows how much of the slide's time is left. It is part of
    // the HUD, so it is drawn only while the HUD is, and never keeps the window busy by itself.
    let fraction = clock.progress.unwrap_or(0.0);
    let strip = row()
        .w_full()
        .h(2.0)
        .child(el().w(hud_w * fraction).h(2.0).fill(p.accent.alpha(alpha)));
    root.child(
        panel(p)
            .key("present-hud")
            .absolute(hud_x, hud_y)
            .w(hud_w)
            .fill(p.panel.alpha(alpha))
            .border(1.0, p.border.alpha(alpha))
            .child(bar)
            .child(strip),
    )
}
