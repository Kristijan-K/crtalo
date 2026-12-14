use super::*;
use crate::app::AppState;
use crate::assets::{self, Assets, Picture};
use crate::scene::{Document, Element, ImageData};
use base64::Engine;

/// A well-formed asset name for an SVG, which validation accepts.
fn svg_asset() -> String {
    format!("sha256-{}.svg", "0".repeat(64))
}

fn swap(from: &str, to: &str) -> ColorSwap {
    ColorSwap {
        from: from.into(),
        to: to.into(),
        name: None,
    }
}

fn svg(body: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 200 100'>{body}</svg>"
    )
}

fn has(list: &[String], hex: &str) -> bool {
    list.iter().any(|c| c == hex)
}

#[test]
fn attribute_fill_and_stroke_are_read_lowercase() {
    let found = colors(&svg(
        "<rect fill='#FF0000' stroke='blue' width='10' height='10'/>",
    ));
    assert!(has(&found, "#ff0000"), "{found:?}");
    assert!(has(&found, "#0000ff"), "{found:?}");
}

#[test]
fn style_attributes_and_style_sheets_are_read() {
    let found = colors(&svg(
        "<style>.a { fill: #123456 } #abc { fill: #654321 }</style>\
         <rect class='a' style='stroke:#00ff00;fill:none' width='10' height='10'/>",
    ));
    assert!(has(&found, "#00ff00"), "style attribute: {found:?}");
    assert!(has(&found, "#123456"), "style sheet: {found:?}");
    assert!(
        has(&found, "#654321"),
        "declaration after a selector: {found:?}"
    );
    assert!(
        !has(&found, "#aabbcc"),
        "a selector is not a colour: {found:?}"
    );
}

#[test]
fn short_hex_and_rgb_forms_are_normalised() {
    let found = colors(&svg(
        "<rect fill='#abc' stroke='rgb(10, 20, 30)' width='10' height='10'/>\
         <circle fill='rgb(100%, 0%, 0%)' r='5'/>",
    ));
    assert!(has(&found, "#aabbcc"), "{found:?}");
    assert!(has(&found, "#0a141e"), "{found:?}");
    assert!(has(&found, "#ff0000"), "{found:?}");
}

#[test]
fn named_colours_include_the_basic_sixteen() {
    let basic = [
        ("black", "#000000"),
        ("silver", "#c0c0c0"),
        ("gray", "#808080"),
        ("white", "#ffffff"),
        ("maroon", "#800000"),
        ("red", "#ff0000"),
        ("purple", "#800080"),
        ("fuchsia", "#ff00ff"),
        ("green", "#008000"),
        ("lime", "#00ff00"),
        ("olive", "#808000"),
        ("yellow", "#ffff00"),
        ("navy", "#000080"),
        ("blue", "#0000ff"),
        ("teal", "#008080"),
        ("aqua", "#00ffff"),
        ("orange", "#ffa500"),
        ("brown", "#a52a2a"),
    ];
    for (name, hex) in basic {
        let found = colors(&svg(&format!("<rect fill='{name}' width='1' height='1'/>")));
        assert!(has(&found, hex), "{name} is {hex}: {found:?}");
    }
}

#[test]
fn current_colour_resolves_to_the_nearest_colour_attribute() {
    let inside = colors(&svg(
        "<g color='#336699'><rect fill='currentColor' width='1' height='1'/></g>",
    ));
    assert!(has(&inside, "#336699"), "{inside:?}");
    assert!(!has(&inside, "#000000"), "{inside:?}");
    let bare = colors(&svg("<rect fill='currentColor' width='1' height='1'/>"));
    assert_eq!(bare, vec!["#000000".to_string()], "no colour means black");
}

#[test]
fn a_shape_with_no_fill_is_counted_as_black() {
    let found = colors(&svg("<rect width='10' height='10'/>"));
    assert_eq!(found, vec!["#000000".to_string()]);
    let filled = colors(&svg(
        "<rect width='10' height='10' fill='#ff0000'/><path d='M0 0' fill='#ff0000'/>",
    ));
    assert!(!has(&filled, "#000000"), "{filled:?}");
    let none = colors(
        "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9' fill='none'>\
         <rect width='4' height='4'/></svg>",
    );
    assert!(!has(&none, "#000000"), "fill none on the root: {none:?}");
    let inherited = colors(
        "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9' fill='#00ff00'>\
         <rect width='4' height='4'/></svg>",
    );
    assert!(!has(&inherited, "#000000"), "inherited fill: {inherited:?}");
}

#[test]
fn none_transparent_references_and_text_content_are_not_colours() {
    let found = colors(&svg(
        "<rect fill='none' stroke='transparent' width='1' height='1'/>\
         <rect fill='url(#red)' width='1' height='1'/>\
         <text fill='none'>red</text>",
    ));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn colours_are_most_used_first_and_capped() {
    let mut body = String::from("<rect fill='#aaaaaa' width='1' height='1'/>");
    for i in 0..40u32 {
        body.push_str(&format!(
            "<rect fill='#{:06x}' width='1' height='1'/>",
            i * 4096 + 1
        ));
    }
    body.push_str(
        "<rect fill='#aaaaaa' width='1' height='1'/><rect fill='#aaaaaa' width='1' height='1'/>",
    );
    let found = colors(&svg(&body));
    assert_eq!(found.len(), MAX_COLORS);
    assert_eq!(found[0], "#aaaaaa", "the most used colour leads");
}

#[test]
fn unparseable_text_has_no_colours() {
    assert!(colors("<svg><rect").is_empty());
}

#[test]
fn recolor_swaps_every_colour_form_and_keeps_the_svg_valid() {
    let source = svg("<style>.a { fill: #FF0000 }</style>\
         <rect class='a' width='10' height='10' fill='#ff0000'/>\
         <rect x='20' width='10' height='10' style='stroke:red;fill:none'/>\
         <rect x='40' width='10' height='10' stroke='rgb(255, 0, 0)'/>");
    let out = recolor(&source, &[swap("#ff0000", "#0000ff")]);
    let found = colors(&out);
    assert!(has(&found, "#0000ff"), "{found:?}");
    assert!(!has(&found, "#ff0000"), "{found:?}");
    assert!(!out.contains("stroke:red"), "{out}");
    assert!(!out.contains("rgb(255"), "{out}");
    assert!(
        matches!(assets::sniff(out.as_bytes()), Ok(("svg", _))),
        "the recoloured picture still passes the SVG checks"
    );
}

#[test]
fn recolor_leaves_selectors_ids_references_and_text_alone() {
    let source = svg(
        "<defs><linearGradient id='red'><stop stop-color='red'/></linearGradient></defs>\
         <style>#ff0000 { fill: red }</style>\
         <rect fill='url(#red)' width='10' height='10'/>\
         <text x='30' y='20' fill='red'>red</text>",
    );
    let out = recolor(&source, &[swap("#ff0000", "#0000ff")]);
    assert!(out.contains("id='red'"), "{out}");
    assert!(out.contains("url(#red)"), "{out}");
    assert!(out.contains("#ff0000 {"), "the selector stays: {out}");
    assert!(out.contains(">red</text>"), "the text stays: {out}");
    assert!(out.contains("stop-color='#0000ff'"), "{out}");
    assert!(out.contains("fill='#0000ff'>red</text>"), "{out}");
    assert!(out.contains("{ fill: #0000ff }"), "{out}");
}

#[test]
fn swapping_black_sets_the_root_fill_and_colour_for_shapes_that_rely_on_the_default() {
    let source = svg("<rect width='10' height='10'/><g fill='currentColor'><circle r='3'/></g>");
    let out = recolor(&source, &[swap("#000000", "#ff0000")]);
    assert!(out.contains("fill=\"#ff0000\""), "{out}");
    assert!(out.contains("color=\"#ff0000\""), "{out}");
    assert!(out.contains("currentColor"), "{out}");
    let found = colors(&out);
    assert!(has(&found, "#ff0000"), "{found:?}");
    assert!(!has(&found, "#000000"), "{found:?}");
}

#[test]
fn a_root_that_already_sets_its_fill_keeps_it() {
    let source = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9' fill='#00ff00'>\
                  <rect width='4' height='4'/></svg>";
    let out = recolor(source, &[swap("#000000", "#ff0000")]);
    assert_eq!(out, source, "nothing is black, so nothing changes");
}

#[test]
fn a_swap_that_is_not_a_colour_is_ignored() {
    let source = svg("<rect fill='#ff0000' width='1' height='1'/>");
    assert_eq!(
        recolor(&source, &[swap("#ff0000", "red\" onload=\"x")]),
        source
    );
    assert_eq!(recolor(&source, &[swap("red", "#0000ff")]), source);
    assert_eq!(recolor(&source, &[]), source);
}

#[test]
fn a_swap_to_transparent_writes_transparent() {
    let out = recolor(
        &svg("<rect fill='#ff0000' width='1' height='1'/>"),
        &[swap("#ff0000", "transparent")],
    );
    assert!(out.contains("fill='transparent'"), "{out}");
}

#[test]
fn short_and_upper_case_forms_match_their_swap() {
    let out = recolor(
        &svg("<rect fill='#FFF' width='1' height='1'/><rect fill='white' width='1' height='1'/>"),
        &[swap("#ffffff", "#000000")],
    );
    assert!(!out.contains("#FFF"), "{out}");
    assert!(!out.contains("white"), "{out}");
}

#[test]
fn picture_bytes_recolours_only_a_swapped_svg() {
    let raw = svg("<rect fill='#ff0000' width='1' height='1'/>").into_bytes();
    let mut data = ImageData {
        asset: svg_asset(),
        natural: [200.0, 100.0],
        ..ImageData::default()
    };
    assert_eq!(
        picture_bytes(&data, raw.clone()),
        raw,
        "no swaps, no change"
    );
    data.colors = vec![swap("#ff0000", "#0000ff")];
    let out = String::from_utf8(picture_bytes(&data, raw.clone())).unwrap();
    assert!(out.contains("#0000ff"), "{out}");
    data.asset = format!("sha256-{}.png", "0".repeat(64));
    assert_eq!(
        picture_bytes(&data, raw.clone()),
        raw,
        "a raster is not recoloured"
    );
}

#[test]
fn the_colour_key_ignores_order_and_names_but_not_the_colours() {
    let a = [swap("#ff0000", "#0000ff"), swap("#00ff00", "#ffffff")];
    let b = [swap("#00ff00", "#FFFFFF"), swap("#FF0000", "#0000ff")];
    assert_eq!(colour_key(&a), colour_key(&b));
    let c = [swap("#ff0000", "#00ff00")];
    assert_ne!(colour_key(&a), colour_key(&c));
    assert_ne!(colour_key(&[]), colour_key(&c));
}

#[test]
fn colour_swaps_round_trip_through_json_and_are_only_for_svgs() {
    let mut picture = Element::new("image", 0.0, 0.0);
    picture.id = "pic".into();
    picture.image = Some(ImageData {
        asset: svg_asset(),
        natural: [200.0, 100.0],
        colors: vec![ColorSwap {
            from: "#ff0000".into(),
            to: "#0000ff".into(),
            name: Some("accent".into()),
        }],
        ..ImageData::default()
    });
    let text = serde_json::to_string(&picture).unwrap();
    assert!(text.contains("\"colors\""), "{text}");
    let back: Element = serde_json::from_str(&text).unwrap();
    assert_eq!(back.image, picture.image);
    let plain = serde_json::to_string(&Element::new("rect", 0.0, 0.0)).unwrap();
    assert!(!plain.contains("colors"), "an empty map is not written");

    let mut doc = Document::default();
    doc.elements.push(picture.clone());
    doc.validate().expect("a swap on an SVG is valid");
    for bad in [
        ColorSwap {
            from: "red".into(),
            ..swap("", "#0000ff")
        },
        swap("#ff0000", "auto"),
        swap("#ff0000", "not a colour"),
    ] {
        let mut broken = doc.clone();
        broken.elements[0].image.as_mut().unwrap().colors = vec![bad.clone()];
        assert!(broken.validate().is_err(), "{bad:?} is refused");
    }
    let mut raster = doc.clone();
    let data = raster.elements[0].image.as_mut().unwrap();
    data.asset = format!("sha256-{}.png", "0".repeat(64));
    assert!(raster.validate().is_err(), "a swap on a raster is refused");
}

/// A folder holding one SVG picture, which is kept until the test ends.
struct Folder(std::path::PathBuf);

impl Folder {
    fn with(svg_text: &str) -> (Self, String) {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-svg-colors-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let assets = Assets::at(dir.clone());
        let name = assets.add_bytes(svg_text.as_bytes()).unwrap().name;
        (Self(dir), name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn red_square() -> String {
    svg("<rect width='200' height='100' fill='#ff0000'/>")
}

#[test]
fn pictures_are_cached_per_colour_map_and_size() {
    let (dir, name) = Folder::with(&red_square());
    let assets = Assets::at(dir.0.clone()).blocking();
    let plain = assets.picture_as(&name, &[], 512);
    let swapped = assets.picture_as(&name, &[swap("#ff0000", "#0000ff")], 512);
    let (Picture::Ready(plain), Picture::Ready(swapped)) = (plain, swapped) else {
        panic!("both pictures load");
    };
    assert_ne!(
        plain.id(),
        swapped.id(),
        "different colours are different pictures"
    );
    let again = assets.picture_as(&name, &[swap("#ff0000", "#0000ff")], 512);
    let Picture::Ready(again) = again else {
        panic!("the swapped picture is cached");
    };
    assert_eq!(
        again.id(),
        swapped.id(),
        "the same colours share one decode"
    );
    let larger = assets.picture_as(&name, &[], 1024);
    let Picture::Ready(larger) = larger else {
        panic!("a larger size loads");
    };
    assert_eq!(larger.size().map(|s| s[0].max(s[1])), Some(1024));
    assert_eq!(plain.size().map(|s| s[0].max(s[1])), Some(512));
}

#[test]
fn svg_sizes_are_power_of_two_buckets_from_256_to_4096() {
    assert_eq!(assets::svg_pixels(1.0), 256);
    assert_eq!(assets::svg_pixels(256.0), 256);
    assert_eq!(assets::svg_pixels(300.0), 512);
    assert_eq!(assets::svg_pixels(513.0), 1024);
    assert_eq!(assets::svg_pixels(3000.0), 4096);
    assert_eq!(assets::svg_pixels(1e9), 4096);
    assert_eq!(assets::svg_pixels(f32::NAN), 256);
}

#[test]
fn an_exported_svg_carries_the_swapped_colour_not_the_original() {
    let (dir, name) = Folder::with(&red_square());
    let mut e = Element::new("image", 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (0.0, 0.0, 200.0, 100.0);
    e.id = "pic".into();
    e.image = Some(ImageData {
        asset: name,
        natural: [200.0, 100.0],
        colors: vec![swap("#ff0000", "#0000ff")],
        ..ImageData::default()
    });
    let mut doc = Document::default();
    doc.elements.push(e);
    let folders = [dir.0.clone()];
    let viewport = crate::scene::Viewport::default();
    let out = crate::export::svg(
        &doc,
        &crate::export::Options {
            viewport: &viewport,
            size: [400.0, 300.0],
            dark: false,
            paper: Some("#ffffff"),
            only: None,
            assets: &folders,
            mine: None,
        },
    );
    let encoded = out
        .split("base64,")
        .nth(1)
        .and_then(|rest| rest.split(['\'', '"']).next())
        .expect("the picture is embedded");
    let embedded = String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap(),
    )
    .unwrap();
    assert!(embedded.contains("#0000ff"), "{embedded}");
    assert!(!embedded.contains("#ff0000"), "{embedded}");
}

#[test]
fn convert_to_shapes_replaces_the_picture_with_grouped_shapes_in_its_box() {
    let source = svg("<rect x='0' y='0' width='100' height='50' fill='#ff0000'/>\
         <rect x='100' y='50' width='100' height='50' fill='#00ff00'/>");
    let (dir, name) = Folder::with(&source);
    let mut s = crate::app::tests::state();
    s.assets = Assets::at(dir.0.clone()).blocking();
    let mut picture = Element::new("image", 0.0, 0.0);
    (picture.x, picture.y, picture.w, picture.h) = (40.0, 30.0, 400.0, 200.0);
    picture.id = "pic".into();
    picture.image = Some(ImageData {
        asset: name,
        natural: [200.0, 100.0],
        colors: vec![swap("#ff0000", "#0000ff")],
        ..ImageData::default()
    });
    s.store.document.elements.push(picture);
    s.selected = vec!["pic".into()];

    assert!(s.convert_selected_svg(), "the picture converts");
    let doc = &s.store.document;
    assert!(
        doc.elements.iter().all(|e| e.image.is_none()),
        "the picture is gone"
    );
    let shapes: Vec<&Element> = doc.elements.iter().collect();
    assert!(
        shapes.len() >= 2,
        "each rectangle becomes a shape: {}",
        shapes.len()
    );
    let group = shapes[0].group.clone().expect("grouped");
    for e in &shapes {
        assert_eq!(e.group.as_deref(), Some(group.as_str()));
        assert!(
            e.x >= 40.0 - 0.5 && e.x + e.w <= 440.5,
            "x in the box: {}",
            e.x
        );
        assert!(
            e.y >= 30.0 - 0.5 && e.y + e.h <= 230.5,
            "y in the box: {}",
            e.y
        );
    }
    assert!(
        shapes
            .iter()
            .any(|e| e.style.fill.eq_ignore_ascii_case("#0000ff")),
        "the swapped colour is on the shapes"
    );
    assert_eq!(
        s.selected.len(),
        shapes.len(),
        "the new shapes are selected"
    );

    s.undo(false);
    assert!(
        s.store.document.elements.iter().any(|e| e.id == "pic"),
        "one undo puts the picture back"
    );
}

#[test]
fn a_colour_swap_is_one_undo_step_and_reset_clears_them() {
    let (dir, name) = Folder::with(&red_square());
    let mut s = crate::app::tests::state();
    s.assets = Assets::at(dir.0.clone()).blocking();
    let mut picture = Element::new("image", 0.0, 0.0);
    (picture.x, picture.y, picture.w, picture.h) = (0.0, 0.0, 200.0, 100.0);
    picture.id = "pic".into();
    picture.image = Some(ImageData {
        asset: name,
        natural: [200.0, 100.0],
        ..ImageData::default()
    });
    s.store.document.elements.push(picture);
    s.selected = vec!["pic".into()];
    assert_eq!(s.svg_source_colours(), vec!["#ff0000".to_string()]);

    s.select_svg_colour("#ff0000");
    s.set_svg_colour("#ff0000", "#0000ff");
    let swaps = |s: &AppState| {
        s.store.document.elements[0]
            .image
            .as_ref()
            .unwrap()
            .colors
            .clone()
    };
    assert_eq!(swaps(&s), vec![swap("#ff0000", "#0000ff")]);
    s.undo(false);
    assert!(swaps(&s).is_empty(), "the swap is one undo step");

    s.set_svg_colour("#ff0000", "#0000ff");
    s.set_svg_colour("#ff0000", "#ff0000");
    assert!(
        swaps(&s).is_empty(),
        "back at the file's colour, the swap is dropped"
    );
    s.set_svg_colour("#ff0000", "#00ff00");
    s.reset_svg_colours();
    assert!(swaps(&s).is_empty(), "reset clears the swaps");
}

#[test]
fn the_inspector_offers_colours_and_convert_only_for_an_svg_picture() {
    use crate::app::tests::rt_for;
    let (dir, name) = Folder::with(&red_square());
    let mut s = crate::app::tests::state();
    s.assets = Assets::at(dir.0.clone()).blocking();
    let mut picture = Element::new("image", 0.0, 0.0);
    (picture.x, picture.y, picture.w, picture.h) = (0.0, 0.0, 200.0, 100.0);
    picture.id = "pic".into();
    picture.image = Some(ImageData {
        asset: name,
        natural: [200.0, 100.0],
        ..ImageData::default()
    });
    s.store.document.elements.push(picture);
    s.selected = vec!["pic".into()];
    let rt = rt_for(s);
    let keys: Vec<String> = rt.elements().iter().filter_map(|e| e.key.clone()).collect();
    assert!(
        keys.iter().any(|k| k == "svg-colour-ff0000"),
        "a swatch per colour"
    );
    assert!(keys.iter().any(|k| k == "svg-convert-shapes"));
    assert!(
        !keys.iter().any(|k| k == "svg-colours-reset"),
        "nothing to reset yet"
    );
}

/// The colour text a recoloured SVG holds for one element's `fill`, as written.
fn fill_of(out: &str, id: &str) -> String {
    let tag = out
        .split('<')
        .find(|t| t.contains(&format!("id='{id}'")))
        .unwrap_or_else(|| panic!("no element {id}: {out}"));
    tag.split("fill='")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .unwrap_or_else(|| panic!("no fill on {id}: {out}"))
        .to_owned()
}

#[test]
fn alpha_colours_are_read_as_their_opaque_hue() {
    let found = colors(&svg("<rect fill='#ff000080' width='1' height='1'/>\
         <rect fill='#f008' width='1' height='1'/>\
         <rect fill='rgba(0,0,255,.5)' width='1' height='1'/>\
         <rect fill='rgb(0 255 0 / 50%)' width='1' height='1'/>\
         <rect fill='hsla(0, 100%, 50%, .5)' width='1' height='1'/>\
         <rect fill='#00ffff' width='1' height='1'/>"));
    for hex in ["#ff0000", "#0000ff", "#00ff00", "#00ffff"] {
        assert!(has(&found, hex), "{hex}: {found:?}");
    }
    assert_eq!(found.len(), 4, "one swatch per hue: {found:?}");
}

#[test]
fn alpha_is_kept_when_a_colour_is_swapped() {
    let source = svg("<rect id='a' fill='#ff000080' width='1' height='1'/>\
         <rect id='b' fill='#f008' width='1' height='1'/>\
         <rect id='c' fill='rgba(255,0,0,.5)' width='1' height='1'/>\
         <rect id='d' fill='rgb(255 0 0 / 50%)' width='1' height='1'/>\
         <rect id='e' fill='hsla(0, 100%, 50%, .5)' width='1' height='1'/>");
    let out = recolor(&source, &[swap("#ff0000", "#00ff00")]);
    assert_eq!(fill_of(&out, "a"), "#00ff0080", "{out}");
    assert_eq!(fill_of(&out, "b"), "#00ff0088", "{out}");
    assert_eq!(fill_of(&out, "c"), "rgba(0, 255, 0, 0.5)", "{out}");
    assert_eq!(fill_of(&out, "d"), "rgba(0, 255, 0, 0.5)", "{out}");
    assert_eq!(fill_of(&out, "e"), "rgba(0, 255, 0, 0.5)", "{out}");
    let found = colors(&out);
    assert!(
        has(&found, "#00ff00") && !has(&found, "#ff0000"),
        "{found:?}"
    );
    assert!(
        matches!(assets::sniff(out.as_bytes()), Ok(("svg", _))),
        "the recoloured picture still passes the SVG checks"
    );
}

#[test]
fn an_opaque_colour_takes_the_alpha_of_an_alpha_swap_target() {
    let out = recolor(
        &svg("<rect id='a' fill='#ff0000' width='1' height='1'/>"),
        &[swap("#ff0000", "#00ff0080")],
    );
    assert_eq!(fill_of(&out, "a"), "#00ff0080", "{out}");
    let short = recolor(
        &svg("<rect id='a' fill='#ff0000' width='1' height='1'/>"),
        &[swap("#ff0000", "#0f08")],
    );
    assert_eq!(fill_of(&short, "a"), "#00ff0088", "{short}");
}

#[test]
fn a_file_alpha_wins_over_the_alpha_of_the_swap_target() {
    let out = recolor(
        &svg("<rect id='a' fill='#ff000080' width='1' height='1'/>"),
        &[swap("#ff0000", "#00ff00cc")],
    );
    assert_eq!(fill_of(&out, "a"), "#00ff0080", "{out}");
}

#[test]
fn a_swap_to_an_alpha_colour_also_sets_the_root_for_black() {
    let out = recolor(
        &svg("<rect width='10' height='10'/>"),
        &[swap("#000000", "#ff000080")],
    );
    assert!(out.contains("fill=\"#ff000080\""), "{out}");
}

#[test]
fn hsl_colours_convert_to_their_channels() {
    let found = colors(&svg("<rect fill='hsl(0 100% 50%)' width='1' height='1'/>\
         <rect fill='hsl(240, 100%, 50%)' width='1' height='1'/>\
         <rect fill='hsl(60, 100%, 50%)' width='1' height='1'/>\
         <rect fill='hsl(120, 100%, 25%)' width='1' height='1'/>\
         <rect fill='hsl(-120deg, 100%, 50%)' width='1' height='1'/>\
         <rect fill='hsl(0, 0%, 50%)' width='1' height='1'/>\
         <rect fill='hsl(1turn, 100%, 50%)' width='1' height='1'/>"));
    for hex in ["#ff0000", "#0000ff", "#ffff00", "#008000", "#808080"] {
        assert!(has(&found, hex), "{hex}: {found:?}");
    }
    assert!(
        !found.iter().any(|c| c == "#00ff00"),
        "a turn unit is not read, so it is left alone: {found:?}"
    );
}

#[test]
fn the_named_colours_are_the_full_css_list() {
    assert_eq!(NAMED.len(), 148, "CSS Color Module 4 names");
    let unique: std::collections::HashSet<&str> = NAMED.iter().map(|(n, _)| *n).collect();
    assert_eq!(unique.len(), NAMED.len(), "no name is listed twice");
    for (name, hex) in [
        ("rebeccapurple", "#663399"),
        ("papayawhip", "#ffefd5"),
        ("lightgoldenrodyellow", "#fafad2"),
        ("darkslategrey", "#2f4f4f"),
        ("lightslategray", "#778899"),
        ("aliceblue", "#f0f8ff"),
        ("yellowgreen", "#9acd32"),
    ] {
        assert_eq!(named(name).as_deref(), Some(hex), "{name}");
        let found = colors(&svg(&format!("<rect fill='{name}' width='1' height='1'/>")));
        assert!(has(&found, hex), "{name} is read: {found:?}");
    }
    assert!(named("transparent").is_none(), "transparent is a keyword");
}

#[test]
fn names_do_not_match_inside_other_words_or_references() {
    let source = svg("<rect id='redbox' fill='none' width='1' height='1'/>\
         <rect fill='url(#tan)' width='1' height='1'/>\
         <rect fill='#red' width='1' height='1'/>\
         <rect fill='tan()' width='1' height='1'/>\
         <rect fill='redbox' width='1' height='1'/>");
    assert!(colors(&source).is_empty(), "{:?}", colors(&source));
    let out = recolor(
        &source,
        &[swap("#d2b48c", "#0000ff"), swap("#ff0000", "#00ff00")],
    );
    assert_eq!(out, source, "nothing here is a colour");
}

#[test]
fn a_recoloured_alpha_colour_is_drawn_with_its_transparency() {
    for (source, expect) in [
        ("#ff000080", "#00ff0080"),
        ("rgba(255,0,0,.5)", "rgba(0, 255, 0, 0.5)"),
    ] {
        let text = svg(&format!("<rect width='200' height='100' fill='{source}'/>"));
        let out = recolor(&text, &[swap("#ff0000", "#00ff00")]);
        assert!(out.contains(expect), "{out}");
        assert!(
            matches!(assets::sniff(out.as_bytes()), Ok(("svg", _))),
            "{out}"
        );
        let (w, h, rgba) = rune::image::svg_rgba(out.as_bytes(), 256).expect("it renders");
        let at = ((h / 2) * w + w / 2) as usize * 4;
        let px = &rgba[at..at + 4];
        assert!(px[0] <= 4 && px[2] <= 4, "green, not red or blue: {px:?}");
        assert!(px[1] >= 250, "green: {px:?}");
        assert!(
            (124..=132).contains(&px[3]),
            "half transparent, as the file says: {px:?}"
        );
    }
}
