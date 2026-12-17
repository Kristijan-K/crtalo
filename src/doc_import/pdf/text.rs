//! Glyph grouping (D21): visible glyphs become baseline runs.
//!
//! Glyphs are first bucketed by baseline angle (within 2°), then by perpendicular offset
//! (within 0.3 em), and sorted along the baseline. Gaps split runs; smaller gaps become spaces.
//! Glyphs without a trustworthy Unicode value, vertical glyphs and glyphs under an uncertain clip
//! are not text: their boxes are returned as unreadable regions so the caller can preserve them.

use super::display::{Glyph, RectPt};
use super::font::Family;
use std::collections::HashMap;

/// Baseline angle tolerance (radians) for grouping glyphs into one direction.
const ANGLE_TOL: f64 = 2.0 * std::f64::consts::PI / 180.0;
/// Baseline offset tolerance as a fraction of the em size.
const LINE_TOL_EM: f64 = 0.3;
/// Gaps wider than this many em start a new run.
const RUN_SPLIT_EM: f64 = 1.25;
/// Gaps wider than this many em become a word space.
const SPACE_EM: f64 = 0.2;

pub const FLAG_RTL: u8 = 1;
pub const FLAG_CLIP_PARTIAL: u8 = 2;

/// Text on one baseline with no large gaps.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    /// Unit baseline direction in display space.
    pub dir: [f64; 2],
    pub size: f64,
    /// Offset of the baseline along the normal (for horizontal text: the y coordinate).
    pub baseline: f64,
    pub bbox: RectPt,
    pub bold: bool,
    pub italic: bool,
    pub family: Family,
    pub fill: [u8; 3],
    /// Earliest paint order of any glyph in the run.
    pub order: u32,
    pub flags: u8,
    pub glyphs: u32,
    /// Extent along the baseline in points.
    pub along: f64,
    /// Extent across the baseline (ascent..descent) in points.
    pub across: f64,
}

impl Run {
    pub fn is_horizontal(&self) -> bool {
        self.dir[1].abs() <= ANGLE_TOL.sin() && self.dir[0] > 0.0
    }

    pub fn rtl(&self) -> bool {
        self.flags & FLAG_RTL != 0
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Grouped {
    pub runs: Vec<Run>,
    /// Boxes of visible content that is not readable text (kept as regions, not as text).
    pub unreadable: Vec<RectPt>,
    /// Glyphs that became unreadable regions.
    pub unreadable_glyphs: u32,
}

fn angle(g: &Glyph) -> f64 {
    g.dir[1].atan2(g.dir[0])
}

fn is_combining(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| ('\u{0300}'..='\u{036F}').contains(&c))
}

fn is_rtl_char(c: char) -> bool {
    ('\u{0590}'..='\u{08FF}').contains(&c) || ('\u{FB1D}'..='\u{FDFF}').contains(&c) || ('\u{FE70}'..='\u{FEFF}').contains(&c)
}

/// Groups visible glyphs (in any order) into runs. Output order is deterministic.
#[derive(PartialEq, Eq, Hash)]
struct GlyphKey {
    origin: [u64; 2],
    dir: [u64; 2],
    size: u64,
    text: String,
    fill: [u8; 3],
    clip_uncertain: bool,
    unreadable: bool,
    vertical: bool,
    space_code: bool,
    bold: bool,
    italic: bool,
    family: u8,
}

pub fn group(glyphs: &[Glyph]) -> Grouped {
    // Identical glyphs painted more than once at the exact same place (a common PDF idiom for
    // fake bold or form reuse) collapse to the last paint, so they are not read twice or
    // interleaved into nonsense runs.
    let mut seen: HashMap<GlyphKey, usize> = HashMap::new();
    let mut kept: Vec<Glyph> = Vec::with_capacity(glyphs.len());
    for g in glyphs {
        let key = GlyphKey {
            origin: [g.origin[0].to_bits(), g.origin[1].to_bits()],
            dir: [g.dir[0].to_bits(), g.dir[1].to_bits()],
            size: g.size.to_bits(),
            text: g.text.clone().unwrap_or_default(),
            fill: g.fill,
            clip_uncertain: g.clip == 2,
            unreadable: g.unreadable,
            vertical: g.vertical,
            space_code: g.space_code,
            bold: g.bold,
            italic: g.italic,
            family: g.family as u8,
        };
        if let Some(&i) = seen.get(&key) {
            kept[i] = g.clone();
        } else {
            seen.insert(key, kept.len());
            kept.push(g.clone());
        }
    }
    let mut out = Grouped::default();
    let mut readable: Vec<usize> = Vec::with_capacity(kept.len());
    for (i, g) in kept.iter().enumerate() {
        if g.unreadable || g.vertical || g.clip == 2 || g.text.is_none() {
            out.unreadable.push(g.bbox());
            out.unreadable_glyphs += 1;
        } else {
            readable.push(i);
        }
    }
    let glyphs: &[Glyph] = &kept;
    readable.sort_by(|&a, &b| angle(&glyphs[a]).total_cmp(&angle(&glyphs[b])).then(a.cmp(&b)));

    // Angle buckets: a new bucket starts when the angle moves more than ANGLE_TOL from its first glyph.
    let mut buckets: Vec<Vec<usize>> = Vec::new();
    let mut base = f64::NAN;
    for &i in &readable {
        let a = angle(&glyphs[i]);
        if buckets.is_empty() || (a - base).abs() > ANGLE_TOL {
            buckets.push(Vec::new());
            base = a;
        }
        if let Some(b) = buckets.last_mut() {
            b.push(i);
        }
    }

    for bucket in buckets {
        let theta = angle(&glyphs[bucket[0]]);
        let d = [theta.cos(), theta.sin()];
        let nrm = [-d[1], d[0]];
        let mut keyed: Vec<(f64, f64, usize)> = bucket
            .iter()
            .map(|&i| {
                let g = &glyphs[i];
                (g.origin[0] * nrm[0] + g.origin[1] * nrm[1], g.origin[0] * d[0] + g.origin[1] * d[1], i)
            })
            .collect();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));

        // Lines: consecutive glyphs whose offsets fall within 0.3 em of the line's first glyph.
        let mut lines: Vec<Vec<(f64, f64, usize)>> = Vec::new();
        let mut line_v = f64::NAN;
        let mut line_tol = 0.0;
        for k in keyed {
            let size = glyphs[k.2].size.max(1e-6);
            if lines.is_empty() || k.0 - line_v > line_tol {
                lines.push(Vec::new());
                line_v = k.0;
                line_tol = LINE_TOL_EM * size;
            }
            if let Some(l) = lines.last_mut() {
                l.push(k);
            }
        }

        for mut line in lines {
            line.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.cmp(&b.2)));
            build_runs(glyphs, &line, &mut out.runs);
        }
    }
    out
}

/// Splits one baseline (sorted by position) into runs, inserting spaces for mid-size gaps.
fn build_runs(glyphs: &[Glyph], line: &[(f64, f64, usize)], out: &mut Vec<Run>) {
    let mut cur: Option<Builder> = None;
    for &(v, u, i) in line {
        let g = &glyphs[i];
        let text = g.text.as_deref().unwrap_or_default();
        let u_end = u + g.advance.max(0.0);
        let split = match cur.as_ref() {
            None => true,
            Some(b) => u - b.u_end > RUN_SPLIT_EM * g.size,
        };
        if split {
            if let Some(done) = cur.take() {
                out.push(done.finish());
            }
            cur = Some(Builder::new(v));
        } else if let Some(b) = cur.as_mut() {
            let gap = u - b.u_end;
            if gap > SPACE_EM * g.size && !is_combining(text) && !b.text.ends_with(' ') && !text.starts_with(' ') {
                b.text.push(' ');
            }
        }
        if let Some(b) = cur.as_mut() {
            b.text.push_str(text);
            b.push(g, u_end);
        }
    }
    if let Some(done) = cur {
        out.push(done.finish());
    }
}

struct Builder {
    text: String,
    baseline: f64,
    u_end: f64,
    bbox: Option<RectPt>,
    size: f64,
    bold: bool,
    italic: bool,
    family: Family,
    fill: [u8; 3],
    order: u32,
    flags: u8,
    glyphs: u32,
    dir: [f64; 2],
    u_min: f64,
    u_max: f64,
    v_min: f64,
    v_max: f64,
}

impl Builder {
    fn new(baseline: f64) -> Builder {
        Builder {
            text: String::new(),
            baseline,
            u_end: f64::NEG_INFINITY,
            bbox: None,
            size: 0.0,
            bold: false,
            italic: false,
            family: Family::Sans,
            fill: [0, 0, 0],
            order: u32::MAX,
            flags: 0,
            glyphs: 0,
            dir: [1.0, 0.0],
            u_min: f64::INFINITY,
            u_max: f64::NEG_INFINITY,
            v_min: f64::INFINITY,
            v_max: f64::NEG_INFINITY,
        }
    }

    /// Adds one glyph's geometry and style. The first glyph sets style and direction.
    fn push(&mut self, g: &Glyph, u_end: f64) {
        if self.glyphs == 0 {
            self.size = g.size;
            self.bold = g.bold;
            self.italic = g.italic;
            self.family = g.family;
            self.fill = g.fill;
            self.dir = g.dir;
        }
        self.u_end = self.u_end.max(u_end);
        let b = g.bbox();
        self.bbox = Some(match self.bbox {
            None => b,
            Some(r) => [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])],
        });
        self.order = self.order.min(g.order);
        self.glyphs += 1;
        // Oriented glyph box extents along the baseline and its normal.
        let d = g.dir;
        let n = [-d[1], d[0]];
        for (ux, vy) in [(0.0, g.descent), (g.advance, g.descent), (g.advance, g.ascent), (0.0, g.ascent)] {
            let px = g.origin[0] + d[0] * ux + n[0] * vy;
            let py = g.origin[1] + d[1] * ux + n[1] * vy;
            let u = px * d[0] + py * d[1];
            let v = px * n[0] + py * n[1];
            self.u_min = self.u_min.min(u);
            self.u_max = self.u_max.max(u);
            self.v_min = self.v_min.min(v);
            self.v_max = self.v_max.max(v);
        }
        if g.clip == 1 {
            self.flags |= FLAG_CLIP_PARTIAL;
        }
        if g.text.as_deref().unwrap_or("").chars().any(is_rtl_char) {
            self.flags |= FLAG_RTL;
        }
    }

    fn finish(self) -> Run {
        Run {
            text: self.text,
            dir: self.dir,
            size: self.size,
            baseline: self.baseline,
            bbox: self.bbox.unwrap_or([0.0; 4]),
            bold: self.bold,
            italic: self.italic,
            family: self.family,
            fill: self.fill,
            order: self.order,
            flags: self.flags,
            glyphs: self.glyphs,
            along: (self.u_max - self.u_min).max(0.0),
            across: (self.v_max - self.v_min).max(0.0),
        }
    }
}
