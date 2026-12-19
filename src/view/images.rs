//! Open drawings: a sliding window of numbered shortcuts and a scrolling drawer.
use super::{Palette, panel, scroll_body, small, toolbar};
use crate::app::{AppState, Popover};
use crate::shortcut_text::shortcut_label;
use rune::{Color, El, Shape, canvas, col, el, row, text};

fn width(w: f32, p: &Palette) -> f32 {
    let tools = toolbar::placement(w);
    let room = if tools.y > 60.0 {
        (w - 240.0).max(152.0)
    } else {
        tools.x - 30.0
    };
    p.sp(272.0).clamp(210.0, 320.0).min(room)
}

pub(super) fn inset(s: &AppState, w: f32, p: &Palette) -> f32 {
    if s.images_open {
        30.0 + width(w, p).max(202.0)
    } else {
        0.0
    }
}

// Use the current frame's bounds even when Fit runs on the first layout after opening.
pub(super) fn bounds(s: &AppState, w: f32, h: f32, p: &Palette) -> [f32; 4] {
    let top = if toolbar::placement(w).y > 60.0 {
        134.0
    } else {
        102.0
    };
    let height =
        (2.0 * bar_height(h) + 2.0 + s.image_count() as f32 * row_height(p)).min(h - top - 76.0);
    [20.0, top, inset(s, w, p) - 10.0, top + height]
}

// At the minimum window height keep a whole selectable row between the controls.
fn bar_height(h: f32) -> f32 {
    if h < 400. { 32. } else { 49. }
}

fn row_height(p: &Palette) -> f32 {
    p.sp(94.0).clamp(70.0, 106.0)
}

fn control(key: impl Into<String>, label: impl Into<String>, p: &Palette) -> El {
    let key: String = key.into();
    let label: String = label.into();
    row()
        .key(key)
        .center()
        .radius(7.0)
        .hover_fill(p.wash)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .focusable(true)
        .label(label.clone())
        .help(label)
}

/// The amber of an unsaved mark: light on dark chrome and dark on light chrome, so it reads
/// against the panel and wash of every theme.
fn unsaved_colour(p: &Palette) -> Color {
    rune::color::hex(if p.dark { "#ffb459" } else { "#a45500" }).unwrap()
}

/// An unsaved dot on a pill. The active pill is filled with the accent, so its dot takes the
/// panel colour the pill's number already uses; an inactive pill sits on the panel and carries
/// the amber unsaved colour.
fn pill_dot_colour(active: bool, p: &Palette) -> Color {
    if active { p.panel } else { unsaved_colour(p) }
}

fn dot(colour: Color) -> El {
    el().test_id("image-unsaved-dot")
        .size(7.0, 7.0)
        .radius(4.0)
        .fill(colour)
}

fn visible(count: usize, active: usize, slots: usize) -> std::ops::Range<usize> {
    let start = active
        .saturating_sub(slots / 2)
        .min(count.saturating_sub(slots));
    start..count.min(start + slots)
}

pub(super) fn brand(s: &AppState, w: f32, p: &Palette) -> El {
    let width = width(w, p);
    let side = if s.images_open { p.accent } else { p.muted };
    let icon = Shape::new()
        .view_box(20.0, 20.0)
        .stroke(
            vec![[2., 3.], [18., 3.], [18., 17.], [2., 17.], [2., 3.]],
            1.5,
            side,
        )
        .fill(vec![[4., 5.], [8., 5.], [8., 15.], [4., 15.]], side);
    let divider = || el().size(1., 20.).fill(p.border);
    let mut line = row()
        .items_center()
        .h(36.)
        .w_full()
        .child(
            control(
                "images-toggle",
                if s.images_open {
                    "Hide open images"
                } else {
                    "Show open images"
                },
                p,
            )
            .size(27., 28.)
            .fill(if s.images_open {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .child(canvas(icon).size(18., 18.))
            .on_press(|s: &mut AppState| s.toggle_images()),
        )
        .child(
            control(
                "file-menu-trigger",
                shortcut_label("File (Alt+F) — New, Open, Save, Save as, Export"),
                p,
            )
            .label("File menu")
            .size(48., 28.)
            .fill(if s.popover == Some(Popover::FileMenu) {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .child(text("File ▾").font(p.font_label()).color(p.ink))
            .on_press(|s: &mut AppState| {
                if s.popover == Some(Popover::FileMenu) {
                    s.popover = None
                } else {
                    s.open_file_menu()
                }
            }),
        )
        .child(divider());
    let count = s.image_count();
    let step = if count >= 100 { 34. } else { 28. };
    let slots = (((width - 118.) / step) as usize).max(1);
    for i in visible(count, s.active_image(), slots) {
        let n = i + 1;
        let active = i == s.active_image();
        let dirty = s.image_dirty(i);
        let mut pill = control(
            format!("image-pill-{n}"),
            format!(
                "{n}: {}{}",
                s.image_title(i),
                if dirty { " · Unsaved" } else { "" }
            ),
            p,
        )
        .size(step, 27.)
        .fill(if active { p.accent } else { Color::TRANSPARENT })
        .hover_fill(if active { p.accent } else { p.wash })
        .child(
            text(n.to_string())
                .font(p.font_title())
                .color(if active { p.panel } else { p.ink }),
        )
        .on_press(move |s: &mut AppState| s.switch_image(i));
        if dirty {
            pill = pill.child(dot(pill_dot_colour(active, p)).absolute(step - 6., 0.));
        }
        line = line.child(pill);
    }
    line = line.child(el().grow(1.)).child(divider()).child(
        control("image-open", shortcut_label("Open image (Ctrl+O)"), p)
            .size(28., 28.)
            .child(
                canvas(
                    Shape::new()
                        .view_box(20., 20.)
                        .stroke(vec![[2., 10.], [18., 10.]], 1.8, p.ink)
                        .stroke(vec![[10., 2.], [10., 18.]], 1.8, p.ink),
                )
                .size(17., 17.),
            )
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.open_file(tx)),
    );
    let mut title = s.image_title(s.active_image());
    if s.is_collab_active() {
        title.push_str(" · Live");
    }
    panel(p)
        .key("chrome-brand")
        .absolute(20., 20.)
        .w(width)
        .px(6.)
        .py(if toolbar::placement(w).y > 60. {
            0.
        } else {
            3.
        })
        .child(line)
        .child(el().w_full().h(1.).fill(p.border))
        .child(
            row()
                .w_full()
                .h(24.)
                .items_center()
                .px(5.)
                .child(small(p, title).truncate().w_full()),
        )
}

pub(super) fn sidebar(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let [x, y, right, bottom] = bounds(s, w, h, p);
    let width = right - x;
    let thumbs = s.image_thumb_assets();
    let mut list = col().w_full();
    let size = (row_height(p) - 10.).min(width * 0.28);
    let [tw, th] = crate::app::files::THUMB_PIXELS;
    let thumb_h = size * th as f32 / tw as f32;
    for i in 0..s.image_count() {
        let n = i + 1;
        let active = i == s.active_image();
        let ink = if active { p.accent } else { p.ink };
        let dirty = s.image_dirty(i);
        let name = s.image_title(i);
        let thumb = match s.image_preview(i) {
            Some(preview) => {
                super::files::preview_box(preview, thumbs, [size, thumb_h], 6., p, false)
            }
            None => el()
                .size(size, thumb_h)
                .radius(6.)
                .fill(p.panel)
                .border(1., p.border),
        };
        let status = if dirty {
            let unsaved = unsaved_colour(p);
            row()
                .items_center()
                .gap(5.)
                .child(dot(unsaved))
                .child(text("Unsaved").font(p.font_label()).color(unsaved))
        } else if s.image_path(i).is_none() {
            small(p, "New")
        } else {
            small(p, "Saved")
        };
        let select =
            control(format!("image-row-{n}"), format!("Switch to {name}"), p)
                .h(row_height(p) - 10.)
                .grow(1.)
                .gap(6.)
                .child(col().w(21.).center().child(
                    text(n.to_string()).font(p.font_title()).color(if active {
                        ink
                    } else {
                        p.muted
                    }),
                ))
                .child(thumb)
                .child(
                    col()
                        .w(width - size - 88.)
                        .gap(6.)
                        .child(
                            text(name.clone())
                                .font(p.font_title())
                                .color(ink)
                                .truncate()
                                .w_full(),
                        )
                        .child(status),
                )
                .on_press(move |s: &mut AppState| s.switch_image(i));
        let close = control(format!("image-close-{n}"), format!("Close {name}"), p)
            .size(28., 32.)
            .child(text("×").font(p.font_heading()).color(p.muted))
            .on_press(move |s: &mut AppState| s.close_image(i));
        list = list.child(
            row().h(row_height(p)).w_full().py(5.).child(
                row()
                    .w_full()
                    .items_center()
                    .radius(9.)
                    .fill(if active { p.wash } else { Color::TRANSPARENT })
                    .border(
                        1.,
                        if active {
                            p.accent.alpha(0.45)
                        } else {
                            Color::TRANSPARENT
                        },
                    )
                    .child(select)
                    .child(close),
            ),
        );
    }
    let folder = Shape::new()
        .view_box(24., 24.)
        .stroke(
            vec![
                [2., 18.],
                [2., 5.],
                [10., 5.],
                [12., 8.],
                [20., 8.],
                [20., 11.],
            ],
            1.8,
            p.muted,
        )
        .stroke(
            vec![
                [2., 18.],
                [6., 11.],
                [23., 11.],
                [19., 19.],
                [2., 19.],
                [2., 18.],
            ],
            1.8,
            p.muted,
        );
    panel(p)
        .key("images-panel")
        .absolute(x, y)
        .size(width, bottom - y)
        .px(8.)
        .child(
            row()
                .h(bar_height(h))
                .w_full()
                .items_center()
                .px(6.)
                .gap(10.)
                .child(text("Open images").font(p.font_title()).color(p.ink))
                .child(
                    row().px(8.).py(3.).radius(10.).fill(p.wash).child(
                        text(s.image_count().to_string())
                            .font(p.font_label())
                            .color(p.accent),
                    ),
                )
                .child(el().grow(1.))
                .child(
                    control("images-collapse", "Hide open images", p)
                        .size(26., 30.)
                        .child(text("‹").font(p.font_heading()).color(p.muted))
                        .on_press(|s: &mut AppState| s.toggle_images()),
                ),
        )
        .child(el().h(1.).w_full().fill(p.border))
        .child(scroll_body("images-scroll", list).grow(1.))
        .child(el().h(1.).w_full().fill(p.border))
        .child(
            control("image-open-footer", "Open image", p)
                .h(bar_height(h))
                .w_full()
                .px(7.)
                .gap(7.)
                .child(canvas(folder).size(21., 21.))
                .child(text("Open image…").font(p.font_title()).color(p.ink))
                .child(el().grow(1.))
                .child(small(p, shortcut_label("Ctrl+O")))
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.open_file(tx)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::{Catalogue, Roots, ThemeChoice, Themes};

    fn contrast(a: Color, b: Color) -> f32 {
        let (a, b) = (a.luminance() + 0.05, b.luminance() + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn shortcut_window_follows_the_active_image() {
        for n in 1..40 {
            for active in 0..n {
                for slots in 1..7 {
                    let range = super::visible(n, active, slots);
                    assert!(range.contains(&active));
                    assert_eq!(range.len(), slots.min(n));
                    assert!(range.end <= n);
                }
            }
        }
    }

    #[test]
    fn unsaved_dots_contrast_with_their_surface_on_every_bundled_theme() {
        for entry in Catalogue::load(&Roots::none()).entries() {
            let p = Palette::from_chrome(&entry.chrome);
            let amber = unsaved_colour(&p);
            let active = pill_dot_colour(true, &p);
            let inactive = pill_dot_colour(false, &p);
            assert!(
                contrast(active, p.accent) >= 3.0,
                "{}: active pill dot {} on accent {} is {:.2}:1",
                entry.name,
                active.hex(),
                p.accent.hex(),
                contrast(active, p.accent)
            );
            assert!(
                contrast(inactive, p.panel) >= 4.5,
                "{}: inactive pill dot {} on panel {} is {:.2}:1",
                entry.name,
                inactive.hex(),
                p.panel.hex(),
                contrast(inactive, p.panel)
            );
            assert!(
                contrast(amber, p.panel) >= 4.5,
                "{}: drawer dot {} on panel {} is {:.2}:1",
                entry.name,
                amber.hex(),
                p.panel.hex(),
                contrast(amber, p.panel)
            );
            assert!(
                contrast(amber, p.wash) >= 3.0,
                "{}: drawer dot {} on active row wash {} is {:.2}:1",
                entry.name,
                amber.hex(),
                p.wash.hex(),
                contrast(amber, p.wash)
            );
        }
    }

    #[test]
    fn the_window_draws_the_theme_readable_dot_on_the_pill_and_in_the_drawer() {
        for slug in ["matte-black", "crtalo-light"] {
            let mut s = crate::app::tests::state();
            s.insert("rect");
            s.images_open = true;
            s.snapshot_only = false;
            s.themes = Themes::load(Roots::none(), ThemeChoice::Named(slug.to_owned()));
            let rt = crate::app::tests::rt_for(s);
            let catalogue = Catalogue::load(&Roots::none());
            let entry = catalogue.get(slug).expect("a bundled theme");
            let p = Palette::from_chrome(&entry.chrome);
            let dots: Vec<_> = rt
                .elements()
                .into_iter()
                .filter(|e| e.test_id.as_deref() == Some("image-unsaved-dot"))
                .collect();
            assert_eq!(dots.len(), 2, "{slug}: one pill dot and one drawer dot");
            let pill = dots
                .iter()
                .find(|e| e.rect[1] < 100.0)
                .unwrap_or_else(|| panic!("{slug}: no dot in the brand strip"));
            let drawer = dots
                .iter()
                .find(|e| e.rect[1] >= 100.0)
                .unwrap_or_else(|| panic!("{slug}: no dot in the open images drawer"));
            assert_eq!(
                pill.fill, p.panel,
                "{slug}: active pill dot uses the panel ink"
            );
            assert_eq!(
                drawer.fill,
                unsaved_colour(&p),
                "{slug}: drawer dot uses the unsaved amber"
            );
        }
    }
}
