//! The Scenes layer in the editor: each scene's dashed outline and numbered badge over the canvas,
//! the ghosts of Suggest scenes, and the Scenes section of the Layers panel. All of it is for
//! editing only. It is drawn while the layer is shown, and never in a presentation, a replay, or a
//! picture of the drawing (`canvas_only`).
use super::toolbar::icon;
use super::{Palette, button, small};
use crate::app::AppState;
use crate::geometry::{Index, Point};
use crate::scene::{Element, Transition, Viewport};
use crate::scenes::{self, DEFAULT_HOLD};
use rune::tok::type_;
use rune::{Color, El, LineCap, Shape, canvas, col, el, row, text};

/// Whether the scenes and their ghosts are drawn: the layer is shown, and the canvas is the drawing
/// itself rather than a presentation, a replay, a version preview or a picture.
fn shown(s: &AppState) -> bool {
    s.scenes_layer
        && !s.canvas_only
        && !s.presenting()
        && std::ptr::eq(s.drawn_document(), &s.store.document)
}

/// A scene's box on the screen, `[left, top, right, bottom]`, at the viewport the overlays are
/// laid out at.
fn screen_box(viewport: &Viewport, e: &Element) -> [f32; 4] {
    let (l, t) = (e.x.min(e.x + e.w), e.y.min(e.y + e.h));
    let (r, b) = (e.x.max(e.x + e.w), e.y.max(e.y + e.h));
    let [x0, y0] = to_screen(viewport, l, t);
    let [x1, y1] = to_screen(viewport, r, b);
    [x0, y0, x1, y1]
}

/// A world point in the overlay's screen space.
fn to_screen(viewport: &Viewport, x: f32, y: f32) -> [f32; 2] {
    [
        x * viewport.zoom + viewport.pan_x,
        y * viewport.zoom + viewport.pan_y,
    ]
}

/// A dashed rectangle drawn as short segments, the way the Region tool draws its edge.
fn dashed(mut shape: Shape, [x0, y0, x1, y1]: [f32; 4], color: Color, width: f32) -> Shape {
    let corners: [Point; 5] = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];
    for pair in corners.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if length <= 0.0 {
            continue;
        }
        let (ux, uy) = ((b[0] - a[0]) / length, (b[1] - a[1]) / length);
        let mut at = 0.0;
        while at < length {
            let end = (at + 7.0).min(length);
            shape = shape.line(
                [a[0] + ux * at, a[1] + uy * at],
                [a[0] + ux * end, a[1] + uy * end],
                width,
                LineCap::Butt,
                color,
            );
            at += 12.0;
        }
    }
    shape
}

/// The label on a scene's badge: "2 · Shapes", or just the number when the scene has no label.
/// A scene's speed as a compact multiplier, such as "1×" or "0.75×".
fn speed_text(speed: Option<f32>) -> String {
    let speed = speed.unwrap_or(1.0);
    if (speed - speed.round()).abs() < 1e-3 {
        format!("{speed:.0}×")
    } else {
        format!("{speed}×")
    }
}

fn badge_text(order: u32, label: Option<&str>) -> String {
    match label.map(str::trim).filter(|l| !l.is_empty()) {
        Some(label) => format!("{order} · {label}"),
        None => format!("{order}"),
    }
}

/// Where a badge sits: above the box's top-left corner, or just inside it when there is no room.
fn badge_at(corner: [f32; 2]) -> [f32; 2] {
    let y = if corner[1] >= 24.0 {
        corner[1] - 22.0
    } else {
        corner[1] + 4.0
    };
    [corner[0], y]
}

/// The scenes, their badges and the Suggest ghosts, drawn over the canvas. `root` is returned
/// unchanged when they are not shown.
pub(super) fn overlay(
    mut root: El,
    s: &AppState,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    if !shown(s) {
        return root;
    }
    let mut shape = Shape::new();
    let mut badges: Vec<El> = Vec::new();
    for id in s.scene_ids() {
        let Some(e) = s.store.document.elements.iter().find(|e| e.id == id) else {
            continue;
        };
        let settings = e.scene.clone().unwrap_or_default();
        let rect = screen_box(viewport, e);
        shape = dashed(shape, rect, p.accent, 1.8);
        let at = badge_at([rect[0], rect[1]]);
        let label = badge_text(settings.order, e.label.as_deref());
        badges.push(
            row()
                .key(format!("scene-badge-{}", settings.order))
                .absolute(at[0], at[1])
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(p.accent)
                .child(text(label).font(type_::LABEL).color(p.panel)),
        );
    }
    // The scene being dragged out with the Scene tool, drawn as it will be.
    if let Some(rect) = s.scene_draft() {
        let [x0, y0] = to_screen(viewport, rect[0], rect[1]);
        let [x1, y1] = to_screen(viewport, rect[2], rect[3]);
        shape = dashed(shape, [x0, y0, x1, y1], p.accent, 1.8);
    }
    // The ghosts of Suggest scenes: faint, dashed, numbered as Apply would number them.
    let first = s.next_scene_order();
    for (i, rect) in s.scene_suggestions.iter().flatten().enumerate() {
        let number = first + i as u32;
        let [x0, y0] = to_screen(viewport, rect[0], rect[1]);
        let [x1, y1] = to_screen(viewport, rect[2], rect[3]);
        shape = dashed(shape, [x0, y0, x1, y1], p.accent.alpha(0.45), 1.2);
        let at = badge_at([x0, y0]);
        badges.push(
            row()
                .key(format!("scene-ghost-{number}"))
                .absolute(at[0], at[1])
                .px(5.0)
                .py(1.0)
                .radius(4.0)
                .fill(p.wash)
                .child(text(format!("{number}")).font(type_::LABEL).color(p.accent)),
        );
    }
    root = root.child(
        canvas(shape)
            .key("scene-overlay")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    for badge in badges {
        root = root.child(badge);
    }
    root
}

/// A schematic thumbnail of a scene: its assigned elements drawn as small blocks scaled into the
/// box, so reorder and authoring rows show what each slide holds without rasterising the drawing.
/// Editing only; a thumbnail is never part of the drawing, a presentation or an export.
pub(super) fn scene_thumb(s: &AppState, scene_id: &str, w: f32, h: f32, p: &Palette) -> El {
    let doc = &s.store.document;
    let found = scenes::scenes(doc);
    let Some((index, scene)) = found.iter().enumerate().find(|(_, sc)| sc.id == scene_id) else {
        return el().key(format!("scene-thumb-{scene_id}")).w(w).h(h);
    };
    let assigned = scenes::assign(doc, &found);
    let idx = Index::new(doc);
    let [l, top, r, b] = scene.rect;
    let pad = 3.0;
    let iw = (w - 2.0 * pad).max(1.0);
    let ih = (h - 2.0 * pad).max(1.0);
    let sx = if r > l { iw / (r - l) } else { 0.0 };
    let sy = if b > top { ih / (b - top) } else { 0.0 };
    let scale = sx.min(sy);
    let ox = pad + (iw - (r - l) * scale) / 2.0;
    let oy = pad + (ih - (b - top) * scale) / 2.0;
    let mut shape = Shape::new().fill(
        vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]],
        p.wash.alpha(0.7),
    );
    for (e, owner) in doc.elements.iter().zip(&assigned) {
        if *owner != Some(index) {
            continue;
        }
        let [el_, et, er, eb] = crate::geometry::bounds(&idx, e);
        let x0 = ox + (el_ - l) * scale;
        let y0 = oy + (et - top) * scale;
        let x1 = (ox + (er - l) * scale).max(x0 + 1.0);
        let y1 = (oy + (eb - top) * scale).max(y0 + 1.0);
        shape = shape.fill(
            vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
            p.accent.alpha(0.55),
        );
    }
    shape = shape.stroke(
        vec![
            [0.5, 0.5],
            [w - 0.5, 0.5],
            [w - 0.5, h - 0.5],
            [0.5, h - 0.5],
            [0.5, 0.5],
        ],
        1.0,
        p.border,
    );
    canvas(shape)
        .key(format!("scene-thumb-{scene_id}"))
        .size(w, h)
        .radius(4.0)
}

/// A small icon button in a scene's row.
fn glyph_button(key: String, glyph: &str, help: &'static str, p: &Palette) -> El {
    row()
        .key(key)
        .center()
        .w(22.0)
        .h(22.0)
        .radius(5.0)
        .role("button")
        .label(help)
        .focusable(true)
        .help(help)
        .child(icon(glyph, p.muted))
}

/// The Scenes section of the Layers panel: Suggest scenes, then the scenes in replay order.
pub(super) fn section(s: &AppState, p: &Palette) -> El {
    let mut body = col()
        .key("scenes-section")
        .gap(6.0)
        .w_full()
        .child(row().gap(6.0).items_center().child(small(p, "SCENES")))
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    button(p, "Present", false)
                        .key("scenes-present")
                        .label("Present")
                        .help("Present from the first slide (F5)")
                        .on_press_tx(|s: &mut AppState, tx| s.start_presenting(tx)),
                )
                .child(
                    button(p, "Settings", false)
                        .key("scenes-presentation-settings")
                        .label("Presentation settings")
                        .on_press(|s: &mut AppState| {
                            s.open_presentation_settings();
                        }),
                ),
        )
        .child(
            row().gap(6.0).items_center().child(
                button(p, "Suggest scenes", false)
                    .key("scenes-suggest")
                    .label("Suggest scenes")
                    .on_press(|s: &mut AppState| s.suggest_scenes()),
            ),
        );
    if s.scene_suggestions.is_some() {
        body = body.child(
            row()
                .gap(6.0)
                .child(
                    button(p, "Apply", true)
                        .key("scenes-suggest-apply")
                        .on_press(|s: &mut AppState| s.apply_scene_suggestions()),
                )
                .child(
                    button(p, "Discard", false)
                        .key("scenes-suggest-discard")
                        .on_press(|s: &mut AppState| {
                            s.discard_scene_suggestions();
                        }),
                ),
        );
    }
    body = body.child(drawing_slide_time(s, p));
    let ids = s.scene_ids();
    if ids.is_empty() {
        body = body.child(small(
            p,
            "No scenes yet. Use the Scene tool or Suggest scenes.",
        ));
    }
    for (i, id) in ids.iter().enumerate() {
        if let Some(e) = s.store.document.elements.iter().find(|e| &e.id == id) {
            body = body.child(scene_row(s, p, i + 1, e));
        }
    }
    body
}

/// Every stepper row ends the same way, so the −, value and + of Speed, Hold, Show for and the
/// drawing's slide time share one set of columns. The value sits in a fixed-width box, and the
/// last slot is 48 px wide: Auto where a row has one, an empty slot where it does not.
const STEP_VALUE_W: f32 = 38.0;
const STEP_TAIL_W: f32 = 48.0;
/// The whole − value + tail group: two 27 px buttons, the value box, the tail and three 2 px gaps.
/// Narrow enough that "Slide time" and the group still fit the panel's row.
const STEP_GROUP_W: f32 = 146.0;

/// A stepper's value, centred in the fixed-width box so the buttons on either side never move.
fn stepper_value(p: &Palette, text: String, key: String) -> El {
    col()
        .w(STEP_VALUE_W)
        .center()
        .child(small(p, text).key(key))
}

/// One stepper's right-hand group, always STEP_GROUP_W wide, so every row's buttons land at the
/// same x whatever the label or the value.
fn stepper_group(less: El, value: El, more: El, tail: El) -> El {
    row()
        .w(STEP_GROUP_W)
        .gap(2.0)
        .items_center()
        .child(less)
        .child(value)
        .child(more)
        .child(tail)
}

/// The drawing's slide time: how long each scene stays on screen in Slides, unless the scene sets
/// its own. Default gives the drawing's own time back, five seconds when it has none.
fn drawing_slide_time(s: &AppState, p: &Palette) -> El {
    let default = scenes::slide_default(&s.store.document);
    let shown = scenes::slide_seconds(None, None, default);
    let group = stepper_group(
        button(p, "−", false)
            .key("slides-show-for-less")
            .label("Shorter slide time")
            .on_press(|s: &mut AppState| s.step_slide_show_for(-1)),
        stepper_value(p, format!("{shown:.1} s"), "slides-show-for".into()),
        button(p, "+", false)
            .key("slides-show-for-more")
            .label("Longer slide time")
            .on_press(|s: &mut AppState| s.step_slide_show_for(1)),
        button(p, "Auto", default.is_none())
            .w(STEP_TAIL_W)
            .key("slides-show-for-reset")
            .label("Use the default slide time")
            .help("How long each scene stays on screen in Slides, unless the scene sets its own time. Auto is five seconds.")
            .on_press(|s: &mut AppState| s.reset_slide_show_for()),
    );
    row()
        .gap(4.0)
        .items_center()
        .px(6.0)
        .child(small(p, "Slide time"))
        .child(el().grow(1.0))
        .child(group)
}

/// One scene in the Scenes section: its name, reorder and delete buttons, and its transition and
/// hold. Click selects and centres it; double-click renames it.
fn scene_row(s: &AppState, p: &Palette, n: usize, e: &Element) -> El {
    let id = e.id.clone();
    let settings = e.scene.clone().unwrap_or_default();
    let label = e.label.as_deref().map(str::trim).filter(|l| !l.is_empty());
    let name = match label {
        Some(label) => format!("{n} · {label}"),
        None => format!("{n}"),
    };
    let renaming = s.renaming.as_ref().filter(|(rid, _)| rid == &id);
    let name_el: El = if let Some((_, edit)) = renaming {
        rune::text_input(edit, type_::LABEL)
            .key(format!("scene-rename-{n}"))
            .label("Scene name")
            .single_line()
            .color(p.ink)
            .caret(p.accent, p.wash)
            .w_full()
            .h(20.0)
            .on_edit(|s: &mut AppState| {
                &mut s.renaming.as_mut().expect("renders only while renaming").1
            })
            .on_submit(move |s: &mut AppState, _| {
                if let Some((rid, edit)) = s.renaming.take() {
                    s.rename_layer(&rid, &edit.text);
                }
            })
            .on_input_key(|s: &mut AppState, key, _tx| {
                if matches!(key.key, rune::Key::Escape) {
                    s.renaming = None;
                    true
                } else {
                    false
                }
            })
    } else {
        text(name.clone())
            .key(format!("scene-name-{n}"))
            .font(type_::LABEL)
            .color(p.ink)
            .truncate()
    };
    let (up, down, delete) = (id.clone(), id.clone(), id.clone());
    let top = row()
        .gap(4.0)
        .items_center()
        .child(scene_thumb(s, &id, 44.0, 28.0, p))
        .child(el().grow(1.0).min_w(0.0).child(name_el))
        .child(
            glyph_button(
                format!("scene-present-{n}"),
                "scene",
                "Present from here",
                p,
            )
            .on_press_tx(move |s: &mut AppState, tx| s.start_presenting_at(n - 1, tx)),
        )
        .child(
            glyph_button(format!("scene-up-{n}"), "chevron-up", "Move scene up", p)
                .on_press(move |s: &mut AppState| s.move_scene(&up, -1)),
        )
        .child(
            glyph_button(
                format!("scene-down-{n}"),
                "chevron-down",
                "Move scene down",
                p,
            )
            .on_press(move |s: &mut AppState| s.move_scene(&down, 1)),
        )
        .child(
            glyph_button(format!("scene-delete-{n}"), "trash", "Delete scene", p)
                .on_press(move |s: &mut AppState| s.delete_scene(&delete)),
        );
    let transition = match settings.transition {
        Transition::Glide => "Glide",
        Transition::Cut => "Cut",
    };
    let (toggle, less, more) = (id.clone(), id.clone(), id.clone());
    let (slower, faster) = (id.clone(), id.clone());
    let hold = settings.hold.unwrap_or(DEFAULT_HOLD);
    let hold_group = stepper_group(
        button(p, "−", false)
            .key(format!("scene-hold-less-{n}"))
            .label("Shorter hold")
            .on_press(move |s: &mut AppState| s.step_scene_hold(&less, -1)),
        stepper_value(p, format!("{hold:.1} s"), format!("scene-hold-{n}")),
        button(p, "+", false)
            .key(format!("scene-hold-more-{n}"))
            .label("Longer hold")
            .on_press(move |s: &mut AppState| s.step_scene_hold(&more, 1)),
        el().w(STEP_TAIL_W),
    );
    let hold_row = row()
        .gap(4.0)
        .items_center()
        .child(
            button(p, transition, false)
                .key(format!("scene-transition-{n}"))
                .label("Transition")
                .on_press(move |s: &mut AppState| s.toggle_scene_transition(&toggle)),
        )
        .child(el().grow(1.0))
        .child(hold_group);
    let speed_group = stepper_group(
        button(p, "−", false)
            .key(format!("scene-speed-less-{n}"))
            .label("Slower drawing")
            .on_press(move |s: &mut AppState| {
                s.step_scene_speed(&slower, -1);
            }),
        stepper_value(p, speed_text(settings.speed), format!("scene-speed-{n}")),
        button(p, "+", false)
            .key(format!("scene-speed-more-{n}"))
            .label("Faster drawing")
            .on_press(move |s: &mut AppState| s.step_scene_speed(&faster, 1)),
        el().w(STEP_TAIL_W),
    );
    let speed_row = row()
        .gap(4.0)
        .items_center()
        .child(small(p, "Speed"))
        .child(el().grow(1.0))
        .child(speed_group);
    let shown = scenes::slide_seconds(
        settings.show_for,
        None,
        scenes::slide_default(&s.store.document),
    );
    let (shorter, longer, reset) = (id.clone(), id.clone(), id.clone());
    let show_for_group = stepper_group(
        button(p, "−", false)
            .key(format!("scene-show-for-less-{n}"))
            .label("Shorter time on screen in Slides")
            .on_press(move |s: &mut AppState| s.step_scene_show_for(&shorter, -1)),
        stepper_value(p, format!("{shown:.1} s"), format!("scene-show-for-{n}")),
        button(p, "+", false)
            .key(format!("scene-show-for-more-{n}"))
            .label("Longer time on screen in Slides")
            .on_press(move |s: &mut AppState| s.step_scene_show_for(&longer, 1)),
        button(p, "Auto", settings.show_for.is_none())
            .w(STEP_TAIL_W)
            .key(format!("scene-show-for-reset-{n}"))
            .label("Use the drawing's slide time")
            .help("The scene uses the drawing's slide time, which is five seconds unless changed.")
            .on_press(move |s: &mut AppState| s.reset_scene_show_for(&reset)),
    );
    let show_for_row = row()
        .gap(4.0)
        .items_center()
        .child(small(p, "Show for"))
        .child(el().grow(1.0))
        .child(show_for_group);
    let selected = s.selected.contains(&id);
    let (select, rename) = (id.clone(), id.clone());
    col()
        .key(format!("scene-row-{n}"))
        .role("option")
        .label(name)
        .focusable(true)
        .gap(4.0)
        .w_full()
        .px(6.0)
        .py(4.0)
        .radius(6.0)
        .fill(if selected { p.wash } else { Color::TRANSPARENT })
        .child(top)
        .child({
            let author = e
                .author
                .map(|a| match a {
                    crate::scene::Author::User => "by you",
                    crate::scene::Author::Ai => "by AI",
                    crate::scene::Author::Import => "imported",
                })
                .unwrap_or("");
            let note_id = id.clone();
            let has_notes = settings
                .notes
                .as_deref()
                .is_some_and(|n| !n.trim().is_empty());
            row()
                .gap(6.0)
                .items_center()
                .child(small(p, author))
                .child(
                    button(
                        p,
                        if has_notes { "Notes ✓ " } else { "Speaker notes" },
                        has_notes,
                    )
                    .key(format!("scene-notes-{n}"))
                    .label("Speaker notes")
                    .help("Private presenter notes for this slide: never exported, shown only when you turn them on while presenting (N)")
                    .on_press(move |s: &mut AppState| s.preview_scene_in_presentation(&note_id)),
                )
        })
        .child(hold_row)
        .child(speed_row)
        .child(show_for_row)
        .on_press(move |s: &mut AppState| s.select_scene(&select))
        .on_double_press(move |s: &mut AppState| {
            let label = s
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == rename)
                .and_then(|e| e.label.clone())
                .unwrap_or_default();
            s.renaming = Some((rename.clone(), rune::TextEdit::new(label)));
        })
}
