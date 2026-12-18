//! The merge review: the non-blocking Choosing panel, the Reviewing panel on the right, the change
//! marks, ghost Theirs previews and conflict boxes over the canvas, the Compare pictures and the Edit bar.
//! State lives in app/merge.rs.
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

/// Non-blocking summary banner shown after a merge completes (including clean / 0-conflict /
/// already-up-to-date merges) so the result stays clear even after autosave updates the status pill.
pub(super) fn notice_banner(root: El, s: &AppState, w: f32, p: &Palette) -> El {
    let Some(notice) = s.merge_notice.as_ref() else {
        return root;
    };
    if s.merge.is_some() || s.modal != crate::app::Modal::None {
        return root;
    }
    let width = 460.0_f32.min((w - 24.0).max(220.0));
    let x = ((w - width) / 2.0).max(12.0);
    let y = if s.lease_notice.is_some() { 136.0 } else { 72.0 };
    let green = colour(ADDED, p.accent);
    let mut actions = row().gap(6.0).center_y();
    if notice.can_undo && s.store.can_undo() {
        actions = actions.child(
            button(p, "Undo", false)
                .key("merge-notice-undo")
                .help("Revert this merge in one step")
                .on_press(|s: &mut AppState| s.undo_merge_notice()),
        );
    }
    actions = actions.child(
        button(p, "×", false)
            .key("merge-notice-close")
            .label("Dismiss merge notice")
            .help("Dismiss")
            .on_press(|s: &mut AppState| s.dismiss_merge_notice()),
    );
    root.child(
        panel(p)
            .key("merge-notice")
            .absolute(x, y)
            .w(width)
            .padding(12.0)
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(
                        el().size(8.0, 8.0)
                            .radius(4.0)
                            .fill(green)
                            .shrink(),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(notice.title.clone())
                                    .font(p.font_title())
                                    .color(p.ink)
                                    .w_full()
                                    .min_w(0.0)
                                    .wrap_anywhere(),
                            )
                            .child(super::muted_wrap(p, notice.detail.clone())),
                    )
                    .child(actions),
            ),
    )
}

/// The drop card: a drawing dropped on the canvas is opened or merged into this one.
pub(super) fn drop_card(body: El, s: &AppState, p: &Palette) -> El {
    let name = s
        .drop_path
        .as_deref()
        .map(crate::app::files::label)
        .unwrap_or_else(|| "this drawing".into());
    body.child(small(p, "DROPPED DRAWING"))
        .child(title(p, name).w_full().min_w(0.0).wrap_anywhere())
        .child(super::muted_wrap(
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

/// Miniature preview of one element (or None when absent on that side) for clean-diff rows.
fn element_picture(
    s: &AppState,
    p: &Palette,
    doc: &Document,
    element: Option<&Element>,
    area: [f32; 4],
    size: [f32; 2],
    key: String,
) -> El {
    let [pw, ph] = size;
    let mut mini = doc.clone();
    mini.elements = element.cloned().into_iter().collect();
    let vp = fit_viewport(area, [6.0, 6.0, pw - 6.0, ph - 6.0]);
    let context = RenderContext::new(&vp, [pw, ph], p.dark, &s.assets);
    let root = el().key(key).size(pw, ph).fill(p.wash).radius(6.0);
    render::document(root, &mini, &context)
}

/// The Compare card beside a box: Before (or no shared history), Ours and Theirs, drawn the same way and
/// at the same scale, each with a caption and an explicit empty state when a side has no elements.
fn compare_card(
    s: &AppState,
    review: &MergeReview,
    p: &Palette,
    hunk: &Hunk,
    doc: &Document,
    at: [f32; 2],
    window: [f32; 2],
) -> El {
    let (pw, ph, gap, pad, header_h) = (196.0, 146.0, 10.0, 8.0, 28.0);
    let card_w = 3.0 * pw + 2.0 * gap + 2.0 * pad;
    let card_h = header_h + ph + 24.0 + 2.0 * pad;
    let x = at[0].clamp(8.0, (window[0] - card_w - 8.0).max(8.0));
    let y = at[1].clamp(8.0, (window[1] - card_h - 8.0).max(8.0));
    let shared = review.result.kind == Kind::ThreeWay;
    let before_label = if shared {
        "Before"
    } else {
        "No shared history"
    };
    let columns: [(&str, &str, SideOf); 3] = [
        (
            before_label,
            if shared { "Not in base" } else { "No shared history" },
            |m: &Sides| &m.base,
        ),
        ("Ours", "Not in ours", |m: &Sides| &m.ours),
        ("Theirs", "Not in theirs", |m: &Sides| &m.theirs),
    ];
    let mut card = panel(p)
        .key(format!("merge-compare-{}", hunk.id))
        .absolute(x, y)
        .size(card_w, card_h)
        .padding(pad);
    card = card.child(
        row()
            .absolute(pad, pad)
            .w(card_w - 2.0 * pad)
            .h(22.0)
            .center_y()
            .child(
                text(format!("Compare box #{}", hunk.id))
                    .font(p.font_title())
                    .color(p.ink)
                    .grow(1.0),
            )
            .child(
                button(p, "×", false)
                    .key("merge-compare-close")
                    .px(6.0)
                    .py(2.0)
                    .label("Close compare")
                    .help("Close side-by-side comparison (Esc)")
                    .on_press(|s: &mut AppState| s.merge_close_compare()),
            ),
    );
    let top_y = pad + header_h;
    for (i, (label, empty_note, side)) in columns.into_iter().enumerate() {
        let cx = pad + i as f32 * (pw + gap);
        let key = format!("merge-compare-{}-{}", hunk.id, i);
        let has_content = !(i == 0 && !shared)
            && hunk.members.values().any(|m| side(m).is_some());
        card = card.child(el().absolute(cx, top_y).child(small(p, label)));
        let pic = if !has_content {
            col()
                .key(key)
                .absolute(cx, top_y + 20.0)
                .size(pw, ph)
                .center()
                .fill(p.wash)
                .border(1.0, p.border)
                .radius(6.0)
                .child(small(p, empty_note))
        } else {
            picture(s, p, doc, hunk, side, [pw, ph], key)
                .absolute(cx, top_y + 20.0)
                .border(1.0, p.border)
        };
        card = card.child(pic);
    }
    card
}

/// Formats a JSON value concisely for non-spatial (meta / library) diff rows.
fn format_extra_val(v: Option<&serde_json::Value>) -> String {
    match v {
        None => "(none)".into(),
        Some(serde_json::Value::String(s)) => {
            if s.is_empty() {
                "\"\"".into()
            } else {
                s.clone()
            }
        }
        Some(other) => {
            let s = other.to_string();
            if s.chars().count() > 48 {
                let mut out: String = s.chars().take(47).collect();
                out.push('…');
                out
            } else {
                s
            }
        }
    }
}

fn friendly_extra_key(key: &str) -> String {
    if let Some(k) = key.strip_prefix("meta.") {
        format!("Drawing {k}")
    } else if let Some(k) = key.strip_prefix("component:") {
        format!("Component {k}")
    } else if let Some(k) = key.strip_prefix("token:") {
        format!("Token {k}")
    } else if let Some(k) = key.strip_prefix("style:") {
        format!("Style {k}")
    } else {
        key.to_string()
    }
}

/// Human-readable label for a clean applied change row.
fn change_label(review: &MergeReview, ours: &Document, id: &str, verb: &str) -> String {
    let elem = review
        .result
        .sides(id)
        .and_then(|s| s.theirs.as_ref().or(s.ours.as_ref()))
        .or_else(|| review.result.doc.elements.iter().find(|e| e.id == id))
        .or_else(|| ours.elements.iter().find(|e| e.id == id));
    let name = match elem {
        Some(e) => match e.label.as_deref().map(str::trim) {
            Some(l) if !l.is_empty() => format!("{} \"{l}\"", e.kind),
            _ => format!("{} ({id})", e.kind),
        },
        None => friendly_extra_key(id),
    };
    format!("{name} · {verb}")
}

/// The conflict boxes, change marks, ghost Theirs previews, bars and Compare cards over the canvas;
/// while Edit is open, the edited box's frame and its Done · Cancel bar.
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
        let edit_note = match &edit.refusal {
            Some(msg) => text(msg.clone())
                .font(p.font_label())
                .color(colour(DELETED, p.accent)),
            None => small(p, "Edit highlighted shapes · Done saves"),
        };
        let bar = row()
            .key("merge-edit-bar")
            .absolute(x0.max(8.0), bar_top(y0 + bh, h))
            .fill(p.panel)
            .border(1.0, p.border)
            .radius(p.sp(10.0).max(7.0))
            .padding(4.0)
            .gap(6.0)
            .items_center()
            .child(
                button(p, "Done", true)
                    .key("merge-edit-done")
                    .help("Save your canvas edits as the choice for this box")
                    .on_press(|s: &mut AppState| s.merge_done_edit()),
            )
            .child(
                button(p, "Cancel", false)
                    .key("merge-edit-cancel")
                    .help("Discard edits and return to merge review (Esc)")
                    .on_press(|s: &mut AppState| s.merge_cancel_edit()),
            )
            .child(el().w(1.0).h(16.0).fill(p.border))
            .child(el().px(4.0).child(edit_note));
        return root.child(bar);
    }
    let Some(doc) = s.preview.as_ref() else {
        return root;
    };
    let green = colour(ADDED, p.accent);
    let blue = colour(CHANGED, p.accent);
    let red = colour(DELETED, p.accent);
    let decided = colour(DECIDED, p.accent);
    let has_conflicts = review.conflicts() > 0;

    // Show diff marks only for real diffs:
    // - Always mark modified and deleted elements, and expanded clean changes.
    // - Only mark pure additions when Filter::Theirs is active or no conflicts exist.
    for change in &review.result.applied {
        if review.reverts.contains(&change.id) {
            continue;
        }
        let show_added = !has_conflicts
            || review.filter == Filter::Theirs
            || review.expanded_change.as_deref() == Some(change.id.as_str());
        match change.what {
            What::Added if !show_added => continue,
            What::Added | What::Changed => {
                let Some(e) = doc.elements.iter().find(|e| e.id == change.id) else {
                    continue;
                };
                let [x, y, rw, rh] = crate::canvas_api::geometry::element_bounds(doc, e);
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
                let Some(e) = s.store.document.elements.iter().find(|e| e.id == change.id) else {
                    continue;
                };
                let [x, y, rw, rh] =
                    crate::canvas_api::geometry::element_bounds(&s.store.document, e);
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

    // One box per spatial conflict hunk (and per overlap): numbered and labelled with its choice.
    let max_bar_x = (panel_left(w) - 340.0).max(8.0);
    for hunk in &review.result.hunks {
        if hunk.is_non_spatial() {
            continue;
        }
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
        // For unresolved conflicts (when not hovering a choice), show Theirs' element bounds as a
        // translucent ghost on the canvas so both Ours and Theirs are visible at once.
        let hovering_this = review
            .hover_preview
            .as_ref()
            .is_some_and(|(id, _)| id == &hunk.id);
        if !resolved && !hovering_this {
            for id in &hunk.ids {
                if let Some(t) = hunk.members.get(id).and_then(|m| m.theirs.as_ref()) {
                    let [tx, ty, tw, th] =
                        crate::canvas_api::geometry::element_bounds(&review.theirs, t);
                    let (gx, gy, gw, gh) =
                        screen_rect(viewport, [tx, ty, tw.max(12.0), th.max(12.0)]);
                    root = root.child(
                        el().key(format!("merge-theirs-ghost-{}-{id}", hunk.id))
                            .absolute(gx, gy)
                            .size(gw, gh)
                            .fill(blue.alpha(0.08))
                            .border(1.5, blue.alpha(0.85))
                            .radius(4.0),
                    );
                }
            }
        }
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
        if review.stage != Stage::Reviewing {
            continue;
        }
        let bar_y = bar_top(y0 + bh, h);
        let bar_x = x0.clamp(8.0, max_bar_x);
        let mut bar = row()
            .key(format!("merge-bar-{}", hunk.id))
            .absolute(bar_x, bar_y)
            .fill(p.panel)
            .border(1.0, p.border)
            .radius(p.sp(10.0).max(7.0))
            .padding(4.0)
            .gap(4.0)
            .items_center();
        if !review.compare {
            for (text_label, side, tip) in [
                ("Ours", "ours", "Keep your version of this area (hover to preview)"),
                ("Theirs", "theirs", "Use their version of this area (hover to preview)"),
                ("Both", "both", "Keep both versions side by side (hover to preview)"),
            ] {
                let id = hunk.id.clone();
                let id_hover = hunk.id.clone();
                bar = bar.child(
                    button(p, text_label, key == side)
                        .key(format!("merge-{}-{side}", hunk.id))
                        .help(tip)
                        .on_press(move |s: &mut AppState| s.merge_choose(&id, side))
                        .on_hover_change(move |s: &mut AppState, inside, _| {
                            if inside {
                                s.merge_hover_choice(Some((&id_hover, side)));
                            } else {
                                s.merge_hover_choice(None);
                            }
                        }),
                );
            }
            let id = hunk.id.clone();
            let ai_ready = s.client.is_some();
            bar = bar.child(
                button(
                    p,
                    if working { "AI working…" } else { "AI merge" },
                    key == "ai",
                )
                .key(format!("merge-{}-ai", hunk.id))
                .opacity(if ai_ready || working { 1.0 } else { 0.65 })
                .help(if ai_ready {
                    "Ask AI to combine both versions inside this box"
                } else {
                    "Start the AI service in Settings to use AI merge"
                })
                .on_press(move |s: &mut AppState| s.merge_ai_hunk(&id)),
            );
            let id = hunk.id.clone();
            bar = bar.child(
                button(p, "Edit", key == "edit")
                    .key(format!("merge-{}-edit", hunk.id))
                    .help("Edit this box's elements directly on the canvas")
                    .on_press(move |s: &mut AppState| s.merge_begin_edit(&id)),
            );
            bar = bar.child(el().w(1.0).h(18.0).mx(2.0).fill(p.border));
        }
        let id = hunk.id.clone();
        let comparing = review.compare_hunk.as_deref() == Some(hunk.id.as_str());
        bar = bar.child(
            button(p, "Compare", comparing)
                .key(format!("merge-{}-compare", hunk.id))
                .help("Toggle side-by-side Before, Ours, and Theirs comparison")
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
                [bar_x, bar_y + 40.0],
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

/// The Merge panel on the right: in `Stage::Choosing`, offers Manual merge vs AI merge (on demand)
/// while keeping the canvas zoomable/pannable; in `Stage::Reviewing`, shows the diff list with
/// Ours / Theirs previews for every diff.
pub(super) fn panel_view(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(review) = s.merge.as_ref() else {
        return root;
    };
    let width = panel_width(w);
    let left = panel_left(w);
    let top = 72.0;
    let height = (h - top - 64.0).max(200.0);
    let open = review.open();
    let conflicts = review.conflicts();
    let overlaps = review.overlaps();

    let status_subtitle = if conflicts > 0 {
        if open == 0 {
            format!(
                "All {conflicts} conflict{} resolved · ready to apply",
                if conflicts == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "{open} of {conflicts} conflict{} still {} a choice",
                if conflicts == 1 { "" } else { "s" },
                if open == 1 { "needs" } else { "need" }
            )
        }
    } else if overlaps > 0 {
        format!(
            "No conflicts · {overlaps} overlap{} to review",
            if overlaps == 1 { "" } else { "s" }
        )
    } else if review.result.applied.is_empty() {
        "No conflicts · No differences".into()
    } else {
        "No conflicts · all changes apply cleanly".into()
    };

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
        .child(small(p, status_subtitle).wrap());

    if review.stage == Stage::Choosing {
        let has_spatial = review
            .result
            .hunks
            .iter()
            .any(|h| h.kind == HunkKind::Conflict && !h.is_non_spatial());
        let mut choices = col()
            .w_full()
            .gap(8.0)
            .child(
                small(
                    p,
                    "Pan and zoom the canvas freely. Nothing changes until you apply.",
                )
                .wrap(),
            )
            .child(
                button(p, "Manual merge", true)
                    .key("merge-choose-manual")
                    .w_full()
                    .on_press(|s: &mut AppState| s.merge_start_manual()),
            );
        if !review.compare && has_spatial {
            let ai_ready = s.client.is_some();
            let ai_btn = button(
                p,
                if ai_ready {
                    "AI merge"
                } else {
                    "AI merge (AI offline)"
                },
                false,
            )
            .key("merge-choose-ai")
            .w_full();
            choices = choices.child(if ai_ready {
                ai_btn.on_press(|s: &mut AppState| s.merge_start_ai())
            } else {
                ai_btn.help("Start the AI service in Settings to use AI merge")
            });
        }
        if !review.compare {
            choices = choices.child(
                button(p, "Place side-by-side", false)
                    .key("merge-separate")
                    .w_full()
                    .on_press(|s: &mut AppState| s.merge_as_separate()),
            );
        }
        choices = choices.child(
            button(p, "Cancel", false)
                .key("merge-cancel")
                .w_full()
                .on_press(|s: &mut AppState| s.cancel_merge()),
        );
        let card = panel(p)
            .key("merge-panel")
            .absolute(left, top)
            .w(width)
            .padding(12.0)
            .gap(10.0)
            .child(header)
            .child(choices);
        return root.child(card);
    }

    let editing = review
        .edit
        .as_ref()
        .map(|e| (e.hunk.clone(), e.refusal.clone()));
    let hunk_count = review.result.hunks.len();
    let clean_count = review.result.applied.len();
    let total_count = hunk_count + clean_count;
    let ours_count = review
        .result
        .hunks
        .iter()
        .filter(|h| choice_key(h, review) == "ours")
        .count()
        + review.reverts.len();
    let mut filters = row().w_full().gap(4.0).items_center();
    for (label, filter, key, tip) in [
        (
            format!("All ({total_count})"),
            Filter::All,
            "merge-filter-all",
            "Show all conflicts and clean changes",
        ),
        (
            format!("Conflicts ({hunk_count})"),
            Filter::Conflicts,
            "merge-filter-conflicts",
            "Show conflicts and overlaps that need attention",
        ),
        (
            format!("Clean ({clean_count})"),
            Filter::Theirs,
            "merge-filter-theirs",
            "Show changes from theirs that applied cleanly",
        ),
        (
            format!("Ours ({ours_count})"),
            Filter::Ours,
            "merge-filter-ours",
            "Show items kept as your version",
        ),
    ] {
        filters = filters.child(
            button(p, label, review.filter == filter)
                .key(key)
                .px(6.0)
                .py(5.0)
                .help(tip)
                .on_press(move |s: &mut AppState| s.merge_set_filter(filter)),
        );
    }

    let inner_w = width - 24.0;
    let mut rows = col().w_full().gap(6.0);
    let mut shown_rows = 0usize;
    let show_hunks = matches!(
        review.filter,
        Filter::All | Filter::Conflicts | Filter::Ours
    );
    let show_changes = matches!(review.filter, Filter::All | Filter::Theirs | Filter::Ours);
    for hunk in &review.result.hunks {
        if !show_hunks || (review.filter == Filter::Ours && choice_key(hunk, review) != "ours") {
            continue;
        }
        shown_rows += 1;
        let kind = if hunk.kind == HunkKind::Conflict {
            "Conflict"
        } else {
            "Overlap"
        };
        let fields_note = if hunk.fields.is_empty() {
            String::new()
        } else {
            format!(" ({})", hunk.fields.join(", "))
        };
        let id = hunk.id.clone();
        let frame = hunk.id.clone();
        let expanded = review.compare_hunk.as_deref() == Some(&hunk.id);
        let line = button(
            p,
            format!(
                "#{}  {kind}{fields_note} · {}",
                hunk.id,
                row_state(hunk, review)
            ),
            expanded,
        )
        .key(format!("merge-row-{}", hunk.id))
        .w_full()
        .help("Frame this box on the canvas and toggle its side-by-side comparison")
        .on_press(move |s: &mut AppState| {
            s.merge_frame_hunk(&frame);
            s.merge_toggle_compare(&id);
        });
        let mut item = col().w_full().gap(4.0).child(line);
        if hunk.is_non_spatial() {
            for x in &hunk.extra {
                item = item
                    .child(small(p, friendly_extra_key(&x.key)).wrap())
                    .child(small(p, format!("Ours: {}", format_extra_val(x.ours.as_ref()))).wrap())
                    .child(
                        small(
                            p,
                            format!("Theirs: {}", format_extra_val(x.theirs.as_ref())),
                        )
                        .wrap(),
                    );
            }
            if !review.compare {
                let id_o = hunk.id.clone();
                let id_t = hunk.id.clone();
                let key = choice_key(hunk, review);
                item = item.child(
                    row()
                        .w_full()
                        .gap(4.0)
                        .child(
                            button(p, "Ours", key == "ours")
                                .key(format!("merge-{}-ours", hunk.id))
                                .grow(1.0)
                                .on_press(move |s: &mut AppState| s.merge_choose(&id_o, "ours")),
                        )
                        .child(
                            button(p, "Theirs", key == "theirs")
                                .key(format!("merge-{}-theirs", hunk.id))
                                .grow(1.0)
                                .on_press(move |s: &mut AppState| s.merge_choose(&id_t, "theirs")),
                        ),
                );
            }
        }
        if let Some(Tag::Ai(explanation)) = review.tags.get(&hunk.id) {
            item = item.child(small(p, format!("AI: {explanation}")).wrap());
        }
        rows = rows.child(item);
    }
    if show_changes {
        for change in &review.result.applied {
            let reverted = review.reverts.contains(&change.id);
            if review.filter == Filter::Ours && !reverted {
                continue;
            }
            shown_rows += 1;
            let verb = match change.what {
                What::Added => "added",
                What::Changed => "changed",
                What::Deleted => "deleted",
            };
            let id = change.id.clone();
            let id_expand = change.id.clone();
            let label = if reverted {
                change_label(review, &s.store.document, &change.id, "kept ours")
            } else {
                change_label(review, &s.store.document, &change.id, verb)
            };
            let expanded = review.expanded_change.as_deref() == Some(change.id.as_str());
            let mut item = col().w_full().gap(4.0).child(
                row()
                    .w_full()
                    .gap(4.0)
                    .items_center()
                    .child(
                        button(p, label, expanded)
                            .key(format!("merge-change-{}", change.id))
                            .grow(1.0)
                            .on_press(move |s: &mut AppState| {
                                s.merge_toggle_expand_change(&id_expand);
                            }),
                    )
                    .child(if review.compare {
                        el()
                    } else {
                        button(p, if reverted { "Take theirs" } else { "Keep ours" }, false)
                            .key(format!("merge-revert-{}", change.id))
                            .on_press(move |s: &mut AppState| s.merge_toggle_revert(&id))
                    }),
            );
            if expanded {
                if !change.fields.is_empty() {
                    item = item
                        .child(small(p, format!("Fields: {}", change.fields.join(", "))).wrap());
                }
                if let Some(sides) = review.result.sides(&change.id) {
                    let mut boxes = Vec::new();
                    if let Some(o) = &sides.ours {
                        boxes.push(crate::canvas_api::geometry::element_bounds(
                            &s.store.document,
                            o,
                        ));
                    }
                    if let Some(t) = &sides.theirs {
                        boxes.push(crate::canvas_api::geometry::element_bounds(
                            &review.theirs,
                            t,
                        ));
                    }
                    if let Some(u) = crate::canvas_api::geometry::union_all(boxes) {
                        let pad = 16.0;
                        let area = [u[0] - pad, u[1] - pad, u[2] + 2.0 * pad, u[3] + 2.0 * pad];
                        let gap = 6.0;
                        let pw = ((inner_w - gap) * 0.5).clamp(96.0, 142.0);
                        let ph = 86.0;
                        item = item.child(
                            row()
                                .w_full()
                                .gap(gap)
                                .child(
                                    col()
                                        .gap(2.0)
                                        .child(small(p, "Ours"))
                                        .child(element_picture(
                                            s,
                                            p,
                                            &s.store.document,
                                            sides.ours.as_ref(),
                                            area,
                                            [pw, ph],
                                            format!("merge-chg-{}-ours", change.id),
                                        )),
                                )
                                .child(
                                    col()
                                        .gap(2.0)
                                        .child(small(p, "Theirs"))
                                        .child(element_picture(
                                            s,
                                            p,
                                            &review.theirs,
                                            sides.theirs.as_ref(),
                                            area,
                                            [pw, ph],
                                            format!("merge-chg-{}-theirs", change.id),
                                        )),
                                ),
                        );
                    }
                }
            }
            rows = rows.child(item);
        }
    }
    if shown_rows == 0 {
        let empty_msg = match review.filter {
            Filter::Conflicts => "No conflicts — all changes apply cleanly.",
            Filter::Theirs => "No automatic clean changes from theirs.",
            Filter::Ours => "No items are set to Ours yet.",
            Filter::All => "No differences found — both drawings match.",
        };
        rows = rows.child(
            col()
                .key("merge-empty-state")
                .w_full()
                .padding(12.0)
                .radius(8.0)
                .fill(p.wash.alpha(0.55))
                .border(1.0, p.border)
                .child(super::muted_wrap(p, empty_msg)),
        );
    }

    let mut footer = col().w_full().gap(6.0);
    if let Some((hunk, refusal)) = editing {
        if let Some(msg) = refusal {
            footer = footer.child(
                text(msg)
                    .font(p.font_label())
                    .color(colour(DELETED, p.accent))
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
            );
        }
        footer = footer.child(
            small(
                p,
                format!("Editing box {hunk} on the canvas. Done saves your edits; Cancel restores the box."),
            )
            .wrap(),
        );
    } else if review.compare {
        footer = footer.child(small(p, "Compare only · nothing can be applied").wrap());
    } else {
        let has_spatial_open = review
            .result
            .hunks
            .iter()
            .any(|h| h.kind == HunkKind::Conflict && h.choice.is_none() && !h.is_non_spatial());
        if conflicts > 1 {
            footer = footer.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(
                        button(p, "Take all theirs", false)
                            .key("merge-all-theirs")
                            .grow(1.0)
                            .help("Choose their version for every conflict")
                            .on_press(|s: &mut AppState| s.merge_take_all("theirs")),
                    )
                    .child(
                        button(p, "Take all ours", false)
                            .key("merge-all-ours")
                            .grow(1.0)
                            .help("Keep your version for every conflict")
                            .on_press(|s: &mut AppState| s.merge_take_all("ours")),
                    ),
            );
        }
        if has_spatial_open && s.client.is_some() {
            footer = footer.child(
                button(p, "AI merge all conflicts", false)
                    .key("merge-ai-all")
                    .w_full()
                    .help("Ask AI to merge every unresolved conflict box")
                    .on_press(|s: &mut AppState| s.merge_ai_all()),
            );
        }
        let waiting = s.merge_waiting();
        let apply_label = match (&waiting, open) {
            (Some(job), _) => format!("Waiting for {job}"),
            (None, 0) => "Apply merge".to_string(),
            (None, n) => format!("Apply and keep ours for {n} unresolved"),
        };
        let apply = button(p, apply_label, waiting.is_none())
            .key("merge-apply")
            .w_full()
            .help("Commit this merge in one undoable step");
        footer = footer.child(if waiting.is_some() {
            apply
        } else {
            apply.on_press(move |s: &mut AppState| s.apply_merge(open > 0))
        });
    }
    footer = footer.child(
        button(
            p,
            if review.compare {
                "Close compare"
            } else {
                "Cancel"
            },
            false,
        )
        .key("merge-bottom-cancel")
        .w_full()
        .on_press(|s: &mut AppState| s.request_cancel_merge()),
    );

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
