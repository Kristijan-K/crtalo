//! The auto-layout panel: scope, engine, direction, gaps and the relevant
//! options, with the plan previewed on the real canvas behind it. State and
//! behaviour live in crate::app::layoutui; this module only draws it. Nothing
//! here recomputes a layout: the view reads the cached summary and preview.
use super::{Palette, button, panel, scroll_body, small, title};
use crate::app::layoutui::{
    DirectionMode, LAYOUT_GAP_STEP, ScopeProfile, SpacingMode, columns_relevant, direction_mode,
    engine_unavailable_reason, reroute_relevant, root_relevant, spacing_mode,
};
use crate::app::{AppState, LayoutScope};
use crate::canvas_api::auto_layout::{Direction, LayoutKind};
use rune::tok::type_;
use rune::{El, col, el, row, text, text_input};

/// Panel engine order (Graph is merged into Flow in the UI).
const PANEL_KINDS: [LayoutKind; 10] = [
    LayoutKind::Auto,
    LayoutKind::Flow,
    LayoutKind::Tree,
    LayoutKind::MindMap,
    LayoutKind::Radial,
    LayoutKind::Swimlane,
    LayoutKind::Erd,
    LayoutKind::Sequence,
    LayoutKind::Grid,
    LayoutKind::Masonry,
];

fn engine_label(kind: LayoutKind, profile: &ScopeProfile) -> &'static str {
    match kind {
        LayoutKind::Auto => "Auto",
        LayoutKind::Flow if profile.edge_count == 0 => "Line",
        LayoutKind::Flow | LayoutKind::Graph => "Flow",
        LayoutKind::Tree => "Tree",
        LayoutKind::MindMap => "Mind map",
        LayoutKind::Radial => "Radial",
        LayoutKind::Swimlane => "Swimlane",
        LayoutKind::Erd => "ERD",
        LayoutKind::Sequence => "Sequence",
        LayoutKind::Grid => "Grid",
        LayoutKind::Masonry => "Masonry",
    }
}

fn engine_help(kind: LayoutKind, resolved: LayoutKind, profile: &ScopeProfile) -> String {
    if kind == LayoutKind::Auto {
        let picked = engine_label(resolved, profile);
        let reason = match (resolved, profile.edge_count) {
            (LayoutKind::Grid, 0) => "equal-sized unconnected shapes",
            (LayoutKind::Flow, 0) => "aligned shapes",
            (LayoutKind::Flow | LayoutKind::Graph, _) => "connected flow",
            (LayoutKind::Tree, _) => "rooted hierarchy",
            (LayoutKind::Swimlane, _) => "swimlane containers",
            (LayoutKind::Erd, _) => "database tables",
            _ => "drawing structure",
        };
        return format!("Auto picked {picked} ({reason})");
    }
    match kind {
        LayoutKind::Flow if profile.edge_count == 0 => {
            "Single horizontal row or vertical column".to_owned()
        }
        LayoutKind::Flow | LayoutKind::Graph => {
            "Layered by connections; switch direction anytime".to_owned()
        }
        LayoutKind::Tree => "A tidy rooted tree or org chart".to_owned(),
        LayoutKind::MindMap => "One centre topic, connected branches left and right".to_owned(),
        LayoutKind::Radial => "Concentric rings around a highlighted centre".to_owned(),
        LayoutKind::Swimlane => "In rank order inside each lane".to_owned(),
        LayoutKind::Erd => "Tables layered by their relationships".to_owned(),
        LayoutKind::Sequence => "Participants in one row, lifelines first".to_owned(),
        LayoutKind::Grid => "Row-major grid in equal cells".to_owned(),
        LayoutKind::Masonry => "Each box joins the shortest column".to_owned(),
        LayoutKind::Auto => "Pick from lanes, tables, edges or a grid".to_owned(),
    }
}

fn muted_chip(p: &Palette, key: String, label: &str, reason: &str) -> El {
    el().key(key)
        .label(format!("{label} ({reason})"))
        .help(reason.to_owned())
        .padding(5.0)
        .radius(6.0)
        .border(1.0, p.border.alpha(0.5))
        .fill(p.wash.alpha(0.45))
        .child(text(label.to_owned()).font(type_::LABEL).color(p.muted.alpha(0.75)))
}

pub(super) fn panel_width(w: f32, scale: f32) -> f32 {
    (300.0 * scale)
        .round()
        .clamp(232.0, 300.0)
        .min((w - 24.0).max(200.0))
}

fn chip(p: &Palette, key: String, label: &str, active: bool) -> El {
    button(p, label, active)
        .key(key)
        .label(label.to_owned())
        .help(label.to_owned())
}

fn section(p: &Palette, label: &str, body: El) -> El {
    col().gap(5.0).w_full().child(small(p, label)).child(body)
}

fn gap_row(p: &Palette, label: &'static str, edit: &rune::TextEdit, horizontal: bool) -> El {
    let keys = if horizontal {
        ("layout-h-gap-less", "layout-h-gap", "layout-h-gap-more")
    } else {
        ("layout-v-gap-less", "layout-v-gap", "layout-v-gap-more")
    };
    let (less, field, more) = keys;
    row()
        .gap(6.0)
        .items_center()
        .w_full()
        .child(small(p, label).grow(1.0))
        .child(
            button(p, "−", false)
                .key(less)
                .label(format!("Smaller {label}"))
                .on_press(move |s: &mut AppState| s.step_layout_gap(horizontal, -LAYOUT_GAP_STEP)),
        )
        .child(
            text_input(edit, type_::BODY)
                .key(field)
                .label(label)
                .single_line()
                .on_edit(move |s: &mut AppState| {
                    if horizontal {
                        &mut s.layoutui.h_gap_text
                    } else {
                        &mut s.layoutui.v_gap_text
                    }
                })
                .on_submit(move |s: &mut AppState, _| s.submit_layout_gap(horizontal))
                .caret(p.accent, p.wash)
                .color(p.ink)
                .w(56.0)
                .h(32.0)
                .padding(6.0)
                .radius(6.0)
                .fill(p.wash),
        )
        .child(
            button(p, "+", false)
                .key(more)
                .label(format!("Larger {label}"))
                .on_press(move |s: &mut AppState| s.step_layout_gap(horizontal, LAYOUT_GAP_STEP)),
        )
}

/// Mounts the panel on the right when it is open; returns root unchanged
/// otherwise. The preview shows on the canvas behind it.
pub(super) fn panel_view(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    if !s.layoutui.open || s.modal != crate::app::Modal::None || s.canvas_only {
        return root;
    }
    let ui = &s.layoutui;
    let panel_w = panel_width(w, p.scale);
    let pad = p.sp(14.0).max(10.0);
    let gap = p.sp(10.0).max(6.0);
    let small_gap = p.sp(6.0).max(4.0);

    let header = row()
        .key("layout-header")
        .gap(small_gap)
        .w_full()
        .items_center()
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(small(p, "LAYOUT"))
                .child(title(p, "Auto-layout")),
        )
        .child(
            button(
                p,
                if ui.preview_on { "Preview ON" } else { "Preview OFF" },
                ui.preview_on,
            )
            .key("layout-preview-toggle")
            .label("Preview on canvas")
            .help("Show the plan on the drawing; nothing changes until Apply")
            .on_press(|s: &mut AppState| {
                let on = !s.layoutui.preview_on;
                s.set_layout_preview(on);
            }),
        )
        .child(
            button(p, "×", false)
                .key("layout-close")
                .label("Close auto-layout")
                .help("Close auto-layout (discards the preview)")
                .on_press(|s: &mut AppState| s.close_auto_layout()),
        );

    // Scope chips. Counts are live where they are cheap (selection length,
    // element total); the captured count stands in for the active scope.
    let selection_label = if ui.scope == LayoutScope::Selection {
        format!("Selection · {}", ui.scope_ids.len())
    } else {
        format!("Selection · {}", s.selected.len())
    };
    let region_label = if ui.scope == LayoutScope::Region {
        format!("Region · {}", ui.scope_ids.len())
    } else {
        "Region".to_owned()
    };
    let drawing_label = format!("Drawing · {}", s.store.document.elements.len());
    let mut scope_row = row()
        .key("layout-scope-row")
        .gap(small_gap)
        .w_full()
        .flex_wrap();
    scope_row = scope_row
        .child(
            chip(
                p,
                "layout-scope-selection".to_owned(),
                &selection_label,
                ui.scope == LayoutScope::Selection,
            )
            .on_press(|s: &mut AppState| s.set_layout_scope(LayoutScope::Selection)),
        )
        .child(
            chip(
                p,
                "layout-scope-region".to_owned(),
                &region_label,
                ui.scope == LayoutScope::Region,
            )
            .label("Region")
            .help("Lay out what the marked region holds")
            .on_press(|s: &mut AppState| s.set_layout_scope(LayoutScope::Region)),
        )
        .child(
            chip(
                p,
                "layout-scope-drawing".to_owned(),
                &drawing_label,
                ui.scope == LayoutScope::Drawing,
            )
            .on_press(|s: &mut AppState| s.set_layout_scope(LayoutScope::Drawing)),
        );
    let mut scope_section = section(p, "SCOPE", scope_row);
    if ui.scope_ids.is_empty()
        && let Some(note) = &ui.scope_note
    {
        scope_section = scope_section.child(
            text(note.clone())
                .font(type_::LABEL)
                .color(p.accent)
                .w_full()
                .wrap()
                .key("layout-scope-note"),
        );
    }

    let resolved_kind = s.resolved_layout_kind();
    let effective_kind = if ui.kind == LayoutKind::Graph {
        LayoutKind::Flow
    } else {
        ui.kind
    };

    // Engine chips: applicable first, then muted unavailable ones with reasons.
    let mut engines = row()
        .key("layout-kind-row")
        .gap(small_gap)
        .w_full()
        .flex_wrap();
    let mut disabled_chips = Vec::new();
    for &kind in &PANEL_KINDS {
        let label = engine_label(kind, &ui.profile);
        if let Some(reason) = engine_unavailable_reason(kind, &ui.profile) {
            disabled_chips.push(muted_chip(
                p,
                format!("layout-kind-{}", kind.name()),
                label,
                reason,
            ));
        } else {
            engines = engines.child(
                chip(
                    p,
                    format!("layout-kind-{}", kind.name()),
                    label,
                    effective_kind == kind,
                )
                .on_press(move |s: &mut AppState| s.set_layout_kind(kind)),
            );
        }
    }
    let help_text = engine_help(effective_kind, resolved_kind, &ui.profile);
    let mut engines_col = col().gap(5.0).w_full().child(engines).child(
        small(p, help_text)
            .w_full()
            .wrap()
            .key("layout-kind-help"),
    );
    if !disabled_chips.is_empty() {
        let mut disabled_row = row()
            .key("layout-kind-disabled-row")
            .gap(small_gap)
            .w_full()
            .flex_wrap();
        for c in disabled_chips {
            disabled_row = disabled_row.child(c);
        }
        engines_col = engines_col
            .child(small(p, "Needs arrows, lanes, tables, or varied sizes:"))
            .child(disabled_row);
    }

    // Direction chips: only shown when the resolved engine supports direction.
    let dir_mode = direction_mode(resolved_kind, &ui.profile);
    let default_dir = match resolved_kind {
        LayoutKind::Graph | LayoutKind::Erd | LayoutKind::Sequence => Direction::LeftRight,
        _ => Direction::TopDown,
    };
    let active_dir = ui.direction.unwrap_or(default_dir);
    let direction_section = match dir_mode {
        DirectionMode::None => None,
        DirectionMode::LineTwoWay => {
            let is_vert = matches!(active_dir, Direction::LeftRight | Direction::RightLeft);
            let r = row()
                .key("layout-dir-row")
                .gap(small_gap)
                .w_full()
                .flex_wrap()
                .child(
                    chip(p, "layout-dir-tb".to_owned(), "Horizontal", !is_vert)
                        .on_press(|s: &mut AppState| s.set_layout_direction(Some(Direction::TopDown))),
                )
                .child(
                    chip(p, "layout-dir-lr".to_owned(), "Vertical", is_vert)
                        .on_press(|s: &mut AppState| s.set_layout_direction(Some(Direction::LeftRight))),
                );
            Some(section(p, "DIRECTION", r))
        }
        DirectionMode::MindMapThreeWay => {
            let balanced = matches!(
                ui.direction,
                None | Some(Direction::TopDown) | Some(Direction::BottomUp)
            );
            let right_only = ui.direction == Some(Direction::LeftRight);
            let left_only = ui.direction == Some(Direction::RightLeft);
            let r = row()
                .key("layout-dir-row")
                .gap(small_gap)
                .w_full()
                .flex_wrap()
                .child(
                    chip(p, "layout-dir-default".to_owned(), "Balanced (L+R)", balanced)
                        .on_press(|s: &mut AppState| s.set_layout_direction(None)),
                )
                .child(
                    chip(p, "layout-dir-lr".to_owned(), "Right only", right_only)
                        .on_press(|s: &mut AppState| s.set_layout_direction(Some(Direction::LeftRight))),
                )
                .child(
                    chip(p, "layout-dir-rl".to_owned(), "Left only", left_only)
                        .on_press(|s: &mut AppState| s.set_layout_direction(Some(Direction::RightLeft))),
                );
            Some(section(p, "DIRECTION", r))
        }
        DirectionMode::SequenceTwoWay => {
            let r = row()
                .key("layout-dir-row")
                .gap(small_gap)
                .w_full()
                .flex_wrap()
                .child(
                    chip(
                        p,
                        "layout-dir-lr".to_owned(),
                        "Left-right",
                        active_dir != Direction::RightLeft,
                    )
                    .on_press(|s: &mut AppState| s.set_layout_direction(Some(Direction::LeftRight))),
                )
                .child(
                    chip(
                        p,
                        "layout-dir-rl".to_owned(),
                        "Right-left",
                        active_dir == Direction::RightLeft,
                    )
                    .on_press(|s: &mut AppState| s.set_layout_direction(Some(Direction::RightLeft))),
                );
            Some(section(p, "DIRECTION", r))
        }
        DirectionMode::FourWay => {
            let dirs: [(Direction, &str, &str); 4] = [
                (Direction::TopDown, "layout-dir-tb", "Top-down"),
                (Direction::LeftRight, "layout-dir-lr", "Left-right"),
                (Direction::RightLeft, "layout-dir-rl", "Right-left"),
                (Direction::BottomUp, "layout-dir-bt", "Bottom-up"),
            ];
            let mut r = row()
                .key("layout-dir-row")
                .gap(small_gap)
                .w_full()
                .flex_wrap();
            for (value, key, label) in dirs {
                r = r.child(
                    chip(p, key.to_owned(), label, active_dir == value)
                        .on_press(move |s: &mut AppState| s.set_layout_direction(Some(value))),
                );
            }
            Some(section(p, "DIRECTION", r))
        }
    };

    let sp_mode = spacing_mode(resolved_kind);
    let gaps = match sp_mode {
        SpacingMode::SingleRing => col()
            .gap(5.0)
            .w_full()
            .child(gap_row(p, "Ring spacing", &ui.h_gap_text, true)),
        SpacingMode::HorizontalOnly => col()
            .gap(5.0)
            .w_full()
            .child(gap_row(p, "Horizontal gap", &ui.h_gap_text, true)),
        SpacingMode::Both => col()
            .gap(5.0)
            .w_full()
            .child(gap_row(p, "Horizontal gap", &ui.h_gap_text, true))
            .child(gap_row(p, "Vertical gap", &ui.v_gap_text, false)),
    };

    let has_columns = columns_relevant(resolved_kind);
    let has_root = root_relevant(resolved_kind);
    let has_reroute = reroute_relevant(&ui.profile);
    let mut options = col().gap(5.0).w_full();
    if has_columns {
        let value = match ui.columns {
            Some(n) => n.to_string(),
            None => "Auto".to_owned(),
        };
        options = options.child(
            row()
                .gap(6.0)
                .items_center()
                .w_full()
                .child(small(p, "Columns").grow(1.0))
                .child(
                    button(p, "−", false)
                        .key("layout-columns-less")
                        .label("Fewer columns")
                        .on_press(|s: &mut AppState| s.step_layout_columns(-1)),
                )
                .child(small(p, value).key("layout-columns-value"))
                .child(
                    button(p, "+", false)
                        .key("layout-columns-more")
                        .label("More columns")
                        .on_press(|s: &mut AppState| s.step_layout_columns(1)),
                ),
        );
    }
    if has_root {
        let root_title = match resolved_kind {
            LayoutKind::MindMap | LayoutKind::Radial => "Centre",
            LayoutKind::Sequence => "First",
            _ => "Root",
        };
        let name = s
            .layout_root_name()
            .unwrap_or_else(|| "Auto".to_owned());
        options = options
            .child(
                row()
                    .gap(6.0)
                    .items_center()
                    .w_full()
                    .child(small(p, root_title).grow(1.0))
                    .child(small(p, name).key("layout-root-value").truncate())
                    .child(
                        button(p, "‹", false)
                            .key("layout-root-prev")
                            .label("Previous root")
                            .on_press(|s: &mut AppState| s.cycle_layout_root(-1)),
                    )
                    .child(
                        button(p, "›", false)
                            .key("layout-root-next")
                            .label("Next root")
                            .on_press(|s: &mut AppState| s.cycle_layout_root(1)),
                    )
                    .child(
                        button(p, "Auto", ui.root.is_none())
                            .key("layout-root-clear")
                            .label("Infer the root")
                            .on_press(|s: &mut AppState| s.clear_layout_root()),
                    ),
            )
            .child(
                small(
                    p,
                    format!("Click any shape on canvas to pick {root_title}"),
                )
                .w_full()
                .wrap()
                .key("layout-root-hint"),
            );
    }
    if has_reroute {
        options = options.child(
            chip(
                p,
                "layout-route-toggle".to_owned(),
                "Reroute connectors around boxes",
                ui.route_connectors,
            )
            .help("Reroute bound connectors orthogonally around boxes after laying out")
            .on_press(|s: &mut AppState| s.toggle_layout_route()),
        );
    }
    let options_section = (has_columns || has_root || has_reroute).then(|| section(p, "OPTIONS", options));

    // Compact plan strip (no shortcut boilerplate).
    let mut plan = col().gap(4.0).w_full();
    match (&ui.summary, ui.preview_doc.is_some(), ui.preview_on) {
        (Some(summary), true, _) => {
            plan = plan.child(
                text(summary.line_for(ui.kind, &ui.profile))
                    .key("layout-summary")
                    .font(type_::BODY)
                    .color(p.ink)
                    .w_full()
                    .wrap(),
            );
            for (i, warning) in summary.warnings.iter().take(2).enumerate() {
                plan = plan.child(
                    small(p, warning.clone())
                        .key(format!("layout-warning-{i}"))
                        .w_full()
                        .wrap(),
                );
            }
            if summary.warnings.len() > 2 {
                plan = plan.child(small(
                    p,
                    format!("+ {} more warnings", summary.warnings.len() - 2),
                ));
            }
        }
        (_, _, false) => {
            plan = plan.child(
                small(p, "Preview is off — turn Preview ON to see the plan.")
                    .w_full()
                    .wrap(),
            );
        }
        _ => {
            plan = plan.child(
                small(p, "Nothing to preview yet — choose a scope with objects.")
                    .w_full()
                    .wrap(),
            );
        }
    }
    if let Some(error) = &ui.error {
        plan = plan.child(
            text(error.clone())
                .key("layout-error")
                .font(type_::LABEL)
                .color(p.accent)
                .w_full()
                .wrap(),
        );
    }

    let mut body = col()
        .key("layout-body")
        .gap(gap)
        .w_full()
        .child(scope_section)
        .child(section(p, "LAYOUT", engines_col));
    if let Some(dir_sec) = direction_section {
        body = body.child(dir_sec);
    }
    if let Some(opt_sec) = options_section {
        body = body.child(opt_sec);
    }
    body = body.child(section(p, "SPACING", gaps)).child(plan);

    let mut footer = row()
        .key("layout-footer")
        .gap(small_gap)
        .w_full()
        .flex_wrap();
    if has_reroute {
        footer = footer.child(
            button(p, "Reroute only", false)
                .key("layout-reroute-only")
                .label("Reroute bound connectors only")
                .help("Reroute bound connectors around boxes without moving anything")
                .on_press(|s: &mut AppState| s.reroute_connectors_only()),
        );
    }
    footer = footer
        .child(
            button(p, "Cancel", false)
                .key("layout-cancel")
                .label("Cancel auto-layout")
                .help("Discard the preview and close")
                .on_press(|s: &mut AppState| s.close_auto_layout()),
        )
        .child(
            button(p, "Apply", true)
                .key("layout-apply")
                .label("Apply auto-layout")
                .help("Apply the layout as one undo step")
                .on_press(|s: &mut AppState| s.apply_auto_layout()),
        );

    let x = (w - panel_w - 20.0).max(8.0);
    // Under the top-right buttons, like the layers panel, so a short window
    // keeps as much of the panel (and the preview behind it) as possible.
    let top_y = 78.0;
    let bottom_reserve = if minimap_shown {
        20.0 + super::minimap::MINIMAP_H + 12.0
    } else {
        20.0 + 44.0 + 12.0
    };
    let max_h = (h - top_y - bottom_reserve).max(120.0);
    root.child(
        panel(p)
            .key("layout-panel")
            .absolute(x, top_y)
            .w(panel_w)
            .max_h(max_h)
            .padding(pad)
            .gap(gap)
            .child(header)
            .child(scroll_body("layout-scroll", body))
            .child(footer),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::Element;
    use rune::{Env, Runtime};

    fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            super::super::view,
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

    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.w = 96.0;
        e.h = 48.0;
        e
    }

    fn messy_selected() -> AppState {
        let mut s = state();
        s.store.document.elements.push(boxed("a", 213.0, 301.0));
        s.store.document.elements.push(boxed("b", 389.0, 313.0));
        s.store.document.elements.push(boxed("c", 600.0, 90.0));
        s.selected = vec!["a".into(), "b".into(), "c".into()];
        s
    }

    #[test]
    fn the_panel_is_absent_until_opened_then_offers_every_engine() {
        let mut rt = rt_sized(messy_selected(), 1200.0, 800.0);
        assert!(!has(&rt, "layout-panel"), "closed panel is not mounted");
        rt.state.open_auto_layout();
        rt.frame(0.02);
        assert!(has(&rt, "layout-panel"));
        for key in [
            "layout-close",
            "layout-scope-selection",
            "layout-scope-region",
            "layout-scope-drawing",
            "layout-kind-auto",
            "layout-kind-flow",
            "layout-kind-tree",
            "layout-kind-mindmap",
            "layout-kind-radial",
            "layout-kind-swimlane",
            "layout-kind-erd",
            "layout-kind-sequence",
            "layout-kind-grid",
            "layout-kind-masonry",
            "layout-h-gap",
            "layout-v-gap",
            "layout-preview-toggle",
            "layout-summary",
            "layout-cancel",
            "layout-apply",
        ] {
            assert!(has(&rt, key), "{key} is on the panel");
        }
        assert!(
            !has(&rt, "layout-kind-graph"),
            "graph is merged into flow in the UI"
        );
        assert!(
            !has(&rt, "layout-dir-row"),
            "grid has no dead direction controls"
        );
        assert!(
            !has(&rt, "layout-route-toggle"),
            "no bound connectors so reroute toggle is hidden"
        );
        assert!(
            !has(&rt, "layout-reroute-only"),
            "no bound connectors so reroute only is hidden"
        );
        assert!(
            rt.state.layout_preview_active(),
            "opening previews on the canvas"
        );
    }

    #[test]
    fn chips_replan_and_apply_through_the_panel() {
        let mut rt = rt_sized(messy_selected(), 1200.0, 800.0);
        rt.state.open_auto_layout();
        rt.frame(0.02);
        let before = rt.state.store.document.clone();
        click(&mut rt, "layout-kind-grid");
        assert_eq!(rt.state.layoutui.kind, LayoutKind::Grid);
        assert!(has(&rt, "layout-columns-value"), "grid shows its columns");
        click(&mut rt, "layout-columns-more");
        assert_eq!(rt.state.layoutui.columns, Some(1));
        click(&mut rt, "layout-scope-drawing");
        assert_eq!(rt.state.layoutui.scope, LayoutScope::Drawing);
        click(&mut rt, "layout-apply");
        assert!(!has(&rt, "layout-panel"), "apply closes the panel");
        assert_ne!(rt.state.store.document, before, "apply committed");
        assert!(rt.state.store.undo(), "apply is one undo step");
        assert_eq!(rt.state.store.document, before);
    }

    #[test]
    fn the_panel_stays_inside_a_small_window() {
        let mut s = messy_selected();
        s.open_auto_layout();
        let mut rt = rt_sized(s, 920.0, 640.0);
        rt.frame(0.02);
        assert!(has(&rt, "layout-panel"));
        let [x, y, w, h] = rect_of(&rt, "layout-panel");
        assert!(
            x >= 0.0 && y >= 0.0,
            "panel origin inside the window: {x},{y}"
        );
        assert!(x + w <= 920.0, "panel right edge {x}+{w} fits 920 wide");
        assert!(y + h <= 640.0, "panel bottom {y}+{h} fits 640 high");
        assert!(
            has(&rt, "layout-apply"),
            "footer stays reachable at 920x640"
        );
    }
}
