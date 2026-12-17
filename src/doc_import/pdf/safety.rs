//! Visibility safety (D22). Text that a later opaque object completely covers is removed, never
//! exposed. Partly covered or uncertainly covered text is kept as an unreadable region.

use std::collections::HashMap;

use super::content::Scan;
use super::display::{RectPt, rect_area, rect_contains, rect_intersect};

/// A later object that can hide what it covers.
struct Occluder {
    rect: RectPt,
    order: u32,
    /// Opaque, axis-aligned and fully known: it hides what it fully covers.
    opaque: bool,
}

/// Overlap fraction above which partial coverage makes text unreadable here.
const PARTIAL_FRACTION: f64 = 0.15;
/// Tolerance in points when deciding that a box lies fully inside an opaque shape.
const CONTAIN_TOL: f64 = 0.5;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct OcclusionReport {
    /// Glyphs removed because an opaque object fully covers them.
    pub suppressed: u32,
    /// Glyphs flagged as unreadable because coverage is partial or uncertain.
    pub flagged: u32,
    /// Bounding boxes of removed glyphs, so the covered region can be recorded without exposing text.
    pub covered: Vec<RectPt>,
}

/// Applies occlusion to glyphs. Only objects painted after a glyph can cover it.
pub fn apply_occlusion(scan: &mut Scan, page_size: [f64; 2]) -> OcclusionReport {
    let mut report = OcclusionReport::default();
    let mut occ: Vec<Occluder> = Vec::new();
    for p in &scan.paths {
        if p.opaque || p.uncertain {
            occ.push(Occluder { rect: p.bbox, order: p.order, opaque: p.opaque });
        }
    }
    for i in &scan.images {
        if i.opaque || i.uncertain {
            occ.push(Occluder { rect: i.bbox, order: i.order, opaque: i.opaque });
        }
    }
    if occ.is_empty() || scan.glyphs.is_empty() {
        return report;
    }

    // Uniform grid over the page: each occluder is indexed by the cells it overlaps.
    let cell = (page_size[0].max(page_size[1]) / 48.0).max(8.0);
    let key = |v: f64| (v / cell).floor() as i64;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (idx, o) in occ.iter().enumerate() {
        let (x0, y0, x1, y1) = (key(o.rect[0]), key(o.rect[1]), key(o.rect[2]), key(o.rect[3]));
        if (x1 - x0 + 1) * (y1 - y0 + 1) > 4096 {
            // Huge occluder: index it everywhere it could be checked by keeping it in one bucket.
            grid.entry((i64::MIN, i64::MIN)).or_default().push(idx);
            continue;
        }
        for gx in x0..=x1 {
            for gy in y0..=y1 {
                grid.entry((gx, gy)).or_default().push(idx);
            }
        }
    }

    let mut drop = vec![false; scan.glyphs.len()];
    for (gi, g) in scan.glyphs.iter_mut().enumerate() {
        let b = g.bbox();
        let area = rect_area(&b);
        if area <= 1e-9 {
            continue;
        }
        let mut cands: Vec<usize> = Vec::new();
        for gx in key(b[0])..=key(b[2]) {
            for gy in key(b[1])..=key(b[3]) {
                if let Some(v) = grid.get(&(gx, gy)) {
                    cands.extend_from_slice(v);
                }
            }
        }
        if let Some(v) = grid.get(&(i64::MIN, i64::MIN)) {
            cands.extend_from_slice(v);
        }
        cands.sort_unstable();
        cands.dedup();
        let mut covered = false;
        let mut partial = false;
        for oi in cands {
            let o = &occ[oi];
            if o.order <= g.order {
                continue;
            }
            if o.opaque && rect_contains(&o.rect, &b, CONTAIN_TOL) {
                covered = true;
                break;
            }
            let ia = rect_area(&rect_intersect(&o.rect, &b));
            if ia > PARTIAL_FRACTION * area {
                partial = true;
            }
        }
        if covered {
            drop[gi] = true;
            report.covered.push(b);
        } else if partial && !g.unreadable {
            g.unreadable = true;
            report.flagged += 1;
        }
    }
    let mut i = 0usize;
    scan.glyphs.retain(|_| {
        let keep = !drop[i];
        i += 1;
        keep
    });
    report.suppressed = drop.iter().filter(|d| **d).count() as u32;
    scan.suppressed_by_clip += 0;
    report
}
