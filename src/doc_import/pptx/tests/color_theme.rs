//! Colour resolution and theme parsing (P10 theme inheritance inputs).

use std::collections::HashMap;

use super::super::color::{self, Scheme};
use super::super::theme;
use super::super::xml;

fn scheme() -> Scheme {
    let mut theme = HashMap::new();
    theme.insert("lt1".to_string(), [255, 255, 255]);
    theme.insert("dk1".to_string(), [0, 0, 0]);
    theme.insert("accent1".to_string(), [0x44, 0x72, 0xc4]);
    let mut clr_map = HashMap::new();
    clr_map.insert("bg1".to_string(), "lt1".to_string());
    clr_map.insert("tx1".to_string(), "dk1".to_string());
    Scheme { theme, clr_map }
}

fn resolve_xml(fragment: &str) -> Option<color::Rgba> {
    let text = format!(
        "<a:x xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">{fragment}</a:x>"
    );
    let doc = xml::parse(&text).unwrap();
    let node = doc.root_element().first_element_child().unwrap();
    color::resolve(node, &scheme())
}

#[test]
fn srgb_and_scheme_colours_resolve_through_the_colour_map() {
    assert_eq!(resolve_xml(r#"<a:srgbClr val="FF8000"/>"#).unwrap().rgb, [255, 128, 0]);
    // bg1 → lt1 → white; tx1 → dk1 → black.
    assert_eq!(resolve_xml(r#"<a:schemeClr val="bg1"/>"#).unwrap().rgb, [255, 255, 255]);
    assert_eq!(resolve_xml(r#"<a:schemeClr val="tx1"/>"#).unwrap().rgb, [0, 0, 0]);
}

#[test]
fn unknown_or_malformed_colours_are_not_guessed() {
    assert!(resolve_xml(r#"<a:schemeClr val="missingSlot"/>"#).is_none());
    assert!(resolve_xml(r#"<a:srgbClr val="GGGGGG"/>"#).is_none());
    assert!(resolve_xml(r#"<a:prstClr val="red"/>"#).is_none());
}

#[test]
fn alpha_and_unknown_modifiers() {
    let c = resolve_xml(r#"<a:srgbClr val="000000"><a:alpha val="50000"/><a:hueOff val="100"/></a:srgbClr>"#).unwrap();
    assert!((c.alpha - 0.5).abs() < 1e-9);
    assert_eq!(c.rgb, [0, 0, 0]);
}

#[test]
fn lum_mod_and_off_work_in_hsl() {
    // Mid grey 128 at lumMod 50% halves lightness: about 64.
    let c = resolve_xml(r#"<a:srgbClr val="808080"><a:lumMod val="50000"/></a:srgbClr>"#).unwrap();
    assert!((i32::from(c.rgb[0]) - 64).abs() <= 2, "got {:?}", c.rgb);
    // lumOff 100% on black gives white.
    let w = resolve_xml(r#"<a:srgbClr val="000000"><a:lumOff val="100000"/></a:srgbClr>"#).unwrap();
    assert_eq!(w.rgb, [255, 255, 255]);
}

#[test]
fn tint_lightens_and_shade_darkens() {
    let base = resolve_xml(r#"<a:srgbClr val="4472C4"/>"#).unwrap().rgb;
    let tint = resolve_xml(r#"<a:srgbClr val="4472C4"><a:tint val="50000"/></a:srgbClr>"#).unwrap().rgb;
    let shade = resolve_xml(r#"<a:srgbClr val="4472C4"><a:shade val="50000"/></a:srgbClr>"#).unwrap().rgb;
    for i in 0..3 {
        assert!(tint[i] >= base[i], "tint must not darken channel {i}");
        assert!(shade[i] <= base[i], "shade must not lighten channel {i}");
    }
}

#[test]
fn theme_reads_slots_and_literal_fonts_only() {
    let text = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="t">
      <a:themeElements>
        <a:clrScheme name="c">
          <a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1>
          <a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>
          <a:accent1><a:srgbClr val="4472C4"/></a:accent1>
        </a:clrScheme>
        <a:fontScheme name="f">
          <a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont>
          <a:minorFont><a:latin typeface="+mn-lt"/></a:minorFont>
        </a:fontScheme>
      </a:themeElements>
    </a:theme>"#;
    let t = theme::parse(text).unwrap();
    assert_eq!(t.colors.get("lt1"), Some(&[255, 255, 255]));
    assert_eq!(t.colors.get("accent1"), Some(&[0x44, 0x72, 0xc4]));
    assert_eq!(t.major_latin.as_deref(), Some("Calibri Light"));
    assert_eq!(t.minor_latin, None, "theme font references are not literal families");
}

#[test]
fn theme_with_no_elements_is_empty_not_an_error() {
    let t = theme::parse(r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#).unwrap();
    assert!(t.colors.is_empty());
}
