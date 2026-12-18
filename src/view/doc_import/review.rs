//! The review (U12): what each unit will become, side by side with its original, the issues to act on, the
//! AI controls for the unit in focus, and one Apply. Apply is enabled only when the review is current, every
//! selected unit has a result and no issue blocks the import. A stale review offers Replan, never a silent
//! merge with the drawing as it is now.
use crate::app::AppState;
use crate::app::doc_import::bridge::{Issue, Mode, Severity};
use crate::app::doc_import::controller::UnitStatus;
use crate::themes::Chrome;
use crate::view::{Palette, scroll_body};
use rune::{Cursor, El, col, row, text};

use super::{
    action, card_size, chip, compare, count_words, footer, header, note, options, redraw, shell,
    status_line, unit_name, wrapped_note,
};

/// The review card.
pub(super) fn card(s: &AppState, w: f32, h: f32, p: &Palette, canvas: Option<Chrome>) -> El {
    let d = &s.doc_import;
    let (width, height) = card_size(w, h, 1120.0, 740.0);
    let (rail_w, side_w) = review_column_widths(width);
    let stale = d.stale(s.store.revision);
    let chosen = d.chosen();
    let kind = d.units().first().map(|u| u.kind);
    let elements: usize = chosen.iter().map(|(_, a)| a.elements.len()).sum();
    let scenes: usize = chosen
        .iter()
        .map(|(_, a)| a.elements.iter().filter(|e| e.kind == "scene").count())
        .sum();
    let issues: Vec<(String, Issue)> = chosen
        .iter()
        .flat_map(|(key, a)| a.issues.iter().map(move |i| (key.clone(), i.clone())))
        .collect();
    let warnings = issues
        .iter()
        .filter(|(_, i)| i.severity == Severity::Warn)
        .count();
    let blockers = issues
        .iter()
        .filter(|(_, i)| i.severity == Severity::Block)
        .count();
    let focus = d
        .focus
        .clone()
        .filter(|k| d.selected_keys().contains(k))
        .or_else(|| d.selected_keys().into_iter().next());
    let blocker = d.apply_blocker();
    let can_apply = !stale && blocker.is_none() && d.can_apply();

    let card = shell(p, "doc-import-review", width, height)
        .child(header(
            p,
            "REVIEW",
            format!("{} ready to import", count_words(chosen.len(), kind)),
        ))
        .child(note(
            p,
            format!(
                "{elements} elements · {scenes} scenes · {warnings} warnings · {blockers} blockers"
            ),
            blockers > 0,
        ));

    let body = row()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(12.0)
        .child(rail(s, p, focus.as_deref(), rail_w))
        .child(centre(
            s,
            p,
            focus.as_deref(),
            width,
            height,
            rail_w,
            side_w,
            canvas,
        ))
        .child(side(s, p, focus.as_deref(), &issues, side_w));
    let card = card.child(body);

    let card = if stale {
        card.child(note(
            p,
            "The drawing changed since this review. Replan to see the import against it.",
            true,
        ))
    } else if let Some(message) = d.notice.clone() {
        card.child(note(p, message, true))
    } else if let Some(reason) = blocker.clone() {
        card.child(note(p, reason, true))
    } else {
        card
    };

    let mut right = Vec::new();
    if stale {
        right.push(action(
            p,
            "doc-import-replan",
            "Replan",
            true,
            false,
            |s: &mut AppState| s.doc_import_replan(),
        ));
    }
    right.push(action(
        p,
        "doc-import-apply",
        format!("Import {}", count_words(chosen.len(), kind)),
        can_apply,
        true,
        |s: &mut AppState| {
            s.doc_import_apply();
        },
    ));
    card.child(footer(
        vec![
            action(
                p,
                "doc-import-back",
                "Back",
                true,
                false,
                |s: &mut AppState| s.doc_import.back(),
            ),
            action(
                p,
                "doc-import-cancel",
                "Cancel",
                true,
                false,
                |s: &mut AppState| s.cancel_doc_import(),
            ),
        ],
        right,
    ))
}

/// Column widths that leave the previews usable in narrow windows too.
fn review_column_widths(width: f32) -> (f32, f32) {
    if width >= 960.0 {
        (200.0, 300.0)
    } else if width >= 760.0 {
        (168.0, 236.0)
    } else if width >= 620.0 {
        (132.0, 196.0)
    } else {
        (100.0, 150.0)
    }
}

/// The left rail: every selected unit with its state. Pressing one focuses it in the review.
fn rail(s: &AppState, p: &Palette, focus: Option<&str>, width: f32) -> El {
    let d = &s.doc_import;
    let mut list = col().w_full().gap(4.0);
    for key in d.selected_keys() {
        let Some(unit) = d.units().iter().find(|u| u.key == key) else {
            continue;
        };
        let status = d.status_of(&key);
        let active = focus == Some(key.as_str());
        let failed = matches!(status, Some(UnitStatus::Failed(_)));
        let target = key.clone();
        list = list.child(
            col()
                .key(format!("doc-import-rail-{}", unit.ordinal))
                .w_full()
                .gap(2.0)
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(if active { p.wash } else { p.panel })
                .border(1.0, if active { p.accent } else { p.panel })
                .cursor(rune::Cursor::Pointer)
                .role("button")
                .label(unit_name(unit))
                .focusable(true)
                .child(text(unit_name(unit)).font(p.font_body()).color(p.ink))
                .child(note(p, status_line(status), failed))
                .on_press(move |s: &mut AppState| s.doc_import.focus = Some(target.clone())),
        );
    }
    col()
        .w(width)
        .child(scroll_body("doc-import-rail", list).grow(1.0))
}

/// The centre: zoom controls and the preview for the unit in focus.
#[allow(clippy::too_many_arguments)]
fn centre(
    s: &AppState,
    p: &Palette,
    focus: Option<&str>,
    width: f32,
    height: f32,
    rail_w: f32,
    side_w: f32,
    canvas: Option<Chrome>,
) -> El {
    let d = &s.doc_import;
    let zoom = d.compare_zoom;
    let toolbar = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(note(p, "Zoom", false))
        .child(chip(
            p,
            "doc-import-zoom-out",
            "−",
            false,
            zoom > 0.25,
            |s: &mut AppState| {
                let z = (s.doc_import.compare_zoom / 1.25).max(0.25);
                s.doc_import.compare_zoom = z;
            },
        ))
        .child(note(p, format!("{:.0}%", zoom * 100.0), false))
        .child(chip(
            p,
            "doc-import-zoom-in",
            "+",
            false,
            zoom < 4.0,
            |s: &mut AppState| {
                let z = (s.doc_import.compare_zoom * 1.25).min(4.0);
                s.doc_import.compare_zoom = z;
            },
        ));
    let pane_w = (width - 36.0 - rail_w - side_w - 24.0).max(120.0);
    let pane_h = (height - 210.0).max(140.0);
    col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .child(toolbar)
        .child(compare::panes(s, p, focus, pane_w, pane_h, canvas))
}

/// The right side: the options, the unit's issues and actions, and its AI section. Scrolls as a whole.
fn side(
    s: &AppState,
    p: &Palette,
    focus: Option<&str>,
    issues: &[(String, Issue)],
    width: f32,
) -> El {
    let mut list = col().w_full().gap(4.0).child(note(p, "ISSUES", false));
    let unit_issues: Vec<&(String, Issue)> = issues
        .iter()
        .filter(|(key, _)| focus.is_none_or(|f| f == key.as_str()))
        .collect();
    if unit_issues.is_empty() {
        list = list.child(note(p, "No issues for this unit.", false));
    }
    for (index, (key, issue)) in unit_issues.into_iter().take(8).enumerate() {
        let label = format!(
            "{}: {}",
            match issue.severity {
                Severity::Info => "Info",
                Severity::Warn => "Warning",
                Severity::Block => "Blocker",
            },
            issue.detail
        );
        let warn = issue.severity != Severity::Info;
        let target = key.clone();
        list = list.child(
            col()
                .key(format!("doc-import-issue-{index}"))
                .w_full()
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(p.wash.alpha(0.80))
                .border(1.0, if warn { p.accent.alpha(0.55) } else { p.border })
                .hover_fill(p.wash)
                .hover_border(p.accent.alpha(0.55))
                .cursor(Cursor::Pointer)
                .role("button")
                .label(label.clone())
                .focusable(true)
                .child(wrapped_note(p, label, warn))
                .on_press(move |s: &mut AppState| s.doc_import.focus = Some(target.clone())),
        );
    }

    let body = col()
        .w_full()
        .gap(12.0)
        .child(options::options(s, p, false))
        .child(list)
        .child(unit_actions(s, p, focus))
        .child(redraw::section(s, p, focus));
    col()
        .w(width)
        .child(scroll_body("doc-import-review-side", body).grow(1.0))
}

/// Retry, use the automatic result, or exclude the unit in focus.
fn unit_actions(s: &AppState, p: &Palette, focus: Option<&str>) -> El {
    let d = &s.doc_import;
    let Some(key) = focus else {
        return note(p, "Select a unit to see its actions.", false);
    };
    let status = d.status_of(key).cloned();
    let mode = d.mode_of(key);
    let mut line = col().w_full().gap(6.0).child(note(
        p,
        format!(
            "{} · {}",
            status_line(status.as_ref()),
            if mode == Mode::Redraw {
                "AI redraw chosen"
            } else {
                "Automatic chosen"
            }
        ),
        false,
    ));
    let mut buttons = row().w_full().gap(6.0);
    if matches!(
        status,
        Some(UnitStatus::Failed(_)) | Some(UnitStatus::RedrawFailed(_))
    ) {
        let retry = key.to_owned();
        buttons = buttons.child(action(
            p,
            "doc-import-retry",
            if matches!(status, Some(UnitStatus::RedrawFailed(_))) {
                "Retry redraw"
            } else {
                "Retry"
            },
            true,
            false,
            move |s: &mut AppState| s.doc_import_retry(&retry),
        ));
    }
    if mode == Mode::Redraw {
        let automatic = key.to_owned();
        buttons = buttons.child(action(
            p,
            "doc-import-use-automatic",
            "Use automatic",
            true,
            false,
            move |s: &mut AppState| s.doc_import.use_automatic(&automatic),
        ));
    }
    if status != Some(UnitStatus::Excluded) {
        let exclude = key.to_owned();
        buttons = buttons.child(action(
            p,
            "doc-import-exclude",
            "Exclude unit",
            true,
            false,
            move |s: &mut AppState| s.doc_import.exclude(&exclude),
        ));
    }
    line = line.child(buttons);
    line
}
