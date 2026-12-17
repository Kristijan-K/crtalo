//! The review preview (U12): the unit's converted result rendered with the real canvas renderer
//! inside a clipped, paper-filled viewport at the selected zoom. When no independent original
//! rendering exists, the full centre width goes to the converted preview and a compact note marks
//! that the original is not rendered in this build.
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

use super::note;

/// The preview pane for the unit `key`, fitted into `width` by `height` at the current zoom.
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
    let box_h = (height - 24.0).max(120.0);
    let zoom_factor = d.compare_zoom.clamp(0.25, 4.0);

    let result = match shown {
        Some(additions) => result_frame(
            s,
            p,
            key.unwrap_or("unit"),
            mode,
            key.and_then(|k| d.attempts.get(k).copied()).unwrap_or(0),
            additions,
            [ew, eh],
            [box_w, box_h],
            zoom_factor,
            canvas,
        ),
        None => col()
            .key("doc-import-result")
            .w(box_w)
            .h(box_h)
            .radius(4.0)
            .fill(p.panel)
            .border(1.0, p.border)
            .center()
            .child(note(p, "No converted result yet", false)),
    };

    let header = row()
        .w(box_w)
        .center_y()
        .gap(8.0)
        .child(small(p, "Converted preview"))
        .child(el().grow(1.0))
        .child(note(p, "Original not rendered in this build", false).key("doc-import-original"));

    col().w(box_w).gap(4.0).child(header).child(result)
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
    unit_key: &str,
    mode: Mode,
    attempt: u32,
    additions: &Additions,
    assets: &Assets,
    size: [f32; 2],
    zoom_factor: f32,
    canvas: Option<Chrome>,
) -> u64 {
    let mut key = DefaultHasher::new();
    unit_key.hash(&mut key);
    matches!(mode, Mode::Redraw).hash(&mut key);
    attempt.hash(&mut key);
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
        match assets.picture(&image.asset) {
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

    let mut doc = Document::default();
    doc.meta.paper = s.store.document.meta.paper.clone();
    doc.elements = additions.elements.clone();

    let viewport = zoomed_viewport(extent, size, zoom_factor);
    let mut context = RenderContext::new(&viewport, size, p.dark, assets);
    context.canvas = canvas;
    context.mine = s.mine_hand.as_ref();

    let paper = Theme::new(&doc, &context).paper;
    let memo_key = preview_memo_key(
        s,
        unit_key,
        mode,
        attempt,
        additions,
        assets,
        size,
        zoom_factor,
        canvas,
    );
    let body = rune::memo(
        format!(
            "doc-import-preview-{unit_key}-{:x}-{:x}",
            size[0].to_bits(),
            size[1].to_bits()
        ),
        memo_key,
        || crate::render::document(el().absolute(0.0, 0.0).size(size[0], size[1]), &doc, &context),
    );
    picture_box(body, size[0], size[1], p, paper, "doc-import-result".to_owned())
}
