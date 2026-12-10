//! The Updates dialog: what is installed, a check the person asks for, and the progress of an update.
//! Its buttons only start work through AppState, which keeps the threads and the state. See updates.rs.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::updates::{Check, PHASES, Run};
use crate::version;
use rune::tok::type_;
use rune::{Color, El, col, el, row, text};

/// The words the progress line shows for each phase the updater reports.
fn phase_label(phase: &str) -> &'static str {
    match phase {
        "fetch" => "Fetch the new version",
        "build" => "Download or build the new version",
        "verify" => "Verify the new build",
        "switch" => "Switch to the new build",
        "migrate" => "Migrate your files",
        "integrate" => "Update the launcher, icon and skill",
        "service" => "Restart the headless service",
        "done" => "Finish",
        _ => "Working",
    }
}

/// How long ago the last update check ran, in words. None when no check has run yet.
pub(super) fn last_checked_text(last: u64, now: u64) -> Option<String> {
    if last == 0 {
        return None;
    }
    Some(match now.saturating_sub(last) / 86_400 {
        0 => "Last checked today.".to_owned(),
        1 => "Last checked yesterday.".to_owned(),
        days => format!("Last checked {days} days ago."),
    })
}

/// What the dialog shows: a small heading line, the title, the body and the footer buttons.
struct Page {
    eyebrow: String,
    heading: String,
    body: El,
    footer: El,
}

impl Page {
    fn new(eyebrow: &str, heading: String, body: El, footer: El) -> Self {
        Self {
            eyebrow: eyebrow.to_owned(),
            heading,
            body,
            footer,
        }
    }
}

/// The whole dialog, centred over the window.
pub(super) fn dialog(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 560.0_f32.min(w - 32.0);
    let page = page(s, p);
    let card = panel(p)
        .key("updates-dialog")
        .w(width)
        .max_h((h - 32.0).max(0.0))
        .padding(22.0)
        .gap(14.0)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(small(p, page.eyebrow))
                .child(title(p, page.heading)),
        )
        .child(page.body)
        .child(page.footer);
    // The same shade and centring as the other dialogs, so the card sits over the canvas.
    let shade = el()
        .key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    shade.child(centred(w, h, card))
}

/// Picks the page for the state the window is in. A run in progress or finished comes before a check.
fn page(s: &AppState, p: &Palette) -> Page {
    let current = version::long();
    if let Some(error) = &s.updates.manifest_error {
        return Page::new(
            "UPDATES",
            format!("Crtalo {current}"),
            body(p, error.clone()),
            close_footer(p),
        );
    }
    let Some(installed) = &s.updates.manifest else {
        return Page::new(
            "UPDATES",
            format!("Crtalo {current}"),
            body(
                p,
                "Not installed with bin/install — updates need an installed copy. Run bin/install in your checkout.",
            ),
            close_footer(p),
        );
    };
    match &s.updates.run {
        Run::Starting => installing_page(s, p, None, "Starting the update…"),
        Run::Running { phase, message } => {
            installing_page(s, p, Some((phase, message)), phase_label(phase))
        }
        Run::Done {
            installed,
            reload_chats,
            restart_windows,
        } => done_page(s, p, installed, *reload_chats, *restart_windows),
        Run::Failed {
            message,
            rolled_back,
        } => failed_page(p, message, *rolled_back),
        Run::Idle => check_page(s, p, &installed.version, &current),
    }
}

/// The footer with one button, Close. Used when there is no check to run.
fn close_footer(p: &Palette) -> El {
    footer([
        spacer(),
        button(p, "Close", true)
            .key("updates-close")
            .on_press(|s: &mut AppState| s.dismiss_updates()),
    ])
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

/// Release notes in a bordered box that scrolls, so a long list cannot push the buttons out of the window.
fn notes_box(p: &Palette, key: &str, notes: &str) -> El {
    col()
        .w_full()
        .max_h(220.0)
        .padding(12.0)
        .radius(8.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .child(scroll_body(key, body(p, notes.trim().to_owned())))
}

/// The page when no update is running: the check and what it found.
fn check_page(s: &AppState, p: &Palette, installed: &str, current: &str) -> Page {
    let heading = format!("Crtalo {current}");
    match &s.updates.check {
        Check::Idle => Page::new(
            "UPDATES",
            heading,
            body(
                p,
                "Crtalo checks the latest releases for a newer version. A check installs nothing.",
            ),
            footer([
                spacer(),
                button(p, "Close", false)
                    .key("updates-close")
                    .on_press(|s: &mut AppState| s.dismiss_updates()),
                button(p, "Check for updates", true)
                    .key("updates-check")
                    .on_press(|s: &mut AppState| s.check_now()),
            ]),
        ),
        Check::Checking => Page::new(
            "UPDATES",
            heading,
            body(p, "Checking for updates…"),
            footer([
                spacer(),
                button(p, "Cancel", false)
                    .key("updates-cancel")
                    .on_press(|s: &mut AppState| s.dismiss_updates()),
            ]),
        ),
        Check::UpToDate => Page::new(
            "UPDATES",
            heading,
            body(
                p,
                format!("You're up to date. Crtalo {current} is the latest."),
            ),
            footer([
                spacer(),
                button(p, "OK", true)
                    .key("updates-close")
                    .on_press(|s: &mut AppState| s.dismiss_updates()),
            ]),
        ),
        Check::Failed(message) => Page::new(
            "UPDATES",
            heading,
            body(p, message.clone()),
            footer([
                spacer(),
                button(p, "Close", false)
                    .key("updates-close")
                    .on_press(|s: &mut AppState| s.dismiss_updates()),
                button(p, "Try again", true)
                    .key("updates-check")
                    .on_press(|s: &mut AppState| s.check_now()),
            ]),
        ),
        Check::Available(available) => {
            let notes = if available.notes.trim().is_empty() {
                body(p, "No release notes were published for this version.")
            } else {
                notes_box(p, "updates-notes", &available.notes)
            };
            let mut buttons = row().w_full().gap(8.0);
            if s.updates.auto {
                buttons = buttons.child(
                    button(p, "Skip this version", false)
                        .key("updates-skip")
                        .on_press(|s: &mut AppState| s.skip_update()),
                );
            }
            let buttons = buttons
                .child(spacer())
                .child(
                    button(p, "Cancel", false)
                        .key("updates-cancel")
                        .on_press(|s: &mut AppState| s.dismiss_updates()),
                )
                .child(
                    button(p, "Install", true)
                        .key("updates-install")
                        .on_press(|s: &mut AppState| s.start_update()),
                );
            Page::new(
                "UPDATE AVAILABLE",
                format!("Crtalo {}", available.version),
                col()
                    .w_full()
                    .gap(10.0)
                    .child(small(p, format!("You have {installed}")))
                    .child(notes),
                buttons,
            )
        }
    }
}

/// The page while an update runs: one progress bar, the phase, and the updater's message.
fn installing_page(
    s: &AppState,
    p: &Palette,
    running: Option<(&String, &String)>,
    line: &str,
) -> Page {
    let heading = match &s.updates.installing {
        Some(available) => format!("Installing Crtalo {}", available.version),
        None => "Installing".to_owned(),
    };
    let current =
        running.and_then(|(phase, _)| PHASES.iter().position(|name| *name == phase.as_str()));
    let done = current.map_or(0, |index| index + 1);
    let mut content = col()
        .w_full()
        .gap(8.0)
        .child(progress_bar(p, done))
        .child(body(p, line_for(line, done)));
    if let Some((_, message)) = running
        && !message.trim().is_empty()
    {
        content = content.child(small(p, message.clone()));
    }
    content = content.child(small(
        p,
        "Keep working. Closing this keeps the update running.",
    ));
    Page::new(
        "UPDATES",
        heading,
        content,
        footer([
            spacer(),
            button(p, "Hide", false)
                .key("updates-close")
                .on_press(|s: &mut AppState| s.dismiss_updates()),
        ]),
    )
}

/// The line under the progress bar: the phase and its step, or a plain start line before any phase.
fn line_for(label: &str, done: usize) -> String {
    if done == 0 {
        label.to_owned()
    } else {
        format!("{label} (step {done} of {})", PHASES.len())
    }
}

/// A thin bar with `done` of the phases filled. The filled part is a share of the track's width.
fn progress_bar(p: &Palette, done: usize) -> El {
    let total = PHASES.len();
    let done = done.min(total);
    let mut track = row()
        .w_full()
        .h(10.0)
        .padding(1.0)
        .radius(5.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .key("updates-progress");
    if done > 0 {
        track = track.child(el().grow(done as f32).h(6.0).radius(3.0).fill(p.accent));
    }
    if done < total {
        track = track.child(el().grow((total - done) as f32).h(6.0));
    }
    track
}

/// The page after an update has finished: what is new, and the restart.
fn done_page(
    s: &AppState,
    p: &Palette,
    installed: &str,
    reload_chats: bool,
    restart_windows: bool,
) -> Page {
    let notes = s
        .updates
        .installing
        .as_ref()
        .map(|a| a.notes.trim())
        .filter(|notes| !notes.is_empty());
    let mut content = col().w_full().gap(10.0);
    content = match notes {
        Some(notes) => content.child(notes_box(p, "updates-whats-new", notes)),
        None => content.child(body(p, format!("Crtalo {installed} is installed."))),
    };
    content = content.child(small(p, "Restart Crtalo to use it."));
    if restart_windows {
        content = content.child(small(
            p,
            "Open windows keep running the old version until they restart.",
        ));
    }
    if reload_chats {
        content = content.child(body(
            p,
            "OpenCode chats: run /reload to get Crtalo's new tools.",
        ));
    }
    Page::new(
        "UPDATED ✓",
        format!("What's new in Crtalo {installed}"),
        content,
        footer([
            spacer(),
            button(p, "Later", false)
                .key("updates-close")
                .on_press(|s: &mut AppState| s.dismiss_updates()),
            button(p, "Restart now", true)
                .key("updates-restart")
                .on_press_tx(|s: &mut AppState, tx: &mut rune::Tx| s.restart_for_update(tx)),
        ]),
    )
}

/// The page when the update failed: the message, and whether the old version was kept.
fn failed_page(p: &Palette, message: &str, rolled_back: bool) -> Page {
    let note = if rolled_back {
        "Crtalo rolled back to the version you had."
    } else {
        "The update did not finish. Your installed version is unchanged unless the message above says otherwise."
    };
    Page::new(
        "UPDATES",
        "Update failed".to_owned(),
        col()
            .w_full()
            .gap(10.0)
            .child(body(p, message.to_owned()))
            .child(small(p, note)),
        footer([
            spacer(),
            button(p, "Close", false)
                .key("updates-close")
                .on_press(|s: &mut AppState| s.dismiss_updates()),
            button(p, "Try again", true)
                .key("updates-retry")
                .on_press(|s: &mut AppState| s.check_now()),
        ]),
    )
}

/// A footer row with the given buttons, in order.
fn footer<const N: usize>(children: [El; N]) -> El {
    children
        .into_iter()
        .fold(row().w_full().gap(8.0), |row, child| row.child(child))
}
