//! The canvas layer: grid, document, gesture preview, selection and its handles.
use super::Palette;
use crate::app::{AppState, Handle, HandleSet};
use crate::geometry::{self, Index};
use crate::ink::{self, StrokeInput};
use crate::render::{self, RenderContext, Theme};
use crate::scene::{Anchor, Document, Element, Hand, Viewport};
use crate::spatial::DocCache;
use rune::{Color, El, LineCap, Shape, canvas, el, text};
use std::collections::HashSet;

pub(super) fn grid(s: &AppState, context: &RenderContext, p: &Palette) -> El {
    let [w, h] = context.size;
    if s.tiled_view() {
        // One cached dot cell, tiled across the window and moved by the camera's live offset:
        // a pan or a zoom gesture rebuilds nothing.
        return s.dot_grid.borrow_mut().view(
            w,
            h,
            s.camera.tile_zoom(),
            p.border,
            s.camera.grid_offset(),
        );
    }
    let v = context.viewport;
    let version = (
        w.to_bits(),
        h.to_bits(),
        v.pan_x.to_bits(),
        v.pan_y.to_bits(),
        v.zoom.to_bits(),
        p.dark,
        p.border.r.to_bits(),
        p.border.g.to_bits(),
        p.border.b.to_bits(),
        p.border.a.to_bits(),
    );
    rune::memo("canvas-grid", version, || {
        let mut grid = Shape::new();
        if v.zoom >= 0.35 {
            let spacing = (24.0 * v.zoom).max(10.0);
            let x_offset = v.pan_x.rem_euclid(spacing);
            let y_offset = v.pan_y.rem_euclid(spacing);
            let mut y = y_offset;
            while y < h {
                let mut x = x_offset;
                while x < w {
                    // A rect op, not a triangulated fill: a full window of dots stays cheap.
                    grid = grid.rect([x, y, 1.35, 1.35], p.border);
                    x += spacing;
                }
                y += spacing;
            }
        }
        canvas(grid).size(w, h).absolute(0.0, 0.0)
    })
}

/// Render one fitted, clipped slide card for a deck-stage (`Slide` or `Fade`) presentation.
/// Static slides are memoized so GPU-only transitions never re-tessellate the drawing.
#[allow(clippy::too_many_arguments)]
fn deck_stage_slide_card(
    s: &AppState,
    doc: &Document,
    context: &RenderContext,
    theme: &Theme,
    p: &Palette,
    slide_rect: [f32; 4],
    w: f32,
    h: f32,
    prefix: &str,
    memoize: bool,
) -> El {
    let vp = crate::app::present_fit(crate::camera::breathing(slide_rect), [w, h]);
    let x0 = (slide_rect[0] * vp.zoom + vp.pan_x).clamp(0.0, w);
    let y0 = (slide_rect[1] * vp.zoom + vp.pan_y).clamp(0.0, h);
    let x1 = (slide_rect[2] * vp.zoom + vp.pan_x).clamp(0.0, w);
    let y1 = (slide_rect[3] * vp.zoom + vp.pan_y).clamp(0.0, h);
    let sw = (x1 - x0).max(1.0);
    let sh = (y1 - y0).max(1.0);
    let local_vp = Viewport {
        pan_x: vp.pan_x - x0,
        pan_y: vp.pan_y - y0,
        zoom: vp.zoom,
    };
    let mut slide_ctx = RenderContext::new(&local_vp, [sw, sh], p.dark, &s.assets);
    slide_ctx.canvas = context.canvas;
    slide_ctx.mine = s.mine_hand.as_ref();
    slide_ctx.paper = context.paper;
    slide_ctx.flow = context.flow;
    slide_ctx.memo_prefix = Some(prefix);
    let memo_key = (
        s.store.revision,
        doc.version,
        slide_rect.map(f32::to_bits),
        [w.to_bits(), h.to_bits()],
        p.dark,
        theme.dark,
        doc.meta.paper.clone(),
    );
    let body = if memoize && context.flow.is_none() {
        rune::memo(format!("deck-stage-{prefix}"), memo_key, || {
            render::document(el().absolute(0.0, 0.0).size(sw, sh), doc, &slide_ctx)
        })
    } else {
        render::document(el().absolute(0.0, 0.0).size(sw, sh), doc, &slide_ctx)
    };
    el().key(format!("deck-stage-wrap-{prefix}"))
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(
            el().key(format!("deck-stage-card-{prefix}"))
                .absolute(x0, y0)
                .size(sw, sh)
                .clip_soft(0.0)
                .fill(theme.paper)
                .border(1.0, p.border.alpha(0.7))
                .child(body),
        )
}

/// Canvas-independent deck stage for `Slide` and `Fade` presentation transitions.
/// Renders the outgoing (when animating) and incoming slides as isolated clipped cards driven by
/// `s.stage_live` offsets and opacities.
fn deck_stage_document(
    s: &AppState,
    context: &RenderContext,
    theme: &Theme,
    p: &Palette,
    w: f32,
    h: f32,
) -> El {
    let matte_color = Color::BLACK.alpha(if p.dark { 0.55 } else { 0.42 });
    let mut stage = el()
        .key("document-layer")
        .size(w, h)
        .absolute(0.0, 0.0)
        .clip_soft(0.0)
        .fill(matte_color);
    let Some(presenting) = s.slideshow.as_ref() else {
        return stage;
    };
    let found = crate::app::slide_list(&s.store.document);
    let Some(target_slide) = found.get(presenting.slide.min(found.len().saturating_sub(1))) else {
        return stage;
    };

    let to_doc = s.drawn_document();
    let to_is_intro = s.presentation_frame.is_some();

    if let Some(st) = presenting.stage_transition.as_ref() {
        let from_doc = s
            .presentation_stage_from_doc
            .as_ref()
            .unwrap_or(&s.store.document);
        let from_memoize = s.presentation_stage_from_doc.is_none();
        let from_card = deck_stage_slide_card(
            s,
            from_doc,
            context,
            theme,
            p,
            st.from_rect,
            w,
            h,
            &format!("from-{}", st.from_slide),
            from_memoize,
        );
        let to_card = deck_stage_slide_card(
            s,
            to_doc,
            context,
            theme,
            p,
            target_slide.rect,
            w,
            h,
            &format!("to-{}", presenting.slide),
            !to_is_intro,
        );
        stage = stage
            .child(
                el().key("stage-from")
                    .absolute(0.0, 0.0)
                    .size(w, h)
                    .live_offset(&s.stage_live.from_offset)
                    .live_opacity(&s.stage_live.from_opacity)
                    .child(from_card),
            )
            .child(
                el().key("stage-to")
                    .absolute(0.0, 0.0)
                    .size(w, h)
                    .live_offset(&s.stage_live.to_offset)
                    .live_opacity(&s.stage_live.to_opacity)
                    .child(to_card),
            );
    } else {
        let card = deck_stage_slide_card(
            s,
            to_doc,
            context,
            theme,
            p,
            target_slide.rect,
            w,
            h,
            &format!("to-{}", presenting.slide),
            !to_is_intro,
        );
        stage = stage.child(
            el().key("stage-to")
                .absolute(0.0, 0.0)
                .size(w, h)
                .child(card),
        );
    }
    stage
}

pub(super) fn document(s: &AppState, context: &RenderContext, theme: &Theme, p: &Palette) -> El {
    let [w, h] = context.size;
    if s.presenting_deck_stage() {
        return deck_stage_document(s, context, theme, p, w, h);
    }
    // Keep changing document children separate from persistent toolbar siblings.
    // Without this boundary an inserted shape can be matched to a toolbar panel.
    let mut drawing = el().key("document-layer").size(w, h).absolute(0.0, 0.0);
    let doc = s.drawn_document();
    let tiled = s.tiled_view();
    let mut exclude = HashSet::new();
    if tiled {
        // A Move drag draws its own elements; the tiles keep the frozen background. The
        // document the drag started from never changes, so untouched tiles keep their keys.
        let active = s.active_move_indices();
        // A Move drag -- and, in the gesture track, a resize/rotate/connector/new-shape
        // drag (active_edit) -- tiles its frozen drag-start document under that snapshot's
        // unique key. Otherwise the committed document goes under its store cache key when
        // nothing is mutating it in place (render_doc_key), so a view commit -- a zoom
        // settle, a resize, a selection change -- reuses the spatial cache and the tile
        // snapshot instead of re-fingerprinting every point of a 10k-element drawing.
        // Previews draw a different document than the store's and get None (the fingerprint
        // path) from the helper.
        let edit = s.active_edit();
        let (base, doc_key) = match (&active, &edit) {
            (Some(mv), _) => (mv.before, Some(mv.before_key)),
            (None, Some(e)) => (e.before, Some(e.before_key)),
            _ => (doc, s.render_doc_key()),
        };
        exclude = if active.is_some() {
            s.active_move_excludes()
        } else if let Some(e) = &edit {
            e.exclude_ids.iter().cloned().collect()
        } else {
            s.live_effect_excludes()
        };
        if s.camera.is_pan_draft() {
            // Leave crisp tiles frozen during a draft pan and keep overview tiles aligned with
            // the live range so any deferred debug `view()` check sees the exact same overview tiles.
            s.overview_tiles.sync_overview_from(
                &s.tiles,
                s.camera.overview_zoom(),
                context.viewport,
                [w, h],
            );
        } else {
            s.tiles.sync_content_with_key(
                base,
                context,
                s.camera.tile_zoom(),
                s.display_scale.get(),
                &exclude,
                context.viewport,
                [w, h],
                doc_key,
            );
        }
        let camera =
            el().key("camera-viewport")
                .absolute(0.0, 0.0)
                .size(w, h)
                .clip_soft(0.0)
                .child(
                    el().key("camera-pan")
                        .absolute(0.0, 0.0)
                        .size(w, h)
                        .origin(0.0, 0.0)
                        .live_offset(s.camera.pan())
                        .child(
                            el().key("camera-overview")
                                .absolute(0.0, 0.0)
                                .size(w, h)
                                .origin(0.0, 0.0)
                                .live_scale(s.camera.overview_scale())
                                .live_opacity(s.camera.overview_opacity())
                                .virtual_items(std::rc::Rc::clone(&s.overview_tiles)
                                    as std::rc::Rc<dyn rune::VirtualItems>),
                        )
                        .child(
                            el().key("camera-world")
                                .absolute(0.0, 0.0)
                                .size(w, h)
                                .origin(0.0, 0.0)
                                .live_scale(s.camera.scale())
                                .live_opacity(s.camera.crisp_opacity())
                                .virtual_items(std::rc::Rc::clone(&s.tiles)
                                    as std::rc::Rc<dyn rune::VirtualItems>),
                        ),
                );
        drawing = drawing.child(camera);
        if let Some(mv) = active
            && !exclude.is_empty()
        {
            let mut active_world = el()
                .key("active-world")
                .absolute(0.0, 0.0)
                .size(w, h)
                .origin(0.0, 0.0)
                .live_offset(s.camera.pan())
                .live_scale(s.camera.scale());
            if mv.alt_duplicate {
                let layer = crate::render::tiles::active_layer(
                    doc,
                    context,
                    s.camera.tile_zoom(),
                    &exclude,
                    s.camera.drag_offset(),
                );
                active_world = active_world.child(layer);
            } else {
                // Moving elements translate rigidly under one cached live offset from
                // 'before'; any bound connectors or pins reshape independently from the
                // live document. The rigid elements themselves never change during the
                // drag, so their prepared layer is built once per drag and reused: a
                // bound drag that must commit every tick for its dependents no longer
                // re-resolves every moving element on each frame.
                let rigid = rune::memo(
                    "active-rigid-layer",
                    rigid_layer_version(s, mv.before, mv.before_key, context, mv.moving_indices),
                    || {
                        crate::render::tiles::active_rigid_layer(
                            mv.before,
                            context,
                            s.camera.tile_zoom(),
                            s.display_scale.get(),
                            mv.moving_indices,
                            s.camera.drag_offset(),
                        )
                    },
                );
                let mut layer = el().key("active-layer").absolute(0.0, 0.0).child(rigid);
                if !mv.dependent_indices.is_empty() {
                    let deps = crate::render::tiles::active_dependents_layer(
                        doc,
                        context,
                        s.camera.tile_zoom(),
                        mv.dependent_indices,
                    );
                    layer = layer.child(deps);
                }
                active_world = active_world.child(layer);
            }
            drawing = drawing.child(
                el().key("active-viewport")
                    .absolute(0.0, 0.0)
                    .size(w, h)
                    .clip_soft(0.0)
                    .child(active_world),
            );
        }
        if let Some(e) = &edit
            && !e.affected.is_empty()
        {
            // Resize, rotate, connector-endpoint and new-shape drags freeze the tiles
            // on 'before' exactly like a Move: only their affected elements — the ones
            // being edited plus the bound connectors and pins that reshape with them —
            // are redrawn from the live document, so untouched tiles keep their keys
            // for the whole drag and no frame rebuilds the background.
            let layer = crate::render::tiles::active_dependents_layer(
                doc,
                context,
                s.camera.tile_zoom(),
                e.affected,
            );
            let active_world = el()
                .key("active-edit-world")
                .absolute(0.0, 0.0)
                .size(w, h)
                .origin(0.0, 0.0)
                .live_offset(s.camera.pan())
                .live_scale(s.camera.scale())
                .child(
                    el().key("active-edit-layer")
                        .absolute(0.0, 0.0)
                        .child(layer),
                );
            drawing = drawing.child(
                el().key("active-viewport")
                    .absolute(0.0, 0.0)
                    .size(w, h)
                    .clip_soft(0.0)
                    .child(active_world),
            );
        }
    } else {
        drawing = render::document(drawing, doc, context);
    }
    // Overlays are laid out at the camera's committed pan; a live pan moves them by its delta.
    // A view that runs between live frames rebuilds them at the same pan, so the deferred tree
    // matches the one on screen.
    let overlay_viewport = if tiled {
        let [pan_x, pan_y] = s.camera.pan_origin();
        Viewport {
            pan_x,
            pan_y,
            zoom: context.viewport.zoom,
        }
    } else {
        context.viewport.clone()
    };
    let mut overlays = el().key("canvas-overlays").absolute(0.0, 0.0).size(w, h);
    if tiled {
        overlays = overlays.live_offset(s.camera.pan_delta());
    }
    // (A layout preview hides the selection too, exactly like an AI preview.)
    if s.preview.is_none() && !s.layout_preview_active() {
        // During a Move drag, whenever the moving elements exist in `before` and no selected
        // element is a connector, draw the selection from `before` under the same live delta as
        // the moving elements — even when bound connectors reshape alongside them.
        let active = if tiled { s.active_move_indices() } else { None };
        let mut layer = el().key("selection-layer").absolute(0.0, 0.0).size(w, h);
        let selected_from = match active {
            Some(mv) if !mv.alt_duplicate && !mv.selected_has_connector => {
                layer = layer.live_offset(s.camera.drag_screen_offset());
                mv.before
            }
            _ => doc,
        };
        layer = selection(layer, s, selected_from, p, &overlay_viewport);
        overlays = overlays.child(layer);
    }
    overlays = super::scenes::overlay(overlays, s, p, w, h, &overlay_viewport);
    if let Some(badges) = super::link_ui::badges(s, &overlay_viewport, w, h, p) {
        overlays = overlays.child(badges);
    }
    overlays = layout_root_overlay(overlays, s, doc, p, w, h, &overlay_viewport);
    overlays = changes(overlays, s, p, w, h, &overlay_viewport);
    overlays = gesture_preview(overlays, s, context, theme, p, w, h, &overlay_viewport);
    overlays = connector_preview(overlays, s, p, theme, w, h, &overlay_viewport);
    overlays = placement_preview(overlays, s, p, w, h, &overlay_viewport);
    overlays = port_dots(overlays, s, p, theme, w, h, &overlay_viewport);
    overlays = marquee(overlays, s, p, w, h, &overlay_viewport);
    overlays = region(overlays, s, p, w, h, &overlay_viewport);
    overlays = claim_frames(overlays, s, p, w, h, &overlay_viewport);
    overlays = super::merge::overlays(overlays, s, p, w, h, &overlay_viewport);
    overlays = lease_frames(overlays, s, p, w, h, &overlay_viewport);
    overlays = remote_presence(overlays, s, doc, p, w, h, &overlay_viewport);
    overlays = image_drag(overlays, s, p, w, h, &overlay_viewport);
    overlays = snap_guides(overlays, s, p, w, h, &overlay_viewport);
    overlays = live_effects_overlay(overlays, s, context, w, h, &overlay_viewport);
    overlays = flow_overlay(overlays, s, context, theme, w, h, &overlay_viewport);
    overlays = laser(overlays, s, p, w, h, &overlay_viewport);
    drawing.child(overlays)
}

/// Everything a rigid Move layer built from 'before' depends on, as one word for the
/// memo that builds it once per drag: the frozen document's unique snapshot key, the
/// raster zoom and display scale, the theme, the taught hand, the card scrolls and the
/// load state of every picture the moving elements draw. A change in any of them (a
/// picture finishing decoding mid-drag, say) rebuilds the layer instead of leaving it stale.
fn rigid_layer_version(
    s: &AppState,
    before: &Document,
    before_key: u64,
    context: &RenderContext,
    moving_indices: &[usize],
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    before_key.hash(&mut h);
    s.camera.tile_zoom().to_bits().hash(&mut h);
    s.display_scale.get().to_bits().hash(&mut h);
    crate::render::Theme::new(before, context).hash(&mut h);
    match context.mine {
        None => 0u8.hash(&mut h),
        Some(p) => {
            1u8.hash(&mut h);
            [
                p.wobble,
                p.tremor,
                p.overshoot,
                p.closure,
                p.speed,
                p.taper_in,
                p.taper_out,
                p.pressure,
                p.slant,
            ]
            .map(f32::to_bits)
            .hash(&mut h);
        }
    }
    match context.scroll {
        None => 0u8.hash(&mut h),
        Some(scroll) => {
            1u8.hash(&mut h);
            let mut scrolled: Vec<(&str, u32)> = scroll
                .iter()
                .map(|(id, value)| (id.as_str(), value.to_bits()))
                .collect();
            scrolled.sort_unstable();
            scrolled.hash(&mut h);
        }
    }
    let zoom = s.camera.tile_zoom();
    for &i in moving_indices {
        let Some(e) = before.elements.get(i) else {
            continue;
        };
        if e.kind == "image"
            && let Some(image) = &e.image
        {
            let px = crate::render::picture_pixels(e, zoom);
            match context.assets.picture_as(&image.asset, &image.colors, px) {
                crate::assets::Picture::Loading => 1u8.hash(&mut h),
                crate::assets::Picture::Ready(picture) => {
                    2u8.hash(&mut h);
                    picture.id().hash(&mut h);
                }
                crate::assets::Picture::Broken(why) => {
                    3u8.hash(&mut h);
                    why.hash(&mut h);
                }
            }
        }
    }
    h.finish()
}
/// A world point in the overlay's screen space. The overlays are laid out at the camera's
/// committed pan, so a view that runs between live frames rebuilds them where the last one did
/// and the live pan delta moves the whole container from there.
fn to_screen(viewport: &Viewport, x: f32, y: f32) -> [f32; 2] {
    [
        x * viewport.zoom + viewport.pan_x,
        y * viewport.zoom + viewport.pan_y,
    ]
}

/// What is being drawn right now: a hand-drawn stroke (through the same ink engine a finished
/// stroke replays with, so the preview is what stays) or the straight line of a connector
/// being dragged out.
#[allow(clippy::too_many_arguments)]
fn gesture_preview(
    mut root: El,
    s: &AppState,
    context: &RenderContext,
    theme: &Theme,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    let Some((colour, width)) = preview_look(s) else {
        return root;
    };
    let base = theme.color(&colour);
    // The opacity is the one the committed stroke keeps, with no cap.
    let color = base.alpha(base.a * s.defaults.opacity);
    if let Some((points, time_ms, pressure, tilt)) = s.gesture_pen() {
        if points.len() < 2 {
            return root;
        }
        let hand = match s.defaults.hand {
            Hand::Mine => s.mine_hand.unwrap_or_else(|| ink::profile(Hand::Mine)),
            other => ink::profile(other),
        };
        let brush = s.gesture_brush().unwrap_or(s.defaults.brush);
        let stroke = ink::ink(&StrokeInput {
            points,
            d: None,
            closed: false,
            brush,
            hand: &hand,
            size: width,
            pressure,
            tilt,
            time_ms,
            seed: "gesture-preview",
            natural: true,
            smooth: s.stroke_smoothing(),
        });
        let zoom = context.viewport.zoom;
        let pressure_opacity = if brush == crate::scene::Brush::Pencil {
            ink::brush::pencil_opacity_factor(pressure)
        } else {
            1.0
        };
        let hold_candidate = s.hold_shape_candidate();
        // The brush's own see-through (the pencil's grain, the highlighter's paper-aware wash) is
        // applied to the whole preview at once, as the committed stroke's layer is, so the
        // overlapping segments do not darken at their joints and nothing changes on release.
        let mut opacity =
            (color.a * ink::look(brush).opacity_on(theme.dark) * pressure_opacity).clamp(0.0, 1.0);
        if hold_candidate.is_some() {
            opacity *= 0.35;
        }
        let solid = color.alpha(1.0);
        let mut shape = Shape::new();
        for pair in stroke.samples.windows(2) {
            if pair[0].width <= 0.0 || pair[1].width <= 0.0 {
                continue;
            }
            let a = to_screen(viewport, pair[0].x, pair[0].y);
            let b = to_screen(viewport, pair[1].x, pair[1].y);
            let width = ((pair[0].width + pair[1].width) / 2.0 * zoom).max(0.7);
            shape = shape.line(a, b, width, LineCap::Round, solid);
        }
        root = root.child(
            canvas(shape)
                .key("gesture-preview")
                .size(w, h)
                .absolute(0.0, 0.0)
                .layer_opacity(opacity),
        );
        if let Some(candidate) = hold_candidate {
            let ghost_color = p.accent.alpha(0.9);
            let ghost_width = (s.defaults.shape.width * zoom).max(1.5);
            let mut ghost = Shape::new();
            match candidate.kind {
                "line" => {
                    if let Some([a, b]) = candidate.line {
                        ghost = ghost.line(
                            to_screen(viewport, a[0], a[1]),
                            to_screen(viewport, b[0], b[1]),
                            (s.defaults.connector.width * zoom).max(1.5),
                            LineCap::Round,
                            ghost_color,
                        );
                    }
                }
                "ellipse" => {
                    let [x0, y0, x1, y1] = candidate.bounds;
                    let cx = (x0 + x1) * 0.5;
                    let cy = (y0 + y1) * 0.5;
                    let rx = ((x1 - x0) * 0.5).max(6.0);
                    let ry = ((y1 - y0) * 0.5).max(6.0);
                    let ring: Vec<[f32; 2]> = (0..=32)
                        .map(|i| {
                            let a = i as f32 / 32.0 * std::f32::consts::TAU;
                            to_screen(viewport, cx + rx * a.cos(), cy + ry * a.sin())
                        })
                        .collect();
                    ghost = ghost.stroke(ring, ghost_width, ghost_color);
                }
                "diamond" => {
                    let [x0, y0, x1, y1] = candidate.bounds;
                    let x1 = x1.max(x0 + 12.0);
                    let y1 = y1.max(y0 + 12.0);
                    let cx = (x0 + x1) * 0.5;
                    let cy = (y0 + y1) * 0.5;
                    let ring = vec![
                        to_screen(viewport, cx, y0),
                        to_screen(viewport, x1, cy),
                        to_screen(viewport, cx, y1),
                        to_screen(viewport, x0, cy),
                        to_screen(viewport, cx, y0),
                    ];
                    ghost = ghost.stroke(ring, ghost_width, ghost_color);
                }
                "triangle" => {
                    if let Some(verts) = candidate.polygon.as_ref().filter(|v| v.len() == 3) {
                        let ring = vec![
                            to_screen(viewport, verts[0][0], verts[0][1]),
                            to_screen(viewport, verts[1][0], verts[1][1]),
                            to_screen(viewport, verts[2][0], verts[2][1]),
                            to_screen(viewport, verts[0][0], verts[0][1]),
                        ];
                        ghost = ghost.stroke(ring, ghost_width, ghost_color);
                    }
                }
                "freeform" => {
                    if let Some(verts) = candidate.polygon.as_ref().filter(|v| v.len() >= 2) {
                        let mut ring: Vec<[f32; 2]> = verts
                            .iter()
                            .map(|p| to_screen(viewport, p[0], p[1]))
                            .collect();
                        if candidate.closed && ring.len() >= 3 {
                            ring.push(ring[0]);
                        }
                        ghost = ghost.stroke(ring, ghost_width, ghost_color);
                    }
                }
                _ => {
                    let [x0, y0, x1, y1] = candidate.bounds;
                    let x1 = x1.max(x0 + 12.0);
                    let y1 = y1.max(y0 + 12.0);
                    let ring = vec![
                        to_screen(viewport, x0, y0),
                        to_screen(viewport, x1, y0),
                        to_screen(viewport, x1, y1),
                        to_screen(viewport, x0, y1),
                        to_screen(viewport, x0, y0),
                    ];
                    ghost = ghost.stroke(ring, ghost_width, ghost_color);
                }
            }
            root = root.child(
                canvas(ghost)
                    .key("hold-shape-preview")
                    .size(w, h)
                    .absolute(0.0, 0.0),
            );
        }
        return root;
    }
    if let Some(points) = s.gesture_points() {
        let points: Vec<[f32; 2]> = points
            .iter()
            .map(|p| to_screen(viewport, p[0], p[1]))
            .collect();
        // A connector preview matches the committed line's width, colour and opacity.
        let width = (width * context.viewport.zoom).max(0.7);
        root = root.child(
            canvas(Shape::new().stroke(points, width, color))
                .key("gesture-preview")
                .size(w, h)
                .absolute(0.0, 0.0),
        );
    }
    root
}

/// The colour and width of the stroke or connector in progress, as the commit will keep them. Both
/// the preview and the tests read this, so they cannot drift apart from the commit.
pub(crate) fn preview_look(s: &AppState) -> Option<(String, f32)> {
    if s.gesture_pen().is_some() {
        return Some(s.defaults.freehand_look(s.gesture_highlighter()));
    }
    if s.gesture_points().is_some() || s.connector_pending() {
        return Some(s.defaults.connector_look());
    }
    None
}

/// The connector a drag or a waiting click is placing: a waiting click's line to the pointer, and
/// an outline on each shape it would bind to, so the binding shows before the click or release.
fn connector_preview(
    mut root: El,
    s: &AppState,
    p: &Palette,
    theme: &Theme,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    let Some(draft) = s.connector_draft() else {
        return root;
    };
    let index = Index::new(&s.store.document);
    let mut shape = Shape::new();
    if draft.pending {
        // The waiting line is the connector the second click will commit, in its colour and width.
        let (colour, width) = s.defaults.connector_look();
        let base = theme.color(&colour);
        let a = to_screen(viewport, draft.start[0], draft.start[1]);
        let b = to_screen(viewport, draft.end[0], draft.end[1]);
        shape = shape.line(
            a,
            b,
            (width * viewport.zoom).max(0.7),
            LineCap::Round,
            base.alpha(base.a * s.defaults.opacity),
        );
    }
    let mut outlined = false;
    for id in [&draft.start_id, &draft.end_id].into_iter().flatten() {
        if let Some(element) = s.store.document.elements.iter().find(|e| &e.id == id) {
            let rect = geometry::bounds(&index, element);
            shape = outline(shape, viewport, rect, p.accent, false);
            outlined = true;
        }
    }
    if !draft.pending && !outlined {
        return root;
    }
    root = root.child(
        canvas(shape)
            .key("connector-preview")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    root
}

/// Live ghost preview box at the pointer while a stencil is armed, a panel shape is being dragged
/// onto the canvas, or a primitive shape tool is armed.
fn placement_preview(
    mut root: El,
    s: &AppState,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    let preview: Option<([f32; 2], [f32; 2], &str)> = if let Some((_, id, at)) =
        s.shape_drop_preview()
    {
        Some((at, [140.0, 80.0], id))
    } else if let Some(armed) = s.armed_stencil.as_ref() {
        s.cursor.map(|_| (s.cursor_world(), armed.size, armed.name.as_str()))
    } else if let Some(kind) = s.tool.shape_kind() {
        let size = match kind {
            "ellipse" => [140.0, 100.0],
            "diamond" => [140.0, 100.0],
            "triangle" => [140.0, 120.0],
            "sticky" => [180.0, 180.0],
            "frame" => [320.0, 220.0],
            _ => [160.0, 80.0],
        };
        s.cursor.map(|_| (s.cursor_world(), size, kind))
    } else {
        None
    };
    let Some((centre, size, _label)) = preview else {
        return root;
    };
    let tl = [centre[0] - size[0] * 0.5, centre[1] - size[1] * 0.5];
    let br = [centre[0] + size[0] * 0.5, centre[1] + size[1] * 0.5];
    let [sx, sy] = to_screen(viewport, tl[0], tl[1]);
    let [ex, ey] = to_screen(viewport, br[0], br[1]);
    let rw = (ex - sx).max(8.0);
    let rh = (ey - sy).max(8.0);
    let mut shape = Shape::new();
    shape = shape.rounded_rect([sx, sy, rw, rh], 4.0, p.accent.alpha(0.08));
    shape = outline(shape, viewport, [tl[0], tl[1], br[0], br[1]], p.accent.alpha(0.75), true);
    root = root.child(
        canvas(shape)
            .key("placement-preview")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    root
}

/// Named port dots: strong rings around elements near the pointer while a connector end is being
/// placed or dragged (Alt turns port snapping off and hides them), and faint rings on a selected
/// element hovered with ports so people can discover them.
fn port_dots(
    mut root: El,
    s: &AppState,
    p: &Palette,
    theme: &Theme,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    let doc = &s.store.document;
    let zoom = viewport.zoom;
    let draft = s.connector_draft();
    let pointer = if let Some(draft) = &draft {
        if draft.alt {
            return root;
        }
        Some(draft.pointer)
    } else if let Some((pointer, alt)) = s.connector_end_drag() {
        if alt {
            return root;
        }
        Some(pointer)
    } else {
        None
    };
    let mut dots: Vec<([f32; 2], f32, bool)> = Vec::new();
    if let Some(pointer) = pointer {
        for e in crate::ports::elements_near_effective(doc, pointer, 40.0 / zoom) {
            let explicit = crate::ports::ports_of(doc, e);
            let ports = if !explicit.is_empty() {
                explicit
            } else {
                crate::ports::default_ports(e)
            };
            for (name, at) in ports {
                if let Some(world) = geometry::anchor_point(e, Some(Anchor::At(at)), None) {
                    let snapped = draft.as_ref().is_some_and(|draft| {
                        (draft.end_port.as_deref() == Some(name.as_str())
                            && draft.end_id.as_deref() == Some(e.id.as_str()))
                            || (draft.start_port.as_deref() == Some(name.as_str())
                                && draft.start_id.as_deref() == Some(e.id.as_str()))
                    }) || (world[0] - pointer[0]).hypot(world[1] - pointer[1]) <= 12.0 / zoom;
                    dots.push((world, 1.0, snapped));
                }
            }
        }
    } else if s.cursor.is_some() {
        let cursor = s.cursor_world();
        let selected: HashSet<&str> = s.selected.iter().map(String::as_str).collect();
        for e in crate::ports::elements_near_effective(doc, cursor, 6.0 / zoom) {
            if !selected.contains(e.id.as_str()) {
                continue;
            }
            for (_, at) in crate::ports::effective_ports(doc, e) {
                if let Some(world) = geometry::anchor_point(e, Some(Anchor::At(at)), None) {
                    dots.push((world, 0.45, false));
                }
            }
        }
    }
    if dots.is_empty() {
        return root;
    }
    let mut shape = Shape::new();
    for (world, alpha, snapped) in dots {
        let [x, y] = to_screen(viewport, world[0], world[1]);
        let accent = p.accent.alpha(alpha);
        let paper = theme.paper.alpha(alpha);
        shape = shape.rounded_rect([x - 2.5, y - 2.5, 5.0, 5.0], 2.5, accent);
        shape = shape.rounded_rect([x - 1.3, y - 1.3, 2.6, 2.6], 1.3, paper);
        if snapped {
            shape = shape.rounded_rect([x - 1.2, y - 1.2, 2.4, 2.4], 1.2, accent);
        }
    }
    root = root.child(canvas(shape).key("port-dots").size(w, h).absolute(0.0, 0.0));
    root
}

/// The rectangle an image tool is drawing: a crop, redaction, blur, pixelate, spotlight or
/// callout box. Also outlines the selected picture's obscured regions while Blur or Pixelate is
/// on, so people can see what is hidden; exports never draw these outlines.
fn image_drag(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32, viewport: &Viewport) -> El {
    use crate::app::annotate::Mode;
    let mode = s.image_mode();
    if matches!(mode, Mode::Blur | Mode::Pixelate)
        && let Some(picture) = s.selected_picture()
        && let Some(data) = picture.image.as_ref()
        && !data.obscure.is_empty()
    {
        let [cx, cy, cw, ch] = data.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (cw, ch) = (cw.max(0.001), ch.max(0.001));
        let [pl, pt] = to_screen(viewport, picture.x, picture.y);
        let [pr, pb] = to_screen(viewport, picture.x + picture.w, picture.y + picture.h);
        let mut shape = Shape::new();
        for region in &data.obscure {
            let [rx, ry, rw, rh] = region.rect;
            let [x0, y0] = to_screen(
                viewport,
                picture.x + (rx - cx) / cw * picture.w,
                picture.y + (ry - cy) / ch * picture.h,
            );
            let [x1, y1] = to_screen(
                viewport,
                picture.x + (rx + rw - cx) / cw * picture.w,
                picture.y + (ry + rh - cy) / ch * picture.h,
            );
            let (x0, y0) = (x0.clamp(pl, pr), y0.clamp(pt, pb));
            let (x1, y1) = (x1.clamp(pl, pr), y1.clamp(pt, pb));
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];
            for pair in corners.windows(2) {
                let (from, to) = (pair[0], pair[1]);
                let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
                let length = dx.hypot(dy).max(1.0);
                let (ux, uy) = (dx / length, dy / length);
                let mut at = 0.0;
                while at < length {
                    let end = (at + 4.0).min(length);
                    shape = shape.line(
                        [from[0] + ux * at, from[1] + uy * at],
                        [from[0] + ux * end, from[1] + uy * end],
                        1.0,
                        LineCap::Butt,
                        p.accent,
                    );
                    at += 7.0;
                }
            }
        }
        root = root.child(
            canvas(shape)
                .key("image-obscure-outlines")
                .size(w, h)
                .absolute(0.0, 0.0),
        );
    }
    let Some([left, top, right, bottom]) = s.image_drag_rect().or(s.crop_draft()) else {
        return root;
    };
    let [x, y] = to_screen(viewport, left, top);
    let [x2, y2] = to_screen(viewport, right, bottom);
    let (width, height) = ((x2 - x).max(0.0), (y2 - y).max(0.0));
    let mut outline = el()
        .key("image-drag")
        .absolute(x, y)
        .size(width, height)
        .border(1.0, p.accent);
    if mode == Mode::Redact {
        outline = outline.fill(p.ink.alpha(0.55));
    } else if matches!(mode, Mode::Blur | Mode::Pixelate) {
        // A light diagonal hatch distinguishes blur and pixelate drags from redaction.
        let mut hatch = Shape::new();
        let step = 8.0;
        let mut c = step;
        while c < width + height {
            let x0 = (c - height).max(0.0);
            let y0 = c - x0;
            let x1 = c.min(width);
            let y1 = c - x1;
            if x1 > x0 {
                hatch = hatch.line([x0, y0], [x1, y1], 1.0, LineCap::Butt, p.ink.alpha(0.35));
            }
            c += step;
        }
        outline = outline.child(
            canvas(hatch)
                .key("image-drag-hatch")
                .absolute(0.0, 0.0)
                .size(width, height),
        );
    }
    root = root.child(outline);
    root
}

fn marquee(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32, viewport: &Viewport) -> El {
    let Some([left, top, right, bottom]) = s.marquee_world() else {
        return root;
    };
    let [x, y] = to_screen(viewport, left, top);
    let [x2, y2] = to_screen(viewport, right, bottom);
    root = root.child(
        canvas(Shape::new().fill(
            vec![[x, y], [x2, y], [x2, y2], [x, y2]],
            p.accent.alpha(0.08),
        ))
        .key("marquee")
        .size(w, h)
        .absolute(0.0, 0.0),
    );
    root.child(
        el().key("marquee-outline")
            .absolute(x, y)
            .size((x2 - x).max(0.0), (y2 - y).max(0.0))
            .border(1.0, p.accent),
    )
}

pub(super) fn dashed_claim_box(
    root: El,
    key_prefix: &str,
    rect: Option<[f32; 4]>,
    colour: Color,
    caption: String,
    size: [f32; 2],
    viewport: &Viewport,
) -> El {
    dashed_box(
        root,
        key_prefix,
        rect,
        colour,
        (caption, TagPlace::Inside),
        size,
        viewport,
    )
}

/// Where a dashed box's caption sits: inside its top-left corner (claims), or outside it, above
/// the corner, so the caption never covers the content it frames (merge's "deleted by them").
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TagPlace {
    Inside,
    AboveCorner,
}

/// The height of a caption tag, and the gap between it and the frame it labels.
const TAG_H: f32 = 22.0;
const TAG_GAP: f32 = 4.0;

/// `dashed_claim_box` with its caption and where the caption goes. An outside caption goes below the
/// frame when there is no room above it on the canvas.
pub(super) fn dashed_box(
    mut root: El,
    key_prefix: &str,
    rect: Option<[f32; 4]>,
    colour: Color,
    (caption, place): (String, TagPlace),
    [w, h]: [f32; 2],
    viewport: &Viewport,
) -> El {
    let (x0, y0, x1, y1) = match rect {
        Some([left, top, right, bottom]) => {
            let [x0, y0] = to_screen(viewport, left, top);
            let [x1, y1] = to_screen(viewport, right, bottom);
            (x0, y0, x1, y1)
        }
        None => (0.0, 0.0, w, h),
    };
    let (raw_x0, raw_y0, raw_y1) = (x0, y0, y1);
    let (x0, y0, x1, y1) = (x0.max(0.0), y0.max(0.0), x1.min(w), y1.min(h));
    if x1 <= x0 || y1 <= y0 {
        return root;
    }
    let mut shape = Shape::new();
    for (a, b) in [
        ([x0, y0], [x1, y0]),
        ([x1, y0], [x1, y1]),
        ([x1, y1], [x0, y1]),
        ([x0, y1], [x0, y0]),
    ] {
        shape = dash_line(shape, a, b, colour);
    }
    root = root.child(
        canvas(shape)
            .key(format!("{key_prefix}-frame"))
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    let (tag_x, tag_y) = tag_origin(place, [raw_x0, raw_y0, raw_y1], [x0, y0], h);
    root.child(
        el().key(format!("{key_prefix}-label"))
            .absolute(tag_x, tag_y)
            .px(7.0)
            .py(3.0)
            .radius(6.0)
            .fill(colour)
            .child(
                rune::text(caption)
                    .font(rune::tok::type_::LABEL)
                    .color(Color::WHITE),
            ),
    )
}

/// Where a caption's top-left corner goes. `raw` is the frame's unclamped [left, top, bottom] on
/// screen and `corner` its visible top-left. An outside tag sits above the frame, or below it when the
/// canvas has no room above.
fn tag_origin(place: TagPlace, raw: [f32; 3], corner: [f32; 2], canvas_h: f32) -> (f32, f32) {
    let [raw_x0, raw_y0, raw_y1] = raw;
    match place {
        TagPlace::Inside => (corner[0] + 6.0, corner[1] + 6.0),
        TagPlace::AboveCorner if raw_y0 - TAG_H - TAG_GAP >= 0.0 => {
            (raw_x0.max(0.0), raw_y0 - TAG_H - TAG_GAP)
        }
        TagPlace::AboveCorner => (raw_x0.max(0.0), raw_y1.min(canvas_h) + TAG_GAP),
    }
}

#[cfg(test)]
mod tag_tests {
    use super::*;

    #[test]
    fn an_outside_tag_sits_above_the_corner_and_never_inside_the_frame() {
        // A frame well inside the canvas: the tag is above its top-left corner, clear of the frame.
        let (x, y) = tag_origin(
            TagPlace::AboveCorner,
            [120.0, 200.0, 300.0],
            [120.0, 200.0],
            800.0,
        );
        assert_eq!((x, y), (120.0, 200.0 - TAG_H - TAG_GAP));
        assert!(y + TAG_H <= 200.0, "the tag ends above the frame");
        // A frame at the top edge has no room above: the tag goes under the frame instead.
        let (_, y) = tag_origin(
            TagPlace::AboveCorner,
            [120.0, 2.0, 300.0],
            [120.0, 2.0],
            800.0,
        );
        assert_eq!(y, 300.0 + TAG_GAP);
        // The AI claim tag stays inside its frame's corner, as before.
        assert_eq!(
            tag_origin(TagPlace::Inside, [0.0, 0.0, 0.0], [10.0, 20.0], 800.0),
            (16.0, 26.0)
        );
    }
}

/// Each working AI job's claim (local and remote Live Share): a dashed frame in the job's colour,
/// with its caption at the top-left corner. A whole-drawing job frames the visible canvas edge.
fn claim_frames(
    mut root: El,
    s: &AppState,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    for job in s
        .jobs
        .iter()
        .filter(|j| j.working() && j.holder != crate::app::JobHolder::Merge)
    {
        let colour = rune::color::hex(job.hex()).unwrap_or(p.accent);
        root = dashed_claim_box(
            root,
            &format!("claim-{}", job.claim),
            job.area.rect(),
            colour,
            job.caption(),
            [w, h],
            viewport,
        );
    }
    let now_ms = crate::collab::unix_now_ms();
    for remote in s.collab.remote_working_jobs() {
        let hex = crate::app::jobs::PALETTE[remote.color_index % crate::app::jobs::PALETTE_SIZE];
        let colour = rune::color::hex(hex).unwrap_or(p.accent);
        let caption = remote_caption(remote, now_ms);
        root = dashed_claim_box(
            root,
            &format!("remote-claim-{}", remote.job_id),
            remote.area.rect(),
            colour,
            caption,
            [w, h],
            viewport,
        );
    }
    root
}

/// The caption of a peer's claim: an AI job names its peer and mode; a merge review shows its own label
/// ("Merging Ana's copy"), since the merge is what holds the area.
fn remote_caption(remote: &crate::collab::RoomAiJob, now_ms: u64) -> String {
    let secs = now_ms.saturating_sub(remote.started_unix_ms) / 1000;
    match (remote.merge, remote.status) {
        (true, crate::collab::RemoteJobStatus::Queued) => format!("Queued · {}", remote.label),
        (true, _) => remote.label.clone(),
        (false, crate::collab::RemoteJobStatus::Queued) => {
            format!("Queued · {} · AI {}", remote.peer_name, remote.mode.name())
        }
        (false, _) => format!(
            "⟳ {} · AI {} · {}:{:02}",
            remote.peer_name,
            remote.mode.name(),
            secs / 60,
            secs % 60
        ),
    }
}

/// Calm human presence for Live Share peers: subtle coloured selection outlines, a tiny typing
/// badge during inline text edits, and coloured cursors with name pills.
///
/// In the tiled editor the presence rides the camera: a world container at the overlays
/// container's pan origin, scaled by the camera live scale, carries selection frames laid
/// out in tile points, so a pan, a zoom and a rigid Move drag move them with no view
/// commit. Cursor anchors and typing badges counter-scale by the camera inverse scale, so
/// they follow the same camera while keeping a constant screen size. A cursor-only poll
/// publishes into the bound anchor Live value (see app/collab/presence.rs). The non-tiled
/// path (previews and headless pictures) keeps the plain screen-space drawing.
fn remote_presence(
    mut root: El,
    s: &AppState,
    doc: &Document,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    let peers = s.collab.remote_peers();
    if peers.is_empty() {
        return root;
    }
    let tiled = s.tiled_view();
    // Resolve each peer's selection to world bounds through the shared document cache:
    // one id lookup per selected element, never a scan per peer. During a rigid Move
    // drag, the moving elements resolve against the drag-start document and ride the
    // drag offset; dependent connectors and pins resolve live, like the selection.
    let active = if tiled { s.active_move_indices() } else { None };
    let mut moving_ids: HashSet<String> = HashSet::new();
    let mut dependent_ids: HashSet<String> = HashSet::new();
    let before_cache = match &active {
        Some(mv) if !mv.alt_duplicate => {
            moving_ids = mv
                .moving_indices
                .iter()
                .filter_map(|&i| mv.before.elements.get(i))
                .map(|e| e.id.clone())
                .collect();
            dependent_ids = mv
                .dependent_indices
                .iter()
                .filter_map(|&i| mv.before.elements.get(i))
                .map(|e| e.id.clone())
                .collect();
            Some(DocCache::cached(mv.before))
        }
        _ => None,
    };
    let cache = if peers.iter().any(|peer| !peer.selected.is_empty()) {
        Some(DocCache::cached(doc))
    } else {
        None
    };
    // Per peer, in document order: (element id, world bounds, rides the rigid drag).
    let resolved: Vec<Vec<(String, [f32; 4], bool)>> = peers
        .iter()
        .map(|peer| {
            let mut seen: HashSet<&str> = HashSet::new();
            let mut items: Vec<(usize, String, [f32; 4], bool)> = Vec::new();
            for id in &peer.selected {
                if !seen.insert(id.as_str()) {
                    continue;
                }
                let from_before = if moving_ids.contains(id) && !dependent_ids.contains(id) {
                    before_cache
                        .as_ref()
                        .and_then(|c| c.index_of(id).map(|idx| (idx, c.bounds_of(idx))))
                } else {
                    None
                };
                if let Some((idx, bounds)) = from_before {
                    items.push((idx, id.clone(), bounds, true));
                    continue;
                }
                if let Some((idx, bounds)) = cache
                    .as_ref()
                    .and_then(|c| c.index_of(id).map(|idx| (idx, c.bounds_of(idx))))
                {
                    items.push((idx, id.clone(), bounds, false));
                }
            }
            items.sort_by_key(|(idx, _, _, _)| *idx);
            items
                .into_iter()
                .map(|(_, id, bounds, moving)| (id, bounds, moving))
                .collect()
        })
        .collect();
    if !tiled {
        for peer in &peers {
            if peer.cursor.is_some() {
                s.collab.presence_live.mark_unbound(&peer.id);
            }
        }
        let zoom = viewport.zoom;
        for (peer, items) in peers.iter().zip(&resolved) {
            let hex = crate::app::jobs::PALETTE[peer.color_index % crate::app::jobs::PALETTE_SIZE];
            let colour = rune::color::hex(hex).unwrap_or(p.accent);
            let mut labeled_typing = false;
            for (element_id, [left, top, right, bottom], _) in items {
                let [x, y] = to_screen(viewport, *left, *top);
                let width = (*right - *left) * zoom;
                let height = (*bottom - *top) * zoom;
                root = root.child(
                    el().key(format!("peer-sel-{}-{}", peer.id, element_id))
                        .absolute(x - 4.0, y - 4.0)
                        .size((width + 8.0).max(8.0), (height + 8.0).max(8.0))
                        .radius(4.0)
                        .border(1.5, colour.alpha(0.65)),
                );
                if peer.editing_text && !labeled_typing {
                    labeled_typing = true;
                    root = root.child(
                        el().key(format!("peer-typing-{}", peer.id))
                            .absolute(x - 4.0, (y - 22.0).max(4.0))
                            .px(6.0)
                            .py(2.0)
                            .radius(4.0)
                            .fill(colour)
                            .child(
                                rune::text(format!("{} · typing", peer.name))
                                    .font(rune::tok::type_::LABEL)
                                    .color(Color::WHITE),
                            ),
                    );
                }
            }
            if let Some([wx, wy]) = peer.cursor {
                let [sx, sy] = to_screen(viewport, wx, wy);
                if sx >= -40.0 && sx <= w + 40.0 && sy >= -40.0 && sy <= h + 40.0 {
                    let arrow = Shape::new().fill(
                        vec![
                            [sx, sy],
                            [sx + 2.5, sy + 14.0],
                            [sx + 6.5, sy + 10.5],
                            [sx + 12.5, sy + 11.5],
                        ],
                        colour,
                    );
                    root = root
                        .child(
                            canvas(arrow)
                                .key(format!("peer-cursor-arrow-{}", peer.id))
                                .size(w, h)
                                .absolute(0.0, 0.0),
                        )
                        .child(
                            el().key(format!("peer-cursor-name-{}", peer.id))
                                .absolute(sx + 12.0, sy + 12.0)
                                .px(6.0)
                                .py(2.0)
                                .radius(5.0)
                                .fill(colour)
                                .child(
                                    rune::text(peer.name.clone())
                                        .font(rune::tok::type_::LABEL)
                                        .color(Color::WHITE),
                                ),
                        );
                }
            }
        }
        return root;
    }
    let tile = s.camera.tile_zoom();
    let [origin_x, origin_y] = s.camera.pan_origin();
    let mut static_layer = el()
        .key("remote-presence-static")
        .absolute(0.0, 0.0)
        .size(w, h);
    let mut drag_layer = el()
        .key("remote-presence-drag")
        .absolute(0.0, 0.0)
        .size(w, h)
        .live_offset(s.camera.drag_offset());
    for (peer, items) in peers.iter().zip(&resolved) {
        let hex = crate::app::jobs::PALETTE[peer.color_index % crate::app::jobs::PALETTE_SIZE];
        let colour = rune::color::hex(hex).unwrap_or(p.accent);
        let mut labeled_typing = false;
        for (element_id, [left, top, right, bottom], moving) in items {
            let frame = el()
                .key(format!("peer-sel-{}-{}", peer.id, element_id))
                .absolute(*left * tile - 4.0, *top * tile - 4.0)
                .size(
                    ((*right - *left) * tile + 8.0).max(8.0),
                    ((*bottom - *top) * tile + 8.0).max(8.0),
                )
                .radius(4.0)
                .border(1.5, colour.alpha(0.65));
            if *moving {
                drag_layer = drag_layer.child(frame);
            } else {
                static_layer = static_layer.child(frame);
            }
            if peer.editing_text && !labeled_typing {
                labeled_typing = true;
                let anchor = el()
                    .key(format!("peer-typing-anchor-{}", peer.id))
                    .absolute(*left * tile - 4.0, *top * tile - 4.0)
                    .size(0.0, 0.0)
                    .origin(0.0, 0.0)
                    .live_scale(s.camera.inv_scale())
                    .child(
                        el().key(format!("peer-typing-{}", peer.id))
                            .absolute(0.0, -22.0)
                            .px(6.0)
                            .py(2.0)
                            .radius(4.0)
                            .fill(colour)
                            .child(
                                rune::text(format!("{} · typing", peer.name))
                                    .font(rune::tok::type_::LABEL)
                                    .color(Color::WHITE),
                            ),
                    );
                if *moving {
                    drag_layer = drag_layer.child(anchor);
                } else {
                    static_layer = static_layer.child(anchor);
                }
            }
        }
        match peer.cursor {
            Some([wx, wy]) => {
                let live = s
                    .collab
                    .presence_live
                    .sync_from_view(&peer.id, [wx, wy], tile);
                let arrow = Shape::new().fill(
                    vec![[0.0, 0.0], [2.5, 14.0], [6.5, 10.5], [12.5, 11.5]],
                    colour,
                );
                static_layer = static_layer.child(
                    el().key(format!("peer-cursor-{}", peer.id))
                        .absolute(0.0, 0.0)
                        .size(0.0, 0.0)
                        .origin(0.0, 0.0)
                        .live_offset(live.offset())
                        .live_scale(s.camera.inv_scale())
                        .child(
                            canvas(arrow)
                                .key(format!("peer-cursor-arrow-{}", peer.id))
                                .size(24.0, 24.0)
                                .absolute(0.0, 0.0),
                        )
                        .child(
                            el().key(format!("peer-cursor-name-{}", peer.id))
                                .absolute(12.0, 12.0)
                                .px(6.0)
                                .py(2.0)
                                .radius(5.0)
                                .fill(colour)
                                .child(
                                    rune::text(peer.name.clone())
                                        .font(rune::tok::type_::LABEL)
                                        .color(Color::WHITE),
                                ),
                        ),
                );
            }
            None => s.collab.presence_live.mark_unbound(&peer.id),
        }
    }
    root.child(
        el().key("remote-presence-world")
            .absolute(origin_x, origin_y)
            .size(w, h)
            .origin(0.0, 0.0)
            .live_scale(s.camera.scale())
            .child(static_layer)
            .child(drag_layer),
    )
}

/// Each workspace lease this window holds (workspace_leases.rs): a dashed frame in the lease colour, captioned with
/// the workspace's short name and how long its lease has. A whole-drawing lease frames the visible canvas edge.
fn lease_frames(
    mut root: El,
    s: &AppState,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    let now = crate::service::window_leases::unix_now();
    let colour = rune::color::hex(crate::app::workspace_leases::LEASE_COLOUR).unwrap_or(p.accent);
    for lease in &s.workspace_leases.shown {
        let (x0, y0, x1, y1) = match lease.area.rect() {
            Some([left, top, right, bottom]) => {
                let [x0, y0] = to_screen(viewport, left, top);
                let [x1, y1] = to_screen(viewport, right, bottom);
                (x0, y0, x1, y1)
            }
            None => (0.0, 0.0, w, h),
        };
        let (x0, y0, x1, y1) = (x0.max(0.0), y0.max(0.0), x1.min(w), y1.min(h));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let mut shape = Shape::new();
        for (a, b) in [
            ([x0, y0], [x1, y0]),
            ([x1, y0], [x1, y1]),
            ([x1, y1], [x0, y1]),
            ([x0, y1], [x0, y0]),
        ] {
            shape = dash_line(shape, a, b, colour);
        }
        root = root.child(
            canvas(shape)
                .key(format!("lease-frame-{}", lease.workspace))
                .size(w, h)
                .absolute(0.0, 0.0),
        );
        let caption = format!(
            "workspace {} · {}",
            lease.short_id(),
            crate::app::workspace_leases::expiry_text(lease.expires_at, now)
        );
        root = root.child(
            el().key(format!("lease-label-{}", lease.workspace))
                .absolute(x0 + 6.0, y0 + 6.0)
                .px(7.0)
                .py(3.0)
                .radius(6.0)
                .fill(colour)
                .child(
                    rune::text(caption)
                        .font(rune::tok::type_::LABEL)
                        .color(Color::WHITE),
                ),
        );
    }
    root
}

/// One dashed straight edge, drawn as short segments like the Region tool's.
fn dash_line(shape: Shape, a: [f32; 2], b: [f32; 2], colour: Color) -> Shape {
    let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let (ux, uy) = (
        (b[0] - a[0]) / length.max(1.0),
        (b[1] - a[1]) / length.max(1.0),
    );
    let mut shape = shape;
    let mut at = 0.0;
    while at < length {
        let end = (at + 7.0).min(length);
        shape = shape.line(
            [a[0] + ux * at, a[1] + uy * at],
            [a[0] + ux * end, a[1] + uy * end],
            1.8,
            LineCap::Butt,
            colour,
        );
        at += 12.0;
    }
    shape
}

/// The marked region: everything outside it is dimmed, and its edge is dashed with a handle at
/// each corner. While the Region tool is dragging, the same picture follows the pointer.
fn layout_root_overlay(
    mut root: El,
    s: &AppState,
    doc: &Document,
    p: &Palette,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    if !s.layoutui.open || !s.layout_preview_active() {
        return root;
    }
    let Some(root_id) = s.layout_resolved_root_id() else {
        return root;
    };
    let Some(e) = doc.elements.iter().find(|e| e.id == root_id) else {
        return root;
    };
    let [x0, y0] = to_screen(viewport, e.x, e.y);
    let [x1, y1] = to_screen(viewport, e.x + e.w, e.y + e.h);
    if x1 < -20.0 || y1 < -20.0 || x0 > w + 20.0 || y0 > h + 20.0 {
        return root;
    }
    let pad = 5.0;
    let bx = (x0 - pad).max(4.0);
    let by = (y0 - pad).max(4.0);
    let bw = ((x1 + pad) - bx).max(16.0);
    let bh = ((y1 + pad) - by).max(16.0);
    root = root.child(
        el().key("layout-root-halo")
            .absolute(bx, by)
            .size(bw, bh)
            .radius(8.0)
            .border(2.5, p.accent)
            .fill(p.accent.alpha(0.08)),
    );
    let role = match s.resolved_layout_kind() {
        crate::canvas_api::auto_layout::LayoutKind::MindMap
        | crate::canvas_api::auto_layout::LayoutKind::Radial => "Centre",
        crate::canvas_api::auto_layout::LayoutKind::Sequence => "First",
        _ => "Root",
    };
    let name = s
        .layout_label_for(root_id)
        .unwrap_or_else(|| "Shape".to_owned());
    let badge = format!("\u{2605} {role} \u{00b7} {name}");
    let badge_y = (by - 28.0).max(8.0);
    root = root.child(
        el().key("layout-root-badge")
            .absolute(bx, badge_y)
            .padding(5.0)
            .radius(6.0)
            .fill(p.accent)
            .child(
                rune::text(badge)
                    .font(p.font_label())
                    .color(p.on(p.accent)),
            ),
    );
    root
}

fn region(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32, viewport: &Viewport) -> El {
    let Some([left, top, right, bottom]) = s.region_world() else {
        return root;
    };
    let [x0, y0] = to_screen(viewport, left, top);
    let [x1, y1] = to_screen(viewport, right, bottom);
    let (x0, y0, x1, y1) = (x0.max(0.0), y0.max(0.0), x1.min(w), y1.min(h));
    if x1 <= x0 || y1 <= y0 {
        return root;
    }
    let dim = rune::color::hex("#000000")
        .unwrap_or(p.ink)
        .alpha(if p.dark { 0.38 } else { 0.10 });
    let rect = |a: f32, b: f32, c: f32, d: f32| vec![[a, b], [c, b], [c, d], [a, d]];
    let mut shape = Shape::new()
        .fill(rect(0.0, 0.0, w, y0), dim)
        .fill(rect(0.0, y1, w, h), dim)
        .fill(rect(0.0, y0, x0, y1), dim)
        .fill(rect(x1, y0, w, y1), dim)
        .fill(rect(x0, y0, x1, y1), p.accent.alpha(0.05));
    // A dashed edge, drawn as short segments.
    let dash = |shape: Shape, a: [f32; 2], b: [f32; 2]| {
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let (ux, uy) = (
            (b[0] - a[0]) / length.max(1.0),
            (b[1] - a[1]) / length.max(1.0),
        );
        let mut shape = shape;
        let mut at = 0.0;
        while at < length {
            let end = (at + 7.0).min(length);
            shape = shape.line(
                [a[0] + ux * at, a[1] + uy * at],
                [a[0] + ux * end, a[1] + uy * end],
                1.8,
                LineCap::Butt,
                p.accent,
            );
            at += 12.0;
        }
        shape
    };
    shape = dash(shape, [x0, y0], [x1, y0]);
    shape = dash(shape, [x1, y0], [x1, y1]);
    shape = dash(shape, [x1, y1], [x0, y1]);
    shape = dash(shape, [x0, y1], [x0, y0]);
    for [cx, cy] in [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] {
        shape = shape.fill(rect(cx - 4.0, cy - 4.0, cx + 4.0, cy + 4.0), p.accent);
    }
    root = root.child(
        canvas(shape)
            .key("region-overlay")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    root
}

fn snap_guides(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32, viewport: &Viewport) -> El {
    if s.tiled_view() {
        return root
            .child(
                el().key("snap-guide-v")
                    .absolute(0.0, 0.0)
                    .size(1.0, h)
                    .fill(p.accent)
                    .live_offset(s.camera.snap_v_offset())
                    .live_opacity(s.camera.snap_v_opacity()),
            )
            .child(
                el().key("snap-guide-h")
                    .absolute(0.0, 0.0)
                    .size(w, 1.0)
                    .fill(p.accent)
                    .live_offset(s.camera.snap_h_offset())
                    .live_opacity(s.camera.snap_h_opacity()),
            )
            .child(
                el().key("snap-spacing")
                    .absolute(0.0, 0.0)
                    .size(w, h)
                    .live_shape(s.camera.snap_spacing()),
            );
    }
    if s.snap_guides.is_empty() {
        return root;
    }
    let mut shape = Shape::new();
    for g in &s.snap_guides {
        let a = to_screen(viewport, g[0], g[1]);
        let b = to_screen(viewport, g[2], g[3]);
        shape = shape.line(a, b, 1.0, LineCap::Butt, p.accent);
    }
    root = root.child(
        canvas(shape)
            .key("snap-guides")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    root
}

/// Moving particles along flowing connectors and Tier-A element effects, drawn as one uncached
/// overlay above the static tiles. The tiles never see flow/effect time, so animated overlays
/// never invalidate a tile.
fn flow_overlay(
    mut root: El,
    s: &AppState,
    context: &RenderContext,
    theme: &Theme,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    if !s.tiled_view() || !std::ptr::eq(s.drawn_document(), &s.store.document) {
        return root;
    }
    let Some(frame) = context.flow else {
        return root;
    };
    s.ensure_flow_cache();
    s.ensure_effect_cache();
    let cache = s.flow.cache.borrow();
    let fx_cache = s.flow.effect_cache.borrow();
    if cache.items.is_empty() && fx_cache.overlay_items.is_empty() {
        return root;
    }
    let document = &s.store.document;
    let zoom = if viewport.zoom.is_finite() && viewport.zoom > 0.0 {
        viewport.zoom
    } else {
        1.0
    };
    let visible = [
        -viewport.pan_x / zoom,
        -viewport.pan_y / zoom,
        (w - viewport.pan_x) / zoom,
        (h - viewport.pan_y) / zoom,
    ];
    let mut active = s.active_move_excludes();
    if let Some(edit) = s.active_edit() {
        active.extend(edit.exclude_ids.iter().cloned());
    }
    let mut batch = render::FlowShapes::default();
    let mut drawn = 0usize;
    for item in &cache.items {
        if drawn >= crate::app::FLOW_FRAME_CAP {
            break;
        }
        if active.contains(&item.id) {
            continue;
        }
        if item.bounds[2] < visible[0]
            || item.bounds[0] > visible[2]
            || item.bounds[3] < visible[1]
            || item.bounds[1] > visible[3]
        {
            continue;
        }
        let Some(seconds) =
            crate::flow::flow_time_for(&item.id, &item.flow, &frame.clock, frame.seconds)
        else {
            continue;
        };
        drawn += 1;
        batch.add_particles(
            document,
            theme,
            &item.flow,
            &item.stroke,
            item.opacity,
            &item.path,
            seconds,
            item.stroke_width,
            zoom,
            |point| to_screen(viewport, point[0], point[1]),
        );
    }

    // Batch Tier-A element effect overlays (zero tile invalidation).
    let selected_set: HashSet<String> = s.selected.iter().cloned().collect();
    let effect_clock = frame
        .effect_clock
        .unwrap_or(crate::effects::EffectClock::Editor {
            selected: &selected_set,
        });
    let mut fx_drawn = 0usize;
    for item in &fx_cache.overlay_items {
        if fx_drawn >= crate::app::EFFECT_OVERLAY_CAP {
            break;
        }
        if active.contains(&item.id) {
            continue;
        }
        if item.bounds[2] < visible[0]
            || item.bounds[0] > visible[2]
            || item.bounds[3] < visible[1]
            || item.bounds[1] > visible[3]
        {
            continue;
        }
        let arrivals = if item.effect.trigger == crate::scene::EffectTrigger::Arrival {
            fx_cache
                .incoming_map
                .get(&item.id)
                .map(|refs| {
                    refs.iter()
                        .filter_map(|r| {
                            let t = crate::flow::flow_time_for(
                                &r.id,
                                &r.flow,
                                &frame.clock,
                                frame.seconds,
                            )?;
                            crate::flow::since_last_arrival(r.path_len, &r.flow, t)
                        })
                        .collect::<Vec<f32>>()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let Some(sample) = crate::effects::effect_time_for(
            &item.id,
            &item.effect,
            &arrivals,
            &effect_clock,
            frame.seconds,
        ) else {
            continue;
        };
        let prims =
            crate::effects::overlay_primitives(&item.geom, &item.effect, item.stroke_width, sample);
        if prims.is_empty() {
            continue;
        }
        fx_drawn += 1;
        let start_color =
            render::highlight_color(document, theme, &item.stroke, item.effect.color.as_deref());
        let end_color =
            render::resolve_optional_color(document, theme, item.effect.end_color.as_deref());
        batch.add_primitives(&prims, start_color, end_color, item.opacity, zoom, |point| {
            to_screen(viewport, point[0], point[1])
        });
    }

    if batch.is_empty() {
        return root;
    }
    let shape = batch.shape(Shape::new());
    root = root.child(
        canvas(shape)
            .key("flow-overlay")
            .size(w, h)
            .absolute(0.0, 0.0)
            .pixel_snap(false)
            .live_opacity(&s.flow.opacity),
    );
    root
}

/// Live overlay for active Tier-B element effects (`Trace`, `Boil`, `Breathe`, `Float`).
/// Only those element IDs are excluded from static tiles; the rest of the canvas stays cached.
fn live_effects_overlay(
    mut root: El,
    s: &AppState,
    context: &RenderContext,
    w: f32,
    h: f32,
    viewport: &Viewport,
) -> El {
    if !s.tiled_view() || !std::ptr::eq(s.drawn_document(), &s.store.document) {
        return root;
    }
    let Some(frame) = context.flow else {
        return root;
    };
    let live_ids = s.live_effect_excludes();
    if live_ids.is_empty() {
        return root;
    }
    let selected_set: HashSet<String> = s.selected.iter().cloned().collect();
    let effect_clock = frame
        .effect_clock
        .unwrap_or(crate::effects::EffectClock::Editor {
            selected: &selected_set,
        });
    let mut live_context = RenderContext::new(viewport, [w, h], context.dark, context.assets);
    live_context.mine = context.mine;
    live_context.scroll = context.scroll;
    live_context.paper = context.paper;
    live_context.only = Some(&live_ids);
    live_context.memo_prefix = Some("live-fx");
    live_context.flow = Some(render::FlowFrame {
        seconds: frame.seconds,
        clock: frame.clock,
        effect_clock: Some(effect_clock),
        highlights: &[],
        triggered_flows: None,
    });
    let layer = render::document(
        el().key("live-effects-overlay")
            .size(w, h)
            .absolute(0.0, 0.0)
            .live_opacity(&s.flow.opacity),
        &s.store.document,
        &live_context,
    );
    root = root.child(layer);
    root
}

fn laser(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32, viewport: &Viewport) -> El {
    if s.laser_trail.len() < 2 {
        return root;
    }
    const LIFETIME_SECS: f32 = 0.65;
    let now = std::time::Instant::now();
    let mut shape = Shape::new();
    for pair in s.laser_trail.windows(2) {
        let age = now.saturating_duration_since(pair[1].1).as_secs_f32() / LIFETIME_SECS;
        if age >= 1.0 {
            continue;
        }
        let a = to_screen(viewport, pair[0].0[0], pair[0].0[1]);
        let b = to_screen(viewport, pair[1].0[0], pair[1].0[1]);
        shape = shape.line(a, b, 4.0, LineCap::Round, p.accent.alpha(1.0 - age));
    }
    root = root.child(canvas(shape).key("laser").size(w, h).absolute(0.0, 0.0));
    root
}

/// Outlines what the last AI run changed when shown (until the next edit): green for added
/// elements, amber for changed ones, and faint dashed ghosts where removed elements were.
fn changes(root: El, s: &AppState, p: &Palette, w: f32, h: f32, viewport: &Viewport) -> El {
    let set = &s.changes;
    if !set.shown || set.is_empty() {
        return root;
    }
    let doc = &s.store.document;
    let green = rune::color::hex("#2f9e44").unwrap();
    let amber = rune::color::hex("#e67700").unwrap();
    // One cached index for the whole pass, instead of rebuilding a map of ids.
    let mut outlined = Vec::new();
    DocCache::with_cached(doc, |cache| {
        for (index, element) in doc.elements.iter().enumerate() {
            let colour = if set.added.contains(&element.id) {
                green
            } else if set.changed.contains(&element.id) {
                amber
            } else {
                continue;
            };
            outlined.push((cache.bounds_of(index), colour));
        }
    });
    let mut shape = Shape::new();
    for (rect, colour) in outlined {
        shape = outline(shape, viewport, rect, colour, false);
    }
    for ghost in &set.ghosts {
        shape = outline(shape, viewport, *ghost, p.muted.alpha(0.6), true);
    }
    root.child(
        canvas(shape)
            .key("ai-changes")
            .size(w, h)
            .absolute(0.0, 0.0),
    )
}

/// A rectangle's outline on screen, padded a little. Dashed outlines are for removed elements.
fn outline(
    mut shape: Shape,
    viewport: &Viewport,
    rect: [f32; 4],
    colour: Color,
    dashed: bool,
) -> Shape {
    const PAD: f32 = 5.0;
    let a = to_screen(viewport, rect[0], rect[1]);
    let b = to_screen(viewport, rect[2], rect[3]);
    let (l, t, r, bottom) = (a[0] - PAD, a[1] - PAD, b[0] + PAD, b[1] + PAD);
    let corners = [[l, t], [r, t], [r, bottom], [l, bottom], [l, t]];
    for pair in corners.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        if !dashed {
            shape = shape.line(from, to, 2.5, LineCap::Round, colour);
            continue;
        }
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length = dx.hypot(dy).max(1.0);
        let (ux, uy) = (dx / length, dy / length);
        let mut at = 0.0;
        while at < length {
            let end = (at + 8.0).min(length);
            let p0 = [from[0] + ux * at, from[1] + uy * at];
            let p1 = [from[0] + ux * end, from[1] + uy * end];
            shape = shape.line(p0, p1, 1.5, LineCap::Butt, colour);
            at += 14.0;
        }
    }
    shape
}

/// The selection's handle set from boxes the view already computed, with the same
/// eligibility 'handles_for' applies at rest: nothing for an empty, locked-only,
/// hidden-only or connector selection; the single element's own rotated box (or
/// nothing when it is bound); otherwise the axis-aligned union, never rotated.
fn manip_handle_set(boxes: &[(&Element, [f32; 4])]) -> Option<HandleSet> {
    let eligible: Vec<(&Element, [f32; 4])> = boxes
        .iter()
        .copied()
        .filter(|(e, _)| !e.locked && !e.hidden)
        .collect();
    if eligible.is_empty() || eligible.iter().any(|(e, _)| geometry::is_connector(e)) {
        return None;
    }
    if let [only] = eligible[..] {
        let (e, _) = only;
        let bound = e
            .bindings
            .as_ref()
            .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some());
        if bound {
            return None;
        }
        return Some(HandleSet {
            bounds: [e.x, e.y, e.x + e.w, e.y + e.h],
            rotation: e.rotation,
        });
    }
    let bounds = eligible.iter().map(|(_, b)| *b).reduce(geometry::union)?;
    Some(HandleSet {
        bounds,
        rotation: 0.0,
    })
}
fn selection(mut root: El, s: &AppState, doc: &Document, p: &Palette, viewport: &Viewport) -> El {
    if s.selected.is_empty() {
        return root;
    }
    let zoom = viewport.zoom;
    // Membership is asked once per element, not once per selected id per element.
    let chosen: HashSet<&str> = s.selected.iter().map(String::as_str).collect();
    let single = (s.selected.len() == 1).then(|| s.selected[0].as_str());
    // During a manipulation the outlines read drag-start answers: untouched selected
    // elements keep their cached start bounds, only the affected ones are re-resolved
    // from the live document, and a rigid Move resolves nothing at all. No frame pays
    // for bounds over the whole selection, let alone the whole document.
    let manip = s.active_manipulation();
    let has_path = manip.is_none()
        && doc
            .elements
            .iter()
            .any(|e| chosen.contains(e.id.as_str()) && geometry::is_path(e));
    let mut boxes: Vec<(&Element, [f32; 4])> = Vec::with_capacity(s.selected.len());
    if let Some(manip) = &manip {
        let mut index: Option<Index> = None;
        for (i, element) in doc.elements.iter().enumerate() {
            if !chosen.contains(element.id.as_str()) {
                continue;
            }
            let bounds = if manip.rigid_from_before {
                manip.sel_bounds.get(&i).copied().unwrap_or([
                    element.x,
                    element.y,
                    element.x + element.w,
                    element.y + element.h,
                ])
            } else if manip.affected_set.contains(&i) {
                let idx = index.get_or_insert_with(|| Index::new(doc));
                geometry::bounds(idx, element)
            } else if let Some(b) = manip.sel_bounds.get(&i) {
                *b
            } else if geometry::is_path(element) {
                let idx = index.get_or_insert_with(|| Index::new(doc));
                geometry::bounds(idx, element)
            } else {
                [
                    element.x,
                    element.y,
                    element.x + element.w,
                    element.y + element.h,
                ]
            };
            boxes.push((element, bounds));
        }
    } else if !has_path {
        for element in &doc.elements {
            if !chosen.contains(element.id.as_str()) {
                continue;
            }
            boxes.push((
                element,
                [
                    element.x,
                    element.y,
                    element.x + element.w,
                    element.y + element.h,
                ],
            ));
        }
    } else if s.is_gesture_active() {
        let index = Index::new(doc);
        for element in &doc.elements {
            if !chosen.contains(element.id.as_str()) {
                continue;
            }
            let bounds = if geometry::is_path(element) {
                geometry::bounds(&index, element)
            } else {
                [
                    element.x,
                    element.y,
                    element.x + element.w,
                    element.y + element.h,
                ]
            };
            boxes.push((element, bounds));
        }
    } else {
        // Path bounds come from the cached spatial index, built once per document shape.
        DocCache::with_cached(doc, |cache| {
            for (index, element) in doc.elements.iter().enumerate() {
                if !chosen.contains(element.id.as_str()) {
                    continue;
                }
                let bounds = if geometry::is_path(element) {
                    cache.bounds_of(index)
                } else {
                    [
                        element.x,
                        element.y,
                        element.x + element.w,
                        element.y + element.h,
                    ]
                };
                boxes.push((element, bounds));
            }
        });
    }
    // During a manipulation the handles come from the boxes just computed (cached
    // start bounds for untouched elements, live bounds for affected ones) instead of
    // resolving the whole selection again.
    let set = if manip.is_some() {
        manip_handle_set(&boxes)
    } else {
        crate::app::handles_for(doc, &s.selected)
    };
    let mut connector: Option<&Element> = None;
    for (element, bounds) in boxes {
        let is_bound_pin = element
            .bindings
            .as_ref()
            .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some());
        let is_box_element = !geometry::is_connector(element) && !is_bound_pin;
        let [left, top, right, bottom] = if is_box_element {
            [
                element.x,
                element.y,
                element.x + element.w,
                element.y + element.h,
            ]
        } else {
            bounds
        };
        let [x, y] = to_screen(viewport, left, top);
        let width = (right - left) * zoom;
        let height = (bottom - top) * zoom;
        let mut outline = el()
            .key(format!("selection-outline-{}", element.id))
            .absolute(x - 6.0, y - 6.0)
            .size((width + 12.0).max(12.0), (height + 12.0).max(12.0))
            .radius(5.0)
            .border(1.0, p.accent);
        if is_box_element && element.rotation != 0.0 {
            outline = outline.rotate(element.rotation.to_radians());
        }
        root = root.child(outline);
        if single == Some(element.id.as_str()) && geometry::is_connector(element) {
            connector = Some(element);
        }
    }
    if let Some(e) = connector {
        let path = geometry::arrow_points(doc, e);
        for (key, point) in [("start", path.first()), ("end", path.last())] {
            let Some(point) = point else { continue };
            let [x, y] = to_screen(viewport, point[0], point[1]);
            root = root.child(
                el().key(format!("connector-handle-{key}-{}", e.id))
                    .absolute(x - 5.0, y - 5.0)
                    .size(10.0, 10.0)
                    .radius(5.0)
                    .fill(Color::WHITE)
                    .border(1.5, p.accent),
            );
        }
        let handles = s
            .cached_selection_handles()
            .filter(|(id, _)| id == &e.id)
            .map(|(_, h)| h)
            .unwrap_or_default();
        if !handles.is_empty() {
            root = segment_handles(root, s, e, &handles, p, viewport);
        }
        return root;
    }
    if let Some(set) = set {
        root = handles(root, p, &set, viewport);
    }
    root
}

/// Smart elbow interior-segment handles: a small pill at each segment midpoint, a larger pill
/// with grip marks under the pointer, and a hint naming the drag (or double-click release for
/// the pinned segment). The segment being dragged stays highlighted while the pointer moves.
fn segment_handles(
    mut root: El,
    s: &AppState,
    e: &Element,
    handles: &[crate::app::smart_grid::SegmentHandle],
    p: &Palette,
    viewport: &Viewport,
) -> El {
    let zoom = if viewport.zoom.is_finite() && viewport.zoom > 0.0 {
        viewport.zoom
    } else {
        1.0
    };
    let dragging = s
        .pinning_segment()
        .filter(|(id, _)| *id == e.id.as_str())
        .map(|(_, index)| index);
    let hovered = if s.is_gesture_active() {
        None
    } else {
        s.cursor.and_then(|c| {
            let world = [
                (c[0] - viewport.pan_x) / zoom,
                (c[1] - viewport.pan_y) / zoom,
            ];
            crate::app::smart_grid::hit_handle(handles, world, zoom)
        })
    };
    let hovered_index = hovered.as_ref().map(|h| h.index);
    let mut hint: Option<(usize, &'static str)> = None;
    for handle in handles {
        let active = dragging == Some(handle.index);
        let is_hovered = hovered_index == Some(handle.index);
        if is_hovered && dragging.is_none() {
            hint = Some((handle.index, handle.hint()));
        }
        let highlighted = is_hovered || active;
        let marked = highlighted || handle.pinned;
        let (along, across) = if highlighted {
            (32.0, 16.0)
        } else if handle.pinned {
            (24.0, 13.0)
        } else {
            (20.0, 11.0)
        };
        let (w, h) = if handle.horizontal {
            (along, across)
        } else {
            (across, along)
        };
        let [hx, hy] = to_screen(viewport, handle.midpoint[0], handle.midpoint[1]);
        let fill = if marked { p.wash } else { Color::WHITE };
        let edge_width = if highlighted || handle.pinned {
            2.0
        } else {
            1.5
        };
        let mut marker = el()
            .key(format!(
                "connector-segment-handle-{}-{}",
                e.id, handle.index
            ))
            .absolute(hx - w / 2.0, hy - h / 2.0)
            .size(w, h)
            .radius(if marked { 5.0 } else { 3.5 })
            .fill(fill)
            .border(edge_width, p.accent);
        if marked {
            let (cx, cy) = (w / 2.0, h / 2.0);
            let (gap, reach) = (3.4, 4.6);
            let mut shape = Shape::new();
            for k in [-1.0_f32, 0.0, 1.0] {
                if handle.horizontal {
                    let x = cx + k * gap;
                    shape = shape.line(
                        [x, cy - reach],
                        [x, cy + reach],
                        1.4,
                        LineCap::Round,
                        p.accent,
                    );
                } else {
                    let y = cy + k * gap;
                    shape = shape.line(
                        [cx - reach, y],
                        [cx + reach, y],
                        1.4,
                        LineCap::Round,
                        p.accent,
                    );
                }
            }
            marker = marker.child(canvas(shape).size(w, h).absolute(0.0, 0.0));
        }
        root = root.child(marker);
    }
    if let Some((index, label)) = hint
        && let Some(handle) = handles.iter().find(|h| h.index == index)
    {
        let [hx, hy] = to_screen(viewport, handle.midpoint[0], handle.midpoint[1]);
        let width = if handle.pinned { 224.0 } else { 200.0 };
        let canvas_w = s.canvas_size[0];
        let x = if canvas_w.is_finite() && canvas_w > width + 16.0 {
            (hx - width / 2.0).clamp(8.0, canvas_w - width - 8.0)
        } else {
            (hx - width / 2.0).max(8.0)
        };
        root = root.child(
            el().key("connector-segment-hint")
                .absolute(x, hy + 22.0)
                .w(width)
                .px(10.0)
                .py(8.0)
                .radius(8.0)
                .fill(p.ink)
                .shadow(2.0, 8.0, p.shadow)
                .center()
                .child(text(label).font(p.font_body()).color(p.on(p.ink))),
        );
    }
    root
}

fn handles(mut root: El, p: &Palette, set: &HandleSet, viewport: &Viewport) -> El {
    for handle in crate::app::HANDLES {
        let world = set.point(handle);
        let [x, y] = to_screen(viewport, world[0], world[1]);
        let key = format!("selection-handle-{}", handle_key(handle));
        root = if handle == Handle::Rotate {
            root.child(
                el().key(key)
                    .absolute(x - 5.0, y - 5.0)
                    .size(10.0, 10.0)
                    .radius(5.0)
                    .fill(Color::WHITE)
                    .border(1.5, p.accent),
            )
        } else {
            root.child(
                el().key(key)
                    .absolute(x - 4.0, y - 4.0)
                    .size(8.0, 8.0)
                    .radius(2.0)
                    .fill(Color::WHITE)
                    .border(1.5, p.accent),
            )
        };
    }
    root
}

fn handle_key(handle: Handle) -> &'static str {
    match handle {
        Handle::N => "n",
        Handle::S => "s",
        Handle::E => "e",
        Handle::W => "w",
        Handle::Ne => "ne",
        Handle::Nw => "nw",
        Handle::Se => "se",
        Handle::Sw => "sw",
        Handle::Rotate => "rotate",
    }
}

#[cfg(test)]
mod preview_tests {
    use super::preview_look;
    use crate::app::tests::{rt_for, state};
    use crate::app::{AppState, Tool};
    use crate::scene::Element;
    use rune::Runtime;

    /// The element the last commit added.
    fn last(rt: &Runtime<AppState>) -> Element {
        rt.state
            .store
            .document
            .elements
            .last()
            .expect("an element was committed")
            .clone()
    }

    /// Asserts that the preview shows the colour and width the commit keeps.
    fn assert_matches_commit(preview: (String, f32), committed: &Element) {
        assert_eq!(
            preview.0, committed.style.stroke,
            "{} colour",
            committed.kind
        );
        assert!(
            (preview.1 - committed.style.stroke_width).abs() < 1e-4,
            "{} width: preview {} committed {}",
            committed.kind,
            preview.1,
            committed.style.stroke_width
        );
    }

    #[test]
    fn a_pen_stroke_previews_the_colour_and_width_it_commits() {
        let mut s = state();
        // A centre-canvas drag dismisses the blank-canvas quick-start card first.
        s.quick_start_dismissed = true;
        s.tool = Tool::Pen;
        s.defaults.stroke = "#123456".into();
        s.defaults.width = 7.0;
        s.defaults.opacity = 0.8;
        let mut rt = rt_for(s);
        rt.pointer_down(500.0, 400.0);
        rt.frame(0.02);
        rt.pointer_move(560.0, 430.0);
        rt.frame(0.02);
        rt.pointer_move(620.0, 400.0);
        rt.frame(0.02);
        let preview = preview_look(&rt.state).expect("a pen stroke is in progress");
        rt.pointer_up(620.0, 400.0);
        rt.frame(0.02);
        let committed = last(&rt);
        assert_eq!(committed.kind, "freehand");
        assert_matches_commit(preview, &committed);
        assert_eq!(
            committed.style.opacity, 0.8,
            "no highlighter cap on the pen"
        );
    }

    #[test]
    fn a_highlighter_stroke_previews_its_own_colour_width_and_opacity() {
        let mut s = state();
        // A centre-canvas drag dismisses the blank-canvas quick-start card first.
        s.quick_start_dismissed = true;
        s.tool = Tool::Highlighter;
        // The pen's colour and width must not reach the highlighter.
        s.defaults.stroke = "#e03131".into();
        s.defaults.width = 3.0;
        s.defaults.opacity = 1.0;
        let mut rt = rt_for(s);
        rt.pointer_down(500.0, 400.0);
        rt.frame(0.02);
        rt.pointer_move(560.0, 420.0);
        rt.frame(0.02);
        rt.pointer_move(620.0, 400.0);
        rt.frame(0.02);
        let preview = preview_look(&rt.state).expect("a highlighter stroke is in progress");
        assert_eq!(preview, ("#f2c94c".to_owned(), 18.0), "auto is the yellow");
        rt.pointer_up(620.0, 400.0);
        rt.frame(0.02);
        let committed = last(&rt);
        assert_matches_commit(preview, &committed);
        assert_eq!(
            committed.style.opacity, 1.0,
            "no 0.55 cap on the preview or commit"
        );
    }

    #[test]
    fn a_highlighter_stroke_in_a_chosen_colour_previews_that_colour() {
        let mut s = state();
        // A centre-canvas drag dismisses the blank-canvas quick-start card first.
        s.quick_start_dismissed = true;
        s.tool = Tool::Highlighter;
        s.set_stroke("#2b8a3e");
        s.defaults.highlight.width = 24.0;
        let mut rt = rt_for(s);
        rt.pointer_down(500.0, 400.0);
        rt.frame(0.02);
        rt.pointer_move(620.0, 400.0);
        rt.frame(0.02);
        let preview = preview_look(&rt.state).expect("in progress");
        rt.pointer_up(620.0, 400.0);
        rt.frame(0.02);
        assert_matches_commit(preview, &last(&rt));
    }

    #[test]
    fn a_connector_drag_previews_the_connector_width_and_the_commit_keeps_it() {
        let mut s = state();
        // A centre-canvas drag dismisses the blank-canvas quick-start card first.
        s.quick_start_dismissed = true;
        s.tool = Tool::Arrow;
        s.defaults.set_width_for(Tool::Arrow, 6.0);
        s.defaults.width = 16.0; // the pen is much thicker
        let mut rt = rt_for(s);
        rt.pointer_down(450.0, 450.0);
        rt.frame(0.02);
        rt.pointer_move(550.0, 450.0);
        rt.frame(0.02);
        rt.pointer_move(650.0, 450.0);
        rt.frame(0.02);
        let preview = preview_look(&rt.state).expect("a connector is in progress");
        assert_eq!(preview.1, 6.0);
        rt.pointer_up(650.0, 450.0);
        rt.frame(0.02);
        let committed = last(&rt);
        assert_eq!(committed.kind, "arrow");
        assert_matches_commit(preview, &committed);
    }

    #[test]
    fn a_click_click_connector_previews_the_connector_it_commits() {
        let mut s = state();
        // A centre-canvas drag dismisses the blank-canvas quick-start card first.
        s.quick_start_dismissed = true;
        s.tool = Tool::Line;
        s.defaults.set_width_for(Tool::Line, 4.0);
        s.defaults.width = 16.0;
        let mut rt = rt_for(s);
        rt.pointer_down(450.0, 450.0);
        rt.frame(0.02);
        rt.pointer_up(450.0, 450.0);
        rt.frame(0.02);
        rt.pointer_move(650.0, 450.0);
        rt.frame(0.02);
        rt.frame(0.02);
        let preview = preview_look(&rt.state).expect("the waiting line is previewed");
        rt.pointer_down(650.0, 450.0);
        rt.frame(0.02);
        rt.pointer_up(650.0, 450.0);
        rt.frame(0.02);
        let committed = last(&rt);
        assert_eq!(committed.kind, "line");
        assert_matches_commit(preview, &committed);
    }

    #[test]
    fn a_shape_drag_already_draws_the_element_it_commits() {
        let mut s = state();
        // A centre-canvas drag dismisses the blank-canvas quick-start card first.
        s.quick_start_dismissed = true;
        s.tool = Tool::Rect;
        s.defaults.width = 16.0;
        let mut rt = rt_for(s);
        rt.pointer_down(500.0, 420.0);
        rt.frame(0.02);
        rt.pointer_move(560.0, 460.0);
        rt.frame(0.02);
        rt.pointer_move(600.0, 480.0);
        rt.frame(0.02);
        rt.frame(0.02);
        let during = last(&rt);
        assert_eq!(during.kind, "rect");
        assert_eq!(during.style.stroke_width, 1.5);
        assert_eq!(during.hand, None, "a new box is exact by default");
        rt.pointer_up(600.0, 480.0);
        rt.frame(0.02);
        let after = last(&rt);
        assert_eq!(after.style.stroke_width, during.style.stroke_width);
        assert_eq!(after.style.stroke, during.style.stroke);
    }
}

#[cfg(test)]
mod port_dot_tests {
    use crate::app::Tool;
    use crate::app::tests::{rt_for, state};
    use crate::scene::{Element, Port};

    #[test]
    fn port_dots_show_while_placing_a_connector_and_when_hovering_a_selected_ported_element() {
        let mut s = state();
        s.quick_start_dismissed = true;
        s.tool = Tool::Arrow;
        let mut box_ = Element::new("rect", 350.0, 350.0);
        box_.id = "box".into();
        box_.x = 300.0;
        box_.y = 300.0;
        box_.w = 100.0;
        box_.h = 100.0;
        box_.ports = vec![Port {
            name: "e".into(),
            at: [1.0, 0.5],
        }];
        s.store.document.elements = vec![box_];
        let mut rt = rt_for(s);
        rt.pointer_down(405.0, 350.0);
        rt.frame(0.016);
        rt.pointer_move(430.0, 350.0);
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("port-dots")),
            "port dots are drawn while dragging a connector end near a port"
        );
        rt.pointer_up(430.0, 350.0);
        rt.frame(0.02);

        let mut s = state();
        s.quick_start_dismissed = true;
        s.tool = Tool::Select;
        let mut box_ = Element::new("rect", 350.0, 350.0);
        box_.id = "box".into();
        box_.x = 300.0;
        box_.y = 300.0;
        box_.w = 100.0;
        box_.h = 100.0;
        box_.ports = vec![Port {
            name: "e".into(),
            at: [1.0, 0.5],
        }];
        s.store.document.elements = vec![box_];
        s.selected = vec!["box".into()];
        let mut rt = rt_for(s);
        rt.pointer_move(350.0, 350.0);
        rt.frame(0.02);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("port-dots")),
            "hovering a selected element shows its ports faintly"
        );
    }
}
