//! Slide → layout → master → theme chain: colour maps, master decoration flags, text defaults.

use super::super::master;
use super::super::part::PartCache;
use super::{MapSource};

const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

fn rels(items: &[(&str, &str, &str)]) -> String {
    let body: String = items
        .iter()
        .map(|(id, ty, target)| format!("<Relationship Id=\"{id}\" Type=\"{R}/{ty}\" Target=\"{target}\"/>"))
        .collect();
    format!("<Relationships xmlns=\"{PKG}\">{body}</Relationships>")
}

fn chain(slide_root_attrs: &str, slide_override: &str, layout_attrs: &str) -> MapSource {
    let slide = format!(
        "<p:sld xmlns:a=\"{A}\" xmlns:p=\"{P}\" xmlns:r=\"{R}\" {slide_root_attrs}>\
         <p:cSld><p:spTree/></p:cSld>{slide_override}</p:sld>"
    );
    let layout = format!(
        "<p:sldLayout xmlns:a=\"{A}\" xmlns:p=\"{P}\" xmlns:r=\"{R}\" {layout_attrs}>\
         <p:cSld><p:spTree/></p:cSld></p:sldLayout>"
    );
    let master = format!(
        "<p:sldMaster xmlns:a=\"{A}\" xmlns:p=\"{P}\" xmlns:r=\"{R}\">\
         <p:cSld><p:spTree/></p:cSld>\
         <p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" \
         accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
         <p:txStyles>\
           <p:titleStyle><a:lvl1pPr algn=\"ctr\"><a:defRPr sz=\"4400\" b=\"1\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mj-lt\"/></a:defRPr></a:lvl1pPr></p:titleStyle>\
           <p:bodyStyle><a:lvl1pPr><a:defRPr sz=\"2800\"/></a:lvl1pPr></p:bodyStyle>\
           <p:otherStyle><a:lvl1pPr><a:defRPr sz=\"1800\"/></a:lvl1pPr></p:otherStyle>\
         </p:txStyles></p:sldMaster>"
    );
    let theme = format!(
        "<a:theme xmlns:a=\"{A}\"><a:themeElements>\
         <a:clrScheme name=\"c\"><a:dk1><a:srgbClr val=\"111111\"/></a:dk1><a:lt1><a:srgbClr val=\"FAFAFA\"/></a:lt1>\
         <a:dk2><a:srgbClr val=\"222222\"/></a:dk2><a:lt2><a:srgbClr val=\"EEEEEE\"/></a:lt2>\
         <a:accent1><a:srgbClr val=\"4472C4\"/></a:accent1></a:clrScheme>\
         <a:fontScheme name=\"f\"><a:majorFont><a:latin typeface=\"Georgia\"/></a:majorFont>\
         <a:minorFont><a:latin typeface=\"Arial\"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"
    );
    MapSource::default()
        .with("ppt/slides/slide1.xml", slide)
        .with("ppt/slides/_rels/slide1.xml.rels", rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]))
        .with("ppt/slideLayouts/slideLayout1.xml", layout)
        .with("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]))
        .with("ppt/slideMasters/slideMaster1.xml", master)
        .with("ppt/slideMasters/_rels/slideMaster1.xml.rels", rels(&[("rId1", "theme", "../theme/theme1.xml")]))
        .with("ppt/theme/theme1.xml", theme)
}

#[test]
fn inherits_theme_fonts_colours_and_master_text_defaults() {
    let src = chain("", "", "");
    let mut cache = PartCache::new(&src);
    let ctx = master::resolve(&mut cache, "ppt/slides/slide1.xml").unwrap();
    assert_eq!(ctx.master_part, "ppt/slideMasters/slideMaster1.xml");
    assert_eq!(ctx.layout_part.as_deref(), Some("ppt/slideLayouts/slideLayout1.xml"));
    assert_eq!(ctx.theme.major_latin.as_deref(), Some("Georgia"));
    assert_eq!(ctx.theme.minor_latin.as_deref(), Some("Arial"));
    // Master maps tx1 → dk1 → 111111.
    assert_eq!(ctx.scheme.slot("tx1"), Some([0x11, 0x11, 0x11]));
    let title = &ctx.text_styles.title[0];
    assert_eq!(title.size_pt, Some(44.0));
    assert_eq!(title.bold, Some(true));
    assert_eq!(title.latin.as_deref(), Some("+mj-lt"));
    assert_eq!(title.align.as_deref(), Some("ctr"));
    assert_eq!(title.color.unwrap().rgb, [0x11, 0x11, 0x11], "schemeClr in txStyles resolves via the colour map");
    assert_eq!(ctx.text_styles.body[0].size_pt, Some(28.0));
    assert_eq!(ctx.text_styles.other[0].size_pt, Some(18.0));
    assert!(ctx.show_master_shapes && ctx.show_layout_shapes);
}

#[test]
fn slide_override_colour_mapping_replaces_master_map() {
    let over = "<p:clrMapOvr><a:overrideClrMapping xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" bg1=\"dk1\" tx1=\"lt1\" bg2=\"dk2\" tx2=\"lt2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/></p:clrMapOvr>";
    let src = chain("", over, "");
    let mut cache = PartCache::new(&src);
    let ctx = master::resolve(&mut cache, "ppt/slides/slide1.xml").unwrap();
    assert_eq!(ctx.scheme.slot("tx1"), Some([0xFA, 0xFA, 0xFA]), "override maps tx1 to lt1");
}

#[test]
fn show_master_sp_flags_are_gated_by_layout_and_slide() {
    let slide_hides = chain("showMasterSp=\"0\"", "", "");
    let mut cache = PartCache::new(&slide_hides);
    let ctx = master::resolve(&mut cache, "ppt/slides/slide1.xml").unwrap();
    assert!(!ctx.show_master_shapes && !ctx.show_layout_shapes);

    let layout_hides = chain("", "", "showMasterSp=\"0\"");
    let mut cache = PartCache::new(&layout_hides);
    let ctx = master::resolve(&mut cache, "ppt/slides/slide1.xml").unwrap();
    assert!(!ctx.show_master_shapes, "layout hides master decoration");
    assert!(ctx.show_layout_shapes);
}

#[test]
fn slide_without_layout_is_a_dependency_failure() {
    let src = MapSource::default().with("ppt/slides/slide1.xml", "<p:sld xmlns:p=\"x\"/>");
    let mut cache = PartCache::new(&src);
    assert_eq!(master::resolve(&mut cache, "ppt/slides/slide1.xml").unwrap_err().code, "dependency_missing");
}
