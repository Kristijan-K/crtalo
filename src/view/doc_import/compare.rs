//! The side-by-side review (U12): one unit's original beside its converted result, at one shared zoom.
//! The original is a labelled placeholder until a backend renders it; the result is drawn from its element
//! geometry and labelled as a converted preview. Neither is ever labelled as a copy of the other.
use crate::app::AppState;
use crate::app::doc_import::bridge::{Additions, Mode};
use crate::app::doc_import::publish::extent_of;
use crate::view::{Palette, small};
use rune::{Color, El, col, el, row, text};

use super::note;

/// The two panes for the unit `key`, each fitting `width` by `height` at the current zoom.
pub(super) fn panes(s: &AppState, p: &Palette, key: Option<&str>, width: f32, height: f32) -> El {
    let d = &s.doc_import;
    let unit = key.and_then(|k| d.units().iter().find(|u| u.key == k));
    let [ew, eh] = extent_of(unit);
    let shown: Option<&Additions> = key.and_then(|k| {
        let redraw = if d.mode_of(k) == Mode::Redraw {
            d.redrawn.get(k)
        } else {
            None
        };
        redraw.or_else(|| d.automatic.get(k))
    });
    let pane_w = ((width - 12.0) / 2.0).max(120.0);
    let fit = (pane_w / ew).min(height / eh).max(0.01) * d.compare_zoom.clamp(0.25, 4.0);
    let (w, h) = (ew * fit, eh * fit);

    let original = frame(p, w, h, p.wash).key("doc-import-original").child(
        col().w(w).h(h).center().child(note(
            p,
            "The original is not rendered in this build",
            false,
        )),
    );
    let result = match shown {
        Some(additions) => result_frame(p, additions, w, h, fit),
        None => frame(p, w, h, p.panel).child(col().w(w).h(h).center().child(note(
            p,
            "No converted result yet",
            false,
        ))),
    };
    row()
        .w_full()
        .gap(12.0)
        .child(labelled(p, "Original", original))
        .child(labelled(p, "Converted preview", result))
}

fn labelled(p: &Palette, label: &str, body: El) -> El {
    col().gap(4.0).child(small(p, label.to_owned())).child(body)
}

fn frame(p: &Palette, w: f32, h: f32, fill: rune::Color) -> El {
    col().w(w).h(h).radius(3.0).fill(fill).border(1.0, p.border)
}

/// The converted result: each element drawn at its place in the unit's extent. Scenes are outlined only.
fn result_frame(p: &Palette, additions: &Additions, w: f32, h: f32, fit: f32) -> El {
    let mut body = frame(p, w, h, p.panel).key("doc-import-result");
    for e in &additions.elements {
        let (x, y) = (e.x * fit, e.y * fit);
        let (ew, eh) = ((e.w * fit).max(2.0), (e.h * fit).max(2.0));
        let (edge, fill) = if e.kind == "scene" {
            (p.muted, Color::TRANSPARENT)
        } else {
            (p.accent, p.wash)
        };
        body = body.child(
            el().absolute(x, y)
                .size(ew, eh)
                .fill(fill)
                .border(1.0, edge),
        );
        if let Some(label) = e.label.as_deref() {
            body = body.child(
                text(label.to_owned())
                    .font(p.font_label())
                    .color(p.ink)
                    .absolute(x + 4.0, y + 4.0),
            );
        }
    }
    body
}
