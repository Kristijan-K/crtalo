//! The review preview (U12): one unit's independent Original beside its converted result, at one
//! shared zoom. A real reference image is shown only when the backend rendered the source unit
//! itself; when that format has no safe local renderer the Original pane says so with its reason,
//! never substituting the converted preview or a reconstruction. The converted result is drawn
//! with the real canvas renderer inside a clipped, paper-filled viewport.
//!
//! Narrow windows stack the panes (Original above the converted preview) so both stay readable.
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::app::AppState;
use crate::app::doc_import::bridge::{Additions, Mode};
use crate::app::doc_import::publish::extent_of;
use crate::assets::{Assets, Picture};
use crate::camera::viewport_for;
use crate::render::{RenderContext, Theme};
use crate::scene::{Document, Viewport};
use crate::themes::Chrome;
use crate::view::scene_preview::picture_box;
use crate::view::{Palette, small};
use rune::{El, col, el, row};

use super::{note, wrapped_note};

/// Header height budget for each pane, in points.
const PANE_HEADER_H: f32 = 18.0;
/// Gap between the two panes in both layouts.
const PANE_GAP: f32 = 10.0;
/// Below this centre width the panes stack instead of sitting side by side.
const SIDE_BY_SIDE_MIN_W: f32 = 460.0;

/// The two panes for the unit `key`, fitted into `width` by `height`, side by side when there is
/// room and stacked when there is not.
pub(super) fn panes(
    s: &AppState,
    p: &Palette,
    key: Option<&str>,
    width: f32,
    height: f32,
    canvas: Option<Chrome>,
) -> El {
    let d = &s.doc_import;
    let unit = key.and_then(|k| d.units().iter().find(|u| u.key == k));
    let [ew, eh] = extent_of(unit);
    let mode = key.map(|k| d.mode_of(k)).unwrap_or(Mode::Automatic);
    let shown: Option<&Additions> = key.and_then(|k| {
        let redraw = if mode == Mode::Redraw {
            d.redrawn.get(k)
        } else {
            None
        };
        redraw.or_else(|| d.automatic.get(k))
    });

    let box_w = width.max(120.0);
    let box_h = height.max(120.0);
    let zoom_factor = d.compare_zoom.clamp(0.25, 4.0);
    let stacked = box_w < SIDE_BY_SIDE_MIN_W;
    let pane_chrome = PANE_HEADER_H + 4.0;
    let (pane_w, pane_h) = if stacked {
        (
            box_w,
            ((box_h - PANE_GAP - 2.0 * pane_chrome) / 2.0).max(60.0),
        )
    } else {
        (
            ((box_w - PANE_GAP) / 2.0).max(100.0),
            (box_h - pane_chrome).max(80.0),
        )
    };

    let original_status = match key.and_then(|k| d.reference_of(k)) {
        Some(Ok(_)) => "rendered from source".to_owned(),
        Some(Err(_)) => "not rendered".to_owned(),
        None => "not loaded".to_owned(),
    };
    let result_status = match (mode, shown.is_some()) {
        (_, false) => "no result yet".to_owned(),
        (Mode::Redraw, true) => "AI redraw".to_owned(),
        (Mode::Automatic, true) => "automatic".to_owned(),
    };
    let original = col()
        .w(pane_w)
        .gap(4.0)
        .child(pane_header(p, "Original", original_status))
        .child(original_frame(s, p, key, pane_w, pane_h, zoom_factor));
    let result = col()
        .w(pane_w)
        .gap(4.0)
        .child(pane_header(p, "Converted preview", result_status))
        .child(match shown {
            Some(additions) => result_frame(
                s,
                p,
                key.unwrap_or("unit"),
                mode,
                key.and_then(|k| d.attempts.get(k).copied()).unwrap_or(0),
                additions,
                [ew, eh],
                [pane_w, pane_h],
                zoom_factor,
                canvas,
            ),
            None => placeholder_frame(
                p,
                "doc-import-result",
                pane_w,
                pane_h,
                "No converted result yet",
                None,
            ),
        });

    let layout = if stacked {
        col().key("doc-import-panes").w(box_w).gap(PANE_GAP)
    } else {
        row().key("doc-import-panes").w(box_w).gap(PANE_GAP)
    };
    layout.child(original).child(result)
}

fn pane_header(p: &Palette, label: &str, status: impl Into<String>) -> El {
    row()
        .w_full()
        .h(PANE_HEADER_H)
        .center_y()
        .gap(8.0)
        .child(small(p, label))
        .child(el().grow(1.0))
        .child(note(p, status, false))
}

/// A bordered preview box with a centred, honest message. Used for the Original pane when no
/// independent render exists and for a converted result that is not ready yet.
fn placeholder_frame(
    p: &Palette,
    key: &str,
    w: f32,
    h: f32,
    message: &str,
    detail: Option<&str>,
) -> El {
    let mut body = col()
        .key(format!("{key}-message"))
        .absolute(0.0, 0.0)
        .size(w, h)
        .center()
        .padding(10.0)
        .gap(4.0)
        .child(note(p, message, true));
    if let Some(detail) = detail {
        body = body.child(wrapped_note(p, detail.to_owned(), false));
    }
    el().key(key)
        .w(w)
        .h(h)
        .radius(4.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .clip_soft(0.0)
        .child(body)
}

/// The original pane: a real render of the source unit when one was produced, otherwise an
/// explicit placeholder with the backend's reason. Never a converted drawing dressed as original.
fn original_frame(
    s: &AppState,
    p: &Palette,
    key: Option<&str>,
    w: f32,
    h: f32,
    zoom_factor: f32,
) -> El {
    let Some(key) = key else {
        return placeholder_frame(p, "doc-import-original", w, h, "Original not loaded", None);
    };
    let Some(reference) = s.doc_import.reference_of(key) else {
        return placeholder_frame(
            p,
            "doc-import-original",
            w,
            h,
            "Original not loaded",
            Some("The original preview is not available yet."),
        );
    };
    let rendered = match reference {
        Ok(rendered) => rendered,
        Err(reason) => {
            return placeholder_frame(
                p,
                "doc-import-original",
                w,
                h,
                "Original not rendered",
                Some(reason.as_str()),
            );
        }
    };
    let frame = el()
        .key("doc-import-original")
        .w(w)
        .h(h)
        .radius(4.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .clip_soft(0.0);
    let Some(folder) = rendered.asset.path.parent() else {
        return placeholder_frame(
            p,
            "doc-import-original",
            w,
            h,
            "Original image could not be read",
            None,
        );
    };
    let assets = s.assets.for_folder(folder.to_path_buf());
    match assets.picture(&rendered.asset.name) {
        Picture::Ready(picture) => {
            let [pw, ph] = rendered.pixels;
            if pw == 0 || ph == 0 {
                return placeholder_frame(
                    p,
                    "doc-import-original",
                    w,
                    h,
                    "Original image has no usable size",
                    None,
                );
            }
            let (pw, ph) = (pw as f32, ph as f32);
            let fit = (w / pw).min(h / ph).max(0.001);
            let scale = (fit * zoom_factor).clamp(0.001, 128.0);
            let dw = (pw * scale).max(1.0);
            let dh = (ph * scale).max(1.0);
            let x = (w - dw) / 2.0;
            let y = (h - dh) / 2.0;
            frame.child(
                el().key("doc-import-original-image")
                    .absolute(x, y)
                    .size(dw, dh)
                    .pixels(picture.pixels()),
            )
        }
        Picture::Loading => frame.child(col().absolute(0.0, 0.0).size(w, h).center().child(note(
            p,
            "Loading the original…",
            false,
        ))),
        Picture::Broken(why) => frame.child(
            col()
                .key("doc-import-original-message")
                .absolute(0.0, 0.0)
                .size(w, h)
                .center()
                .padding(10.0)
                .gap(4.0)
                .child(note(p, "Original image could not be displayed", true))
                .child(wrapped_note(p, why.clone(), false)),
        ),
    }
}

fn zoomed_viewport(extent: [f32; 2], size: [f32; 2], zoom_factor: f32) -> Viewport {
    let base = viewport_for([0.0, 0.0, extent[0], extent[1]], size);
    let zoom = (base.zoom * zoom_factor).clamp(0.05, 16.0);
    let cx = extent[0] / 2.0;
    let cy = extent[1] / 2.0;
    Viewport {
        pan_x: size[0] / 2.0 - cx * zoom,
        pan_y: size[1] / 2.0 - cy * zoom,
        zoom,
    }
}

#[allow(clippy::too_many_arguments)]
fn preview_memo_key(
    s: &AppState,
    p: &Palette,
    unit_key: &str,
    mode: Mode,
    attempt: u32,
    additions: &Additions,
    assets: &Assets,
    size: [f32; 2],
    zoom_factor: f32,
    zoom: f32,
    canvas: Option<Chrome>,
) -> u64 {
    let mut key = DefaultHasher::new();
    unit_key.hash(&mut key);
    matches!(mode, Mode::Redraw).hash(&mut key);
    attempt.hash(&mut key);
    p.dark.hash(&mut key);
    additions.elements.len().hash(&mut key);
    for e in &additions.elements {
        e.id.hash(&mut key);
    }
    s.store.document.meta.paper.hash(&mut key);
    (size[0].to_bits(), size[1].to_bits(), zoom_factor.to_bits()).hash(&mut key);
    format!("{canvas:?}").hash(&mut key);
    if let Some(profile) = &s.mine_hand {
        [
            profile.wobble,
            profile.tremor,
            profile.overshoot,
            profile.closure,
            profile.speed,
            profile.taper_in,
            profile.taper_out,
            profile.pressure,
            profile.slant,
        ]
        .map(f32::to_bits)
        .hash(&mut key);
    }
    for e in &additions.elements {
        if e.kind != "image" {
            continue;
        }
        let Some(image) = e.image.as_ref() else {
            continue;
        };
        e.id.hash(&mut key);
        let px = crate::render::picture_pixels(e, zoom);
        px.hash(&mut key);
        match assets.picture_fx(&image.asset, &image.colors, px, image.natural, &image.obscure) {
            Picture::Loading => 1u8.hash(&mut key),
            Picture::Ready(picture) => {
                2u8.hash(&mut key);
                picture.id().hash(&mut key);
            }
            Picture::Broken(why) => {
                3u8.hash(&mut key);
                why.hash(&mut key);
            }
        }
    }
    key.finish()
}

/// The converted result: rendered with the real canvas renderer inside a clipped paper box.
#[allow(clippy::too_many_arguments)]
fn result_frame(
    s: &AppState,
    p: &Palette,
    unit_key: &str,
    mode: Mode,
    attempt: u32,
    additions: &Additions,
    extent: [f32; 2],
    size: [f32; 2],
    zoom_factor: f32,
    canvas: Option<Chrome>,
) -> El {
    let staged_assets = additions
        .assets
        .first()
        .and_then(|a| a.path.parent())
        .map(|dir| s.assets.for_folder(dir.to_path_buf()));
    let assets = staged_assets.as_ref().unwrap_or(&s.assets);

    let mut theme_doc = Document::default();
    theme_doc.meta.paper = s.store.document.meta.paper.clone();

    let viewport = zoomed_viewport(extent, size, zoom_factor);
    let mut context = RenderContext::new(&viewport, size, p.dark, assets);
    context.canvas = canvas;
    context.mine = s.mine_hand.as_ref();

    let theme = Theme::new(&theme_doc, &context);
    let paper = theme.paper;
    let memo_key = preview_memo_key(
        s,
        p,
        unit_key,
        mode,
        attempt,
        additions,
        assets,
        size,
        zoom_factor,
        viewport.zoom,
        canvas,
    );
    let body = rune::memo(
        format!(
            "doc-import-preview-{unit_key}-{:x}-{:x}",
            size[0].to_bits(),
            size[1].to_bits()
        ),
        memo_key,
        || {
            let mut doc = theme_doc;
            doc.elements = additions.elements.clone();
            crate::contrast::adapt_imported_elements(&mut doc.elements, &theme);
            crate::render::document(
                el().absolute(0.0, 0.0).size(size[0], size[1]),
                &doc,
                &context,
            )
        },
    );
    picture_box(
        body,
        size[0],
        size[1],
        p,
        paper,
        "doc-import-result".to_owned(),
    )
}
