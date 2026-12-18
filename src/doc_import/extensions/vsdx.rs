//! X42: Visio drawings (`.vsdx`). Pages are read in relationship order; masters are expanded
//! from cached cells/geometry; PinX/PinY, LocPin, group transforms, unit conversion and page y
//! inversion produce native elements. Connect rows bind edges within their own page. ShapeSheet
//! formulas are never evaluated.

use super::build::{self, Out};
use super::opc::{self, Package, Rel};
use super::{MAX_DEPTH, Options, ReadError, ReadUnit, UnitKind};
use crate::scene::{Align, Arrowhead, Bindings, Dash, Font};
use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;

const EMU_PER_INCH: f32 = 96.0;

#[derive(Clone, Debug, Default)]
struct RawShape {
    id: String,
    master: Option<String>,
    shape_type: String,
    cells: HashMap<String, String>,
    sections: HashMap<String, HashMap<String, String>>,
    geometry_rows: Vec<String>,
    text: String,
    children: Vec<RawShape>,
    uncached_formula: u32,
}

#[derive(Clone, Copy, Debug)]
struct Mat {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    tx: f32,
    ty: f32,
}

impl Mat {
    fn identity() -> Self {
        Mat {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }

    fn mul(self, o: Mat) -> Mat {
        Mat {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            tx: self.a * o.tx + self.c * o.ty + self.tx,
            ty: self.b * o.tx + self.d * o.ty + self.ty,
        }
    }

    fn apply(self, p: [f32; 2]) -> [f32; 2] {
        [
            self.a * p[0] + self.c * p[1] + self.tx,
            self.b * p[0] + self.d * p[1] + self.ty,
        ]
    }

    fn scale(self) -> f32 {
        (self.a * self.a + self.b * self.b).sqrt().max(1e-6)
    }

    fn angle(self) -> f32 {
        self.b.atan2(self.a)
    }
}

#[derive(Clone, Debug)]
struct ConnectRow {
    from_sheet: String,
    from_cell: String,
    to_sheet: String,
}

pub fn read(package: &Package<'_>, options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let _ = options;
    let root_rels = package.root_rels()?;
    let doc_part = root_rels
        .iter()
        .find(|r| !r.external && (r.is("officeDocument") || r.is("document")))
        .map(|r| opc::resolve("", &r.target))
        .transpose()?
        .unwrap_or_else(|| "visio/document.xml".to_owned());
    let doc_xml = package.required_text(&doc_part)?;
    let doc = opc::parse_xml(&doc_xml)?;
    if doc.root_element().tag_name().name() != "VisioDocument" {
        return Err(ReadError::new(
            "not_vsdx",
            "the main part is not a Visio document",
        ));
    }
    let rels = package.rels(&doc_part)?;
    let rel_map: HashMap<String, Rel> = rels
        .iter()
        .filter(|r| !r.external)
        .map(|r| (r.id.clone(), r.clone()))
        .collect();
    let masters = read_masters(package, &doc, &doc_part, &rel_map)?;
    let root = doc.root_element();
    let pages_node = root
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "Pages")
        .or_else(|| {
            root.descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "Pages")
        });
    let pages: Vec<roxmltree::Node<'_, '_>> =
        pages_node.map(|n| opc::kids(n, "Page")).unwrap_or_default();
    if pages.len() > super::MAX_UNITS {
        return Err(ReadError::new(
            "too_many_units",
            "the drawing has too many pages",
        ));
    }
    let mut units = Vec::new();
    for (index, page_meta) in pages.into_iter().enumerate() {
        let ordinal = index as u32 + 1;
        let name = opc::attr(page_meta, "NameU")
            .or_else(|| opc::attr(page_meta, "Name"))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Page {ordinal}"));
        let rel = opc::kid(page_meta, "Rel").or_else(|| {
            page_meta
                .children()
                .find(|n| n.is_element() && n.tag_name().name() == "Rel")
        });
        let rel_id = rel.and_then(|r| opc::attr(r, "id")).ok_or_else(|| {
            ReadError::new(
                "missing_relationship",
                "a Visio page has no part relationship",
            )
        })?;
        let rel = rel_map.get(rel_id).ok_or_else(|| {
            ReadError::new(
                "missing_relationship",
                "a Visio page relationship is missing",
            )
        })?;
        let part = opc::resolve(&doc_part, &rel.target)?;
        let page_xml = package.required_text(&part)?;
        let page_doc = opc::parse_xml(&page_xml)?;
        let (page_w, page_h) = page_size(page_meta, page_doc.root_element());
        let size = [page_w * EMU_PER_INCH, page_h * EMU_PER_INCH];
        let shapes_node = page_doc
            .root_element()
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "Shapes")
            .or_else(|| {
                page_doc
                    .root_element()
                    .descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "Shapes")
            });
        let raw_shapes = match shapes_node {
            Some(node) => parse_shapes(node, 0)?,
            None => Vec::new(),
        };
        let connects = parse_connects(page_doc.root_element());
        let mut connects_by_sheet: HashMap<String, Vec<ConnectRow>> = HashMap::new();
        for c in connects {
            connects_by_sheet
                .entry(c.from_sheet.clone())
                .or_default()
                .push(c);
        }
        let key = format!("page-{ordinal}");
        let mut out = Out::new("x42", &key);
        let mut sheet_elements: HashMap<String, String> = HashMap::new();
        let mut pending: Vec<(usize, Option<String>, Option<String>)> = Vec::new();
        let mut missing_masters: HashSet<String> = HashSet::new();
        let mut formula_count = 0u32;
        let mut ctx = RenderCtx {
            masters: &masters,
            page_w,
            page_h,
            connects: &connects_by_sheet,
            sheet_elements: &mut sheet_elements,
            pending: &mut pending,
            missing_masters: &mut missing_masters,
            formula_count: &mut formula_count,
        };
        let mut first_id: Option<String> = None;
        for shape in &raw_shapes {
            let id = render_shape(&mut out, shape, &mut ctx, Mat::identity(), None, false, 0)?;
            if first_id.is_none() {
                first_id = id;
            }
        }
        drop(ctx);
        // Resolve connector bindings only against elements on this page.
        for (index, start_sheet, end_sheet) in pending {
            let self_id = out.elements[index].id.clone();
            let resolve = |sheet: Option<String>| {
                sheet
                    .and_then(|s| sheet_elements.get(&s).cloned())
                    .filter(|id| id != &self_id)
            };
            let start_id = resolve(start_sheet.clone());
            let end_id = resolve(end_sheet.clone());
            if (start_sheet.is_some() && start_id.is_none())
                || (end_sheet.is_some() && end_id.is_none())
            {
                out.warn(
                    "unbound_edge",
                    "a Visio connector refers to a shape that is not on its page",
                );
            }
            if start_id.is_some() || end_id.is_some() {
                out.elements[index].bindings = Some(Bindings {
                    start_id,
                    end_id,
                    ..Bindings::default()
                });
            }
        }
        if !missing_masters.is_empty() {
            out.warn(
                "missing_master",
                format!(
                    "{} master instances had no cached master and used their local cells",
                    missing_masters.len()
                ),
            );
        }
        if formula_count > 0 {
            out.warn(
                "formula_ignored",
                format!("{formula_count} ShapeSheet cells had formulas without cached values"),
            );
        }
        let _ = first_id;
        units.push(out.unit(&key, ordinal, &name, UnitKind::Scene, Some(size)));
    }
    Ok(units)
}

fn read_masters(
    package: &Package<'_>,
    doc: &roxmltree::Document<'_>,
    doc_part: &str,
    rel_map: &HashMap<String, Rel>,
) -> Result<HashMap<String, RawShape>, ReadError> {
    let mut out = HashMap::new();
    let masters_node = doc
        .root_element()
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "Masters");
    let Some(node) = masters_node else {
        return Ok(out);
    };
    for master in opc::kids(node, "Master") {
        let Some(id) = opc::attr(master, "ID").map(str::to_owned) else {
            continue;
        };
        let Some(rel_id) = opc::kid(master, "Rel").and_then(|r| opc::attr(r, "id")) else {
            continue;
        };
        let Some(rel) = rel_map.get(rel_id) else {
            continue;
        };
        let Ok(part) = opc::resolve(doc_part, &rel.target) else {
            continue;
        };
        let Some(xml) = package.text(&part)? else {
            continue;
        };
        let mdoc = opc::parse_xml(&xml)?;
        let shapes_node = mdoc
            .root_element()
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "Shapes")
            .or_else(|| {
                mdoc.root_element()
                    .descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "Shapes")
            });
        if let Some(shapes_node) = shapes_node {
            let shapes = parse_shapes(shapes_node, 0)?;
            if let Some(first) = shapes.into_iter().next() {
                out.insert(id, first);
            }
        }
    }
    Ok(out)
}

fn parse_shapes(node: roxmltree::Node<'_, '_>, depth: usize) -> Result<Vec<RawShape>, ReadError> {
    if depth > MAX_DEPTH {
        return Err(ReadError::new(
            "too_deep",
            "Visio shape groups nest deeper than 128 levels",
        ));
    }
    let mut out = Vec::new();
    for shape in opc::kids(node, "Shape") {
        out.push(parse_shape(shape, depth)?);
    }
    Ok(out)
}

fn parse_shape(node: roxmltree::Node<'_, '_>, depth: usize) -> Result<RawShape, ReadError> {
    if depth > MAX_DEPTH {
        return Err(ReadError::new(
            "too_deep",
            "Visio shape groups nest deeper than 128 levels",
        ));
    }
    let mut shape = RawShape {
        id: opc::attr(node, "ID")
            .or_else(|| opc::attr(node, "Id"))
            .unwrap_or("")
            .to_owned(),
        master: opc::attr(node, "Master").map(str::to_owned),
        shape_type: opc::attr(node, "Type").unwrap_or("Shape").to_owned(),
        ..RawShape::default()
    };
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "Cell" => parse_cell(&mut shape, child),
            "Section" => {
                let name = opc::attr(child, "N").unwrap_or("").to_owned();
                if name == "Geometry" {
                    for row in opc::kids(child, "Row") {
                        if let Some(t) = opc::attr(row, "T") {
                            shape.geometry_rows.push(t.to_owned());
                        }
                    }
                } else {
                    let section = shape.sections.entry(name).or_default();
                    for cell_child in child.children().filter(|n| n.is_element()) {
                        match cell_child.tag_name().name() {
                            "Cell" => {
                                if let (Some(n), Some(v)) =
                                    (opc::attr(cell_child, "N"), opc::attr(cell_child, "V"))
                                {
                                    section.insert(n.to_owned(), v.to_owned());
                                } else if opc::attr(cell_child, "F").is_some() {
                                    shape.uncached_formula += 1;
                                }
                            }
                            "Row" => {
                                for cell in opc::kids(cell_child, "Cell") {
                                    if let (Some(n), Some(v)) =
                                        (opc::attr(cell, "N"), opc::attr(cell, "V"))
                                    {
                                        section.insert(n.to_owned(), v.to_owned());
                                    } else if opc::attr(cell, "F").is_some() {
                                        shape.uncached_formula += 1;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "Text" => {
                shape.text = build::clean(&opc::text_of(child), super::MAX_LABEL_BYTES);
            }
            "Shapes" => {
                shape.children = parse_shapes(child, depth + 1)?;
            }
            _ => {}
        }
    }
    Ok(shape)
}

fn parse_cell(shape: &mut RawShape, cell: roxmltree::Node<'_, '_>) {
    let Some(n) = opc::attr(cell, "N") else {
        return;
    };
    if let Some(v) = opc::attr(cell, "V") {
        shape.cells.insert(n.to_owned(), v.to_owned());
    } else if opc::attr(cell, "F").is_some() {
        shape.uncached_formula += 1;
    }
}

fn parse_connects(root: roxmltree::Node<'_, '_>) -> Vec<ConnectRow> {
    root.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "Connect")
        .filter_map(|node| {
            Some(ConnectRow {
                from_sheet: opc::attr(node, "FromSheet")?.to_owned(),
                from_cell: opc::attr(node, "FromCell").unwrap_or("").to_owned(),
                to_sheet: opc::attr(node, "ToSheet")?.to_owned(),
            })
        })
        .collect()
}

fn page_size(page_meta: roxmltree::Node<'_, '_>, page_root: roxmltree::Node<'_, '_>) -> (f32, f32) {
    let find = |n: &str| -> Option<f32> {
        let cell = page_meta
            .descendants()
            .filter(|d| d.is_element() && d.tag_name().name() == "Cell")
            .find(|d| opc::attr(*d, "N") == Some(n))
            .or_else(|| {
                page_root
                    .descendants()
                    .filter(|d| d.is_element() && d.tag_name().name() == "Cell")
                    .find(|d| {
                        opc::attr(*d, "N") == Some(n)
                            && d.parent().is_some_and(|p| {
                                p.tag_name().name() == "PageSheet"
                                    || p.parent()
                                        .is_some_and(|pp| pp.tag_name().name() == "PageSheet")
                            })
                    })
            });
        cell.and_then(|c| opc::attr(c, "V"))
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0 && *v <= 10_000.0)
    };
    (
        find("PageWidth").unwrap_or(8.5),
        find("PageHeight").unwrap_or(11.0),
    )
}

fn cell_f32(shape: &RawShape, name: &str) -> Option<f32> {
    shape
        .cells
        .get(name)?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn cell_color(shape: &RawShape, section: &str, name: &str) -> Option<String> {
    shape
        .sections
        .get(section)?
        .get(name)
        .and_then(|v| build::colour(v))
}

fn angle_degrees(shape: &RawShape) -> f32 {
    let Some(raw) = shape
        .cells
        .get("Angle")
        .and_then(|v| v.trim().parse::<f32>().ok())
    else {
        return 0.0;
    };
    if !raw.is_finite() {
        return 0.0;
    }
    if raw.abs() <= TAU + 0.01 && (raw.fract().abs() > 1e-6 && raw.abs() > 1e-6) {
        raw.to_degrees()
    } else if raw.abs() <= 0.0001 {
        0.0
    } else {
        raw
    }
}

fn local_matrix(shape: &RawShape) -> Mat {
    let w = cell_f32(shape, "Width").unwrap_or(1.0).abs();
    let h = cell_f32(shape, "Height").unwrap_or(0.5).abs();
    let pinx = cell_f32(shape, "PinX").unwrap_or(w / 2.0);
    let piny = cell_f32(shape, "PinY").unwrap_or(h / 2.0);
    let locx = cell_f32(shape, "LocPinX").unwrap_or(w / 2.0);
    let locy = cell_f32(shape, "LocPinY").unwrap_or(h / 2.0);
    let rad = angle_degrees(shape).to_radians();
    let (sin, cos) = rad.sin_cos();
    let mut flip_x = 1.0_f32;
    let mut flip_y = 1.0_f32;
    if shape.cells.get("FlipX").is_some_and(|v| v == "1") {
        flip_x = -1.0;
    }
    if shape.cells.get("FlipY").is_some_and(|v| v == "1") {
        flip_y = -1.0;
    }
    let a = cos * flip_x;
    let b = sin * flip_x;
    let c = -sin * flip_y;
    let d = cos * flip_y;
    Mat {
        a,
        b,
        c,
        d,
        tx: pinx - (a * locx + c * locy),
        ty: piny - (b * locx + d * locy),
    }
}

fn resolve_master(
    shape: &RawShape,
    masters: &HashMap<String, RawShape>,
    missing: &mut HashSet<String>,
    depth: usize,
) -> RawShape {
    let Some(master_id) = &shape.master else {
        return shape.clone();
    };
    if depth > MAX_DEPTH {
        return shape.clone();
    }
    let Some(proto) = masters.get(master_id) else {
        missing.insert(master_id.clone());
        return shape.clone();
    };
    let mut merged = resolve_master(proto, masters, missing, depth + 1);
    merged.id = shape.id.clone();
    merged.master = None;
    merged.shape_type = shape.shape_type.clone();
    for (k, v) in &shape.cells {
        merged.cells.insert(k.clone(), v.clone());
    }
    for (k, section) in &shape.sections {
        let target = merged.sections.entry(k.clone()).or_default();
        for (ck, cv) in section {
            target.insert(ck.clone(), cv.clone());
        }
    }
    if !shape.geometry_rows.is_empty() {
        merged.geometry_rows = shape.geometry_rows.clone();
    }
    if !shape.text.trim().is_empty() {
        merged.text = shape.text.clone();
    }
    if !shape.children.is_empty() {
        merged.children = shape.children.clone();
    }
    merged.uncached_formula += shape.uncached_formula;
    merged
}

struct RenderCtx<'a> {
    masters: &'a HashMap<String, RawShape>,
    page_w: f32,
    page_h: f32,
    connects: &'a HashMap<String, Vec<ConnectRow>>,
    sheet_elements: &'a mut HashMap<String, String>,
    pending: &'a mut Vec<(usize, Option<String>, Option<String>)>,
    missing_masters: &'a mut HashSet<String>,
    formula_count: &'a mut u32,
}

fn render_shape(
    out: &mut Out,
    raw: &RawShape,
    ctx: &mut RenderCtx<'_>,
    parent: Mat,
    group: Option<String>,
    _in_group: bool,
    depth: usize,
) -> Result<Option<String>, ReadError> {
    if depth > MAX_DEPTH {
        return Err(ReadError::new(
            "too_deep",
            "Visio shape groups nest deeper than 128 levels",
        ));
    }
    let shape = resolve_master(raw, ctx.masters, ctx.missing_masters, 0);
    *ctx.formula_count = ctx.formula_count.saturating_add(shape.uncached_formula);
    let local = local_matrix(&shape);
    let combined = parent.mul(local);
    let has_begin_end = shape.cells.contains_key("BeginX")
        || shape.cells.contains_key("EndX")
        || shape.cells.contains_key("BeginY")
        || shape.cells.contains_key("EndY");
    let connects = ctx.connects.get(&shape.id);
    let is_connector = has_begin_end || connects.is_some();

    let mut first_element: Option<String> = if is_connector {
        let begin = [
            cell_f32(&shape, "BeginX").unwrap_or_else(|| cell_f32(&shape, "PinX").unwrap_or(0.0)),
            cell_f32(&shape, "BeginY").unwrap_or_else(|| cell_f32(&shape, "PinY").unwrap_or(0.0)),
        ];
        let end = [
            cell_f32(&shape, "EndX").unwrap_or_else(|| {
                cell_f32(&shape, "PinX").unwrap_or(0.0) + cell_f32(&shape, "Width").unwrap_or(1.0)
            }),
            cell_f32(&shape, "EndY").unwrap_or_else(|| cell_f32(&shape, "PinY").unwrap_or(0.0)),
        ];
        let b = to_screen(parent.apply(begin), ctx.page_h);
        let e = to_screen(parent.apply(end), ctx.page_h);
        if (b[0] - e[0]).abs() > 0.001 || (b[1] - e[1]).abs() > 0.001 {
            out.push(
                "arrow",
                [
                    b[0].min(e[0]),
                    b[1].min(e[1]),
                    (b[0] - e[0]).abs(),
                    (b[1] - e[1]).abs(),
                ],
            )?;
            let idx = out.elements.len() - 1;
            let el = &mut out.elements[idx];
            el.points = vec![
                [
                    build::finite(b[0] - b[0].min(e[0])),
                    build::finite(b[1] - b[1].min(e[1])),
                ],
                [
                    build::finite(e[0] - b[0].min(e[0])),
                    build::finite(e[1] - b[1].min(e[1])),
                ],
            ];
            apply_visio_style(el, &shape);
            el.style.fill = "transparent".into();
            el.style.arrow_end = Some(Arrowhead::Arrow);
            if let Some(g) = &group {
                el.group = Some(g.clone());
            }
            let element_id = el.id.clone();
            ctx.sheet_elements
                .insert(shape.id.clone(), element_id.clone());
            if let Some(rows) = connects {
                let mut start = None;
                let mut end_target = None;
                for row in rows {
                    let c = row.from_cell.to_ascii_lowercase();
                    if c.contains("begin") {
                        start = Some(row.to_sheet.clone());
                    } else if c.contains("end") {
                        end_target = Some(row.to_sheet.clone());
                    } else if start.is_none() {
                        start = Some(row.to_sheet.clone());
                    } else if end_target.is_none() {
                        end_target = Some(row.to_sheet.clone());
                    }
                }
                ctx.pending.push((idx, start, end_target));
            }
            Some(element_id)
        } else {
            None
        }
    } else {
        let w = cell_f32(&shape, "Width").unwrap_or(1.0).abs();
        let h = cell_f32(&shape, "Height").unwrap_or(0.5).abs();
        let is_group_container = !shape.children.is_empty()
            && shape.text.trim().is_empty()
            && shape.geometry_rows.is_empty()
            && shape.sections.is_empty();
        let has_content = !is_group_container
            && (!shape.text.trim().is_empty()
                || !shape.geometry_rows.is_empty()
                || !shape.sections.is_empty()
                || shape.cells.contains_key("PinX")
                || shape.cells.contains_key("PinY"));
        if has_content && (w > 0.0 || h > 0.0) {
            let center = combined.apply([w / 2.0, h / 2.0]);
            let cs = to_screen(center, ctx.page_h);
            let scale = combined.scale();
            let w_px = (w * EMU_PER_INCH * scale).max(0.0);
            let h_px = (h * EMU_PER_INCH * scale).max(0.0);
            let kind = if shape
                .geometry_rows
                .iter()
                .any(|r| r.contains("Ellipse") || r.contains("EllipticalArc"))
            {
                "ellipse"
            } else if !shape.text.trim().is_empty() && shape.geometry_rows.is_empty() {
                "text"
            } else {
                "rect"
            };
            let rect = [cs[0] - w_px / 2.0, cs[1] - h_px / 2.0, w_px, h_px];
            out.push(
                kind,
                [
                    build::finite(rect[0]),
                    build::finite(rect[1]),
                    build::finite(rect[2]),
                    build::finite(rect[3]),
                ],
            )?;
            let idx = out.elements.len() - 1;
            let el = &mut out.elements[idx];
            if !shape.text.trim().is_empty() {
                el.label = Some(build::clean(&shape.text, super::MAX_LABEL_BYTES));
            }
            apply_visio_style(el, &shape);
            let screen_rotation = (-combined.angle().to_degrees()).rem_euclid(360.0);
            if screen_rotation != 0.0 && screen_rotation != 360.0 {
                el.rotation = screen_rotation;
            }
            if let Some(g) = &group {
                el.group = Some(g.clone());
            }
            let id = el.id.clone();
            ctx.sheet_elements.insert(shape.id.clone(), id.clone());
            Some(id)
        } else {
            None
        }
    };

    let child_group = if !shape.children.is_empty() {
        let gid = format!("x42-grp-{}", build::sanitize_key(&shape.id));
        // If this shape was itself an element in an outer group, keep the inner group on children.
        Some(gid)
    } else {
        group.clone()
    };
    for child in &shape.children {
        let child_id = render_shape(
            out,
            child,
            ctx,
            combined,
            child_group.clone(),
            true,
            depth + 1,
        )?;
        if first_element.is_none() {
            first_element = child_id;
        }
    }
    if let Some(first) = &first_element {
        ctx.sheet_elements
            .entry(shape.id.clone())
            .or_insert_with(|| first.clone());
    }
    Ok(first_element)
}

fn to_screen(p: [f32; 2], page_h: f32) -> [f32; 2] {
    [
        build::finite(p[0] * EMU_PER_INCH),
        build::finite((page_h - p[1]) * EMU_PER_INCH),
    ]
}

fn apply_visio_style(el: &mut crate::scene::Element, shape: &RawShape) {
    if let Some(section) = shape.sections.get("Fill") {
        let pattern = section.get("FillPattern").map(String::as_str);
        if pattern == Some("0") {
            el.style.fill = "transparent".into();
        } else if let Some(c) = section.get("FillForegnd").and_then(|v| build::colour(v)) {
            el.style.fill = c;
        }
        if pattern == Some("0") && el.kind != "text" && el.kind != "line" {
            el.style.fill = "transparent".into();
        }
    }
    if let Some(section) = shape.sections.get("Line") {
        if section.get("LinePattern").is_some_and(|v| v == "0") {
            el.style.stroke = "transparent".into();
        } else if let Some(c) = section.get("LineColor").and_then(|v| build::colour(v)) {
            if el.style.fill == "transparent" && c.eq_ignore_ascii_case("#000000") {
                el.style.stroke = "auto".into();
            } else {
                el.style.stroke = c;
            }
        }
        if let Some(w) = section
            .get("LineWeight")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
        {
            let px = if w <= 5.0 {
                w * EMU_PER_INCH
            } else {
                w / 72.0 * EMU_PER_INCH
            };
            el.style.stroke_width = px.clamp(0.0, 100.0);
        }
        match section.get("LinePattern").map(String::as_str) {
            Some("2") => el.style.dash = Dash::Dashed,
            Some("3" | "4") => el.style.dash = Dash::Dotted,
            _ => {}
        }
    }
    if let Some(section) = shape.sections.get("Character") {
        if let Some(c) = section.get("Color").and_then(|v| build::colour(v)) {
            if el.style.fill == "transparent" && c.eq_ignore_ascii_case("#000000") {
                el.style.text_color = None;
            } else {
                el.style.text_color = Some(c);
            }
        }
        if let Some(size) = section
            .get("Size")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
        {
            let px = if size <= 4.0 {
                size * EMU_PER_INCH
            } else {
                size
            };
            el.style.font_size = Some(px.clamp(1.0, 2_000.0));
        }
        if let Some(font) = section.get("Font").and_then(|v| v.parse::<i32>().ok()) {
            el.style.font = Some(if font == 1 { Font::Sans } else { Font::Sans });
        }
    }
    if let Some(section) = shape.sections.get("TextBlock") {
        if let Some(align) = section.get("HorzAlign").map(String::as_str) {
            el.style.align = match align {
                "1" => Some(Align::Center),
                "2" => Some(Align::Right),
                _ => Some(Align::Left),
            };
        }
    }
    if let Some(c) = cell_color(shape, "Fill", "FillForegnd") {
        if !el.style.fill.eq("transparent") {
            el.style.fill = c;
        }
    }
}
