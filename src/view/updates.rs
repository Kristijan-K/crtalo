//! The Updates dialog: what is installed, a check the person asks for, and the progress of an update.
//! Its buttons only start work through AppState, which keeps the threads and the state. See updates.rs.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::updates::{Check, PHASES, Run};
use crate::version;
use rune::tok::type_;
use rune::{Color, El, col, el, row, text};

/// The words the progress list shows for each phase the updater reports.
fn phase_label(phase: &str) -> &'static str {
    match phase {
        "fetch" => "Fetch the new version",
        "build" => "Build (the first build can take many minutes)",
        "verify" => "Verify the new build",
        "switch" => "Switch to the new build",
        "migrate" => "Migrate your files",
        "integrate" => "Update the launcher, icon and skill",
        "service" => "Restart the headless service",
        "done" => "Finish",
        _ => "Working",
    }
}

/// The whole dialog, centred over the window.
pub(super) fn dialog(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 560.0_f32.min(w - 32.0);
    let mut content = col()
        .w_full()
        .gap(12.0)
        .child(small(p, "UPDATES"))
        .child(title(p, format!("OpenDraw {}", version::long())));
    content = match &s.updates.manifest {
        _ if s.updates.manifest_error.is_some() => content.child(body(
            p,
            s.updates.manifest_error.clone().unwrap_or_default(),
        )),
        None => content.child(body(
            p,
            "Not installed with bin/install — updates need an installed copy. Run bin/install in your checkout.",
        )),
        Some(installed) => {
            let content = content.child(small(p, format!("Channel: {}", installed.channel.as_str())));
            match &s.updates.run {
                Run::Idle => content.child(check_section(s, p)),
                run => content.child(run_section(run, p)),
            }
        }
    };
    let footer = row().w_full().gap(8.0).child(spacer()).child(
        button(p, "Close", true)
            .key("updates-close")
            .on_press(|s: &mut AppState| s.modal = crate::app::Modal::None),
    );
    let card = panel(p)
        .key("updates-dialog")
        .w(width)
        .max_h((h - 32.0).max(0.0))
        .padding(22.0)
        .gap(11.0);
    let card = card.child(content).child(footer);
    // The same shade and centring as the other dialogs, so the card sits over the canvas.
    let shade = el()
        .key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    shade.child(centred(w, h, card))
}

fn spacer() -> El {
    rune::el().grow(1.0)
}

fn body(p: &Palette, message: impl Into<String>) -> El {
    text(message.into())
        .font(type_::BODY)
        .color(p.ink)
        .w_full()
        .wrap()
}

/// The part shown before any update has started: the check and what it found.
fn check_section(s: &AppState, p: &Palette) -> El {
    match &s.updates.check {
        Check::Idle => col()
            .w_full()
            .gap(10.0)
            .child(body(
                p,
                "OpenDraw checks for a newer release only when you ask. A check reads the release tags; it installs nothing.",
            ))
            .child(check_button(p)),
        Check::Checking => col()
            .w_full()
            .gap(10.0)
            .child(body(p, "Checking…")),
        Check::UpToDate => col()
            .w_full()
            .gap(10.0)
            .child(body(p, "You're up to date."))
            .child(check_button(p)),
        Check::Failed(message) => col()
            .w_full()
            .gap(10.0)
            .child(body(p, message.clone()))
            .child(check_button(p)),
        Check::Available(available) => {
            let mut section = col()
                .w_full()
                .gap(10.0)
                .child(body(
                    p,
                    format!("OpenDraw {} is available.", available.version),
                ));
            if !available.notes.trim().is_empty() {
                // Long notes scroll inside their own short window, so the buttons stay in view.
                section = section.child(
                    col().w_full().max_h(180.0).child(scroll_body(
                        "updates-notes",
                        body(p, available.notes.trim().to_owned()),
                    )),
                );
            }
            section.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        button(p, "Update now", true)
                            .key("updates-install")
                            .on_press(|s: &mut AppState| s.start_update()),
                    )
                    .child(spacer()),
            ).child(small(
                p,
                "The update builds in its own copy and runs in the background, so you can keep working. A first build can take many minutes.",
            ))
        }
    }
}

fn check_button(p: &Palette) -> El {
    row().w_full().gap(8.0).child(
        button(p, "Check now", false)
            .key("updates-check")
            .on_press(|s: &mut AppState| s.check_for_updates()),
    )
}

/// The part shown once an update has started: its phases, or its result.
fn run_section(run: &Run, p: &Palette) -> El {
    match run {
        Run::Idle => col(),
        Run::Starting => col()
            .w_full()
            .gap(8.0)
            .child(body(p, "Starting the update…")),
        Run::Running { phase, message } => {
            let current = PHASES.iter().position(|name| *name == phase.as_str());
            let mut list = col().w_full().gap(4.0);
            for (index, name) in PHASES.iter().enumerate() {
                let mark = match current {
                    Some(c) if index < c => "✓",
                    Some(c) if index == c => "●",
                    _ => "·",
                };
                list = list.child(
                    text(format!("{mark}  {}", phase_label(name)))
                        .font(type_::BODY)
                        .color(p.ink)
                        .w_full(),
                );
            }
            col()
                .w_full()
                .gap(10.0)
                .child(list)
                .child(body(p, message.clone()))
                .child(small(
                    p,
                    "You can close this window; the update keeps running.",
                ))
        }
        Run::Done {
            installed,
            reload_chats,
            restart_windows,
        } => {
            let mut section = col().w_full().gap(10.0).child(body(
                p,
                format!("Installed {installed}. Restart OpenDraw to use it."),
            ));
            if *restart_windows {
                section = section.child(small(
                    p,
                    "Open windows keep running the old version until they restart.",
                ));
            }
            if *reload_chats {
                section = section.child(body(
                    p,
                    "OpenCode chats: run /reload to get OpenDraw's new tools.",
                ));
            }
            section.child(
                row().w_full().gap(8.0).child(
                    button(p, "Restart now", true)
                        .key("updates-restart")
                        .on_press_tx(|s: &mut AppState, tx: &mut rune::Tx| {
                            s.restart_for_update(tx)
                        }),
                ),
            )
        }
        Run::Failed {
            message,
            rolled_back,
        } => {
            let note = if *rolled_back {
                "OpenDraw rolled back to the version you had."
            } else {
                "The update did not finish. Your installed version is unchanged unless the message above says otherwise."
            };
            col()
                .w_full()
                .gap(10.0)
                .child(body(p, message.clone()))
                .child(small(p, note))
        }
    }
}
