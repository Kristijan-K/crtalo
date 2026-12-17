//! Shape-tree walker: `sp`, `grpSp`, `cxnSp`, `pic` and `graphicFrame` → IR nodes (P11–P12).
//!
//! Placeholder geometry and text inherit from the layout, then the master, matched by
//! `idx` first and by type second. `p:style` references supply the theme fill, line and
//! font colour when the shape sets none of its own. Parts are read through `PartCache`
//! and never mutated during the walk.

use roxmltree::Node;

use super::charts;
use super::color::{self, Rgba, Scheme};
use super::error::{Diag, PptxError};
use super::ir::{Node as IrNode, Origin, Payload, Rect, ShapeData, Stroke};
use super::master::{self, LevelDefaults, SlideContext};
use super::rels;
use super::part::{PartCache, PartSource};
use super::rels::Rels;
use super::tables;
use super::text::{self, TextCtx};
use super::theme::Theme;
use super::transform::{self, Affine, IDENTITY};
use super::xml::{self, NS_A, NS_C, NS_P};

/// Maximum dotted key length, so deep nesting cannot exceed the 256-byte ObjectKey limit.
const MAX_KEY_BYTES: usize = 256;
/// Line width used for `p:style` lines when the theme line style is not parsed. Reported.
const STYLE_LINE_FALLBACK_PT: f64 = 0.75;

/// A placeholder defined on a layout or master: type, index, geometry and list styles.
#[derive(Debug, Clone, PartialEq)]
pub struct PhDef {
    pub ph_type: String,
    pub idx: Option<u32>,
    pub xfrm: Option<transform::Xfrm>,
    pub lst: Vec<LevelDefaults>,
}

/// Collects placeholder definitions from a layout or master `spTree`.
pub fn placeholder_defs(tree: Node<'_, '_>, scheme: &Scheme) -> Result<Vec<PhDef>, PptxError> {
    let mut out = Vec::new();
    for sp in tree.children().filter(|n| xml::is(*n, NS_P, "sp")) {
        let Some((ph_type, idx)) = placeholder_of(sp) else { continue };
        let xfrm = xfrm_of(sp, NS_P).map(transform::parse_xfrm).transpose()?;
        let lst = xml::child(sp, NS_P, "txBody")
            .and_then(|b| xml::child(b, NS_A, "lstStyle"))
            .map(|l| master::levels(Some(l), scheme))
            .unwrap_or_default();
        out.push(PhDef { ph_type, idx, xfrm, lst });
    }
    Ok(out)
}

/// Placeholder type (default `obj`) and index, if the shape is a placeholder.
fn placeholder_of(sp: Node<'_, '_>) -> Option<(String, Option<u32>)> {
    let ph = xml::child(xml::child(sp, NS_P, "nvSpPr")?, NS_P, "nvPr").and_then(|n| xml::child(n, NS_P, "ph"))?;
    let ty = ph.attribute("type").unwrap_or("obj").to_string();
    let idx = ph.attribute("idx").and_then(|v| v.parse::<u32>().ok());
    Some((ty, idx))
}

/// Family used to pick a master text style: `title`, `body` or `other`.
fn style_family(ph_type: &str) -> &'static str {
    match ph_type {
        "title" | "ctrTitle" => "title",
        "body" | "obj" | "subTitle" | "tbl" | "chart" => "body",
        _ => "other",
    }
}

fn find_ph<'a>(defs: &'a [PhDef], ph_type: &str, idx: Option<u32>) -> Option<&'a PhDef> {
    if let Some(d) = idx.and_then(|i| defs.iter().find(|d| d.idx == Some(i))) {
        return Some(d);
    }
    let fam = style_family(ph_type);
    defs.iter().find(|d| style_family(&d.ph_type) == fam)
}

/// Where a subtree's objects come from and where they go: rels for its part, origin,
/// the space→unit transform in force, and the enclosing group key.
#[derive(Clone, Copy)]
pub struct Scope<'r, 'p> {
    pub rels: &'r Rels,
    pub origin: Origin,
    pub base: Affine,
    pub parent: Option<&'p str>,
    /// Layout and master decoration: placeholders are templates and are not drawn.
    pub skip_placeholders: bool,
}

/// Shared state for one slide walk. Immutable inputs plus the growing output.
pub struct Walker<'a> {
    pub ctx: &'a SlideContext,
    pub theme: &'a Theme,
    pub layout_phs: &'a [PhDef],
    pub master_phs: &'a [PhDef],
    /// `p:presentation/p:defaultTextStyle` levels: the base for text boxes outside placeholders.
    pub default_text: &'a [LevelDefaults],
    pub nodes: Vec<IrNode>,
    pub diags: Vec<Diag>,
    z: u32,
}

impl<'a> Walker<'a> {
    pub fn new(
        ctx: &'a SlideContext,
        layout_phs: &'a [PhDef],
        master_phs: &'a [PhDef],
        default_text: &'a [LevelDefaults],
    ) -> Self {
        Self {
            ctx,
            theme: &ctx.theme,
            layout_phs,
            master_phs,
            default_text,
            nodes: Vec::new(),
            diags: Vec::new(),
            z: 0,
        }
    }

    /// Walks the children of one `spTree`. `skip_placeholders` is set for layout and master
    /// decoration, where placeholders are templates and never drawn.
    pub fn walk_tree<S: PartSource>(
        &mut self,
        cache: &PartCache<'_, S>,
        tree: Node<'_, '_>,
        scope: Scope<'_, '_>,
        prefix: &str,
        depth: usize,
    ) -> Result<(), PptxError> {
        xml::check_depth(tree)?;
        if depth > xml::MAX_DEPTH {
            return Err(PptxError::new("budget_exceeded", "group depth"));
        }
        // Keys count drawable children only, so nvGrpSpPr and grpSpPr do not shift indices.
        let drawable = tree.children().filter(|n| is_drawable(*n));
        for (i, el) in drawable.enumerate() {
            let key = if prefix.is_empty() { i.to_string() } else { format!("{prefix}.{i}") };
            if key.len() > MAX_KEY_BYTES {
                return Err(PptxError::new("budget_exceeded", "object key length"));
            }
            if scope.skip_placeholders && placeholder_of(el).is_some() {
                continue;
            }
            match el.tag_name().name() {
                "sp" => self.shape(el, scope, &key)?,
                "grpSp" => self.group(cache, el, scope, &key, depth)?,
                "cxnSp" => self.connector(el, scope, &key)?,
                "pic" => self.picture(el, scope, &key)?,
                "graphicFrame" => self.frame(cache, el, scope, &key)?,
                _ => {} // nvGrpSpPr, grpSpPr, extLst and unknown elements carry no drawable content
            }
        }
        Ok(())
    }

    fn push(
        &mut self,
        el: Node<'_, '_>,
        scope: Scope<'_, '_>,
        key: &str,
        xfrm: &transform::Xfrm,
        payload: Payload,
    ) {
        let c_nv = cnv_props(el);
        self.nodes.push(IrNode {
            key: key.to_string(),
            source_id: c_nv.id,
            name: c_nv.name,
            z: self.z,
            parent_group: scope.parent.map(str::to_string),
            rect: Rect { x: 0.0, y: 0.0, w: xfrm.ext[0], h: xfrm.ext[1] },
            transform: transform::mul(scope.base, transform::box_to_parent(xfrm)),
            hidden: c_nv.hidden,
            origin: scope.origin,
            payload,
        });
        self.z += 1;
    }

    /// Transform for a shape without its own `xfrm`: inherits from the layout or master placeholder.
    fn inherited_xfrm(&mut self, sp: Node<'_, '_>) -> Option<transform::Xfrm> {
        let (ty, idx) = placeholder_of(sp)?;
        find_ph(self.layout_phs, &ty, idx)
            .and_then(|d| d.xfrm)
            .or_else(|| find_ph(self.master_phs, &ty, idx).and_then(|d| d.xfrm))
    }

    fn shape(&mut self, sp: Node<'_, '_>, scope: Scope<'_, '_>, key: &str) -> Result<(), PptxError> {
        let placeholder = placeholder_of(sp).map(|(t, _)| t);
        let Some(xfrm) = self.xfrm_or_inherit(sp)? else {
            self.diags.push(Diag::warn("unplaced_shape", key.to_string()));
            return Ok(());
        };
        let sppr = xml::child(sp, NS_P, "spPr");
        let geom = sppr.and_then(|s| xml::child(s, NS_A, "custGeom"));
        let fill = self.fill_of(sp, sppr);
        let stroke = self.stroke_of(sp, sppr);
        if let Some(cg) = geom {
            let paths = xml::child(cg, NS_A, "pathLst")
                .map_or(0, |l| xml::children(l, NS_A, "path").count());
            self.push(sp, scope, key, &xfrm, Payload::CustomPath { paths, fill, stroke });
            return Ok(());
        }
        let preset = sppr
            .and_then(|s| xml::child(s, NS_A, "prstGeom"))
            .and_then(|g| g.attribute("prst"))
            .unwrap_or("rect")
            .to_string();
        let body = xml::child(sp, NS_P, "txBody");
        let text = body.map(|b| self.text_body(b, sp, placeholder.as_deref()));
        let vertical = body
            .and_then(|b| xml::child(b, NS_A, "bodyPr"))
            .and_then(|b| b.attribute("vert"))
            .map(str::to_string);
        let data = ShapeData { preset, fill, stroke, text, placeholder, vertical };
        self.push(sp, scope, key, &xfrm, Payload::Shape(data));
        Ok(())
    }

    fn xfrm_or_inherit(&mut self, el: Node<'_, '_>) -> Result<Option<transform::Xfrm>, PptxError> {
        if let Some(x) = xfrm_of(el, NS_P) {
            return transform::parse_xfrm(x).map(Some);
        }
        Ok(self.inherited_xfrm(el))
    }

    fn text_body(&self, body: Node<'_, '_>, sp: Node<'_, '_>, ph: Option<&str>) -> Vec<super::ir::Paragraph> {
        let shape_lst = xml::child(body, NS_A, "lstStyle")
            .map(|l| master::levels(Some(l), &self.ctx.scheme))
            .unwrap_or_default();
        let (layout_lst, master_lst) = match placeholder_of(sp) {
            Some((t, idx)) => (
                find_ph(self.layout_phs, &t, idx).map(|d| d.lst.clone()).unwrap_or_default(),
                find_ph(self.master_phs, &t, idx).map(|d| d.lst.clone()).unwrap_or_default(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        // Placeholders take their family's master style. Text boxes take the presentation
        // default text style, falling back to the master's otherStyle when none is present.
        let family_levels = match ph {
            Some(t) => match style_family(t) {
                "title" => self.ctx.text_styles.title.clone(),
                "body" => self.ctx.text_styles.body.clone(),
                _ => self.ctx.text_styles.other.clone(),
            },
            None if self.default_text.iter().any(|l| l.size_pt.is_some()) => self.default_text.to_vec(),
            None => self.ctx.text_styles.other.clone(),
        };
        // `p:style/a:fontRef` is the autoshape's own default text colour. It outranks the
        // presentation and master defaults below it, but not the shape's explicit list styles.
        let style_layer: Vec<LevelDefaults> = (0..9)
            .map(|_| LevelDefaults { color: style_colour(sp, "fontRef", &self.ctx.scheme), ..Default::default() })
            .collect();
        let layers = vec![shape_lst, style_layer, layout_lst, master_lst, family_levels];
        let tctx = TextCtx { layers: &layers, scheme: &self.ctx.scheme, theme: self.theme };
        text::paragraphs(body, &tctx)
    }

    fn fill_of(&self, sp: Node<'_, '_>, sppr: Option<Node<'_, '_>>) -> Option<Rgba> {
        if let Some(s) = sppr {
            if xml::child(s, NS_A, "noFill").is_some() {
                return None;
            }
            if let Some(f) = xml::child(s, NS_A, "solidFill") {
                return f.children().find(Node::is_element).and_then(|c| color::resolve(c, &self.ctx.scheme));
            }
        }
        // No explicit fill: the theme fill reference applies.
        style_colour(sp, "fillRef", &self.ctx.scheme)
    }

    fn stroke_of(&self, sp: Node<'_, '_>, sppr: Option<Node<'_, '_>>) -> Option<Stroke> {
        let ln = sppr.and_then(|s| xml::child(s, NS_A, "ln"));
        match ln {
            Some(l) if xml::child(l, NS_A, "noFill").is_some() => None,
            Some(l) => {
                let width_pt = line_width(l);
                let color = xml::child(l, NS_A, "solidFill")
                    .and_then(|f| f.children().find(Node::is_element))
                    .and_then(|c| color::resolve(c, &self.ctx.scheme))
                    .or_else(|| style_colour(sp, "lnRef", &self.ctx.scheme));
                color.map(|color| Stroke { width_pt, color })
            }
            None => style_colour(sp, "lnRef", &self.ctx.scheme)
                .map(|color| Stroke { width_pt: STYLE_LINE_FALLBACK_PT, color }),
        }
    }

    fn group<S: PartSource>(
        &mut self,
        cache: &PartCache<'_, S>,
        grp: Node<'_, '_>,
        scope: Scope<'_, '_>,
        key: &str,
        depth: usize,
    ) -> Result<(), PptxError> {
        let Some(x_node) = xml::child(grp, NS_P, "grpSpPr").and_then(|g| xml::child(g, NS_A, "xfrm")) else {
            self.diags.push(Diag::warn("group_without_transform", key.to_string()));
            return Ok(());
        };
        let xfrm = transform::parse_xfrm(x_node)?;
        let space = transform::parse_child_space(x_node)?;
        let group_to_parent = transform::box_to_parent(&xfrm);
        let child_to_box = transform::child_to_group_box(xfrm.ext, &space)?;
        self.push(grp, scope, key, &xfrm, Payload::Group);
        let child_base = transform::mul(scope.base, transform::mul(group_to_parent, child_to_box));
        let child_scope = Scope { base: child_base, parent: Some(key), skip_placeholders: false, ..scope };
        self.walk_tree(cache, grp, child_scope, key, depth + 1)
    }

    fn connector(&mut self, cxn: Node<'_, '_>, scope: Scope<'_, '_>, key: &str) -> Result<(), PptxError> {
        let Some(xfrm_node) = xfrm_of(cxn, NS_P) else {
            self.diags.push(Diag::warn("unplaced_connector", key.to_string()));
            return Ok(());
        };
        let xfrm = transform::parse_xfrm(xfrm_node)?;
        let sppr = xml::child(cxn, NS_P, "spPr");
        let preset = sppr
            .and_then(|s| xml::child(s, NS_A, "prstGeom"))
            .and_then(|g| g.attribute("prst"))
            .unwrap_or("line")
            .to_string();
        let links = xml::child(cxn, NS_P, "nvCxnSpPr").and_then(|n| xml::child(n, NS_P, "cNvCxnSpPr"));
        let start = links.and_then(|l| xml::child(l, NS_A, "stCxn")).and_then(site_of);
        let end = links.and_then(|l| xml::child(l, NS_A, "endCxn")).and_then(site_of);
        let stroke = self.stroke_of(cxn, sppr);
        let ln = sppr.and_then(|s| xml::child(s, NS_A, "ln"));
        let dash = ln
            .and_then(|l| xml::child(l, NS_A, "prstDash"))
            .and_then(|d| d.attribute("val"))
            .map(str::to_string);
        let start_head = ln
            .and_then(|l| xml::child(l, NS_A, "headEnd"))
            .and_then(|h| h.attribute("type"))
            .map(str::to_string);
        let end_head = ln
            .and_then(|l| xml::child(l, NS_A, "tailEnd"))
            .and_then(|h| h.attribute("type"))
            .map(str::to_string);
        self.push(
            cxn,
            scope,
            key,
            &xfrm,
            Payload::Connector { preset, start, end, stroke, dash, start_head, end_head },
        );
        Ok(())
    }

    fn picture(&mut self, pic: Node<'_, '_>, scope: Scope<'_, '_>, key: &str) -> Result<(), PptxError> {
        let Some(xfrm) = self.xfrm_or_inherit(pic)? else {
            self.diags.push(Diag::warn("unplaced_picture", key.to_string()));
            return Ok(());
        };
        let blip_fill = xml::child(pic, NS_P, "blipFill");
        let blip = blip_fill.and_then(|b| xml::child(b, NS_A, "blip"));
        let image_part = blip
            .and_then(|b| xml::rel_attr(b, "embed"))
            .and_then(|id| scope.rels.target_of(id, "image"))
            .map(str::to_string);
        if image_part.is_none() {
            self.diags.push(Diag::warn("missing_image", key.to_string()));
        }
        let crop = blip_fill
            .and_then(|b| xml::child(b, NS_A, "srcRect"))
            .map_or([0.0; 4], crop_of);
        self.push(pic, scope, key, &xfrm, Payload::Picture { image_part, crop });
        Ok(())
    }

    fn frame<S: PartSource>(
        &mut self,
        cache: &PartCache<'_, S>,
        frame: Node<'_, '_>,
        scope: Scope<'_, '_>,
        key: &str,
    ) -> Result<(), PptxError> {
        let Some(x_node) = xfrm_of(frame, NS_P) else {
            self.diags.push(Diag::warn("unplaced_frame", key.to_string()));
            return Ok(());
        };
        let xfrm = transform::parse_xfrm(x_node)?;
        let data = xml::child(frame, NS_A, "graphic").and_then(|g| xml::child(g, NS_A, "graphicData"));
        let uri = data.and_then(|d| d.attribute("uri")).unwrap_or("");
        let payload = match data {
            None => Payload::Unsupported { reason: "graphic_frame_without_data" },
            Some(d) => {
                if let Some(tbl) = xml::child(d, NS_A, "tbl") {
                    match tables::parse(tbl, &self.ctx.scheme) {
                        Ok(grid) => Payload::Table(grid),
                        Err(e) if e.code == "budget_exceeded" => Payload::Unsupported { reason: "table_over_budget" },
                        Err(e) => return Err(e),
                    }
                } else if let Some(c) = xml::child(d, NS_C, "chart") {
                    chart_payload(cache, c, scope.rels)?
                } else if uri.contains("diagram") {
                    Payload::Unsupported { reason: "smartart" }
                } else {
                    Payload::Unsupported { reason: "embedded_object" }
                }
            }
        };
        self.push(frame, scope, key, &xfrm, payload);
        Ok(())
    }
}

/// Presentation shape elements that produce drawable objects.
fn is_drawable(n: Node<'_, '_>) -> bool {
    n.is_element()
        && n.tag_name().namespace().and_then(xml::canonical_ns) == Some(NS_P)
        && matches!(n.tag_name().name(), "sp" | "grpSp" | "cxnSp" | "pic" | "graphicFrame")
}

fn chart_payload<S: PartSource>(
    cache: &PartCache<'_, S>,
    chart: Node<'_, '_>,
    rels: &Rels,
) -> Result<Payload, PptxError> {
    let Some(part) = xml::rel_attr(chart, "id").and_then(|id| rels.target_of(id, "chart")) else {
        return Ok(Payload::Unsupported { reason: "chart_relationship_missing" });
    };
    match cache.text(part) {
        None => Ok(Payload::Unsupported { reason: "chart_part_not_loaded" }),
        Some(text) => Ok(Payload::Chart(charts::parse(text)?)),
    }
}

/// Connector endpoint: target shape `id` and connection-site `idx`.
fn site_of(n: Node<'_, '_>) -> Option<(u32, u32)> {
    let id = n.attribute("id")?.parse::<u32>().ok()?;
    let idx = n.attribute("idx")?.parse::<u32>().ok()?;
    Some((id, idx))
}

fn crop_of(src: Node<'_, '_>) -> [f64; 4] {
    let get = |a: &str| {
        src.attribute(a)
            .and_then(|v| v.parse::<i64>().ok())
            .map_or(0.0, |v| v as f64 / 100_000.0)
    };
    [get("l"), get("t"), get("r"), get("b")]
}

fn line_width(ln: Node<'_, '_>) -> f64 {
    ln.attribute("w")
        .and_then(|v| v.parse::<i64>().ok())
        .map_or(0.75, |emu| emu as f64 / transform::EMU_PER_PT)
}

/// Colour from a `p:style` reference (`fillRef`, `lnRef`, `fontRef`) when its index is used.
fn style_colour(sp: Node<'_, '_>, which: &'static str, scheme: &Scheme) -> Option<Rgba> {
    let style = xml::child(sp, NS_P, "style")?;
    let r = xml::child(style, NS_A, which)?;
    if r.attribute("idx") == Some("0") {
        return None;
    }
    r.children().find(Node::is_element).and_then(|c| color::resolve(c, scheme))
}

/// The `a:xfrm` (or, for graphic frames, `p:xfrm`) that places a shape, picture, connector or frame.
fn xfrm_of<'a, 'input>(el: Node<'a, 'input>, ns: &'static str) -> Option<Node<'a, 'input>> {
    if el.tag_name().name() == "graphicFrame" {
        return xml::child(el, ns, "xfrm");
    }
    xml::child(xml::child(el, ns, "spPr")?, NS_A, "xfrm")
}

struct CnvProps {
    id: Option<u32>,
    name: String,
    hidden: bool,
}

fn cnv_props(el: Node<'_, '_>) -> CnvProps {
    let c = el
        .descendants()
        .find(|n| xml::is(*n, NS_P, "cNvPr"));
    CnvProps {
        id: c.and_then(|n| n.attribute("id")).and_then(|v| v.parse().ok()),
        name: c.and_then(|n| n.attribute("name")).unwrap_or("").to_string(),
        hidden: c.is_some_and(|n| matches!(n.attribute("hidden"), Some("1" | "true"))),
    }
}


/// `p:cSld/p:spTree` of a slide, layout or master root.
fn sp_tree<'a, 'input>(root: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    xml::child(root, NS_P, "cSld").and_then(|c| xml::child(c, NS_P, "spTree"))
}

/// Reads every drawable object of one slide in paint order: master decoration (when shown),
/// layout decoration (when shown), then slide content. Placeholders on the layout and master
/// are templates and are not drawn. Charts are preloaded here so the walk itself is read-only.
pub fn walk_slide<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    slide_part: &str,
    ctx: &SlideContext,
    default_text: &[LevelDefaults],
) -> Result<(Vec<IrNode>, Vec<Diag>), PptxError> {
    let layout = ctx
        .layout_part
        .clone()
        .ok_or_else(|| PptxError::new("dependency_missing", "layout"))?;
    let slide_rels = rels::load(cache, Some(slide_part))?;
    let layout_rels = rels::load(cache, Some(&layout))?;
    let master_rels = rels::load(cache, Some(&ctx.master_part))?;

    cache.require(slide_part)?;
    cache.require(&layout)?;
    cache.require(&ctx.master_part)?;
    for chart in slide_rels.targets_of_kind("chart") {
        cache.require(&chart)?;
    }

    // Immutable phase: every part is loaded, so the cache can be borrowed freely.
    let cache: &PartCache<'_, S> = cache;
    let slide_doc = xml::parse(cache.text(slide_part).unwrap_or_default())?;
    let layout_doc = xml::parse(cache.text(&layout).unwrap_or_default())?;
    let master_doc = xml::parse(cache.text(&ctx.master_part).unwrap_or_default())?;
    let (Some(slide_tree), Some(layout_tree), Some(master_tree)) = (
        sp_tree(slide_doc.root_element()),
        sp_tree(layout_doc.root_element()),
        sp_tree(master_doc.root_element()),
    ) else {
        return Err(PptxError::new("malformed_part", "missing spTree"));
    };
    let layout_defs = placeholder_defs(layout_tree, &ctx.scheme)?;
    let master_defs = placeholder_defs(master_tree, &ctx.scheme)?;

    let mut walker = Walker::new(ctx, &layout_defs, &master_defs, default_text);
    if ctx.show_master_shapes {
        let scope = Scope { rels: &master_rels, origin: Origin::Master, base: IDENTITY, parent: None, skip_placeholders: true };
        walker.walk_tree(cache, master_tree, scope, "m", 0)?;
    }
    if ctx.show_layout_shapes {
        let scope = Scope { rels: &layout_rels, origin: Origin::Layout, base: IDENTITY, parent: None, skip_placeholders: true };
        walker.walk_tree(cache, layout_tree, scope, "l", 0)?;
    }
    let scope = Scope { rels: &slide_rels, origin: Origin::Slide, base: IDENTITY, parent: None, skip_placeholders: false };
    walker.walk_tree(cache, slide_tree, scope, "", 0)?;
    Ok((walker.nodes, walker.diags))
}
