//! The "My hand" calibration: six prompts drawn with the pen, then the measured hand next to Sketch.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::ink;
use crate::render::{self, RenderContext};
use crate::scene::{Document, Element, Hand, Viewport};
use rune::tok::type_;
use rune::{El, el, row, text};

/// Where the preview's fox and sentence sit, below the card.
const FOX_TOP: f32 = 250.0;
const WORD_TOP: f32 = 450.0;

/// The fox outline, in a box of about 280 by 170 points.
const FOX: [[f32; 2]; 18] = [
    [30.0, 95.0],
    [60.0, 70.0],
    [80.0, 40.0],
    [100.0, 62.0],
    [120.0, 50.0],
    [140.0, 55.0],
    [170.0, 40.0],
    [195.0, 30.0],
    [215.0, 60.0],
    [250.0, 80.0],
    [262.0, 110.0],
    [240.0, 150.0],
    [200.0, 160.0],
    [160.0, 155.0],
    [120.0, 165.0],
    [70.0, 150.0],
    [40.0, 125.0],
    [30.0, 95.0],
];

pub(super) fn view(mut root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let viewport = Viewport::default();
    let mut context = RenderContext::new(&viewport, [w, h], p.dark, &s.assets);
    context.mine = s.calibration.profile.as_ref().or(s.mine_hand.as_ref());
    let measured = s.calibration.profile.is_some();
    let doc = if measured {
        preview_document(w)
    } else {
        capture_document(s)
    };
    let card = if measured {
        preview_card(s, w, p)
    } else {
        capture_card(s, w, p)
    };
    root = root.child(
        el().key("calibrate-stage")
            .absolute(0.0, 0.0)
            .size(w, h)
            .fill(p.panel)
            .on_press(|_: &mut AppState| {})
            .on_drag(|s: &mut AppState, d, tx| s.drag(d, tx.mods())),
    );
    root = root.child(render::document(
        el().key("calibrate-ink").absolute(0.0, 0.0).size(w, h),
        &doc,
        &context,
    ));
    if measured {
        let half = (w / 2.0).max(300.0);
        for (label, x) in [("Sketch", 40.0), ("Your hand", half + 20.0)] {
            root = root.child(el().absolute(x, FOX_TOP - 30.0).child(small(p, label)));
        }
    }
    root.child(card)
}

fn capture_card(s: &AppState, w: f32, p: &Palette) -> El {
    let step = s.calibration.step;
    let prompt = s.calibration.prompt().unwrap_or("nothing");
    panel(p)
        .key("calibrate-card")
        .absolute(24.0, 24.0)
        .w((w - 48.0).min(560.0))
        .padding(22.0)
        .gap(11.0)
        .child(small(p, format!("TEACH OPENDRAW YOUR HAND · {} OF 6", step + 1)))
        .child(title(p, format!("Draw {prompt}")))
        .child(note(
            p,
            "Use the pen inside this window. Each stroke is recorded with its timing; draw it the way you normally would.",
        ))
        .child(
            row()
                .gap(8.0)
                .child(
                    button(p, "Cancel", false)
                        .key("calibrate-cancel")
                        .on_press(|s: &mut AppState| s.close_calibration()),
                )
                .child(
                    button(p, "Start over", false)
                        .key("calibrate-restart")
                        .on_press(|s: &mut AppState| s.retry_calibration()),
                ),
        )
}

fn preview_card(s: &AppState, w: f32, p: &Palette) -> El {
    let mut card = panel(p)
        .key("calibrate-card")
        .absolute(24.0, 24.0)
        .w((w - 48.0).min(560.0))
        .padding(22.0)
        .gap(11.0)
        .child(small(p, "YOUR HAND"))
        .child(title(p, "Sketch on the left, your hand on the right"))
        .child(note(
            p,
            "Saved, your hand draws with Mine. It is kept as hand.json in your OpenDraw config folder.",
        ));
    if let Some(error) = &s.error {
        card = card.child(text(error.clone()).wrap().font(type_::LABEL).color(p.ink));
    }
    card.child(
        row()
            .gap(8.0)
            .child(
                button(p, "Cancel", false)
                    .key("calibrate-cancel")
                    .on_press(|s: &mut AppState| s.close_calibration()),
            )
            .child(
                button(p, "Try again", false)
                    .key("calibrate-restart")
                    .on_press(|s: &mut AppState| s.retry_calibration()),
            )
            .child(
                button(p, "Save", true)
                    .key("calibrate-save")
                    .on_press(|s: &mut AppState| s.save_calibration()),
            ),
    )
}

/// An instruction line that wraps inside its card instead of running past it.
fn note(p: &Palette, s: &str) -> El {
    text(s.to_owned()).wrap().font(type_::LABEL).color(p.muted)
}

/// The strokes recorded so far, as they were drawn, in window points.
fn capture_document(s: &AppState) -> Document {
    let mut doc = Document::default();
    let live = s.calibration.current().into_iter();
    for stroke in s.calibration.strokes.iter().chain(live) {
        if stroke.points.len() >= 2 {
            doc.elements.push(ink_element(
                &stroke.points,
                &stroke.time_ms,
                Hand::Clean,
                0.0,
                0.0,
                2.5,
                false,
            ));
        }
    }
    doc
}

/// A fox and the sample sentence, drawn in Sketch on the left and in the measured hand on the right.
fn preview_document(w: f32) -> Document {
    let mut doc = Document::default();
    let half = (w / 2.0).max(300.0);
    for (hand, x) in [(Hand::Sketch, 40.0), (Hand::Mine, half + 20.0)] {
        doc.elements
            .push(ink_element(&FOX, &[], hand, x, FOX_TOP, 2.5, true));
        for stroke in ink::letter("hello there", 34.0).strokes {
            if stroke.points.len() >= 2 {
                doc.elements.push(ink_element(
                    &stroke.points,
                    &[],
                    hand,
                    x,
                    WORD_TOP,
                    2.5,
                    false,
                ));
            }
        }
    }
    doc
}

/// A freehand element at `(x, y)` offset from the given window-space points.
fn ink_element(
    points: &[[f32; 2]],
    time_ms: &[u32],
    hand: Hand,
    x: f32,
    y: f32,
    width: f32,
    closed: bool,
) -> Element {
    let mut low = [f32::INFINITY; 2];
    let mut high = [f32::NEG_INFINITY; 2];
    let placed: Vec<[f32; 2]> = points.iter().map(|p| [p[0] + x, p[1] + y]).collect();
    for p in &placed {
        for k in 0..2 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    // `Element::new` centres its box on the point it is given, so place the corner explicitly.
    let mut e = Element::new("freehand", low[0], low[1]);
    (e.x, e.y) = (low[0], low[1]);
    (e.w, e.h) = (high[0] - low[0], high[1] - low[1]);
    e.points = placed
        .iter()
        .map(|p| [p[0] - low[0], p[1] - low[1]])
        .collect();
    if time_ms.len() == points.len() {
        e.time_ms = time_ms.to_vec();
    }
    e.hand = Some(hand);
    e.closed = closed;
    e.style.stroke_width = width;
    e
}
