//! The AI panel on the right: prompt, scope and the run's controls.
use super::{Palette, button, panel, small, title};
use crate::app::{AppState, Job, JobHolder, JobState};
use crate::scene::Stage;
use crate::service::window_leases::WindowLease;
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

    // The scope names what the AI may touch: a marked region, the selection plus room around it,
    // or the whole canvas when nothing is selected.
    let scope = match s.scope_name() {
        Some(name) if s.region.is_some() => format!("{name} · AI stays inside it"),
        Some(name) => format!("{name} · plus room around it"),
        None => "Whole canvas".to_owned(),
    };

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
                .child(title(p, "Ask AI")),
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
                .placeholder(
                    "Ask for anything: draw, diagram, annotate or tidy…",
                    p.muted,
                )
                .caret(p.accent, p.accent.alpha(0.3))
                .color(p.ink)
                .w_full()
                .min_h(prompt_min_h)
                .padding(input_pad)
                .reveal_caret_on_focus(true),
        );

    // The prompt is always open: a new request waits only for the area it needs, never for the
    // jobs already working. Each job's controls are in the Jobs list below.
    let actions = row().gap(small_gap).flex_wrap().child(
        button(p, "Run  ↵", true)
            .key("prompt-run")
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.submit_prompt(tx)),
    );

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
                            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.send_follow_up(tx)),
                    ),
                ),
        )
    } else {
        None
    };

    let ask_model_text = s.ai_panel.ask_model.trim().to_owned();
    let ask_base = ask_model_text.split('#').next().unwrap_or("").to_owned();
    let model_label = if ask_base.is_empty() {
        if s.settings.agent == crate::agents::Agent::OpenCode {
            "Server default".to_owned()
        } else {
            "Agent default".to_owned()
        }
    } else {
        s.models
            .iter()
            .find(|m| m.id == ask_base)
            .map_or_else(|| ask_base.clone(), |m| m.name.clone())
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
        .label(format!("Model: {model_label} (this ask only)"))
        .checked(s.ai_panel.ask_picker_open)
        .focusable(true)
        .help("Choose the AI model for this ask only. The saved default stays in Settings.")
        .on_press(|s: &mut AppState| s.toggle_ask_picker())
        .child(small(p, "MODEL"))
        .child(
            text(model_label)
                .font(p.font_body())
                .color(p.ink)
                .truncate()
                .grow(1.0),
        )
        .child(small(
            p,
            if s.ai_panel.ask_picker_open {
                "▴"
            } else {
                "▾"
            },
        ));
    let model_section = if s.ai_panel.ask_picker_open {
        let mut section = col()
            .w_full()
            .gap(small_gap)
            .child(model_chip)
            .child(ask_model_dropdown(s, p));
        if let Some(variants) = ask_variant_row(s, p) {
            section = section.child(variants);
        }
        section
    } else {
        col().w_full().child(model_chip)
    };

    let style_name = match &s.ai_panel.ask_style {
        Some(slug) => s
            .ai_panel
            .styles
            .iter()
            .find(|style| &style.slug == slug)
            .map_or_else(|| slug.clone(), |style| style.name.clone()),
        None => "Default".to_owned(),
    };
    // A style not compiled since its last edit cannot be sent: the chip says so and names the fix.
    // Reads the cached list only: the view never touches the styles folder.
    let style_blocked = s
        .ai_panel
        .ask_style
        .as_deref()
        .and_then(|slug| crate::app::style_ui::style_block(&s.ai_panel.styles, slug));
    let style_name = match &style_blocked {
        Some(_) => format!("{style_name} · save & compile first"),
        None => style_name,
    };
    let style_chip = row()
        .key("ai-panel-style")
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
        .label(format!("Style: {style_name} (this ask only)"))
        .checked(s.ai_panel.style_picker_open)
        .focusable(true)
        .help("Choose the style this ask follows. Styles are made and kept in the palette's Styles mode.")
        .on_press(|s: &mut AppState| s.toggle_style_picker())
        .child(small(p, "STYLE"))
        .child(
            text(style_name)
                .font(p.font_body())
                .color(p.ink)
                .truncate()
                .grow(1.0),
        )
        .child(small(p, if s.ai_panel.style_picker_open { "▴" } else { "▾" }));
    let style_section = if s.ai_panel.style_picker_open {
        let chosen = s.ai_panel.ask_style.clone();
        let mut options = col().key("ai-style-options").w_full().gap(2.0);
        for (index, style) in s.ai_panel.styles.iter().enumerate() {
            let active = chosen.as_deref() == Some(style.slug.as_str());
            let blocked =
                crate::app::style_ui::style_block(&s.ai_panel.styles, &style.slug).is_some();
            options = options.child(
                style_option(
                    p,
                    &style.name,
                    &style.slug,
                    style.is_default,
                    style.builtin,
                    blocked,
                    active,
                )
                .key(format!("ai-style-option-{index}")),
            );
        }
        col()
            .w_full()
            .gap(p.sp(6.0).max(4.0))
            .child(style_chip)
            .child(options)
    } else {
        col().w_full().child(style_chip)
    };

    let body = col()
        .key("ai-panel-body")
        .gap(gap)
        .w_full()
        .child(header)
        .child(model_section)
        .child(style_section)
        .child(small(p, scope))
        .child(prompt)
        .child(actions);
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
    let remote_jobs: Vec<_> = s
        .collab
        .remote_working_jobs()
        .into_iter()
        .filter(|j| !j.merge)
        .collect();
    let local_jobs: Vec<&Job> = s
        .jobs
        .iter()
        .filter(|j| j.holder != JobHolder::Merge)
        .collect();
    if local_jobs.is_empty() && s.workspace_leases.shown.is_empty() && remote_jobs.is_empty() {
        return None;
    }
    let working = s.room_working_jobs();
    let heading = match working {
        _ if local_jobs.is_empty() && remote_jobs.is_empty() => "WORKSPACES".to_owned(),
        0 => "AI JOBS".to_owned(),
        1 => "1 AI job working".to_owned(),
        n => format!("{n} AI jobs working"),
    };
    let mut list = col().key("ai-jobs").gap(p.sp(10.0).max(6.0)).w_full();
    for job in local_jobs {
        list = list.child(job_row(s, job, p));
    }
    let now_ms = crate::collab::unix_now_ms();
    for remote in remote_jobs {
        list = list.child(remote_job_row(s, remote, now_ms, p));
    }
    let now = crate::service::window_leases::unix_now();
    for lease in &s.workspace_leases.shown {
        list = list.child(lease_row(lease, now, p));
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

fn remote_job_row(s: &AppState, job: &crate::collab::RoomAiJob, now_ms: u64, p: &Palette) -> El {
    const SPINNER: [&str; 4] = ["◴", "◷", "◶", "◵"];
    let hex = crate::app::jobs::PALETTE[job.color_index % crate::app::jobs::PALETTE_SIZE];
    let colour = rune::color::hex(hex).unwrap_or(p.accent);
    let state = match job.status {
        crate::collab::RemoteJobStatus::Queued => "Queued".to_owned(),
        _ => {
            let secs = now_ms.saturating_sub(job.started_unix_ms) / 1000;
            format!("{} {}:{:02}", SPINNER[s.spinner % 4], secs / 60, secs % 60)
        }
    };
    let mut card = col()
        .key(format!("remote-job-{}", job.job_id))
        .gap(p.sp(6.0).max(4.0))
        .w_full()
        .child(
            row()
                .gap(p.sp(8.0).max(4.0))
                .w_full()
                .items_center()
                .child(rune::el().w(10.0).h(10.0).radius(5.0).fill(colour))
                .child(
                    text(format!("{} · {}", job.peer_name, job.label))
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate()
                        .grow(1.0),
                ),
        )
        .child(small(p, format!("{} · {state}", job.mode.name())));
    if s.is_collab_host() {
        let job_id = job.job_id.clone();
        card = card.child(
            row().gap(p.sp(6.0).max(4.0)).w_full().child(
                button(p, "Release", false)
                    .key(format!("remote-job-{}-release", job.job_id))
                    .on_press(move |s: &mut AppState| s.kick_or_release_room_job(&job_id)),
            ),
        );
    }
    card
}

/// One workspace lease this drawing holds: the area it covers, how long the lease has, and the Release the person
/// may press. Releasing it lets the workspace's next call and its commit be refused (workspace_leases.rs).
fn lease_row(lease: &WindowLease, now: u64, p: &Palette) -> El {
    let colour = rune::color::hex(crate::app::workspace_leases::LEASE_COLOUR).unwrap_or(p.accent);
    let workspace = lease.workspace.clone();
    let key = format!("lease-{}", lease.workspace);
    let controls = row().gap(p.sp(6.0).max(4.0)).w_full().flex_wrap().child(
        button(p, "Release", false)
            .key(format!("{key}-release"))
            .on_press(move |s: &mut AppState| s.release_workspace_lease(&workspace)),
    );
    col()
        .key(key)
        .gap(p.sp(6.0).max(4.0))
        .w_full()
        .child(
            row()
                .gap(p.sp(8.0).max(4.0))
                .w_full()
                .items_center()
                .child(rune::el().w(10.0).h(10.0).radius(5.0).fill(colour))
                .child(
                    text(lease.label())
                        .font(p.font_body())
                        .color(p.ink)
                        .truncate()
                        .grow(1.0),
                ),
        )
        .child(
            small(
                p,
                format!(
                    "Held by a script · {}",
                    crate::app::workspace_leases::expiry_text(lease.expires_at, now)
                ),
            )
            .w_full()
            .wrap(),
        )
        .child(controls)
}

const ASK_MAX_DROPDOWN_MODELS: usize = 60;

fn ai_ask_search_edit(s: &mut AppState) -> &mut rune::TextEdit {
    &mut s.ai_panel.ask_search
}

/// The inline model picker for this ask: a filter over the shared model list.
/// Picking here never touches the saved default in Settings.
fn ask_model_dropdown(s: &AppState, p: &Palette) -> El {
    let opencode = s.settings.agent == crate::agents::Agent::OpenCode;
    let raw = s.ai_panel.ask_search.text.trim().to_owned();
    let query = raw.to_lowercase();
    let matches: Vec<&crate::ai::Model> = s
        .models
        .iter()
        .filter(|m| {
            query.is_empty()
                || m.name.to_lowercase().contains(&query)
                || m.id.to_lowercase().contains(&query)
        })
        .collect();
    let total = matches.len();
    let (default_title, default_subtitle) = if opencode {
        (
            "Server default",
            "The default from Settings, for this ask".to_owned(),
        )
    } else {
        (
            "Agent default",
            format!(
                "The {} default from Settings, for this ask",
                s.settings.agent.name()
            ),
        )
    };
    let active_default = s.ai_panel.ask_model.trim().is_empty();
    let mut list = col()
        .key("ai-panel-model-list")
        .w_full()
        .gap(2.0)
        .max_h(200.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    if query.is_empty()
        || default_title.to_lowercase().contains(&query)
        || "default".contains(&query)
    {
        list = list.child(
            ask_model_option(
                p,
                "ai-panel-model-option-default",
                default_title,
                &default_subtitle,
                false,
                active_default,
            )
            .on_press(|s: &mut AppState| s.pick_ask_default()),
        );
    }
    if !raw.is_empty() && !matches.iter().any(|m| m.id.eq_ignore_ascii_case(&raw)) {
        let custom_subtitle = if opencode {
            "Custom provider/model#variant, this ask only"
        } else {
            "Custom model name, this ask only"
        };
        let custom_active = s.ai_panel.ask_model.trim() == raw;
        list = list.child(
            ask_model_option(
                p,
                "ai-panel-model-option-custom",
                &format!("Use \"{raw}\""),
                custom_subtitle,
                false,
                custom_active,
            )
            .on_press(|s: &mut AppState| {
                let custom = s.ai_panel.ask_search.text.trim().to_owned();
                if !custom.is_empty() {
                    s.ai_panel.ask_model = custom;
                }
                s.ai_panel.ask_picker_open = false;
                s.ai_panel.ask_search = rune::TextEdit::new("");
            }),
        );
    }
    if s.models.is_empty() && raw.is_empty() {
        let note = if !opencode {
            "Type any model name above, or use the agent default.".to_owned()
        } else if s.model_message.trim().is_empty() {
            "No models loaded yet".to_owned()
        } else {
            s.model_message.clone()
        };
        list = list.child(small(p, note).w_full().wrap());
    } else if !matches.is_empty() {
        let selected = s
            .ai_panel
            .ask_model
            .split('#')
            .next()
            .unwrap_or("")
            .to_owned();
        for model in matches.iter().take(ASK_MAX_DROPDOWN_MODELS) {
            let active = model.id == selected;
            let id = model.id.clone();
            list = list.child(
                ask_model_option(
                    p,
                    &format!("ai-panel-model-{id}"),
                    &model.name,
                    &model.id,
                    model.vision,
                    active,
                )
                .on_press(move |s: &mut AppState| s.pick_ask_model(&id)),
            );
        }
        if total > ASK_MAX_DROPDOWN_MODELS {
            list = list.child(super::muted_wrap(
                p,
                format!(
                    "{} more models · keep typing to narrow the list",
                    total - ASK_MAX_DROPDOWN_MODELS
                ),
            ));
        }
    }
    let mut search = text_input(&s.ai_panel.ask_search, p.font_body())
        .key("ai-panel-model-search")
        .label("Filter models")
        .single_line()
        .placeholder(
            if s.models.is_empty() {
                "Type a model name…"
            } else {
                "Filter models by name or provider…"
            },
            p.muted,
        )
        .on_edit(ai_ask_search_edit)
        .on_input_key(close_ask_picker_on_escape)
        .caret(p.accent, p.wash)
        .color(p.ink)
        .w_full()
        .h(34.0)
        .padding(7.0)
        .radius(6.0)
        .fill(p.wash);
    if !raw.is_empty() {
        if let Some(first) = matches.first().filter(|_| !raw.contains('#')) {
            let id = first.id.clone();
            search = search.on_submit(move |s: &mut AppState, _| s.pick_ask_model(&id));
        } else {
            search = search.on_submit(|s: &mut AppState, _| {
                let custom = s.ai_panel.ask_search.text.trim().to_owned();
                if !custom.is_empty() {
                    s.ai_panel.ask_model = custom;
                }
                s.ai_panel.ask_picker_open = false;
                s.ai_panel.ask_search = rune::TextEdit::new("");
            });
        }
    }
    panel(p)
        .key("ai-panel-model-dropdown")
        .w_full()
        .padding(8.0)
        .gap(6.0)
        .shadow(2.0, 8.0, p.shadow)
        .child(search)
        .child(list)
        .child(
            row().w_full().child(rune::el().grow(1.0)).child(
                button(p, "Default in Settings ⚙", false)
                    .key("ai-panel-model-settings")
                    .help("Change the saved default model in Settings")
                    .on_press(|s: &mut AppState| s.open_settings()),
            ),
        )
}

/// One row of the Ask model dropdown.
/// One row of the Style picker: the style's name, with `· default` on the default style and `built-in` on the
/// built-in one, and a check on the one chosen.
fn style_option(
    p: &Palette,
    name: &str,
    slug: &str,
    is_default: bool,
    builtin: bool,
    blocked: bool,
    active: bool,
) -> El {
    let shown = if is_default {
        format!("{name} · default")
    } else {
        name.to_owned()
    };
    // A blocked style is still listed, so its state is visible, but picking it is refused until it is compiled.
    let note = if blocked {
        "needs compile"
    } else if builtin {
        "built-in"
    } else {
        ""
    };
    row()
        .w_full()
        .gap(8.0)
        .items_center()
        .px(p.sp(9.0).max(6.0))
        .py(p.sp(6.0).max(4.0))
        .radius(p.sp(6.0).max(4.0))
        .fill(if active {
            p.wash
        } else {
            rune::Color::TRANSPARENT
        })
        .role("menuitem")
        .label(shown.clone())
        .checked(active)
        .focusable(true)
        .on_press({
            let pick = slug.to_owned();
            move |s: &mut AppState| s.pick_ask_style(&pick)
        })
        .child(
            text(shown)
                .font(p.font_body())
                .color(p.ink)
                .truncate()
                .grow(1.0),
        )
        .child(small(p, note))
}

fn ask_model_option(
    p: &Palette,
    key: &str,
    name: &str,
    subtitle: &str,
    vision: bool,
    active: bool,
) -> El {
    row()
        .key(key)
        .w_full()
        .items_center()
        .gap(8.0)
        .px(8.0)
        .py(6.0)
        .radius(6.0)
        .fill(if active {
            p.wash
        } else {
            rune::Color::TRANSPARENT
        })
        .role("menuitem")
        .label(name.to_owned())
        .focusable(true)
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .child(text(name).font(p.font_body()).color(p.ink).truncate())
                .child(small(p, subtitle).truncate()),
        )
        .child(if vision {
            small(p, "vision")
        } else {
            small(p, "")
        })
        .child(if active {
            small(p, "✓")
        } else {
            small(p, "")
        })
}

/// The reasoning variants of this ask's model, as chips. None when the model has none.
fn ask_variant_row(s: &AppState, p: &Palette) -> Option<El> {
    let selected = s.ai_panel.ask_model.trim().to_owned();
    if selected.is_empty() {
        return None;
    }
    let (base, variant) = selected
        .split_once('#')
        .map_or((selected.as_str(), None), |(b, v)| (b, Some(v)));
    let model = s.models.iter().find(|m| m.id == base)?;
    if model.variants.is_empty() {
        return None;
    }
    let mut pills = row()
        .key("ai-panel-variant-picker")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .child(
            button(p, "Default", variant.is_none())
                .key("ai-panel-variant-default")
                .on_press(|s: &mut AppState| s.pick_ask_variant(None)),
        );
    for choice in &model.variants {
        let id = choice.clone();
        let active = variant == Some(choice.as_str());
        pills = pills.child(
            button(p, choice.clone(), active)
                .key(format!("ai-panel-variant-{choice}"))
                .on_press(move |s: &mut AppState| s.pick_ask_variant(Some(&id))),
        );
    }
    Some(pills)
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

/// Escape in the model filter closes the picker, not the whole panel; the field
/// would otherwise only drop its focus while the dropdown stays open.
fn close_ask_picker_on_escape(s: &mut AppState, ev: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    if !matches!(ev.key, Key::Escape) {
        return false;
    }
    if s.ai_panel.ask_picker_open {
        s.ai_panel.ask_picker_open = false;
        s.ai_panel.ask_search = rune::TextEdit::new("");
        return true;
    }
    false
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
