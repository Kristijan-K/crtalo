//! Whole-deck round trip (P14): manifest, per-slide IR, notes, labels, default text and page mapping.

use super::super::error::PptxError;
use super::super::ir::{Origin, Payload};
use super::super::package::Deck;
use super::super::part::PartCache;
use super::super::render::{self, Capability, RenderRequest, Unavailable};
use super::super::{open, read_slide};
use super::MapSource;

const NS: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const RT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn rels(items: &[(&str, &str, &str)]) -> String {
    let body: String = items
        .iter()
        .map(|(id, ty, t)| format!("<Relationship Id=\"{id}\" Type=\"{RT}/{ty}\" Target=\"{t}\"/>"))
        .collect();
    format!("<Relationships xmlns=\"{PKG}\">{body}</Relationships>")
}

fn deck_parts() -> MapSource {
    let presentation = format!(
        "<p:presentation {NS}><p:sldMasterIdLst><p:sldMasterId id=\"1\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst><p:sldId id=\"256\" r:id=\"rId3\"/><p:sldId id=\"257\" r:id=\"rId4\"/></p:sldIdLst>\
         <p:sldSz cx=\"12192000\" cy=\"6858000\"/>\
         <p:defaultTextStyle><a:lvl1pPr><a:defRPr sz=\"1800\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill></a:defRPr></a:lvl1pPr></p:defaultTextStyle></p:presentation>"
    );
    let slide1 = format!(
        "<p:sld {NS}><p:cSld><p:spTree>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Title\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr>\
         <p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Quarterly review</a:t></a:r></a:p></p:txBody></p:sp>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Text\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>\
         <p:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"1270000\" cy=\"635000\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Plain box</a:t></a:r></a:p></p:txBody></p:sp>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Autoshape\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>\
         <p:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"1270000\" cy=\"635000\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"000000\"/></a:solidFill></p:spPr>\
         <p:style><a:lnRef idx=\"0\"><a:schemeClr val=\"accent1\"/></a:lnRef><a:fillRef idx=\"0\"><a:schemeClr val=\"accent1\"/></a:fillRef><a:effectRef idx=\"0\"><a:schemeClr val=\"accent1\"/></a:effectRef><a:fontRef idx=\"minor\"><a:schemeClr val=\"lt1\"/></a:fontRef></p:style>\
         <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>On dark</a:t></a:r></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld></p:sld>"
    );
    let slide2 = format!(
        "<p:sld {NS} show=\"0\"><p:cSld><p:spTree>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Body\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>\
         <p:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"1270000\" cy=\"635000\"/></a:xfrm></p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Hidden body</a:t></a:r></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld></p:sld>"
    );
    let notes = format!(
        "<p:notes {NS}><p:cSld><p:spTree>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr>\
         <p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Speaker line 1</a:t></a:r></a:p><a:p><a:r><a:t>Speaker line 2</a:t></a:r></a:p></p:txBody></p:sp>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Slide Number\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"sldNum\" sz=\"quarter\" idx=\"5\"/></p:nvPr></p:nvSpPr>\
         <p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>7</a:t></a:r></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld></p:notes>"
    );
    let layout = format!(
        "<p:sldLayout {NS}><p:cSld><p:spTree/></p:cSld></p:sldLayout>"
    );
    let master = format!(
        "<p:sldMaster {NS}><p:cSld><p:spTree>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Master Title\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr>\
         <p:spPr><a:xfrm><a:off x=\"838200\" y=\"365125\"/><a:ext cx=\"10515600\" cy=\"1325563\"/></a:xfrm></p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr/></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld>\
         <p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
         <p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz=\"4400\"/></a:lvl1pPr></p:titleStyle>\
         <p:bodyStyle><a:lvl1pPr><a:defRPr sz=\"2800\"/></a:lvl1pPr></p:bodyStyle><p:otherStyle/></p:txStyles></p:sldMaster>"
    );
    let theme = String::from(
        "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:themeElements>\
         <a:clrScheme name=\"c\"><a:dk1><a:srgbClr val=\"111111\"/></a:dk1><a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1></a:clrScheme>\
         <a:fontScheme name=\"f\"><a:majorFont><a:latin typeface=\"Georgia\"/></a:majorFont><a:minorFont><a:latin typeface=\"Arial\"/></a:minorFont></a:fontScheme>\
         </a:themeElements></a:theme>"
    );
    MapSource::default()
        .with("_rels/.rels", include_str!("fixtures/root.rels"))
        .with("ppt/presentation.xml", presentation)
        .with("ppt/_rels/presentation.xml.rels", rels(&[
            ("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
            ("rId3", "slide", "slides/slide1.xml"),
            ("rId4", "slide", "slides/slide2.xml"),
        ]))
        .with("ppt/slides/slide1.xml", slide1)
        .with("ppt/slides/_rels/slide1.xml.rels", rels(&[
            ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
            ("rId2", "notesSlide", "../notesSlides/notesSlide1.xml"),
        ]))
        .with("ppt/slides/slide2.xml", slide2)
        .with("ppt/slides/_rels/slide2.xml.rels", rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]))
        .with("ppt/notesSlides/notesSlide1.xml", notes)
        .with("ppt/slideLayouts/slideLayout1.xml", layout)
        .with("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]))
        .with("ppt/slideMasters/slideMaster1.xml", master)
        .with("ppt/slideMasters/_rels/slideMaster1.xml.rels", rels(&[("rId1", "theme", "../theme/theme1.xml")]))
        .with("ppt/theme/theme1.xml", theme)
}

fn manifest() -> (Deck, MapSource) {
    let src = deck_parts();
    let deck = {
        let mut cache = PartCache::new(&src);
        open(&mut cache).unwrap()
    };
    (deck, src)
}

#[test]
fn manifest_lists_slides_in_order_with_hidden_flags() {
    let (deck, _) = manifest();
    assert_eq!(deck.size_emu, [12_192_000, 6_858_000]);
    let view: Vec<(u32, bool)> = deck.slides.iter().map(|s| (s.ordinal, s.hidden)).collect();
    assert_eq!(view, [(1, false), (2, true)]);
}

#[test]
fn visible_slide_has_title_label_notes_and_default_text_size() {
    let (deck, src) = manifest();
    let mut cache = PartCache::new(&src);
    let ir = read_slide(&mut cache, &deck, &deck.slides[0]).unwrap();
    assert_eq!(ir.label, "Quarterly review");
    assert!(!ir.hidden);
    assert_eq!(ir.size_pt, [960.0, 540.0]);
    assert_eq!(ir.notes.as_deref(), Some("Speaker line 1\nSpeaker line 2"), "slide-number placeholder excluded");

    let Payload::Shape(title) = &ir.nodes[0].payload else { panic!("title") };
    assert_eq!(title.text.as_ref().unwrap()[0].runs[0].size_pt, Some(44.0), "title from master title style");

    let Payload::Shape(text_box) = &ir.nodes[1].payload else { panic!("text box") };
    assert_eq!(
        text_box.text.as_ref().unwrap()[0].runs[0].size_pt,
        Some(18.0),
        "text boxes take presentation defaultTextStyle, not master body style"
    );
    assert!(ir.nodes.iter().all(|n| n.origin == Origin::Slide));

    // The autoshape's fontRef (lt1, white) must beat the presentation default colour (tx1, dark).
    let Payload::Shape(autoshape) = &ir.nodes[2].payload else { panic!("autoshape") };
    assert_eq!(autoshape.text.as_ref().unwrap()[0].runs[0].color.unwrap().rgb, [0xFF, 0xFF, 0xFF]);
    // A plain text box has no style reference, so it keeps the default colour.
    assert_eq!(text_box.text.as_ref().unwrap()[0].runs[0].color.unwrap().rgb, [0x11, 0x11, 0x11]);
}

#[test]
fn hidden_slide_keeps_its_ordinal_and_falls_back_to_first_text_line() {
    let (deck, src) = manifest();
    let mut cache = PartCache::new(&src);
    let ir = read_slide(&mut cache, &deck, &deck.slides[1]).unwrap();
    assert!(ir.hidden);
    assert_eq!(ir.ordinal, 2);
    assert_eq!(ir.label, "Hidden body", "no title placeholder: first non-empty text line");
    assert_eq!(ir.notes, None, "no notes slide relationship");
}

#[test]
fn long_notes_are_reported_in_full_not_truncated() {
    let long = "x".repeat(4_001);
    let src = deck_parts().with(
        "ppt/notesSlides/notesSlide1.xml",
        format!(
            "<p:notes {NS}><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"N\"/><p:cNvSpPr/>\
             <p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>\
             <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{long}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:notes>"
        ),
    );
    let mut cache = PartCache::new(&src);
    let deck = open(&mut cache).unwrap();
    let ir = read_slide(&mut cache, &deck, &deck.slides[0]).unwrap();
    assert_eq!(ir.notes.as_deref().map(|n| n.chars().count()), Some(4_001), "never truncated by the reader");
    assert!(ir.diags.iter().any(|d| d.code == "notes_too_long"));
}

#[test]
fn render_mapping_depends_on_whether_hidden_slides_are_exported() {
    let (deck, _) = manifest();
    let req = |ordinal| RenderRequest { ordinal, long_edge_px: 256 };
    // Exporter skips hidden slides: slide 1 is page 0, hidden slide 2 has no page.
    assert_eq!(render::check(Capability::Available, req(1), &deck, false), Ok(0));
    assert_eq!(render::check(Capability::Available, req(2), &deck, false), Err(Unavailable::NotExported));
    // Exporter writes every slide: slide 2 is page 1.
    assert_eq!(render::check(Capability::Available, req(2), &deck, true), Ok(1));
    // No helper: explicit unavailability, never a blank image.
    assert_eq!(render::check(Capability::Missing, req(1), &deck, false), Err(Unavailable::MissingRenderer));
    assert_eq!(Unavailable::MissingRenderer.code(), "missing_renderer");
}

#[test]
fn missing_layout_fails_the_slide_by_name() {
    let src = deck_parts().with("ppt/slides/_rels/slide2.xml.rels", rels(&[]));
    let (deck, _) = manifest();
    let mut cache = PartCache::new(&src);
    let err: PptxError = read_slide(&mut cache, &deck, &deck.slides[1]).unwrap_err();
    assert_eq!(err.code, "dependency_missing");
}
