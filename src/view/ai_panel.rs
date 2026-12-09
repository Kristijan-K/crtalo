//! The AI panel on the right: mode, prompt, scope and the run's controls.
use super::{Palette, button, panel, small, title};
use crate::ai;
use crate::app::{AppState, Job, JobHolder, JobState};
use crate::scene::Stage;
use rune::{El, Key, col, row, text, text_input};

pub(super) const PANEL_W: f32 = 300.0;

pub(super) fn panel_width(w: f32, scale: f32) -> f32 {
    (PANEL_W * scale)
        .round()
        .clamp(232.0, PANEL_W)
        .min((w - 24.0).max(200.0))
}

/// Mounts the panel on `root` when it is open; returns `root` unchanged otherwise.
pub(super) fn panel_view(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    if !s.ai_panel.open {
        return root;
    }
    let panel_w = panel_width(w, p.scale);
    let pad = p.sp(14.0).max(10.0);
    let gap = p.sp(10.0).max(6.0);
    let small_gap = p.sp(8.0).max(4.0);
    let input_pad = p.sp(10.0).max(7.0);
    let prompt_min_h = (96.0 * p.scale).round().max(64.0);
    let prompt_max_h = (160.0 * p.scale).round().max(96.0);
    let follow_min_h = (64.0 * p.scale).round().max(48.0);
    let follow_max_h = (120.0 * p.scale).round().max(72.0);

    let mode = s
        .ai_panel
        .mode
        .unwrap_or_else(|| ai::Mode::guess(&s.prompt.text));
    let local_tidy = mode == ai::Mode::Tidy && s.prompt.text.trim().is_empty();
    let scope = if local_tidy {
        let base = s.scope_name().unwrap_or_else(|| "Whole canvas".to_owned());
        format!("{base} · instant (no AI)")
    } else {
        match s.scope_name() {
            Some(name) if s.region.is_some() => format!("{name} · AI stays inside it"),
            Some(name) => name,
            None if mode == ai::Mode::Tidy => "Whole canvas".to_owned(),
            None => "Generate near cursor".to_owned(),
        }
    };

    // One segmented row: each mode takes an equal share of the panel's width.
    let mut tabs = row()
        .key("ai-modes")
        .gap(p.sp(2.0).max(1.0))
        .w_full()
        .padding(p.sp(3.0).max(2.0))
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash);
    for candidate in ai::Mode::ALL {
        tabs = tabs.child(
            segment(p, mode_label(candidate), candidate == mode)
                .key(format!("ai-mode-{}", candidate.name()))
                .on_press(move |s: &mut AppState| s.set_ai_mode(candidate)),
        );
    }

    let header = row()
        .key("ai-header")
        .gap(small_gap)
        .w_full()
        .items_start()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(small(p, "CRTALO  /  AI"))
                .child(title(p, "Draw with AI")),
        )
        .child(
            button(p, "×", false)
                .key("ai-close")
                .on_press(|s: &mut AppState| s.close_ai_panel()),
        );

    // A multiline prompt scrolls inside a fixed box so it can never cover the buttons below.
    let prompt = col()
        .key("prompt-scroll")
        .w_full()
        .min_h(prompt_min_h)
        .max_h(prompt_max_h)
        .radius(p.sp(8.0).max(6.0))
        .fill(p.wash)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(
            text_input(&s.prompt, p.font_body())
                .key("prompt-input")
                .label("AI prompt")
                .on_edit(|s: &mut AppState| &mut s.prompt)
                .on_submit(|s: &mut AppState, tx| s.submit_prompt(tx))
                // Escape closes the panel; the field would otherwise only drop its focus.
                .on_input_key(close_on_escape)
                .placeholder(mode_placeholder(mode), p.muted)
                .caret(p.accent, p.accent.alpha(0.3))
                .color(p.ink)
                .w_full()
                .min_h(prompt_min_h)
                .padding(input_pad)
                .reveal_caret_on_focus(true),
        );

    // The prompt is always open: a new request waits only for the area it needs, never for the
    // jobs already working. Each job's controls are in the Jobs list below.
    let actions = if local_tidy {
        row().gap(small_gap).flex_wrap().child(
            button(p, "Tidy  ↵", true)
                .key("prompt-run")
                .on_press_tx(|s: &mut AppState, tx| s.submit_prompt(tx)),
        )
    } else if mode == ai::Mode::Tidy {
        row()
            .gap(small_gap)
            .flex_wrap()
            .child(
                button(p, "Run AI  ↵", true)
                    .key("prompt-run")
                    .on_press_tx(|s: &mut AppState, tx| s.submit_prompt(tx)),
            )
            .child(
                button(p, "Tidy (no AI)", false)
                    .key("prompt-tidy-local")
                    .on_press(|s: &mut AppState| {
                        s.tidy_now();
                        s.close_ai_panel();
                    }),
            )
    } else {
        row().gap(small_gap).flex_wrap().child(
            button(p, "Run  ↵", true)
                .key("prompt-run")
                .on_press_tx(|s: &mut AppState, tx| s.submit_prompt(tx)),
        )
    };

    let follow_up = if s.can_follow_up() {
        Some(
            col()
                .key("ai-follow-up")
                .gap(small_gap)
                .w_full()
                .child(small(p, "FOLLOW-UP"))
                .child(
                    col()
                        .key("follow-up-scroll")
                        .w_full()
                        .min_h(follow_min_h)
                        .max_h(follow_max_h)
                        .radius(p.sp(8.0).max(6.0))
                        .fill(p.wash)
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(
                            text_input(&s.ai_panel.follow_up, p.font_body())
                                .key("follow-up-input")
                                .label("Follow-up")
                                .on_edit(|s: &mut AppState| &mut s.ai_panel.follow_up)
                                .on_submit(|s: &mut AppState, tx| s.send_follow_up(tx))
                                .on_input_key(close_on_escape)
                                .placeholder("Ask for a change to this drawing…", p.muted)
                                .caret(p.accent, p.accent.alpha(0.3))
                                .color(p.ink)
                                .w_full()
                                .min_h(follow_min_h)
                                .padding(input_pad)
                                .reveal_caret_on_focus(true),
                        ),
                )
                .child(
                    row().gap(small_gap).child(
                        button(p, "Send  ↵", true)
                            .key("follow-up-send")
                            .on_press_tx(|s: &mut AppState, tx| s.send_follow_up(tx)),
                    ),
                ),
        )
    } else {
        None
    };

    let active_model = s.settings.model.trim();
    let model_label = if active_model.is_empty() {
        "Server default".to_owned()
    } else {
        let base = active_model.split('#').next().unwrap_or(active_model);
        s.models
            .iter()
            .find(|m| m.id == base)
            .map_or_else(|| base.to_owned(), |m| m.name.clone())
    };
    let model_chip = row()
        .key("ai-panel-model")
        .w_full()
        .gap(p.sp(6.0).max(4.0))
        .items_center()
        .px(p.sp(9.0).max(6.0))
        .py(p.sp(5.0).max(3.0))
        .radius(p.sp(7.0).max(5.0))
        .fill(p.wash)
        .border(1.0, p.border)
        .hover_border(p.accent)
        .role("button")
        .label(format!("Model: {model_label}. Change in Settings"))
        .focusable(true)
        .help("Change the AI model in Settings")
        .on_press(|s: &mut AppState| s.open_settings())
        .child(small(p, "MODEL"))
        .child(
            text(model_label)
                .font(p.font_body())
                .color(p.ink)
                .truncate()
                .grow(1.0),
        )
        .child(small(p, "Change ⚙"));

    let mut body = col()
        .key("ai-panel-body")
        .gap(gap)
        .w_full()
        .child(header)
        .child(model_chip)
        .child(tabs)
        .child(small(p, scope));
    if mode == ai::Mode::Tidy {
        body = body.child(
            small(
                p,
                "Beautify opens this panel in Tidy mode: the AI tidies what is on the canvas.",
            )
            .w_full()
            .wrap(),
        );
    }
    let body = body.child(prompt).child(actions);
    let body = match follow_up {
        Some(section) => body.child(section),
        None => body,
    };
    let body = match jobs_section(s, p) {
        Some(run) => body.child(run),
        None => body,
    };

    let x = (w - panel_w - 20.0).max(8.0);
    let top_y = if super::toolbar::placement(w).y >= 60.0 {
        130.0
    } else if s.updates.restart_needed() {
        126.0
    } else {
        78.0
    };
    let bottom_reserve = if minimap_shown {
        20.0 + super::minimap::MINIMAP_H + 12.0
    } else {
        20.0 + 44.0 + 12.0
    };
    let max_h = (h - top_y - bottom_reserve).max(120.0);
    let scroll = col()
        .key("ai-panel-scroll")
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    root.child(
        panel(p)
            .key("ai-panel")
            .absolute(x, top_y)
            .w(panel_w)
            .max_h(max_h)
            .padding(pad)
            .child(scroll),
    )
}

/// The stages of a drawing, in the order the AI works them, with the names a person sees.
const STAGES: [(Stage, &str); 6] = [
    (Stage::Construct, "Construction"),
    (Stage::Contour, "Contour"),
    (Stage::Detail, "Detail"),
    (Stage::Colour, "Colour"),
    (Stage::Shade, "Shade"),
    (Stage::Finish, "Self-check"),
];

/// Where a stage stands in the run: done, the one being drawn, or still waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StageMark {
    Done,
    Current,
    Waiting,
}

/// One row of the stage list: its name, its mark, and how many strokes it has so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StageRow {
    pub(super) label: &'static str,
    pub(super) mark: StageMark,
    pub(super) strokes: usize,
}

/// The stage list for a run. While a run is active the stage before the current one is done;
/// once it has ended, every stage that was reached counts as done.
pub(super) fn stage_rows(run: &crate::app::RunView, active: bool) -> Vec<StageRow> {
    let current = run
        .stage
        .and_then(|stage| STAGES.iter().position(|(s, _)| *s == stage));
    STAGES
        .iter()
        .enumerate()
        .map(|(i, (stage, label))| {
            let mark = match current {
                Some(c) if i < c => StageMark::Done,
                Some(c) if i == c && active => StageMark::Current,
                Some(c) if i == c => StageMark::Done,
                _ => StageMark::Waiting,
            };
            StageRow {
                label,
                mark,
                strokes: run
                    .staged
                    .iter()
                    .filter(|e| e.stage == Some(*stage))
                    .count(),
            }
        })
        .collect()
}

/// The Jobs section: how many AI jobs are working, and one row per job with its controls. None
/// when no job has been started in this window.
fn jobs_section(s: &AppState, p: &Palette) -> Option<El> {
    if s.jobs.is_empty() {
        return None;
    }
    let working = s.working_jobs();
    let heading = match working {
        0 => "AI JOBS".to_owned(),
        1 => "1 AI job working".to_owned(),
        n => format!("{n} AI jobs working"),
    };
    let mut list = col().key("ai-jobs").gap(p.sp(10.0).max(6.0)).w_full();
    for job in &s.jobs {
        list = list.child(job_row(s, job, p));
    }
    Some(
        col()
            .key("ai-run")
            .gap(p.sp(8.0).max(4.0))
            .w_full()
            .child(small(p, heading))
            .child(list),
    )
}

/// One job: its colour, what it was asked, where it stands, and the controls that apply to it.
fn job_row(s: &AppState, job: &Job, p: &Palette) -> El {
    const SPINNER: [&str; 4] = ["◴", "◷", "◶", "◵"];
    let claim = job.claim;
    let colour = rune::color::hex(job.hex()).unwrap_or(p.accent);
    let state = match &job.state {
        JobState::Queued => "Queued".to_owned(),
        JobState::Running => {
            let secs = job.elapsed().unwrap_or_default().as_secs();
            format!("{} {}:{:02}", SPINNER[s.spinner % 4], secs / 60, secs % 60)
        }
        JobState::Done { changed: true, .. } => "✓ Done".to_owned(),
        JobState::Done { changed: false, .. } => "✓ Done · no changes".to_owned(),
        JobState::Failed { .. } => "✕ Failed".to_owned(),
    };
    let stage = if job.running() {
        stage_rows(&job.run, true)
            .into_iter()
            .find(|r| r.mark == StageMark::Current)
            .map(|r| format!(" · {}", r.label))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let mut controls = row().gap(p.sp(6.0).max(4.0)).w_full().flex_wrap();
    if job.running() && job.holder == JobHolder::Run {
        controls = if s.job_paused(claim) {
            controls.child(
                button(p, "Resume", false)
                    .key(format!("job-{claim}-resume"))
                    .on_press(move |s: &mut AppState| s.resume_job(claim)),
            )
        } else {
            controls.child(
                button(p, "Pause", false)
                    .key(format!("job-{claim}-pause"))
                    .on_press(move |s: &mut AppState| s.pause_job(claim)),
            )
        };
        controls = controls.child(
            button(p, "Take over", false)
                .key(format!("job-{claim}-take"))
                .on_press(move |s: &mut AppState| s.take_over_job(claim)),
        );
    }
    controls = if job.working() {
        controls.child(
            button(p, "Stop", false)
                .key(format!("job-{claim}-stop"))
                .on_press(move |s: &mut AppState| s.stop_job(claim)),
        )
    } else {
        controls.child(
            button(p, "Dismiss", false)
                .key(format!("job-{claim}-dismiss"))
                .on_press(move |s: &mut AppState| s.dismiss_job(claim)),
        )
    };
    let mut card = col()
        .key(format!("job-{claim}"))
        .gap(p.sp(6.0).max(4.0))
        .w_full()
        .child(
            row()
                .gap(p.sp(8.0).max(4.0))
                .w_full()
                .items_center()
                .child(rune::el().w(10.0).h(10.0).radius(5.0).fill(colour))
                .child(
                    text(job.label.clone())
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate()
                        .grow(1.0),
                ),
        )
        .child(small(p, format!("{} · {state}{stage}", job.mode_name())));
    if let Some([_, _, w, h]) = job.run.looked {
        card = card.child(small(p, format!("Looked at the canvas · {w:.0}×{h:.0}")));
    }
    if let JobState::Failed { message, .. } = &job.state {
        card = card.child(small(p, message.clone()).w_full().wrap());
    }
    card.child(controls)
}

/// Escape closes the panel; the field would otherwise only drop its focus.
/// Shift+Escape stops the newest working AI job without closing the panel.
fn close_on_escape(s: &mut AppState, ev: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    if !matches!(ev.key, Key::Escape) {
        return false;
    }
    if ev.mods.shift && !ev.mods.alt && !ev.mods.ctrl && !ev.mods.cmd {
        if s.working_jobs() > 0 {
            s.stop_newest_job();
        }
        return true;
    }
    s.close_ai_panel();
    true
}

/// One mode of the segmented control: the chosen one is raised on the panel's colour.
fn segment(p: &Palette, label: &str, active: bool) -> El {
    col()
        .grow(1.0)
        .center()
        .py(p.sp(5.0).max(3.0))
        .radius(p.sp(6.0).max(4.0))
        .fill(if active {
            p.panel
        } else {
            rune::Color::TRANSPARENT
        })
        .role("button")
        .label(label)
        .focusable(true)
        .child(
            text(label)
                .font(p.font_label())
                .color(if active { p.ink } else { p.muted }),
        )
}

/// The placeholder an empty prompt shows, which also says what its mode does.
fn mode_placeholder(mode: ai::Mode) -> &'static str {
    match mode {
        ai::Mode::Draw => "Describe what to draw…",
        ai::Mode::Annotate => "Describe labels, callouts, or pins to add…",
        ai::Mode::Diagram => "Describe a diagram, architecture, or UI wireframe…",
        ai::Mode::Tidy => "Leave blank for instant Tidy (no AI), or describe AI clean-up…",
    }
}

fn mode_label(mode: ai::Mode) -> &'static str {
    match mode {
        ai::Mode::Draw => "Draw",
        ai::Mode::Annotate => "Annotate",
        ai::Mode::Diagram => "Diagram",
        ai::Mode::Tidy => "Tidy",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::RunView;

    #[test]
    fn stage_list_marks_done_current_and_waiting_stages_while_active() {
        let mut first = crate::scene::Element::new("rect", 0.0, 0.0);
        first.stage = Some(Stage::Construct);
        let mut second = crate::scene::Element::new("rect", 1.0, 1.0);
        second.stage = Some(Stage::Contour);
        let run = RunView {
            stage: Some(Stage::Contour),
            staged: vec![first, second],
            ..RunView::default()
        };
        let rows = stage_rows(&run, true);
        let marks: Vec<StageMark> = rows.iter().map(|r| r.mark).collect();
        assert_eq!(
            marks,
            [
                StageMark::Done,
                StageMark::Current,
                StageMark::Waiting,
                StageMark::Waiting,
                StageMark::Waiting,
                StageMark::Waiting,
            ]
        );
        assert_eq!(rows[0].strokes, 1);
        assert_eq!(rows[1].strokes, 1);
        assert_eq!(rows[1].label, "Contour");
        assert_eq!(rows[5].label, "Self-check");
    }

    #[test]
    fn a_finished_run_marks_every_reached_stage_done() {
        let run = RunView {
            stage: Some(Stage::Shade),
            ..RunView::default()
        };
        let marks: Vec<StageMark> = stage_rows(&run, false).iter().map(|r| r.mark).collect();
        assert_eq!(&marks[..4], &[StageMark::Done; 4]);
        assert_eq!(marks[4], StageMark::Done);
        assert_eq!(marks[5], StageMark::Waiting);
    }
}
