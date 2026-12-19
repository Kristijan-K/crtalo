//! A PDF with one page per scene. Each page is what presentation mode shows for its scene: the
//! scene's rectangle grown by the breathing margin, with everything drawn inside it, clipped at the
//! page edge. Pages follow the scenes' order, and each page keeps its scene's own aspect.
use super::{Options, page_svg, pdf};
use crate::camera::breathing;
use crate::ink;
use crate::scene::{Document, Viewport};
use crate::scenes::{self, Scene};
use std::path::PathBuf;

/// The most pages one PDF takes. A longer tour is exported in parts.
pub const MAX_PAGES: usize = 30;

/// The longest side of a page at the default scale, in units. This is the size a single picture
/// fits to, so one page of a scene is as large as the drawing would be on its own.
const PAGE_MAX_SIDE: f32 = 1600.0;

/// One page: its bookmark, the world rectangle it shows, its size and the scale it is drawn at.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub title: String,
    pub rect: [f32; 4],
    pub size: [f32; 2],
    pub scale: f32,
}

impl Page {
    /// The viewport that shows `rect` exactly, filling the page.
    pub fn viewport(&self) -> Viewport {
        Viewport {
            zoom: self.scale,
            pan_x: -self.rect[0] * self.scale,
            pan_y: -self.rect[1] * self.scale,
        }
    }
}

/// The pages of a drawing, one per scene in scene order, or per frame when the drawing has no scene
/// elements. `size` is an exact picture size: each scene is fitted into it with its own aspect.
/// `scale` is pixels per unit. With neither, a page is as large as a single picture would be.
pub fn plan(
    document: &Document,
    size: Option<[u32; 2]>,
    scale: Option<f32>,
) -> Result<Vec<Page>, String> {
    let found = scenes::scenes(document);
    if found.len() > MAX_PAGES {
        return Err(format!(
            "A PDF with one page per scene takes at most {MAX_PAGES} pages, and this drawing has {} scenes. Export fewer scenes.",
            found.len()
        ));
    }
    Ok(found
        .iter()
        .enumerate()
        .map(|(i, scene)| page(scene, i, size, scale))
        .collect())
}

fn page(scene: &Scene, index: usize, size: Option<[u32; 2]>, scale: Option<f32>) -> Page {
    // A scene with no width or height still gets a page a pixel across, rather than none at all.
    let grown = breathing(scene.rect);
    let w = (grown[2] - grown[0]).max(1.0);
    let h = (grown[3] - grown[1]).max(1.0);
    let rect = [grown[0], grown[1], grown[0] + w, grown[1] + h];
    let scale = match size {
        Some([pw, ph]) => (pw as f32 / w).min(ph as f32 / h),
        None => scale.unwrap_or_else(|| (PAGE_MAX_SIDE / w.max(h)).min(4.0)),
    }
    .clamp(0.05, 8.0);
    Page {
        title: scene
            .label
            .clone()
            .unwrap_or_else(|| format!("Scene {}", index + 1)),
        rect,
        size: [w * scale, h * scale],
        scale,
    }
}

/// How many content elements no scene holds, so they are on no page. Scene elements are not
/// content, and hidden elements are never drawn.
pub fn unplaced(document: &Document) -> usize {
    let found = scenes::scenes(document);
    let assigned = scenes::assign(document, &found);
    document
        .elements
        .iter()
        .zip(&assigned)
        .filter(|(e, at)| e.kind != "scene" && !e.hidden && at.is_none())
        .count()
}

/// The SVG of each page, with its bookmark title. Each is the drawing as the picture shows it, with
/// the page's viewport and size. Elements that do not reach the page are left out (`page_svg`), so
/// a page's PDF carries only what it shows.
pub fn svgs(
    document: &Document,
    pages: &[Page],
    dark: bool,
    paper: Option<&str>,
    assets: &[PathBuf],
    mine: Option<&ink::HandProfile>,
) -> Vec<(String, Option<String>)> {
    pages
        .iter()
        .map(|page| {
            let viewport = page.viewport();
            let text = page_svg(
                document,
                &Options {
                    viewport: &viewport,
                    size: page.size,
                    dark,
                    paper,
                    only: None,
                    assets,
                    mine,
                },
            );
            (text, Some(page.title.clone()))
        })
        .collect()
}

/// The sentence that says how many elements no page draws, or None when every element is on a page.
pub fn unplaced_note(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 element is on no page: no scene holds it, so no page draws it.".into()),
        n => Some(format!(
            "{n} elements are on no page: no scene holds them, so no page draws them."
        )),
    }
}

/// The PDF of every page, and how many pages it has.
pub fn pdf_bytes(
    document: &Document,
    size: Option<[u32; 2]>,
    scale: Option<f32>,
    dark: bool,
    paper: Option<&str>,
    assets: &[PathBuf],
    mine: Option<&ink::HandProfile>,
) -> Result<(Vec<u8>, usize), String> {
    let pages = plan(document, size, scale)?;
    if pages.is_empty() {
        return Err("The drawing has no scenes or frames, so there are no pages to make.".into());
    }
    let drawings = svgs(document, &pages, dark, paper, assets, mine);
    Ok((pdf::from_svgs(&drawings)?, pages.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, SceneSettings, Transition};

    /// A scene element over `rect`, numbered `order`, with a label.
    fn scene(id: &str, rect: [f32; 4], order: u32, label: Option<&str>) -> Element {
        let mut e = Element::new("scene", rect[0], rect[1]);
        (e.x, e.y, e.w, e.h) = (rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1]);
        e.id = id.into();
        e.label = label.map(str::to_owned);
        e.scene = Some(SceneSettings {
            order,
            hold: None,
            speed: None,
            show_for: None,
            transition: Transition::Glide,
            notes: None,
            narration: None,
        });
        e
    }

    fn boxed(id: &str, x: f32, y: f32) -> Element {
        // `new` centres an element on its point, so the position is set exactly afterwards.
        let mut e = Element::new("rect", x, y);
        (e.x, e.y, e.w, e.h) = (x, y, 20.0, 20.0);
        e.id = id.into();
        e
    }

    /// Three scenes in a row, the last one of a different aspect, and a box in each.
    fn three() -> Document {
        let mut d = Document::default();
        d.elements
            .push(scene("s2", [400.0, 0.0, 600.0, 100.0], 2, Some("Second")));
        d.elements
            .push(scene("s1", [0.0, 0.0, 300.0, 200.0], 1, None));
        d.elements
            .push(scene("s3", [0.0, 300.0, 100.0, 500.0], 3, Some("Third")));
        d.elements.extend([
            boxed("a", 50.0, 50.0),
            boxed("b", 450.0, 20.0),
            boxed("c", 50.0, 350.0),
        ]);
        d
    }

    #[test]
    fn pages_follow_scene_order_with_breathing_rects_and_their_own_aspect() {
        let pages = plan(&three(), None, None).unwrap();
        let titles: Vec<&str> = pages.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["Scene 1", "Second", "Third"]);
        // Each page shows the scene rect grown by PRESENT_MARGIN, exactly as presentation does.
        for (page, scene) in pages.iter().zip([
            [0.0, 0.0, 300.0, 200.0],
            [400.0, 0.0, 600.0, 100.0],
            [0.0, 300.0, 100.0, 500.0],
        ]) {
            assert_eq!(page.rect, crate::camera::breathing(scene));
            let [x0, y0, x1, y1] = page.rect;
            let (w, h) = (x1 - x0, y1 - y0);
            let aspect = w / h;
            let page_aspect = page.size[0] / page.size[1];
            assert!(
                (aspect - page_aspect).abs() < 1e-4,
                "{aspect} vs {page_aspect}"
            );
        }
        // The page's viewport maps the rect onto the page exactly.
        let v = pages[1].viewport();
        assert!((-v.pan_x / v.zoom - pages[1].rect[0]).abs() < 1e-3);
        assert!(((pages[1].size[0]) / v.zoom - (pages[1].rect[2] - pages[1].rect[0])).abs() < 1e-3);
    }

    /// The numbers in the attribute or key that starts with `key`, e.g. `viewBox='a b c d'`.
    fn numbers_after(text: &str, key: &str) -> Vec<f32> {
        let rest = text.split(key).nth(1).unwrap();
        let body = rest.split(['\'', ']']).next().unwrap();
        body.split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect()
    }

    #[test]
    fn a_scene_away_from_the_origin_pages_at_its_own_place_and_size() {
        // A scene at [400, 300] of 300 by 200. At scale 1, its breathing rectangle is 318 by 212 and
        // starts at (391, 294). The convention is corners in the scene, and origin plus size in the
        // SVG's viewBox and the PDF's MediaBox; this test catches a mix-up of the two.
        let mut d = Document::default();
        d.elements
            .push(scene("far", [400.0, 300.0, 700.0, 500.0], 1, Some("Far")));
        let pages = plan(&d, None, Some(1.0)).unwrap();
        let page = &pages[0];
        assert!(
            (page.rect[0] - 391.0).abs() < 1.0 && (page.rect[1] - 294.0).abs() < 1.0,
            "{:?}",
            page.rect
        );
        assert!(
            (page.size[0] - 318.0).abs() < 1.0 && (page.size[1] - 212.0).abs() < 1.0,
            "{:?}",
            page.size
        );
        let drawings = svgs(&d, &pages, false, None, &[], None);
        let view = numbers_after(&drawings[0].0, "viewBox='");
        let expected = [391.0, 294.0, 318.0, 212.0];
        for (got, want) in view.iter().zip(expected) {
            assert!((got - want).abs() < 1.0, "viewBox {view:?}");
        }
        let (bytes, _) = pdf_bytes(&d, None, Some(1.0), false, None, &[], None).unwrap();
        let text = pdf::inflated(&bytes);
        let media = numbers_after(&text, "/MediaBox [");
        assert_eq!(media.len(), 4, "{media:?}");
        assert!(
            (media[2] - 318.0).abs() < 1.0 && (media[3] - 212.0).abs() < 1.0,
            "{media:?}"
        );
        assert!(
            media[0] == 0.0 && media[1] == 0.0,
            "the MediaBox starts at its own origin: {media:?}"
        );
    }

    #[test]
    fn an_exact_size_fits_each_scene_inside_it_with_its_own_aspect() {
        let pages = plan(&three(), Some([800, 600]), None).unwrap();
        for page in &pages {
            assert!(
                page.size[0] <= 800.0 + 1e-3 && page.size[1] <= 600.0 + 1e-3,
                "{page:?}"
            );
        }
        // The widest scene is limited by the width; the tall one by the height.
        assert!((pages[1].size[0] - 800.0).abs() < 1e-3);
        assert!((pages[2].size[1] - 600.0).abs() < 1e-3);
    }

    #[test]
    fn a_scale_is_pixels_per_unit_on_each_page() {
        let pages = plan(&three(), None, Some(2.0)).unwrap();
        assert!(pages.iter().all(|p| p.scale == 2.0));
        let w = pages[0].rect[2] - pages[0].rect[0];
        assert!((pages[0].size[0] - w * 2.0).abs() < 1e-3);
    }

    #[test]
    fn a_drawing_with_frames_pages_its_frames_in_order() {
        let mut d = Document::default();
        for (id, x) in [("f2", 500.0), ("f1", 0.0)] {
            let mut f = Element::new("frame", x, 0.0);
            (f.x, f.y, f.w, f.h) = (x, 0.0, 200.0, 100.0);
            // A frame is labelled "Frame" by default; with no label the bookmark is "Scene n".
            f.label = None;
            f.id = id.into();
            d.elements.push(f);
        }
        let pages = plan(&d, None, None).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].rect[0], breathing([500.0, 0.0, 700.0, 100.0])[0]);
        assert_eq!(pages[1].title, "Scene 2");
    }

    #[test]
    fn more_than_thirty_scenes_are_refused() {
        let mut d = Document::default();
        for i in 0..31 {
            let x = i as f32 * 100.0;
            d.elements.push(scene(
                &format!("s{i}"),
                [x, 0.0, x + 50.0, 50.0],
                i + 1,
                None,
            ));
        }
        let error = plan(&d, None, None).unwrap_err();
        assert!(
            error.contains("at most 30 pages") && error.contains("31 scenes"),
            "{error}"
        );
        assert!(error.contains("Export fewer scenes"), "{error}");
    }

    #[test]
    fn elements_on_no_page_are_counted_and_scene_elements_are_not() {
        let mut d = three();
        assert_eq!(unplaced(&d), 0);
        d.elements.push(boxed("loose", 900.0, 900.0));
        let mut hidden = boxed("hidden", 900.0, 950.0);
        hidden.hidden = true;
        d.elements.push(hidden);
        assert_eq!(unplaced(&d), 1);
    }

    /// An 80 by 30 box at `(x, y)` with a label, large enough that the label fits on it.
    fn labelled(id: &str, x: f32, y: f32, label: &str) -> Element {
        let mut e = boxed(id, x, y);
        (e.w, e.h) = (80.0, 30.0);
        e.label = Some(label.into());
        e
    }

    #[test]
    fn a_page_draws_what_reaches_it_and_nothing_far_off() {
        let mut d = Document::default();
        d.elements.extend([
            scene("s1", [0.0, 0.0, 300.0, 200.0], 1, None),
            scene("s2", [400.0, 0.0, 600.0, 100.0], 2, None),
            scene("s3", [0.0, 300.0, 100.0, 500.0], 3, None),
        ]);
        let pages = plan(&d, None, None).unwrap();
        let edge = pages[1].rect[0];
        // A box well inside page 1; a box across page 2's left edge; a box far down on page 3.
        d.elements.push(labelled("alpha", 20.0, 20.0, "ALPHA"));
        d.elements.push(labelled("edge", edge - 40.0, 20.0, "EDGE"));
        d.elements.push(labelled("charlie", 20.0, 400.0, "CHARLIE"));
        // A connector whose two ends are off page 2 but whose line crosses it, labelled on its
        // middle, which is on page 2.
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        (arrow.x, arrow.y, arrow.w, arrow.h) = (340.0, 50.0, 320.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [320.0, 0.0]];
        arrow.id = "runway".into();
        arrow.label = Some("RUNWAY".into());
        d.elements.push(arrow);

        let drawings = svgs(&d, &pages, false, None, &[], None);
        let drawn = |page: usize, label: &str| drawings[page].0.contains(label);
        assert!(drawn(0, "ALPHA") && !drawn(1, "ALPHA") && !drawn(2, "ALPHA"));
        assert!(!drawn(0, "EDGE") && drawn(1, "EDGE") && !drawn(2, "EDGE"));
        assert!(!drawn(0, "CHARLIE") && !drawn(1, "CHARLIE") && drawn(2, "CHARLIE"));
        assert!(!drawn(0, "RUNWAY") && drawn(1, "RUNWAY") && !drawn(2, "RUNWAY"));

        // Each label is set once in the whole file: on the one page that shows it.
        let (bytes, count) = pdf_bytes(&d, None, Some(1.0), false, None, &[], None).unwrap();
        assert_eq!(count, 3);
        let text = pdf::inflated(&bytes);
        for label in ["ALPHA", "EDGE", "CHARLIE", "RUNWAY"] {
            assert_eq!(
                text.matches(&format!("({label}) Tj")).count(),
                1,
                "{label}: {text}"
            );
        }
    }

    #[test]
    fn three_pages_make_one_pdf_with_three_pages_and_bookmarks() {
        let d = three();
        let (bytes, count) = pdf_bytes(&d, None, None, false, None, &[], None).unwrap();
        assert_eq!(count, 3);
        let text = pdf::inflated(&bytes);
        assert!(text.contains("/Count 3"), "{text}");
        assert_eq!(text.matches("/Type /Page /").count(), 3, "{text}");
        assert!(
            text.contains("/Outlines") && text.contains("/UseOutlines"),
            "{text}"
        );
        assert!(
            text.contains("(Scene 1)") && text.contains("(Second)") && text.contains("(Third)"),
            "{text}"
        );
        // Each page's MediaBox is its own scene's size, so the pages differ.
        let boxes: Vec<&str> = text
            .match_indices("/MediaBox [0 0 ")
            .map(|(i, _)| &text[i..i + 40])
            .collect();
        assert_eq!(boxes.len(), 3, "{boxes:?}");
        assert_ne!(boxes[0], boxes[2]);
    }
}
