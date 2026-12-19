//! A slide's real miniature: the very renderer the canvas uses, fitted to one scene's rectangle
//! and showing only the elements the slide owns. This replaces the old schematic blocks, which
//! were the same purple rectangle whatever a slide held.
//!
//! Bounded and cached: the picture is built inside a memo keyed by everything that can
//! change it (the store revision, the scene rectangle, the box size, the paper and window
//! theme, the taught hand, and each image's decoded state), so panning, hovering or scrolling
//! with the panel open reuses it untouched, and only an actual edit rebuilds the slides it
//! touches. Only the slide's own elements are ever drawn: the filtered render below walks the
//! document once to honour bindings (a connector keeps its ends, a chart its linked data, a pin
//! its mark), but nothing outside the slide is laid out or painted.
//!
//! A miniature is editing-only chrome. It is never part of the drawing, a presentation, a
//! replay or an export, and it can never show speaker notes: notes live on the scene element,
//! which is camera metadata the renderer never paints, and only assigned elements are drawn.
use super::Palette;
use crate::app::AppState;
use crate::camera::{breathing, viewport_for};
use crate::render::{RenderContext, Theme};
use crate::scene::{Document, Viewport};
use crate::scenes::Scene;
use crate::themes::Chrome;
use rune::{Color, El, el};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

/// One slide's picture, ready to render: its world rectangle and the ids of the elements the
/// slide owns (see scenes::assign). Built once per view from the caller's one assignment pass
/// so a panel of thumbnails never re-walks the document per row.
#[derive(Clone, Debug)]
pub(super) struct SlidePicture {
    pub rect: [f32; 4],
    pub only: HashSet<String>,
}

impl SlidePicture {
    /// The picture for slide index: every element assigned to it, in a set the renderer
    /// filters by. Scene elements assign to no slide, so a slide's own scene (and its notes)
    /// can never appear in its miniature.
    pub(super) fn new(
        doc: &Document,
        assigned: &[Option<usize>],
        index: usize,
        rect: [f32; 4],
    ) -> Self {
        let only = doc
            .elements
            .iter()
            .zip(assigned)
            .filter(|(_, owner)| **owner == Some(index))
            .map(|(e, _)| e.id.clone())
            .collect();
        Self { rect, only }
    }

    /// The pictures of every slide, from one assignment pass over the document.
    pub(super) fn all(doc: &Document, found: &[Scene]) -> Vec<SlidePicture> {
        let assigned = crate::scenes::assign(doc, found);
        found
            .iter()
            .enumerate()
            .map(|(i, scene)| Self::new(doc, &assigned, i, scene.rect))
            .collect()
    }
}

/// The viewport that fits an already-expanded world rect in a box of size, with the
/// presentation's zoom clamp reproduced here so a miniature of a huge or tiny slide stays sane.
pub(super) fn fit_rect(rect: [f32; 4], size: [f32; 2]) -> Viewport {
    let mut v = viewport_for(rect, size);
    let zoom = v.zoom.clamp(0.05, 16.0);
    if zoom != v.zoom {
        let cx = (rect[0] + rect[2]) / 2.0;
        let cy = (rect[1] + rect[3]) / 2.0;
        v = Viewport {
            pan_x: size[0] / 2.0 - cx * zoom,
            pan_y: size[1] / 2.0 - cy * zoom,
            zoom,
        };
    }
    v
}

/// The viewport a slide miniature uses: its rectangle grown by the presentation's own breathing
/// margin, fitted whole into the box. Exactly the framing a presentation shows.
pub(super) fn fit_viewport(rect: [f32; 4], size: [f32; 2]) -> Viewport {
    fit_rect(breathing(rect), size)
}

/// The memo key of a miniature: everything its pixels depend on, and nothing else. The store
/// revision covers every committed document change (edits, undo, redo, settings that commit);
/// the rest cover the things that change without a commit (the window theme, the taught hand,
/// an image finishing decoding).
fn preview_key(s: &AppState, pic: &SlidePicture, w: f32, h: f32, canvas: Option<Chrome>) -> u64 {
    let doc = &s.store.document;
    let mut key = DefaultHasher::new();
    s.store.revision.hash(&mut key);
    doc.version.hash(&mut key);
    doc.meta.paper.hash(&mut key);
    pic.rect.map(f32::to_bits).hash(&mut key);
    (w.to_bits(), h.to_bits()).hash(&mut key);
    format!("{canvas:?}").hash(&mut key);
    match &s.mine_hand {
        None => 0u8.hash(&mut key),
        Some(profile) => {
            let crate::ink::HandProfile {
                wobble,
                tremor,
                overshoot,
                closure,
                speed,
                taper_in,
                taper_out,
                pressure,
                slant,
            } = *profile;
            [
                wobble, tremor, overshoot, closure, speed, taper_in, taper_out, pressure, slant,
            ]
            .map(f32::to_bits)
            .hash(&mut key);
        }
    }
    // Each image the slide shows, by the state it decoded to: Loading to Ready must repaint the
    // miniature even though the document itself did not change. Hash the same processed picture
    // and fail-closed fallback the renderer draws, so obscure regions finishing processing also
    // repaint it.
    let viewport = fit_viewport(pic.rect, [w, h]);
    for e in &doc.elements {
        if e.kind != "image" || !pic.only.contains(&e.id) {
            continue;
        }
        let Some(image) = e.image.as_ref() else {
            continue;
        };
        e.id.hash(&mut key);
        let pictures = crate::render::image_pictures(
            &s.assets,
            &image.asset,
            &image.colors,
            crate::render::picture_pixels(e, viewport.zoom),
            image.natural,
            &image.obscure,
        );
        hash_picture(&pictures.processed, &mut key);
        match &pictures.plain {
            None => 0u8.hash(&mut key),
            Some(plain) => {
                1u8.hash(&mut key);
                hash_picture(plain, &mut key);
            }
        }
    }
    key.finish()
}

fn hash_picture(picture: &crate::assets::Picture, key: &mut impl Hasher) {
    match picture {
        crate::assets::Picture::Loading => 1u8.hash(key),
        crate::assets::Picture::Ready(picture) => {
            2u8.hash(key);
            picture.id().hash(key);
        }
        crate::assets::Picture::Broken(why) => {
            3u8.hash(key);
            why.hash(key);
        }
    }
}

/// One slide's miniature at w x h: its assigned elements rendered by the real canvas
/// renderer into a paper-filled, clipped box. The render itself is memoised (see the module
/// docs); the wrapper around it is rebuilt each view so the box always sits where layout puts it.
pub(super) fn scene_preview(
    s: &AppState,
    scene_id: &str,
    pic: &SlidePicture,
    w: f32,
    h: f32,
    p: &Palette,
    canvas: Option<Chrome>,
) -> El {
    let doc = &s.store.document;
    let viewport = fit_viewport(pic.rect, [w, h]);
    let mut context = RenderContext::new(&viewport, [w, h], p.dark, &s.assets);
    context.canvas = canvas;
    context.mine = s.mine_hand.as_ref();
    context.only = Some(&pic.only);
    let paper = Theme::new(doc, &context).paper;
    let key = preview_key(s, pic, w, h, canvas);
    // The size is part of the memo id: the same slide is often on screen at two sizes at once
    // (the live preview and its list row), and rune builds a reused id uncached within a pass.
    let body = rune::memo(
        format!(
            "scene-preview-{scene_id}-{:x}-{:x}",
            w.to_bits(),
            h.to_bits()
        ),
        key,
        || crate::render::document(el().absolute(0.0, 0.0).size(w, h), doc, &context),
    );
    picture_box(body, w, h, p, paper, format!("scene-thumb-{scene_id}"))
}

/// A rendered document inside the miniature's box: the paper behind it, a hairline border and
/// a soft clip, so content the slide's framing pushes past the edge (a connector leaving the
/// scene) is cut at the box like a slide's own edge.
pub(super) fn picture_box(body: El, w: f32, h: f32, p: &Palette, paper: Color, key: String) -> El {
    el().key(key)
        .size(w, h)
        .radius(4.0)
        .clip_soft(0.0)
        .fill(paper)
        .border(1.0, p.border)
        .child(body)
}

/// The live document drawn into a miniature box through an explicit viewport and element
/// filter: the motion preview's per-frame picture. Unlike scene_preview it is not memoised
/// as a whole (each frame differs), but every element inside still goes through the renderer's
/// own per-element memo, so a frame only rebuilds what its fraction of the intro changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn framed_picture(
    doc: &Document,
    s: &AppState,
    viewport: &Viewport,
    w: f32,
    h: f32,
    p: &Palette,
    canvas: Option<Chrome>,
    only: Option<&HashSet<String>>,
    key: &str,
) -> El {
    let mut context = RenderContext::new(viewport, [w, h], p.dark, &s.assets);
    context.canvas = canvas;
    context.mine = s.mine_hand.as_ref();
    context.only = only;
    let paper = Theme::new(doc, &context).paper;
    let body = crate::render::document(el().absolute(0.0, 0.0).size(w, h), doc, &context);
    picture_box(body, w, h, p, paper, key.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, SceneSettings};

    /// A two-slide deck: a labelled rect in each slide, a bound connector crossing between
    /// them, an image, a chart and freehand ink in slide 1.
    fn deck() -> (Document, Vec<Scene>) {
        let mut doc = Document::default();
        let scene = |id: &str, order: u32, x: f32, label: &str| {
            let mut e = Element::new("scene", x, 0.0);
            e.id = id.into();
            e.w = 300.0;
            e.h = 200.0;
            // Element::new takes a centre; these decks speak in top-left corners.
            e.x = x;
            e.y = 0.0;
            e.label = Some(label.into());
            e.scene = Some(SceneSettings {
                order,
                notes: Some("SECRETNOTES".into()),
                ..Default::default()
            });
            e
        };
        let rect = |id: &str, x: f32, fill: &str| {
            let mut e = Element::new("rect", x, 20.0);
            e.id = id.into();
            e.w = 120.0;
            e.h = 60.0;
            e.x = x;
            e.y = 20.0;
            e.label = Some(id.to_owned());
            e.style.fill = fill.into();
            e
        };
        doc.elements.push(rect("a", 10.0, "#e8590c"));
        doc.elements.push(rect("b", 330.0, "#1971c2"));
        let mut conn = Element::new("arrow", 130.0, 50.0);
        conn.id = "link".into();
        conn.w = 200.0;
        conn.h = 0.0;
        conn.x = 130.0;
        conn.y = 50.0;
        conn.bindings = Some(crate::scene::Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        doc.elements.push(conn);
        let mut image = Element::new("image", 150.0, 110.0);
        image.id = "shot".into();
        image.w = 100.0;
        image.h = 60.0;
        image.x = 150.0;
        image.y = 110.0;
        image.image = Some(crate::scene::ImageData {
            asset: format!("sha256-{}.png", "a".repeat(64)),
            natural: [100.0, 60.0],
            redact: vec![[0.1, 0.1, 0.3, 0.2]],
            ..Default::default()
        });
        doc.elements.push(image);
        let mut chart = Element::new("chart", 20.0, 120.0);
        chart.id = "sales".into();
        chart.w = 110.0;
        chart.h = 60.0;
        chart.x = 20.0;
        chart.y = 120.0;
        chart.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata\nQ,A\nQ1,3\nQ2,7\n".into(),
            reveal: None,
        });
        doc.elements.push(chart);
        let mut ink = Element::new("freehand", 30.0, 95.0);
        ink.id = "squiggle".into();
        ink.w = 80.0;
        ink.h = 20.0;
        ink.x = 30.0;
        ink.y = 95.0;
        ink.d = Some("M0 10 C20 -5 40 25 80 10".into());
        doc.elements.push(ink);
        doc.elements.push(scene("s1", 1, 0.0, "Opening"));
        doc.elements.push(scene("s2", 2, 320.0, "Costs"));
        let found = crate::scenes::scenes(&doc);
        (doc, found)
    }

    #[test]
    fn a_slide_picture_holds_only_its_own_elements_and_never_the_scene() {
        let (doc, found) = deck();
        let pics = SlidePicture::all(&doc, &found);
        assert_eq!(pics.len(), 2);
        // Slide 1: its rect, the image, the chart and the ink. The connector is bound to slide
        // 2's rect, so the latest-scene rule gives it to slide 2, and no scene element (with
        // its notes) is ever part of a picture.
        for id in ["a", "shot", "sales", "squiggle"] {
            assert!(pics[0].only.contains(id), "{id} belongs to slide 1");
        }
        for id in ["b", "link"] {
            assert!(pics[1].only.contains(id), "{id} belongs to slide 2");
            assert!(!pics[0].only.contains(id), "{id} is not slide 1's");
        }
        assert!(!pics[0].only.contains("s1") && !pics[1].only.contains("s2"));
        assert_eq!(pics[0].rect, found[0].rect);
    }

    #[test]
    fn speaker_notes_never_reach_a_miniature_or_an_export() {
        let (doc, found) = deck();
        let pics = SlidePicture::all(&doc, &found);
        // The scene elements carrying the notes are in no slide's picture.
        assert!(
            pics.iter()
                .all(|p| !p.only.contains("s1") && !p.only.contains("s2"))
        );
        // And the exported slide picture carries no notes text either.
        let viewport = doc.viewport.clone();
        let svg = crate::export::svg(
            &doc,
            &crate::export::Options {
                viewport: &viewport,
                size: [800.0, 600.0],
                dark: false,
                paper: None,
                only: None,
                assets: &[],
                mine: None,
            },
        );
        assert!(
            !svg.contains("SECRETNOTES"),
            "notes stay out of the exported slide picture"
        );
    }

    #[test]
    fn fitting_a_slide_matches_the_presentations_framing_and_tolerates_degenerate_rects() {
        let rect = [0.0, 0.0, 300.0, 200.0];
        let v = fit_viewport(rect, [228.0, 152.0]);
        // Breathing grows the rect, then the fit shows it whole: the centre lands mid-box.
        let grown = breathing(rect);
        let want = viewport_for(grown, [228.0, 152.0]);
        assert!((v.zoom - want.zoom).abs() < 1e-6);
        assert!((v.pan_x - want.pan_x).abs() < 1e-4);
        assert!((v.pan_y - want.pan_y).abs() < 1e-4);
        for degenerate in [
            [5.0, 5.0, 5.0, 5.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 1e9, 1e9],
        ] {
            let v = fit_viewport(degenerate, [160.0, 100.0]);
            assert!(
                v.zoom.is_finite() && v.zoom > 0.0,
                "{degenerate:?} -> {v:?}"
            );
            assert!(v.pan_x.is_finite() && v.pan_y.is_finite());
        }
        // A slide far smaller than its box is magnified no more than a presentation would.
        let v = fit_viewport([0.0, 0.0, 2.0, 2.0], [160.0, 100.0]);
        assert!(v.zoom <= 16.0);
    }

    #[test]
    fn the_memo_key_changes_with_an_edit_a_theme_and_a_resize_but_not_with_the_pointer() {
        let (doc, found) = deck();
        let mut s = AppState::new();
        s.store = crate::scene::Store::new(doc).unwrap();
        let pics = SlidePicture::all(&s.store.document, &found);
        // One element only, so no image's still-decoding state can move the key between calls.
        let pic = &SlidePicture {
            rect: pics[0].rect,
            only: ["a".to_owned()].into_iter().collect(),
        };
        let dark = Chrome::crtalo(true);
        let base = preview_key(&s, pic, 160.0, 100.0, Some(dark));
        assert_eq!(base, preview_key(&s, pic, 160.0, 100.0, Some(dark)));
        // A resize or a theme change is a different picture.
        assert_ne!(base, preview_key(&s, pic, 161.0, 100.0, Some(dark)));
        assert_ne!(
            base,
            preview_key(&s, pic, 160.0, 100.0, Some(Chrome::crtalo(false)))
        );
        assert_ne!(base, preview_key(&s, pic, 160.0, 100.0, None));
        // Any committed edit (here: moving slide 1's rect) changes the key.
        let mut next = s.store.document.clone();
        next.elements[0].x += 5.0;
        assert!(s.store.commit(next).unwrap());
        assert_ne!(base, preview_key(&s, pic, 160.0, 100.0, Some(dark)));
    }

    #[test]
    fn the_memo_key_changes_when_a_processed_picture_becomes_ready() {
        use crate::scene::{Obscure, ObscureKind};
        let picture = image::RgbaImage::from_pixel(100, 60, image::Rgba([240, 40, 20, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        let name = crate::assets::name_for(&png, "png");
        let dir = std::env::temp_dir().join(format!(
            "crtalo-preview-ready-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(&name), &png).unwrap();

        let obscure = vec![Obscure {
            rect: [0.25, 0.25, 0.5, 0.5],
            kind: ObscureKind::Blur,
            strength: 0.05,
        }];
        let (mut doc, found) = deck();
        let shot = doc.elements.iter_mut().find(|e| e.id == "shot").unwrap();
        let data = shot.image.as_mut().unwrap();
        data.asset = name.clone();
        data.natural = [100.0, 60.0];
        data.obscure = obscure.clone();
        let mut s = AppState::new();
        s.store = crate::scene::Store::new(doc).unwrap();
        s.assets = crate::assets::Assets::at(dir.clone());
        let pics = SlidePicture::all(&s.store.document, &found);
        let pic = &pics[0];

        // The unprocessed picture is already ready, as it would be after the first request.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match s.assets.picture(&name) {
                crate::assets::Picture::Ready(_) => break,
                crate::assets::Picture::Broken(why) => panic!("picture failed to decode: {why}"),
                crate::assets::Picture::Loading => {
                    assert!(std::time::Instant::now() < deadline, "picture did not load");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
        // A real processed version of the same picture, produced synchronously.
        let processed = crate::assets::Assets::at(dir.clone())
            .blocking()
            .picture_fx(&name, &[], 0, [100.0, 60.0], &obscure);
        let crate::assets::Picture::Ready(processed) = processed else {
            panic!("the processed picture should be ready");
        };
        let fx = crate::picture_fx::regions_hash(&obscure);
        s.assets
            .seed_picture_slot_for_test(&name, fx, crate::assets::Picture::Loading);
        let loading = preview_key(&s, pic, 160.0, 100.0, None);
        s.assets
            .seed_picture_slot_for_test(&name, fx, crate::assets::Picture::Ready(processed));
        let ready = preview_key(&s, pic, 160.0, 100.0, None);
        assert_ne!(
            loading, ready,
            "the miniature must repaint when the processed picture becomes ready"
        );
        assert_eq!(ready, preview_key(&s, pic, 160.0, 100.0, None));
        let _ = std::fs::remove_dir_all(dir);
    }
}
