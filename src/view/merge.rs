//! The merge review: the analysis card, the drop card, the Merge panel on the right, the change marks and
//! conflict boxes over the canvas, the Compare pictures and the Edit bar. The state is in app/merge.rs.
use super::{Palette, button, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::merge::{
    Filter, MergeReview, Stage, Tag, analysis_line, fit_viewport, panel_left, panel_width,
};
use crate::merge::engine::{Choice, Hunk, HunkKind, Kind, Sides, What};
use crate::render::{self, RenderContext};
use crate::scene::{Document, Element, Viewport};
use rune::{Color, El, col, el, row, text};

const ADDED: &str = "#2f9e44";
const CHANGED: &str = "#1971c2";
const DELETED: &str = "#e03131";
const HUNK: &str = "#f08c00";
const DECIDED: &str = "#495057";

/// Which version of a box's elements a picture shows.
type SideOf = fn(&Sides) -> &Option<Element>;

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
        .child(title(
            p,
            format!(
                "With {}{}",
                review.name,
                crate::app::merge_queue::place_label(review)
            ),
        ))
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

/// The label a box shows: its state in words ("conflict", or the choice made: "ours", "theirs", ...).
fn choice_label(hunk: &Hunk, review: &MergeReview) -> &'static str {
    match &hunk.choice {
        None if hunk.kind == HunkKind::Conflict => "conflict",
        None => "overlap",
        Some(Choice::Ours) => "ours",
        Some(Choice::Theirs) => "theirs",
        Some(Choice::Both) => "both",
        Some(Choice::Elements(_)) => match review.tags.get(&hunk.id) {
            Some(Tag::Ai(_)) => "AI",
            _ => "edited",
        },
    }
}

/// The key of the choice a box bar shows as selected.
fn choice_key(hunk: &Hunk, review: &MergeReview) -> &'static str {
    match &hunk.choice {
        Some(Choice::Ours) => "ours",
        Some(Choice::Theirs) => "theirs",
        Some(Choice::Both) => "both",
        Some(Choice::Elements(_)) => match review.tags.get(&hunk.id) {
            Some(Tag::Ai(_)) => "ai",
            _ => "edit",
        },
        None => "",
    }
}

/// A world rect as a screen rect [x, y, w, h] under a viewport.
fn screen_rect(vp: &Viewport, [x, y, w, h]: [f32; 4]) -> (f32, f32, f32, f32) {
    let x0 = x * vp.zoom + vp.pan_x;
    let y0 = y * vp.zoom + vp.pan_y;
    (x0, y0, w * vp.zoom, h * vp.zoom)
}

/// The bar under a box: its place on the window, kept above the bottom navigation bar.
fn bar_top(y_bottom: f32, h: f32) -> f32 {
    (y_bottom + 6.0).min(h - 110.0).max(8.0)
}

/// One side's elements of a box, drawn with the canvas renderer, fitted to the box.
fn picture(
    s: &AppState,
    p: &Palette,
    doc: &Document,
    hunk: &Hunk,
    side: SideOf,
    size: [f32; 2],
    key: String,
) -> El {
    let [pw, ph] = size;
    let mut mini = doc.clone();
    mini.elements = hunk
        .members
        .values()
        .filter_map(|m| side(m).clone())
        .collect();
    let vp = fit_viewport(hunk.area, [6.0, 6.0, pw - 6.0, ph - 6.0]);
    let context = RenderContext::new(&vp, [pw, ph], p.dark, &s.assets);
    let root = el().key(key).size(pw, ph).fill(p.wash).radius(6.0);
    render::document(root, &mini, &context)
}

/// The Compare card beside a box: Before (or no shared history), Ours and Theirs, drawn the same way and
/// at the same scale, each with a caption.
fn compare_card(
    s: &AppState,
    review: &MergeReview,
    p: &Palette,
    hunk: &Hunk,
    doc: &Document,
    at: [f32; 2],
    window: [f32; 2],
) -> El {
    let (pw, ph, gap, pad) = (196.0, 146.0, 10.0, 8.0);
    let card_w = 3.0 * pw + 2.0 * gap + 2.0 * pad;
    let card_h = ph + 26.0 + 2.0 * pad;
    let x = at[0].clamp(8.0, (window[0] - card_w - 8.0).max(8.0));
    let y = at[1].clamp(8.0, (window[1] - card_h - 8.0).max(8.0));
    let shared = review.result.kind == Kind::ThreeWay;
    let before_label = if shared {
        "Before"
    } else {
        "No shared history"
    };
    let columns: [(&str, SideOf); 3] = [
        (before_label, |m: &Sides| &m.base),
        ("Ours", |m: &Sides| &m.ours),
        ("Theirs", |m: &Sides| &m.theirs),
    ];
    let mut card = panel(p)
        .key(format!("merge-compare-{}", hunk.id))
        .absolute(x, y)
        .size(card_w, card_h)
        .padding(pad);
    for (i, (label, side)) in columns.into_iter().enumerate() {
        let cx = pad + i as f32 * (pw + gap);
        let key = format!("merge-compare-{}-{}", hunk.id, i);
        card = card.child(el().absolute(cx, pad).child(small(p, label)));
        let pic = if i == 0 && !shared {
            el().key(key)
                .absolute(cx, pad + 22.0)
                .size(pw, ph)
                .fill(p.wash)
                .radius(6.0)
        } else {
            picture(s, p, doc, hunk, side, [pw, ph], key).absolute(cx, pad + 22.0)
        };
        card = card.child(pic);
    }
    card
}

/// The conflict boxes, change marks, ghosts of deleted elements, bars and Compare cards over the canvas;
/// while Edit is open, the edited box's frame and its Done · Cancel bar. Nothing is drawn before Review.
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
    let orange = colour(HUNK, p.accent);
    if let Some(edit) = review.edit.as_ref() {
        let Some(hunk) = review.hunk(&edit.hunk) else {
            return root;
        };
        let (x0, y0, bw, bh) = screen_rect(viewport, hunk.area);
        root = root.child(
            el().key("merge-edit-frame")
                .absolute(x0 - 3.0, y0 - 3.0)
                .size(bw + 6.0, bh + 6.0)
                .border(2.0, orange)
                .radius(4.0),
        );
        root = root.child(
            el().key("merge-edit-label")
                .absolute(x0 + 4.0, y0 - 20.0)
                .px(6.0)
                .py(2.0)
                .radius(5.0)
                .fill(orange)
                .child(
                    text(format!("Editing {}", hunk.id))
                        .font(rune::tok::type_::LABEL)
                        .color(Color::WHITE),
                ),
        );
        let bar = row()
            .key("merge-edit-bar")
            .absolute(x0.max(8.0), bar_top(y0 + bh, h))
            .fill(p.panel)
            .border(1.0, p.border)
            .radius(p.sp(10.0).max(7.0))
            .padding(4.0)
            .gap(4.0)
            .items_center()
            .child(
                button(p, "Done", true)
                    .key("merge-edit-done")
                    .on_press(|s: &mut AppState| s.merge_done_edit()),
            )
            .child(
                button(p, "Cancel", false)
                    .key("merge-edit-cancel")
                    .on_press(|s: &mut AppState| s.merge_cancel_edit()),
            );
        return root.child(bar);
    }
    let Some(doc) = s.preview.as_ref() else {
        return root;
    };
    let green = colour(ADDED, p.accent);
    let blue = colour(CHANGED, p.accent);
    let red = colour(DELETED, p.accent);
    let decided = colour(DECIDED, p.accent);

    // Change marks: what theirs changed and was applied without a choice.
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
                // A text or a point can have no size of its own: its mark still shows.
                let (x0, y0, sw, sh) = screen_rect(viewport, [x, y, rw.max(12.0), rh.max(12.0)]);
                let stroke = if change.what == What::Added {
                    green
                } else {
                    blue
                };
                root = root.child(
                    el().key(format!("merge-mark-{}", change.id))
                        .absolute(x0 - 4.0, y0 - 4.0)
                        .size(sw + 8.0, sh + 8.0)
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
                // The tag sits above the ghost's corner, outside it, so it never covers content.
                root = super::canvas::dashed_box(
                    root,
                    &format!("merge-ghost-{}", change.id),
                    Some([x, y, x + rw.max(12.0), y + rh.max(12.0)]),
                    red,
                    (
                        "deleted by them".into(),
                        super::canvas::TagPlace::AboveCorner,
                    ),
                    [w, h],
                    viewport,
                );
            }
        }
    }

    // One box per conflict hunk (and per overlap): numbered and labelled with its choice, with the bar.
    for hunk in &review.result.hunks {
        let (x0, y0, bw, bh) = screen_rect(viewport, hunk.area);
        let label = choice_label(hunk, review);
        let key = choice_key(hunk, review);
        let resolved = hunk.choice.is_some();
        let label_fill = if resolved { decided } else { orange };
        let working = review_working(s, &hunk.id);
        root = root.child(
            el().key(format!("merge-box-{}", hunk.id))
                .absolute(x0, y0)
                .size(bw, bh)
                .border(2.0, if resolved { decided } else { orange })
                .radius(4.0),
        );
        root = root.child(
            el().key(format!("merge-box-{}-label", hunk.id))
                .absolute(x0 + 4.0, y0 - 20.0)
                .px(6.0)
                .py(2.0)
                .radius(5.0)
                .fill(label_fill)
                .child(
                    text(format!("{} · {label}", hunk.id))
                        .font(rune::tok::type_::LABEL)
                        .color(Color::WHITE),
                ),
        );
        let bar_y = bar_top(y0 + bh, h);
        // The bar has its own panel behind it, so a box's outline never runs through a label.
        let mut bar = row()
            .key(format!("merge-bar-{}", hunk.id))
            .absolute(x0.max(8.0), bar_y)
            .fill(p.panel)
            .border(1.0, p.border)
            .radius(p.sp(10.0).max(7.0))
            .padding(4.0)
            .gap(4.0)
            .items_center();
        for (text_label, side) in [("Ours", "ours"), ("Theirs", "theirs"), ("Both", "both")] {
            let id = hunk.id.clone();
            bar = bar.child(
                button(p, text_label, key == side)
                    .key(format!("merge-{}-{side}", hunk.id))
                    .on_press(move |s: &mut AppState| s.merge_choose(&id, side)),
            );
        }
        let id = hunk.id.clone();
        bar = bar.child(
            button(
                p,
                if working { "AI working…" } else { "AI merge" },
                key == "ai",
            )
            .key(format!("merge-{}-ai", hunk.id))
            .on_press(move |s: &mut AppState| s.merge_ai_hunk(&id)),
        );
        let id = hunk.id.clone();
        bar = bar.child(
            button(p, "Edit", key == "edit")
                .key(format!("merge-{}-edit", hunk.id))
                .on_press(move |s: &mut AppState| s.merge_begin_edit(&id)),
        );
        let id = hunk.id.clone();
        let comparing = review.compare_hunk.as_deref() == Some(hunk.id.as_str());
        bar = bar.child(
            button(p, "Compare", comparing)
                .key(format!("merge-{}-compare", hunk.id))
                .on_press(move |s: &mut AppState| s.merge_toggle_compare(&id)),
        );
        root = root.child(bar);
        if comparing {
            root = root.child(compare_card(
                s,
                review,
                p,
                hunk,
                doc,
                [x0.max(8.0), bar_y + 40.0],
                [panel_left(w) - 12.0, h],
            ));
        }
    }
    root
}

/// Whether an AI merge job is working on this box.
fn review_working(s: &AppState, hunk: &str) -> bool {
    s.merge_box_working(hunk)
}

/// What the Merge panel's rows say about a hunk's choice.
fn row_state(hunk: &Hunk, review: &MergeReview) -> String {
    match &hunk.choice {
        None => "needs a choice".into(),
        Some(_) => choice_label(hunk, review).into(),
    }
}

/// The Merge panel on the right: the summary, the filters, one row per hunk and change, the open box's
/// three versions (when Compare is open), and the bottom bar.
pub(super) fn panel_view(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(review) = s.merge.as_ref() else {
        return root;
    };
    if review.stage != Stage::Reviewing {
        return root;
    }
    let width = panel_width(w);
    let left = panel_left(w);
    let top = 72.0;
    // The bottom margin keeps the status pill and the navigation bar in view.
    let height = (h - top - 64.0).max(200.0);
    let open = review.open();
    let conflicts = review.conflicts();
    let editing = review.edit.as_ref().map(|e| e.hunk.clone());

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
        if !show_hunks || (review.filter == Filter::Ours && choice_key(hunk, review) != "ours") {
            continue;
        }
        let kind = if hunk.kind == HunkKind::Conflict {
            "Conflict"
        } else {
            "Overlap"
        };
        let id = hunk.id.clone();
        let frame = hunk.id.clone();
        let line = button(
            p,
            format!("{}  {kind} · {}", hunk.id, row_state(hunk, review)),
            review.compare_hunk.as_deref() == Some(&hunk.id),
        )
        .key(format!("merge-row-{}", hunk.id))
        .w_full()
        .on_press(move |s: &mut AppState| {
            s.merge_frame_hunk(&frame);
            s.merge_toggle_compare(&id);
        });
        // The AI explanation wraps under its row, so it never runs past the panel.
        let mut item = col().w_full().gap(2.0).child(line);
        if let Some(Tag::Ai(explanation)) = review.tags.get(&hunk.id) {
            item = item.child(small(p, format!("AI: {explanation}")).wrap());
        }
        rows = rows.child(item);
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

    let mut footer = col().w_full().gap(6.0);
    if let Some(hunk) = editing {
        footer = footer.child(
            small(
                p,
                format!("Editing box {hunk} on the canvas. Done or Cancel to continue."),
            )
            .wrap(),
        );
    } else {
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
        // While the review's own claim waits behind a running job, Apply says what it waits for and is off.
        let waiting = s.merge_waiting();
        let apply_label = match (&waiting, open) {
            (Some(job), _) => format!("Waiting for {job}"),
            (None, 0) => "Apply merge".to_string(),
            (None, n) => format!("Apply and keep ours for {n} unresolved"),
        };
        let apply = button(p, apply_label, waiting.is_none())
            .key("merge-apply")
            .w_full();
        footer = footer.child(if waiting.is_some() {
            apply
        } else {
            apply.on_press(move |s: &mut AppState| s.apply_merge(open > 0))
        });
    }
    footer = footer.child(
        button(p, "Cancel", false)
            .key("merge-bottom-cancel")
            .w_full()
            .on_press(|s: &mut AppState| s.request_cancel_merge()),
    );

    let header = col()
        .w_full()
        .gap(2.0)
        .child(small(p, if review.compare { "COMPARE" } else { "MERGE" }))
        .child(
            text(if review.reconnect.is_some() {
                review.name.clone()
            } else {
                format!(
                    "{} {}{}",
                    if review.compare {
                        "Comparing with"
                    } else {
                        "Merging"
                    },
                    review.name,
                    crate::app::merge_queue::place_label(review)
                )
            })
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

    let mut filter_row = filters;
    filter_row = filter_row.grow(0.0);
    let card = panel(p)
        .key("merge-panel")
        .absolute(left, top)
        .size(width, height)
        .padding(12.0)
        .gap(8.0)
        .child(header)
        .child(filter_row)
        .child(scroll_body("merge-rows-scroll", rows).grow(1.0))
        .child(footer);
    root.child(card)
}
