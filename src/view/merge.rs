//! The merge review: the analysis card, the drop card, the Merge panel on the right, and the change marks
//! and conflict boxes drawn over the canvas. The state is in app/merge.rs.
use super::{Palette, button, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::merge::{Filter, MergeReview, Stage, analysis_line};
use crate::merge::engine::{Choice, Hunk, HunkKind, What};
use crate::scene::Viewport;
use rune::{Color, El, col, el, row, text, text_input};

const ADDED: &str = "#2f9e44";
const CHANGED: &str = "#1971c2";
const DELETED: &str = "#e03131";
const HUNK: &str = "#f08c00";

fn colour(hex: &str, fallback: Color) -> Color {
    rune::color::hex(hex).unwrap_or(fallback)
}

/// The analysis card: the line, then Review, Add as separate content, Cancel.
pub(super) fn start_card(body: El, s: &AppState, p: &Palette) -> El {
    let Some(review) = s.merge.as_ref() else {
        return body;
    };
    let heading = if review.compare { "COMPARE" } else { "MERGE" };
    let review_label = if review.compare { "Compare" } else { "Review" };
    let mut actions = row().w_full().gap(8.0).items_center().child(
        button(p, review_label, true)
            .key("merge-review")
            .grow(1.0)
            .on_press(|s: &mut AppState| s.review_merge()),
    );
    if !review.compare {
        actions = actions.child(
            button(p, "Add as separate content", false)
                .key("merge-separate")
                .on_press(|s: &mut AppState| s.merge_as_separate()),
        );
    }
    actions = actions.child(
        button(p, "Cancel", false)
            .key("merge-cancel")
            .on_press(|s: &mut AppState| s.cancel_merge()),
    );
    body.child(small(p, heading))
        .child(title(p, format!("With {}", review.name)))
        .child(
            text(analysis_line(review))
                .font(p.font_body())
                .color(p.ink)
                .wrap(),
        )
        .child(small(
            p,
            "Nothing changes until you press Apply merge. The whole merge is one undo step.",
        ))
        .child(actions)
}

/// The drop card: a drawing dropped on the canvas is opened or merged into this one.
pub(super) fn drop_card(body: El, s: &AppState, p: &Palette) -> El {
    let name = s
        .drop_path
        .as_deref()
        .map(crate::app::files::label)
        .unwrap_or_else(|| "this drawing".into());
    body.child(small(p, "DROPPED DRAWING"))
        .child(title(p, name))
        .child(small(
            p,
            "Open it in its own window, or merge it into this drawing.",
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    button(p, "Open", false)
                        .key("drop-open")
                        .grow(1.0)
                        .on_press(|s: &mut AppState| s.open_dropped_drawing()),
                )
                .child(
                    button(p, "Merge into this drawing", true)
                        .key("drop-merge")
                        .grow(1.0)
                        .on_press(|s: &mut AppState| s.merge_dropped_drawing()),
                )
                .child(
                    button(p, "Cancel", false)
                        .key("drop-cancel")
                        .on_press(|s: &mut AppState| s.cancel_dropped_drawing()),
                ),
        )
}

/// What the Merge panel's rows and filters say about a hunk's choice.
fn choice_key(hunk: &Hunk, review: &MergeReview) -> &'static str {
    match &hunk.choice {
        Some(Choice::Ours) => "ours",
        Some(Choice::Theirs) => "theirs",
        Some(Choice::Both) => "both",
        Some(Choice::Elements(_)) if review.ai.contains_key(&hunk.id) => "ai",
        Some(Choice::Elements(_)) => "edit",
        None => "",
    }
}

/// The conflict boxes, the change marks and the ghosts of deleted elements, over the canvas. The
/// review draws nothing until it is in the Reviewing stage.
pub(super) fn overlays(
    mut root: El,
    s: &AppState,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    let Some(review) = s.merge.as_ref() else {
        return root;
    };
    if review.stage != Stage::Reviewing {
        return root;
    }
    let Some(doc) = s.preview.as_ref() else {
        return root;
    };
    let to_screen = |x: f32, y: f32| {
        [
            x * viewport.zoom + viewport.pan_x,
            y * viewport.zoom + viewport.pan_y,
        ]
    };
    let screen_rect = |[x, y, rw, rh]: [f32; 4]| {
        let [x0, y0] = to_screen(x, y);
        let [x1, y1] = to_screen(x + rw, y + rh);
        (x0, y0, x1 - x0, y1 - y0)
    };
    let green = colour(ADDED, p.accent);
    let blue = colour(CHANGED, p.accent);
    let red = colour(DELETED, p.accent);
    let orange = colour(HUNK, p.accent);

    // Change marks for what theirs changed and was applied without a choice.
    for change in &review.result.applied {
        if review.reverts.contains(&change.id) {
            continue;
        }
        match change.what {
            What::Added | What::Changed => {
                let Some(e) = doc.elements.iter().find(|e| e.id == change.id) else {
                    continue;
                };
                let [x, y, rw, rh] = crate::canvas_api::geometry::element_bounds(doc, e);
                let (x0, y0, rw, rh) = screen_rect([x, y, rw, rh]);
                let stroke = if change.what == What::Added {
                    green
                } else {
                    blue
                };
                root = root.child(
                    el().key(format!("merge-mark-{}", change.id))
                        .absolute(x0 - 3.0, y0 - 3.0)
                        .size(rw + 6.0, rh + 6.0)
                        .border(2.0, stroke)
                        .radius(4.0),
                );
            }
            What::Deleted => {
                // The element is gone from the result; its last place in ours is the ghost.
                let Some(e) = s.store.document.elements.iter().find(|e| e.id == change.id) else {
                    continue;
                };
                let [x, y, rw, rh] =
                    crate::canvas_api::geometry::element_bounds(&s.store.document, e);
                root = super::canvas::dashed_claim_box(
                    root,
                    &format!("merge-ghost-{}", change.id),
                    Some([x, y, x + rw, y + rh]),
                    red,
                    "deleted by them".into(),
                    [w, h],
                    viewport,
                );
            }
        }
    }

    // One box per conflict hunk (and per overlap), numbered, with its choice bar below.
    for hunk in &review.result.hunks {
        let [x, y, rw, rh] = hunk.area;
        let (x0, y0, bw, bh) = screen_rect([x, y, rw, rh]);
        let choice = choice_key(hunk, review);
        let is_conflict = hunk.kind == HunkKind::Conflict;
        let caption = if is_conflict {
            format!("{} · conflict", hunk.id)
        } else {
            format!("{} · overlap", hunk.id)
        };
        root = root.child(
            el().key(format!("merge-box-{}", hunk.id))
                .absolute(x0, y0)
                .size(bw, bh)
                .border(2.0, orange)
                .radius(4.0),
        );
        root = root.child(
            el().key(format!("merge-box-{}-label", hunk.id))
                .absolute(x0 + 4.0, y0 - 20.0)
                .px(6.0)
                .py(2.0)
                .radius(5.0)
                .fill(orange)
                .child(
                    text(caption)
                        .font(rune::tok::type_::LABEL)
                        .color(Color::WHITE),
                ),
        );
        // Kept clear of the navigation bar along the bottom edge.
        let bar_y = (y0 + bh + 6.0).min(h - 110.0).max(8.0);
        let mut bar = row()
            .key(format!("merge-bar-{}", hunk.id))
            .absolute(x0.max(8.0), bar_y)
            .gap(4.0)
            .items_center();
        for (label, side) in [("Ours", "ours"), ("Theirs", "theirs"), ("Both", "both")] {
            let id = hunk.id.clone();
            let side = side.to_string();
            bar = bar.child(
                button(p, label, choice == side)
                    .key(format!("merge-{}-{}", hunk.id, side))
                    .on_press(move |s: &mut AppState| s.merge_choose(&id, &side)),
            );
        }
        let id = hunk.id.clone();
        bar = bar.child(
            button(p, "AI merge", choice == "ai")
                .key(format!("merge-{}-ai", hunk.id))
                .on_press(move |s: &mut AppState| s.merge_ai_hunk(&id)),
        );
        let id = hunk.id.clone();
        bar = bar.child(
            button(p, "Edit", choice == "edit")
                .key(format!("merge-{}-edit", hunk.id))
                .on_press(move |s: &mut AppState| s.merge_begin_edit(&id)),
        );
        let id = hunk.id.clone();
        bar = bar.child(
            button(p, "Compare", false)
                .key(format!("merge-{}-compare", hunk.id))
                .on_press(move |s: &mut AppState| s.merge_toggle_compare(&id)),
        );
        root = root.child(bar);
    }
    root
}

/// The Merge panel on the right: the summary, the filters, one row per hunk and change, the open
/// hunk's text box (Edit) and its three versions (Compare), and the bottom bar.
pub(super) fn panel_view(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(review) = s.merge.as_ref() else {
        return root;
    };
    if review.stage != Stage::Reviewing {
        return root;
    }
    let width = 320.0_f32.min((w * 0.42).max(260.0));
    let left = (w - width - 12.0).max(0.0);
    let top = 72.0;
    // The bottom margin keeps the status pill and the navigation bar in view.
    let height = (h - top - 64.0).max(200.0);
    let open = review.open();
    let conflicts = review.conflicts();

    let mut filters = row().w_full().gap(4.0).items_center();
    for (label, filter, key) in [
        ("All", Filter::All, "merge-filter-all"),
        ("Conflicts", Filter::Conflicts, "merge-filter-conflicts"),
        ("Theirs", Filter::Theirs, "merge-filter-theirs"),
        ("Ours", Filter::Ours, "merge-filter-ours"),
    ] {
        filters = filters.child(
            button(p, label, review.filter == filter)
                .key(key)
                .on_press(move |s: &mut AppState| s.merge_set_filter(filter)),
        );
    }

    let mut rows = col().w_full().gap(4.0);
    let show_hunks = matches!(
        review.filter,
        Filter::All | Filter::Conflicts | Filter::Ours
    );
    let show_changes = matches!(review.filter, Filter::All | Filter::Theirs);
    for hunk in &review.result.hunks {
        if review.filter == Filter::Ours && choice_key(hunk, review) != "ours" {
            continue;
        }
        if !show_hunks {
            continue;
        }
        let state = match choice_key(hunk, review) {
            "" => "needs a choice".to_string(),
            "ai" => format!(
                "AI · {}",
                review.ai.get(&hunk.id).cloned().unwrap_or_default()
            ),
            key => key.to_string(),
        };
        let kind = if hunk.kind == HunkKind::Conflict {
            "Conflict"
        } else {
            "Overlap"
        };
        let id = hunk.id.clone();
        rows = rows.child(
            button(
                p,
                format!("{}  {kind} · {state}", hunk.id),
                review.compare_hunk.as_deref() == Some(&hunk.id),
            )
            .key(format!("merge-row-{}", hunk.id))
            .w_full()
            .on_press(move |s: &mut AppState| {
                s.merge_frame_hunk(&id);
                s.merge_toggle_compare(&id);
            }),
        );
    }
    if show_changes {
        for change in &review.result.applied {
            let verb = match change.what {
                What::Added => "added",
                What::Changed => "changed",
                What::Deleted => "deleted",
            };
            let reverted = review.reverts.contains(&change.id);
            let id = change.id.clone();
            let label = if reverted {
                format!("{}  kept ours", change.id)
            } else {
                format!("{}  {verb} by them", change.id)
            };
            rows = rows.child(
                row()
                    .w_full()
                    .gap(4.0)
                    .items_center()
                    .child(small(p, label).grow(1.0))
                    .child(
                        button(p, if reverted { "Take theirs" } else { "Keep ours" }, false)
                            .key(format!("merge-revert-{}", change.id))
                            .on_press(move |s: &mut AppState| s.merge_toggle_revert(&id)),
                    ),
            );
        }
    }
    if let Some(hunk) = review
        .compare_hunk
        .as_deref()
        .and_then(|id| review.hunk(id))
    {
        let mut card = col()
            .w_full()
            .gap(3.0)
            .padding(6.0)
            .radius(6.0)
            .fill(p.wash);
        card = card.child(small(p, format!("BOX {} · base, ours, theirs", hunk.id)));
        for (label, pick) in [("base", 0), ("ours", 1), ("theirs", 2)] {
            for (id, sides) in &hunk.members {
                let e = match pick {
                    0 => &sides.base,
                    1 => &sides.ours,
                    _ => &sides.theirs,
                };
                let line = match e {
                    Some(e) => format!("{label}  {id}  {}  at {:.0},{:.0}", e.kind, e.x, e.y),
                    None => format!("{label}  {id}  (absent)"),
                };
                card = card.child(text(line).font(p.font_label()).color(p.muted).wrap());
            }
        }
        rows = rows.child(card);
    }
    if let Some(hunk_id) = review.editing.as_deref() {
        rows = rows.child(small(
            p,
            format!("EDITING BOX {hunk_id} · elements as JSON"),
        ));
        rows = rows.child(
            col()
                .w_full()
                .min_h(140.0)
                .max_h(240.0)
                .radius(6.0)
                .fill(p.wash)
                .key("merge-edit-scroll")
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    text_input(&s.merge_text, p.font_label())
                        .key("merge-edit-input")
                        .label("Elements of this box")
                        .on_edit(|s: &mut AppState| &mut s.merge_text),
                ),
        );
        rows = rows.child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    button(p, "Done editing", true)
                        .key("merge-edit-done")
                        .grow(1.0)
                        .on_press(|s: &mut AppState| s.merge_finish_edit()),
                )
                .child(
                    button(p, "Cancel edit", false)
                        .key("merge-edit-cancel")
                        .on_press(|s: &mut AppState| s.merge_cancel_edit()),
                ),
        );
    }

    let apply_label = if open == 0 {
        "Apply merge".to_string()
    } else {
        format!("Apply and keep ours for {open} unresolved")
    };
    let mut footer = col().w_full().gap(6.0);
    footer = footer.child(
        row()
            .w_full()
            .gap(6.0)
            .child(
                button(p, "Take all theirs", false)
                    .key("merge-all-theirs")
                    .grow(1.0)
                    .on_press(|s: &mut AppState| s.merge_take_all("theirs")),
            )
            .child(
                button(p, "Take all ours", false)
                    .key("merge-all-ours")
                    .grow(1.0)
                    .on_press(|s: &mut AppState| s.merge_take_all("ours")),
            ),
    );
    let apply = button(p, apply_label, true)
        .key("merge-apply")
        .w_full()
        .on_press(move |s: &mut AppState| s.apply_merge(open > 0));
    footer = footer.child(apply);
    footer = footer.child(
        button(p, "Cancel", false)
            .key("merge-bottom-cancel")
            .w_full()
            .on_press(|s: &mut AppState| s.cancel_merge()),
    );

    let header = col()
        .w_full()
        .gap(2.0)
        .child(small(p, if review.compare { "COMPARE" } else { "MERGE" }))
        .child(
            text(format!("Merging {}", review.name))
                .font(p.font_heading())
                .color(p.ink)
                .wrap(),
        )
        .child(
            text(analysis_line(review))
                .font(p.font_label())
                .color(p.ink)
                .wrap(),
        )
        .child(if conflicts > 0 {
            small(
                p,
                format!("{open} of {conflicts} conflicts still need a choice"),
            )
        } else {
            small(p, "No conflicts")
        });

    let card = panel(p)
        .key("merge-panel")
        .absolute(left, top)
        .size(width, height)
        .padding(12.0)
        .gap(8.0)
        .child(header)
        .child(filters)
        .child(scroll_body("merge-rows-scroll", rows).grow(1.0))
        .child(footer);
    root.child(card)
}
