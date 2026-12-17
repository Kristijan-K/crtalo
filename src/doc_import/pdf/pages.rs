//! Page tree enumeration (in tree order, with inherited attributes) and the page-to-display
//! transform from D20: crop box ∩ media box, UserUnit, inherited Rotate, top-left point units.

use std::collections::HashSet;
use std::rc::Rc;

use super::document::Doc;
use super::error::{Fault, Res, Severity};
use super::lexer::{Obj, dict_get};

/// Inheritable attributes carried down the page tree.
#[derive(Clone, Default)]
struct Inherited {
    resources: Option<Rc<Obj>>,
    media: Option<[f64; 4]>,
    crop: Option<[f64; 4]>,
    rotate: Option<i64>,
}

#[derive(Clone)]
pub struct PageNode {
    /// One-based position in file (tree) order.
    pub ordinal: u32,
    pub dict: Rc<Obj>,
    pub resources: Option<Rc<Obj>>,
    pub media: [f64; 4],
    pub crop: [f64; 4],
    pub rotate: u32,
    pub user_unit: f64,
}

/// Enumerates leaf pages depth-first in tree order, bounded by `max_pages`.
pub fn collect(doc: &Doc<'_>) -> Res<Vec<PageNode>> {
    let catalog = doc.catalog()?;
    let root = catalog
        .as_dict()
        .and_then(|d| dict_get(d, "Pages"))
        .cloned()
        .ok_or(Fault::Malformed("catalog has no Pages"))?;
    let mut out = Vec::new();
    let mut visited = HashSet::new();
    let mut stack: Vec<(Obj, Inherited, u32)> = vec![(root, Inherited::default(), 0)];
    // Explicit stack in reverse so children come out in tree order.
    while let Some((node_ref, inh, depth)) = stack.pop() {
        if depth > 64 {
            doc.note("page_tree_depth", Severity::Warn, None, "page tree nested too deeply");
            continue;
        }
        if let Obj::Ref(n, _) = node_ref {
            if !visited.insert(n) {
                doc.note("page_tree_cycle", Severity::Warn, None, "page tree contains a cycle");
                continue;
            }
        }
        let node = doc.resolve(&node_ref)?;
        let Some(dict) = node.as_dict() else {
            doc.note("page_tree_node", Severity::Warn, None, "page tree node is not a dictionary");
            continue;
        };
        let inh = merge_inherited(doc, dict, inh)?;
        let kids = match doc.entry(dict, "Kids")? {
            Some(k) if k.as_array().is_some() => Some(k),
            _ => None,
        };
        let is_pages = dict_get(dict, "Type").and_then(Obj::as_name) == Some(b"Pages")
            || (kids.is_some() && dict_get(dict, "Type").and_then(Obj::as_name) != Some(b"Page"));
        if is_pages {
            let kids = kids.unwrap_or_else(|| Rc::new(Obj::Array(Vec::new())));
            let items = kids.as_array().unwrap_or(&[]);
            for child in items.iter().rev() {
                stack.push((child.clone(), inh.clone(), depth + 1));
            }
            continue;
        }
        if out.len() as u32 >= doc.lim.max_pages {
            return Err(Fault::Budget("page count"));
        }
        let media = inh.media.unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let crop = match inh.crop {
            Some(c) => intersect(c, media),
            None => media,
        };
        let (rotate, bad_rotate) = normalize_rotate(inh.rotate.unwrap_or(0));
        if bad_rotate {
            doc.note("rotate_invalid", Severity::Warn, Some(out.len() as u32 + 1), "Rotate is not a multiple of 90; treated as 0");
        }
        let user_unit = dict_get(dict, "UserUnit")
            .and_then(Obj::as_f64)
            .filter(|u| *u > 0.0 && u.is_finite())
            .unwrap_or(1.0);
        out.push(PageNode {
            ordinal: out.len() as u32 + 1,
            dict: node.clone(),
            resources: inh.resources.clone(),
            media,
            crop,
            rotate,
            user_unit,
        });
    }
    if out.is_empty() {
        return Err(Fault::Malformed("document has no pages"));
    }
    Ok(out)
}

fn merge_inherited(doc: &Doc<'_>, dict: &super::lexer::Dict, mut inh: Inherited) -> Res<Inherited> {
    if let Some(r) = doc.entry(dict, "Resources")? {
        if r.as_dict().is_some() {
            inh.resources = Some(r);
        }
    }
    if let Some(m) = dict_get(dict, "MediaBox").and_then(|o| rect4(o)) {
        inh.media = Some(m);
    }
    if let Some(c) = dict_get(dict, "CropBox").and_then(|o| rect4(o)) {
        inh.crop = Some(c);
    }
    if let Some(r) = dict_get(dict, "Rotate").and_then(Obj::as_i64) {
        inh.rotate = Some(r);
    }
    Ok(inh)
}

/// Normalized rectangle from a four-number array (order-independent).
pub fn rect4(o: &Obj) -> Option<[f64; 4]> {
    let v = o.as_nums(4)?;
    let (x0, x1) = (v[0].min(v[2]), v[0].max(v[2]));
    let (y0, y1) = (v[1].min(v[3]), v[1].max(v[3]));
    if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 || !(x1 - x0).is_finite() || !(y1 - y0).is_finite() {
        return None;
    }
    Some([x0, y0, x1, y1])
}

/// Intersection of the crop box with the media box. An empty intersection falls back to media.
fn intersect(c: [f64; 4], m: [f64; 4]) -> [f64; 4] {
    let r = [c[0].max(m[0]), c[1].max(m[1]), c[2].min(m[2]), c[3].min(m[3])];
    if r[2] - r[0] <= 0.0 || r[3] - r[1] <= 0.0 { m } else { r }
}

/// Rotate in {0, 90, 180, 270}; anything else is reported and treated as 0.
fn normalize_rotate(r: i64) -> (u32, bool) {
    let m = r.rem_euclid(360);
    if m % 90 == 0 { (m as u32, false) } else { (0, true) }
}

/// The transform from user space to display space for one page.
///
/// Follows the D20 rule: translate to the crop origin, multiply by UserUnit, then apply the
/// clockwise rotation in a top-left, y-down frame. Output is in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageGeom {
    x0: f64,
    y0: f64,
    uu: f64,
    /// Crop width and height in user space units after UserUnit scaling.
    w: f64,
    h: f64,
    rotate: u32,
}

impl PageGeom {
    pub fn new(page: &PageNode) -> Self {
        let c = page.crop;
        Self {
            x0: c[0],
            y0: c[1],
            uu: page.user_unit,
            w: (c[2] - c[0]) * page.user_unit,
            h: (c[3] - c[1]) * page.user_unit,
            rotate: page.rotate,
        }
    }

    /// Display size in points: width and height swap for 90 and 270.
    pub fn display_size(&self) -> [f64; 2] {
        match self.rotate {
            90 | 270 => [self.h, self.w],
            _ => [self.w, self.h],
        }
    }

    /// Maps one user-space point to display coordinates.
    pub fn map(&self, x: f64, y: f64) -> [f64; 2] {
        let xr = (x - self.x0) * self.uu;
        let yr = (y - self.y0) * self.uu;
        let (w, h) = (self.w, self.h);
        match self.rotate {
            90 => [yr, xr],
            180 => [w - xr, yr],
            270 => [h - yr, w - xr],
            _ => [xr, h - yr],
        }
    }

    /// The same mapping as a PDF-style affine `[a, b, c, d, e, f]` (x' = a·x + c·y + e).
    pub fn affine(&self) -> [f64; 6] {
        let o = self.map(0.0, 0.0);
        let ex = self.map(1.0, 0.0);
        let ey = self.map(0.0, 1.0);
        [ex[0] - o[0], ex[1] - o[1], ey[0] - o[0], ey[1] - o[1], o[0], o[1]]
    }
}

/// Page label used in manifests and diagnostics (page labels are not interpreted).
pub fn label(ordinal: u32) -> String {
    format!("Page {ordinal}")
}
