//! Floating bottom-right minimap for spatial orientation and rapid navigation on large boards.
//!
//! Rendered in two strictly separated layers so panning and zooming the main canvas never
//! triggers a `view()` commit or re-rasterizes the schematic:
//! 1. **Cached schematic** (`rune::memo` + `El::cache_key`): lightweight `Shape::rect` summary
//!    built from `DocCache` (`painted_bounds_of`, kind, primary colour), density-capped via a
//!    `2 pt` minimap grid for boards with more than 1,000 elements.
//! 2. **Live viewport indicator** (`El::live_shape`): sibling leaf driven by
//!    `InteractiveCamera::minimap_viewport`, updated in-place on every pan/zoom event.
use super::{Palette, panel};
use crate::app::AppState;
use crate::camera::MinimapTransform;
use crate::render::Theme;
use crate::scene::{Document, Element, FillStyle, Viewport};
use crate::spatial::DocCache;
use rune::tok::type_;
use rune::{Color, Cursor, El, Shape, canvas, col, el, text};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

pub(super) const MINIMAP_W: f32 = 204.0;
pub(super) const MINIMAP_H: f32 = 136.0;
const PAD: f32 = 4.0;
pub(crate) const MAP_W: f32 = MINIMAP_W - 2.0 * PAD;
pub(crate) const MAP_H: f32 = MINIMAP_H - 2.0 * PAD;
/// World margin added on each side of the content bounds so edge clusters stay clear of the frame.
const MARGIN_FRAC: f32 = 0.12;
/// Smallest drawn schematic mark, in minimap points, so distant clusters stay legible at low zoom.
const MIN_MARK: f32 = 1.5;
/// Above this many visible elements, small items are quantized onto a 2 pt grid so ops stay bounded.
const LARGE_DOC_THRESHOLD: usize = 1000;
/// Fine cell pitch used for deduplicating dense boards without inflating marks into blocky squares.
const GRID_CELL: f32 = 2.0;
/// Hard op budget for large-board schematics so even 10,000-item boards stay fast and crisp.
const MAX_SCHEMATIC_OPS: usize = 580;

/// Mounts the bottom-right minimap when visible and synchronizes the live camera's minimap context.
pub(super) fn view(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    viewport: &Viewport,
    p: &Palette,
    theme: &Theme,
) -> El {
    if !s.minimap_is_shown(h) {
        s.minimap_shown_last_view.set(false);
        s.camera
            .set_minimap_context(None, [w, h], p.accent, viewport);
        return root;
    }
    let doc = s.drawn_document();
    // The store cache key (identity + revision), only while the drawn document is the
    // committed store document and nothing mutates it in place -- the same guard the tiles
    // use. The bare revision alone collided across editors and across a same-revision swap.
    let doc_key = s.render_doc_key();
    let cache = DocCache::cached_for_key(doc, doc_key);
    let content_bounds = cached_content_bounds(doc, &cache, s.scenes_layer);
    let bounds = content_bounds.unwrap_or_else(|| [0.0, 0.0, w.max(1.0), h.max(1.0)]);

    let tf = MinimapTransform::from_bounds(bounds, [MAP_W, MAP_H], MARGIN_FRAC);
    s.camera
        .set_minimap_context(Some(tf), [w, h], p.accent, viewport);
    s.minimap_shown_last_view.set(true);

    let hash = schematic_hash(&cache, &s.selected, s.scenes_layer, p, theme.paper);
    let palette = *p;
    let schematic = rune::memo("minimap-schematic", hash, || {
        let shape = build_schematic(doc, &cache, tf, &s.selected, s.scenes_layer, &palette);
        el().absolute(0.0, 0.0)
            .size(MAP_W, MAP_H)
            .cache_key(hash)
            .child(canvas(shape).size(MAP_W, MAP_H))
    });

    let live_viewport = el()
        .key("minimap-viewport")
        .absolute(0.0, 0.0)
        .size(MAP_W, MAP_H)
        .live_shape(s.camera.minimap_viewport());

    let mut map_canvas = el()
        .key("minimap-canvas")
        .absolute(0.0, 0.0)
        .size(MAP_W, MAP_H)
        .radius(8.0)
        .fill(theme.paper)
        .clip_soft(0.0)
        .cursor(if s.minimap_dragging {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
        .on_drag(|s: &mut AppState, d, tx| s.minimap_drag_tx(d, tx))
        .on_wheel(|s: &mut AppState, e, tx| s.minimap_wheel_tx(e, tx))
        .child(schematic);
    if content_bounds.is_none() {
        map_canvas = map_canvas.child(
            col()
                .key("minimap-empty")
                .absolute(0.0, 0.0)
                .size(MAP_W, MAP_H)
                .center()
                .child(
                    text("Nothing drawn")
                        .font(p.font_label())
                        .color(theme.muted.alpha(0.75)),
                ),
        );
    }
    let map_canvas = map_canvas.child(live_viewport);

    let close = col()
        .key("minimap-close")
        .pin(None, Some(4.0), Some(4.0), None)
        .center()
        .size(18.0, 18.0)
        .radius(5.0)
        .fill(p.panel.alpha(0.75))
        .hover_fill(p.wash)
        .cursor(Cursor::Pointer)
        .role("button")
        .label("Hide minimap")
        .focusable(true)
        .help("Hide minimap (Alt+M)")
        .child(text("×").font(type_::LABEL).color(p.muted))
        .on_press(|s: &mut AppState| s.hide_minimap());

    let body = el()
        .key("minimap-body")
        .size(MAP_W, MAP_H)
        .child(map_canvas)
        .child(close);

    root.child(
        panel(p)
            .key("minimap")
            .pin(None, None, Some(20.0), Some(20.0))
            .size(MINIMAP_W, MINIMAP_H)
            .padding(PAD)
            // Absorb pointer drags and wheel ticks landing on the 4 pt frame so nothing passes
            // through to the canvas beneath the minimap.
            .on_drag(|_: &mut AppState, _, _| {})
            .on_wheel(|_: &mut AppState, _, _| true)
            .child(body),
    )
}

/// Union of painted world bounds for every visible element in `cache`.
pub(crate) fn content_bounds_from_cache(
    doc: &Document,
    cache: &DocCache,
    scenes_on: bool,
) -> Option<[f32; 4]> {
    let (mut l, mut t, mut r, mut b) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    let mut any = false;
    for (i, e) in doc.elements.iter().enumerate() {
        if e.hidden || (!scenes_on && e.kind == "scene") {
            continue;
        }
        let rect = cache.painted_bounds_of(i);
        if !rect.iter().all(|v| v.is_finite()) {
            continue;
        }
        l = l.min(rect[0]);
        t = t.min(rect[1]);
        r = r.max(rect[2]);
        b = b.max(rect[3]);
        any = true;
    }
    any.then_some([l, t, r, b])
}

/// Bounds cached by the identity of the DocCache they were read from, plus the scenes
/// visibility they were read under. The cache object is the actual geometry: a committed,
/// undone, hidden or replaced document arrives with a different DocCache (the doc_key that
/// produced it is the scene cache's business), and a gesture or AI preview document arrives
/// with its own. Holding the Rc in the entry keeps its address ours alone, so a later cache
/// can never recycle the address and hit a stale entry. The elements allocation and length
/// are in the key too, so the same cache paired with a different element list (a preview
/// built over another document) recomputes.
struct BoundsKey {
    cache: usize,
    elements: usize,
    len: usize,
    scenes_on: bool,
}

struct CachedBounds {
    key: BoundsKey,
    // Held so the cache object's address cannot be recycled by a later cache while this
    // entry lives; never read directly.
    #[allow(dead_code)]
    cache: std::rc::Rc<DocCache>,
    bounds: Option<[f32; 4]>,
}

thread_local! {
    static BOUNDS_CACHE: std::cell::RefCell<Vec<CachedBounds>> = const { std::cell::RefCell::new(Vec::new()) };
}

const BOUNDS_CACHE_SLOTS: usize = 4;

#[cfg(test)]
thread_local! {
    static BOUNDS_COMPUTATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The union of painted bounds for the visible elements, reused while the DocCache and the
/// scenes visibility are the ones it was computed from.
fn cached_content_bounds(
    doc: &Document,
    cache: &std::rc::Rc<DocCache>,
    scenes_on: bool,
) -> Option<[f32; 4]> {
    let key = BoundsKey {
        cache: std::rc::Rc::as_ptr(cache) as usize,
        elements: doc.elements.as_ptr() as usize,
        len: doc.elements.len(),
        scenes_on,
    };
    let hit = BOUNDS_CACHE.with_borrow_mut(|entries| {
        entries
            .iter()
            .position(|entry| {
                entry.key.cache == key.cache
                    && entry.key.elements == key.elements
                    && entry.key.len == key.len
                    && entry.key.scenes_on == key.scenes_on
            })
            .map(|at| {
                let entry = entries.remove(at);
                let bounds = entry.bounds;
                entries.insert(0, entry);
                bounds
            })
    });
    if let Some(bounds) = hit {
        // A hit whose bounds is None (nothing visible) still counts: the entry's presence,
        // not the value, stopped the rescan for an all-hidden board too.
        return bounds;
    }
    #[cfg(test)]
    BOUNDS_COMPUTATIONS.with(|n| n.set(n.get() + 1));
    let bounds = content_bounds_from_cache(doc, cache, scenes_on);
    BOUNDS_CACHE.with_borrow_mut(|entries| {
        if entries.len() >= BOUNDS_CACHE_SLOTS {
            entries.truncate(BOUNDS_CACHE_SLOTS - 1);
        }
        entries.insert(
            0,
            CachedBounds {
                key,
                cache: cache.clone(),
                bounds,
            },
        );
    });
    bounds
}

fn color_bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

fn schematic_hash(
    cache: &DocCache,
    selected: &[String],
    scenes_on: bool,
    p: &Palette,
    paper: Color,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cache.fingerprint().hash(&mut h);
    scenes_on.hash(&mut h);
    selected.len().hash(&mut h);
    for id in selected {
        id.hash(&mut h);
    }
    for c in [p.ink, p.muted, p.accent, p.border, p.wash, p.panel, paper] {
        color_bits(c).hash(&mut h);
    }
    p.dark.hash(&mut h);
    h.finish()
}

fn parse_color(spec: &str) -> Option<Color> {
    let s = spec.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("auto") || s.eq_ignore_ascii_case("none") {
        return None;
    }
    rune::color::hex(s)
}

fn is_landmark(kind: &str) -> bool {
    matches!(kind, "frame" | "scene" | "lane")
}

fn is_connector_kind(kind: &str) -> bool {
    matches!(kind, "line" | "arrow")
}

/// Primary minimap tint for an element without touching `ink::ink()` or text shaping.
fn element_color(e: &Element, selected: bool, p: &Palette) -> Color {
    if selected {
        return p.accent.alpha(0.92);
    }
    match e.kind.as_str() {
        "frame" | "scene" | "lane" => parse_color(&e.style.stroke).unwrap_or(p.muted).alpha(0.50),
        "sticky" => parse_color(&e.style.fill)
            .unwrap_or_else(|| rune::color::hex("#f6d860").unwrap_or(p.accent))
            .alpha(0.75),
        "image" => p.muted.alpha(0.45),
        "text" => parse_color(&e.style.stroke).unwrap_or(p.ink).alpha(0.38),
        "line" | "arrow" => parse_color(&e.style.stroke).unwrap_or(p.muted).alpha(0.50),
        _ => {
            if e.style.fill_style != FillStyle::None
                && let Some(fill) = parse_color(&e.style.fill)
                && fill.a > 0.05
            {
                return fill.alpha(0.72);
            }
            parse_color(&e.style.stroke).unwrap_or(p.ink).alpha(0.48)
        }
    }
}

fn push_outlined_box(
    mut shape: Shape,
    [x, y, w, h]: [f32; 4],
    fill: Option<Color>,
    stroke: Color,
    border: f32,
) -> Shape {
    let b = border.min(w * 0.5).min(h * 0.5);
    if let Some(fill) = fill {
        shape = shape.rect([x, y, w, h], fill);
    }
    shape = shape
        .rect([x, y, w, b], stroke)
        .rect([x, y + h - b, w, b], stroke)
        .rect([x, y + b, b, (h - 2.0 * b).max(0.0)], stroke)
        .rect([x + w - b, y + b, b, (h - 2.0 * b).max(0.0)], stroke);
    shape
}

fn mapped_rect(tf: MinimapTransform, bounds: [f32; 4]) -> [f32; 4] {
    let [x0, y0] = tf.world_to_map([bounds[0], bounds[1]]);
    let [x1, y1] = tf.world_to_map([bounds[2], bounds[3]]);
    let raw_w = (x1 - x0).abs();
    let raw_h = (y1 - y0).abs();
    let w = raw_w.max(MIN_MARK);
    let h = raw_h.max(MIN_MARK);
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    [cx - w * 0.5, cy - h * 0.5, w, h]
}

/// Build the schematic `Shape` from `DocCache` alone (no `ink::ink()`, no text shaping).
///
/// For boards with more than [`LARGE_DOC_THRESHOLD`] visible elements, frames/lanes render as
/// subtle outlines/bands, prominent cards/tables render as light rects, and dense/tiny marks are
/// quantized by centre onto a fine `2 pt` cell grid (stride-subsampled at fixed `2 pt` size if
/// needed so empty whitespace between clusters stays completely crisp and ops stay `<= ~580`).
pub(crate) fn build_schematic(
    doc: &Document,
    cache: &DocCache,
    tf: MinimapTransform,
    selected: &[String],
    scenes_on: bool,
    p: &Palette,
) -> Shape {
    let selected_set: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let visible_count = doc
        .elements
        .iter()
        .filter(|e| !e.hidden && (scenes_on || e.kind != "scene"))
        .count();

    let mut shape = Shape::new().view_box(tf.map_size[0], tf.map_size[1]);
    if visible_count == 0 {
        return shape;
    }

    if visible_count <= LARGE_DOC_THRESHOLD {
        for &i in cache.draw_order() {
            let e = &doc.elements[i];
            if e.hidden || (!scenes_on && e.kind == "scene") {
                continue;
            }
            let bounds = cache.painted_bounds_of(i);
            if !bounds.iter().all(|v| v.is_finite()) {
                continue;
            }
            let is_sel = selected_set.contains(e.id.as_str());
            let color = element_color(e, is_sel, p);
            let rect = mapped_rect(tf, bounds);
            if is_landmark(&e.kind) {
                let fill = if is_sel {
                    Some(p.accent.alpha(0.16))
                } else {
                    Some(color.alpha(0.06))
                };
                shape = push_outlined_box(shape, rect, fill, color, 0.9);
            } else if is_connector_kind(&e.kind)
                && e.bindings.is_none()
                && e.points.len() >= 2
                && rect[2].hypot(rect[3]) >= 10.0
            {
                let first = e.points[0];
                let last = e.points[e.points.len() - 1];
                let a = tf.world_to_map([e.x + first[0], e.y + first[1]]);
                let b = tf.world_to_map([e.x + last[0], e.y + last[1]]);
                shape = shape.stroke(vec![a, b], if is_sel { 1.5 } else { 1.0 }, color);
            } else {
                shape = shape.rect(rect, color);
            }
        }
        return shape;
    }

    // Large board path (> 1,000 visible elements):
    // 1) Frames/scenes render as crisp thin outlines (no opaque blocks over whitespace);
    //    swimlanes render as delicate tinted bands.
    // 2) Prominent non-freehand cards/tables/charts/images render as clean individual rects.
    // 3) All remaining dense/small elements quantize by centre point onto a fine 2 pt cell grid,
    //    always drawn at exact 2.0x2.0 pt (never inflated into 4x4 or 8x8 blocks) and evenly
    //    stride-subsampled only if occupied cells exceed the remaining op budget.
    let cols = (tf.map_size[0] / GRID_CELL).ceil().max(1.0) as usize;
    let rows = (tf.map_size[1] / GRID_CELL).ceil().max(1.0) as usize;
    let mut grid: Vec<Option<(Color, bool)>> = vec![None; cols * rows];

    let mut frame_count = 0usize;
    let mut lane_count = 0usize;
    let mut card_count = 0usize;

    for &i in cache.draw_order() {
        let e = &doc.elements[i];
        if e.hidden || (!scenes_on && e.kind == "scene") {
            continue;
        }
        let bounds = cache.painted_bounds_of(i);
        if !bounds.iter().all(|v| v.is_finite()) {
            continue;
        }
        let is_sel = selected_set.contains(e.id.as_str());
        let color = element_color(e, is_sel, p);
        let rect = mapped_rect(tf, bounds);

        if is_landmark(&e.kind) {
            if e.kind == "lane" {
                if lane_count < 32 {
                    let fill = if is_sel {
                        p.accent.alpha(0.22)
                    } else {
                        color.alpha(0.11)
                    };
                    shape = shape.rect(rect, fill);
                    lane_count += 1;
                }
            } else if frame_count < 24 {
                let stroke = if is_sel {
                    p.accent.alpha(0.90)
                } else {
                    color.alpha(0.40)
                };
                let fill = is_sel.then(|| p.accent.alpha(0.12));
                shape = push_outlined_box(shape, rect, fill, stroke, 0.75);
                frame_count += 1;
            }
            continue;
        }

        // Skip unselected connectors on huge boards so long arrows don't smudge across empty gaps.
        if is_connector_kind(&e.kind) && !is_sel {
            continue;
        }

        // Prominent structural elements (tables, charts, timelines, cards, images, large boxes)
        // draw cleanly at their true aspect ratio instead of filling grid blocks.
        if e.kind != "freehand"
            && !is_connector_kind(&e.kind)
            && rect[2] >= 4.5
            && rect[3] >= 3.5
            && card_count < 110
        {
            let tint = if is_sel {
                p.accent.alpha(0.92)
            } else {
                color.alpha(0.55)
            };
            shape = shape.rect(rect, tint);
            card_count += 1;
            continue;
        }

        // Quantize the element's centre onto a single fine 2 pt cell (preserving crisp whitespace).
        let cx = rect[0] + rect[2] * 0.5;
        let cy = rect[1] + rect[3] * 0.5;
        let gx = ((cx / GRID_CELL).floor() as isize).clamp(0, cols as isize - 1) as usize;
        let gy = ((cy / GRID_CELL).floor() as isize).clamp(0, rows as isize - 1) as usize;
        let cell_color = if is_sel {
            p.accent.alpha(0.92)
        } else {
            color.alpha(0.68)
        };
        let slot = &mut grid[gy * cols + gx];
        match slot {
            Some((_, true)) if !is_sel => {}
            _ => *slot = Some((cell_color, is_sel)),
        }
    }

    let mut selected_cells: Vec<(usize, usize, Color)> = Vec::new();
    let mut regular_cells: Vec<(usize, usize, Color)> = Vec::new();
    for gy in 0..rows {
        let row_off = gy * cols;
        for gx in 0..cols {
            if let Some((color, is_sel)) = grid[row_off + gx] {
                if is_sel {
                    selected_cells.push((gx, gy, color));
                } else {
                    regular_cells.push((gx, gy, color));
                }
            }
        }
    }

    let mut remaining = MAX_SCHEMATIC_OPS.saturating_sub(shape.ops.len());
    let emit_cells = |mut sh: Shape, cells: &[(usize, usize, Color)], cap: usize| -> Shape {
        if cap == 0 || cells.is_empty() {
            return sh;
        }
        if cells.len() <= cap {
            for &(gx, gy, color) in cells {
                sh = sh.rect(
                    [
                        gx as f32 * GRID_CELL,
                        gy as f32 * GRID_CELL,
                        GRID_CELL,
                        GRID_CELL,
                    ],
                    color,
                );
            }
        } else {
            let n = cells.len();
            for k in 0..cap {
                let idx = (k * n) / cap;
                let (gx, gy, color) = cells[idx];
                sh = sh.rect(
                    [
                        gx as f32 * GRID_CELL,
                        gy as f32 * GRID_CELL,
                        GRID_CELL,
                        GRID_CELL,
                    ],
                    color,
                );
            }
        }
        sh
    };

    let sel_cap = selected_cells.len().min(remaining);
    shape = emit_cells(shape, &selected_cells, sel_cap);
    remaining = remaining.saturating_sub(sel_cap);
    shape = emit_cells(shape, &regular_cells, remaining);
    shape
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::Chrome;

    fn light_palette() -> Palette {
        Palette::from_chrome(&Chrome::crtalo(false))
    }

    #[test]
    fn world_and_minimap_coordinates_roundtrip_accurately() {
        let tf =
            MinimapTransform::from_bounds([-400.0, -200.0, 1200.0, 800.0], [MAP_W, MAP_H], 0.12);
        // Content centre maps directly to the minimap centre.
        let center_map = tf.world_to_map([400.0, 300.0]);
        assert!((center_map[0] - MAP_W * 0.5).abs() < 1e-3);
        assert!((center_map[1] - MAP_H * 0.5).abs() < 1e-3);

        for world in [
            [-400.0, -200.0],
            [0.0, 0.0],
            [1200.0, 800.0],
            [321.5, -77.25],
        ] {
            let map = tf.world_to_map(world);
            let back = tf.map_to_world(map);
            assert!((back[0] - world[0]).abs() < 1e-3, "{world:?} -> {back:?}");
            assert!((back[1] - world[1]).abs() < 1e-3, "{world:?} -> {back:?}");
        }
        // All four corners of content bounds stay inside the minimap with margin.
        let [lx, ty] = tf.world_to_map([-400.0, -200.0]);
        let [rx, by] = tf.world_to_map([1200.0, 800.0]);
        assert!(lx > 0.0 && ty > 0.0 && rx < MAP_W && by < MAP_H);
    }

    #[test]
    fn viewport_indicator_clamps_cleanly_when_panned_off_board() {
        let tf = MinimapTransform::from_bounds([0.0, 0.0, 1000.0, 600.0], [MAP_W, MAP_H], 0.12);
        // Pan far to the right so the viewport looks at world x = 20000..21200.
        let vp = Viewport {
            pan_x: -20_000.0,
            pan_y: 0.0,
            zoom: 1.0,
        };
        let ([left, top, w, h], off_board) = tf.viewport_indicator(&vp, [1200.0, 800.0]);
        assert!(off_board);
        assert!(left >= 1.0 && top >= 1.0);
        assert!(left + w <= MAP_W - 0.99);
        assert!(top + h <= MAP_H - 0.99);
        // Clamped to the right edge so the user sees which direction they drifted.
        assert!((left + w - (MAP_W - 1.0)).abs() < 1e-2);
    }

    #[test]
    fn density_capping_bounds_schematic_ops_on_huge_boards() {
        for count in [2_000usize, 10_000usize] {
            let mut doc = Document::default();
            let cols = (count as f32).sqrt().ceil() as usize;
            for i in 0..count {
                let gx = (i % cols) as f32;
                let gy = (i / cols) as f32;
                let mut e = Element::new("rect", gx * 160.0, gy * 120.0);
                e.id = format!("r{i}");
                e.w = 100.0;
                e.h = 60.0;
                doc.elements.push(e);
            }
            let cache = DocCache::build(&doc);
            let bounds = content_bounds_from_cache(&doc, &cache, false).unwrap();
            let tf = MinimapTransform::from_bounds(bounds, [MAP_W, MAP_H], MARGIN_FRAC);
            let shape = build_schematic(
                &doc,
                &cache,
                tf,
                &["r0".to_owned(), "r500".to_owned()],
                false,
                &light_palette(),
            );
            assert!(
                !shape.ops.is_empty() && shape.ops.len() <= 600,
                "count={count}: expected 1..=600 ops, got {}",
                shape.ops.len()
            );
        }
    }

    #[test]
    fn large_multi_cluster_board_preserves_whitespace_corridors_without_inflating_cells() {
        let mut doc = Document::default();
        // Two separated clusters (left x=0..600 and right x=3000..3600) with 600 tiny strokes each
        // (> 1,000 total) and a wide empty gap at x=600..3000.
        for cluster in 0..2 {
            let base_x = cluster as f32 * 3000.0;
            for i in 0..600 {
                let mut e = Element::new(
                    "freehand",
                    base_x + (i % 30) as f32 * 20.0,
                    (i / 30) as f32 * 30.0,
                );
                e.id = format!("c{cluster}-{i}");
                e.w = 12.0;
                e.h = 12.0;
                doc.elements.push(e);
            }
        }
        let cache = DocCache::build(&doc);
        let bounds = content_bounds_from_cache(&doc, &cache, false).unwrap();
        let tf = MinimapTransform::from_bounds(bounds, [MAP_W, MAP_H], MARGIN_FRAC);
        let shape = build_schematic(&doc, &cache, tf, &[], false, &light_palette());
        assert!(!shape.ops.is_empty() && shape.ops.len() <= 600);
        // The middle corridor (world x = 1400..2200) must contain zero marks, and every mark must
        // stay at fine 2 pt resolution (never inflated to 4x4 or 8x8 blocks).
        let mid_l = tf.world_to_map([1400.0, 0.0])[0];
        let mid_r = tf.world_to_map([2200.0, 0.0])[0];
        for op in &shape.ops {
            if let rune::shape::Op::Rect { rect, .. } = op {
                assert!(
                    rect[2] <= GRID_CELL + 0.01 && rect[3] <= GRID_CELL + 0.01,
                    "grid mark inflated beyond {GRID_CELL} pt: {rect:?}"
                );
                assert!(
                    rect[0] + rect[2] < mid_l || rect[0] > mid_r,
                    "mark leaked into empty whitespace corridor [{mid_l}..{mid_r}]: {rect:?}"
                );
            }
        }
    }

    #[test]
    fn selected_elements_highlight_in_accent_colour_and_tiny_elements_stay_visible() {
        let mut doc = Document::default();
        // Two distant tiny boxes so at overview scale each would shrink well below 1.5 pt.
        let mut a = Element::new("rect", 0.0, 0.0);
        a.id = "a".into();
        a.w = 10.0;
        a.h = 10.0;
        let mut b = Element::new("rect", 20_000.0, 12_000.0);
        b.id = "b".into();
        b.w = 10.0;
        b.h = 10.0;
        doc.elements.push(a);
        doc.elements.push(b);

        let cache = DocCache::build(&doc);
        let bounds = content_bounds_from_cache(&doc, &cache, false).unwrap();
        let tf = MinimapTransform::from_bounds(bounds, [MAP_W, MAP_H], MARGIN_FRAC);
        let p = light_palette();
        let rect_a = mapped_rect(tf, cache.painted_bounds_of(0));
        assert!(rect_a[2] >= MIN_MARK && rect_a[3] >= MIN_MARK);

        let shape = build_schematic(&doc, &cache, tf, &["a".to_owned()], false, &p);
        assert_eq!(shape.ops.len(), 2);
        let sel_color = element_color(&doc.elements[0], true, &p);
        assert_eq!(sel_color, p.accent.alpha(0.92));
    }
}

#[cfg(test)]
mod bounds_cache_tests {
    use super::*;
    use std::rc::Rc;

    fn computations() -> usize {
        BOUNDS_COMPUTATIONS.with(|n| n.get())
    }

    fn box_at(id: &str, kind: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new(kind, x, y);
        e.id = id.to_owned();
        e.w = 100.0;
        e.h = 50.0;
        e
    }

    #[test]
    fn bounds_reuse_until_the_cache_or_scenes_visibility_changes() {
        let mut doc = Document::default();
        doc.elements.push(box_at("a", "rect", 0.0, 0.0));
        doc.elements.push(box_at("s", "scene", 1_000.0, 0.0));
        let cache = Rc::new(DocCache::build(&doc));

        let before = computations();
        let off = cached_content_bounds(&doc, &cache, false);
        let again = cached_content_bounds(&doc, &cache, false);
        assert_eq!(off, again);
        assert_eq!(
            computations(),
            before + 1,
            "an unchanged cache reuses the union"
        );

        // Showing scenes is a different union over the same geometry: it recomputes and widens.
        let on = cached_content_bounds(&doc, &cache, true);
        assert_eq!(
            computations(),
            before + 2,
            "scenes visibility is part of the key"
        );
        assert!(
            on.unwrap()[2] > off.unwrap()[2],
            "the scene at x=1000 joins the bounds"
        );

        // Hiding the only non-scene element arrives with a fresh DocCache (its fingerprint
        // includes visibility): the bounds follow, and the empty result is cached too.
        doc.elements[0].hidden = true;
        let hidden_cache = Rc::new(DocCache::build(&doc));
        assert_eq!(cached_content_bounds(&doc, &hidden_cache, false), None);
        assert_eq!(computations(), before + 3);
        assert_eq!(cached_content_bounds(&doc, &hidden_cache, false), None);
        assert_eq!(
            computations(),
            before + 3,
            "an all-hidden board does not rescan per frame"
        );
    }

    #[test]
    fn bounds_follow_a_moved_element_under_a_fresh_cache() {
        // A gesture or preview document carries its own cache: moving the element and
        // rebuilding it (what DocCache::cached does for a mutated preview) moves the bounds.
        let mut doc = Document::default();
        doc.elements.push(box_at("a", "rect", 0.0, 0.0));
        let cache = Rc::new(DocCache::build(&doc));
        let before = computations();
        let first = cached_content_bounds(&doc, &cache, false).unwrap();

        doc.elements[0].x = 5_000.0;
        let moved = Rc::new(DocCache::build(&doc));
        let second = cached_content_bounds(&doc, &moved, false).unwrap();
        assert_eq!(computations(), before + 2);
        assert!(
            second[0] > first[0] + 4_000.0,
            "bounds followed the move: {first:?} -> {second:?}"
        );
        assert!(
            (second[2] - second[0] - (first[2] - first[0])).abs() < 0.01,
            "same box, moved"
        );
    }
}
