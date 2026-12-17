//! Transform composition: flips, rotation about the box centre, group child spaces (P11).

use super::super::transform::{self, apply, box_to_parent, child_to_group_box, mul, ChildSpace, Xfrm};
use super::super::xml;

const NS: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";

fn xfrm_of(fragment: &str) -> Xfrm {
    let text = format!("<p:sp {NS} xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">{fragment}</p:sp>");
    let doc = xml::parse(&text).unwrap();
    let node = doc.root_element().first_element_child().unwrap();
    transform::parse_xfrm(node).unwrap()
}

fn close(a: (f64, f64), b: (f64, f64)) {
    assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{a:?} != {b:?}");
}

#[test]
fn emu_offsets_and_extents_convert_to_points() {
    // 914,400 EMU = 1 inch = 72 pt.
    let x = xfrm_of(r#"<a:xfrm><a:off x="914400" y="1828800"/><a:ext cx="1828800" cy="914400"/></a:xfrm>"#);
    assert_eq!(x.off, [72.0, 144.0]);
    assert_eq!(x.ext, [144.0, 72.0]);
}

#[test]
fn rotation_is_clockwise_about_the_box_centre() {
    // rot = 90° (5,400,000). A 100×50 box at (10,20) rotates about its centre (60,45).
    let x = xfrm_of(r#"<a:xfrm rot="5400000"><a:off x="127000" y="254000"/><a:ext cx="1270000" cy="635000"/></a:xfrm>"#);
    assert!((x.rot_deg - 90.0).abs() < 1e-9);
    // Top-left corner (0,0) is 50 left and 25 above the centre; 90° clockwise sends it to (+25,-50) about the centre.
    close(apply(box_to_parent(&x), (0.0, 0.0)), (85.0, -5.0));
}

#[test]
fn flips_mirror_the_box_before_rotation() {
    let x = xfrm_of(r#"<a:xfrm flipH="1"><a:ext cx="1270000" cy="1270000"/></a:xfrm>"#);
    close(apply(box_to_parent(&x), (0.0, 0.0)), (100.0, 0.0));
    close(apply(box_to_parent(&x), (100.0, 100.0)), (0.0, 100.0));
}

#[test]
fn group_child_space_scales_and_translates_children() {
    // Group at (10,20), 100×50 on the slide, child space 200×100 starting at (0,0).
    let space = ChildSpace { ch_off: [0.0, 0.0], ch_ext: [200.0, 100.0] };
    let to_box = child_to_group_box([100.0, 50.0], &space).unwrap();
    let group = Xfrm { off: [10.0, 20.0], ext: [100.0, 50.0], rot_deg: 0.0, flip_h: false, flip_v: false };
    let to_parent = mul(box_to_parent(&group), to_box);
    // Child at (100,50) in child space lands at the group box centre-right: (50,25) in box, (60,45) on the slide.
    close(apply(to_parent, (100.0, 50.0)), (60.0, 45.0));
}

#[test]
fn singular_group_mapping_is_rejected_not_divided() {
    let space = ChildSpace { ch_off: [0.0, 0.0], ch_ext: [0.0, 100.0] };
    assert_eq!(child_to_group_box([100.0, 50.0], &space).unwrap_err().code, "singular_group_mapping");
}

#[test]
fn negative_extent_is_malformed() {
    let text = format!("<a:xfrm {NS}><a:ext cx=\"-5\" cy=\"5\"/></a:xfrm>");
    let doc = xml::parse(&text).unwrap();
    assert_eq!(transform::parse_xfrm(doc.root_element()).unwrap_err().code, "malformed_attribute");
}
