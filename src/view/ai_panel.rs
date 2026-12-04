//! The AI panel on the right: mode, prompt, scope and the run's controls.
use super::{Palette, button, panel, small, title};
use crate::ai;
use crate::app::AppState;
use rune::tok::type_;
use rune::{El, Key, col, row, text_input};

pub(super) const PANEL_W: f32 = 270.0;

/// Mounts the panel on `root` when it is open; returns `root` unchanged otherwise.
pub(super) fn panel_view(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    if !s.ai_panel.open {
        return root;
    }
    let mode = s
        .ai_panel
        .mode
        .unwrap_or_else(|| ai::Mode::guess(&s.prompt.text));
    let scope = match s.selected.len() {
        0 if mode == ai::Mode::Tidy => "Whole canvas".to_owned(),
        0 => "Generate near cursor".to_owned(),
        1 => "Selection · 1 object".to_owned(),
        n => format!("Selection · {n} objects"),
    };

    // Two rows keep all four tabs inside the panel at its narrowest size.
    let mut tabs = col().key("ai-modes").gap(4.0).w_full();
    for pair in ai::Mode::ALL.chunks(2) {
        let mut line = row().gap(4.0);
        for candidate in pair.iter().copied() {
            line = line.child(
                button(p, mode_label(candidate), candidate == mode)
                    .key(format!("ai-mode-{}", candidate.name()))
                    .on_press(move |s: &mut AppState| s.ai_panel.mode = Some(candidate)),
            );
        }
        tabs = tabs.child(line);
    }

    let header = row()
        .gap(8.0)
        .child(
            col()
                .gap(2.0)
                .child(small(p, "OPENDRAW  /  AI"))
                .child(title(p, "Draw with AI")),
        )
        .child(
            button(p, "×", false)
                .key("ai-close")
                .on_press(|s: &mut AppState| s.close_ai_panel()),
        );

    let prompt = text_input(&s.prompt, type_::BODY)
        .key("prompt-input")
        .label("AI prompt")
        .on_edit(|s: &mut AppState| &mut s.prompt)
        .on_submit(|s: &mut AppState, tx| s.submit_prompt(tx))
        // Escape closes the panel; the field would otherwise only drop its focus.
        .on_input_key(|s: &mut AppState, ev, _tx| {
            if matches!(ev.key, Key::Escape) {
                s.close_ai_panel();
                true
            } else {
                false
            }
        })
        .placeholder(
            "Describe a diagram, architecture, or UI wireframe…",
            p.muted,
        )
        .caret(p.accent, p.wash)
        .color(p.ink)
        .w_full()
        .h(96.0)
        .padding(10.0)
        .radius(8.0)
        .fill(p.wash);

    let actions = if s.active_session.is_some() {
        row().gap(8.0).child(
            button(p, "Stop", false)
                .key("ai-stop")
                .on_press(|s: &mut AppState| s.cancel_ai()),
        )
    } else {
        row().gap(8.0).child(
            button(p, "Run  ↵", true)
                .key("prompt-run")
                .on_press_tx(|s: &mut AppState, tx| s.submit_prompt(tx)),
        )
    };

    let body = col()
        .key("ai-panel-body")
        .gap(10.0)
        .w_full()
        .child(header)
        .child(tabs)
        .child(small(p, scope))
        .child(prompt)
        .child(actions);

    let x = (w - PANEL_W - 20.0).max(0.0);
    root.child(
        panel(p)
            .key("ai-panel")
            .absolute(x, 130.0)
            .w(PANEL_W)
            .max_h((h - 160.0).max(260.0))
            .padding(14.0)
            .child(body),
    )
}

fn mode_label(mode: ai::Mode) -> &'static str {
    match mode {
        ai::Mode::Draw => "Draw",
        ai::Mode::Annotate => "Annotate",
        ai::Mode::Diagram => "Diagram",
        ai::Mode::Tidy => "Tidy",
    }
}
