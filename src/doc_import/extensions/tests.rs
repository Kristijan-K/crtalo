//! Real fixtures for §11 X41–X50: one successful and one adversarial case per reader.

use super::*;
use base64::Engine;
use std::collections::{HashMap, HashSet};

const PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn png() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(PNG_B64)
        .expect("valid test PNG")
}

struct MemParts(HashMap<String, Vec<u8>>);

impl PartLookup for MemParts {
    fn part(&self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, ReadError> {
        match self.0.get(name) {
            None => Ok(None),
            Some(bytes) if bytes.len() > max_bytes => {
                Err(ReadError::new("part_too_large", "test part is too large"))
            }
            Some(bytes) => Ok(Some(bytes.clone())),
        }
    }
}

fn parts(items: Vec<(&str, Vec<u8>)>) -> MemParts {
    MemParts(items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn bytes(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn opts() -> Options {
    Options::default()
}

fn validate_units(units: &[ReadUnit]) {
    assert!(!units.is_empty());
    assert!(units.len() <= MAX_UNITS);
    let mut keys = HashSet::new();
    for unit in units {
        assert!(
            keys.insert(unit.key.clone()),
            "duplicate unit key {}",
            unit.key
        );
        assert!(!unit.key.is_empty() && unit.key.len() <= 256);
        assert!(unit.ordinal >= 1);
        assert!(unit.name.len() <= 200);
        if let Some(notes) = &unit.notes {
            assert!(notes.chars().count() <= 4_000);
        }
        let mut doc = crate::scene::Document::default();
        doc.elements = unit.elements.clone();
        doc.validate()
            .unwrap_or_else(|e| panic!("unit {} elements invalid: {e}", unit.key));
        for asset in &unit.assets {
            assert!(crate::scene::valid_asset(&asset.name));
            assert!(!asset.bytes.is_empty());
            assert!(asset.natural[0] >= 1.0 && asset.natural[1] >= 1.0);
        }
        for element in &unit.elements {
            if let Some(image) = &element.image {
                assert!(
                    unit.assets.iter().any(|a| a.name == image.asset),
                    "image {} has no staged asset in unit {}",
                    image.asset,
                    unit.key
                );
            }
        }
    }
}

fn warning_codes(unit: &ReadUnit) -> Vec<&'static str> {
    unit.warnings.iter().map(|w| w.code).collect()
}

fn find_kind<'a>(unit: &'a ReadUnit, kind: &str) -> Vec<&'a crate::scene::Element> {
    unit.elements.iter().filter(|e| e.kind == kind).collect()
}

// ---------------------------------------------------------------------------
// X41 draw.io
// ---------------------------------------------------------------------------

#[test]
fn x41_drawio_tabs_nested_coordinates_html_labels_and_bound_edges() {
    let xml = r##"<mxfile>
      <diagram id="t1" name="One">
        <mxGraphModel>
          <root>
            <mxCell id="0"/>
            <mxCell id="1" parent="0"/>
            <mxCell id="a" value="&lt;b&gt;Hi&lt;script&gt;alert(1)&lt;/script&gt;&lt;/b&gt;" style="rounded=1;html=1;fillColor=#dae8fc;strokeColor=#6c8ebf;" vertex="1" parent="1">
              <mxGeometry x="10" y="20" width="100" height="40" as="geometry"/>
            </mxCell>
            <mxCell id="b" value="B" style="shape=ellipse;fillColor=#d5e8d4;" vertex="1" parent="1">
              <mxGeometry x="200" y="20" width="80" height="40" as="geometry"/>
            </mxCell>
            <mxCell id="e" style="edgeStyle=orthogonalEdgeStyle;endArrow=classic;dashed=1;" edge="1" parent="1" source="a" target="b">
              <mxGeometry relative="1" as="geometry"><Array as="points"><mxPoint x="160" y="100"/></Array></mxGeometry>
            </mxCell>
          </root>
        </mxGraphModel>
      </diagram>
      <diagram id="t2" name="Two">
        <mxGraphModel>
          <root>
            <mxCell id="0"/>
            <mxCell id="1" parent="0"/>
            <mxCell id="box" value="Parent" style="container=1;" vertex="1" parent="1">
              <mxGeometry x="50" y="60" width="300" height="200" as="geometry"/>
            </mxCell>
            <mxCell id="child" value="Child" style="rounded=0;" vertex="1" parent="box">
              <mxGeometry x="10" y="10" width="60" height="30" as="geometry"/>
            </mxCell>
            <mxCell id="cross" style="edgeStyle=orthogonalEdgeStyle;" edge="1" parent="1" source="a" target="child">
              <mxGeometry relative="1" as="geometry"/>
            </mxCell>
          </root>
        </mxGraphModel>
      </diagram>
      <diagram id="t3" name="Compressed">jZDBDsIgDIafpncGUe+i7uRDkNCMJTAWYG7z6Z1rdfGwxANJ///naymgdJjqZHp3jxY9qCsonWIsVIVJo/cgRWtBXUBKsRyQt520WlPRm4Rd+Qd4EvAwfkBydAx9wpzRUpTL7DlKcegsvskK1JlJTAWn3emrxaNrjAFLmpcrDBwImEkdSY2tLY6cEz1eOGwbxx0VeyaTbr5dtzWXgjf9yO1H1+znw18=</diagram>
    </mxfile>"##;
    let units = read_text(Format::Drawio, xml, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 3);
    assert_eq!(units[0].name, "One");
    assert_eq!(units[1].name, "Two");
    assert_eq!(units[2].name, "Compressed");

    let one = &units[0];
    assert_eq!(one.kind, UnitKind::Scene);
    let rect = one
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Hi"))
        .expect("sanitized HTML label");
    assert!(!one.elements.iter().any(|e| {
        e.label
            .as_deref()
            .is_some_and(|l| l.contains("alert") || l.contains("<script"))
    }));
    assert_eq!(rect.style.fill, "#dae8fc");
    let ellipse = find_kind(one, "ellipse")[0];
    let arrow = find_kind(one, "arrow")[0];
    let bindings = arrow.bindings.as_ref().expect("bound arrow");
    assert_eq!(bindings.start_id.as_deref(), Some(rect.id.as_str()));
    assert_eq!(bindings.end_id.as_deref(), Some(ellipse.id.as_str()));
    assert_eq!(arrow.points.len(), 3);

    let two = &units[1];
    let child = two
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Child"))
        .expect("nested child");
    assert!((child.x - 60.0).abs() < 0.01, "x={}", child.x);
    assert!((child.y - 70.0).abs() < 0.01, "y={}", child.y);
    assert!(child.parent.is_some());
    let cross = find_kind(two, "arrow")[0];
    let cross_bindings = cross.bindings.as_ref().expect("same-tab end binds");
    assert!(
        cross_bindings.start_id.is_none(),
        "a connector from another tab must not bind to a cell outside its tab"
    );
    assert_eq!(cross_bindings.end_id.as_deref(), Some(child.id.as_str()));
    assert!(warning_codes(two).contains(&"unbound_edge"));
    assert_eq!(
        find_kind(&units[2], "rect")[0].label.as_deref(),
        Some("Compressed")
    );
}

#[test]
fn x41_drawio_rejects_dtd_and_has_no_fake_units_for_bad_encoding() {
    let dtd = r##"<!DOCTYPE mxfile [<!ENTITY x "y">]><mxfile><diagram id="a" name="A"><mxGraphModel><root/></mxGraphModel></diagram></mxfile>"##;
    let err = read_text(Format::Drawio, dtd, &opts()).unwrap_err();
    assert_eq!(err.code, "external_entities");
    let plain = "<mxGraphModel><root><mxCell id=\"a\" vertex=\"1\" parent=\"0\"><mxGeometry x=\"0\" y=\"0\" width=\"10\" height=\"10\" as=\"geometry\"/></mxCell></root></mxGraphModel>";
    assert!(read_text(Format::Drawio, plain, &opts()).is_ok());
    assert!(read_text(Format::Drawio, "<html/>", &opts()).is_err());
}

fn encode_stencil(xml: &str) -> String {
    let deflated = miniz_oxide::deflate::compress_to_vec(xml.as_bytes(), 6);
    base64::engine::general_purpose::STANDARD.encode(deflated)
}

#[test]
fn x41_drawio_userobject_stencils_images_and_edge_labels() {
    let rect_stencil = encode_stencil(
        r#"<shape strokewidth="inherit"><foreground><path><move x="50" y="0"/><line x="100" y="0"/><line x="100" y="100"/><line x="50" y="100"/><line x="50" y="0"/></path><fill/></foreground></shape>"#,
    );
    let rounded_stencil = encode_stencil(
        r#"<shape strokewidth="inherit"><foreground><path><move x="0" y="10"/><arc rx="10" ry="10" x="10" y="0" x-axis-rotation="0" large-arc-flag="0" sweep-flag="1"/><line x="90" y="0"/><arc rx="10" ry="10" x="100" y="10" x-axis-rotation="0" large-arc-flag="0" sweep-flag="1"/><line x="100" y="90"/><arc rx="10" ry="10" x="90" y="100" x-axis-rotation="0" large-arc-flag="0" sweep-flag="1"/><line x="10" y="100"/><arc rx="10" ry="10" x="0" y="90" x-axis-rotation="0" large-arc-flag="0" sweep-flag="1"/><line x="0" y="10"/></path><fillstroke/></foreground></shape>"#,
    );
    let curve_stencil = encode_stencil(
        r#"<shape strokewidth="inherit"><foreground><path><move x="0" y="0"/><curve x1="20" y1="0" x2="30" y2="50" x3="0" y3="100"/><close/></path><fill/></foreground></shape>"#,
    );
    let svg_b64 = base64::engine::general_purpose::STANDARD
        .encode(br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="#ff0000"/></svg>"##);

    let xml = format!(
        r##"<mxfile>
      <diagram id="arch" name="Arch">
        <mxGraphModel>
          <root>
            <mxCell id="0"/>
            <mxCell id="1" parent="0"/>
            <UserObject id="card" label="" tags="Background">
              <mxCell style="fillColor=none;strokeColor=none;" vertex="1" parent="1">
                <mxGeometry x="300" y="200" width="200" height="100" as="geometry"/>
              </mxCell>
            </UserObject>
            <mxCell id="card_bg" style="fillColor=#ffffff;strokeColor=#747474;shape=stencil({rounded_stencil});" vertex="1" parent="card">
              <mxGeometry width="200" height="100" as="geometry"/>
            </mxCell>
            <mxCell id="sub_rect" style="fillColor=#e5e5e5;strokeColor=#000000;shape=stencil({rect_stencil});" vertex="1" parent="card">
              <mxGeometry width="200" height="100" as="geometry"/>
            </mxCell>
            <mxCell id="swoosh" style="fillColor=#fefefe;strokeColor=#000000;shape=stencil({curve_stencil});" vertex="1" parent="card">
              <mxGeometry width="100" height="100" as="geometry"/>
            </mxCell>
            <mxCell id="ghost" style="fillColor=#ffffff;fillOpacity=0;strokeOpacity=0;" vertex="1" parent="card">
              <mxGeometry x="10" y="10" width="50" height="50" as="geometry"/>
            </mxCell>
            <mxCell id="title" value="&lt;div style=&quot;font-size: 1px&quot;&gt;&lt;p style=&quot;text-align:left;&quot;&gt;&lt;font style=&quot;font-size:18px;color:#032D60&quot;&gt;Marketing Cloud&lt;/font&gt;&lt;/p&gt;&lt;/div&gt;" style="text;html=1;fillColor=none;strokeColor=none;" vertex="1" parent="card">
              <mxGeometry x="60" y="12" width="120" height="24" as="geometry"/>
            </mxCell>
            <mxCell id="icon_png" style="shape=image;image=data:image/png,{PNG_B64};" vertex="1" parent="card">
              <mxGeometry x="10" y="10" width="40" height="40" as="geometry"/>
            </mxCell>
            <mxCell id="icon_svg" style="shape=image;image=data:image/svg+xml,{svg_b64};" vertex="1" parent="card">
              <mxGeometry x="10" y="55" width="24" height="24" as="geometry"/>
            </mxCell>
            <mxCell id="icon_ext" style="shape=image;image=https://example.com/logo.png;" vertex="1" parent="card">
              <mxGeometry x="40" y="55" width="24" height="24" as="geometry"/>
            </mxCell>
            <UserObject id="edge1" label="" tags="Background">
              <mxCell style="edgeStyle=none;startArrow=none;endArrow=block;strokeColor=light-dark(#ff3232,#ff8888);" edge="1" parent="1">
                <mxGeometry relative="1" as="geometry">
                  <mxPoint x="500" y="250" as="sourcePoint"/>
                  <mxPoint x="700" y="250" as="targetPoint"/>
                </mxGeometry>
              </mxCell>
            </UserObject>
            <mxCell id="edge1_lbl" value="&lt;font style=&quot;font-size:11px;color:#333333&quot;&gt;Bulk API&lt;/font&gt;" style="text;html=1;labelBackgroundColor=#ffffff;fillColor=none;strokeColor=none;rounded=1;" vertex="1" parent="edge1">
              <mxGeometry width="60" height="16" relative="1" as="geometry">
                <mxPoint x="-30" y="-8" as="offset"/>
              </mxGeometry>
            </mxCell>
          </root>
        </mxGraphModel>
      </diagram>
    </mxfile>"##
    );

    let units = read_text(Format::Drawio, &xml, &opts()).unwrap();
    validate_units(&units);
    let u = &units[0];

    // Child cells inherit the <UserObject id="card"> offset (300, 200).
    let title = u
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Marketing Cloud"))
        .expect("title text");
    assert_eq!(title.kind, "text");
    assert!((title.x - 360.0).abs() < 0.01);
    assert!((title.y - 212.0).abs() < 0.01);
    assert_eq!(title.style.font_size, Some(18.0));
    assert_eq!(title.style.text_color.as_deref(), Some("#032d60"));
    assert_eq!(title.style.align, Some(crate::scene::Align::Left));

    // Rounded stencil becomes a native rect with corner radius and inherited stroke.
    let card_bg = u
        .elements
        .iter()
        .find(|e| e.kind == "rect" && e.style.fill == "#ffffff" && (e.w - 200.0).abs() < 0.5)
        .expect("rounded card rect");
    assert!((card_bg.x - 300.0).abs() < 0.5);
    assert!((card_bg.y - 200.0).abs() < 0.5);
    assert!(card_bg.style.corner_radius > 5.0);
    assert_eq!(card_bg.style.stroke, "#747474");

    // Sub-region stencil with <fill/> only shrinks to [400..500, 200..300] and drops stroke.
    let sub_rect = u
        .elements
        .iter()
        .find(|e| e.kind == "rect" && e.style.fill == "#e5e5e5")
        .expect("sub-region stencil rect");
    assert!((sub_rect.x - 400.0).abs() < 0.5);
    assert!((sub_rect.w - 100.0).abs() < 0.5);
    assert_eq!(sub_rect.style.stroke, "transparent");

    // Ghost cell (fillOpacity=0, strokeOpacity=0) and invisible wrapper are omitted.
    assert!(
        !u.elements
            .iter()
            .any(|e| e.kind == "rect" && (e.w - 50.0).abs() < 0.5 && (e.h - 50.0).abs() < 0.5)
    );

    // Embedded PNG, embedded SVG, and curved stencil SVG all produce valid image elements.
    let images = find_kind(u, "image");
    assert_eq!(images.len(), 3);
    assert!(warning_codes(u).contains(&"external_image_skipped"));

    // <UserObject> edge is preserved with light-dark stroke colour.
    let arrows = find_kind(u, "arrow");
    assert_eq!(arrows.len(), 1);
    assert_eq!(arrows[0].style.stroke, "#ff3232");
    assert!((arrows[0].x - 500.0).abs() < 0.5);
    assert!((arrows[0].w - 200.0).abs() < 0.5);

    // Relative edge label is centred on edge midpoint (600, 250) and padded enough for Crtalo text.
    let edge_lbl = u
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Bulk API"))
        .expect("edge label");
    assert_eq!(edge_lbl.kind, "rect");
    assert_eq!(edge_lbl.style.fill, "#ffffff");
    assert!((edge_lbl.x + edge_lbl.w * 0.5 - 600.0).abs() < 0.5);
    assert!((edge_lbl.y + edge_lbl.h * 0.5 - 250.0).abs() < 0.5);
    assert!(edge_lbl.h >= 11.0 * 1.3);
}

// ---------------------------------------------------------------------------
// X42 VSDX
// ---------------------------------------------------------------------------

fn vsdx_fixture() -> MemParts {
    let root = r##"<Relationships>
      <Relationship Id="rId1" Type="http://schemas.microsoft.com/visio/2010/relationships/document" Target="visio/document.xml"/>
    </Relationships>"##;
    let doc = r##"<VisioDocument>
      <Pages>
        <Page ID="0" NameU="First" Name="First">
          <PageSheet><Cell N="PageWidth" V="8.5"/><Cell N="PageHeight" V="11"/></PageSheet>
          <Rel id="rId1"/>
        </Page>
        <Page ID="1" NameU="Second" Name="Second">
          <PageSheet><Cell N="PageWidth" V="8.5"/><Cell N="PageHeight" V="11"/></PageSheet>
          <Rel id="rId2"/>
        </Page>
      </Pages>
      <Masters>
        <Master ID="0" NameU="Master0" Name="Master0"><Rel id="rId3"/></Master>
      </Masters>
    </VisioDocument>"##;
    let doc_rels = r##"<Relationships>
      <Relationship Id="rId1" Type="http://schemas.microsoft.com/visio/2010/relationships/page" Target="pages/page_a.xml"/>
      <Relationship Id="rId2" Type="http://schemas.microsoft.com/visio/2010/relationships/page" Target="pages/page_b.xml"/>
      <Relationship Id="rId3" Type="http://schemas.microsoft.com/visio/2010/relationships/master" Target="masters/master1.xml"/>
    </Relationships>"##;
    let page_a = r##"<PageContents>
      <Shapes>
        <Shape ID="1" NameU="Box" Type="Shape">
          <Cell N="PinX" V="2"/><Cell N="PinY" V="8"/><Cell N="Width" V="2"/><Cell N="Height" V="1"/>
          <Cell N="LocPinX" V="1"/><Cell N="LocPinY" V="0.5"/>
          <Section N="Fill"><Row IX="0"><Cell N="FillForegnd" V="#ff0000"/><Cell N="FillPattern" V="1"/></Row></Section>
          <Section N="Geometry"><Row T="MoveTo"><Cell N="X" V="0"/><Cell N="Y" V="0"/></Row><Row T="LineTo"><Cell N="X" V="2"/><Cell N="Y" V="0"/></Row></Section>
          <Text>Start</Text>
        </Shape>
        <Shape ID="2" NameU="MasterInst" Type="Shape" Master="0">
          <Cell N="PinX" V="6"/><Cell N="PinY" V="4"/>
        </Shape>
        <Shape ID="3" NameU="Group" Type="Group">
          <Cell N="PinX" V="4"/><Cell N="PinY" V="6"/><Cell N="Width" V="3"/><Cell N="Height" V="2"/>
          <Cell N="LocPinX" V="1.5"/><Cell N="LocPinY" V="1"/><Cell N="Angle" V="90"/>
          <Shapes>
            <Shape ID="4" NameU="Child" Type="Shape">
              <Cell N="PinX" V="1"/><Cell N="PinY" V="1"/><Cell N="Width" V="1"/><Cell N="Height" V="0.5"/>
              <Cell N="LocPinX" V="0.5"/><Cell N="LocPinY" V="0.25"/>
              <Section N="Geometry"><Row T="MoveTo"/></Section>
              <Text>Child</Text>
            </Shape>
          </Shapes>
        </Shape>
        <Shape ID="5" NameU="Connector" Type="Shape">
          <Cell N="BeginX" V="3"/><Cell N="BeginY" V="8"/><Cell N="EndX" V="6"/><Cell N="EndY" V="4"/>
          <Section N="Line"><Row IX="0"><Cell N="LineColor" V="#0000ff"/><Cell N="LinePattern" V="1"/></Row></Section>
          <Section N="Geometry"><Row T="MoveTo"/></Section>
        </Shape>
        <Shape ID="6" NameU="FormulaShape" Type="Shape">
          <Cell N="PinX" F="SIN(1)"/><Cell N="PinY" V="2"/><Cell N="Width" V="1"/><Cell N="Height" V="1"/>
          <Text>Formula</Text>
        </Shape>
      </Shapes>
      <Connects>
        <Connect FromSheet="5" FromCell="BeginX" ToSheet="1"/>
        <Connect FromSheet="5" FromCell="EndX" ToSheet="2"/>
      </Connects>
    </PageContents>"##;
    let page_b = r##"<PageContents><Shapes>
      <Shape ID="1" Type="Shape"><Cell N="PinX" V="1"/><Cell N="PinY" V="1"/><Cell N="Width" V="1"/><Cell N="Height" V="1"/><Section N="Geometry"><Row T="MoveTo"/></Section><Text>Second page</Text></Shape>
    </Shapes></PageContents>"##;
    let master = r##"<MasterContents><Shapes>
      <Shape ID="1" NameU="Proto" Type="Shape">
        <Cell N="PinX" V="0"/><Cell N="PinY" V="0"/><Cell N="Width" V="1.5"/><Cell N="Height" V="0.5"/>
        <Cell N="LocPinX" V="0.75"/><Cell N="LocPinY" V="0.25"/><Cell N="Angle" V="90"/>
        <Section N="Fill"><Row IX="0"><Cell N="FillForegnd" V="#00ff00"/><Cell N="FillPattern" V="1"/></Row></Section>
        <Section N="Geometry"><Row T="Ellipse"/></Section>
        <Text>From master</Text>
      </Shape>
    </Shapes></MasterContents>"##;
    parts(vec![
        ("_rels/.rels", bytes(root)),
        ("visio/document.xml", bytes(doc)),
        ("visio/_rels/document.xml.rels", bytes(doc_rels)),
        ("visio/pages/page_a.xml", bytes(page_a)),
        ("visio/pages/page_b.xml", bytes(page_b)),
        ("visio/masters/master1.xml", bytes(master)),
    ])
}

#[test]
fn x42_vsdx_pages_order_masters_groups_units_and_bound_edges() {
    let pkg = vsdx_fixture();
    let units = read_package(Format::Vsdx, &pkg, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].name, "First");
    assert_eq!(units[1].name, "Second");
    let first = &units[0];
    assert_eq!(first.kind, UnitKind::Scene);
    let size = first.size.unwrap();
    assert!((size[0] - 8.5 * 96.0).abs() < 0.1);
    assert!((size[1] - 11.0 * 96.0).abs() < 0.1);

    let start = first
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Start"))
        .expect("start shape");
    // Pin (2,8) in y-up, width 2 height 1, page height 11: screen y = (11 - (8 - 0.5 + 0.5))*96.
    assert!((start.x - (2.0 - 1.0) * 96.0).abs() < 0.1, "x={}", start.x);
    assert!(
        (start.y - (11.0 - (8.0 - 0.5 + 1.0)) * 96.0).abs() < 0.1,
        "y={}",
        start.y
    );
    assert_eq!(start.style.fill, "#ff0000");

    let master = first
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("From master"))
        .expect("master instance");
    assert_eq!(master.kind, "ellipse");
    assert_eq!(master.style.fill, "#00ff00");
    let rot = master.rotation;
    assert!(
        (rot - 270.0).abs() < 0.2 || (rot - 0.0).abs() < 0.2,
        "rotation={rot}"
    );

    let child = first
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Child"))
        .expect("group child");
    assert!(
        child
            .group
            .as_deref()
            .is_some_and(|g| g.starts_with("x42-grp-"))
    );
    assert!(child.rotation > 0.0, "rotated group should rotate child");
    assert!(
        !first
            .elements
            .iter()
            .any(|e| e.label.as_deref() == Some("Group")),
        "empty group container is not painted as a shape"
    );

    let arrow = find_kind(first, "arrow")[0];
    assert_eq!(arrow.style.stroke, "#0000ff");
    let bindings = arrow.bindings.as_ref().expect("bound connector");
    assert_eq!(bindings.start_id.as_deref(), Some(start.id.as_str()));
    assert_eq!(
        bindings.end_id.as_deref(),
        Some(master.id.as_str()),
        "Connect rows bind by sheet id within the page"
    );
    assert!(warning_codes(first).contains(&"formula_ignored"));
    let formula = first
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Formula"))
        .expect("formula shape still read using cached/default cells");
    assert!(formula.id.len() < 128);
    validate_units(&units);
}

#[test]
fn x42_vsdx_rejects_entities_and_path_escapes() {
    let mut p2 = HashMap::new();
    p2.insert("_rels/.rels".to_owned(), bytes(r##"<Relationships><Relationship Id="r1" Type="x/document" Target="visio/document.xml"/></Relationships>"##));
    p2.insert(
        "visio/document.xml".to_owned(),
        bytes("<!DOCTYPE x><VisioDocument/>"),
    );
    let pkg = MemParts(p2);
    assert_eq!(
        read_package(Format::Vsdx, &pkg, &opts()).unwrap_err().code,
        "external_entities"
    );
    let p3 = parts(vec![
        (
            "_rels/.rels",
            bytes(
                r##"<Relationships><Relationship Id="r1" Type="x/document" Target="visio/document.xml"/></Relationships>"##,
            ),
        ),
        (
            "visio/document.xml",
            bytes(
                r##"<VisioDocument><Pages><Page ID="0" Name="P"><Rel id="bad"/></Page></Pages></VisioDocument>"##,
            ),
        ),
        (
            "visio/_rels/document.xml.rels",
            bytes(
                r##"<Relationships><Relationship Id="bad" Type="x/page" Target="../../escape.xml"/></Relationships>"##,
            ),
        ),
    ]);
    assert_eq!(
        read_package(Format::Vsdx, &p3, &opts()).unwrap_err().code,
        "path_escape"
    );
}

// ---------------------------------------------------------------------------
// X43 DOCX
// ---------------------------------------------------------------------------

fn docx_fixture() -> MemParts {
    let root = r##"<Relationships><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"##;
    let rels = r##"<Relationships>
      <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
      <Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
      <Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>
      <Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.test/x" TargetMode="External"/>
    </Relationships>"##;
    let document = r##"<document><body>
      <p><pPr><pStyle val="Heading1"/></pPr><r><t>First</t></r></p>
      <p><r><t>Hello </t></r><r><rPr><vanish/></rPr><t>secret</t></r><del><r><delText>deleted</delText></r></del><r><t>world</t></r></p>
      <p><pPr><numPr><ilvl val="0"/><numId val="1"/></numPr></pPr><r><t>Item one</t></r></p>
      <p><pPr><numPr><ilvl val="0"/><numId val="1"/></numPr></pPr><r><t>Item two</t></r></p>
      <tbl>
        <tr><trPr><tblHeader/></trPr><tc><p><r><t>Name</t></r></p></tc><tc><p><r><t>Value</t></r></p></tc></tr>
        <tr><tc><p><r><t>A</t></r></p></tc><tc><p><r><t>1</t></r></p></tc></tr>
      </tbl>
      <p><r><drawing><docPr descr="Logo"/><blip embed="rId5"/></drawing></r></p>
      <p><pPr><pStyle val="Heading1"/></pPr><r><t>Second</t></r></p>
      <p><pPr><pageBreakBefore/></pPr><r><t>Body after hard break</t></r></p>
      <sectPr><headerReference id="rId6"/></sectPr>
    </body></document>"##;
    let numbering = r##"<numbering>
      <abstractNum abstractNumId="0"><lvl ilvl="0"><numFmt val="decimal"/></lvl></abstractNum>
      <num numId="1"><abstractNumId val="0"/></num>
    </numbering>"##;
    let header = r##"<hdr><p><r><t>HEADER TEXT</t></r></p></hdr>"##;
    parts(vec![
        ("_rels/.rels", bytes(root)),
        ("word/document.xml", bytes(document)),
        ("word/_rels/document.xml.rels", bytes(rels)),
        ("word/numbering.xml", bytes(numbering)),
        ("word/header1.xml", bytes(header)),
        ("word/media/image1.png", png()),
    ])
}

#[test]
fn x43_docx_sections_lists_tables_images_and_deletions() {
    let pkg = docx_fixture();
    let units = read_package(Format::Docx, &pkg, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].name, "First");
    assert_eq!(units[1].name, "Second");
    assert_eq!(units[0].kind, UnitKind::Section);
    assert_eq!(units[1].kind, UnitKind::Section);

    let first = &units[0];
    let texts: Vec<String> = first
        .elements
        .iter()
        .filter_map(|e| {
            e.label
                .clone()
                .or_else(|| e.markdown.as_ref().map(|m| m.text.clone()))
        })
        .collect();
    let joined = texts.join("\n");
    assert!(joined.contains("Hello world"), "joined={joined}");
    assert!(
        !joined.contains("secret"),
        "hidden run must be excluded by default"
    );
    assert!(
        !joined.contains("deleted"),
        "tracked deletion must be excluded"
    );
    assert!(
        !joined.contains("HEADER TEXT"),
        "header must not be duplicated in body"
    );
    assert!(joined.contains("1. Item one"));
    assert!(joined.contains("2. Item two"));
    assert!(warning_codes(first).contains(&"header_footer_omitted"));
    assert!(warning_codes(first).contains(&"external_relationship_ignored"));
    let table = first
        .elements
        .iter()
        .find_map(|e| e.table.as_ref())
        .expect("native table");
    assert!(table.header);
    assert_eq!(table.rows[0], vec!["Name".to_owned(), "Value".to_owned()]);
    assert_eq!(table.rows[1], vec!["A".to_owned(), "1".to_owned()]);
    let image = find_kind(first, "image")[0];
    let image_data = image.image.as_ref().unwrap();
    assert_eq!(image_data.alt.as_deref(), Some("Logo"));
    let asset = first
        .assets
        .iter()
        .find(|a| a.name == image_data.asset)
        .expect("image asset staged");
    assert_eq!(asset.bytes, png());

    let second = &units[1];
    assert!(warning_codes(second).contains(&"page_breaks_flattened"));
    let second_texts: Vec<String> = second
        .elements
        .iter()
        .filter_map(|e| {
            e.label
                .clone()
                .or_else(|| e.markdown.as_ref().map(|m| m.text.clone()))
        })
        .collect();
    assert!(
        second_texts
            .iter()
            .any(|t| t.contains("Body after hard break"))
    );

    let hidden = read_package(
        Format::Docx,
        &pkg,
        &Options {
            include_hidden: true,
        },
    )
    .unwrap();
    let joined_hidden: String = hidden[0]
        .elements
        .iter()
        .filter_map(|e| {
            e.label
                .clone()
                .or_else(|| e.markdown.as_ref().map(|m| m.text.clone()))
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined_hidden.contains("secret"));
    assert!(!joined_hidden.contains("deleted"));
}

#[test]
fn x43_docx_rejects_dtd_and_missing_body() {
    let p = parts(vec![
        (
            "_rels/.rels",
            bytes(
                r##"<Relationships><Relationship Id="r1" Type="x/officeDocument" Target="word/document.xml"/></Relationships>"##,
            ),
        ),
        (
            "word/document.xml",
            bytes("<!DOCTYPE x><document><body/></document>"),
        ),
    ]);
    assert_eq!(
        read_package(Format::Docx, &p, &opts()).unwrap_err().code,
        "external_entities"
    );
    let p2 = parts(vec![
        (
            "_rels/.rels",
            bytes(
                r##"<Relationships><Relationship Id="r1" Type="x/officeDocument" Target="word/document.xml"/></Relationships>"##,
            ),
        ),
        ("word/document.xml", bytes("<document/>")),
    ]);
    assert_eq!(
        read_package(Format::Docx, &p2, &opts()).unwrap_err().code,
        "not_docx"
    );
}

// ---------------------------------------------------------------------------
// X44 ODP
// ---------------------------------------------------------------------------

fn odp_fixture() -> MemParts {
    let manifest = r##"<manifest>
      <file-entry full-path="/" media-type="application/vnd.oasis.opendocument.presentation"/>
      <file-entry full-path="content.xml" media-type="text/xml"/>
      <file-entry full-path="styles.xml" media-type="text/xml"/>
      <file-entry full-path="Pictures/logo.png" media-type="image/png"/>
    </manifest>"##;
    let content = r##"<document-content>
      <automatic-styles>
        <style name="gr1" family="graphic">
          <graphic-properties fill="solid" fill-color="#ffcc00" stroke="solid" stroke-color="#000000" stroke-width="0.05cm" opacity="80%"/>
          <text-properties font-size="24pt" color="#112233"/>
          <paragraph-properties text-align="center"/>
        </style>
        <style name="dp1" family="drawing-page">
          <drawing-page-properties fill="solid" fill-color="#eeeeee"/>
        </style>
      </automatic-styles>
      <body><presentation>
        <page name="Title Slide" style-name="dp1" master-page-name="Default">
          <rect x="1cm" y="2cm" width="5cm" height="2cm" style-name="gr1"><p>Hello <span>ODP</span></p></rect>
          <frame x="10cm" y="2cm" width="3cm" height="2cm" style-name="gr1"><image href="Pictures/logo.png"/></frame>
          <frame x="10cm" y="6cm" width="5cm" height="1cm"><text-box><p>Caption</p></text-box></frame>
          <g transform="translate(1cm 0.5cm)">
            <ellipse x="2cm" y="4cm" width="2cm" height="1cm" style-name="gr1"><p>Grouped</p></ellipse>
          </g>
          <frame x="1cm" y="8cm" width="2cm" height="2cm"><image href="https://example.test/remote.png"/></frame>
          <event-listener event-name="click"/>
          <notes><frame><text-box><p>Speaker note text</p></text-box></frame></notes>
        </page>
        <page name="Wide" style-name="dp1" master-page-name="WideMaster">
          <rect x="1cm" y="1cm" width="3cm" height="1cm" style-name="gr1" display="none"><p>Hidden</p></rect>
          <line x1="0cm" y1="0cm" x2="5cm" y2="3cm" style-name="gr1"/>
        </page>
      </presentation></body>
    </document-content>"##;
    let styles = r##"<document-styles>
      <styles>
        <style name="deco" family="graphic">
          <graphic-properties fill="solid" fill-color="#3355ff" stroke="none"/>
        </style>
      </styles>
      <automatic-styles>
        <page-layout name="pm1"><page-layout-properties page-width="28cm" page-height="21cm" margin-left="1cm"/></page-layout>
        <page-layout name="pm2"><page-layout-properties page-width="20cm" page-height="15cm"/></page-layout>
        <master-page name="Default" page-layout-name="pm1"><rect x="0.5cm" y="0.5cm" width="1cm" height="1cm" style-name="deco"/></master-page>
        <master-page name="WideMaster" page-layout-name="pm2"/>
      </automatic-styles>
    </document-styles>"##;
    parts(vec![
        (
            "mimetype",
            bytes("application/vnd.oasis.opendocument.presentation"),
        ),
        ("META-INF/manifest.xml", bytes(manifest)),
        ("content.xml", bytes(content)),
        ("styles.xml", bytes(styles)),
        ("Pictures/logo.png", png()),
    ])
}

#[test]
fn x44_odp_pages_masters_groups_media_notes_and_sizes() {
    let pkg = odp_fixture();
    let units = read_package(Format::Odp, &pkg, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].name, "Title Slide");
    assert_eq!(units[1].name, "Wide");
    assert_eq!(units[0].kind, UnitKind::Scene);
    let size = units[0].size.unwrap();
    assert!((size[0] - 28.0 * 96.0 / 2.54).abs() < 0.1);
    assert!((size[1] - 21.0 * 96.0 / 2.54).abs() < 0.1);
    let size2 = units[1].size.unwrap();
    assert!((size2[0] - 20.0 * 96.0 / 2.54).abs() < 0.1);
    assert!((size2[1] - 15.0 * 96.0 / 2.54).abs() < 0.1);

    let first = &units[0];
    // Locked page background + master decoration + content elements.
    assert!(first.elements[0].locked);
    assert_eq!(first.elements[0].style.fill, "#eeeeee");
    assert!(
        first
            .elements
            .iter()
            .any(|e| e.style.fill == "#3355ff" && e.locked == false)
    );
    let hello = first
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Hello ODP"))
        .expect("shape text");
    assert_eq!(hello.style.fill, "#ffcc00");
    assert_eq!(hello.style.stroke, "#000000");
    assert_eq!(hello.style.text_color.as_deref(), Some("#112233"));
    assert!((hello.style.font_size.unwrap() - 32.0).abs() < 0.1);
    assert_eq!(hello.style.align, Some(crate::scene::Align::Center));
    assert!((hello.style.opacity - 0.8).abs() < 0.01);
    let image = find_kind(first, "image")[0];
    let image_data = image.image.as_ref().unwrap();
    let asset = first
        .assets
        .iter()
        .find(|a| a.name == image_data.asset)
        .expect("media asset");
    assert_eq!(asset.bytes, png());
    let grouped = first
        .elements
        .iter()
        .find(|e| e.label.as_deref() == Some("Grouped"))
        .expect("grouped ellipse");
    assert!(
        grouped
            .group
            .as_deref()
            .is_some_and(|g| g.starts_with("x44-grp-"))
    );
    assert!(
        (grouped.x - 3.0 * 96.0 / 2.54).abs() < 0.1,
        "x={}",
        grouped.x
    );
    assert_eq!(first.notes.as_deref(), Some("Speaker note text"));
    assert!(warning_codes(first).contains(&"external_media_skipped"));
    assert!(warning_codes(first).contains(&"scripts_skipped"));

    let second = &units[1];
    assert!(second.notes.is_none());
    assert!(warning_codes(second).contains(&"hidden_shapes"));
    assert!(
        !second
            .elements
            .iter()
            .any(|e| e.label.as_deref() == Some("Hidden"))
    );
    assert!(!find_kind(second, "line").is_empty());

    let shown = read_package(
        Format::Odp,
        &pkg,
        &Options {
            include_hidden: true,
        },
    )
    .unwrap();
    assert!(
        shown[1]
            .elements
            .iter()
            .any(|e| e.label.as_deref() == Some("Hidden"))
    );
}

#[test]
fn x44_odp_rejects_encrypted_manifest_and_wrong_mimetype() {
    let encrypted = parts(vec![
        (
            "mimetype",
            bytes("application/vnd.oasis.opendocument.presentation"),
        ),
        (
            "META-INF/manifest.xml",
            bytes(
                r##"<manifest><file-entry full-path="content.xml" media-type="text/xml"><encryption-data/></file-entry></manifest>"##,
            ),
        ),
        (
            "content.xml",
            bytes("<document-content><body><presentation/></body></document-content>"),
        ),
    ]);
    assert_eq!(
        read_package(Format::Odp, &encrypted, &opts())
            .unwrap_err()
            .code,
        "unsupported_protection"
    );
    let wrong = parts(vec![
        (
            "mimetype",
            bytes("application/vnd.oasis.opendocument.spreadsheet"),
        ),
        (
            "content.xml",
            bytes("<document-content><body><presentation/></body></document-content>"),
        ),
    ]);
    assert_eq!(
        read_package(Format::Odp, &wrong, &opts()).unwrap_err().code,
        "wrong_format"
    );
}

// ---------------------------------------------------------------------------
// X45 ODS
// ---------------------------------------------------------------------------

fn ods_fixture() -> MemParts {
    let manifest = r##"<manifest>
      <file-entry full-path="/" media-type="application/vnd.oasis.opendocument.spreadsheet"/>
      <file-entry full-path="content.xml" media-type="text/xml"/>
    </manifest>"##;
    let content = r##"<document-content>
      <automatic-styles>
        <percentage-style name="N1"><number decimal-places="0"/></percentage-style>
        <currency-style name="N2"><currency-symbol>$</currency-symbol><number decimal-places="2"/></currency-style>
        <date-style name="N3"/>
        <style name="ce1" family="table-cell" data-style-name="N1"/>
        <style name="ce2" family="table-cell" data-style-name="N2"/>
        <style name="ce3" family="table-cell" data-style-name="N3"/>
      </automatic-styles>
      <body><spreadsheet>
        <table name="Data">
          <table-row><table-cell value-type="string"><p>Header</p></table-cell></table-row>
          <table-row number-rows-repeated="1048576"><table-cell number-columns-repeated="16384"/></table-row>
          <table-row>
            <table-cell style-name="ce1" value-type="float" value="0.25"/>
            <table-cell style-name="ce2" value-type="currency" value="1234.5"/>
            <table-cell style-name="ce3" value-type="date" date-value="2026-01-02"/>
          </table-row>
          <table-row>
            <table-cell formula="of:=1+1" value-type="float" value="2"><p>2</p></table-cell>
            <table-cell formula="of:=BAD()"/>
          </table-row>
          <table-row>
            <table-cell number-columns-repeated="3"/>
            <table-cell value-type="string"><p>Sparse last</p></table-cell>
          </table-row>
        </table>
        <table name="Hidden" display="false">
          <table-row><table-cell value-type="string"><p>hidden</p></table-cell></table-row>
        </table>
        <table name="Empty"/>
      </spreadsheet></body>
    </document-content>"##;
    parts(vec![
        (
            "mimetype",
            bytes("application/vnd.oasis.opendocument.spreadsheet"),
        ),
        ("META-INF/manifest.xml", bytes(manifest)),
        ("content.xml", bytes(content)),
    ])
}

#[test]
fn x45_ods_sparse_rows_styles_formulas_and_empty_sheets() {
    let pkg = ods_fixture();
    let units = read_package(Format::Ods, &pkg, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].name, "Data");
    assert_eq!(units[1].name, "Empty");
    assert_eq!(units[0].ordinal, 1);
    assert_eq!(units[1].ordinal, 3);
    assert_eq!(units[0].kind, UnitKind::Section);
    let data = &units[0];
    assert_eq!(data.elements[0].label.as_deref(), Some("Data"));
    let table = data
        .elements
        .iter()
        .find_map(|e| e.table.as_ref())
        .expect("native table");
    assert_eq!(table.rows.len(), 4);
    assert_eq!(table.rows[0][0], "Header");
    assert_eq!(
        &table.rows[1][..3],
        [
            "25%".to_owned(),
            "$1234.50".to_owned(),
            "2026-01-02".to_owned()
        ]
    );
    assert_eq!(table.rows[2][0], "2");
    assert_eq!(table.rows[2][1], "#N/A (uncached formula)");
    assert_eq!(table.rows[3].len(), 4);
    assert_eq!(table.rows[3][3], "Sparse last");
    assert!(warning_codes(data).contains(&"formula_missing_value"));
    assert!(warning_codes(data).contains(&"empty_rows_skipped"));
    assert!(warning_codes(data).contains(&"hidden_sheets"));

    let empty = &units[1];
    assert!(empty.elements.iter().all(|e| e.table.is_none()));
    assert_eq!(empty.elements[0].label.as_deref(), Some("Empty"));

    let shown = read_package(
        Format::Ods,
        &pkg,
        &Options {
            include_hidden: true,
        },
    )
    .unwrap();
    assert_eq!(shown.len(), 3);
    assert_eq!(shown[1].name, "Hidden");
    assert_eq!(shown[1].ordinal, 2);
}

#[test]
fn x45_ods_rejects_huge_populated_repeats_and_wrong_type() {
    let huge = parts(vec![
        (
            "mimetype",
            bytes("application/vnd.oasis.opendocument.spreadsheet"),
        ),
        (
            "content.xml",
            bytes(
                r##"<document-content><body><spreadsheet><table name="Big"><table-row><table-cell number-columns-repeated="99999" value-type="float" value="1"/></table-row></table></spreadsheet></body></document-content>"##,
            ),
        ),
    ]);
    assert_eq!(
        read_package(Format::Ods, &huge, &opts()).unwrap_err().code,
        "budget_exceeded"
    );
    let wrong = parts(vec![(
        "content.xml",
        bytes("<document-content><body><spreadsheet/></body></document-content>"),
    )]);
    // Missing mimetype is tolerated, but a presentation content is not a spreadsheet body.
    let not_sheet = parts(vec![
        (
            "mimetype",
            bytes("application/vnd.oasis.opendocument.presentation"),
        ),
        (
            "content.xml",
            bytes("<document-content><body><spreadsheet/></body></document-content>"),
        ),
    ]);
    assert_eq!(
        read_package(Format::Ods, &not_sheet, &opts())
            .unwrap_err()
            .code,
        "wrong_format"
    );
    assert!(read_package(Format::Ods, &wrong, &opts()).is_ok());
}

// ---------------------------------------------------------------------------
// X46 Excalidraw
// ---------------------------------------------------------------------------

#[test]
fn x46_excalidraw_file_schema_groups_arrows_frames_and_embedded_png() {
    let data_uri = format!("data:image/png;base64,{PNG_B64}");
    let file = serde_json::json!({
        "type": "excalidraw",
        "version": 2,
        "elements": [
            {"id": "f", "type": "frame", "x": 0, "y": 0, "width": 800, "height": 600, "name": "Frame A"},
            {"id": "a", "type": "rectangle", "x": 100, "y": 100, "width": 120, "height": 60,
             "strokeColor": "#123456", "backgroundColor": "#abcdef", "strokeWidth": 2,
             "roughness": 1, "opacity": 80, "groupIds": ["g1"], "frameId": "f"},
            {"id": "t", "type": "text", "x": 120, "y": 120, "width": 100, "height": 30,
             "text": "Hello\nWorld", "fontSize": 22, "fontFamily": 3, "textAlign": "center",
             "groupIds": ["g1"], "frameId": "f", "strokeColor": "#222222"},
            {"id": "b", "type": "ellipse", "x": 400, "y": 100, "width": 80, "height": 80},
            {"id": "c", "type": "arrow", "x": 220, "y": 130, "width": 180, "height": 30,
             "points": [[0, 0], [90, 20], [180, 0]],
             "startBinding": {"elementId": "a"}, "endBinding": {"elementId": "b"},
             "startArrowhead": "dot", "endArrowhead": "triangle", "strokeStyle": "dashed",
             "roundness": {"type": 2}},
            {"id": "d", "type": "freedraw", "x": 10, "y": 300,
             "points": [[0, 0], [5, 5], [10, 10]], "pressures": [0.2, 0.5, 0.8],
             "strokeColor": "#ff0000"},
            {"id": "img", "type": "image", "x": 20, "y": 20, "width": 64, "height": 64, "fileId": "file1"},
            {"id": "gone", "type": "rectangle", "isDeleted": true},
            {"id": "sel", "type": "selection", "x": 0, "y": 0}
        ],
        "files": {
            "file1": {"mimeType": "image/png", "data": data_uri}
        }
    });
    let text = serde_json::to_string(&file).unwrap();
    let units = read_text(Format::Excalidraw, &text, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 1);
    let unit = &units[0];
    assert_eq!(unit.kind, UnitKind::Scene);
    let frame = unit
        .elements
        .iter()
        .find(|e| e.kind == "frame")
        .expect("frame");
    assert_eq!(frame.label.as_deref(), Some("Frame A"));
    let rect = unit
        .elements
        .iter()
        .find(|e| e.label.is_none() && e.kind == "rect")
        .unwrap();
    assert_eq!(rect.style.stroke, "#123456");
    assert_eq!(rect.style.fill, "#abcdef");
    assert_eq!(rect.style.dash, crate::scene::Dash::Solid);
    assert!((rect.style.opacity - 0.8).abs() < 0.01);
    assert_eq!(rect.group.as_deref(), Some("x46-grp-g1"));
    assert_eq!(rect.parent.as_deref(), Some(frame.id.as_str()));
    let text_el = find_kind(unit, "text")[0];
    assert_eq!(text_el.label.as_deref(), Some("Hello\nWorld"));
    assert_eq!(text_el.style.font, Some(crate::scene::Font::Mono));
    assert_eq!(text_el.style.align, Some(crate::scene::Align::Center));
    assert_eq!(text_el.group.as_deref(), Some("x46-grp-g1"));
    let arrow = find_kind(unit, "arrow")[0];
    let ellipse = find_kind(unit, "ellipse")[0];
    let bindings = arrow.bindings.as_ref().expect("arrow bindings");
    assert_eq!(bindings.start_id.as_deref(), Some(rect.id.as_str()));
    assert_eq!(bindings.end_id.as_deref(), Some(ellipse.id.as_str()));
    assert_eq!(arrow.style.dash, crate::scene::Dash::Dashed);
    assert_eq!(arrow.style.route, crate::scene::Route::Curved);
    assert_eq!(arrow.style.arrow_start, Some(crate::scene::Arrowhead::Dot));
    assert_eq!(
        arrow.style.arrow_end,
        Some(crate::scene::Arrowhead::Triangle)
    );
    let freehand = find_kind(unit, "freehand")[0];
    assert_eq!(freehand.pressure, vec![0.2, 0.5, 0.8]);
    let image = find_kind(unit, "image")[0];
    let data = image.image.as_ref().unwrap();
    let asset = unit.assets.iter().find(|a| a.name == data.asset).unwrap();
    assert_eq!(asset.bytes, png());
    assert!(warning_codes(unit).contains(&"unsupported_element"));
}

#[test]
fn x46_excalidraw_pasted_array_matches_file_and_rejects_bad_inputs() {
    let elements = r##"[
      {"id":"a","type":"rectangle","x":0,"y":0,"width":100,"height":50},
      {"id":"b","type":"ellipse","x":200,"y":0,"width":50,"height":50},
      {"id":"c","type":"arrow","x":100,"y":25,"points":[[0,0],[100,0]],"startBinding":{"elementId":"a"},"endBinding":{"elementId":"b"}}
    ]"##;
    let wrapped = format!(r##"{{"type":"excalidraw","elements":{elements},"files":{{}}}}"##);
    let from_file = read_text(Format::Excalidraw, &wrapped, &opts()).unwrap();
    let from_paste = read_text(Format::Excalidraw, elements, &opts()).unwrap();
    validate_units(&from_file);
    validate_units(&from_paste);
    let kinds =
        |u: &ReadUnit| -> Vec<String> { u.elements.iter().map(|e| e.kind.clone()).collect() };
    assert_eq!(kinds(&from_file[0]), kinds(&from_paste[0]));
    let arrow_f = find_kind(&from_file[0], "arrow")[0];
    let arrow_p = find_kind(&from_paste[0], "arrow")[0];
    assert!(arrow_f.bindings.is_some());
    assert_eq!(
        arrow_f
            .bindings
            .as_ref()
            .unwrap()
            .end_id
            .as_ref()
            .map(|_| true),
        arrow_p
            .bindings
            .as_ref()
            .unwrap()
            .end_id
            .as_ref()
            .map(|_| true)
    );
    assert_eq!(sniff(&wrapped), Some(Format::Excalidraw));
    assert_eq!(sniff("{\"a\":1}"), None);
    assert_eq!(
        read_text(
            Format::Excalidraw,
            r##"{"type":"other","elements":[]}"##,
            &opts()
        )
        .unwrap_err()
        .code,
        "not_excalidraw"
    );
    let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 2), "]".repeat(MAX_DEPTH + 2));
    assert_eq!(
        read_text(Format::Excalidraw, &deep, &opts())
            .unwrap_err()
            .code,
        "too_deep"
    );
    let external = r##"{"type":"excalidraw","elements":[{"id":"i","type":"image","x":0,"y":0,"width":10,"height":10,"fileId":"f"}],"files":{"f":{"url":"https://example.test/x.png"}}}"##;
    let bad = read_text(Format::Excalidraw, external, &opts()).unwrap();
    validate_units(&bad);
    assert!(warning_codes(&bad[0]).contains(&"external_file_skipped"));
    assert!(find_kind(&bad[0], "image").is_empty());
}

// ---------------------------------------------------------------------------
// X47 HTML
// ---------------------------------------------------------------------------

#[test]
fn x47_html_sections_sanitized_content_tables_and_data_images() {
    let data_uri = format!("data:image/png;base64,{PNG_B64}");
    let html = format!(
        r##"<!doctype html><html><head><title>T</title><style>body{{color:red}}</style><script>alert("bad")</script></head>
        <body>
        <h1>Title &amp; Intro</h1>
        <p>Hello <b>world</b><br>line two <a href="https://evil.test/x">link text</a></p>
        <ul><li>One</li><li>Two</li></ul>
        <pre><code class="language-rust">let x = 1 &lt; 2;</code></pre>
        <table><thead><tr><th>Name</th><th>Value</th></tr></thead><tbody><tr><td>A</td><td>1</td></tr></tbody></table>
        <img src="{data_uri}" alt="dot">
        <img src="https://evil.test/remote.png" alt="remote">
        <h1>Second</h1><p>Second body</p>
        </body></html>"##
    );
    let units = read_text(Format::Html, &html, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].name, "Title & Intro");
    assert_eq!(units[1].name, "Second");
    assert_eq!(units[0].kind, UnitKind::Section);
    let first = &units[0];
    let all_text: String = first
        .elements
        .iter()
        .filter_map(|e| {
            e.label
                .clone()
                .or_else(|| e.markdown.as_ref().map(|m| m.text.clone()))
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_text.contains("Title & Intro"));
    assert!(all_text.contains("Hello world"));
    assert!(all_text.contains("link text"));
    assert!(!all_text.contains("alert"));
    assert!(!all_text.contains("color:red"));
    assert!(!all_text.contains("evil.test"));
    assert!(all_text.contains("- One"));
    assert!(all_text.contains("- Two"));
    let code = find_kind(first, "code")[0].code.as_ref().unwrap();
    assert_eq!(code.text, "let x = 1 < 2;");
    assert_eq!(code.lang.as_deref(), Some("rust"));
    let table = first
        .elements
        .iter()
        .find_map(|e| e.table.as_ref())
        .expect("html table");
    assert!(table.header);
    assert_eq!(table.rows[0], vec!["Name".to_owned(), "Value".to_owned()]);
    assert_eq!(table.rows[1], vec!["A".to_owned(), "1".to_owned()]);
    let image = find_kind(first, "image")[0];
    let img = image.image.as_ref().unwrap();
    assert_eq!(img.alt.as_deref(), Some("dot"));
    let asset = first.assets.iter().find(|a| a.name == img.asset).unwrap();
    assert_eq!(asset.bytes, png());
    assert!(warning_codes(first).contains(&"external_image_skipped"));
    let second = &units[1];
    assert!(second.elements.iter().any(|e| {
        e.label
            .as_deref()
            .is_some_and(|l| l.contains("Second body"))
            || e.markdown
                .as_ref()
                .is_some_and(|m| m.text.contains("Second body"))
    }));
    assert_eq!(
        sniff(&html),
        None,
        "HTML paste stays an explicit file choice"
    );
}

#[test]
fn x47_html_tolerates_malformed_markup_and_suppresses_active_content() {
    let html = r##"<div><p>one<p>two<script src="x">alert(1)</script><iframe src="https://x">bad</iframe><svg><text>vector</text></svg><img src="data:image/svg+xml;base64,PHN2Zy8+"></div>"##;
    let units = read_text(Format::Html, html, &opts()).unwrap();
    validate_units(&units);
    let text: String = units[0]
        .elements
        .iter()
        .filter_map(|e| e.markdown.as_ref().map(|m| m.text.clone()))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("one"));
    assert!(text.contains("two"));
    assert!(!text.contains("alert"));
    assert!(!text.contains("bad"));
    assert!(!text.contains("vector"));
    assert!(warning_codes(&units[0]).contains(&"unsupported_image"));
    let deep = format!("{}<p>deep</p>{}", "<div>".repeat(200), "</div>".repeat(200));
    assert!(read_text(Format::Html, &deep, &opts()).is_ok());
}

// ---------------------------------------------------------------------------
// X48 JSON
// ---------------------------------------------------------------------------

#[test]
fn x48_json_records_table_and_nested_tree_bounded() {
    let records = r##"[
      {"name":"A","value":1,"extra":true,"nested":{"x":1}},
      {"name":"B","value":null,"note":"hi"}
    ]"##;
    let units = read_text(Format::Json, records, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 1);
    let table = units[0]
        .elements
        .iter()
        .find_map(|e| e.table.as_ref())
        .expect("records table");
    assert!(table.header);
    assert_eq!(table.rows.len(), 3);
    let header = &table.rows[0];
    let col = |name: &str| header.iter().position(|c| c == name).unwrap();
    assert_eq!(table.rows[1][col("name")], "A");
    assert_eq!(table.rows[1][col("value")], "1");
    assert_eq!(table.rows[1][col("extra")], "true");
    assert_eq!(table.rows[1][col("nested")], r##"{"x":1}"##);
    assert_eq!(table.rows[1][col("note")], "");
    assert_eq!(table.rows[2][col("name")], "B");
    assert_eq!(table.rows[2][col("value")], "null");
    assert_eq!(table.rows[2][col("extra")], "");
    assert_eq!(table.rows[2][col("note")], "hi");

    let nested = r##"{"project":{"name":"Demo","tags":["a","b"],"empty":null},"count":2}"##;
    let tree = read_text(Format::Json, nested, &opts()).unwrap();
    validate_units(&tree);
    let text = tree[0].elements[0]
        .markdown
        .as_ref()
        .expect("tree markdown")
        .text
        .clone();
    assert!(text.contains("- project:"));
    assert!(text.contains("- name: Demo"));
    assert!(text.contains("- [0]: a"));
    assert!(text.contains("- empty: null"));
    assert!(text.contains("- count: 2"));
    assert_eq!(sniff(nested), None, "generic JSON is an explicit import");

    let arrays = r##"[[1,2],[3,4]]"##;
    let array_units = read_text(Format::Json, arrays, &opts()).unwrap();
    validate_units(&array_units);
    let t = array_units[0]
        .elements
        .iter()
        .find_map(|e| e.table.as_ref())
        .unwrap();
    assert!(!t.header);
    assert_eq!(t.rows, vec![vec!["1", "2"], vec!["3", "4"]]);
}

#[test]
fn x48_json_rejects_deep_empty_and_bad_json_and_delegates_schemas() {
    let deep = format!(
        "{}1{}",
        "[".repeat(MAX_DEPTH + 5),
        "]".repeat(MAX_DEPTH + 5)
    );
    assert_eq!(
        read_text(Format::Json, &deep, &opts()).unwrap_err().code,
        "too_deep"
    );
    assert_eq!(
        read_text(Format::Json, "[]", &opts()).unwrap_err().code,
        "empty_json"
    );
    assert_eq!(
        read_text(Format::Json, "{bad", &opts()).unwrap_err().code,
        "bad_json"
    );
    let large = " ".repeat(MAX_TEXT_BYTES + 1);
    assert_eq!(
        read_text(Format::Json, &large, &opts()).unwrap_err().code,
        "too_large"
    );
    let ex = r##"{"type":"excalidraw","elements":[],"files":{}}"##;
    assert_eq!(sniff(ex), Some(Format::Excalidraw));
    let units = read_text(Format::Json, ex, &opts()).unwrap();
    assert_eq!(units[0].key, "excalidraw");
    let nb = r##"{"nbformat":4,"cells":[{"cell_type":"markdown","source":["# Hi\n"]}]}"##;
    assert_eq!(sniff(nb), Some(Format::Ipynb));
    assert_eq!(read_text(Format::Json, nb, &opts()).unwrap()[0].name, "Hi");
}

// ---------------------------------------------------------------------------
// X49 iPynb
// ---------------------------------------------------------------------------

#[test]
fn x49_ipynb_heading_sections_code_plain_outputs_and_pngs() {
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {"kernelspec": {"language": "python"}},
        "cells": [
            {
                "cell_type": "markdown",
                "source": [
                    "# Intro\n", "\n", "Hello **notebook**\n", "\n",
                    "- item A\n", "- item B\n", "\n",
                    "![dot](data:image/png;base64,", PNG_B64, ")\n"
                ]
            },
            {
                "cell_type": "code",
                "execution_count": 1,
                "metadata": {},
                "source": ["print('hi')\n", "x = 2\n"],
                "outputs": [
                    {"output_type": "stream", "name": "stdout", "text": ["hi\n", "42\n"]},
                    {"output_type": "execute_result", "data": {"image/png": PNG_B64, "text/plain": "<Figure>"}, "metadata": {}, "execution_count": 1},
                    {"output_type": "display_data", "data": {"text/html": "<script>alert(1)</script>", "text/plain": "safe text"}, "metadata": {}},
                    {"output_type": "display_data", "data": {"application/vnd.jupyter.widget-view+json": {"model_id": "x"}, "text/html": "<b>widget</b>"}, "metadata": {}},
                    {"output_type": "error", "ename": "ValueError", "evalue": "bad value", "traceback": ["trace"]}
                ]
            },
            {
                "cell_type": "markdown",
                "source": ["# Results\n", "\n", "![pic](attachment:photo.png)\n", "<script>alert(2)</script>"],
                "attachments": {"photo.png": {"image/png": PNG_B64}}
            }
        ]
    });
    let text = serde_json::to_string(&nb).unwrap();
    let units = read_text(Format::Ipynb, &text, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].name, "Intro");
    assert_eq!(units[1].name, "Results");
    let first = &units[0];
    let all_text: String = first
        .elements
        .iter()
        .filter_map(|e| {
            e.label
                .clone()
                .or_else(|| e.markdown.as_ref().map(|m| m.text.clone()))
                .or_else(|| e.code.as_ref().map(|c| c.text.clone()))
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_text.contains("Intro"));
    assert!(all_text.contains("Hello notebook"));
    assert!(all_text.contains("- item A"));
    assert!(all_text.contains("print('hi')"));
    assert!(all_text.contains("hi\n42"));
    assert!(all_text.contains("ValueError: bad value"));
    assert!(!all_text.contains("alert"));
    let code = find_kind(first, "code")[0].code.as_ref().unwrap();
    assert_eq!(code.lang.as_deref(), Some("python"));
    assert_eq!(find_kind(first, "image").len(), 2);
    let image = find_kind(first, "image")[0];
    let img = image.image.as_ref().unwrap();
    let asset = first.assets.iter().find(|a| a.name == img.asset).unwrap();
    assert_eq!(asset.bytes, png());
    assert_eq!(
        first
            .elements
            .iter()
            .filter_map(|e| e.markdown.as_ref().map(|m| m.text.as_str()))
            .filter(|t| *t == "safe text")
            .count(),
        1,
        "text/plain output shown; no HTML output element"
    );
    assert!(warning_codes(first).contains(&"active_output_suppressed"));
    let second = &units[1];
    assert!(second.elements.iter().any(|e| e.kind == "image"));
    assert!(!second.elements.iter().any(|e| {
        e.markdown
            .as_ref()
            .is_some_and(|m| m.text.contains("alert"))
    }));
    validate_units(&units);
}

#[test]
fn x49_ipynb_rejects_non_notebooks_and_deep_json() {
    assert_eq!(
        read_text(Format::Ipynb, r##"{"a":1}"##, &opts())
            .unwrap_err()
            .code,
        "not_ipynb"
    );
    let deep = format!(
        "{}1{}",
        "[".repeat(MAX_DEPTH + 2),
        "]".repeat(MAX_DEPTH + 2)
    );
    assert_eq!(
        read_text(Format::Ipynb, &deep, &opts()).unwrap_err().code,
        "too_deep"
    );
    let html_only = r##"{"nbformat":4,"cells":[{"cell_type":"code","source":"1","outputs":[{"output_type":"display_data","data":{"text/html":"<script>x</script>"}}]}]}"##;
    let units = read_text(Format::Ipynb, html_only, &opts()).unwrap();
    validate_units(&units);
    assert!(warning_codes(&units[0]).contains(&"active_output_suppressed"));
    assert!(!units[0].elements.iter().any(|e| {
        e.markdown
            .as_ref()
            .is_some_and(|m| m.text.contains("script"))
    }));
}

// ---------------------------------------------------------------------------
// X50 Marp
// ---------------------------------------------------------------------------

#[test]
fn x50_marp_front_matter_slides_fences_lists_and_images() {
    let data_uri = format!("data:image/png;base64,{PNG_B64}");
    let md = format!(
        "---\nmarp: true\ntheme: default\nsize: 4:3\n---\n# Slide One\n\nHello **world** and `code`.\n- one\n- two\n\n```rust\nlet s = \"---\";\n---\n```\n\n---\n\n## Second\n\n![dot]({data_uri})\n"
    );
    let units = read_text(Format::Marp, &md, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].name, "Slide One");
    assert_eq!(units[1].name, "Second");
    assert_eq!(units[0].size, Some([1024.0, 768.0]));
    assert_eq!(units[0].kind, UnitKind::Scene);
    let first = &units[0];
    let all_text: String = first
        .elements
        .iter()
        .filter_map(|e| {
            e.label
                .clone()
                .or_else(|| e.markdown.as_ref().map(|m| m.text.clone()))
                .or_else(|| e.code.as_ref().map(|c| c.text.clone()))
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_text.contains("Slide One"));
    assert!(all_text.contains("Hello world"));
    assert!(all_text.contains("- one"));
    let code = find_kind(first, "code")[0].code.as_ref().unwrap();
    assert_eq!(code.lang.as_deref(), Some("rust"));
    assert!(
        code.text.contains("\n---"),
        "separator inside a fence stays in the code block: {:?}",
        code.text
    );
    let second = &units[1];
    let image = find_kind(second, "image")[0];
    let img = image.image.as_ref().unwrap();
    let asset = second.assets.iter().find(|a| a.name == img.asset).unwrap();
    assert_eq!(asset.bytes, png());
    assert_eq!(
        sniff(&md),
        Some(Format::Marp),
        "Marp front matter is sniffable"
    );
}

#[test]
fn x50_marp_ordinary_markdown_is_not_hijacked_and_bad_images_warn() {
    let ordinary = "# A\n\n---\n\n# B\n";
    assert_eq!(
        read_text(Format::Marp, ordinary, &opts()).unwrap_err().code,
        "not_marp"
    );
    assert_eq!(sniff(ordinary), None);
    let disabled = "---\nmarp: false\n---\n# A\n---\n# B\n";
    assert_eq!(
        read_text(Format::Marp, disabled, &opts()).unwrap_err().code,
        "not_marp"
    );
    assert_eq!(sniff(disabled), None);
    let md = "---\nmarp: true\n---\n# One\n\n![remote](https://example.test/x.png)\n![rel](pic.png)\n![svg](data:image/svg+xml;base64,PHN2Zy8+)\n\n---\n\n\n---\n\n# Three\n";
    let units = read_text(Format::Marp, md, &opts()).unwrap();
    validate_units(&units);
    assert_eq!(units.len(), 3);
    assert!(
        units[1].elements.is_empty(),
        "blank slide remains a valid scene"
    );
    assert!(find_kind(&units[0], "image").is_empty());
    let codes = warning_codes(&units[0]);
    assert!(codes.contains(&"external_image_skipped"));
    assert!(codes.contains(&"image_unavailable"));
    assert!(codes.contains(&"unsupported_image"));
}

// ---------------------------------------------------------------------------
// Shared API and format routing
// ---------------------------------------------------------------------------

#[test]
fn format_extension_routing_and_package_text_boundary() {
    assert_eq!(Format::from_extension("DRAWIO"), Some(Format::Drawio));
    assert_eq!(Format::from_extension("vsdx"), Some(Format::Vsdx));
    assert_eq!(Format::from_extension("docx"), Some(Format::Docx));
    assert_eq!(Format::from_extension("odp"), Some(Format::Odp));
    assert_eq!(Format::from_extension("ods"), Some(Format::Ods));
    assert_eq!(
        Format::from_extension("excalidraw"),
        Some(Format::Excalidraw)
    );
    assert_eq!(Format::from_extension("html"), Some(Format::Html));
    assert_eq!(Format::from_extension("htm"), Some(Format::Html));
    assert_eq!(Format::from_extension("json"), Some(Format::Json));
    assert_eq!(Format::from_extension("ipynb"), Some(Format::Ipynb));
    assert_eq!(Format::from_extension("md"), Some(Format::Marp));
    assert_eq!(Format::from_extension("txt"), None);
    assert!(Format::Vsdx.is_package());
    assert!(Format::Docx.is_package());
    assert!(!Format::Json.is_package());
    assert_eq!(
        read_text(Format::Docx, "<x/>", &opts()).unwrap_err().code,
        "package_required"
    );
    let pkg = parts(vec![("x", bytes("y"))]);
    assert_eq!(
        read_package(Format::Html, &pkg, &opts()).unwrap_err().code,
        "text_source"
    );
    assert_eq!(
        sniff(
            "<?xml version=\"1.0\"?>\n<!-- c --><mxfile><diagram id=\"a\" name=\"A\">%3CmxGraphModel%3E%3Croot%2F%3E%3C%2FmxGraphModel%3E</diagram></mxfile>"
        ),
        Some(Format::Drawio)
    );
    assert_eq!(sniff("# Heading\n\n---\n\nText"), None);
}

#[test]
fn decode_drawio_clipboard_accepts_encoded_mxgraphmodel_and_mxfile_and_rejects_others() {
    let encoded_model = "  %3CmxGraphModel%3E%3Croot%3E%3CmxCell%20id%3D%220%22%2F%3E%3CmxCell%20id%3D%221%22%20parent%3D%220%22%2F%3E%3CmxCell%20id%3D%222%22%20value%3D%22Hi%22%20style%3D%22rounded%3D0%3B%22%20vertex%3D%221%22%20parent%3D%221%22%3E%3CmxGeometry%20x%3D%2210%22%20y%3D%2220%22%20width%3D%2280%22%20height%3D%2240%22%20as%3D%22geometry%22%2F%3E%3C%2FmxCell%3E%3C%2Froot%3E%3C%2FmxGraphModel%3E\n";
    let decoded_model = decode_drawio_clipboard(encoded_model).expect("encoded mxGraphModel");
    assert!(decoded_model.starts_with("<mxGraphModel>"));
    assert_eq!(sniff(encoded_model), Some(Format::Drawio));
    let units = read_text(Format::Drawio, encoded_model, &opts()).unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].elements.len(), 1);

    let encoded_file = "%3cmxfile%3E%3Cdiagram%20id%3D%22d1%22%20name%3D%22Tab%22%3E%3CmxGraphModel%3E%3Croot%3E%3CmxCell%20id%3D%220%22%2F%3E%3CmxCell%20id%3D%221%22%20parent%3D%220%22%2F%3E%3C%2Froot%3E%3C%2FmxGraphModel%3E%3C%2Fdiagram%3E%3C%2Fmxfile%3E";
    let decoded_file = decode_drawio_clipboard(encoded_file).expect("lowercase %3c mxfile");
    assert!(decoded_file.starts_with("<mxfile>"));
    assert_eq!(sniff(encoded_file), Some(Format::Drawio));

    assert_eq!(decode_drawio_clipboard("<mxfile/>"), None);
    assert_eq!(decode_drawio_clipboard("%3Cdiv%3Ehello%3C%2Fdiv%3E"), None);
    let too_big = format!("%3CmxGraphModel%3E{}", "a".repeat(MAX_TEXT_BYTES));
    assert_eq!(decode_drawio_clipboard(&too_big), None);
}

#[test]
fn excalidraw_clipboard_schema_is_sniffed_and_read() {
    let clipboard = r##"{
        "type": "excalidraw/clipboard",
        "elements": [
            {
                "id": "r1",
                "type": "rectangle",
                "x": 10,
                "y": 20,
                "width": 120,
                "height": 60,
                "angle": 0,
                "strokeColor": "#1e1e1e",
                "backgroundColor": "transparent",
                "strokeWidth": 2,
                "opacity": 100
            }
        ],
        "files": {}
    }"##;
    assert_eq!(sniff(clipboard), Some(Format::Excalidraw));
    let units = read_text(Format::Excalidraw, clipboard, &opts()).unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].elements.len(), 1);
    assert_eq!(units[0].elements[0].kind, "rect");
    assert_eq!(units[0].elements[0].style.stroke, "auto");
}

#[test]
fn docx_import_produces_theme_native_tables_and_text_legible_on_dark_theme() {
    let parts = docx_fixture();
    let mut units = read_package(Format::Docx, &parts, &opts()).unwrap();
    let dark = crate::render::Theme::on_paper(None, true);
    let mut saw_table = false;
    let mut saw_heading = false;
    for unit in &mut units {
        crate::contrast::adapt_imported_elements(&mut unit.elements, &dark);
        for e in &unit.elements {
            if e.kind == "table" {
                saw_table = true;
                assert_eq!(e.style.stroke, "auto");
                assert_eq!(e.style.fill, "auto");
                assert_eq!(e.style.text_color, None);
                let header = dark.table_header(e);
                let body_ink = dark.table_cell_text(e, false, header);
                assert!(crate::render::Theme::contrast_ratio(body_ink, dark.panel) >= 4.5);
            } else if e.kind == "text" {
                saw_heading = true;
                assert_eq!(e.style.stroke, "auto");
                assert_eq!(e.style.text_color, None);
            }
        }
    }
    assert!(saw_table && saw_heading);
}
