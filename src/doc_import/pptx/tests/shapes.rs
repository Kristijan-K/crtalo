//! Object-tree fixtures (P11–P12): placeholders, styles, groups, connectors, pictures,
//! tables and charts. Coordinates are hand-computed from EMU at 12,700 per point.

use super::super::ir::{Node, Origin, Payload};
use super::super::master;
use super::super::part::PartCache;
use super::super::shapes;
use super::super::transform::apply;
use super::MapSource;

const NS: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
    xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const RT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

const SLIDE: &str = r#"<p:sld NS><p:cSld><p:spTree>
 <p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
   <p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Quarterly review</a:t></a:r></a:p></p:txBody></p:sp>
 <p:sp><p:nvSpPr><p:cNvPr id="3" name="Box"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
   <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="635000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
   <p:style><a:lnRef idx="2"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef>
     <a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style>
   <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>Hello</a:t></a:r></a:p></p:txBody></p:sp>
 <p:grpSp><p:nvGrpSpPr><p:cNvPr id="4" name="Group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
   <p:grpSpPr><a:xfrm><a:off x="1000000" y="1000000"/><a:ext cx="2000000" cy="1000000"/><a:chOff x="0" y="0"/><a:chExt cx="4000000" cy="2000000"/></a:xfrm></p:grpSpPr>
   <p:sp><p:nvSpPr><p:cNvPr id="5" name="Child"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
     <p:spPr><a:xfrm><a:off x="1000000" y="0"/><a:ext cx="1000000" cy="1000000"/></a:xfrm><a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></p:spPr></p:sp>
 </p:grpSp>
 <p:cxnSp><p:nvCxnSpPr><p:cNvPr id="6" name="Arrow"/><p:cNvCxnSpPr><a:stCxn id="3" idx="2"/><a:endCxn id="5" idx="0"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr>
   <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm><a:prstGeom prst="bentConnector3"><a:avLst/></a:prstGeom>
   <a:ln w="19050"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></p:spPr></p:cxnSp>
 <p:pic><p:nvPicPr><p:cNvPr id="7" name="Logo"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
   <p:blipFill><a:blip r:embed="rId5"/><a:srcRect l="10000" r="20000"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
   <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm></p:spPr></p:pic>
 <p:pic><p:nvPicPr><p:cNvPr id="8" name="Missing"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
   <p:blipFill><a:blip r:embed="rId99"/></p:blipFill>
   <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm></p:spPr></p:pic>
 <p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="Table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
   <p:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="1270000"/></p:xfrm>
   <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl>
     <a:tblPr firstRow="1"/><a:tblGrid><a:gridCol w="1270000"/><a:gridCol w="1270000"/></a:tblGrid>
     <a:tr h="635000"><a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Name</a:t></a:r></a:p></a:txBody><a:tcPr><a:solidFill><a:srgbClr val="DDEEFF"/></a:solidFill></a:tcPr></a:tc>
       <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Qty</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr>
     <a:tr h="635000"><a:tc hMerge="1"><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr/></a:p></a:txBody><a:tcPr/></a:tc>
       <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>4</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr>
   </a:tbl></a:graphicData></a:graphic></p:graphicFrame>
 <p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="10" name="Chart"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
   <p:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="1270000"/></p:xfrm>
   <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId6"/></a:graphicData></a:graphic></p:graphicFrame>
 <p:sp><p:nvSpPr><p:cNvPr id="11" name="Secret" hidden="1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
   <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:sp>
 <p:sp><p:nvSpPr><p:cNvPr id="12" name="Freeform"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
   <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm><a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="10" h="10"/></a:pathLst></a:custGeom></p:spPr></p:sp>
</p:spTree></p:cSld></p:sld>"#;

const CHART: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
 <c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>Sales</a:t></a:r></a:p></c:rich></c:tx></c:title>
 <c:plotArea><c:barChart><c:ser><c:idx val="0"/><c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Revenue</c:v></c:pt></c:strCache></c:strRef></c:tx>
  <c:cat><c:strRef><c:f>Sheet1!$A$2:$A$4</c:f><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt><c:pt idx="2"><c:v>Q3</c:v></c:pt></c:strCache></c:strRef></c:cat>
  <c:val><c:numRef><c:f>Sheet1!$B$2:$B$4</c:f><c:numCache><c:ptCount val="3"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="2"><c:v>3.5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>
 </c:barChart></c:plotArea></c:chart></c:chartSpace>"#;

fn rels(items: &[(&str, &str, &str)]) -> String {
    let body: String = items
        .iter()
        .map(|(id, ty, t)| format!("<Relationship Id=\"{id}\" Type=\"{RT}/{ty}\" Target=\"{t}\"/>"))
        .collect();
    format!("<Relationships xmlns=\"{PKG}\">{body}</Relationships>")
}

fn deck() -> MapSource {
    let slide = SLIDE.replace("NS", NS);
    let layout = format!(
        "<p:sldLayout {NS}><p:cSld><p:spTree>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"T\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr>\
         <p:spPr><a:xfrm><a:off x=\"914400\" y=\"457200\"/><a:ext cx=\"10668000\" cy=\"1143000\"/></a:xfrm></p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr/></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld></p:sldLayout>"
    );
    let master = format!(
        "<p:sldMaster {NS}><p:cSld><p:spTree/></p:cSld>\
         <p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
         <p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz=\"4400\" b=\"1\"><a:latin typeface=\"+mj-lt\"/></a:defRPr></a:lvl1pPr></p:titleStyle>\
         <p:bodyStyle><a:lvl1pPr><a:defRPr sz=\"2800\"/></a:lvl1pPr></p:bodyStyle><p:otherStyle/></p:txStyles></p:sldMaster>"
    );
    let theme = String::from(
        "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:themeElements>\
         <a:clrScheme name=\"c\"><a:dk1><a:srgbClr val=\"111111\"/></a:dk1><a:lt1><a:srgbClr val=\"FAFAFA\"/></a:lt1>\
         <a:accent1><a:srgbClr val=\"4472C4\"/></a:accent1></a:clrScheme>\
         <a:fontScheme name=\"f\"><a:majorFont><a:latin typeface=\"Georgia\"/></a:majorFont><a:minorFont><a:latin typeface=\"Arial\"/></a:minorFont></a:fontScheme>\
         </a:themeElements></a:theme>"
    );
    MapSource::default()
        .with("ppt/slides/slide1.xml", slide)
        .with("ppt/slides/_rels/slide1.xml.rels", rels(&[
            ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
            ("rId5", "image", "../media/image1.png"),
            ("rId6", "chart", "../charts/chart1.xml"),
        ]))
        .with("ppt/charts/chart1.xml", CHART)
        .with("ppt/slideLayouts/slideLayout1.xml", layout)
        .with("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]))
        .with("ppt/slideMasters/slideMaster1.xml", master)
        .with("ppt/slideMasters/_rels/slideMaster1.xml.rels", rels(&[("rId1", "theme", "../theme/theme1.xml")]))
        .with("ppt/theme/theme1.xml", theme)
}

fn read() -> (Vec<Node>, Vec<super::super::error::Diag>) {
    let src = deck();
    let mut cache = PartCache::new(&src);
    let ctx = master::resolve(&mut cache, "ppt/slides/slide1.xml").unwrap();
    shapes::walk_slide(&mut cache, "ppt/slides/slide1.xml", &ctx, &[]).unwrap()
}

fn by_key<'a>(nodes: &'a [Node], key: &str) -> &'a Node {
    nodes.iter().find(|n| n.key == key).unwrap_or_else(|| panic!("no node {key}"))
}

fn close(a: (f64, f64), b: (f64, f64)) {
    assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3, "{a:?} != {b:?}");
}

#[test]
fn placeholder_inherits_position_and_title_style() {
    let (nodes, _) = read();
    let title = by_key(&nodes, "0");
    assert_eq!(title.origin, Origin::Slide);
    // Layout title offset 914400 EMU = 72 pt, 457200 EMU = 36 pt.
    close(apply(title.transform, (0.0, 0.0)), (72.0, 36.0));
    let Payload::Shape(s) = &title.payload else { panic!("title is a shape") };
    assert_eq!(s.placeholder.as_deref(), Some("title"));
    let run = &s.text.as_ref().unwrap()[0].runs[0];
    assert_eq!(run.text, "Quarterly review");
    assert_eq!(run.size_pt, Some(44.0), "size comes from the master title style");
    assert!(run.bold);
    assert_eq!(run.family.as_deref(), Some("Georgia"), "+mj-lt resolves to the theme major font");
}

#[test]
fn style_reference_supplies_fill_line_and_font_colour() {
    let (nodes, _) = read();
    let Payload::Shape(s) = &by_key(&nodes, "1").payload else { panic!("box is a shape") };
    assert_eq!(s.fill.unwrap().rgb, [0x44, 0x72, 0xC4], "fillRef accent1 applies when spPr sets no fill");
    let stroke = s.stroke.unwrap();
    assert_eq!(stroke.color.rgb, [0x44, 0x72, 0xC4]);
    assert!((stroke.width_pt - 0.75).abs() < 1e-9, "theme line width is approximated and reported");
    let run = &s.text.as_ref().unwrap()[0].runs[0];
    assert_eq!(run.color.unwrap().rgb, [0xFA, 0xFA, 0xFA], "fontRef lt1 gives the default text colour");
}

#[test]
fn group_child_maps_through_chofff_and_scale() {
    let (nodes, _) = read();
    let group = by_key(&nodes, "2");
    assert_eq!(group.payload, Payload::Group);
    let child = by_key(&nodes, "2.0");
    assert_eq!(child.parent_group.as_deref(), Some("2"));
    // Child origin (1000000,0) in child space scales by 0.5 to (500000,0) in the box, then the
    // group sits at (1000000,1000000) EMU: total (1500000,1000000) EMU = (118.11, 78.74) pt.
    close(apply(child.transform, (0.0, 0.0)), (1_500_000.0 / 12_700.0, 1_000_000.0 / 12_700.0));
    assert_eq!(child.rect.w, 1_000_000.0 / 12_700.0);
    let Payload::Shape(s) = &child.payload else { panic!("ellipse child") };
    assert_eq!(s.preset, "ellipse");
    assert_eq!(s.fill.unwrap().rgb, [0xFF, 0x00, 0x00]);
}

#[test]
fn connector_keeps_both_site_references() {
    let (nodes, _) = read();
    let Payload::Connector { preset, start, end, stroke, .. } = &by_key(&nodes, "3").payload else {
        panic!("connector")
    };
    assert_eq!(preset, "bentConnector3");
    assert_eq!(*start, Some((3, 2)));
    assert_eq!(*end, Some((5, 0)));
    assert!((stroke.unwrap().width_pt - 1.5).abs() < 1e-9, "19050 EMU is 1.5 pt");
}

#[test]
fn picture_resolves_image_part_and_crop_fractions() {
    let (nodes, diags) = read();
    let Payload::Picture { image_part, crop } = &by_key(&nodes, "4").payload else { panic!("picture") };
    assert_eq!(image_part.as_deref(), Some("ppt/media/image1.png"));
    assert_eq!(*crop, [0.10, 0.0, 0.20, 0.0]);
    let Payload::Picture { image_part: missing, .. } = &by_key(&nodes, "5").payload else { panic!("picture") };
    assert_eq!(*missing, None);
    assert!(diags.iter().any(|d| d.code == "missing_image"));
}

#[test]
fn table_keeps_header_fill_and_merge_continuations() {
    let (nodes, _) = read();
    let Payload::Table(grid) = &by_key(&nodes, "6").payload else { panic!("table") };
    assert!(grid.header_row);
    assert_eq!(grid.col_widths_pt, [100.0, 100.0]);
    assert_eq!(grid.rows.len(), 2);
    assert_eq!(grid.rows[0].cells[0].text, "Name");
    assert_eq!(grid.rows[0].cells[0].fill.unwrap().rgb, [0xDD, 0xEE, 0xFF]);
    assert!(grid.rows[1].cells[0].continuation);
    assert_eq!(grid.rows[1].cells[1].text, "4");
    assert_eq!(grid.merged_continuations, 1);
}

#[test]
fn chart_keeps_missing_points_as_none_not_zero() {
    let (nodes, _) = read();
    let Payload::Chart(spec) = &by_key(&nodes, "7").payload else { panic!("chart") };
    assert_eq!(spec.title.as_deref(), Some("Sales"));
    assert_eq!(spec.categories, ["Q1", "Q2", "Q3"]);
    assert_eq!(spec.series[0].name.as_deref(), Some("Revenue"));
    assert_eq!(spec.series[0].values, [Some(1.0), None, Some(3.5)]);
    assert!(spec.source_refs.iter().any(|r| r == "Sheet1!$B$2:$B$4"));
    assert_eq!(spec.unsupported, None);
}

#[test]
fn hidden_shapes_are_marked_not_dropped() {
    let (nodes, _) = read();
    assert!(by_key(&nodes, "8").hidden);
    assert!(!by_key(&nodes, "0").hidden);
}

#[test]
fn custom_geometry_reports_path_count_without_guessing_paths() {
    let (nodes, _) = read();
    let Payload::CustomPath { paths, .. } = &by_key(&nodes, "9").payload else { panic!("custom") };
    assert_eq!(*paths, 1);
}

#[test]
fn keys_are_unique_and_z_follows_traversal() {
    let (nodes, _) = read();
    let mut keys: Vec<&str> = nodes.iter().map(|n| n.key.as_str()).collect();
    let n = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), n, "object keys must be unique within the slide");
    let zs: Vec<u32> = nodes.iter().map(|n| n.z).collect();
    assert!(zs.windows(2).all(|w| w[0] < w[1]), "z strictly follows traversal order");
}

#[test]
fn group_nesting_beyond_the_depth_budget_is_refused() {
    // 130 nested groups exceed the 128-level budget and must fail cleanly, not recurse further.
    let mut body = String::new();
    for _ in 0..130 {
        body.push_str("<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"g\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"10\" cy=\"10\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"10\" cy=\"10\"/></a:xfrm></p:grpSpPr>");
    }
    for _ in 0..130 {
        body.push_str("</p:grpSp>");
    }
    let slide = format!("<p:sld {NS}><p:cSld><p:spTree>{body}</p:spTree></p:cSld></p:sld>");
    let src = deck().with("ppt/slides/slide1.xml", slide);
    let mut cache = PartCache::new(&src);
    let ctx = master::resolve(&mut cache, "ppt/slides/slide1.xml").unwrap();
    let err = shapes::walk_slide(&mut cache, "ppt/slides/slide1.xml", &ctx, &[]).unwrap_err();
    assert!(matches!(err.code, "budget_exceeded" | "malformed_xml"), "got {}", err.code);
}
