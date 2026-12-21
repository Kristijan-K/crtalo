//! The Shapes panel: searchable shape-pack browser, pack chips, favourites/recents, a
//! virtualized thumbnail grid, path-shape and icon previews, drag-to-insert and the pack manager.
//! Every state change and action lives in `app/shapes_panel.rs`; this module only draws it.
use super::{Palette, button, panel, small, title};
use crate::ai::IconLook;
use crate::app::AppState;
use crate::app::shapes_panel::{ShapeEntry, SyntheticTile};
use crate::packs::LoadedPack;
use crate::packs::format::{PackShape, Paint, ShapeType};
use rune::{
    Color, Cursor, El, KeyEvent, ScrollSpec, Shape, Tx, canvas, col, el, row, text, text_input,
};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

fn note(p: &Palette, s: impl Into<String>) -> El {
    small(p, s).wrap()
}

fn section_label(p: &Palette, label: &str) -> El {
    small(p, label.to_owned())
        .font(p.font_label())
        .color(p.muted)
}

pub(super) fn popover(s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let y = 20.0 + p.sp(76.0).max(60.0);
    let pop_w = p.sp(392.0).max(280.0).min((w - 16.0).max(220.0));
    let pop_h = (h - y - 10.0).min(p.sp(680.0).max(360.0)).max(180.0);
    let x = 24.0_f32.min((w - pop_w - 8.0).max(8.0));
    let heading = if s.shapes_panel.replace_mode {
        "Replace with…"
    } else {
        "Elements"
    };
    let mut body = col()
        .key("shapes-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(p.sp(8.0).max(5.0))
        .child(header(s, p, heading));
    if !s.shapes_panel.replace_mode && !s.shapes_panel.manager_open {
        body = body.child(mode_switch_row(p));
    }
    if s.shapes_panel.manager_open {
        body = body.child(manager_view(s, p));
    } else {
        body = body.child(search_field(s, p)).child(pack_chips(s, p));
        if s.packs_have_icons() {
            body = body.child(icon_look_row(s, p));
        }
        body = body.child(result_grid(s, p, pop_w));
    }
    body = body.child(note(
        p,
        if s.shapes_panel.manager_open {
            "Packs are local files. Nothing is downloaded."
        } else if s.shapes_panel.replace_mode {
            "Choose a shape to replace the selection, keeping its place, size, label and connections."
        } else {
            "Click an element to place it, or drag it onto the canvas. Click a pack chip to filter to that pack."
        },
    ));
    panel(p)
        .key("shapes-panel")
        .absolute(x, y)
        .w(pop_w)
        .h(pop_h)
        .padding(p.sp(14.0).max(10.0))
        .gap(p.sp(8.0).max(5.0))
        .child(body)
}

fn header(s: &AppState, p: &Palette, heading: &str) -> El {
    let mut line = row()
        .key("shapes-header")
        .w_full()
        .items_center()
        .gap(6.0)
        .child(el().grow(1.0).child(title(p, heading)));
    if !s.shapes_panel.replace_mode {
        line = line.child(
            button(p, "⚙", s.shapes_panel.manager_open)
                .key("shapes-manager-toggle")
                .label("Shape packs")
                .help("Shape packs: enable, install or remove packs")
                .on_press(|s: &mut AppState| {
                    let open = !s.shapes_panel.manager_open;
                    s.show_pack_manager(open);
                }),
        );
    }
    line.child(
        button(p, "Close", false)
            .key("shapes-close")
            .on_press(|s: &mut AppState| s.close_shapes_panel()),
    )
}

fn mode_switch_row(p: &Palette) -> El {
    row()
        .key("elements-mode-row")
        .w_full()
        .gap(p.sp(5.0).max(3.0))
        .child(
            button(p, "Elements", true)
                .key("elements-tab-elements")
                .on_press(|_s: &mut AppState| {}),
        )
        .child(
            button(p, "My components", false)
                .key("elements-tab-components")
                .help("Open your reusable component masters and tokens")
                .on_press(|s: &mut AppState| {
                    s.popover = None;
                    s.open_components_library();
                }),
        )
}

fn search_field(s: &AppState, p: &Palette) -> El {
    text_input(&s.shapes_panel.query, p.font_label())
        .key("shapes-search")
        .label("Search elements")
        .single_line()
        .autofocus()
        .on_edit(|s: &mut AppState| &mut s.shapes_panel.query)
        .on_input_change(|s: &mut AppState, _tx| s.refresh_shapes_browser())
        .on_input_key(|s: &mut AppState, key: &KeyEvent, _tx| s.shapes_search_key(key))
        .placeholder("Search elements and shapes…", p.muted)
        .caret(p.accent, p.wash)
        .color(p.ink)
        .w_full()
        .h(p.sp(34.0).max(28.0))
        .padding(p.sp(8.0).max(5.0))
        .radius(p.sp(8.0).max(5.0))
        .fill(p.wash)
        .border(1.0, p.border)
}

fn pack_chips(s: &AppState, p: &Palette) -> El {
    let mut rail = row()
        .key("shapes-pack-chips")
        .w_full()
        .gap(p.sp(5.0).max(3.0))
        .flex_wrap();
    let all_active = s.shapes_panel.selected_packs.is_none();
    rail = rail.child(
        button(p, "All", all_active)
            .key("shape-pack-all")
            .on_press(|s: &mut AppState| s.select_shape_pack_chip(None))
            .on_secondary_press(|s: &mut AppState, _, _| s.select_shape_pack_chip(None)),
    );
    let selected = s.shapes_panel.selected_packs.as_ref();
    for (id, name) in [("data", "Data"), ("ui", "UI")] {
        let active = selected.is_some_and(|set| set.contains(id));
        rail = rail.child(
            button(p, name, active)
                .key(format!("shape-pack-{id}"))
                .help("Click to show only this category · click again for All")
                .on_press(move |s: &mut AppState| s.select_shape_pack_chip(Some(id)))
                .on_secondary_press(move |s: &mut AppState, _, _| s.solo_shape_pack_chip(id))
                .on_long_press(move |s: &mut AppState, _, _| s.solo_shape_pack_chip(id)),
        );
    }
    let reg = s.shapes_registry.borrow();
    if let Some(reg) = reg.as_ref() {
        for pack in reg.packs() {
            if !pack.enabled {
                continue;
            }
            let id = pack.meta.id.clone();
            let active = selected.is_some_and(|set| set.contains(&id));
            let press_id = id.clone();
            let solo_id = id.clone();
            let long_id = id.clone();
            rail = rail.child(
                button(p, pack.meta.name.clone(), active)
                    .key(format!("shape-pack-{}", id))
                    .help("Click to show only this pack · click again for All")
                    .on_press(move |s: &mut AppState| s.select_shape_pack_chip(Some(&press_id)))
                    .on_secondary_press(move |s: &mut AppState, _, _| {
                        s.solo_shape_pack_chip(&solo_id)
                    })
                    .on_long_press(move |s: &mut AppState, _, _| s.solo_shape_pack_chip(&long_id)),
            );
        }
    }
    rail
}

fn icon_look_row(s: &AppState, p: &Palette) -> El {
    let look = s.settings.icon_look;
    let mut line = row()
        .key("shapes-icon-look")
        .w_full()
        .items_center()
        .gap(6.0)
        .child(small(p, "Icon look"))
        .child(el().grow(1.0))
        .child(
            button(p, "Picture", look == IconLook::Picture)
                .key("shapes-look-picture")
                .on_press(|s: &mut AppState| s.set_icon_look(IconLook::Picture)),
        )
        .child(
            button(p, "Ink", look == IconLook::Ink)
                .key("shapes-look-ink")
                .on_press(|s: &mut AppState| s.set_icon_look(IconLook::Ink)),
        );
    let _ = &mut line;
    line
}

fn result_grid(s: &AppState, p: &Palette, pop_w: f32) -> El {
    let show_names = pop_w >= p.sp(360.0).max(340.0);
    let tile = p.sp(56.0).max(44.0);
    let label_h = if show_names {
        p.sp(19.0).max(14.0)
    } else {
        0.0
    };
    let cell_h = tile + label_h;
    let count = s.shapes_panel.entries.len();
    if count == 0 {
        return col()
            .key("shapes-empty")
            .w_full()
            .grow(1.0)
            .center()
            .child(small(p, "No shapes match that search."));
    }
    let header_rows = s.shapes_panel.header_rows.clone();
    let mut hasher = DefaultHasher::new();
    s.shapes_panel.version.hash(&mut hasher);
    for c in [p.ink, p.panel, p.wash, p.border, p.accent] {
        (c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()).hash(&mut hasher);
    }
    p.dark.hash(&mut hasher);
    p.scale.to_bits().hash(&mut hasher);
    let version = hasher.finish();
    let gap = p.sp(6.0).max(4.0);
    let p_copy = *p;
    let grid = col()
        .key("shapes-grid")
        .w_full()
        .gap(gap)
        .virtual_grid(
            count,
            (tile, cell_h),
            move |s: &AppState, i| {
                Cow::Borrowed(
                    s.shapes_panel
                        .entries
                        .get(i)
                        .map(ShapeEntry::key)
                        .unwrap_or(""),
                )
            },
            move |s: &AppState, i| entry_el(s, &p_copy, i, tile, cell_h, show_names),
        )
        .virtual_grid_full_rows(header_rows)
        .virtual_rows_version(version);
    col()
        .key("shapes-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(grid)
}

fn entry_el(
    s: &AppState,
    p: &Palette,
    index: usize,
    tile: f32,
    cell_h: f32,
    show_names: bool,
) -> El {
    let Some(entry) = s.shapes_panel.entries.get(index) else {
        return el().size(tile, cell_h);
    };
    match entry {
        ShapeEntry::Header {
            key,
            title,
            toggle,
            collapsed,
        } => {
            let mut line = row()
                .key(format!("shape-row-{key}"))
                .w_full()
                .h(p.sp(24.0).max(18.0))
                .items_center()
                .gap(5.0)
                .padding(0.0)
                .role("button")
                .label(title.clone())
                .focusable(toggle.is_some())
                .child(
                    text(format!(
                        "{} {}",
                        if toggle.is_some() {
                            if *collapsed { "▸" } else { "▾" }
                        } else {
                            ""
                        },
                        title
                    ))
                    .font(p.font_label())
                    .color(p.muted)
                    .truncate(),
                );
            if let Some((pack, category)) = toggle {
                let (pack, category) = (pack.clone(), category.clone());
                line = line
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut AppState| s.toggle_shape_category(&pack, &category));
            }
            line
        }
        ShapeEntry::Tile {
            key,
            pack,
            id,
            name,
            synthetic,
        } => {
            let scope = key
                .strip_prefix("tile:")
                .and_then(|rest| rest.split_once(':'))
                .map(|(scope, _)| scope)
                .unwrap_or("search");
            let suffix = if scope == "search" {
                String::new()
            } else {
                format!("{scope}-")
            };
            let stencil_key = format!("{pack}/{id}");
            let favourite = {
                let reg = s.shapes_registry.borrow();
                reg.as_ref()
                    .is_some_and(|reg| reg.is_favourite(&stencil_key))
            };
            let pack_id = pack.clone();
            let id_press = id.clone();
            let id_drag = id.clone();
            let pack_drag = pack.clone();
            let id_star = id.clone();
            let id_star_pack = pack.clone();
            let synthetic_press = *synthetic;
            let mut thumb = el()
                .key(format!("shape-tile-{suffix}{pack}-{id}"))
                .w(tile)
                .h(tile)
                .radius(p.sp(8.0).max(5.0))
                .fill(if favourite {
                    p.wash
                } else {
                    p.wash.alpha(0.45)
                })
                .border(1.0, p.border)
                .clip_rounded(p.sp(8.0).max(5.0))
                .role("button")
                .label(name.clone())
                .help(name.clone())
                .cursor(Cursor::Pointer)
                .focusable(true)
                .on_press(move |s: &mut AppState| {
                    s.click_shape_tile(&pack_id, &id_press, synthetic_press)
                })
                .on_drag(move |s: &mut AppState, d, tx| {
                    s.shape_tile_drag(&pack_drag, &id_drag, d, tx)
                });
            thumb = thumb.child(thumbnail(s, p, pack, id, tile, *synthetic, name));
            let star = if synthetic.is_none() {
                let pack_star = id_star_pack.clone();
                row()
                    .key(format!("shape-star-{suffix}{pack}-{id}"))
                    .absolute(tile - p.sp(17.0).max(14.0), 2.0)
                    .w(p.sp(15.0).max(12.0))
                    .h(p.sp(15.0).max(12.0))
                    .center()
                    .radius(4.0)
                    .role("button")
                    .label(if favourite {
                        "Remove favourite"
                    } else {
                        "Favourite"
                    })
                    .help(if favourite {
                        "Remove from favourites"
                    } else {
                        "Add to favourites"
                    })
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .child(
                        text(if favourite { "★" } else { "☆" })
                            .font(p.font_label())
                            .color(if favourite { p.accent } else { p.muted }),
                    )
                    .on_press(move |s: &mut AppState| {
                        s.toggle_shape_favourite(&pack_star, &id_star)
                    })
            } else {
                el()
            };
            let mut tile_col = col()
                .key(key.clone())
                .w(tile)
                .h(cell_h)
                .items_center()
                .gap(1.0)
                .child(thumb.child(star));
            if show_names {
                tile_col = tile_col.child(
                    text(name.clone())
                        .font(p.font_label())
                        .color(p.ink)
                        .max_lines(1)
                        .truncate()
                        .w(tile),
                );
            }
            tile_col
        }
    }
}

fn thumbnail(
    s: &AppState,
    p: &Palette,
    pack: &str,
    id: &str,
    tile: f32,
    synthetic: Option<SyntheticTile>,
    name: &str,
) -> El {
    let inner = (tile - p.sp(8.0).max(6.0)).max(16.0);
    if let Some(tile_kind) = synthetic {
        return synthetic_thumbnail(
            p,
            tile_kind,
            inner,
            &format!("shape-thumb-{pack}-{id}"),
            name,
        );
    }
    let reg = s.shapes_registry.borrow();
    let Some(reg) = reg.as_ref() else {
        return el();
    };
    let Some((loaded, shape)) = reg.shape(pack, id) else {
        return placeholder_thumb(p, inner);
    };
    match shape.kind {
        ShapeType::Icon => icon_thumbnail(s, p, pack, id, loaded, shape, inner),
        ShapeType::Path => path_thumbnail(p, loaded, shape, inner),
        ShapeType::Component => placeholder_thumb(p, inner),
    }
}

fn placeholder_thumb(p: &Palette, inner: f32) -> El {
    let shape = Shape::new().view_box(24.0, 24.0).stroke_with(
        vec![[4.0, 4.0], [20.0, 4.0], [20.0, 20.0], [4.0, 20.0]],
        true,
        1.4,
        rune::LineCap::Round,
        p.muted,
    );
    canvas(shape).size(inner, inner)
}

fn synthetic_thumbnail(p: &Palette, kind: SyntheticTile, inner: f32, key: &str, name: &str) -> El {
    let mut shape = Shape::new().view_box(24.0, 24.0);
    let ink = p.muted;
    let accent = p.accent;
    match kind {
        SyntheticTile::PartitionHorizontal => {
            for y in [6.0, 12.0, 18.0] {
                shape = shape.line([3.0, y], [21.0, y], 1.5, rune::LineCap::Round, ink);
            }
        }
        SyntheticTile::PartitionVertical => {
            for x in [6.0, 12.0, 18.0] {
                shape = shape.line([x, 3.0], [x, 21.0], 1.5, rune::LineCap::Round, ink);
            }
        }
        SyntheticTile::UmlClass => {
            shape = shape
                .stroke_with(
                    vec![[4.0, 4.0], [20.0, 4.0], [20.0, 20.0], [4.0, 20.0]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([4.0, 9.5], [20.0, 9.5], 1.2, rune::LineCap::Round, ink)
                .line([4.0, 14.5], [20.0, 14.5], 1.2, rune::LineCap::Round, ink)
                .line([7.5, 6.8], [16.5, 6.8], 1.4, rune::LineCap::Round, accent);
        }
        SyntheticTile::UmlSequence => {
            shape = shape
                .stroke_with(
                    vec![[3.5, 4.0], [9.5, 4.0], [9.5, 8.0], [3.5, 8.0]],
                    true,
                    1.2,
                    rune::LineCap::Round,
                    ink,
                )
                .stroke_with(
                    vec![[14.5, 4.0], [20.5, 4.0], [20.5, 8.0], [14.5, 8.0]],
                    true,
                    1.2,
                    rune::LineCap::Round,
                    ink,
                )
                .line([6.5, 8.0], [6.5, 20.0], 1.1, rune::LineCap::Round, ink)
                .line([17.5, 8.0], [17.5, 20.0], 1.1, rune::LineCap::Round, ink)
                .line([6.5, 12.0], [17.5, 12.0], 1.3, rune::LineCap::Round, accent)
                .line([15.2, 10.2], [17.5, 12.0], 1.2, rune::LineCap::Round, accent)
                .line([15.2, 13.8], [17.5, 12.0], 1.2, rune::LineCap::Round, accent)
                .line([17.5, 16.5], [6.5, 16.5], 1.2, rune::LineCap::Round, ink)
                .line([8.8, 14.7], [6.5, 16.5], 1.1, rune::LineCap::Round, ink)
                .line([8.8, 18.3], [6.5, 16.5], 1.1, rune::LineCap::Round, ink);
        }
        SyntheticTile::ErdTable => {
            shape = shape
                .fill(vec![[4.0, 4.0], [20.0, 4.0], [20.0, 9.0], [4.0, 9.0]], ink.alpha(0.28))
                .stroke_with(
                    vec![[4.0, 4.0], [20.0, 4.0], [20.0, 20.0], [4.0, 20.0]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([4.0, 9.0], [20.0, 9.0], 1.2, rune::LineCap::Round, ink)
                .line([4.0, 14.5], [20.0, 14.5], 1.0, rune::LineCap::Round, ink)
                .line([7.0, 11.8], [9.0, 11.8], 1.6, rune::LineCap::Round, accent)
                .line([11.0, 11.8], [17.5, 11.8], 1.2, rune::LineCap::Round, ink)
                .line([7.0, 17.2], [17.5, 17.2], 1.2, rune::LineCap::Round, ink);
        }
        SyntheticTile::DatabaseCylinder => {
            let top = rune::Path::new()
                .move_to([5.0, 7.0])
                .cubic_to([5.0, 4.5], [19.0, 4.5], [19.0, 7.0])
                .cubic_to([19.0, 9.5], [5.0, 9.5], [5.0, 7.0])
                .close();
            let bottom = rune::Path::new()
                .move_to([5.0, 17.0])
                .cubic_to([5.0, 19.5], [19.0, 19.5], [19.0, 17.0]);
            shape = shape
                .stroke_path(&top, 1.4, rune::LineCap::Round, ink)
                .line([5.0, 7.0], [5.0, 17.0], 1.4, rune::LineCap::Round, ink)
                .line([19.0, 7.0], [19.0, 17.0], 1.4, rune::LineCap::Round, ink)
                .stroke_path(&bottom, 1.4, rune::LineCap::Round, ink);
        }
        SyntheticTile::Table => {
            shape = shape
                .stroke_with(
                    vec![[4.0, 5.0], [20.0, 5.0], [20.0, 19.0], [4.0, 19.0]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([4.0, 9.7], [20.0, 9.7], 1.1, rune::LineCap::Round, ink)
                .line([4.0, 14.3], [20.0, 14.3], 1.1, rune::LineCap::Round, ink)
                .line([9.3, 5.0], [9.3, 19.0], 1.1, rune::LineCap::Round, ink)
                .line([14.7, 5.0], [14.7, 19.0], 1.1, rune::LineCap::Round, ink);
        }
        SyntheticTile::UiButton => {
            shape = shape
                .fill(vec![[3.5, 8.0], [20.5, 8.0], [20.5, 16.0], [3.5, 16.0]], accent.alpha(0.18))
                .stroke_with(
                    vec![[3.5, 8.0], [20.5, 8.0], [20.5, 16.0], [3.5, 16.0]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([8.0, 12.0], [16.0, 12.0], 1.8, rune::LineCap::Round, accent);
        }
        SyntheticTile::UiInput => {
            shape = shape
                .stroke_with(
                    vec![[3.5, 8.0], [20.5, 8.0], [20.5, 16.0], [3.5, 16.0]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([7.0, 10.2], [7.0, 13.8], 1.5, rune::LineCap::Round, accent)
                .line([9.5, 12.0], [17.0, 12.0], 1.1, rune::LineCap::Round, ink.alpha(0.6));
        }
        SyntheticTile::UiCard => {
            shape = shape
                .fill(vec![[4.5, 4.5], [19.5, 4.5], [19.5, 11.5], [4.5, 11.5]], ink.alpha(0.18))
                .stroke_with(
                    vec![[4.5, 4.5], [19.5, 4.5], [19.5, 19.5], [4.5, 19.5]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([7.0, 14.2], [17.0, 14.2], 1.4, rune::LineCap::Round, ink)
                .line([7.0, 17.0], [13.5, 17.0], 1.1, rune::LineCap::Round, ink.alpha(0.7));
        }
        SyntheticTile::UiNavbar => {
            shape = shape
                .fill(vec![[3.0, 8.5], [21.0, 8.5], [21.0, 15.5], [3.0, 15.5]], ink.alpha(0.15))
                .stroke_with(
                    vec![[3.0, 8.5], [21.0, 8.5], [21.0, 15.5], [3.0, 15.5]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([5.5, 12.0], [8.0, 12.0], 2.0, rune::LineCap::Round, accent)
                .line([12.0, 12.0], [14.0, 12.0], 1.3, rune::LineCap::Round, ink)
                .line([16.0, 12.0], [18.5, 12.0], 1.3, rune::LineCap::Round, ink);
        }
        SyntheticTile::UiModal => {
            shape = shape
                .stroke_with(
                    vec![[3.0, 4.0], [21.0, 4.0], [21.0, 20.0], [3.0, 20.0]],
                    true,
                    1.1,
                    rune::LineCap::Round,
                    ink.alpha(0.55),
                )
                .fill(vec![[6.0, 7.0], [18.0, 7.0], [18.0, 17.0], [6.0, 17.0]], p.panel)
                .stroke_with(
                    vec![[6.0, 7.0], [18.0, 7.0], [18.0, 17.0], [6.0, 17.0]],
                    true,
                    1.4,
                    rune::LineCap::Round,
                    ink,
                )
                .line([8.5, 10.5], [14.0, 10.5], 1.3, rune::LineCap::Round, ink)
                .line([12.5, 14.0], [16.0, 14.0], 1.6, rune::LineCap::Round, accent);
        }
    }
    canvas(shape)
        .key(key.to_owned())
        .size(inner, inner)
        .help(name.to_owned())
}

fn icon_thumbnail(
    s: &AppState,
    _p: &Palette,
    pack: &str,
    id: &str,
    _loaded: &LoadedPack,
    _shape: &PackShape,
    inner: f32,
) -> El {
    let key = format!("{pack}/{id}");
    let Some(asset) = s.shapes_panel.icon_assets.get(&key) else {
        return placeholder_thumb(_p, inner);
    };
    let Some(thumbs) = s.shapes_panel.thumbs.as_ref() else {
        return placeholder_thumb(_p, inner);
    };
    let picture = thumbs.picture_as(asset, &[], crate::assets::svg_pixels(64.0));
    match picture {
        crate::assets::Picture::Ready(image) => {
            let [w, h] = image.size().unwrap_or([64, 64]);
            let (w, h) = (w as f32, h as f32);
            let scale = (inner / w.max(1.0)).min(inner / h.max(1.0));
            let (dw, dh) = ((w * scale).max(1.0), (h * scale).max(1.0));
            let x = (inner - dw) / 2.0;
            let y = (inner - dh) / 2.0;
            el().key(format!("shape-thumb-image-{pack}-{id}"))
                .absolute(x, y)
                .size(dw, dh)
                .pixels(image.pixels())
        }
        crate::assets::Picture::Loading => placeholder_thumb(_p, inner),
        crate::assets::Picture::Broken(_) => placeholder_thumb(_p, inner),
    }
}

fn resolve_pack_colour(
    value: &str,
    tokens: &BTreeMap<String, String>,
    for_fill: bool,
    p: &Palette,
) -> Color {
    let mut current = value.trim().to_owned();
    for _ in 0..8 {
        match current.as_str() {
            "paper" => return p.panel,
            "ink" | "auto" => return p.ink,
            "transparent" => return Color::TRANSPARENT,
            other if other.starts_with('$') => {
                let name = &other[1..];
                match tokens.get(name) {
                    Some(next) => {
                        current = next.clone();
                        continue;
                    }
                    None => return p.ink,
                }
            }
            other => {
                return rune::color::hex(other).unwrap_or(if for_fill { p.panel } else { p.ink });
            }
        }
    }
    p.ink
}

fn resolves_to_ink(value: &str, tokens: &BTreeMap<String, String>) -> bool {
    let mut current = value.trim();
    for _ in 0..8 {
        match current {
            "ink" | "auto" => return true,
            other if other.starts_with('$') => match tokens.get(&other[1..]) {
                Some(next) => current = next.trim(),
                None => return true,
            },
            _ => return false,
        }
    }
    true
}

fn path_thumbnail(p: &Palette, loaded: &LoadedPack, shape: &PackShape, inner: f32) -> El {
    let key = format!(
        "shape-thumb-{}-{}-{}-{}",
        loaded.meta.id,
        shape.id,
        p.dark,
        p.scale.to_bits()
    );
    let version = format!(
        "{}:{}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{}:{}",
        loaded.meta.id,
        shape.id,
        p.ink,
        p.panel,
        p.wash,
        p.muted,
        p.border,
        p.accent,
        p.dark,
        p.scale.to_bits()
    );
    let shape_clone = shape.clone();
    let tokens = loaded.meta.tokens.clone();
    let p_copy = *p;
    let canvas_key = key.clone();
    rune::memo(key, version, move || {
        let size = shape_clone.size;
        let scale = (inner / size[0].max(1.0)).min(inner / size[1].max(1.0));
        let draw_w = (size[0] * scale).max(1.0);
        let draw_h = (size[1] * scale).max(1.0);
        let offset_x = (inner - draw_w) / 2.0;
        let offset_y = (inner - draw_h) / 2.0;
        let (sx, sy, tx, ty) = if shape_clone.keep_aspect {
            let side = draw_w.min(draw_h);
            (
                side,
                side,
                offset_x + (draw_w - side) / 2.0,
                offset_y + (draw_h - side) / 2.0,
            )
        } else {
            (draw_w, draw_h, offset_x, offset_y)
        };
        let affine = kurbo::Affine::new([
            f64::from(sx),
            0.0,
            0.0,
            f64::from(sy),
            f64::from(tx),
            f64::from(ty),
        ]);
        let style = shape_clone.style.clone().unwrap_or_default();
        let fill = resolve_pack_colour(&style.fill, &tokens, true, &p_copy);
        let raw_stroke = resolve_pack_colour(&style.stroke, &tokens, false, &p_copy);
        // On pastel/opaque stencil badges (AWS/Azure/GCP/K8s), inner "ink" marks must contrast
        // against the fill rather than blending into the badge on dark Omarchy themes.
        let inner_ink = if fill.a >= 0.5 && resolves_to_ink(&style.stroke, &tokens) {
            p_copy.on(fill)
        } else {
            raw_stroke
        };
        let stroke = raw_stroke;
        let stroke_width = (style.stroke_width * scale).clamp(0.9, 3.0);
        let mut out = Shape::new().view_box(inner, inner);
        for part in &shape_clone.parts {
            let Some(d) = crate::geometry::transform_svg_path(&part.d, affine) else {
                continue;
            };
            let width = stroke_width * part.width.unwrap_or(1.0);
            let rule = match part.fill_rule {
                crate::packs::format::FillRule::EvenOdd => rune::FillRule::EvenOdd,
                crate::packs::format::FillRule::NonZero => rune::FillRule::NonZero,
            };
            out = match part.paint {
                Paint::Outline => out.fill_svg_with(&d, rule, fill).stroke_svg(
                    &d,
                    width,
                    rune::LineCap::Round,
                    stroke,
                ),
                Paint::Stroke => out.stroke_svg(&d, width, rune::LineCap::Round, inner_ink),
                Paint::Ink => out.fill_svg_with(&d, rule, inner_ink),
                Paint::Fill => out.fill_svg_with(&d, rule, fill),
            };
        }
        canvas(out).key(canvas_key).size(inner, inner)
    })
}

fn manager_view(s: &AppState, p: &Palette) -> El {
    let mut body = col()
        .key("shapes-manager")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0);
    body = body.child(section_label(p, "SHAPE PACKS"));
    body = body.child(
        row()
            .key("shapes-manager-actions")
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .child(
                button(p, "Install from file…", false)
                    .key("shapes-install-pack")
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.choose_pack_install(tx)),
            )
            .child(
                button(p, "Make a pack from SVG icons", false)
                    .key("shapes-pack-docs")
                    .on_press(|_s: &mut AppState, tx: &mut Tx| {
                        let _ = tx.open_url(
                            "https://github.com/Kristijan-K/crtalo/blob/main/docs/features/shape-packs.md",
                        );
                    }),
            ),
    );
    body = body.child(note(
        p,
        "Bundled packs are built in. User packs live under the app data folder. Install a .crtalo-pack.json file, or build one from an SVG folder with `crtalo pack build` (docs/features/shape-packs.md).",
    ));
    let reg = s.shapes_registry.borrow();
    let Some(reg) = reg.as_ref() else {
        return body;
    };
    let mut list = col().key("shapes-pack-list").w_full().gap(6.0);
    let mut any_pack = false;
    for pack in reg.packs() {
        any_pack = true;
        let id = pack.meta.id.clone();
        let enabled = pack.enabled;
        let user = matches!(pack.source, crate::packs::PackSource::User(_));
        let toggle_id = id.clone();
        let remove_id = id.clone();
        let mut info = col()
            .key(format!("shape-pack-row-{}", pack.meta.id))
            .w_full()
            .gap(2.0)
            .padding(p.sp(8.0).max(5.0))
            .radius(p.sp(8.0).max(5.0))
            .fill(p.wash.alpha(0.55))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(6.0)
                    .child(
                        text(format!("{} · {}", pack.meta.name, pack.meta.version))
                            .font(p.font_body())
                            .color(p.ink)
                            .truncate(),
                    )
                    .child(el().grow(1.0))
                    .child(
                        button(p, if enabled { "On" } else { "Off" }, enabled)
                            .key(format!("shape-pack-toggle-{}", pack.meta.id))
                            .on_press(move |s: &mut AppState| {
                                let on = {
                                    let reg = s.shapes_registry.borrow();
                                    reg.as_ref().is_some_and(|reg| reg.enabled(&toggle_id))
                                };
                                s.set_pack_enabled(&toggle_id, !on);
                            }),
                    ),
            )
            .child(
                small(
                    p,
                    format!(
                        "{} · {} shapes · {} · {}",
                        pack.meta.id,
                        pack.shapes.len(),
                        match pack.source {
                            crate::packs::PackSource::Bundled => "bundled",
                            crate::packs::PackSource::User(_) => "user pack",
                        },
                        pack.meta.license.name
                    ),
                )
                .w_full()
                .wrap(),
            );
        if let Some(url) = &pack.meta.license.url {
            info = info.child(note(p, format!("License URL: {url}")));
        }
        if let Some(attribution) = &pack.meta.license.attribution {
            info = info.child(note(p, format!("Attribution: {attribution}")));
        }
        if let Some(remove) = user.then(|| {
            button(p, "Remove", false)
                .key(format!("shape-pack-remove-{}", pack.meta.id))
                .on_press(move |s: &mut AppState| s.remove_pack(&remove_id))
        }) {
            info = info.child(remove);
        }
        list = list.child(info);
    }
    if !any_pack {
        list = list.child(small(p, "No packs are installed."));
    }
    body = body.child(super::scroll_body("shapes-manager-scroll", list));
    for broken in reg.broken() {
        body = body.child(
            text(format!("Broken pack {}: {}", broken.id, broken.error))
                .font(p.font_label())
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    if !reg.broken().is_empty() {
        body = body.child(
            note(
                p,
                "Broken user packs are listed here and never partially loaded. Fix or remove the pack.json under the data folder's packs directory.",
            )
            .key("shapes-broken-note"),
        );
    }
    // Keep the icon look choice reachable from the manager as well.
    if s.packs_have_icons() {
        body = body.child(icon_look_row(s, p));
    }
    body
}

#[cfg(test)]
mod tests {
    use crate::app::tests::state;
    use crate::app::{AppState, Popover};
    use crate::assets::Picture;
    use crate::packs::Registry;
    use crate::view;
    use rune::{Env, Runtime};

    fn isolated(label: &str) -> (AppState, std::path::PathBuf) {
        let mut s = state();
        let root = std::env::temp_dir().join(format!(
            "crtalo-sp4-view-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let reg = Registry::load_in(&root, &s.settings);
        s.shapes_panel.register_icons(&reg);
        *s.shapes_registry.borrow_mut() = Some(reg);
        (s, root)
    }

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

    fn open_and_search(rt: &mut Runtime<AppState>, text: &str) {
        rt.update(|s, _| {
            s.open_shapes_panel();
            s.shapes_panel.query = rune::TextEdit::new(text);
            s.shapes_panel.query.focused = true;
            s.refresh_shapes_browser();
        });
        rt.frame(0.02);
    }

    #[test]
    fn the_shapes_panel_opens_from_insert_searches_and_click_inserts() {
        let (s, root) = isolated("open-click");
        let mut rt = rt_sized(s, 1400.0, 900.0);
        click(&mut rt, "diagram-menu-trigger");
        assert!(has(&rt, "insert-shapes"));
        click(&mut rt, "insert-shapes");
        assert_eq!(rt.state.popover, Some(Popover::Shapes));
        assert!(has(&rt, "shapes-panel"));
        assert!(has(&rt, "shapes-search"));
        assert!(has(&rt, "shape-pack-all"));
        assert!(has(&rt, "shape-pack-bpmn"));
        assert!(has(&rt, "shapes-header"));
        rt.update(|s, _| {
            s.shapes_panel.query = rune::TextEdit::new("gateway");
            s.refresh_shapes_browser();
        });
        rt.frame(0.02);
        assert!(has(&rt, "shape-tile-bpmn-gateway-exclusive"));
        assert!(has(&rt, "shape-star-bpmn-gateway-exclusive"));
        // Typing live filters the same way through the search field.
        rt.update(|s, _| {
            s.shapes_panel.query = rune::TextEdit::new("gateway");
            s.refresh_shapes_browser();
        });
        click(&mut rt, "shape-tile-bpmn-gateway-exclusive");
        let inserted = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|st| st.pack == "bpmn" && st.id == "gateway-exclusive")
            })
            .expect("gateway inserted by click");
        assert_eq!(inserted.kind, "shape");
        assert_eq!(rt.state.selected, vec![inserted.id.clone()]);
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        // Toggle the favourite star without inserting another shape.
        let before = rt.state.store.document.elements.len();
        click(&mut rt, "shape-star-bpmn-gateway-exclusive");
        assert_eq!(rt.state.store.document.elements.len(), before);
        assert!(
            rt.state
                .shapes_registry
                .borrow()
                .as_ref()
                .unwrap()
                .is_favourite("bpmn/gateway-exclusive")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_fresh_panel_shows_real_shape_tiles_on_first_opening() {
        let (s, root) = isolated("fresh-view");
        let mut rt = rt_sized(s, 1400.0, 900.0);
        rt.update(|s, _| s.open_shapes_panel());
        rt.frame(0.02);
        assert!(has(&rt, "shapes-panel"));
        assert!(has(&rt, "shape-tile-cat-uml-actor"));
        assert!(!has(&rt, "shape-tile-cat-test-exclusive-gateway"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn dragging_a_tile_onto_the_canvas_inserts_it_at_the_drop_point() {
        let (s, root) = isolated("drag");
        let mut rt = rt_sized(s, 1400.0, 900.0);
        open_and_search(&mut rt, "gateway");
        let [tx, ty, tw, th] = rect_of(&rt, "shape-tile-bpmn-gateway-exclusive");
        let from = [tx + tw / 2.0, ty + th / 2.0];
        let to = [820.0, 520.0];
        rt.pointer_down(from[0], from[1]);
        rt.pointer_move((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
        rt.frame(0.02);
        rt.pointer_move(to[0], to[1]);
        rt.frame(0.02);
        rt.pointer_up(to[0], to[1]);
        rt.frame(0.02);
        let inserted = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|st| st.pack == "bpmn" && st.id == "gateway-exclusive")
            })
            .expect("gateway inserted by drag");
        let expected = rt.state.screen_to_world(to[0], to[1]);
        let centre = [inserted.x + inserted.w / 2.0, inserted.y + inserted.h / 2.0];
        assert!(
            (centre[0] - expected[0]).abs() < 2.0 && (centre[1] - expected[1]).abs() < 2.0,
            "drop centre {centre:?} should follow pointer world {expected:?}"
        );
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn icons_insert_in_picture_and_ink_looks_from_the_panel_toggle() {
        let (mut s, root) = isolated("icons");
        std::fs::create_dir_all(root.join("packs")).unwrap();
        let file = root.join("icons.crtalo-pack.json");
        std::fs::write(
            &file,
            serde_json::to_vec(&serde_json::json!({
                "format": "crtalo-pack/1",
                "id": "icons",
                "name": "Icon fixture",
                "version": "1.0.0",
                "license": { "name": "MIT", "attribution": "Test" },
                "description": "A tiny icon pack.",
                "categories": [{ "id": "cloud", "name": "Cloud" }],
                "shapes": [{
                    "id": "box",
                    "name": "Zeta box",
                    "category": "cloud",
                    "keywords": ["zetauniq", "box"],
                    "type": "icon",
                    "size": [64, 64],
                    "keep_aspect": true,
                    "svg": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" width=\"24\" height=\"24\"><rect x=\"2\" y=\"2\" width=\"20\" height=\"20\" fill=\"#1168bd\"/></svg>",
                    "label": { "at": "below" },
                    "ports": "box"
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        s.install_pack_file(file);
        assert!(s.error.is_none(), "{:?}", s.error);
        let mut rt = rt_sized(s, 1400.0, 1000.0);
        open_and_search(&mut rt, "zetauniq");
        assert!(has(&rt, "shapes-look-picture"));
        assert!(has(&rt, "shapes-look-ink"));
        click(&mut rt, "shape-tile-icons-box");
        let image = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|s| s.pack == "icons" && s.id == "box")
            })
            .expect("picture icon inserted");
        assert_eq!(image.kind, "image");
        assert!(image.image.is_some());
        let px = crate::assets::svg_pixels(64.0);
        let Some(asset) = rt.state.shapes_panel.icon_assets.get("icons/box").cloned() else {
            panic!("icon asset name missing");
        };
        match rt
            .state
            .shapes_panel
            .thumbs
            .as_ref()
            .unwrap()
            .picture_as(&asset, &[], px)
        {
            Picture::Ready(image) => assert!(image.size().is_some()),
            _ => panic!("icon thumbnail did not decode"),
        }
        click(&mut rt, "shapes-look-ink");
        assert_eq!(rt.state.settings.icon_look, crate::ai::IconLook::Ink);
        click(&mut rt, "shape-tile-icons-box");
        let ink = rt
            .state
            .store
            .document
            .elements
            .iter()
            .filter(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|s| s.pack == "icons" && s.id == "box")
            })
            .find(|e| e.kind == "shape")
            .expect("ink icon inserted as a shape");
        assert_eq!(ink.style.fill_style, crate::scene::FillStyle::Marker);
        assert!(ink.shape.is_some());
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pack_manager_lists_packs_and_toggles_them() {
        let (s, root) = isolated("manager");
        let mut rt = rt_sized(s, 1400.0, 1000.0);
        rt.update(|s, _| s.open_shapes_panel());
        rt.frame(0.02);
        click(&mut rt, "shapes-manager-toggle");
        assert!(has(&rt, "shapes-manager"));
        assert!(has(&rt, "shapes-install-pack"));
        assert!(has(&rt, "shapes-pack-docs"));
        assert!(has(&rt, "shape-pack-row-test"));
        assert!(has(&rt, "shape-pack-toggle-test"));
        assert!(has(&rt, "shape-pack-row-uml"));
        assert!(has(&rt, "shapes-manager-scroll"));
        assert!(
            rt.state
                .shapes_registry
                .borrow()
                .as_ref()
                .unwrap()
                .enabled("test")
        );
        click(&mut rt, "shape-pack-toggle-test");
        assert!(
            !rt.state
                .shapes_registry
                .borrow()
                .as_ref()
                .unwrap()
                .enabled("test")
        );
        click(&mut rt, "shapes-manager-toggle");
        assert!(has(&rt, "shapes-search"));
        assert!(!has(&rt, "shape-pack-test"), "disabled pack chip is hidden");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn change_shape_opens_in_replace_mode_and_the_context_menu_lists_it() {
        let (mut s, root) = isolated("replace-ui");
        s.open_shapes_panel();
        s.choose_shape_tile("flowchart", "process", None);
        let id = s.selected[0].clone();
        s.close_shapes_panel();
        let rect = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .clone();
        let world = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
        s.open_context_menu(world, [500.0, 350.0]);
        let mut rt = rt_sized(s, 1400.0, 900.0);
        assert!(has(&rt, "context-Change shape…"));
        click(&mut rt, "context-Change shape…");
        assert_eq!(rt.state.popover, Some(Popover::Shapes));
        assert!(rt.state.shapes_panel.replace_mode);
        rt.update(|s, _| {
            s.shapes_panel.query = rune::TextEdit::new("parallel gateway");
            s.refresh_shapes_browser();
        });
        rt.frame(0.02);
        assert!(has(&rt, "shape-tile-bpmn-gateway-parallel"));
        click(&mut rt, "shape-tile-bpmn-gateway-parallel");
        assert_eq!(rt.state.popover, None);
        assert_eq!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == id)
                .unwrap()
                .stencil
                .as_ref()
                .unwrap()
                .id,
            "gateway-parallel"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_shapes_panel_fits_a_small_window() {
        let (s, root) = isolated("small");
        let rt = rt_sized(s, 420.0, 350.0);
        // open shape panel for the small layout check
        let mut rt = rt;
        rt.update(|s, _| s.open_shapes_panel());
        rt.frame(0.02);
        let rect = rect_of(&rt, "shapes-panel");
        assert!(rect[0] >= 0.0 && rect[0] + rect[2] <= 420.0, "{rect:?}");
        assert!(rect[1] >= 0.0 && rect[1] + rect[3] <= 350.0, "{rect:?}");
        let _ = std::fs::remove_dir_all(root);
    }
}
