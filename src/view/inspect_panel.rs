//! The quality inspector panel: findings by severity and category, with the
//! elements, place and remedy for each, a preview selection on the canvas, and
//! a two-press apply for concrete fixes. It renders only the cached report the
//! app module scanned; opening filters or paging never rescans. See app/inspect.rs.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::app::inspect::{
    InspectExport, InspectScope, category_of, fix_summary, inspect_edit_blocked,
};
use crate::canvas_api::inspect::{Finding, Severity};
use crate::shortcut_text::shortcut_label;
use rune::{Color, El, col, row, text};

pub(super) fn panel_width(scale: f32) -> f32 {
    (340.0 * scale).round().max(260.0)
}

fn severity_color(severity: Severity, p: &Palette) -> Color {
    match severity {
        Severity::Blocking => rune::color::hex("#ae303c").unwrap_or(p.accent),
        Severity::Warning => rune::color::hex("#b26a00").unwrap_or(p.accent),
        Severity::Info => p.muted,
    }
}

fn severity_word(severity: Severity) -> &'static str {
    match severity {
        Severity::Blocking => "Blocking",
        Severity::Warning => "Warning",
        Severity::Info => "Note",
    }
}

fn coords_of(finding: &Finding) -> String {
    match (finding.at, finding.rect) {
        (Some([x, y]), Some([rx, ry, rw, rh])) => {
            format!("at {x:.0}, {y:.0} \u{00b7} {rx:.0}, {ry:.0} \u{00b7} {rw:.0}\u{d7}{rh:.0}")
        }
        (Some([x, y]), None) => format!("at {x:.0}, {y:.0}"),
        (None, Some([rx, ry, rw, rh])) => format!("{rx:.0}, {ry:.0} \u{00b7} {rw:.0}\u{d7}{rh:.0}"),
        (None, None) => "no fixed place".into(),
    }
}

fn heading_of(finding: &Finding) -> String {
    let words = finding.code.replace('_', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => words,
    }
}

fn locked_ids(s: &AppState, finding: &Finding) -> Vec<String> {
    finding
        .ids
        .iter()
        .filter(|id| {
            s.store
                .document
                .elements
                .iter()
                .any(|e| &e.id == *id && e.locked)
        })
        .cloned()
        .collect()
}

fn finding_row(s: &AppState, finding: &Finding, index: usize, p: &Palette) -> El {
    let previewed = s.inspect_previews(index);
    let armed = s.inspect_armed(index);
    let locked = locked_ids(s, finding);
    let claimed = s.claims.blocking_ids(&finding.ids).map(|c| c.label.clone());
    let fixable = s.inspect_fixable(index);
    let ai_blocker = s.inspect_ai_blocker(index);
    let ids = if finding.ids.is_empty() {
        "the whole drawing".to_owned()
    } else {
        finding.ids.join(", ")
    };
    let mut body = col()
        .key(format!("inspect-finding-{index}"))
        .gap(p.sp(3.0).max(2.0))
        .w_full()
        .px(p.sp(8.0).max(5.0))
        .py(p.sp(6.0).max(4.0))
        .radius(6.0)
        .fill(if previewed {
            p.wash
        } else {
            Color::TRANSPARENT
        })
        .role("button")
        .label(format!(
            "{}: {}",
            severity_word(finding.severity),
            finding.say
        ))
        .focusable(true)
        .on_press(move |s: &mut AppState| s.inspect_select(index));
    body = body.child(
        row()
            .gap(p.sp(6.0).max(4.0))
            .items_center()
            .w_full()
            .child(
                text("\u{25cf}")
                    .font(p.font_label())
                    .color(severity_color(finding.severity, p)),
            )
            .child(
                text(heading_of(finding))
                    .font(p.font_body())
                    .color(p.ink)
                    .grow(1.0),
            )
            .child(small(p, category_of(&finding.code)))
            .child(small(p, severity_word(finding.severity))),
    );
    body = body.child(
        text(finding.say.clone())
            .w_full()
            .wrap()
            .font(p.font_body())
            .color(p.ink),
    );
    body = body.child(small(p, format!("{ids} \u{00b7} {}", coords_of(finding))).truncate());
    body = body.child(
        text(format!("Fix: {}", fix_summary(&finding.fix)))
            .w_full()
            .wrap()
            .font(p.font_label())
            .color(p.muted),
    );
    if !locked.is_empty() {
        body = body.child(
            small(
                p,
                format!("Locked ({}): unlock to apply a fix", locked.join(", ")),
            )
            .key(format!("inspect-locked-{index}")),
        );
    } else if let Some(label) = &claimed {
        body = body.child(
            small(p, format!("Being worked on ({label}): its fix waits"))
                .key(format!("inspect-claimed-{index}")),
        );
    }
    // A verified preview shows the actual geometry it would change, element
    // by element; a refused fix shows its reason as advice instead of a
    // confirm action. Beside Apply sits Ask AI to fix, with its own reason
    // when it cannot run.
    if armed
        && let Some(preview) = s
            .inspect_preview()
            .filter(|pv| pv.code == finding.code && pv.ids == finding.ids)
    {
        body = body.child(
            small(
                p,
                format!("Verified preview \u{00b7} {}", preview.target.label()),
            )
            .key(format!("inspect-preview-target-{index}")),
        );
        for change in &preview.changes {
            body = body.child(
                small(
                    p,
                    format!(
                        "{}: {:.0},{:.0} {:.0}\u{d7}{:.0} \u{2192} {:.0},{:.0} {:.0}\u{d7}{:.0}",
                        change.id,
                        change.before[0],
                        change.before[1],
                        change.before[2],
                        change.before[3],
                        change.after[0],
                        change.after[1],
                        change.after[2],
                        change.after[3],
                    ),
                )
                .key(format!("inspect-preview-{index}-{}", change.id)),
            );
        }
    } else if let Some(reason) = s.inspect_refusal(index) {
        body = body.child(
            small(p, format!("No safe automatic fix: {reason}"))
                .key(format!("inspect-refused-{index}")),
        );
    }
    if let Some(reason) = &ai_blocker {
        body = body.child(
            small(p, format!("Ask AI to fix unavailable: {reason}"))
                .key(format!("inspect-ai-blocked-{index}")),
        );
    }
    let mut actions = row().gap(p.sp(6.0).max(4.0)).items_center();
    actions = actions.child(
        button(p, "Go to", previewed)
            .key(format!("inspect-go-{index}"))
            .label("Go to this problem")
            .help("Select this problem's elements and bring them into view")
            .on_press(move |s: &mut AppState| s.inspect_go(index)),
    );
    if fixable && locked.is_empty() && claimed.is_none() {
        actions = actions.child(
            button(
                p,
                if armed {
                    "Confirm apply"
                } else {
                    "Apply fix\u{2026}"
                },
                armed,
            )
            .key(format!("inspect-apply-{index}"))
            .label(if armed {
                "Confirm applying this fix as one undo step"
            } else {
                "Preview this fix on the canvas, then confirm"
            })
            .help(
                "First press previews the change on the canvas; second applies it as one undo step",
            )
            .on_press(move |s: &mut AppState| {
                s.inspect_apply(index);
            }),
        );
    }
    if ai_blocker.is_none() {
        actions = actions.child(
            button(p, "Ask AI to fix", false)
                .key(format!("inspect-ai-fix-{index}"))
                .label("Ask AI to fix this problem within its local repair area")
                .help(
                    "Start an AI repair confined to this problem's elements and their \
                     attached dependents; it never widens to the whole drawing",
                )
                .on_press_tx(move |s: &mut AppState, tx: &mut rune::Tx| {
                    s.request_inspect_fix(index, tx);
                }),
        );
    }
    if armed {
        actions = actions.child(
            button(p, "Cancel", false)
                .key(format!("inspect-cancel-{index}"))
                .label("Discard this fix preview; nothing changes")
                .help("Discard the preview; the drawing is unchanged")
                .on_press(|s: &mut AppState| {
                    s.cancel_inspect_preview();
                }),
        );
    }
    body = body.child(actions);
    body
}

/// The floating inspector panel, toggled by the chrome's "Inspect" button or Alt+I.
pub(super) fn panel_view(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    if !s.inspect.open {
        return root;
    }
    let panel_w = panel_width(p.scale).min((w - 32.0).max(240.0));
    let x = (w - panel_w - 16.0).max(8.0);
    let bottom_reserve = if minimap_shown {
        20.0 + super::minimap::MINIMAP_H + 12.0
    } else {
        76.0
    };
    let max_h = (h - 72.0 - bottom_reserve).max(140.0);
    let filtered = s.inspect_filtered();
    let shown = s.inspect_shown();
    let blocking = s
        .inspect
        .report
        .as_ref()
        .map_or(0, |r| r.count(Severity::Blocking));
    let warnings = s
        .inspect
        .report
        .as_ref()
        .map_or(0, |r| r.count(Severity::Warning));
    let notes = s
        .inspect
        .report
        .as_ref()
        .map_or(0, |r| r.count(Severity::Info));
    let scope_button = |scope: InspectScope, key: &str, label: &str, help: &'static str| {
        button(p, label, s.inspect.scope == scope)
            .key(key.to_owned())
            .label(help)
            .help(help)
            .on_press(move |s: &mut AppState| s.set_inspect_scope(scope))
    };
    let export_label = match s.inspect.export {
        InspectExport::Dialog => format!(
            "Detail at dialog {}x{}",
            s.export.width.text.trim(),
            s.export.height.text.trim()
        ),
        judge => format!("Detail at {}", judge.label()),
    };
    let severity_label = match s.inspect.min_severity {
        None => "All severities",
        Some(Severity::Blocking) => "Blocking only",
        Some(_) => "Blocking + warnings",
    };
    let mut body = col().key("inspect-body").gap(p.sp(8.0).max(5.0)).w_full();
    body = body.child(
        row()
            .gap(p.sp(6.0).max(4.0))
            .items_center()
            .w_full()
            .child(small(p, "QUALITY"))
            .child(title(p, "Inspector").grow(1.0))
            .child(
                button(p, "Close", false)
                    .key("inspect-close")
                    .label("Close the inspector")
                    .help(shortcut_label("Close the inspector (Alt+I)"))
                    .on_press(|s: &mut AppState| {
                        s.close_inspect_panel();
                    }),
            ),
    );
    if s.inspect.report.is_some() {
        body = body.child(small(
            p,
            format!("{blocking} blocking \u{00b7} {warnings} warnings \u{00b7} {notes} notes"),
        ));
    }
    if let Some(report) = &s.inspect.report {
        body = body.child(small(p, report.target.label()).key("inspect-target"));
    }
    body = body.child(
        row()
            .key("inspect-scope")
            .gap(p.sp(5.0).max(3.0))
            .items_center()
            .child(scope_button(
                InspectScope::Full,
                "inspect-scope-full",
                "Full",
                "Inspect the whole drawing",
            ))
            .child(scope_button(
                InspectScope::Selection,
                "inspect-scope-selection",
                "Selection",
                "Inspect only the current selection",
            ))
            .child(scope_button(
                InspectScope::Region,
                "inspect-scope-region",
                "Region",
                "Inspect only the marked region",
            )),
    );
    body = body.child(
        row()
            .key("inspect-scan")
            .gap(p.sp(5.0).max(3.0))
            .items_center()
            .w_full()
            .child(
                button(p, &*export_label, false)
                    .key("inspect-export")
                    .label("Export size the detail checks assume")
                    .help("Cycle the export size: dialog size, 1,600 px, or 3,200 px")
                    .grow(1.0)
                    .on_press(|s: &mut AppState| s.cycle_inspect_export()),
            )
            .child(
                button(
                    p,
                    if s.inspect_stale() {
                        "Inspect"
                    } else {
                        "Refresh"
                    },
                    s.inspect_stale(),
                )
                .key("inspect-refresh")
                .label("Scan the drawing now")
                .help("Scan now; scanning otherwise happens only when the panel opens")
                .on_press(|s: &mut AppState| s.run_inspect()),
            ),
    );
    body = body.child(
        row()
            .key("inspect-filters")
            .gap(p.sp(5.0).max(3.0))
            .items_center()
            .child(
                button(p, severity_label, s.inspect.min_severity.is_some())
                    .key("inspect-severity")
                    .label("Filter by severity")
                    .help("Cycle: all severities, blocking only, blocking and warnings")
                    .on_press(|s: &mut AppState| s.cycle_inspect_severity()),
            )
            .child(
                button(
                    p,
                    s.inspect.category.unwrap_or("All categories"),
                    s.inspect.category.is_some(),
                )
                .key("inspect-category")
                .label("Filter by category")
                .help("Cycle through the categories this report contains")
                .on_press(|s: &mut AppState| s.cycle_inspect_category()),
            ),
    );
    if s.inspect_stale() && s.inspect.report.is_some() {
        body = body.child(small(
            p,
            "Drawing or settings changed since the last scan \u{2014} Refresh rescans.",
        ));
    }
    if let Some(blocked) = inspect_edit_blocked(s) {
        body = body
            .child(super::muted_wrap(p, format!("Fixes are paused: {blocked}")).key("inspect-blocked"));
    }
    if !s.inspect.message.is_empty() {
        body = body.child(
            text(s.inspect.message.clone())
                .key("inspect-message")
                .w_full()
                .min_w(0.0)
                .wrap_anywhere()
                .font(p.font_label())
                .color(p.muted),
        );
    }
    let mut list = col().key("inspect-list").gap(p.sp(5.0).max(3.0)).w_full();
    if s.inspect.report.is_none() {
        if s.inspect.message.is_empty() {
            list = list.child(super::muted_wrap(
                p,
                "No inspection yet. Press Inspect to scan.",
            ));
        }
    } else if filtered.is_empty() {
        let total = s.inspect.report.as_ref().map_or(0, |r| r.total);
        let truncated = s.inspect.report.as_ref().is_some_and(|r| r.truncated);
        list = list.child(super::muted_wrap(
            p,
            if total == 0 && truncated {
                "No problems found in the checked part; the inspection was truncated, so unchecked elements may still have problems."
            } else if total == 0 {
                "No problems found."
            } else {
                "No problems match these filters."
            },
        ));
    } else {
        for (index, finding) in filtered.iter().enumerate().take(shown) {
            list = list.child(finding_row(s, finding, index, p));
        }
        if shown < filtered.len() {
            list = list.child(
                button(
                    p,
                    format!("Show more ({shown} of {})", filtered.len()),
                    false,
                )
                .key("inspect-more")
                .label("Show more findings")
                .on_press(|s: &mut AppState| s.inspect_show_more()),
            );
        }
    }
    if let Some(report) = &s.inspect.report
        && report.truncated
    {
        list = list.child(
            super::muted_wrap(
                p,
                "Report capped (2,000 findings over 5,000 elements); some problems may not be listed.",
            )
            .key("inspect-truncated"),
        );
    }
    body = body.child(list);
    // The scroll is the panel's direct child, as in the layers and AI panels,
    // so the panel's max_h caps the scroll viewport instead of overflowing it.
    let scroll = col()
        .key("inspect-scroll")
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    root.child(
        panel(p)
            .key("inspect-panel")
            .absolute(x, 72.0)
            .w(panel_w)
            .max_h(max_h)
            .padding(p.sp(12.0).max(8.0))
            .child(scroll),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rect_at, state};
    use crate::view;
    use rune::{Env, Runtime};

    fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            view::view,
            (w, h),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect_of(rt, key);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    fn clipped_state() -> AppState {
        let mut s = state();
        let mut e = rect_at("tiny", 40.0, 40.0);
        e.w = 160.0;
        e.h = 30.0;
        e.label = Some("Quarterly results".into());
        e.style.font_size = Some(40.0);
        s.store.document.elements.push(e);
        s.store.document.elements.push(rect_at("ok", 400.0, 40.0));
        s
    }

    fn clipped_row(rt: &Runtime<AppState>) -> usize {
        rt.state
            .inspect_filtered()
            .iter()
            .position(|f| f.code == "text_clipped" && f.ids == ["tiny"])
            .expect("clipped finding in the report")
    }

    #[test]
    fn the_chrome_button_opens_the_panel_with_real_findings() {
        let mut rt = rt_sized(clipped_state(), 1200.0, 800.0);
        assert!(!has(&rt, "inspect-panel"));
        click(&mut rt, "inspect-toggle");
        assert!(has(&rt, "inspect-panel"), "panel after toggle");
        assert!(has(&rt, "inspect-refresh"));
        assert!(has(&rt, "inspect-scope-full"));
        assert!(has(&rt, "inspect-export"));
        let index = clipped_row(&rt);
        assert!(has(&rt, &format!("inspect-finding-{index}")));
        assert!(has(&rt, &format!("inspect-go-{index}")));
        assert!(has(&rt, &format!("inspect-apply-{index}")));
        click(&mut rt, "inspect-close");
        assert!(!has(&rt, "inspect-panel"));
    }

    #[test]
    fn go_to_selects_and_focuses_clear_of_the_panel() {
        let mut rt = rt_sized(clipped_state(), 920.0, 640.0);
        click(&mut rt, "inspect-toggle");
        let index = clipped_row(&rt);
        click(&mut rt, &format!("inspect-go-{index}"));
        assert_eq!(rt.state.selected, vec!["tiny".to_string()]);
        // The element centre lands in the unobstructed rect, not under the panel.
        let [sx, sy] = rt.state.world_to_screen(120.0, 55.0);
        let clear = rt.state.unobstructed_canvas_rect();
        assert!(
            sx >= clear[0] && sx <= clear[2] && sy >= clear[1] && sy <= clear[3],
            "centre ({sx}, {sy}) outside the unobstructed rect {clear:?}"
        );
        let panel = rect_of(&rt, "inspect-panel");
        let under_panel = sx >= panel[0]
            && sx <= panel[0] + panel[2]
            && sy >= panel[1]
            && sy <= panel[1] + panel[3];
        assert!(
            !under_panel,
            "centre ({sx}, {sy}) is under the panel {panel:?}"
        );
    }

    #[test]
    fn apply_fix_previews_then_applies_and_undoes_from_the_panel() {
        let mut rt = rt_sized(clipped_state(), 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        let index = clipped_row(&rt);
        let height = |rt: &Runtime<AppState>| {
            rt.state
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == "tiny")
                .unwrap()
                .h
        };
        assert_eq!(height(&rt), 30.0);
        click(&mut rt, &format!("inspect-apply-{index}"));
        assert_eq!(height(&rt), 30.0, "first press only previews");
        assert_eq!(rt.state.selected, vec!["tiny".to_string()]);
        click(&mut rt, &format!("inspect-apply-{index}"));
        assert!(
            height(&rt) > 30.0,
            "second press applies, got {}",
            height(&rt)
        );
        click(&mut rt, "undo");
        assert_eq!(height(&rt), 30.0, "one undo restores the box");
    }

    #[test]
    fn a_locked_finding_offers_no_apply_button() {
        let mut s = clipped_state();
        s.store.document.elements[0].locked = true;
        let mut rt = rt_sized(s, 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        let index = clipped_row(&rt);
        assert!(has(&rt, &format!("inspect-locked-{index}")));
        assert!(!has(&rt, &format!("inspect-apply-{index}")));
        assert!(has(&rt, &format!("inspect-go-{index}")), "still navigable");
    }

    #[test]
    fn the_severity_filter_narrows_without_rescanning() {
        let mut rt = rt_sized(clipped_state(), 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        let revision = rt.state.inspect.report.as_ref().map(|r| r.total);
        click(&mut rt, "inspect-severity");
        assert_eq!(
            rt.state.inspect.report.as_ref().map(|r| r.total),
            revision,
            "filtering reuses the cached report"
        );
        assert!(
            rt.state
                .inspect_filtered()
                .iter()
                .all(|f| f.severity == Severity::Blocking),
            "blocking-only filter keeps only blocking findings"
        );
    }

    #[test]
    fn preview_shows_actual_geometry_and_cancel_discards_it() {
        let mut rt = rt_sized(clipped_state(), 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        assert!(has(&rt, "inspect-target"), "the target is legible");
        let index = clipped_row(&rt);
        click(&mut rt, &format!("inspect-apply-{index}"));
        assert!(
            has(&rt, &format!("inspect-preview-{index}-tiny")),
            "actual before/after geometry is shown"
        );
        assert!(has(&rt, &format!("inspect-cancel-{index}")));
        assert!(rt.state.inspect_preview().is_some());
        click(&mut rt, &format!("inspect-cancel-{index}"));
        assert!(rt.state.inspect_preview().is_none(), "cancel discards");
        assert!(!has(&rt, &format!("inspect-cancel-{index}")));
        assert_eq!(
            rt.state.store.document.elements[0].h, 30.0,
            "nothing changed"
        );
    }

    #[test]
    fn a_truncated_report_is_not_shown_as_clean() {
        let mut rt = rt_sized(clipped_state(), 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        {
            let report = rt.state.inspect.report.as_mut().expect("report");
            report.findings.clear();
            report.total = 0;
            report.truncated = true;
        }
        click(&mut rt, "inspect-severity");
        assert!(has(&rt, "inspect-truncated"), "truncation is disclosed");
    }

    fn ai_button_state(client: bool) -> AppState {
        let mut s = clipped_state();
        s.store
            .document
            .elements
            .push(rect_at("far1", 3000.0, 1500.0));
        s.store
            .document
            .elements
            .push(rect_at("far2", 100.0, 1800.0));
        if client {
            s.client = Some(crate::ai::Client::dummy_for_test());
        }
        s
    }

    #[test]
    fn ask_ai_fix_button_sits_beside_apply_and_queues_a_scoped_job() {
        let mut s = ai_button_state(true);
        // Overlaps the repair area without owning `tiny`: the job queues.
        s.claims
            .request(
                &s.store.document,
                crate::claims::Holder::Run {
                    session: "blocker".into(),
                },
                crate::claims::Area::Region([-100.0, -100.0, 0.0, 0.0]),
                "blocker",
                false,
            )
            .unwrap();
        let mut rt = rt_sized(s, 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        let index = clipped_row(&rt);
        assert!(
            has(&rt, &format!("inspect-apply-{index}")),
            "deterministic fix beside it"
        );
        assert!(
            has(&rt, &format!("inspect-ai-fix-{index}")),
            "Ask AI to fix beside Apply"
        );
        click(&mut rt, &format!("inspect-ai-fix-{index}"));
        assert_eq!(rt.state.jobs.len(), 1, "one job queued");
        let job = &rt.state.jobs[0];
        assert!(
            matches!(job.area, crate::claims::Area::Elements { .. }),
            "scoped to the finding, not the whole drawing: {:?}",
            job.area
        );
        let tag = job
            .inspect_fix
            .as_ref()
            .expect("job tagged with its finding");
        assert_eq!(tag.allowlist, vec!["tiny".to_string()]);
    }

    #[test]
    fn ask_ai_fix_is_hidden_with_a_reason_when_offline_or_locked() {
        // Offline: no client, the button is hidden and the reason shows.
        let mut rt = rt_sized(ai_button_state(false), 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        let index = clipped_row(&rt);
        assert!(!has(&rt, &format!("inspect-ai-fix-{index}")));
        assert!(has(&rt, &format!("inspect-ai-blocked-{index}")));
        // Locked: still navigable, but neither fix can run.
        let mut s = ai_button_state(true);
        s.store.document.elements[0].locked = true;
        let mut rt = rt_sized(s, 1200.0, 800.0);
        click(&mut rt, "inspect-toggle");
        let index = clipped_row(&rt);
        assert!(has(&rt, &format!("inspect-locked-{index}")));
        assert!(!has(&rt, &format!("inspect-ai-fix-{index}")));
        assert!(has(&rt, &format!("inspect-ai-blocked-{index}")));
        assert!(has(&rt, &format!("inspect-go-{index}")), "still navigable");
    }

    #[test]
    fn the_panel_fits_a_short_window() {
        let mut rt = rt_sized(clipped_state(), 920.0, 640.0);
        click(&mut rt, "inspect-toggle");
        let [x, y, w, h] = rect_of(&rt, "inspect-panel");
        assert!(x + w <= 920.0, "panel right edge {x}+{w} past the window");
        assert!(y + h <= 640.0, "panel bottom {y}+{h} past the window");
    }
}
