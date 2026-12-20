//! The Smart Import window's view: a modal card over a shaded canvas, shown for each phase of the import.
//! Select (units, mode, options), Converting and Probing (progress), Review (side by side, issues, AI
//! redraw controls) and Failed. Each view is a pure function of the state in `app/doc_import`; the controls
//! call the window's methods and never touch the drawing.
//!
//! Every control has a key, a role and a label, so the accessibility tree and the tests can find it.
mod compare;
mod options;
mod progress;
mod redraw;
mod review;
mod select;
#[cfg(test)]
mod tests;
mod thumbnails;

use crate::app::AppState;
use crate::app::doc_import::bridge::{UnitInfo, UnitKind};
use crate::app::doc_import::{Phase, UnitStatus};
use crate::themes::Chrome;
use crate::view::{Palette, button, centred, panel, small, title};
use rune::{Color, Cursor, El, col, el, row, text};

/// The card's size in a window of `w` by `h`: as large as the window allows, up to `max` on each side.
pub(super) fn card_size(w: f32, h: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    (
        (w - 32.0).min(max_w).max(320.0),
        (h - 32.0).min(max_h).max(320.0),
    )
}

/// The modal's root: the shaded canvas and the card, or the card alone for a closed window.
pub(super) fn dialog(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    p: &Palette,
    canvas: Option<Chrome>,
) -> El {
    let card = match s.doc_import.phase {
        Phase::Probing | Phase::Converting | Phase::Applying => progress::card(s, w, h, p),
        Phase::Failed => progress::failed(s, w, h, p),
        Phase::Select => select::card(s, w, h, p),
        Phase::Review => review::card(s, w, h, p, canvas),
        Phase::Closed => return root,
    };
    root.child(
        el().key("doc-import-shade")
            .absolute(0.0, 0.0)
            .size(w, h)
            .fill(Color::BLACK.alpha(0.30))
            .on_press(|_: &mut AppState| {}),
    )
    .child(centred(w, h, card))
}

/// The card shell: the same panel every dialog uses, with the window's padding.
pub(super) fn shell(p: &Palette, key: &str, width: f32, height: f32) -> El {
    panel(p)
        .key(key)
        .size(width, height)
        .padding(18.0)
        .gap(10.0)
}

/// Kicker and heading at the top of a card.
pub(super) fn header(p: &Palette, kicker: &str, heading: impl Into<String>) -> El {
    col()
        .w_full()
        .gap(2.0)
        .child(small(p, kicker))
        .child(title(p, heading))
}

/// A footer: `left` buttons, a spacer, then `right` buttons.
pub(super) fn footer(left: Vec<El>, right: Vec<El>) -> El {
    let mut bar = row().w_full().center_y().gap(8.0);
    for child in left {
        bar = bar.child(child);
    }
    bar = bar.child(el().grow(1.0));
    for child in right {
        bar = bar.child(child);
    }
    bar
}

/// A button that runs `press` when enabled. A disabled one is dimmed and has no handler, so it cannot
/// be pressed or focused.
pub(super) fn action(
    p: &Palette,
    key: &str,
    label: impl Into<String>,
    enabled: bool,
    primary: bool,
    press: impl Fn(&mut AppState) + 'static,
) -> El {
    let base = button(p, label, primary)
        .key(key.to_owned())
        .disabled(!enabled);
    if enabled {
        base.on_press(press)
    } else {
        base.opacity(0.45)
    }
}

/// A selectable choice: a button that shows whether it is the current one.
pub(super) fn chip(
    p: &Palette,
    key: &str,
    label: impl Into<String>,
    active: bool,
    enabled: bool,
    press: impl Fn(&mut AppState) + 'static,
) -> El {
    action(p, key, label, enabled, active, press)
}

/// A tick box with its label. The whole row is the control.
pub(super) fn checkbox(
    p: &Palette,
    key: &str,
    label: impl Into<String>,
    on: bool,
    press: impl Fn(&mut AppState) + 'static,
) -> El {
    let label = label.into();
    row()
        .key(key.to_owned())
        .w_full()
        .center_y()
        .gap(8.0)
        .px(4.0)
        .py(3.0)
        .cursor(Cursor::Pointer)
        .role("checkbox")
        .checked(on)
        .label(label.clone())
        .focusable(true)
        .child(
            col()
                .w(16.0)
                .h(16.0)
                .radius(4.0)
                .border(1.0, if on { p.accent } else { p.border })
                .fill(if on { p.accent } else { p.panel })
                .center()
                .child(
                    text(if on { "✓" } else { " " })
                        .font(p.font_label())
                        .color(p.on(p.accent)),
                ),
        )
        .child(text(label).font(p.font_body()).color(p.ink))
        .on_press(press)
}

/// A line of muted text. `warn` makes it the accent colour, for a block or a refusal.
pub(super) fn note(p: &Palette, message: impl Into<String>, warn: bool) -> El {
    text(message.into())
        .font(p.font_label())
        .color(if warn { p.accent } else { p.muted })
        .min_w(0.0)
        .wrap_anywhere()
}

/// Multi-line wrapped note for bounded sidebars.
pub(super) fn wrapped_note(p: &Palette, message: impl Into<String>, warn: bool) -> El {
    note(p, message, warn).w_full().wrap()
}

/// "Slide 3 · Backup": a unit's name for the window.
pub(super) fn unit_name(unit: &UnitInfo) -> String {
    let kind = match unit.kind {
        UnitKind::Slide => "Slide",
        UnitKind::Page => "Page",
        UnitKind::Sheet => "Sheet",
    };
    let base = format!("{kind} {}", unit.ordinal);
    let label = unit.label.trim();
    if label.is_empty() || label.eq_ignore_ascii_case(&base) {
        base
    } else {
        format!("{base} · {label}")
    }
}

/// "1 slide", "4 slides", "2 pages", "3 sheets".
pub(super) fn count_words(count: usize, kind: Option<UnitKind>) -> String {
    let (one, many) = match kind {
        Some(UnitKind::Page) => ("page", "pages"),
        Some(UnitKind::Sheet) => ("sheet", "sheets"),
        Some(UnitKind::Slide) | None => ("slide", "slides"),
    };
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The one-line state of a unit, as the rail, the progress list and the review show it.
pub(super) fn status_line(status: Option<&UnitStatus>) -> String {
    match status {
        None => "Waiting".into(),
        Some(UnitStatus::Working) => "Converting…".into(),
        Some(UnitStatus::Ready) => "Automatic ready".into(),
        Some(UnitStatus::Redrawn) => "AI redraw ready".into(),
        Some(UnitStatus::Failed(m)) => format!("Failed: {m}"),
        Some(UnitStatus::RedrawFailed(m)) => {
            format!("AI redraw failed, automatic kept: {m}")
        }
        Some(UnitStatus::Excluded) => "Excluded".into(),
    }
}

/// A byte count for people: "4 KB", "12.5 MB".
pub(super) fn size_text(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}
