//! Drawing anchors in sheet points, using Excel's column-width and row-height metrics.
//!
//! Column widths are converted to pixels at a 7 px maximum digit width (Calibri 11, the default
//! font). Rows use their points height. Offsets are EMU. The result is points from the sheet's
//! top-left corner, 96 px per inch to 72 pt per inch.

use std::collections::BTreeMap;

use super::cells::Sheet;
use super::error::XlsxResult;
use super::parts::{
    PartSource, XmlNode, child, fetch, find_rel, malformed, named, read_rels, rel_attr,
    resolve_target, text_of, with_xml,
};
use super::ranges::{MAX_COL, MAX_ROW};

/// Objects per drawing part.
const MAX_OBJECTS: usize = 10_000;
const EMU_PER_PT: f64 = 12_700.0;
/// Maximum digit width of the default font, in pixels.
const MAX_DIGIT_PX: f64 = 7.0;
const DEFAULT_BASE_COL_WIDTH: u32 = 8;
const DEFAULT_ROW_PT: f64 = 15.0;
/// Anything above this in an anchor value is not a real position.
const MAX_ANCHOR_VALUE: f64 = 1e12;

/// Row and column metrics for one sheet, used to place anchors.
#[derive(Debug, Clone)]
pub(crate) struct Geometry {
    default_row_pt: f64,
    /// Explicit row heights by 1-based row, sorted. Hidden rows are zero.
    row_over: Vec<(u32, f64)>,
    default_col_px: f64,
    /// Column spans as (first, last, pixels), 1-based inclusive, sorted. Hidden spans are zero.
    col_over: Vec<(u32, u32, f64)>,
}

impl Geometry {
    pub(crate) fn from_sheet(sheet: &Sheet) -> Geometry {
        let default_row_pt = sheet.default_row_height.unwrap_or(DEFAULT_ROW_PT);
        let mut rows: BTreeMap<u32, f64> = sheet.row_heights.iter().copied().collect();
        for &r in &sheet.hidden_rows {
            rows.insert(r, 0.0);
        }
        let default_col_px = match sheet.default_col_width {
            Some(w) => width_px(w),
            None => {
                f64::from(sheet.base_col_width.unwrap_or(DEFAULT_BASE_COL_WIDTH)) * MAX_DIGIT_PX
                    + 5.0
            }
        };
        let col_over = sheet
            .cols
            .iter()
            .map(|c| (c.min, c.max, if c.hidden { 0.0 } else { width_px(c.width) }))
            .collect();
        Geometry {
            default_row_pt,
            row_over: rows.into_iter().collect(),
            default_col_px,
            col_over,
        }
    }

    /// Top edge of the 0-based row `index`, in points.
    pub(crate) fn row_top_pt(&self, index: u32) -> f64 {
        let mut y = self.default_row_pt * f64::from(index);
        for &(row, height) in &self.row_over {
            if row > index {
                break;
            }
            y += height - self.default_row_pt;
        }
        y
    }

    /// Left edge of the 0-based column `index`, in points.
    pub(crate) fn col_left_pt(&self, index: u32) -> f64 {
        let mut px = self.default_col_px * f64::from(index);
        for &(first, last, width) in &self.col_over {
            let (s, e) = (first - 1, last - 1);
            if s >= index {
                break;
            }
            let overlap = e.min(index - 1) - s + 1;
            px += (width - self.default_col_px) * f64::from(overlap);
        }
        px * 0.75
    }
}

/// Excel's pixel width for a stored column width in characters.
fn width_px(chars: f64) -> f64 {
    ((256.0 * chars + (128.0 / MAX_DIGIT_PX).trunc()) / 256.0 * MAX_DIGIT_PX).trunc()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjKind {
    Picture,
    Shape,
    Chart,
    Group,
    Connector,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DrawingObject {
    pub(crate) kind: ObjKind,
    pub(crate) name: String,
    /// x, y, width, height in points from the sheet's top-left corner.
    pub(crate) rect_pt: [f64; 4],
    /// Hidden objects are excluded unless the caller opted in.
    pub(crate) hidden: bool,
    /// The chart or image part this object uses, resolved to a package name.
    pub(crate) target: Option<String>,
    /// Visible part of a picture as `[x, y, w, h]` fractions, when `srcRect` crops it.
    pub(crate) crop: Option<[f32; 4]>,
}

fn read_num(node: XmlNode<'_, '_>, name: &'static str, part: &str) -> XlsxResult<f64> {
    let text = child(node, name).map(text_of).unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(0.0);
    }
    let v: f64 = text
        .trim()
        .parse()
        .map_err(|_| malformed(part, "anchor value is not numeric"))?;
    if !v.is_finite() || !(0.0..=MAX_ANCHOR_VALUE).contains(&v) {
        return Err(malformed(part, "anchor value out of range"));
    }
    Ok(v)
}

/// (column index, column offset pt, row index, row offset pt) of a from or to marker.
fn marker(node: XmlNode<'_, '_>, part: &str) -> XlsxResult<(u32, f64, u32, f64)> {
    let col = read_num(node, "col", part)?;
    let row = read_num(node, "row", part)?;
    if col >= f64::from(MAX_COL) || row >= f64::from(MAX_ROW) {
        return Err(malformed(part, "anchor cell out of range"));
    }
    Ok((
        col as u32,
        read_num(node, "colOff", part)? / EMU_PER_PT,
        row as u32,
        read_num(node, "rowOff", part)? / EMU_PER_PT,
    ))
}

fn anchor_rect(
    anchor: XmlNode<'_, '_>,
    kind: &str,
    geo: &Geometry,
    part: &str,
) -> XlsxResult<[f64; 4]> {
    let ext = || -> XlsxResult<(f64, f64)> {
        let e = child(anchor, "ext").ok_or_else(|| malformed(part, "anchor without ext"))?;
        let cx = e.attribute("cx").and_then(|v| v.parse::<f64>().ok());
        let cy = e.attribute("cy").and_then(|v| v.parse::<f64>().ok());
        match (cx, cy) {
            (Some(cx), Some(cy)) if cx >= 0.0 && cy >= 0.0 && cx.is_finite() && cy.is_finite() => {
                Ok((cx / EMU_PER_PT, cy / EMU_PER_PT))
            }
            _ => Err(malformed(part, "anchor ext is invalid")),
        }
    };
    match kind {
        "twoCellAnchor" => {
            let from =
                child(anchor, "from").ok_or_else(|| malformed(part, "anchor without from"))?;
            let to = child(anchor, "to").ok_or_else(|| malformed(part, "anchor without to"))?;
            let (c0, co0, r0, ro0) = marker(from, part)?;
            let (c1, co1, r1, ro1) = marker(to, part)?;
            let x0 = geo.col_left_pt(c0) + co0;
            let x1 = geo.col_left_pt(c1) + co1;
            let y0 = geo.row_top_pt(r0) + ro0;
            let y1 = geo.row_top_pt(r1) + ro1;
            Ok([x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)])
        }
        "oneCellAnchor" => {
            let from =
                child(anchor, "from").ok_or_else(|| malformed(part, "anchor without from"))?;
            let (c0, co0, r0, ro0) = marker(from, part)?;
            let (w, h) = ext()?;
            Ok([geo.col_left_pt(c0) + co0, geo.row_top_pt(r0) + ro0, w, h])
        }
        _ => {
            // absoluteAnchor: position in EMU from the sheet's top-left corner.
            let pos = child(anchor, "pos").ok_or_else(|| malformed(part, "anchor without pos"))?;
            let x = pos
                .attribute("x")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            let y = pos
                .attribute("y")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            let (w, h) = ext()?;
            Ok([x / EMU_PER_PT, y / EMU_PER_PT, w, h])
        }
    }
}

/// Reads an `a:srcRect` crop (`l`, `t`, `r`, `b` in 100,000ths) as crop fractions.
fn parse_crop(node: super::parts::XmlNode<'_, '_>) -> Option<[f32; 4]> {
    let read = |name: &str| -> Option<f64> {
        match node.attribute(name) {
            None => Some(0.0),
            Some(value) => value.parse::<f64>().ok(),
        }
    };
    let (l, t, r, b) = (read("l")?, read("t")?, read("r")?, read("b")?);
    if ![l, t, r, b].iter().all(|v| v.is_finite()) || l < 0.0 || t < 0.0 || r < 0.0 || b < 0.0 {
        return None;
    }
    let (l, t, r, b) = (l / 100_000.0, t / 100_000.0, r / 100_000.0, b / 100_000.0);
    let w = 1.0 - l - r;
    let h = 1.0 - t - b;
    (w > 0.0 && h > 0.0).then(|| [l as f32, t as f32, w as f32, h as f32])
}

/// Reads one drawing part and resolves each object's chart or image target.
pub(crate) fn parse_drawing(
    src: &dyn PartSource,
    part: &str,
    geo: &Geometry,
) -> XlsxResult<Vec<DrawingObject>> {
    let Some(bytes) = fetch(src, part)? else {
        return Ok(Vec::new());
    };
    let rels = read_rels(src, part)?;
    with_xml(&bytes, part, |doc| {
        let mut out = Vec::new();
        for anchor in doc.root_element().children().filter(|n| n.is_element()) {
            let kind_name = anchor.tag_name().name();
            if !matches!(
                kind_name,
                "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor"
            ) {
                continue;
            }
            let rect = anchor_rect(anchor, kind_name, geo, part)?;
            for obj in anchor.children().filter(|n| n.is_element()) {
                let kind = match obj.tag_name().name() {
                    "sp" => ObjKind::Shape,
                    "pic" => ObjKind::Picture,
                    "graphicFrame" => {
                        if obj
                            .descendants()
                            .any(|d| d.is_element() && d.tag_name().name() == "chart")
                        {
                            ObjKind::Chart
                        } else {
                            ObjKind::Other
                        }
                    }
                    "grpSp" => ObjKind::Group,
                    "cxnSp" => ObjKind::Connector,
                    "contentPart" => ObjKind::Other,
                    _ => continue,
                };
                if out.len() >= MAX_OBJECTS {
                    return Err(super::error::XlsxError::new(
                        "budget_exceeded",
                        format!("{part} has more than {MAX_OBJECTS} objects"),
                    ));
                }
                let props = obj
                    .descendants()
                    .find(|d| d.is_element() && d.tag_name().name() == "cNvPr");
                let name = props
                    .and_then(|p| p.attribute("name"))
                    .unwrap_or_default()
                    .to_owned();
                let hidden =
                    props.is_some_and(|p| matches!(p.attribute("hidden"), Some("1" | "true")));
                let rid = match kind {
                    ObjKind::Chart => obj
                        .descendants()
                        .find(|d| d.is_element() && d.tag_name().name() == "chart")
                        .and_then(|c| rel_attr(c, "id")),
                    ObjKind::Picture => obj
                        .descendants()
                        .find(|d| d.is_element() && d.tag_name().name() == "blip")
                        .and_then(|b| rel_attr(b, "embed")),
                    _ => None,
                };
                let target = match rid.and_then(|id| find_rel(&rels, &id).cloned()) {
                    Some(rel) if !rel.external => Some(resolve_target(part, &rel.target)?),
                    _ => None,
                };
                let crop = if kind == ObjKind::Picture {
                    obj.descendants()
                        .find(|d| d.is_element() && d.tag_name().name() == "srcRect")
                        .and_then(parse_crop)
                } else {
                    None
                };
                out.push(DrawingObject {
                    kind,
                    name,
                    rect_pt: rect,
                    hidden,
                    target,
                    crop,
                });
            }
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::super::cells::Sheet;
    use super::super::parts::MemoryParts;
    use super::*;

    #[test]
    fn default_metrics_match_excel() {
        // Default column: 8 chars + 5 px padding = 61 px = 45.75 pt. Default row 15 pt.
        let geo = Geometry::from_sheet(&Sheet::default());
        assert!((geo.col_left_pt(1) - 45.75).abs() < 1e-9);
        assert!((geo.row_top_pt(2) - 30.0).abs() < 1e-9);
    }

    #[test]
    fn custom_widths_hidden_and_heights_shift_anchors() {
        let mut sheet = Sheet::default();
        // Column A width 20 chars: floor((256*20+18)/256*7) = 140 px = 105 pt.
        sheet.cols.push(super::super::cells::ColSpan {
            min: 1,
            max: 1,
            width: 20.0,
            hidden: false,
        });
        // Column B hidden.
        sheet.cols.push(super::super::cells::ColSpan {
            min: 2,
            max: 2,
            width: 8.43,
            hidden: true,
        });
        sheet.row_heights.push((2, 30.0));
        sheet.hidden_rows.push(3);
        let geo = Geometry::from_sheet(&sheet);
        assert!(
            (geo.col_left_pt(1) - 105.0).abs() < 1e-9,
            "{}",
            geo.col_left_pt(1)
        );
        assert!(
            (geo.col_left_pt(2) - 105.0).abs() < 1e-9,
            "hidden B has zero width"
        );
        // Row 1 is 15 pt, row 2 is 30 pt, row 3 is hidden.
        assert!((geo.row_top_pt(2) - 45.0).abs() < 1e-9);
        assert!((geo.row_top_pt(3) - 45.0).abs() < 1e-9);
    }

    #[test]
    fn drawing_anchor_offsets_and_hidden_objects() {
        let sheet = Sheet::default();
        let geo = Geometry::from_sheet(&sheet);
        let xml = br#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
              xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
          <xdr:twoCellAnchor>
            <xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>2</xdr:row><xdr:rowOff>127000</xdr:rowOff></xdr:from>
            <xdr:to><xdr:col>3</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
            <xdr:sp><xdr:nvSpPr><xdr:cNvPr id="2" name="Box"/></xdr:nvSpPr></xdr:sp>
          </xdr:twoCellAnchor>
          <xdr:oneCellAnchor>
            <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
            <xdr:ext cx="952500" cy="952500"/>
            <xdr:pic><xdr:nvPicPr><xdr:cNvPr id="3" name="Logo" hidden="1"/></xdr:nvPicPr>
              <xdr:blipFill><a:blip r:embed="rId1"/></xdr:blipFill></xdr:pic>
          </xdr:oneCellAnchor>
          <xdr:twoCellAnchor>
            <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>6</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
            <xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>14</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
            <xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="4" name="Chart 1"/></xdr:nvGraphicFramePr>
              <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
                <c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId2"/>
              </a:graphicData></a:graphic></xdr:graphicFrame>
          </xdr:twoCellAnchor>
        </xdr:wsDr>"#;
        let src = MemoryParts::default()
            .with(
                "xl/drawings/drawing1.xml",
                &xml[..],
            )
            .with(
                "xl/drawings/_rels/drawing1.xml.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                  <Relationship Id="rId1" Type="http://x/image" Target="../media/image1.png"/>
                  <Relationship Id="rId2" Type="http://x/chart" Target="../charts/chart1.xml"/>
                </Relationships>"#,
            );
        let objs = parse_drawing(&src, "xl/drawings/drawing1.xml", &geo).unwrap();
        assert_eq!(objs.len(), 3);
        // Anchor from column B (index 1) at 45.75 pt, row 3 (index 2) at 30 pt plus 10 pt offset.
        let box_ = &objs[0];
        assert_eq!(box_.kind, ObjKind::Shape);
        assert!((box_.rect_pt[0] - 45.75).abs() < 1e-9);
        assert!((box_.rect_pt[1] - 40.0).abs() < 1e-9);
        assert!(!box_.hidden);
        assert!(objs[1].hidden);
        assert_eq!(objs[1].target.as_deref(), Some("xl/media/image1.png"));
        assert_eq!(objs[2].kind, ObjKind::Chart);
        assert_eq!(objs[2].target.as_deref(), Some("xl/charts/chart1.xml"));
        assert_eq!(objs[2].name, "Chart 1");
    }
}
