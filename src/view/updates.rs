//! The Updates dialog: what is installed, a check the person asks for, and the progress of an update.
//! Its buttons only start work through AppState, which keeps the threads and the state. See updates.rs.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::updates::{Check, PHASES, Run};
use crate::changelog::{self, UpgradeGroup};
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
                .child(note(p, page.eyebrow))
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
            col()
                .w_full()
                .gap(10.0)
                .min_w(0.0)
                .child(body(p, "Updates cannot run for this install."))
                .child(details_box(p, "updates-manifest-error", error)),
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
        .min_w(0.0)
        .wrap_anywhere()
}

/// A note line under the content. It wraps inside the card, so a long sentence never runs past it.
fn note(p: &Palette, message: impl Into<String>) -> El {
    small(p, message).w_full().min_w(0.0).wrap_anywhere()
}

/// Raw error text, such as an installer's message with long Windows paths, in a bordered box that
/// scrolls. Unbroken tokens wrap anywhere inside the box, so the text never runs past the dialog.
fn details_box(p: &Palette, key: &str, raw: &str) -> El {
    col()
        .key(format!("{key}-box"))
        .w_full()
        .min_w(0.0)
        .max_h(160.0)
        .padding(10.0)
        .radius(8.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .child(scroll_body(
            key,
            text(raw.to_owned())
                .font(p.font_label().mono())
                .color(p.ink)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        ))
}

/// Release notes in a bordered box that scrolls, so a long list cannot push the buttons out of the window.
fn notes_box(p: &Palette, key: &str, notes: &str, max_h: f32) -> El {
    col()
        .w_full()
        .max_h(max_h)
        .padding(12.0)
        .radius(8.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .child(scroll_body(key, notes_content(p, notes)))
}

/// The actionable upgrade notes, lifted out of long (and cumulative) release notes and shown
/// before them, so skipped-release actions such as restarting Crtalo, reloading chats or
/// migrating files cannot be missed by scrolling past them.
fn upgrade_box(p: &Palette, groups: &[UpgradeGroup], prefix: &str) -> El {
    let count: usize = groups.iter().map(|g| g.actions.len()).sum();
    let releases = groups.len();
    let title = if releases > 1 {
        format!(
            "{prefix} · {count} upgrade action{} across {releases} releases",
            if count == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "{prefix} · {count} upgrade action{}",
            if count == 1 { "" } else { "s" }
        )
    };
    let mut content = col().w_full().gap(6.0);
    for (group_index, group) in groups.iter().enumerate() {
        if let Some(release) = &group.release {
            content = content.child(
                text(release.clone())
                    .key(format!("upgrade-release-{group_index}"))
                    .font(p.font_title())
                    .color(p.accent)
                    .w_full()
                    .wrap(),
            );
        }
        for (action_index, action) in group.actions.iter().enumerate() {
            content = content.child(
                bullet_item(p, action).key(format!("upgrade-action-{group_index}-{action_index}")),
            );
        }
    }
    col()
        .key("updates-upgrade-actions")
        .w_full()
        .max_h(130.0)
        .padding(12.0)
        .radius(8.0)
        .fill(p.accent.alpha(if p.dark { 0.10 } else { 0.06 }))
        .border(1.0, p.accent.alpha(0.55))
        .gap(4.0)
        .child(
            text(title)
                .key("updates-upgrade-summary")
                .font(p.font_label())
                .color(p.accent)
                .w_full()
                .wrap_anywhere(),
        )
        .child(scroll_body("updates-upgrade-actions-scroll", content))
}

/// One block of release notes, as the dialog shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum NoteBlock {
    /// A `## ` section: the version and its date.
    Version(String),
    /// A `#`, `###` or `####` heading inside a version.
    Heading(String),
    /// A `- ` or `* ` item, with any lines indented under it.
    Bullet(String),
    /// Any other line: a paragraph.
    Text(String),
}

/// Turns CHANGELOG-style Markdown into blocks for the dialog. Blank lines only separate blocks. When there
/// is exactly one version section, it is dropped, because the dialog title already names that version.
pub(super) fn note_blocks(notes: &str) -> Vec<NoteBlock> {
    let mut blocks: Vec<NoteBlock> = Vec::new();
    // Whether the last line was a bullet with no blank line after it, so an indented line can join it.
    let mut open_bullet = false;
    for raw in notes.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            open_bullet = false;
            continue;
        }
        let indented = raw.starts_with(' ') || raw.starts_with('\t');
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if hashes > 0 && trimmed[hashes..].starts_with(' ') {
            let rest = trimmed[hashes..].trim();
            blocks.push(if hashes == 2 {
                NoteBlock::Version(version_title(rest))
            } else {
                NoteBlock::Heading(clean_inline(rest))
            });
            open_bullet = false;
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            blocks.push(NoteBlock::Bullet(clean_inline(rest.trim())));
            open_bullet = true;
        } else if indented && open_bullet {
            if let Some(NoteBlock::Bullet(item)) = blocks.last_mut() {
                item.push(' ');
                item.push_str(&clean_inline(trimmed));
            }
        } else {
            blocks.push(NoteBlock::Text(clean_inline(trimmed)));
            open_bullet = false;
        }
    }
    let versions = blocks
        .iter()
        .filter(|b| matches!(b, NoteBlock::Version(_)))
        .count();
    if versions == 1 {
        blocks.retain(|b| !matches!(b, NoteBlock::Version(_)));
    }
    blocks
}

/// `[0.2.2] - 2026-12-12` becomes `0.2.2 · 2026-12-12`.
fn version_title(rest: &str) -> String {
    let text = clean_inline(rest).replace(['[', ']'], "");
    match text.split_once(" - ") {
        Some((version, date)) => format!("{} · {}", version.trim(), date.trim()),
        None => text.trim().to_owned(),
    }
}

/// Removes the inline Markdown the dialog cannot show: bold, underscores and code ticks, and link targets
/// (`[label](url)` becomes `label`). Plain URLs are left as they are.
fn clean_inline(text: &str) -> String {
    let linked = strip_links(text);
    linked.replace("**", "").replace("__", "").replace('`', "")
}

/// Replaces each `[label](target)` with its label.
fn strip_links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        if let Some(close) = after.find(']')
            && after[close + 1..].starts_with('(')
            && let Some(end) = after[close + 1..].find(')')
        {
            out.push_str(&rest[..open]);
            out.push_str(&after[..close]);
            rest = &after[close + 1 + end + 1..];
        } else {
            out.push_str(&rest[..open + 1]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// One bullet row in release notes, with the text wrapping beside its bullet.
pub(super) fn bullet_item(p: &Palette, item: &str) -> El {
    row()
        .w_full()
        .gap(8.0)
        .px(10.0)
        .child(text("•").font(type_::BODY).color(p.ink))
        .child(col().grow(1.0).min_w(0.0).child(body(p, item.to_owned())))
}

/// The notes as a column of elements. Versions and headings get a gap before them; bullets sit close.
pub(super) fn notes_content(p: &Palette, notes: &str) -> El {
    let blocks = note_blocks(notes);
    if blocks.is_empty() {
        return body(p, "No release notes were published for this version.");
    }
    let mut content = col().w_full().gap(4.0);
    for (index, block) in blocks.iter().enumerate() {
        let apart = index > 0;
        match block {
            NoteBlock::Version(version) => {
                if apart {
                    content = content.child(el().h(8.0).key(format!("note-gap-{index}")));
                }
                content = content.child(
                    text(version.clone())
                        .key(format!("note-version-{index}"))
                        .font(p.font_title())
                        .color(p.ink)
                        .w_full()
                        .wrap(),
                );
            }
            NoteBlock::Heading(heading) => {
                if apart {
                    content = content.child(el().h(8.0).key(format!("note-gap-{index}")));
                }
                content = content
                    .child(note(p, heading.to_uppercase()).key(format!("note-heading-{index}")));
            }
            NoteBlock::Bullet(item) => {
                content = content.child(bullet_item(p, item).key(format!("note-bullet-{index}")));
            }
            NoteBlock::Text(line) => {
                if apart {
                    content = content.child(el().h(4.0).key(format!("note-gap-{index}")));
                }
                content = content.child(body(p, line.clone()).key(format!("note-text-{index}")));
            }
        }
    }
    content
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
            col()
                .w_full()
                .gap(10.0)
                .min_w(0.0)
                .child(body(p, "Crtalo could not check for updates."))
                .child(details_box(p, "updates-check-error", message)),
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
            let groups = if available.notes.trim().is_empty() {
                Vec::new()
            } else {
                changelog::upgrade_actions(&available.notes)
            };
            let mut content = col()
                .w_full()
                .gap(10.0)
                .child(note(p, format!("You have {installed}")));
            if !groups.is_empty() {
                content = content.child(upgrade_box(p, &groups, "BEFORE UPDATING"));
            }
            content = if available.notes.trim().is_empty() {
                content.child(body(p, "No release notes were published for this version."))
            } else {
                content.child(notes_box(
                    p,
                    "updates-notes",
                    &available.notes,
                    if groups.is_empty() { 220.0 } else { 180.0 },
                ))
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
                content,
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
        content = content.child(note(p, message.clone()));
    }
    content = content.child(note(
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
        Some(notes) => {
            let groups = changelog::upgrade_actions(notes);
            let mut block = col().w_full().gap(10.0);
            if !groups.is_empty() {
                block = block.child(upgrade_box(p, &groups, "UPGRADE NOTES"));
            }
            block.child(notes_box(
                p,
                "updates-whats-new",
                notes,
                if groups.is_empty() { 220.0 } else { 180.0 },
            ))
        }
        None => content.child(body(p, format!("Crtalo {installed} is installed."))),
    };
    content = content.child(note(p, "Restart Crtalo to use it."));
    if restart_windows {
        content = content.child(note(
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
    let outcome = if rolled_back {
        "Crtalo rolled back to the version you had."
    } else {
        "The update did not finish. Your installed version is unchanged unless the details above say otherwise."
    };
    Page::new(
        "UPDATES",
        "Update failed".to_owned(),
        col()
            .w_full()
            .gap(10.0)
            .min_w(0.0)
            .child(body(p, "The update could not finish installing."))
            .child(details_box(p, "updates-error", message))
            .child(note(p, outcome)),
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
