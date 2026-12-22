//! Deterministic drawing-quality inspection: clipped or awkward text, meaningful
//! overlaps, connector crossings, spacing, contrast, off-page content, unassigned scene
//! members, broken bindings and detail that vanishes at export size.
//!
//! The core is a plain function over a document and a page rectangle
//! (inspect_document), so the editor UI panel can call it without knowing about MCP.
//! One report is a sorted, capped list of findings; callers paginate it (see
//! Report::page) instead of receiving unbounded output. Everything is measured with
//! the renderer's own text placement, so a label the renderer would cut is the label
//! reported here. Costs are bounded: element pairs come from a sweep over bounding
//! boxes, connector segment tests share one budget, and advisory findings are
//! capped (blocking findings never are).

use super::args::{Object, Problems};
use super::geometry::{self, Point, Rect};
use super::{Draft, Mode, Outcome, ToolResult};
use crate::render::Theme;
use crate::render::text::{self, Type};
use crate::scene::{Align, Document, Element, FillStyle};
use rune::Color;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The most advisory findings one inspection reports. Blocking findings always
/// land past this cap; advisory overflow is disclosed as advisory_truncated.
pub const MAX_FINDINGS: usize = 2_000;
/// The most elements one inspection considers, in document order.
const MAX_ELEMENTS: usize = 5_000;
/// Segment-pair tests shared by every crossing check in one inspection.
const SEGMENT_BUDGET: usize = 300_000;
/// Pairs one sweep may return. A drawing whose boxes all overlap can offer
/// millions of candidate pairs (5000 considered elements, up to 4096 active
/// at once); past this cap the sweep stops early and reports itself
/// incomplete, which the overlap checks disclose as `truncated` (and the
/// spacing check as advisory truncation) rather than spending unbounded
/// time and memory listing pairs no page of findings could use. One
/// inspection runs several sweeps, so this bounds each sweep, not the
/// whole inspection; and repeated script calls are bounded only by the
/// script call count, not by any clock here (see docs/features/quality.md).
const MAX_SWEEP_PAIRS: usize = 300_000;
/// Page size assumed for a still export when the caller names none, on its long side.
const DEFAULT_EXPORT_LONG: f32 = 1_600.0;
/// Findings per page when a caller does not say.
pub const DEFAULT_LIMIT: usize = 50;
/// The most findings one page may ask for.
pub const MAX_LIMIT: usize = 200;

const BOX_KINDS: &[&str] = &[
    "rect",
    "ellipse",
    "diamond",
    "triangle",
    "database",
    "erd_table",
    "sticky",
    "ui_button",
    "ui_input",
    "ui_card",
    "ui_modal",
    "ui_navbar",
    "table",
    "code",
    "markdown",
];

/// Whether a kind is a box for overlaps, spacing and coverage checks: ordinary boxes plus every
/// registered source kind.
fn is_box_kind(kind: &str) -> bool {
    BOX_KINDS.contains(&kind) || crate::source_element::is_source(kind)
}

/// How much a finding matters. Blocking findings are the ones finish refuses to close
/// over (clipped text, meaningful overlaps, a blank result, off-page content and broken
/// bindings); the rest are advice the caller may keep on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Info,
    Warning,
    Blocking,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Blocking => "blocking",
        }
    }

    pub fn parse(text: &str) -> Option<Severity> {
        match text {
            "info" => Some(Severity::Info),
            "warning" => Some(Severity::Warning),
            "blocking" => Some(Severity::Blocking),
            _ => None,
        }
    }
}

/// One thing a careful eye would fix, with the elements and place it involves and a
/// concrete suggested change (fix) a caller can apply or offer as-is.
#[derive(Clone, Debug)]
pub struct Finding {
    /// Stable machine name, e.g. text_clipped.
    pub code: String,
    pub severity: Severity,
    /// Affected element ids, in document order.
    pub ids: Vec<String>,
    /// A point in world units the finding is about (its centre, or a crossing).
    pub at: Option<Point>,
    /// A world rectangle [x, y, w, h] the finding covers, when it has one.
    pub rect: Option<Rect>,
    /// What is wrong, in one sentence a person can act on.
    pub say: String,
    /// A suggested change: a tool call object such as {"tool":"revise", ...} using the
    /// ordinary tool arguments (minus id and revision), or {"action":"..."} in words.
    pub fix: Value,
    /// Measured details behind the finding (ratios, needed sizes, counts).
    pub details: Value,
}

impl Finding {
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "code": self.code,
            "severity": self.severity.as_str(),
            "ids": self.ids,
            "say": self.say,
            "fix": self.fix,
        });
        if let Some(at) = self.at {
            out["at"] = json!([geometry::round(at[0]), geometry::round(at[1])]);
        }
        if let Some(rect) = self.rect {
            out["rect"] = json!(geometry::report(rect));
        }
        if !self.details.is_null() {
            out["details"] = self.details.clone();
        }
        out
    }

    /// The same shape as a finish warning, so results can be treated uniformly.
    pub fn to_warning(&self) -> Value {
        self.to_json()
    }
}

/// What an inspection should consider. Defaults inspect the whole document against a
/// 1600px still export on the page's long side.
#[derive(Clone, Debug)]
pub struct InspectOptions {
    /// Whether the drawing is judged in its dark look.
    pub dark: bool,
    /// Paper colour override; absent follows the document's paper.
    pub paper: Option<String>,
    /// Export pixel size the detail checks assume; absent uses the default still size.
    pub export_width: Option<f32>,
    pub export_height: Option<f32>,
    /// Keep only these finding codes.
    pub codes: Option<Vec<String>>,
    /// Drop findings below this severity.
    pub min_severity: Option<Severity>,
    /// Keep only findings involving one of these element ids.
    pub only_ids: Option<Vec<String>>,
    /// Keep only findings at or overlapping this world rectangle [x, y, w, h].
    pub region: Option<Rect>,
    /// Whether content outside the page counts (a tidy run is exempt, as before).
    pub off_page: bool,
}

impl Default for InspectOptions {
    fn default() -> Self {
        Self {
            dark: false,
            paper: None,
            export_width: None,
            export_height: None,
            codes: None,
            min_severity: None,
            only_ids: None,
            region: None,
            off_page: true,
        }
    }
}

/// What an inspection is measured against, kept separate from the finding
/// filters in [`InspectOptions`] (codes, severity, ids, region). A filter
/// narrows the report; the target decides what "off the page" or "clipped by
/// a scene" even means, so the report can always name its boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum InspectTarget {
    /// The whole drawing, with no assumed finite page. A normal editor
    /// inspection: nothing is off-page merely for lying outside a legacy
    /// rectangle, and detail is judged against the drawing's own content.
    #[default]
    Drawing,
    /// An explicit page crop [x, y, w, h] in world units: the headless
    /// draft's `canvas_open` canvas, or the editor export's Page crop
    /// (`crate::export::spec::PAGE`). Real clipping against it is blocking.
    Page(Rect),
    /// A scene/slide export: each element is judged against the actual
    /// scene rectangle `scenes::assign` puts it in, with stroke/edge
    /// tolerance. Intentional bleed is advisory, never an automatic blocker.
    Scenes,
}

impl InspectTarget {
    /// The machine word reported to callers, e.g. `"drawing"`.
    pub fn word(self) -> &'static str {
        match self {
            InspectTarget::Drawing => "drawing",
            InspectTarget::Page(_) => "page",
            InspectTarget::Scenes => "scenes",
        }
    }

    /// The human label the inspector shows, so an off-page report always has
    /// an understandable boundary: "Checking drawing", "Checking page crop
    /// 1200×800" or "Checking scenes".
    pub fn label(self) -> String {
        match self {
            InspectTarget::Drawing => "Checking drawing".to_owned(),
            InspectTarget::Page(rect) => format!(
                "Checking page crop {}\u{d7}{}",
                rect[2].abs().round(),
                rect[3].abs().round()
            ),
            InspectTarget::Scenes => "Checking scenes".to_owned(),
        }
    }
}

/// The result of one inspection: every finding found (capped), already filtered and
/// sorted, plus the tallies a caller needs to page through them.
#[derive(Clone, Debug)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// Findings after filtering (the generation cap still applies).
    pub total: usize,
    /// Whether the document has no visible content at all.
    pub blank: bool,
    /// Whether a blocking-relevant check could not cover every element: pair
    /// checks (overlaps) are capped, so some blocking finding may be missing.
    /// finish refuses a clean finish over an inspection like this unless the
    /// caller accepts inspection_incomplete.
    pub truncated: bool,
    /// Whether advisory (warning/info) findings were capped. Blocking findings
    /// are never capped, so this alone never blocks a finish.
    pub advisory_truncated: bool,
    pub elements_checked: usize,
    /// The target findings were measured against. For an explicit page this
    /// is that page; for a drawing it is the content bounds and for scenes
    /// the union of the scene rectangles (see `page`).
    pub target: InspectTarget,
    /// The page rectangle findings were measured against. Kept for explicit
    /// headless pages, where it is the draft's canvas exactly as before; for
    /// a drawing target it is the content bounds, and for scenes the union
    /// of the scene rectangles, so it is never an assumed page.
    pub page: Rect,
    /// Pixels per world unit at the assumed export size.
    pub export_scale: f32,
}

impl Report {
    pub fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }

    pub fn by_code(&self) -> BTreeMap<String, usize> {
        let mut out: BTreeMap<String, usize> = BTreeMap::new();
        for f in &self.findings {
            *out.entry(f.code.clone()).or_default() += 1;
        }
        out
    }

    /// The blocking findings, in report order. These are what finish refuses.
    pub fn blocking(&self) -> Vec<&Finding> {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Blocking)
            .collect()
    }

    /// One page of findings and the offset of the next page, if any.
    pub fn page(&self, limit: usize, offset: usize) -> (Vec<&Finding>, Option<usize>) {
        let limit = limit.clamp(1, MAX_LIMIT);
        let slice: Vec<&Finding> = self.findings.iter().skip(offset).take(limit).collect();
        let next = offset + slice.len();
        (slice, (next < self.findings.len()).then_some(next))
    }

    /// The report as the inspect tool returns it: one page of findings, tallies, and
    /// where the next page starts.
    pub fn to_json(&self, limit: usize, offset: usize) -> Value {
        let limit = limit.clamp(1, MAX_LIMIT);
        let (page, next) = self.page(limit, offset);
        let by_code = self
            .by_code()
            .into_iter()
            .map(|(code, count)| (code, Value::from(count)))
            .collect::<serde_json::Map<_, _>>();
        let mut out = json!({
            "page": geometry::report(self.page),
            "target": self.target.word(),
            "target_label": self.target.label(),
            "export_scale": r2(self.export_scale),
            "elements_checked": self.elements_checked,
            "blank": self.blank,
            "summary": {
                "total": self.total,
                "blocking": self.count(Severity::Blocking),
                "warning": self.count(Severity::Warning),
                "info": self.count(Severity::Info),
                "by_code": by_code,
                "truncated": self.truncated,
                "advisory_truncated": self.advisory_truncated,
            },
            "findings": page.iter().map(|f| f.to_json()).collect::<Vec<_>>(),
            "returned": page.len(),
            "offset": offset,
            "limit": limit,
        });
        match next {
            Some(next_offset) => {
                out["next_offset"] = json!(next_offset);
                out["hint"] = json!(format!(
                    "More findings follow. Call inspect again with offset {}.",
                    next_offset
                ));
            }
            None => out["next_offset"] = Value::Null,
        }
        out
    }
}

fn r2(n: f32) -> f32 {
    (n * 100.0).round() / 100.0
}

fn r3(n: f32) -> f32 {
    (n * 1000.0).round() / 1000.0
}

/// A label as the renderer places it, in world units.
struct LabelInfo {
    rect: Rect,
    /// Drawn font size (the renderer may have shrunk it to fit).
    size: f32,
}

struct Ctx<'a> {
    doc: &'a Document,
    target: InspectTarget,
    page: Rect,
    /// Scene rectangles [left, top, right, bottom] in replay order, shared by
    /// the scene clipping and backdrop checks.
    scene_rects: Vec<[f32; 4]>,
    /// One geometry index for the whole inspection: connector labels and
    /// crossings resolve their paths through it, exactly as the renderer does,
    /// instead of rebuilding an index (or guessing a bounds centre) per element.
    index: crate::geometry::Index<'a>,
    theme: Theme,
    by_id: HashMap<&'a str, usize>,
    /// [left, top, right, bottom] per element, rotation included.
    bounds: Vec<[f32; 4]>,
    labels: HashMap<usize, LabelInfo>,
    budget: usize,
    truncated: bool,
    advisory_truncated: bool,
    findings: Vec<Finding>,
}

impl<'a> Ctx<'a> {
    fn push(&mut self, finding: Finding) {
        // Blocking findings are never capped away: once the cap is reached only
        // advisory findings are dropped, and that is disclosed separately. A
        // blocker generated late (overlaps come after labels) must still land.
        if finding.severity != Severity::Blocking && self.findings.len() >= MAX_FINDINGS {
            self.advisory_truncated = true;
            return;
        }
        self.findings.push(finding);
    }

    fn visible(&self, i: usize) -> bool {
        let e = &self.doc.elements[i];
        !e.hidden && e.kind != "scene"
    }

    fn related(&self, a: usize, b: usize) -> bool {
        let (ea, eb) = (&self.doc.elements[a], &self.doc.elements[b]);
        self.ancestor(&ea.id, b) || self.ancestor(&eb.id, a)
    }

    fn ancestor(&self, maybe_ancestor: &str, mut from: usize) -> bool {
        let mut guard = 0;
        while let Some(parent) = self.doc.elements[from].parent.as_deref() {
            if parent == maybe_ancestor {
                return true;
            }
            guard += 1;
            if guard > 128 {
                return false;
            }
            match self.by_id.get(parent) {
                Some(&next) => from = next,
                None => return false,
            }
        }
        false
    }

    fn centre(&self, i: usize) -> Point {
        let b = self.bounds[i];
        [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]
    }
}

fn to_rect(b: [f32; 4]) -> Rect {
    [b[0], b[1], (b[2] - b[0]).max(0.0), (b[3] - b[1]).max(0.0)]
}

fn centre_of(rect: Rect) -> Point {
    [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0]
}

fn paper_effective(theme: &Theme) -> Color {
    if theme.paper.a > 0.5 {
        theme.paper
    } else if theme.dark {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

fn composite(over: Color, under: Color) -> Color {
    let a = over.a.clamp(0.0, 1.0);
    Color {
        r: over.r * a + under.r * (1.0 - a),
        g: over.g * a + under.g * (1.0 - a),
        b: over.b * a + under.b * (1.0 - a),
        a: 1.0,
    }
}

fn contrast_ratio(a: Color, b: Color) -> f32 {
    let (hi, lo) = if a.luminance() >= b.luminance() {
        (a.luminance(), b.luminance())
    } else {
        (b.luminance(), a.luminance())
    };
    (hi + 0.05) / (lo + 0.05)
}

fn hex7(c: Color) -> String {
    c.hex()[..7].to_owned()
}

/// Element pairs whose boxes can interact, from a sweep on the left edge. pad widens
/// the reach so near misses (for spacing) are candidates too. Pairs are document-index
/// ordered and de-duplicated. The sweep stops early past [`MAX_SWEEP_PAIRS`] pairs
/// and reports itself incomplete, for the same reason it stops at 4096 active boxes.
fn sweep_pairs(items: &[(usize, Rect)], pad: f32) -> (Vec<(usize, usize)>, bool) {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&i, &j| {
        items[i].1[0]
            .total_cmp(&items[j].1[0])
            .then_with(|| items[i].0.cmp(&items[j].0))
    });
    let mut active: Vec<usize> = Vec::new();
    let mut incomplete = false;
    let mut out: Vec<(usize, usize)> = Vec::new();
    'sweep: for &cur in &order {
        let left = items[cur].1[0];
        active.retain(|&i| items[i].1[0] + items[i].1[2] >= left - pad);
        for &i in &active {
            let (a, b) = (&items[i].1, &items[cur].1);
            if a[1] - pad <= b[1] + b[3] && b[1] - pad <= a[1] + a[3] {
                if out.len() >= MAX_SWEEP_PAIRS {
                    // More candidate pairs than any caller can use: stop here
                    // and say the sweep is incomplete, instead of building a
                    // multi-million-pair list (and findings from it) first.
                    incomplete = true;
                    break 'sweep;
                }
                let (x, y) = (items[i].0, items[cur].0);
                out.push((x.min(y), x.max(y)));
            }
        }
        if active.len() < 4096 {
            active.push(cur);
        } else {
            // Too many boxes overlap at once to pair them all: say so, so a
            // blocking caller can refuse a clean bill instead of guessing.
            incomplete = true;
        }
    }
    out.sort_unstable();
    out.dedup();
    (out, incomplete)
}

/// Intersection point of segments ab and cd, including T-touches at an endpoint.
/// Shared endpoint junctions are filtered by the caller using the connectors' own ends.
fn seg_cross(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let denom = r[0] * s[1] - r[1] * s[0];
    if denom.abs() < 1e-9 {
        return None;
    }
    let qp = [c[0] - a[0], c[1] - a[1]];
    let t = (qp[0] * s[1] - qp[1] * s[0]) / denom;
    let u = (qp[0] * r[1] - qp[1] * r[0]) / denom;
    let eps = 0.01_f32;
    if t >= -eps && t <= 1.0 + eps && u >= -eps && u <= 1.0 + eps {
        Some([a[0] + t * r[0], a[1] + t * r[1]])
    } else {
        None
    }
}

/// Collinear overlap of segments ab and cd of at least `MIN_OVERLAP` world units,
/// returning its midpoint and length. Rounded elbows whose straight stub sits on
/// another connector still overlap enough to be caught here.
fn seg_overlap(a: Point, b: Point, c: Point, d: Point) -> Option<(Point, f32)> {
    const MIN_OVERLAP: f32 = 0.5;
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let rlen = r[0].hypot(r[1]);
    let slen = s[0].hypot(s[1]);
    if rlen < 1e-3 || slen < 1e-3 {
        return None;
    }
    let cross = |u: [f32; 2], v: [f32; 2]| u[0] * v[1] - u[1] * v[0];
    let denom = cross(r, s);
    if denom.abs() > 0.02 * rlen * slen {
        return None;
    }
    // Distance of c and d from the infinite line through ab.
    let line_dist = |p: Point| cross([p[0] - a[0], p[1] - a[1]], r).abs() / rlen;
    if line_dist(c) > 0.06 || line_dist(d) > 0.06 {
        return None;
    }
    let t0 = ((c[0] - a[0]) * r[0] + (c[1] - a[1]) * r[1]) / (rlen * rlen);
    let t1 = ((d[0] - a[0]) * r[0] + (d[1] - a[1]) * r[1]) / (rlen * rlen);
    let lo = 0.0_f32.max(t0.min(t1));
    let hi = 1.0_f32.min(t0.max(t1));
    let length = (hi - lo) * rlen;
    if length < MIN_OVERLAP {
        return None;
    }
    let mid = (lo + hi) * 0.5;
    Some(([a[0] + r[0] * mid, a[1] + r[1] * mid], length))
}

/// Clips segment ab to a [left, top, right, bottom] rectangle, returning the parameter
/// range of ab inside it.
fn clip_segment(a: Point, b: Point, rect: [f32; 4]) -> Option<(f32, f32)> {
    fn axis(start: f32, delta: f32, lo: f32, hi: f32, t0: &mut f32, t1: &mut f32) -> bool {
        if delta.abs() < 1e-9 {
            return start >= lo && start <= hi;
        }
        let mut ta = (lo - start) / delta;
        let mut tb = (hi - start) / delta;
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        *t0 = t0.max(ta);
        *t1 = t1.min(tb);
        *t0 <= *t1
    }
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    if axis(a[0], b[0] - a[0], rect[0], rect[2], &mut t0, &mut t1)
        && axis(a[1], b[1] - a[1], rect[1], rect[3], &mut t0, &mut t1)
    {
        Some((t0, t1))
    } else {
        None
    }
}

fn point_at(a: Point, b: Point, t: f32) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Inspect a whole document against a page rectangle [x, y, w, h] in world units.
/// This is the callable interface the editor panel and other non-MCP callers use:
/// it has no MCP or draft state.
pub fn inspect_document(document: &Document, page: Rect, options: &InspectOptions) -> Report {
    inspect_document_for_target(document, InspectTarget::Page(page), options)
}

/// Inspect a whole document against an explicit [`InspectTarget`]: a drawing
/// with no assumed page, a named page crop, or the drawing's scenes. This is
/// the callable interface for UI builders; `inspect_document` above is the
/// explicit-page form the headless service has always used.
pub fn inspect_document_for_target(
    document: &Document,
    target: InspectTarget,
    options: &InspectOptions,
) -> Report {
    let theme = Theme::on_paper(
        options.paper.as_deref().or(document.meta.paper.as_deref()),
        options.dark,
    );
    let index = crate::geometry::Index::new(document);
    let considered = document.elements.len().min(MAX_ELEMENTS);
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    for (i, e) in document.elements.iter().enumerate() {
        by_id.entry(e.id.as_str()).or_insert(i);
    }
    let mut bounds: Vec<[f32; 4]> = Vec::with_capacity(document.elements.len());
    for (i, e) in document.elements.iter().enumerate() {
        bounds.push(if i < considered {
            crate::geometry::bounds(&index, e)
        } else {
            [e.x, e.y, e.x + e.w, e.y + e.h]
        });
    }
    // The rectangle the report names as its page: the explicit crop for a
    // page target, the content bounds for a drawing, the scene union for
    // scenes. It frames a blank result and the export scale; it is never
    // treated as a boundary unless the target is an explicit page.
    let scene_rects: Vec<[f32; 4]> = crate::scenes::scenes(document)
        .iter()
        .map(|s| s.rect)
        .collect();
    let content: Rect = {
        let mut u: Option<Rect> = None;
        for (i, e) in document.elements.iter().enumerate() {
            if e.hidden || e.kind == "scene" {
                continue;
            }
            let r = to_rect(bounds[i]);
            u = Some(u.map_or(r, |acc| geometry::union(acc, r)));
        }
        u.unwrap_or([0.0, 0.0, 0.0, 0.0])
    };
    let scene_union: Rect = {
        let mut u: Option<Rect> = None;
        for r in &scene_rects {
            let rect = to_rect(*r);
            u = Some(u.map_or(rect, |acc| geometry::union(acc, rect)));
        }
        u.unwrap_or(content)
    };
    let page: Rect = match target {
        InspectTarget::Page(rect) => rect,
        InspectTarget::Drawing => content,
        InspectTarget::Scenes => scene_union,
    };
    let (relevant_w, relevant_h) = relevant_dims(target, page, &scene_rects, content);
    let mut ctx = Ctx {
        doc: document,
        target,
        page,
        scene_rects,
        index,
        theme,
        by_id,
        bounds,
        labels: HashMap::new(),
        budget: SEGMENT_BUDGET,
        truncated: considered < document.elements.len(),
        advisory_truncated: false,
        findings: Vec::new(),
    };
    let export_scale = export_scale_of(target, relevant_w, relevant_h, &ctx.scene_rects, options);
    let blank = !(0..document.elements.len()).any(|i| ctx.visible(i));
    if blank {
        ctx.push(Finding {
            code: "blank_result".into(),
            severity: Severity::Blocking,
            ids: Vec::new(),
            at: Some(centre_of(page)),
            rect: Some(page),
            say: "The drawing has no visible content: nothing was drawn, or everything is hidden."
                .into(),
            fix: json!({"action": "Draw or place content. To finish an intentionally blank drawing, call finish with accept [\"blank_result\"]."}),
            details: Value::Null,
        });
    }
    // Per-element checks cover every element: they are linear in the document,
    // and text clipping among them is blocking, so no cap may hide one.
    build_labels(&mut ctx);
    check_tables(&mut ctx);
    check_uml(&mut ctx);
    // Off-page only means something against an explicit page crop. A drawing
    // inspection has no assumed boundary, and a scene inspection judges
    // clipping per scene below.
    if options.off_page && matches!(target, InspectTarget::Page(_)) {
        check_off_page(&mut ctx);
    }
    if matches!(target, InspectTarget::Scenes) {
        check_scene_clips(&mut ctx, considered);
    }
    check_overlaps(&mut ctx, considered);
    check_timeline_labels(&mut ctx);
    check_opposite_arrows(&mut ctx, considered);
    check_callout_covers_label(&mut ctx, considered);
    check_crossings(&mut ctx, considered);
    check_spacing(&mut ctx, considered);
    check_contrast(&mut ctx, considered);
    check_scenes(&mut ctx);
    check_bindings(&mut ctx);
    check_detail(
        &mut ctx,
        considered,
        export_scale,
        relevant_w.max(relevant_h).max(1.0),
    );
    let mut findings = ctx.findings;
    sort_findings(&mut findings);
    apply_filters(&mut findings, options);
    let total = findings.len();
    Report {
        findings,
        total,
        blank,
        truncated: ctx.truncated,
        advisory_truncated: ctx.advisory_truncated,
        elements_checked: considered,
        target,
        page,
        export_scale,
    }
}

/// The (width, height) detail-at-export is judged against for a target: the
/// page crop itself, the drawing's content bounds, or the largest scene (a
/// scene export shows one scene at a time). Never an unrelated rectangle.
fn relevant_dims(
    target: InspectTarget,
    page: Rect,
    scene_rects: &[[f32; 4]],
    content: Rect,
) -> (f32, f32) {
    let largest_scene = scene_rects
        .iter()
        .map(|r| ((r[2] - r[0]).abs(), (r[3] - r[1]).abs()))
        .filter(|(w, h)| *w > 0.0 && *h > 0.0)
        .max_by(|a, b| a.0.max(a.1).total_cmp(&b.0.max(b.1)));
    match target {
        InspectTarget::Drawing => (content[2].abs().max(1.0), content[3].abs().max(1.0)),
        InspectTarget::Scenes => {
            largest_scene.unwrap_or((page[2].abs().max(1.0), page[3].abs().max(1.0)))
        }
        InspectTarget::Page(_) => (page[2].abs().max(1.0), page[3].abs().max(1.0)),
    }
}

/// Inspect the document of a draft, judged on the draft's page (or view), in its look.
/// A tidy run is exempt from the off-page check, as the older warning was.
pub fn inspect_draft(draft: &Draft, options: &InspectOptions) -> Report {
    let mut opts = options.clone();
    opts.dark = draft.dark;
    if opts.paper.is_none() {
        opts.paper = draft.paper.clone();
    }
    opts.off_page = draft.mode != Mode::Tidy;
    inspect_document(&draft.document, draft.canvas, &opts)
}

fn export_scale_of(
    target: InspectTarget,
    relevant_w: f32,
    relevant_h: f32,
    scene_rects: &[[f32; 4]],
    options: &InspectOptions,
) -> f32 {
    let mut scale: Option<f32> = None;
    if let Some(ew) = options.export_width {
        scale = Some(scale.map_or(ew / relevant_w, |s: f32| s.min(ew / relevant_w)));
    }
    if let Some(eh) = options.export_height {
        scale = Some(scale.map_or(eh / relevant_h, |s: f32| s.min(eh / relevant_h)));
    }
    scale.unwrap_or_else(|| {
        // With no export size named, a drawing with scenes is exported a scene
        // at a time (slides, per-scene crops), so judge detail at the largest
        // scene rather than the whole strip of slides. A drawing target with
        // no scenes judges its own content bounds.
        let scene_dims = scene_rects
            .iter()
            .map(|r| ((r[2] - r[0]).abs(), (r[3] - r[1]).abs()))
            .filter(|(sw, sh)| *sw > 0.0 && *sh > 0.0)
            .max_by(|a, b| a.0.max(a.1).total_cmp(&b.0.max(b.1)));
        let (w, h) = match target {
            InspectTarget::Page(_) => scene_dims.unwrap_or((relevant_w, relevant_h)),
            _ => (relevant_w, relevant_h),
        };
        (DEFAULT_EXPORT_LONG / w.max(h).max(1.0)).min(1.0)
    })
}

fn sort_findings(findings: &mut [Finding]) {
    findings.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.code.cmp(&b.code))
            .then_with(|| {
                let ay = a.at.map_or(f32::INFINITY, |p| p[1]);
                let by = b.at.map_or(f32::INFINITY, |p| p[1]);
                ay.total_cmp(&by)
            })
            .then_with(|| {
                let ax = a.at.map_or(f32::INFINITY, |p| p[0]);
                let bx = b.at.map_or(f32::INFINITY, |p| p[0]);
                ax.total_cmp(&bx)
            })
            .then_with(|| a.ids.join(",").cmp(&b.ids.join(",")))
    });
}

fn apply_filters(findings: &mut Vec<Finding>, options: &InspectOptions) {
    if let Some(codes) = &options.codes {
        findings.retain(|f| codes.iter().any(|c| c == &f.code));
    }
    if let Some(min) = options.min_severity {
        findings.retain(|f| f.severity >= min);
    }
    if let Some(ids) = &options.only_ids
        && !ids.is_empty()
    {
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        findings.retain(|f| f.ids.iter().any(|id| wanted.contains(id.as_str())));
    }
    if let Some(region) = options.region {
        let rect = [
            region[0],
            region[1],
            region[0] + region[2],
            region[1] + region[3],
        ];
        findings.retain(|f| match (f.at, f.rect) {
            (Some(p), _) => {
                p[0] >= rect[0] && p[1] >= rect[1] && p[0] <= rect[2] && p[1] <= rect[3]
            }
            (None, Some(r)) => {
                r[0] <= rect[2]
                    && r[0] + r[2] >= rect[0]
                    && r[1] <= rect[3]
                    && r[1] + r[3] >= rect[1]
            }
            (None, None) => true,
        });
    }
}

/// Measure every label the way the renderer places it, recording its world rectangle
/// for the overlap and contrast checks, and reporting clipped or awkward wrapping.
fn build_labels(ctx: &mut Ctx) {
    for i in 0..ctx.doc.elements.len() {
        if !ctx.visible(i) {
            continue;
        }
        let e = &ctx.doc.elements[i];
        if e.pin {
            continue;
        }
        let Some(content) = e.label.as_deref().filter(|t| !t.trim().is_empty()) else {
            continue;
        };
        if matches!(
            e.kind.as_str(),
            "frame"
                | "lane"
                | "scene"
                | "image"
                | "code"
                | "markdown"
                | "freehand"
                | "table"
                | "erd_table"
        ) || crate::source_element::is_source(e.kind.as_str())
        {
            continue;
        }
        let centre = ctx.centre(i);
        let rect = to_rect(ctx.bounds[i]);
        if matches!(e.kind.as_str(), "arrow" | "line") {
            connector_label(ctx, i, e, content, centre, rect);
            continue;
        }
        let needed_height = text::height_needed(e);
        let Some(placed) = text::place(e) else {
            ctx.push(Finding {
                code: "text_clipped".into(),
                severity: Severity::Blocking,
                ids: vec![e.id.clone()],
                at: Some(centre),
                rect: Some(rect),
                say: format!(
                    "The label of {} does not fit in its box at all: the box is shorter than one line, so nothing is drawn.",
                    e.id
                ),
                fix: json!({"tool": "revise", "replace": [{"id": e.id, "box": [r2(e.w.max(1.0)), r2(needed_height.unwrap_or(e.h + crate::geometry::font_size(e) * 2.0))]}]}),
                details: json!({"needed_height": needed_height.map(r2), "reason": "no_line_fits"}),
            });
            continue;
        };
        let look = placed.look;
        let whole = text::wrap(content, look, placed.width, 1000);
        // The label rectangle is the glyphs themselves, not the whole line box
        // the renderer allows them: a centred one-word label in a wide box is
        // narrow, and judging by the box would invent overlaps.
        let glyph_w = placed
            .lines
            .iter()
            .map(|l| text::advance(l, look))
            .fold(0.0_f32, f32::max)
            .min(placed.width);
        let glyph_x = e.x
            + placed.at[0]
            + match crate::geometry::align(e) {
                Align::Left => 0.0,
                Align::Center => (placed.width - glyph_w) / 2.0,
                Align::Right => placed.width - glyph_w,
            };
        let label_rect: Rect = [
            glyph_x,
            e.y + placed.at[1],
            glyph_w.max(1.0),
            placed.height(),
        ];
        let lines_shown = placed.lines.len();
        if whole.lines.len() > lines_shown {
            let line_h = look.size * text::LINE;
            let fitted_height =
                needed_height.unwrap_or(e.h + (whole.lines.len() - lines_shown) as f32 * line_h);
            ctx.push(Finding {
                code: "text_clipped".into(),
                severity: Severity::Blocking,
                ids: vec![e.id.clone()],
                at: Some(centre),
                rect: Some(rect),
                say: format!(
                    "The label of {} is cut: {} of {} lines show in its box. Give the box the needed height, or use a smaller font_size.",
                    e.id,
                    lines_shown,
                    whole.lines.len()
                ),
                fix: json!({"tool": "revise", "replace": [{"id": e.id, "box": [r2(e.w), r2(fitted_height)]}]}),
                details: json!({
                    "needed_height": r2(fitted_height),
                    "lines_shown": lines_shown,
                    "lines_needed": whole.lines.len(),
                    "font_size": r2(look.size),
                }),
            });
        } else {
            if whole.split {
                let widest_word = content
                    .split_whitespace()
                    .map(|w| text::advance(w, look))
                    .fold(0.0_f32, f32::max);
                ctx.push(Finding {
                    code: "text_awkward_wrap".into(),
                    severity: Severity::Warning,
                    ids: vec![e.id.clone()],
                    at: Some(centre),
                    rect: Some(label_rect),
                    say: format!(
                        "A long word in {} is split across lines to fit its box. Widen the box or shorten the word.",
                        e.id
                    ),
                    fix: json!({"tool": "revise", "replace": [{"id": e.id, "box": [r2(e.w.max(widest_word + look.size * 2.0)), r2(e.h)]}]}),
                    details: json!({"reason": "split_word", "widest_word": r2(widest_word)}),
                });
            }
            let widow = placed.lines.len() >= 3
                && placed.lines.last().is_some_and(|last| {
                    !last.trim().is_empty()
                        && !last.contains(' ')
                        && text::advance(last, look) < placed.width * 0.3
                });
            if widow {
                ctx.push(Finding {
                    code: "text_awkward_wrap".into(),
                    severity: Severity::Info,
                    ids: vec![e.id.clone()],
                    at: Some(centre),
                    rect: Some(label_rect),
                    say: format!(
                        "The last line of {} is a single short word on its own. Reword slightly or widen the box a little.",
                        e.id
                    ),
                    fix: json!({"action": format!("Widen {} a little, or reword its label so the last line is not a lone word.", e.id)}),
                    details: json!({"reason": "widow_line", "lines": placed.lines.len()}),
                });
            }
            let given = crate::geometry::font_size(e);
            if look.size < given * 0.75 && given > 0.0 {
                ctx.push(Finding {
                    code: "text_awkward_wrap".into(),
                    severity: Severity::Info,
                    ids: vec![e.id.clone()],
                    at: Some(centre),
                    rect: Some(label_rect),
                    say: format!(
                        "The label of {} only fits by being drawn much smaller than its font size ({:.0} instead of {:.0}). Give the box more room, or set that smaller font_size on purpose.",
                        e.id, look.size, given
                    ),
                    fix: json!({"tool": "revise", "style": [{"ids": [e.id], "font_size": r2(look.size)}]}),
                    details: json!({"reason": "shrunk_to_fit", "font_size": r2(given), "drawn_size": r2(look.size)}),
                });
            }
        }
        ctx.labels.insert(
            i,
            LabelInfo {
                rect: label_rect,
                size: look.size,
            },
        );
    }
}

fn connector_label(ctx: &mut Ctx, i: usize, e: &Element, content: &str, centre: Point, rect: Rect) {
    let look = Type {
        font: crate::geometry::font(e),
        size: e.style.font_size.unwrap_or(13.0),
        weight: text::weight(e, 500.0),
        italic: text::italic(e),
    };
    let width = 180.0_f32.max(look.size * 8.0);
    // The renderer centres a connector label on the midpoint *along the
    // resolved path* (bindings, routing and rounded corners included), which
    // for an elbow or a curve is nowhere near the bounding-box centre. Judge
    // the label where it is actually drawn, sharing the one geometry index.
    let path = crate::geometry::arrow_points_with(&ctx.index, e);
    let middle = if path.len() >= 2 {
        let total = crate::geometry::path_length(&path);
        crate::geometry::along(&path, total / 2.0)
    } else {
        centre
    };
    let Some(placed) = text::place_on_line_text(e, content, middle) else {
        return;
    };
    let whole = text::wrap(content, look, width, 1000);
    let label_rect: Rect = [placed.at[0], placed.at[1], placed.width, placed.height()];
    if whole.lines.len() > placed.lines.len() {
        ctx.push(Finding {
            code: "text_clipped".into(),
            severity: Severity::Blocking,
            ids: vec![e.id.clone()],
            at: Some(middle),
            rect: Some(label_rect),
            say: format!(
                "The label on {} is cut: a connector label shows at most {} lines, but this one needs {}. Shorten the label.",
                e.id,
                placed.lines.len(),
                whole.lines.len()
            ),
            fix: json!({"action": format!("Shorten the label on {} so it fits in {} lines, or split it across two connectors.", e.id, placed.lines.len())}),
            details: json!({
                "lines_shown": placed.lines.len(),
                "lines_needed": whole.lines.len(),
                "reason": "connector_label",
            }),
        });
    } else if whole.split {
        ctx.push(Finding {
            code: "text_awkward_wrap".into(),
            severity: Severity::Warning,
            ids: vec![e.id.clone()],
            at: Some(middle),
            rect: Some(label_rect),
            say: format!(
                "A long word in the label on {} is split across lines. Shorten the word.",
                e.id
            ),
            fix: json!({"action": format!("Shorten the long word in the label on {}.", e.id)}),
            details: json!({"reason": "split_word"}),
        });
    }
    ctx.labels.insert(
        i,
        LabelInfo {
            rect: label_rect,
            size: look.size,
        },
    );
    let _ = rect;
}

/// Table and ERD cells whose words need more lines than the row height the renderer
/// squeezes them into. Uses the renderer's own layout edges and paddings.
fn check_tables(ctx: &mut Ctx) {
    for i in 0..ctx.doc.elements.len() {
        if !ctx.visible(i) {
            continue;
        }
        let e = &ctx.doc.elements[i];
        if !matches!(e.kind.as_str(), "table" | "erd_table") || e.table.is_none() {
            continue;
        }
        let Some(layout) = crate::geometry::table_layout(e) else {
            continue;
        };
        let Some(table) = e.table.as_ref() else {
            continue;
        };
        let size = layout.font_size;
        if size <= 0.0 {
            continue;
        }
        let look = Type {
            font: crate::geometry::font(e),
            size,
            weight: 450.0,
            italic: text::italic(e),
        };
        let mut clipped = 0_usize;
        let mut worst: Option<(usize, usize, usize, usize)> = None;
        let mut needed_total = 0.0_f32;
        for (r, row) in table.rows.iter().enumerate() {
            let spanning = r == 0 && table.header && row.len() == 1 && layout.columns.len() > 2;
            let room = layout.rows.get(r + 1).map_or(0.0, |b| b - layout.rows[r]) - 4.0;
            let most = ((room / (size * text::LINE)).floor() as usize).min(40);
            let mut row_needed = 1_usize;
            for (c, cell) in row.iter().enumerate() {
                let (left, right) = if spanning {
                    (layout.columns[0], layout.columns[layout.columns.len() - 1])
                } else if c + 1 < layout.columns.len() {
                    (layout.columns[c], layout.columns[c + 1])
                } else {
                    continue;
                };
                let pad = 10.0_f32.min((right - left) * 0.15);
                let width = (right - left - pad * 2.0).max(0.0);
                let need = text::wrap(cell, look, width, 1000).lines.len();
                row_needed = row_needed.max(need);
                if need > most.max(1) {
                    clipped += 1;
                    let score = need - most.max(1);
                    if worst.is_none_or(|(_, _, _, s)| score >= s) {
                        worst = Some((r, c, need, most));
                    }
                }
            }
            needed_total += row_needed as f32 * size * text::LINE + 4.0;
        }
        if clipped > 0 {
            let needed_h = needed_total.max(e.h);
            ctx.push(Finding {
                code: "text_clipped".into(),
                severity: Severity::Warning,
                ids: vec![e.id.clone()],
                at: Some(ctx.centre(i)),
                rect: Some(to_rect(ctx.bounds[i])),
                say: format!(
                    "{} cell{} of {} will be cut off: the words need more lines than the squeezed row height allows. Give the table more height.",
                    clipped,
                    if clipped == 1 { "" } else { "s" },
                    e.id
                ),
                fix: json!({"tool": "revise", "replace": [{"id": e.id, "box": [r2(e.w), r2(needed_h)]}]}),
                details: json!({
                    "reason": "table_cell",
                    "cells": clipped,
                    "needed_height": r2(needed_h),
                    "worst": worst.map(|(r, c, need, most)| json!({"row": r, "column": c, "lines_needed": need, "lines_shown": most.max(1)})),
                }),
            });
        }
    }
}

/// Visible content reaching outside an explicit page crop, as one aggregated
/// finding (the code the older off-canvas warning used). There is deliberately
/// no bulk-move fix: piling a whole composition into the page would destroy
/// the layout. The remedy names what is cut and prefers changing the crop or
/// page, or repairing one chosen element at a time.
fn check_off_page(ctx: &mut Ctx) {
    if !matches!(ctx.target, InspectTarget::Page(_)) {
        return;
    }
    let considered = ctx.doc.elements.len();
    let page_r = ctx.page[0] + ctx.page[2];
    let page_b = ctx.page[1] + ctx.page[3];
    let mut offenders: Vec<(usize, [f32; 4], [f32; 2])> = Vec::new();
    for i in 0..considered {
        if !ctx.visible(i) {
            continue;
        }
        let e = &ctx.doc.elements[i];
        let grow = (e.style.stroke_width.max(0.0) / 2.0 + 1.0).max(2.0);
        let b = ctx.bounds[i];
        let grown = [b[0] - grow, b[1] - grow, b[2] + grow, b[3] + grow];
        if grown[0] >= ctx.page[0] - 2.0
            && grown[1] >= ctx.page[1] - 2.0
            && grown[2] <= page_r + 2.0
            && grown[3] <= page_b + 2.0
        {
            continue;
        }
        let w = grown[2] - grown[0];
        let h = grown[3] - grown[1];
        let dx = if w <= ctx.page[2] {
            if grown[0] < ctx.page[0] {
                ctx.page[0] - grown[0]
            } else if grown[2] > page_r {
                page_r - grown[2]
            } else {
                0.0
            }
        } else {
            (ctx.page[0] + ctx.page[2] / 2.0) - (grown[0] + w / 2.0)
        };
        let dy = if h <= ctx.page[3] {
            if grown[1] < ctx.page[1] {
                ctx.page[1] - grown[1]
            } else if grown[3] > page_b {
                page_b - grown[3]
            } else {
                0.0
            }
        } else {
            (ctx.page[1] + ctx.page[3] / 2.0) - (grown[1] + h / 2.0)
        };
        offenders.push((i, grown, [dx, dy]));
    }
    if offenders.is_empty() {
        return;
    }
    let first = offenders[0];
    let mut elements: Vec<Value> = Vec::new();
    let mut union = to_rect(first.1);
    for &(i, grown, by) in &offenders {
        union = geometry::union(union, to_rect(grown));
        if elements.len() < 50 {
            elements.push(json!({
                "id": ctx.doc.elements[i].id,
                "rect": geometry::report(to_rect(grown)),
                "move_by": [r2(by[0]), r2(by[1])],
            }));
        }
    }
    let cut: Vec<String> = offenders
        .iter()
        .take(12)
        .map(|&(i, _, _)| ctx.doc.elements[i].id.clone())
        .collect();
    ctx.push(Finding {
        code: "off_canvas".into(),
        severity: Severity::Blocking,
        ids: offenders
            .iter()
            .take(50)
            .map(|&(i, _, _)| ctx.doc.elements[i].id.clone())
            .collect(),
        at: Some(centre_of(to_rect(first.1))),
        rect: Some(union),
        say: format!(
            "{} element{} run off the page {:?} and will be cut there: {}. Change the page or crop to include them, or repair one at a time, unless they are meant to bleed off the edge.",
            offenders.len(),
            if offenders.len() == 1 { "" } else { "s" },
            geometry::report(ctx.page),
            cut.join(", ")
        ),
        fix: json!({"action": format!(
            "Content cut by the page {:?}: {}. Prefer changing the page or export crop to include it, or repair one element at a time; there is no bulk move that piles a whole composition into the page.",
            geometry::report(ctx.page),
            cut.join(", ")
        )}),
        details: json!({"count": offenders.len(), "elements": elements}),
    });
}

/// Elements that reach past the scene a scene/slide export puts them in.
/// Judged per scene (the actual rectangle `scenes::assign` assigns them to)
/// with stroke/edge tolerance, and only ever advisory: deliberate bleed past
/// a slide edge is a common design choice, and content in no scene is the
/// separate `scene_unassigned` note, not a clipping fault.
fn check_scene_clips(ctx: &mut Ctx, considered: usize) {
    if ctx.scene_rects.is_empty() {
        return;
    }
    let scenes = crate::scenes::scenes(ctx.doc);
    let assigned = crate::scenes::assign(ctx.doc, &scenes);
    for i in 0..considered.min(assigned.len()) {
        if !ctx.visible(i) || ctx.doc.elements[i].pin {
            continue;
        }
        let Some(si) = assigned[i] else { continue };
        let Some(scene) = scenes.get(si) else {
            continue;
        };
        let e = &ctx.doc.elements[i];
        let b = ctx.bounds[i];
        let tolerance = 2.0 + (e.style.stroke_width.max(0.0) / 2.0);
        let over = [
            scene.rect[0] - b[0],
            scene.rect[1] - b[1],
            b[2] - scene.rect[2],
            b[3] - scene.rect[3],
        ];
        if over.iter().all(|o| *o <= tolerance) {
            continue;
        }
        let rect = to_rect(b);
        let centre = centre_of(rect);
        let at = [
            centre[0].clamp(scene.rect[0], scene.rect[2]),
            centre[1].clamp(scene.rect[1], scene.rect[3]),
        ];
        ctx.push(Finding {
            code: "scene_clip".into(),
            severity: Severity::Info,
            ids: vec![e.id.clone()],
            at: Some(at),
            rect: Some(rect),
            say: format!(
                "{} reaches {} past the edge of scene {}, so a slide or scene export cuts it there. Shrink or move it inside the scene, or keep the bleed on purpose.",
                e.id,
                over.iter().copied().fold(0.0_f32, f32::max).round(),
                scene.id
            ),
            fix: json!({"action": format!(
                "{} extends past scene {}. Move or shrink that one element inside the scene, change the scene rectangle, or accept the bleed.",
                e.id, scene.id
            )}),
            details: json!({
                "scene": scene.id,
                "overflow": over.iter().map(|o| r2(o.max(0.0))).collect::<Vec<_>>(),
                "tolerance": r2(tolerance),
            }),
        });
    }
}

fn fill_bg(ctx: &Ctx, e: &Element) -> Color {
    let paper = paper_effective(&ctx.theme);
    if e.style.fill_style == FillStyle::None {
        return paper;
    }
    let fill = ctx.theme.fill(e);
    let factor = if e.style.fill_style == FillStyle::Solid {
        1.0
    } else {
        0.4
    };
    composite(
        Color {
            a: fill.a * factor * e.style.opacity,
            ..fill
        },
        paper,
    )
}

fn is_opaque(ctx: &Ctx, e: &Element) -> bool {
    e.style.fill_style == FillStyle::Solid && ctx.theme.fill(e).a * e.style.opacity > 0.5
}

/// The smallest move of the second box that separates it from the first.
fn separation(a: Rect, b: Rect) -> [f32; 2] {
    let overlap_w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let overlap_h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    let margin = 4.0;
    if overlap_w < overlap_h {
        let dir = if centre_of(b)[0] >= centre_of(a)[0] {
            1.0
        } else {
            -1.0
        };
        [dir * (overlap_w.max(0.0) + margin), 0.0]
    } else {
        let dir = if centre_of(b)[1] >= centre_of(a)[1] {
            1.0
        } else {
            -1.0
        };
        [0.0, dir * (overlap_h.max(0.0) + margin)]
    }
}

fn points_json(points: &[Point]) -> Value {
    json!(
        points
            .iter()
            .map(|p| [r2(p[0]), r2(p[1])])
            .collect::<Vec<_>>()
    )
}

/// Meaningful overlaps: shapes covering shapes, labels covering labels, a label
/// buried under a later opaque shape, and a shape wholly hidden behind a later one.
/// Frames, lanes and panels as containers, parent-child nesting and pictures under
/// annotations are intentional and skipped.
fn check_overlaps(ctx: &mut Ctx, considered: usize) {
    let boxes: Vec<(usize, Rect)> = (0..considered)
        .filter(|&i| {
            ctx.visible(i) && !ctx.doc.elements[i].pin && is_box_kind(&ctx.doc.elements[i].kind)
        })
        .map(|i| (i, to_rect(ctx.bounds[i])))
        .collect();
    let (box_pairs, box_incomplete) = sweep_pairs(&boxes, 0.0);
    if box_incomplete {
        ctx.truncated = true;
    }
    for (a, b) in box_pairs {
        let (ea, eb) = (&ctx.doc.elements[a], &ctx.doc.elements[b]);
        if ctx.related(a, b) {
            continue;
        }
        let ra = to_rect(ctx.bounds[a]);
        let rb = to_rect(ctx.bounds[b]);
        let shared = geometry::overlap_area(ra, rb);
        let smaller = geometry::area(ra).min(geometry::area(rb));
        if smaller <= 0.0 {
            continue;
        }
        let share = shared / smaller;
        let centre_small = if geometry::area(ra) <= geometry::area(rb) {
            centre_of(ra)
        } else {
            centre_of(rb)
        };
        if share >= 0.985 {
            let (small, large) = if geometry::area(ra) <= geometry::area(rb) {
                (a, b)
            } else {
                (b, a)
            };
            if small < large && is_opaque(ctx, &ctx.doc.elements[large]) {
                ctx.push(Finding {
                    code: "shape_hidden".into(),
                    severity: Severity::Blocking,
                    ids: vec![
                        ctx.doc.elements[small].id.clone(),
                        ctx.doc.elements[large].id.clone(),
                    ],
                    at: Some(centre_small),
                    rect: Some(to_rect(ctx.bounds[small])),
                    say: format!(
                        "{} is wholly covered by {} drawn over it, so it cannot be seen. Bring it forward or move the covering shape.",
                        ctx.doc.elements[small].id, ctx.doc.elements[large].id
                    ),
                    fix: json!({"tool": "revise", "front": [ctx.doc.elements[small].id]}),
                    details: json!({"reason": "covered_by_later_shape", "overlap_share": r3(share)}),
                });
            }
            continue;
        }
        if share < 0.15 {
            continue;
        }
        let by = separation(ra, rb);
        ctx.push(Finding {
            code: "shapes_overlap".into(),
            severity: if share >= 0.5 {
                Severity::Blocking
            } else {
                Severity::Warning
            },
            ids: vec![ea.id.clone(), eb.id.clone()],
            at: Some(centre_small),
            rect: Some(to_rect(ctx.bounds[a])),
            say: format!(
                "{} and {} partly cover each other ({}% of the smaller one). Move one apart.",
                ea.id,
                eb.id,
                (share * 100.0).round()
            ),
            fix: json!({"tool": "revise", "move": [{"ids": [eb.id], "by": [r2(by[0]), r2(by[1])]}]}),
            details: json!({"overlap_share": r3(share), "overlap_area": r2(shared)}),
        });
    }
    // Two pictures covering each other (a picture under annotation marks is fine).
    let image_items: Vec<(usize, Rect)> = (0..considered)
        .filter(|&i| ctx.visible(i) && ctx.doc.elements[i].kind == "image")
        .map(|i| (i, to_rect(ctx.bounds[i])))
        .collect();
    let (image_pairs, image_incomplete) = sweep_pairs(&image_items, 0.0);
    if image_incomplete {
        ctx.truncated = true;
    }
    for (a, b) in image_pairs {
        let (ra, rb) = (to_rect(ctx.bounds[a]), to_rect(ctx.bounds[b]));
        let smaller = geometry::area(ra).min(geometry::area(rb));
        if smaller <= 0.0 {
            continue;
        }
        let share = geometry::overlap_area(ra, rb) / smaller;
        if (0.15..0.985).contains(&share) {
            let by = separation(ra, rb);
            ctx.push(Finding {
                code: "shapes_overlap".into(),
                severity: if share >= 0.5 {
                    Severity::Blocking
                } else {
                    Severity::Warning
                },
                ids: vec![ctx.doc.elements[a].id.clone(), ctx.doc.elements[b].id.clone()],
                at: Some(centre_of(ra)),
                rect: Some(ra),
                say: format!(
                    "Pictures {} and {} overlap by {}% of the smaller one.",
                    ctx.doc.elements[a].id,
                    ctx.doc.elements[b].id,
                    (share * 100.0).round()
                ),
                fix: json!({"tool": "revise", "move": [{"ids": [ctx.doc.elements[b].id], "by": [r2(by[0]), r2(by[1])]}]}),
                details: json!({"reason": "image_image", "overlap_share": r3(share)}),
            });
        }
    }
    // Label against label.
    let mut label_items: Vec<(usize, Rect)> = ctx
        .labels
        .iter()
        .map(|(&i, label)| (i, label.rect))
        .collect();
    label_items.sort_by_key(|&(i, _)| i);
    let (label_pairs, label_incomplete) = sweep_pairs(&label_items, 0.0);
    if label_incomplete {
        ctx.truncated = true;
    }
    for (a, b) in label_pairs {
        if a == b || ctx.related(a, b) {
            continue;
        }
        let la = &ctx.labels[&a];
        let lb = &ctx.labels[&b];
        let smaller = geometry::area(la.rect).min(geometry::area(lb.rect));
        if smaller <= 0.0 {
            continue;
        }
        let share = geometry::overlap_area(la.rect, lb.rect) / smaller;
        if share < 0.15 {
            continue;
        }
        let by = separation(la.rect, lb.rect);
        ctx.push(Finding {
            code: "label_overlap".into(),
            severity: if share >= 0.35 {
                Severity::Blocking
            } else {
                Severity::Warning
            },
            ids: vec![ctx.doc.elements[a].id.clone(), ctx.doc.elements[b].id.clone()],
            at: Some(centre_of(lb.rect)),
            rect: Some(lb.rect),
            say: format!(
                "The labels of {} and {} overlap, so their words run together.",
                ctx.doc.elements[a].id, ctx.doc.elements[b].id
            ),
            fix: json!({"tool": "revise", "move": [{"ids": [ctx.doc.elements[b].id], "by": [r2(by[0]), r2(by[1])]}]}),
            details: json!({"reason": "label_label", "overlap_share": r3(share)}),
        });
    }
    // A label buried under a later opaque shape.
    let label_owners: Vec<usize> = {
        let mut owners: Vec<usize> = ctx.labels.keys().copied().collect();
        owners.sort_unstable();
        owners
    };
    for owner in label_owners {
        let label = &ctx.labels[&owner];
        let centre = centre_of(label.rect);
        let area = geometry::area(label.rect);
        if area <= 0.0 {
            continue;
        }
        for &(j, r) in &boxes {
            if j <= owner || ctx.related(owner, j) || !is_opaque(ctx, &ctx.doc.elements[j]) {
                continue;
            }
            let b = ctx.bounds[j];
            if centre[0] < b[0] || centre[0] > b[2] || centre[1] < b[1] || centre[1] > b[3] {
                continue;
            }
            if geometry::overlap_area(label.rect, r) / area < 0.35 {
                continue;
            }
            // The same collision as a label-against-label overlap is one
            // defect, not two findings.
            let (owner_id, shape_id) = (
                ctx.doc.elements[owner].id.clone(),
                ctx.doc.elements[j].id.clone(),
            );
            if ctx.findings.iter().any(|f| {
                f.code == "label_overlap"
                    && f.severity == Severity::Blocking
                    && f.details["reason"] == "label_label"
                    && f.ids.contains(&owner_id)
                    && f.ids.contains(&shape_id)
            }) {
                break;
            }
            ctx.push(Finding {
                code: "label_overlap".into(),
                severity: Severity::Blocking,
                ids: vec![
                    ctx.doc.elements[owner].id.clone(),
                    ctx.doc.elements[j].id.clone(),
                ],
                at: Some(centre),
                rect: Some(label.rect),
                say: format!(
                    "The label of {} is mostly covered by {}, which is drawn over it.",
                    ctx.doc.elements[owner].id, ctx.doc.elements[j].id
                ),
                fix: json!({"tool": "revise", "front": [ctx.doc.elements[owner].id]}),
                details: json!({"reason": "label_under_shape"}),
            });
            break;
        }
    }
    // A connector's label running into a shape box.
    let mut owners: Vec<usize> = ctx.labels.keys().copied().collect();
    owners.sort_unstable();
    for owner in owners {
        if !matches!(ctx.doc.elements[owner].kind.as_str(), "arrow" | "line") {
            continue;
        }
        let label_rect = ctx.labels[&owner].rect;
        let label_area = geometry::area(label_rect);
        if label_area <= 0.0 {
            continue;
        }
        for &(j, r) in &boxes {
            if j == owner || ctx.related(owner, j) {
                continue;
            }
            let shared = geometry::overlap_area(label_rect, r);
            if shared / label_area < 0.2 {
                continue;
            }
            let owner_id = ctx.doc.elements[owner].id.clone();
            let shape_id = ctx.doc.elements[j].id.clone();
            let l = label_rect[0].max(r[0]);
            let t = label_rect[1].max(r[1]);
            let rr = (label_rect[0] + label_rect[2]).min(r[0] + r[2]);
            let bb = (label_rect[1] + label_rect[3]).min(r[1] + r[3]);
            let rect: Rect = [l, t, (rr - l).max(1.0), (bb - t).max(1.0)];
            let text = ctx.doc.elements[owner].label.as_deref().unwrap_or("");
            ctx.push(Finding {
                code: "arrow_label_overlap".into(),
                severity: Severity::Warning,
                ids: vec![owner_id.clone(), shape_id.clone()],
                at: Some(centre_of(rect)),
                rect: Some(label_rect),
                say: format!(
                    "The label \"{}\" on {} runs into {}, so the words and the box collide. Shorten the label or reroute the connector.",
                    text, owner_id, shape_id
                ),
                fix: json!({"action": format!("Shorten the label on {} or reroute it so it does not overlap {}.", owner_id, shape_id)}),
                details: json!({"reason": "arrow_label_shape", "overlap_share": r3(shared / label_area)}),
            });
        }
    }
}

/// The glyph rectangle of an expanded chart or timeline text child: where its words actually sit.
fn virtual_label_rect(e: &Element) -> Option<Rect> {
    let placed = text::place(e)?;
    let glyph_w = placed
        .lines
        .iter()
        .map(|l| text::advance(l, placed.look))
        .fold(0.0_f32, f32::max)
        .min(placed.width);
    let glyph_x = e.x
        + placed.at[0]
        + match crate::geometry::align(e) {
            Align::Left => 0.0,
            Align::Center => (placed.width - glyph_w) / 2.0,
            Align::Right => placed.width - glyph_w,
        };
    Some([
        glyph_x,
        e.y + placed.at[1],
        glyph_w.max(1.0),
        placed.height(),
    ])
}

/// Expands a source element into ordinary parts, recursing through nested source elements
/// (a diagram block's UML class or state pack shape children).
fn source_ordinary_parts(
    e: &Element,
    ctx: &crate::source_element::Ctx,
    out: &mut Vec<Element>,
    depth: u32,
) {
    let Some(kind) = crate::source_element::of(e) else {
        out.push(e.clone());
        return;
    };
    if depth >= 4 {
        return;
    }
    let parts = match kind.expand(e, ctx, kind.reveal(e)) {
        Ok(parts) => parts,
        Err(err) => kind.error_parts(e, &err),
    };
    for part in parts {
        if crate::source_element::of(&part).is_some() {
            source_ordinary_parts(&part, ctx, out, depth + 1);
        } else {
            out.push(part);
        }
    }
}

/// The visible text labels inside a source element, with their glyph rectangles.
pub(crate) fn source_labels(doc: &Document, dark: bool, i: usize) -> Vec<(String, Rect)> {
    let e = &doc.elements[i];
    if crate::source_element::of(e).is_none() {
        return Vec::new();
    }
    let source = crate::source_element::Ctx::new(Some(doc), dark);
    let mut parts = Vec::new();
    source_ordinary_parts(e, &source, &mut parts, 0);
    parts
        .iter()
        .filter(|part| part.kind == "text")
        .filter_map(|part| {
            let label = part.label.as_deref()?.trim();
            if label.is_empty() {
                return None;
            }
            Some((label.to_owned(), virtual_label_rect(part)?))
        })
        .collect()
}

/// The visible text labels inside a source element in an inspection context.
fn expanded_labels(ctx: &Ctx, i: usize) -> Vec<(String, Rect)> {
    source_labels(ctx.doc, ctx.theme.dark, i)
}

/// Two timeline event labels overlapping each other (the timeline lays them out without checking).
fn check_timeline_labels(ctx: &mut Ctx) {
    let timelines: Vec<usize> = (0..ctx.doc.elements.len())
        .filter(|&i| {
            ctx.visible(i)
                && crate::source_element::of(&ctx.doc.elements[i])
                    .is_some_and(|kind| kind.kind() == "timeline")
        })
        .collect();
    for owner in timelines {
        let labels = expanded_labels(ctx, owner);
        if labels.len() < 2 || labels.len() > 300 {
            continue;
        }
        let mut reported = 0usize;
        'pairs: for a in 0..labels.len() {
            for b in a + 1..labels.len() {
                let (ref ta, ra) = labels[a];
                let (ref tb, rb) = labels[b];
                let shared = geometry::overlap_area(ra, rb);
                let smaller = geometry::area(ra).min(geometry::area(rb));
                if smaller <= 0.0 || shared / smaller < 0.15 {
                    continue;
                }
                let l = ra[0].max(rb[0]);
                let t = ra[1].max(rb[1]);
                let r = (ra[0] + ra[2]).min(rb[0] + rb[2]);
                let bt = (ra[1] + ra[3]).min(rb[1] + rb[3]);
                let rect: Rect = [l, t, (r - l).max(1.0), (bt - t).max(1.0)];
                ctx.push(Finding {
                    code: "timeline_label_overlap".into(),
                    severity: Severity::Warning,
                    ids: vec![ctx.doc.elements[owner].id.clone()],
                    at: Some(centre_of(rect)),
                    rect: Some(rect),
                    say: format!(
                        "Timeline labels \"{}\" and \"{}\" overlap on {}, so their words run together. Shorten or stagger them, or give the events more room.",
                        ta, tb, ctx.doc.elements[owner].id
                    ),
                    fix: json!({"action": format!("Shorten or stagger the overlapping timeline labels \"{}\" and \"{}\" on {} (edit the timeline source).", ta, tb, ctx.doc.elements[owner].id)}),
                    details: json!({
                        "reason": "timeline_labels",
                        "labels": [ta, tb],
                        "overlap_share": r3(shared / smaller),
                    }),
                });
                reported += 1;
                if reported >= 12 {
                    break 'pairs;
                }
            }
        }
    }
}

/// Two arrows between the same pair of bound elements whose paths lie on top of each other (usually the
/// forward and the opposite direction drawn separately instead of one double-headed arrow).
fn check_opposite_arrows(ctx: &mut Ctx, considered: usize) {
    struct Arrow {
        idx: usize,
        start: String,
        end: String,
        path: Vec<Point>,
    }
    let arrows: Vec<Arrow> = (0..considered)
        .filter(|&i| ctx.visible(i) && ctx.doc.elements[i].kind == "arrow")
        .filter_map(|i| {
            let e = &ctx.doc.elements[i];
            let bindings = e.bindings.as_ref()?;
            let start = bindings.start_id.clone().filter(|s| !s.is_empty())?;
            let end = bindings.end_id.clone().filter(|s| !s.is_empty())?;
            let path = crate::geometry::arrow_points_with(&ctx.index, e);
            (path.len() >= 2).then_some(Arrow {
                idx: i,
                start,
                end,
                path,
            })
        })
        .collect();
    let near_share = |a: &[Point], b: &[Point]| -> f32 {
        let mut total = 0.0_f32;
        let mut near = 0.0_f32;
        for seg in a.windows(2) {
            let length = geometry::distance(seg[0], seg[1]);
            if length <= 0.01 {
                continue;
            }
            let steps = ((length / 8.0).ceil() as usize).max(1);
            for k in 0..steps {
                let t = (k as f32 + 0.5) / steps as f32;
                let p = [
                    seg[0][0] + (seg[1][0] - seg[0][0]) * t,
                    seg[0][1] + (seg[1][1] - seg[0][1]) * t,
                ];
                total += length / steps as f32;
                let mut closest = f32::INFINITY;
                for other in b.windows(2) {
                    closest = closest.min(point_segment_distance(p, other[0], other[1]));
                    if closest <= 6.0 {
                        break;
                    }
                }
                if closest <= 6.0 {
                    near += length / steps as f32;
                }
            }
        }
        if total <= 0.0 { 0.0 } else { near / total }
    };
    for x in 0..arrows.len() {
        for y in x + 1..arrows.len() {
            let (a, b) = (&arrows[x], &arrows[y]);
            let same_pair = a.start == b.start && a.end == b.end;
            let opposite = a.start == b.end && a.end == b.start;
            if !same_pair && !opposite {
                continue;
            }
            let shorter = path_length(&a.path).min(path_length(&b.path)).max(0.01);
            let near = if path_length(&a.path) <= path_length(&b.path) {
                near_share(&a.path, &b.path)
            } else {
                near_share(&b.path, &a.path)
            };
            if near < 0.55 {
                continue;
            }
            let (ea, eb) = (&ctx.doc.elements[a.idx], &ctx.doc.elements[b.idx]);
            let code = if opposite {
                "opposite_arrows"
            } else {
                "duplicate_arrows"
            };
            let mid = if a.path.len() >= 2 {
                let total = path_length(&a.path);
                crate::geometry::along(&a.path, total / 2.0)
            } else {
                ctx.centre(a.idx)
            };
            ctx.push(Finding {
                code: code.into(),
                severity: Severity::Warning,
                ids: vec![ea.id.clone(), eb.id.clone()],
                at: Some(mid),
                rect: None,
                say: format!(
                    "{} and {} are drawn on top of each other between {} and {}{}, so only one line reads. Use one double-headed arrow (arrow_start and arrow_end), or reroute the two apart.",
                    ea.id, eb.id, a.start, a.end,
                    if opposite { " in opposite directions" } else { "" }
                ),
                fix: json!({"action": format!("Keep one arrow between {} and {} (set arrow_start/arrow_end for both directions), or move the two paths apart so the shorter one ({shorter:.0} units) does not lie on the other.", a.start, a.end)}),
                details: json!({"reason": if opposite { "opposite" } else { "duplicate" }, "overlap_share": r3(near)}),
            });
        }
    }
}

fn point_segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0001 {
        return geometry::distance(p, a);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    geometry::distance(p, [a[0] + dx * t, a[1] + dy * t])
}

fn path_length(path: &[Point]) -> f32 {
    path.windows(2)
        .map(|s| geometry::distance(s[0], s[1]))
        .sum()
}

/// A callout's note box or arrow covering a chart or timeline's value/event label.
fn check_callout_covers_label(ctx: &mut Ctx, considered: usize) {
    let expanded: Vec<(usize, Vec<(String, Rect)>)> = (0..considered)
        .filter(|&i| ctx.visible(i) && crate::source_element::is_source(&ctx.doc.elements[i].kind))
        .map(|i| (i, expanded_labels(ctx, i)))
        .filter(|(_, labels)| !labels.is_empty())
        .collect();
    let boxes: Vec<usize> = (0..considered)
        .filter(|&i| {
            ctx.visible(i) && !ctx.doc.elements[i].pin && is_box_kind(&ctx.doc.elements[i].kind)
        })
        .collect();
    let connectors: Vec<usize> = (0..considered)
        .filter(|&i| {
            ctx.visible(i) && matches!(ctx.doc.elements[i].kind.as_str(), "arrow" | "line")
        })
        .collect();
    for (owner, labels) in expanded {
        let owner_bounds = to_rect(ctx.bounds[owner]);
        let owner_id = ctx.doc.elements[owner].id.clone();
        let mut reported = 0usize;
        for (label, label_rect) in &labels {
            let label_area = geometry::area(*label_rect);
            if label_area <= 0.0 {
                continue;
            }
            for &j in &boxes {
                if j == owner || j <= owner || ctx.related(owner, j) {
                    continue;
                }
                let r = to_rect(ctx.bounds[j]);
                if r[0] <= owner_bounds[0] + 1.0
                    && r[1] <= owner_bounds[1] + 1.0
                    && r[0] + r[2] >= owner_bounds[0] + owner_bounds[2] - 1.0
                    && r[1] + r[3] >= owner_bounds[1] + owner_bounds[3] - 1.0
                {
                    continue;
                }
                let shared = geometry::overlap_area(*label_rect, r);
                if shared / label_area < 0.25 {
                    continue;
                }
                let l = label_rect[0].max(r[0]);
                let t = label_rect[1].max(r[1]);
                let rr = (label_rect[0] + label_rect[2]).min(r[0] + r[2]);
                let bb = (label_rect[1] + label_rect[3]).min(r[1] + r[3]);
                let rect: Rect = [l, t, (rr - l).max(1.0), (bb - t).max(1.0)];
                ctx.push(Finding {
                    code: "callout_covers_label".into(),
                    severity: Severity::Warning,
                    ids: vec![ctx.doc.elements[j].id.clone(), owner_id.clone()],
                    at: Some(centre_of(rect)),
                    rect: Some(rect),
                    say: format!(
                        "{} covers the {} label \"{}\" on {}, so the value cannot be read. Move the callout or note box away from the label.",
                        ctx.doc.elements[j].id,
                        crate::source_element::of(&ctx.doc.elements[owner])
                            .map_or("element", |kind| kind.kind()),
                        label,
                        owner_id
                    ),
                    fix: json!({"action": format!("Move {} off the label \"{}\" on {}.", ctx.doc.elements[j].id, label, owner_id)}),
                    details: json!({"reason": "box_over_label", "label": label, "overlap_share": r3(shared / label_area)}),
                });
                reported += 1;
                if reported >= 8 {
                    break;
                }
            }
            if reported >= 8 {
                break;
            }
            for &j in &connectors {
                if j == owner || ctx.related(owner, j) {
                    continue;
                }
                let e = &ctx.doc.elements[j];
                let path = crate::geometry::arrow_points_with(&ctx.index, e);
                let mut hit: Option<(Point, f32)> = None;
                for seg in path.windows(2) {
                    let seg_len = geometry::distance(seg[0], seg[1]);
                    if seg_len <= 0.01 {
                        continue;
                    }
                    let label_bounds = [
                        label_rect[0],
                        label_rect[1],
                        label_rect[0] + label_rect[2],
                        label_rect[1] + label_rect[3],
                    ];
                    if let Some((t0, t1)) = clip_segment(seg[0], seg[1], label_bounds) {
                        let inside = (t1 - t0) * seg_len;
                        if inside > 6.0 && inside > hit.map_or(0.0, |h| h.1) {
                            hit = Some((point_at(seg[0], seg[1], t0), inside));
                        }
                    }
                }
                let Some((at, _)) = hit else {
                    continue;
                };
                ctx.push(Finding {
                    code: "callout_covers_label".into(),
                    severity: Severity::Warning,
                    ids: vec![e.id.clone(), owner_id.clone()],
                    at: Some(at),
                    rect: Some(*label_rect),
                    say: format!(
                        "{} crosses the {} label \"{}\" on {}, covering it. Reroute the callout arrow away from the label.",
                        e.id,
                        crate::source_element::of(&ctx.doc.elements[owner])
                            .map_or("element", |kind| kind.kind()),
                        label,
                        owner_id
                    ),
                    fix: json!({"action": format!("Reroute {} around the label \"{}\" on {}.", e.id, label, owner_id)}),
                    details: json!({"reason": "arrow_over_label", "label": label}),
                });
                reported += 1;
                if reported >= 8 {
                    break;
                }
            }
        }
    }
}

/// Whether element `j` is a clear backdrop for connector `conn`: drawn behind
/// it, matching a scene's bounds edge for edge (within a few units), and
/// containing the connector's whole path. Merely being large or containing
/// the path is not enough — a connector through a real node still warns.
fn is_scene_backdrop(ctx: &Ctx, j: usize, conn: usize, conn_bounds: [f32; 4]) -> bool {
    if j >= conn {
        return false;
    }
    let b = ctx.bounds[j];
    let on_scene = ctx.scene_rects.iter().any(|s| {
        (b[0] - s[0]).abs() <= 4.0
            && (b[1] - s[1]).abs() <= 4.0
            && (b[2] - s[2]).abs() <= 4.0
            && (b[3] - s[3]).abs() <= 4.0
    });
    if !on_scene {
        return false;
    }
    conn_bounds[0] >= b[0] - 2.0
        && conn_bounds[1] >= b[1] - 2.0
        && conn_bounds[2] <= b[2] + 2.0
        && conn_bounds[3] <= b[3] + 2.0
}

/// Connector-against-connector crossings and connectors passing through unrelated
/// boxes. Both are warnings with a reroute fix; crossing at a shared junction or at
/// a bound end's own box is expected and skipped.
fn check_crossings(ctx: &mut Ctx, considered: usize) {
    struct Conn {
        idx: usize,
        lines: Vec<Vec<Point>>,
        bounds: [f32; 4],
    }
    let mut conns: Vec<Conn> = Vec::new();
    for i in 0..considered {
        if !ctx.visible(i) {
            continue;
        }
        let e = &ctx.doc.elements[i];
        if !matches!(e.kind.as_str(), "arrow" | "line") {
            continue;
        }
        let resolved = crate::geometry::arrow_points_with(&ctx.index, e);
        let lines: Vec<Vec<Point>> = if resolved.len() >= 2 {
            vec![resolved]
        } else {
            Vec::new()
        };
        if lines.is_empty() {
            continue;
        }
        let mut b = ctx.bounds[i];
        if let Some(first) = lines.iter().flatten().next() {
            let (mut l, mut t, mut r, mut bt) = (first[0], first[1], first[0], first[1]);
            for p in lines.iter().flatten() {
                l = l.min(p[0]);
                t = t.min(p[1]);
                r = r.max(p[0]);
                bt = bt.max(p[1]);
            }
            b = [l, t, r, bt];
        }
        conns.push(Conn {
            idx: i,
            lines,
            bounds: b,
        });
    }
    // Connector against connector.
    'pairs: for x in 0..conns.len() {
        for y in x + 1..conns.len() {
            let (a, b) = (&conns[x], &conns[y]);
            let group_a = ctx.doc.elements[a.idx].group.clone();
            if group_a.is_some() && group_a == ctx.doc.elements[b.idx].group {
                continue;
            }
            if a.bounds[2] < b.bounds[0]
                || b.bounds[2] < a.bounds[0]
                || a.bounds[3] < b.bounds[1]
                || b.bounds[3] < a.bounds[1]
            {
                continue;
            }
            enum PairHit {
                Cross {
                    at: Point,
                    li: usize,
                    si: usize,
                    bc: Point,
                    bd: Point,
                },
                Overlap {
                    at: Point,
                    li: usize,
                    si: usize,
                    length: f32,
                },
            }
            let mut found: Option<PairHit> = None;
            for (li, la) in a.lines.iter().enumerate() {
                for lb in &b.lines {
                    let a_start = la[0];
                    let a_end = la[la.len() - 1];
                    let b_start = lb[0];
                    let b_end = lb[lb.len() - 1];
                    let near = |p: Point, q: Point| geometry::distance(p, q) <= 0.75;
                    for (si, sa) in la.windows(2).enumerate() {
                        for sb in lb.windows(2) {
                            if ctx.budget == 0 {
                                ctx.advisory_truncated = true;
                                break 'pairs;
                            }
                            ctx.budget -= 1;
                            if let Some((at, length)) = seg_overlap(sa[0], sa[1], sb[0], sb[1]) {
                                found = Some(PairHit::Overlap { at, li, si, length });
                                break;
                            }
                            if let Some(at) = seg_cross(sa[0], sa[1], sb[0], sb[1]) {
                                // Two connectors meeting at both of their own ends share a
                                // junction (for example the same shape port).
                                let a_own_end = near(at, a_start) || near(at, a_end);
                                let b_own_end = near(at, b_start) || near(at, b_end);
                                if a_own_end && b_own_end {
                                    continue;
                                }
                                found = Some(PairHit::Cross {
                                    at,
                                    li,
                                    si,
                                    bc: sb[0],
                                    bd: sb[1],
                                });
                                break;
                            }
                        }
                        if found.is_some() {
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            match found {
                Some(PairHit::Cross { at, li, si, bc, bd }) => {
                    let line = &a.lines[li];
                    let near = if geometry::distance(at, bc) <= geometry::distance(at, bd) {
                        bc
                    } else {
                        bd
                    };
                    let far = if near == bc { bd } else { bc };
                    let dir = [near[0] - far[0], near[1] - far[1]];
                    let len = dir[0].hypot(dir[1]).max(0.001);
                    let via = [near[0] + dir[0] / len * 32.0, near[1] + dir[1] / len * 32.0];
                    let mut points: Vec<Point> = line[..=si].to_vec();
                    if geometry::distance(*points.last().unwrap(), via) > 0.5 {
                        points.push(via);
                    }
                    points.extend_from_slice(&line[si + 1..]);
                    ctx.push(Finding {
                        code: "connector_crossing".into(),
                        severity: Severity::Warning,
                        ids: vec![
                            ctx.doc.elements[a.idx].id.clone(),
                            ctx.doc.elements[b.idx].id.clone(),
                        ],
                        at: Some(at),
                        rect: None,
                        say: format!(
                            "{} crosses {} here, so it is hard to tell which line goes where. Reroute one around the other's end.",
                            ctx.doc.elements[a.idx].id, ctx.doc.elements[b.idx].id
                        ),
                        fix: json!({"tool": "revise", "replace": [{"id": ctx.doc.elements[a.idx].id, "points": points_json(&points)}]}),
                        details: json!({"reason": "connector_connector"}),
                    });
                }
                Some(PairHit::Overlap { at, li, si, length }) => {
                    let line = &a.lines[li];
                    let p0 = line[si];
                    let p1 = line[si + 1];
                    let dx = p1[0] - p0[0];
                    let dy = p1[1] - p0[1];
                    let len = dx.hypot(dy).max(0.001);
                    // Shift the overlapping segment sideways (32 world units) and
                    // join its ends back to the original route.
                    let (nx, ny) = if dy.abs() <= 0.05 {
                        (0.0, 32.0)
                    } else if dx.abs() <= 0.05 {
                        (32.0, 0.0)
                    } else {
                        (-dy / len * 32.0, dx / len * 32.0)
                    };
                    let mut points: Vec<Point> = line[..=si].to_vec();
                    let q0 = [p0[0] + nx, p0[1] + ny];
                    let q1 = [p1[0] + nx, p1[1] + ny];
                    if geometry::distance(*points.last().unwrap(), q0) > 0.5 {
                        points.push(q0);
                    }
                    if geometry::distance(*points.last().unwrap(), q1) > 0.5 {
                        points.push(q1);
                    }
                    points.extend_from_slice(&line[si + 1..]);
                    ctx.push(Finding {
                        code: "connector_crossing".into(),
                        severity: Severity::Warning,
                        ids: vec![
                            ctx.doc.elements[a.idx].id.clone(),
                            ctx.doc.elements[b.idx].id.clone(),
                        ],
                        at: Some(at),
                        rect: None,
                        say: format!(
                            "{} overlaps {} along a segment, so the two lines read as one. Reroute one apart.",
                            ctx.doc.elements[a.idx].id, ctx.doc.elements[b.idx].id
                        ),
                        fix: json!({"tool": "revise", "replace": [{"id": ctx.doc.elements[a.idx].id, "points": points_json(&points)}]}),
                        details: json!({"reason": "connector_overlap", "overlap_length": r2(length)}),
                    });
                }
                None => {}
            }
        }
    }
    // Connector through an unrelated box.
    let boxes: Vec<usize> = (0..considered)
        .filter(|&i| {
            ctx.visible(i) && !ctx.doc.elements[i].pin && is_box_kind(&ctx.doc.elements[i].kind)
        })
        .collect();
    'boxes: for conn in &conns {
        let e = &ctx.doc.elements[conn.idx];
        let bound_ends: Vec<&str> = e
            .bindings
            .as_ref()
            .map(|b| {
                [b.start_id.as_deref(), b.end_id.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect()
            })
            .unwrap_or_default();
        for &j in &boxes {
            let other = &ctx.doc.elements[j];
            if other.id == e.id
                || bound_ends.contains(&other.id.as_str())
                || ctx.related(conn.idx, j)
            {
                continue;
            }
            // A connector bound to something inside this box legitimately starts
            // there and leaves (a control inside a panel, say), parent link or not.
            let target_inside = bound_ends.iter().any(|id| {
                ctx.by_id.get(id).is_some_and(|&t| {
                    let c = ctx.centre(t);
                    let b = ctx.bounds[j];
                    c[0] >= b[0] && c[0] <= b[2] && c[1] >= b[1] && c[1] <= b[3]
                })
            });
            if target_inside {
                continue;
            }
            // A clear backdrop is not a box the connector wrongly passes
            // through: a behind-the-content rectangle that matches a scene's
            // bounds and contains the whole path is the slide the connector
            // is drawn on. Anything else containing the path (a real panel
            // or node) still warns below.
            if is_scene_backdrop(ctx, j, conn.idx, conn.bounds) {
                continue;
            }
            let b = ctx.bounds[j];
            let shrunk = [
                b[0] + ((b[2] - b[0]) * 0.12).max(2.0),
                b[1] + ((b[3] - b[1]) * 0.12).max(2.0),
                b[2] - ((b[2] - b[0]) * 0.12).max(2.0),
                b[3] - ((b[3] - b[1]) * 0.12).max(2.0),
            ];
            if conn.bounds[2] < shrunk[0]
                || conn.bounds[0] > shrunk[2]
                || conn.bounds[3] < shrunk[1]
                || conn.bounds[1] > shrunk[3]
            {
                continue;
            }
            let mut hit: Option<(usize, usize, Point, Point, f32)> = None;
            for (li, line) in conn.lines.iter().enumerate() {
                for (si, seg) in line.windows(2).enumerate() {
                    if ctx.budget == 0 {
                        ctx.advisory_truncated = true;
                        break 'boxes;
                    }
                    ctx.budget -= 1;
                    if let Some((t0, t1)) = clip_segment(seg[0], seg[1], shrunk) {
                        let seg_len = geometry::distance(seg[0], seg[1]);
                        let inside = (t1 - t0) * seg_len;
                        if inside > 10.0 {
                            hit = Some((
                                li,
                                si,
                                point_at(seg[0], seg[1], t0),
                                point_at(seg[0], seg[1], t1),
                                inside,
                            ));
                            break;
                        }
                    }
                }
                if hit.is_some() {
                    break;
                }
            }
            if let Some((li, si, entry, _exit, inside)) = hit {
                let line = &conn.lines[li];
                let seg = (line[si], line[si + 1]);
                let expanded = [b[0] - 24.0, b[1] - 24.0, b[2] + 24.0, b[3] + 24.0];
                let (e0, e1) = clip_segment(seg.0, seg.1, expanded).unwrap_or((0.0, 1.0));
                let detour_entry = point_at(seg.0, seg.1, e0);
                let detour_exit = point_at(seg.0, seg.1, e1);
                let horizontal = (seg.1[0] - seg.0[0]).abs() >= (seg.1[1] - seg.0[1]).abs();
                let mid = point_at(seg.0, seg.1, (e0 + e1) / 2.0);
                let box_centre = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                let mut points: Vec<Point> = line[..=si].to_vec();
                let push = |points: &mut Vec<Point>, p: Point| {
                    if points
                        .last()
                        .is_none_or(|l| geometry::distance(*l, p) > 0.5)
                    {
                        points.push(p);
                    }
                };
                push(&mut points, detour_entry);
                if horizontal {
                    let side_y = if mid[1] <= box_centre[1] {
                        expanded[1]
                    } else {
                        expanded[3]
                    };
                    push(&mut points, [detour_entry[0], side_y]);
                    push(&mut points, [detour_exit[0], side_y]);
                } else {
                    let side_x = if mid[0] <= box_centre[0] {
                        expanded[0]
                    } else {
                        expanded[2]
                    };
                    push(&mut points, [side_x, detour_entry[1]]);
                    push(&mut points, [side_x, detour_exit[1]]);
                }
                push(&mut points, detour_exit);
                points.extend_from_slice(&line[si + 1..]);
                // Go to and repair are about where the path actually enters
                // the box, not the box's whole bounds (which, for a slide
                // background, would frame an entire slide).
                let near_entry: Rect = [entry[0] - 24.0, entry[1] - 24.0, 48.0, 48.0];
                ctx.push(Finding {
                    code: "connector_crosses_shape".into(),
                    severity: Severity::Warning,
                    ids: vec![e.id.clone(), other.id.clone()],
                    at: Some(entry),
                    rect: Some(near_entry),
                    say: format!(
                        "{} passes through {}, which it is not attached to. Reroute it around the box.",
                        e.id, other.id
                    ),
                    fix: json!({"tool": "revise", "replace": [{"id": e.id, "points": points_json(&points)}]}),
                    details: json!({
                        "inside_length": r2(inside),
                        "box": other.id,
                        "box_rect": geometry::report(to_rect(b)),
                    }),
                });
            }
        }
    }
}

/// Near-touching top-level shapes, and rows or columns whose gaps are uneven.
fn check_spacing(ctx: &mut Ctx, considered: usize) {
    let items: Vec<(usize, Rect)> = (0..considered)
        .filter(|&i| {
            ctx.visible(i)
                && !ctx.doc.elements[i].pin
                && ctx.doc.elements[i].parent.is_none()
                && is_box_kind(&ctx.doc.elements[i].kind)
        })
        .map(|i| (i, to_rect(ctx.bounds[i])))
        .collect();
    let (tight_pairs, tight_incomplete) = sweep_pairs(&items, 8.0);
    if tight_incomplete {
        ctx.advisory_truncated = true;
    }
    for (a, b) in tight_pairs {
        let (ra, rb) = (to_rect(ctx.bounds[a]), to_rect(ctx.bounds[b]));
        let dx = if ra[0] + ra[2] < rb[0] {
            rb[0] - (ra[0] + ra[2])
        } else if rb[0] + rb[2] < ra[0] {
            ra[0] - (rb[0] + rb[2])
        } else {
            0.0
        };
        let dy = if ra[1] + ra[3] < rb[1] {
            rb[1] - (ra[1] + ra[3])
        } else if rb[1] + rb[3] < ra[1] {
            ra[1] - (rb[1] + rb[3])
        } else {
            0.0
        };
        if dx == 0.0 && dy == 0.0 {
            continue;
        }
        let gap = if dx > 0.0 && dy > 0.0 {
            dx.hypot(dy)
        } else {
            dx + dy
        };
        if gap <= 0.5 || gap > 6.0 {
            continue;
        }
        let ca = centre_of(ra);
        let cb = centre_of(rb);
        let need = 16.0 - gap;
        let by = if (cb[0] - ca[0]).abs() >= (cb[1] - ca[1]).abs() {
            [if cb[0] >= ca[0] { need } else { -need }, 0.0]
        } else {
            [0.0, if cb[1] >= ca[1] { need } else { -need }]
        };
        ctx.push(Finding {
            code: "spacing_tight".into(),
            severity: Severity::Info,
            ids: vec![ctx.doc.elements[a].id.clone(), ctx.doc.elements[b].id.clone()],
            at: Some([(ca[0] + cb[0]) / 2.0, (ca[1] + cb[1]) / 2.0]),
            rect: Some(geometry::union(ra, rb)),
            say: format!(
                "{} and {} nearly touch ({} units apart), which reads as one shape. Space them at least 16 units apart.",
                ctx.doc.elements[a].id,
                ctx.doc.elements[b].id,
                gap.round()
            ),
            fix: json!({"tool": "revise", "move": [{"ids": [ctx.doc.elements[b].id], "by": [r2(by[0]), r2(by[1])]}]}),
            details: json!({"gap": r2(gap)}),
        });
    }
    uneven_axis(ctx, &items, true);
    uneven_axis(ctx, &items, false);
}

fn uneven_axis(ctx: &mut Ctx, items: &[(usize, Rect)], horizontal: bool) {
    let proj = |r: &Rect| -> (f32, f32, f32, f32) {
        // (along_start, along_size, cross_start, cross_size)
        if horizontal {
            (r[0], r[2], r[1], r[3])
        } else {
            (r[1], r[3], r[0], r[2])
        }
    };
    let mut sorted: Vec<usize> = items.iter().map(|&(i, _)| i).collect();
    sorted.sort_by(|&a, &b| {
        proj(&to_rect(ctx.bounds[a]))
            .2
            .total_cmp(&proj(&to_rect(ctx.bounds[b])).2)
            .then_with(|| {
                proj(&to_rect(ctx.bounds[a]))
                    .0
                    .total_cmp(&proj(&to_rect(ctx.bounds[b])).0)
            })
    });
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    for i in sorted {
        let cross = proj(&to_rect(ctx.bounds[i])).2;
        match clusters.last_mut() {
            Some(last) if cross - proj(&to_rect(ctx.bounds[*last.last().unwrap()])).2 <= 4.0 => {
                last.push(i);
            }
            _ => clusters.push(vec![i]),
        }
    }
    for cluster in clusters {
        if cluster.len() < 3 {
            continue;
        }
        let mut ordered = cluster.clone();
        ordered.sort_by(|&a, &b| {
            proj(&to_rect(ctx.bounds[a]))
                .0
                .total_cmp(&proj(&to_rect(ctx.bounds[b])).0)
        });
        // Split the row at chapter-scale gaps and at breaks in cross overlap:
        // elements that far apart are separate groups, not uneven spacing
        // within one row.
        let mut runs: Vec<Vec<usize>> = Vec::new();
        let mut run: Vec<usize> = vec![ordered[0]];
        for pair in ordered.windows(2) {
            let (pa, pb) = (
                proj(&to_rect(ctx.bounds[pair[0]])),
                proj(&to_rect(ctx.bounds[pair[1]])),
            );
            let cross_overlap = (pa.2 + pa.3).min(pb.2 + pb.3) - pa.2.max(pb.2);
            let gap = pb.0 - (pa.0 + pa.1);
            if cross_overlap < pa.3.min(pb.3) * 0.4 || !(0.0..=600.0).contains(&gap) {
                runs.push(std::mem::replace(&mut run, vec![pair[1]]));
            } else {
                run.push(pair[1]);
            }
        }
        runs.push(run);
        for ordered in &runs {
            if ordered.len() < 3 {
                continue;
            }
            let mut gaps: Vec<f32> = Vec::new();
            let mut widest: Option<(f32, usize)> = None;
            for pair in ordered.windows(2) {
                let (pa, pb) = (
                    proj(&to_rect(ctx.bounds[pair[0]])),
                    proj(&to_rect(ctx.bounds[pair[1]])),
                );
                let gap = pb.0 - (pa.0 + pa.1);
                if widest.is_none_or(|(g, _)| gap > g) {
                    widest = Some((gap, gaps.len()));
                }
                gaps.push(gap);
            }
            if gaps.len() < 2 {
                continue;
            }
            let min_gap = gaps.iter().copied().fold(f32::INFINITY, f32::min);
            let max_gap = gaps.iter().copied().fold(0.0_f32, f32::max);
            if max_gap <= 2.5 * min_gap + 16.0 {
                continue;
            }
            let (_, at_gap) = widest.unwrap();
            let (pa, pb) = (
                proj(&to_rect(ctx.bounds[ordered[at_gap]])),
                proj(&to_rect(ctx.bounds[ordered[at_gap + 1]])),
            );
            let along_mid = (pa.0 + pa.1 + pb.0) / 2.0;
            let cross_mid = (pa.2 + pa.3 / 2.0 + pb.2 + pb.3 / 2.0) / 2.0;
            let at = if horizontal {
                [along_mid, cross_mid]
            } else {
                [cross_mid, along_mid]
            };
            let ids: Vec<String> = ordered
                .iter()
                .take(12)
                .map(|&i| ctx.doc.elements[i].id.clone())
                .collect();
            ctx.push(Finding {
                code: "spacing_uneven".into(),
                severity: Severity::Info,
                ids: ids.clone(),
                at: Some(at),
                rect: Some(to_rect(ctx.bounds[ordered[at_gap]])),
                say: "These elements form a row or column with uneven gaps between them. Distribute them evenly.".into(),
                fix: json!({"tool": "layout_align", "ids": ids, "mode": if horizontal { "distribute_h" } else { "distribute_v" }}),
                details: json!({"gaps": gaps.iter().map(|g| r2(*g)).collect::<Vec<_>>()}),
            });
        }
    }
}

/// Text whose measured colour contrasts too little with what it is drawn on.
fn check_contrast(ctx: &mut Ctx, considered: usize) {
    let mut owners: Vec<usize> = ctx
        .labels
        .keys()
        .copied()
        .filter(|&i| i < considered)
        .collect();
    owners.sort_unstable();
    for owner in owners {
        let label = &ctx.labels[&owner];
        let e = &ctx.doc.elements[owner];
        let fg0 = ctx.theme.label(e);
        let alpha = fg0.a * e.style.opacity;
        if alpha < 0.05 {
            continue;
        }
        let enclosed = !matches!(e.kind.as_str(), "text" | "arrow" | "line");
        let bg = if enclosed {
            Some(fill_bg(ctx, e))
        } else {
            bg_under(ctx, owner, centre_of(label.rect))
        };
        let Some(bg) = bg else {
            continue;
        };
        let fg = composite(Color { a: alpha, ..fg0 }, bg);
        let ratio = contrast_ratio(fg, bg);
        let threshold = if label.size >= 24.0 { 3.0 } else { 4.5 };
        if ratio >= threshold {
            continue;
        }
        let suggested = ["#282839", "#ffffff"]
            .into_iter()
            .max_by(|&a, &b| {
                contrast_ratio(ctx.theme.color(a), bg)
                    .total_cmp(&contrast_ratio(ctx.theme.color(b), bg))
            })
            .unwrap_or("#282839")
            .to_owned();
        let style = if e.kind == "text" {
            json!({"ids": [e.id], "color": suggested})
        } else {
            json!({"ids": [e.id], "text_color": suggested})
        };
        ctx.push(Finding {
            code: "low_contrast".into(),
            severity: Severity::Warning,
            ids: vec![e.id.clone()],
            at: Some(centre_of(label.rect)),
            rect: Some(label.rect),
            say: format!(
                "The text of {} is hard to read (contrast {:.1} to 1, below {:.1}). Darken or lighten it against its background.",
                e.id, ratio, threshold
            ),
            fix: json!({"tool": "revise", "style": [style]}),
            details: json!({
                "ratio": r2(ratio),
                "threshold": threshold,
                "text_color": hex7(fg),
                "background": hex7(bg),
                "suggested_color": suggested,
            }),
        });
    }
}

fn bg_under(ctx: &Ctx, owner: usize, centre: Point) -> Option<Color> {
    let paper = paper_effective(&ctx.theme);
    let mut bg: Option<Color> = None;
    let mut covered_by_image = false;
    for (j, other) in ctx.doc.elements.iter().enumerate().take(owner) {
        if other.hidden || matches!(other.kind.as_str(), "scene" | "frame" | "lane") {
            continue;
        }
        let b = ctx.bounds[j];
        if centre[0] < b[0] || centre[0] > b[2] || centre[1] < b[1] || centre[1] > b[3] {
            continue;
        }
        if other.kind == "image" {
            covered_by_image = true;
            bg = None;
            continue;
        }
        covered_by_image = false;
        bg = Some(fill_bg(ctx, other));
    }
    if covered_by_image {
        None
    } else {
        Some(bg.unwrap_or(paper))
    }
}

/// Elements in no scene (when the drawing has scenes), and scenes framing nothing.
fn check_scenes(ctx: &mut Ctx) {
    let considered = ctx.doc.elements.len();
    if !ctx.doc.elements.iter().any(|e| e.kind == "scene") {
        return;
    }
    let scenes = crate::scenes::scenes(ctx.doc);
    if scenes.is_empty() {
        return;
    }
    let assigned = crate::scenes::assign(ctx.doc, &scenes);
    let mut unassigned: Vec<usize> = Vec::new();
    let mut per_scene = vec![0_usize; scenes.len()];
    for i in 0..considered.min(assigned.len()) {
        if !ctx.visible(i) || ctx.doc.elements[i].pin {
            continue;
        }
        match assigned[i] {
            Some(scene) => {
                if scene < per_scene.len() {
                    per_scene[scene] += 1;
                }
            }
            None => unassigned.push(i),
        }
    }
    if !unassigned.is_empty() {
        let mut union = to_rect(ctx.bounds[unassigned[0]]);
        for &i in &unassigned[1..] {
            union = geometry::union(union, to_rect(ctx.bounds[i]));
        }
        ctx.push(Finding {
            code: "scene_unassigned".into(),
            severity: Severity::Info,
            ids: unassigned
                .iter()
                .take(50)
                .map(|&i| ctx.doc.elements[i].id.clone())
                .collect(),
            at: Some(centre_of(union)),
            rect: Some(union),
            say: format!(
                "{} element{} belong to no scene, so in a scene replay or presentation they appear only in the closing overview.",
                unassigned.len(),
                if unassigned.len() == 1 { "" } else { "s" }
            ),
            fix: json!({"tool": "scenes", "suggest": "preview"}),
            details: json!({"count": unassigned.len(), "rect": geometry::report(union)}),
        });
    }
    for (si, scene) in scenes.iter().enumerate() {
        if per_scene.get(si).copied().unwrap_or(0) > 0 {
            continue;
        }
        ctx.push(Finding {
            code: "scene_empty".into(),
            severity: Severity::Info,
            ids: vec![scene.id.clone()],
            at: Some([
                (scene.rect[0] + scene.rect[2]) / 2.0,
                (scene.rect[1] + scene.rect[3]) / 2.0,
            ]),
            rect: Some(to_rect(scene.rect)),
            say: format!(
                "Scene {} frames no elements, so the camera rests on empty canvas.",
                scene.id
            ),
            fix: json!({"tool": "scenes", "delete": [scene.id]}),
            details: Value::Null,
        });
    }
}

/// Bindings to missing or hidden elements, parents that no longer exist, pins whose
/// host is gone, and connectors with no length to draw.
fn check_bindings(ctx: &mut Ctx) {
    for i in 0..ctx.doc.elements.len() {
        let e = &ctx.doc.elements[i];
        if e.hidden || e.kind == "scene" {
            continue;
        }
        let centre = ctx.centre(i);
        if let Some(parent) = &e.parent
            && !ctx.by_id.contains_key(parent.as_str())
        {
            ctx.push(Finding {
                code: "orphan_parent".into(),
                severity: Severity::Warning,
                ids: vec![e.id.clone()],
                at: Some(centre),
                rect: Some(to_rect(ctx.bounds[i])),
                say: format!(
                    "{} belongs to {}, which is no longer in the drawing, so it will not move with it.",
                    e.id, parent
                ),
                fix: json!({"action": format!("Remove {} from {} or attach it to an existing parent.", e.id, parent)}),
                details: json!({"parent": parent}),
            });
        }
        let is_connector = matches!(e.kind.as_str(), "arrow" | "line");
        if !is_connector && !e.pin {
            continue;
        }
        if let Some(bindings) = &e.bindings {
            let ends: [(&str, &Option<String>); 2] =
                [("start", &bindings.start_id), ("end", &bindings.end_id)];
            for (end, target) in ends {
                let Some(target_id) = target.as_deref() else {
                    continue;
                };
                if e.pin && end == "end" {
                    continue;
                }
                match ctx.by_id.get(target_id) {
                    None => {
                        let candidate = nearest_box(ctx, i, centre);
                        let reason = if e.pin {
                            "missing_pin_host"
                        } else {
                            "missing_end"
                        };
                        ctx.push(Finding {
                            code: "broken_binding".into(),
                            severity: if e.pin {
                                Severity::Warning
                            } else {
                                Severity::Blocking
                            },
                            ids: vec![e.id.clone()],
                            at: Some(centre),
                            rect: Some(to_rect(ctx.bounds[i])),
                            say: format!(
                                "{} is bound to {}, which is no longer in the drawing, so that end draws from a stale place.",
                                e.id, target_id
                            ),
                            fix: json!({"action": candidate.as_ref().map_or_else(
                                || format!("Rebind {} to an existing element, or delete it.", e.id),
                                |c| format!("Rebind {} to {}, or delete it.", e.id, c),
                            )}),
                            details: json!({
                                "reason": reason,
                                "end": end,
                                "missing_id": target_id,
                                "candidate_id": candidate,
                            }),
                        });
                    }
                    Some(&j) if ctx.doc.elements[j].hidden => {
                        ctx.push(Finding {
                            code: "broken_binding".into(),
                            severity: Severity::Warning,
                            ids: vec![e.id.clone()],
                            at: Some(centre),
                            rect: Some(to_rect(ctx.bounds[i])),
                            say: format!(
                                "{} points at {}, which is hidden, so its end floats over nothing drawn.",
                                e.id, target_id
                            ),
                            fix: json!({"action": format!("Show {} again, or rebind {} to a visible element.", target_id, e.id)}),
                            details: json!({
                                "reason": "hidden_end",
                                "end": end,
                                "target_id": target_id,
                            }),
                        });
                    }
                    _ => {}
                }
            }
        }
        if is_connector {
            let lines = geometry::lines(ctx.doc, e);
            let length: f32 = lines.iter().map(|l| geometry::measure(l).length).sum();
            if !lines.is_empty() && length < 1.0 {
                ctx.push(Finding {
                    code: "broken_binding".into(),
                    severity: Severity::Warning,
                    ids: vec![e.id.clone()],
                    at: Some(centre),
                    rect: Some(to_rect(ctx.bounds[i])),
                    say: format!(
                        "{} has no length: both ends are in the same place, so nothing draws.",
                        e.id
                    ),
                    fix: json!({"action": format!("Give {} two different ends, or delete it.", e.id)}),
                    details: json!({"reason": "zero_length"}),
                });
            }
        }
    }
}

/// UML class and relationship lint: unnamed or clipped class boxes, relationship presets whose
/// heads no longer match their meaning, generalization cycles and a composed class with two
/// wholes. All are advisory findings with ids and a suggested fix.
fn check_uml(ctx: &mut Ctx) {
    use crate::scene::{Arrowhead, Relation};
    use std::collections::{BTreeMap, BTreeSet};

    let doc = ctx.doc;
    let mut class_data: BTreeMap<&str, &crate::scene::UmlClassData> = BTreeMap::new();
    for i in 0..doc.elements.len() {
        if !ctx.visible(i) {
            continue;
        }
        let e = &doc.elements[i];
        if e.kind != "uml_class" {
            continue;
        }
        let Some(data) = e.uml_class.as_ref() else {
            continue;
        };
        class_data.insert(e.id.as_str(), data);
        let centre = ctx.centre(i);
        if data.name.trim().is_empty() {
            ctx.push(Finding {
                code: "uml_unnamed_class".into(),
                severity: Severity::Warning,
                ids: vec![e.id.clone()],
                at: Some(centre),
                rect: Some(to_rect(ctx.bounds[i])),
                say: format!(
                    "{} has no class name, so readers cannot tell what it represents.",
                    e.id
                ),
                fix: json!({"tool": "revise", "replace": [{"id": e.id, "label": "ClassName"}]}),
                details: json!({"reason": "unnamed_class"}),
            });
        }
        let clipped = crate::uml::class::clipped_labels(e);
        if !clipped.is_empty() {
            let needed = crate::uml::class::needed_width(e);
            ctx.push(Finding {
                code: "label_clipped".into(),
                severity: Severity::Warning,
                ids: vec![e.id.clone()],
                at: Some(centre),
                rect: Some(to_rect(ctx.bounds[i])),
                say: format!(
                    "{} clips {} label{} with an ellipsis because the box is too narrow. Widen it or shorten the text.",
                    e.id,
                    clipped.len(),
                    if clipped.len() == 1 { "" } else { "s" }
                ),
                fix: json!({"tool": "revise", "replace": [{"id": e.id, "box": [r2(needed), r2(e.h)]}]}),
                details: json!({
                    "reason": "class_label",
                    "labels": clipped.iter().take(6).collect::<Vec<_>>(),
                    "needed_width": r2(needed),
                }),
            });
        }
    }
    if class_data.is_empty() {
        return;
    }

    struct Edge {
        id: String,
        relation: Relation,
        start: String,
        end: String,
    }
    let mut edges: Vec<Edge> = Vec::new();
    for (i, e) in doc.elements.iter().enumerate() {
        if !ctx.visible(i) || !crate::geometry::is_connector(e) {
            continue;
        }
        let Some(relation) = e.connector.as_ref().and_then(|c| c.relation) else {
            continue;
        };
        let (_, preset_tail, preset_head, _) = crate::uml::relation::preset(relation);
        let expected = [
            preset_tail.unwrap_or(Arrowhead::None),
            preset_head.unwrap_or(Arrowhead::None),
        ];
        let actual = crate::geometry::heads(e);
        if actual != expected {
            let name = |head: Arrowhead| format!("{:?}", head);
            let expected_tail = name(expected[0]);
            let expected_head = name(expected[1]);
            ctx.push(Finding {
                code: "uml_relation_heads_mismatch".into(),
                severity: Severity::Warning,
                ids: vec![e.id.clone()],
                at: Some(ctx.centre(i)),
                rect: Some(to_rect(ctx.bounds[i])),
                say: format!(
                    "{} says it is a {} but its heads are {} at the start and {} at the end; the relation expects {} and {}.",
                    e.id,
                    crate::uml::relation::title(relation).to_lowercase(),
                    name(actual[0]),
                    name(actual[1]),
                    expected_tail,
                    expected_head
                ),
                fix: json!({
                    "action": format!(
                        "Reapply the {} relation to {}, or change the relation to match its heads.",
                        crate::uml::relation::title(relation),
                        e.id
                    )
                }),
                details: json!({
                    "relation": relation.name(),
                    "start": actual[0].name(),
                    "end": actual[1].name(),
                    "expected_start": expected[0].name(),
                    "expected_end": expected[1].name(),
                }),
            });
        }
        if let Some(bindings) = &e.bindings
            && let (Some(start), Some(end)) = (&bindings.start_id, &bindings.end_id)
            && start != end
            && class_data.contains_key(start.as_str())
            && class_data.contains_key(end.as_str())
        {
            edges.push(Edge {
                id: e.id.clone(),
                relation,
                start: start.clone(),
                end: end.clone(),
            });
        }
    }

    // Generalization edges run child -> parent. A cycle means no class can be the root.
    let mut adjacency: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for edge in &edges {
        if edge.relation == Relation::Generalization {
            adjacency
                .entry(edge.start.as_str())
                .or_default()
                .push((edge.end.as_str(), edge.id.as_str()));
        }
    }
    let mut cycles: Vec<Vec<(String, String)>> = Vec::new();
    let mut seen_cycles: BTreeSet<Vec<String>> = BTreeSet::new();
    let mut color: BTreeMap<&str, u8> = BTreeMap::new();
    let mut stack: Vec<(&str, String)> = Vec::new();
    fn dfs<'a>(
        node: &'a str,
        adjacency: &BTreeMap<&'a str, Vec<(&'a str, &'a str)>>,
        color: &mut BTreeMap<&'a str, u8>,
        stack: &mut Vec<(&'a str, String)>,
        cycles: &mut Vec<Vec<(String, String)>>,
        seen: &mut BTreeSet<Vec<String>>,
    ) {
        color.insert(node, 1);
        if let Some(next) = adjacency.get(node) {
            for &(to, connector) in next {
                match color.get(to).copied().unwrap_or(0) {
                    1 => {
                        if let Some(pos) = stack.iter().position(|(id, _)| *id == to) {
                            let mut members = Vec::new();
                            for (j, (id, _)) in stack.iter().enumerate().skip(pos) {
                                let edge = if j == stack.len() - 1 {
                                    connector.to_owned()
                                } else {
                                    stack[j + 1].1.clone()
                                };
                                members.push((id.to_string(), edge));
                            }
                            members.push((stack[pos].0.to_string(), connector.to_owned()));
                            let _ = members.pop();
                            let mut key: Vec<String> =
                                members.iter().map(|(class, _)| class.clone()).collect();
                            key.sort();
                            key.dedup();
                            if seen.insert(key) {
                                cycles.push(members);
                            }
                        }
                    }
                    0 => {
                        stack.push((to, connector.to_owned()));
                        dfs(to, adjacency, color, stack, cycles, seen);
                        stack.pop();
                    }
                    _ => {}
                }
            }
        }
        color.insert(node, 2);
    }
    let nodes: Vec<&str> = adjacency.keys().copied().collect();
    for node in nodes {
        if color.get(node).copied().unwrap_or(0) == 0 {
            stack.push((node, String::new()));
            dfs(
                node,
                &adjacency,
                &mut color,
                &mut stack,
                &mut cycles,
                &mut seen_cycles,
            );
            stack.pop();
        }
    }
    for cycle in cycles {
        let members: Vec<(String, String)> = cycle
            .into_iter()
            .filter(|(class, _)| class_data.contains_key(class.as_str()))
            .collect();
        if members.len() < 2 {
            continue;
        }
        let mut wanted: HashSet<&str> = HashSet::new();
        for (class, connector) in &members {
            wanted.insert(class.as_str());
            wanted.insert(connector.as_str());
        }
        let ids: Vec<String> = doc
            .elements
            .iter()
            .filter(|e| wanted.contains(e.id.as_str()))
            .map(|e| e.id.clone())
            .collect();
        let path: Vec<String> = members
            .iter()
            .map(|(class, _)| {
                let name = class_data
                    .get(class.as_str())
                    .map(|d| d.name.as_str())
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or(class);
                name.to_owned()
            })
            .collect();
        let first = &members[0].0;
        let centre = ctx.by_id.get(first.as_str()).map(|&i| ctx.centre(i));
        let rect = ctx
            .by_id
            .get(first.as_str())
            .map(|&i| to_rect(ctx.bounds[i]));
        ctx.push(Finding {
            code: "uml_inheritance_cycle".into(),
            severity: Severity::Warning,
            ids,
            at: centre,
            rect,
            say: format!(
                "Generalization forms a cycle: {} -> {}. A class cannot inherit from itself.",
                path.join(" -> "),
                path.first().cloned().unwrap_or_default()
            ),
            fix: json!({"action": format!(
                "Remove or reverse one generalization arrow in the cycle {}.",
                path.join(" -> ")
            )}),
            details: json!({
                "reason": "inheritance_cycle",
                "classes": members.iter().map(|(class, _)| class).collect::<Vec<_>>(),
                "connectors": members.iter().map(|(_, arrow)| arrow).collect::<Vec<_>>(),
            }),
        });
    }

    // A part class composed by more than one whole (supporting its end placement, the composition
    // diamond sits at the whole's start).
    let mut owners: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for edge in &edges {
        if edge.relation == Relation::Composition {
            owners
                .entry(edge.end.as_str())
                .or_default()
                .push((edge.start.as_str(), edge.id.as_str()));
        }
    }
    for (part, list) in owners {
        let unique_wholes: BTreeSet<&str> = list.iter().map(|(whole, _)| *whole).collect();
        if unique_wholes.len() < 2 {
            continue;
        }
        let mut wanted: HashSet<&str> = HashSet::new();
        wanted.insert(part);
        for (whole, connector) in &list {
            wanted.insert(*whole);
            wanted.insert(*connector);
        }
        let ids: Vec<String> = doc
            .elements
            .iter()
            .filter(|e| wanted.contains(e.id.as_str()))
            .map(|e| e.id.clone())
            .collect();
        let part_name = class_data
            .get(part)
            .map(|d| d.name.as_str())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(part);
        let wholes: Vec<String> = list
            .iter()
            .map(|(whole, _)| {
                class_data
                    .get(whole)
                    .map(|d| d.name.as_str())
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or(whole)
                    .to_owned()
            })
            .collect();
        let centre = ctx.by_id.get(part).map(|&i| ctx.centre(i));
        let rect = ctx.by_id.get(part).map(|&i| to_rect(ctx.bounds[i]));
        ctx.push(Finding {
            code: "uml_composition_two_owners".into(),
            severity: Severity::Warning,
            ids,
            at: centre,
            rect,
            say: format!(
                "{} is composed by more than one whole ({}); a part normally belongs to one composition.",
                part_name,
                wholes.join(", ")
            ),
            fix: json!({"action": format!(
                "Keep one composition to {}, or change the others to aggregation or association.",
                part_name
            )}),
            details: json!({
                "reason": "composition_two_owners",
                "part": part,
                "owners": unique_wholes.iter().copied().collect::<Vec<_>>(),
                "connectors": list.iter().map(|(_, arrow)| *arrow).collect::<Vec<_>>(),
            }),
        });
    }
}

fn nearest_box(ctx: &Ctx, from: usize, centre: Point) -> Option<String> {
    let mut best: Option<(f32, String)> = None;
    for (j, other) in ctx.doc.elements.iter().enumerate() {
        if j == from || other.hidden || !is_box_kind(&other.kind) {
            continue;
        }
        let d = geometry::distance(centre, ctx.centre(j));
        if d < 1500.0 && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, other.id.clone()));
        }
    }
    best.map(|(_, id)| id)
}

/// Detail that disappears or clogs at the assumed export size: text projected under
/// six pixels, hairline strokes, and strokes sampled far denser than their length.
fn check_detail(ctx: &mut Ctx, considered: usize, export_scale: f32, relevant_long: f32) {
    let page_long = relevant_long.max(1.0);
    for i in 0..considered {
        if !ctx.visible(i) {
            continue;
        }
        let e = &ctx.doc.elements[i];
        let centre = ctx.centre(i);
        if let Some(label) = ctx.labels.get(&i) {
            let projected = label.size * export_scale;
            if label.size > 0.0 && projected < 6.0 {
                let suggested = (page_long * 6.0 / label.size).ceil();
                ctx.push(Finding {
                    code: "excessive_detail".into(),
                    severity: Severity::Warning,
                    ids: vec![e.id.clone()],
                    at: Some(centre),
                    rect: Some(label.rect),
                    say: format!(
                        "The text of {} will be only {:.1} pixels tall at this export size, too small to read. Export larger or raise its font size.",
                        e.id, projected
                    ),
                    fix: json!({"action": format!("Export at least {} pixels on the long side, or raise the font size of {}.", suggested as i64, e.id)}),
                    details: json!({
                        "reason": "tiny_text",
                        "font_size": r2(label.size),
                        "projected_px": r2(projected),
                        "suggested_export_long": suggested as i64,
                    }),
                });
            }
        }
        if matches!(e.kind.as_str(), "line" | "arrow" | "freehand")
            && e.style.stroke != "transparent"
            && e.style.stroke_width > 0.05
        {
            let projected = e.style.stroke_width * export_scale;
            if projected < 0.75 {
                let suggested = ((0.75 / export_scale.max(0.001)) * 10.0).ceil() / 10.0;
                ctx.push(Finding {
                    code: "excessive_detail".into(),
                    severity: Severity::Info,
                    ids: vec![e.id.clone()],
                    at: Some(centre),
                    rect: Some(to_rect(ctx.bounds[i])),
                    say: format!(
                        "{} is drawn with a hairline that will vanish at this export size ({:.2} pixels).",
                        e.id, projected
                    ),
                    fix: json!({"tool": "revise", "style": [{"ids": [e.id], "size": r2(suggested)}]}),
                    details: json!({
                        "reason": "hairline",
                        "stroke_width": r2(e.style.stroke_width),
                        "projected_px": r2(projected),
                    }),
                });
            }
        }
        if matches!(e.kind.as_str(), "freehand" | "line") {
            let lines = geometry::lines(ctx.doc, e);
            let points: usize = lines.iter().map(Vec::len).sum();
            let length: f32 = lines.iter().map(|l| geometry::measure(l).length).sum();
            let average = length / points.max(1) as f32;
            if points > 1200 && average > 0.0 && average < 1.5 {
                ctx.push(Finding {
                    code: "excessive_detail".into(),
                    severity: Severity::Info,
                    ids: vec![e.id.clone()],
                    at: Some(centre),
                    rect: Some(to_rect(ctx.bounds[i])),
                    say: format!(
                        "{} carries {} points along {:.0} units of line, far more detail than an export can show. Simplify it and the file shrinks too.",
                        e.id, points, length
                    ),
                    fix: json!({"action": format!("Redraw {} with points no closer than a few units, or accept the detail that exports.", e.id)}),
                    details: json!({"reason": "dense_points", "points": points}),
                });
            }
        }
    }
}

/// The direct inspect tool: read-only, whole document, one page of findings.
pub(super) fn inspect_tool(draft: &mut Draft, arguments: &Value) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("limit", &[]),
            ("offset", &[]),
            ("codes", &[]),
            ("min_severity", &[]),
            ("ids", &[]),
            ("region", &[]),
            ("export_width", &[]),
            ("export_height", &[]),
            ("theme", &[]),
        ],
        &mut problems,
    );
    let limit = call
        .integer("limit", 1..=MAX_LIMIT as u64, &mut problems)
        .unwrap_or(DEFAULT_LIMIT as u64) as usize;
    let offset = call
        .integer("offset", 0..=1_000_000, &mut problems)
        .unwrap_or(0) as usize;
    let codes = call
        .has("codes")
        .then(|| call.strings("codes", 50, &mut problems));
    let min_severity = call.one_of(
        "min_severity",
        &["info", "warning", "blocking"],
        Severity::parse,
        &[],
        &mut problems,
    );
    let only_ids = if call.has("ids") {
        let names = call.strings("ids", 500, &mut problems);
        Some(draft.resolve(&names, "ids", &mut problems))
    } else {
        None
    };
    let region = call.rect("region", &mut problems);
    let export_width = call.number("export_width", 16.0..=8192.0, &mut problems);
    let export_height = call.number("export_height", 16.0..=8192.0, &mut problems);
    let theme = call.one_of(
        "theme",
        &["light", "dark"],
        |word| match word {
            "dark" => Some(true),
            "light" => Some(false),
            _ => None,
        },
        &[],
        &mut problems,
    );
    problems.check()?;
    let options = InspectOptions {
        dark: theme.unwrap_or(draft.dark),
        paper: draft.paper.clone(),
        export_width,
        export_height,
        codes,
        min_severity,
        only_ids,
        region,
        off_page: draft.mode != Mode::Tidy,
    };
    let report = inspect_document(&draft.document, draft.canvas, &options);
    Ok(ToolResult::ok(report.to_json(limit, offset)))
}

#[cfg(test)]
mod tests {
    use super::super::testing::run;
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::Element;

    fn headless(mode: Mode) -> Draft {
        Draft::new(Document::default(), 0, Profile::Headless, mode)
    }

    fn find<'a>(report: &'a Value, code: &str) -> Option<&'a Value> {
        report["findings"]
            .as_array()?
            .iter()
            .find(|f| f["code"] == code)
    }

    fn find_ids<'a>(report: &'a Value, code: &str, ids: &[&str]) -> Option<&'a Value> {
        report["findings"].as_array()?.iter().find(|f| {
            f["code"] == code
                && ids.iter().all(|id| {
                    f["ids"]
                        .as_array()
                        .is_some_and(|l| l.iter().any(|v| v == id))
                })
        })
    }

    /// Apply a finding's suggested tool call (minus its tool name) and return the reply.
    fn apply_fix(d: &mut Draft, finding: &Value) -> Value {
        let mut args = finding["fix"].clone();
        let tool = args["tool"].as_str().unwrap().to_owned();
        args.as_object_mut().unwrap().remove("tool");
        run(d, &tool, args)
    }

    fn inspect(d: &mut Draft) -> Value {
        run(d, "inspect", json!({}))
    }

    #[test]
    fn a_blank_drawing_blocks_finish_until_accepted() {
        let mut d = headless(Mode::Draw);
        let report = inspect(&mut d);
        assert_eq!(report["blank"], true, "{report}");
        let finding = find(&report, "blank_result").expect("blank finding");
        assert_eq!(finding["severity"], "blocking", "{finding}");
        let first = run(&mut d, "finish", json!({}));
        assert_eq!(first["finished"], false, "{first}");
        assert!(
            first["warnings"].to_string().contains("blank_result"),
            "{first}"
        );
        let kept = run(&mut d, "finish", json!({"accept": ["blank_result"]}));
        assert_eq!(kept["finished"], true, "{kept}");
    }

    #[test]
    fn clipped_text_is_measured_and_its_fix_makes_room() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "tiny", "kind": "rect", "at": [40, 40], "box": [160, 30], "label": "Quarterly results", "font_size": 40}]}),
        );
        let report = inspect(&mut d);
        let finding = find_ids(&report, "text_clipped", &["tiny"]).expect("clipped text");
        assert_eq!(finding["severity"], "blocking", "{finding}");
        assert!(
            finding["details"]["needed_height"].as_f64().unwrap() > 30.0,
            "{finding}"
        );
        let finding = finding.clone();
        apply_fix(&mut d, &finding);
        let report = inspect(&mut d);
        assert!(
            find_ids(&report, "text_clipped", &["tiny"]).is_none(),
            "the suggested taller box fits the label: {report}"
        );
    }

    #[test]
    fn a_meaningful_overlap_carries_a_separating_move() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "a", "kind": "rect", "at": [0, 0], "box": [200, 100], "label": "A"},
                {"id": "b", "kind": "rect", "at": [60, 10], "box": [200, 100], "label": "B"},
            ]}),
        );
        let report = inspect(&mut d);
        let finding = find_ids(&report, "shapes_overlap", &["a", "b"]).expect("overlap");
        assert_eq!(finding["severity"], "blocking", "{finding}");
        let finding = finding.clone();
        apply_fix(&mut d, &finding);
        let report = inspect(&mut d);
        assert!(
            find_ids(&report, "shapes_overlap", &["a", "b"]).is_none(),
            "the suggested move separates them: {report}"
        );
    }

    #[test]
    fn low_contrast_text_gets_a_readable_suggested_colour() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "card", "kind": "rect", "at": [40, 40], "box": [240, 80], "label": "Hello", "fill": "#ffffff", "text_color": "#ffffff"}]}),
        );
        let report = inspect(&mut d);
        let finding = find_ids(&report, "low_contrast", &["card"]).expect("low contrast");
        assert_eq!(
            finding["details"]["suggested_color"], "#282839",
            "{finding}"
        );
        let finding = finding.clone();
        apply_fix(&mut d, &finding);
        let report = inspect(&mut d);
        assert!(
            find_ids(&report, "low_contrast", &["card"]).is_none(),
            "the suggested colour reads: {report}"
        );
    }

    #[test]
    fn a_connector_through_an_unrelated_box_is_rerouted_around_it() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "a", "kind": "rect", "at": [40, 300], "box": [120, 60]},
                    {"id": "mid", "kind": "rect", "at": [320, 290], "box": [120, 80]},
                    {"id": "b", "kind": "rect", "at": [600, 300], "box": [120, 60]},
                ],
                "arrows": [{"id": "rel", "from": "a", "to": "b"}],
            }),
        );
        let report = inspect(&mut d);
        let finding =
            find_ids(&report, "connector_crosses_shape", &["rel", "mid"]).expect("crossing");
        let finding = finding.clone();
        apply_fix(&mut d, &finding);
        let report = inspect(&mut d);
        assert!(
            find_ids(&report, "connector_crosses_shape", &["rel", "mid"]).is_none(),
            "the suggested reroute clears the box: {report}"
        );
    }

    #[test]
    fn crossing_connectors_are_named_with_their_crossing_point() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "a", "kind": "rect", "at": [40, 40], "box": [120, 60]},
                    {"id": "b", "kind": "rect", "at": [600, 400], "box": [120, 60]},
                    {"id": "c", "kind": "rect", "at": [40, 400], "box": [120, 60]},
                    {"id": "e", "kind": "rect", "at": [600, 40], "box": [120, 60]},
                ],
                "arrows": [
                    {"id": "down", "from": "a", "to": "b"},
                    {"id": "up", "from": "c", "to": "e"},
                ],
            }),
        );
        let report = inspect(&mut d);
        let finding = find(&report, "connector_crossing").expect("crossing connectors");
        assert!(
            finding["at"].is_array(),
            "the crossing point is reported: {finding}"
        );
        let finding = finding.clone();
        apply_fix(&mut d, &finding);
        let report = inspect(&mut d);
        assert!(
            find(&report, "connector_crossing").is_none(),
            "the suggested reroute separates the connectors: {report}"
        );
    }

    #[test]
    fn off_page_content_and_a_binding_to_nothing_are_blocking() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "edge", "kind": "rect", "at": [-100, 700], "box": [200, 100]}]}),
        );
        let report = inspect(&mut d);
        let finding = find_ids(&report, "off_canvas", &["edge"]).expect("off page");
        assert_eq!(finding["severity"], "blocking", "{finding}");
        // No aggregate bulk move is offered: the remedy is advice in words
        // naming the cut content, never a revise that piles the drawing
        // into the page. An individual repair still clears it.
        assert!(
            finding["fix"].get("tool").is_none(),
            "off-canvas must not offer a bulk move: {finding}"
        );
        assert!(
            finding["fix"]["action"]
                .as_str()
                .is_some_and(|a| a.contains("edge")),
            "{finding}"
        );
        run(
            &mut d,
            "revise",
            json!({"move": [{"ids": ["edge"], "by": [100.0, -100.0]}]}),
        );
        let report = inspect(&mut d);
        assert!(
            find_ids(&report, "off_canvas", &["edge"]).is_none(),
            "{report}"
        );

        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "lost".into();
        arrow.points = vec![[200.0, 100.0], [400.0, 100.0]];
        arrow.bindings = Some(crate::scene::Bindings {
            start_id: Some("edge".into()),
            end_id: Some("ghost".into()),
            ..Default::default()
        });
        let mut document = d.stage();
        document.elements.push(arrow);
        let mut d = Draft::new(document, 0, Profile::Headless, Mode::Diagram);
        let report = inspect(&mut d);
        let finding = find_ids(&report, "broken_binding", &["lost"]).expect("broken binding");
        assert_eq!(finding["severity"], "blocking", "{finding}");
        assert_eq!(finding["details"]["missing_id"], "ghost", "{finding}");
        let done = run(&mut d, "finish", json!({}));
        assert_eq!(done["finished"], false, "{done}");
    }

    #[test]
    fn editor_finish_revalidates_blocking_findings_until_accepted() {
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "a", "kind": "rect", "at": [0, 0], "box": [200, 100], "label": "A"},
                {"id": "b", "kind": "rect", "at": [60, 10], "box": [200, 100], "label": "B"},
            ]}),
        );
        run(&mut d, "look", json!({}));
        let first = run(&mut d, "finish", json!({}));
        assert_eq!(first["finished"], false, "{first}");
        let second = run(&mut d, "finish", json!({}));
        assert_eq!(second["finished"], false, "still blocking: {second}");
        assert!(
            second["warnings"].to_string().contains("shapes_overlap"),
            "{second}"
        );
        let still = run(&mut d, "finish", json!({"accept": ["shapes_overlap"]}));
        assert_eq!(
            still["finished"], false,
            "the buried label still blocks: {still}"
        );
        let kept = run(
            &mut d,
            "finish",
            json!({"accept": ["shapes_overlap", "label_overlap"]}),
        );
        assert_eq!(kept["finished"], true, "{kept}");
    }

    #[test]
    fn a_valid_diagram_and_a_nested_ui_card_are_quiet() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "panel", "kind": "ui_card", "at": [40, 40], "box": [480, 260], "label": "Panel"},
                    {"id": "button", "kind": "ui_button", "at": [80, 120], "box": [160, 48], "label": "Open"},
                    {"id": "store", "kind": "database", "at": [640, 120], "box": [180, 120], "label": "Store"},
                ],
                "arrows": [{"id": "rel", "from": "button", "to": "store"}],
            }),
        );
        let report = inspect(&mut d);
        assert_eq!(report["summary"]["blocking"], 0, "{report}");
        assert_eq!(report["summary"]["total"], 0, "{report}");
    }

    #[test]
    fn reports_page_and_filter_deterministically() {
        let mut d = headless(Mode::Diagram);
        let shapes: Vec<Value> = (0..3)
            .map(|k| {
                json!({"id": format!("tiny{k}"), "kind": "rect", "at": [40, 40 + k * 120], "box": [160, 30], "label": "Quarterly results", "font_size": 40})
            })
            .collect();
        run(&mut d, "shapes", json!({"shapes": shapes}));
        let report = inspect_document(&d.document, d.canvas, &InspectOptions::default());
        assert!(report.total >= 3, "{report:?}");
        let (first, next) = report.page(2, 0);
        assert_eq!(first.len(), 2);
        assert_eq!(next, Some(2));
        let (rest, next) = report.page(2, 2);
        assert_eq!(rest.len(), report.total - 2);
        assert_eq!(next, None);
        let clipped = inspect_document(
            &d.document,
            d.canvas,
            &InspectOptions {
                codes: Some(vec!["text_clipped".into()]),
                ..Default::default()
            },
        );
        assert_eq!(clipped.total, 3, "{clipped:?}");
        assert!(clipped.findings.iter().all(|f| f.code == "text_clipped"));
        let blocking = inspect_document(
            &d.document,
            d.canvas,
            &InspectOptions {
                min_severity: Some(Severity::Blocking),
                ..Default::default()
            },
        );
        assert!(
            blocking
                .findings
                .iter()
                .all(|f| f.severity == Severity::Blocking)
        );
        assert_eq!(report.blocking().len(), report.count(Severity::Blocking));
        let filtered = run(
            &mut d,
            "inspect",
            json!({"ids": ["tiny0"], "codes": ["text_clipped"]}),
        );
        assert_eq!(filtered["summary"]["total"], 1, "{filtered}");
    }

    #[test]
    fn unassigned_scene_members_and_tiny_export_text_are_reported() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "s1", "at": [0, 0], "box": [300, 200]}]}),
        );
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "outside", "kind": "rect", "at": [800, 600], "box": [120, 60], "label": "Outside"}]}),
        );
        let report = inspect(&mut d);
        let finding = find(&report, "scene_unassigned").expect("unassigned scene member");
        assert_eq!(finding["severity"], "info", "{finding}");
        let tiny = inspect_document(
            &d.document,
            d.canvas,
            &InspectOptions {
                export_width: Some(100.0),
                ..Default::default()
            },
        );
        assert!(
            tiny.findings
                .iter()
                .any(|f| f.code == "excessive_detail" && f.details["reason"] == "tiny_text"),
            "{tiny:?}"
        );
    }

    #[test]
    fn clipped_text_beyond_the_pair_cap_is_found_and_finish_says_so() {
        let mut document = Document::default();
        for i in 0..5001 {
            let mut e = Element::new("rect", 0.0, 0.0);
            e.id = format!("r{i}");
            (e.x, e.y, e.w, e.h) = (
                (i % 80) as f32 * 300.0,
                (i / 80) as f32 * 300.0,
                100.0,
                60.0,
            );
            if i == 5000 {
                e.id = "last".into();
                (e.w, e.h) = (160.0, 30.0);
                e.label = Some("Quarterly results".into());
                e.style.font_size = Some(40.0);
            }
            document.elements.push(e);
        }
        let page = [0.0, 0.0, 24_000.0, 18_900.0];
        let report = inspect_document(&document, page, &InspectOptions::default());
        assert!(report.truncated, "pair checks are capped at 5000 elements");
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "text_clipped" && f.ids == ["last"]),
            "clipped text on the very last element is still found: {:?}",
            report
                .findings
                .iter()
                .filter(|f| f.code == "text_clipped")
                .count()
        );
        let mut d = Draft::new(document, 0, Profile::Headless, Mode::Diagram);
        d.canvas = page;
        d.looks = 1;
        let refused = run(&mut d, "finish", json!({}));
        assert_eq!(refused["finished"], false, "{refused}");
        assert!(
            refused["warnings"]
                .to_string()
                .contains("inspection_incomplete"),
            "an incomplete inspection is disclosed, not a clean bill: {refused}"
        );
        let kept = run(
            &mut d,
            "finish",
            json!({"accept": ["inspection_incomplete", "text_clipped"]}),
        );
        assert_eq!(kept["finished"], true, "{kept}");
    }

    #[test]
    fn advisory_cap_never_drops_a_late_blocker() {
        let mut document = Document::default();
        for i in 0..2050 {
            let mut e = Element::new("rect", (i % 50) as f32 * 200.0, (i / 50) as f32 * 200.0);
            e.id = format!("w{i}");
            (e.w, e.h) = (80.0, 120.0);
            e.label = Some("CONSTANTINOPLE".into());
            e.style.font_size = Some(16.0);
            document.elements.push(e);
        }
        let mut a = Element::new("rect", 90_000.0, 90_000.0);
        a.id = "oa".into();
        (a.w, a.h) = (200.0, 100.0);
        let mut b = Element::new("rect", 90_060.0, 90_010.0);
        b.id = "ob".into();
        (b.w, b.h) = (200.0, 100.0);
        document.elements.push(a);
        document.elements.push(b);
        let report = inspect_document(
            &document,
            [0.0, 0.0, 100_000.0, 100_000.0],
            &InspectOptions::default(),
        );
        assert!(report.advisory_truncated, "advisory findings were capped");
        assert!(!report.truncated, "every blocking check was complete");
        assert!(
            report.total > MAX_FINDINGS,
            "blockers land past the advisory cap: {}",
            report.total
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "text_awkward_wrap"),
            "the awkward wraps that filled the cap are present"
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "shapes_overlap" && f.severity == Severity::Blocking),
            "the late blocking overlap is not lost to the advisory cap"
        );
    }

    #[test]
    fn a_label_buried_under_a_labelled_shape_is_one_finding() {
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "card", "kind": "ui_card", "at": [400, 150], "box": [400, 400], "label": "Card"},
                {"id": "password", "kind": "ui_input", "at": [440, 322], "box": [320, 48], "label": "Password"},
            ]}),
        );
        let report = inspect(&mut d);
        let overlaps: Vec<&Value> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] == "label_overlap")
            .collect();
        assert_eq!(overlaps.len(), 1, "one collision, one finding: {report}");
    }

    #[test]
    fn inspect_is_offered_in_every_profile_and_mode() {
        let _pin = crate::canvas_api::scoped_script::pin_scoped_on(true);
        for profile in [Profile::Headless, Profile::Editor, Profile::Live] {
            let names: Vec<String> = super::super::registry::catalogue(profile)
                .iter()
                .filter_map(|t| t["name"].as_str().map(str::to_owned))
                .collect();
            assert!(
                names.iter().any(|n| n == "inspect"),
                "{profile:?}: {names:?}"
            );
        }
        for mode in Mode::ALL {
            assert!(mode.allowed().contains(&"inspect"), "{}", mode.name());
        }
        let mut live = Draft::new(Document::default(), 0, Profile::Live, Mode::Annotate);
        let report = run(&mut live, "inspect", json!({}));
        assert_eq!(report["blank"], true, "{report}");
    }

    fn el(kind: &str, id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new(kind, x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, w, h);
        e
    }

    fn find_pair<'a>(report: &'a Report, code: &str, a: &str, b: &str) -> Option<&'a Finding> {
        report.findings.iter().find(|f| {
            f.code == code && f.ids.iter().any(|i| i == a) && f.ids.iter().any(|i| i == b)
        })
    }

    /// A synthetic six-slide deck: scene-matching backgrounds behind their
    /// content, a connector drawn on the first slide's background, a real
    /// node crossing, a large non-scene panel a connector passes through,
    /// one intentional bleed past a scene edge, and one unassigned element
    /// far beyond any 1200x800 rectangle.
    fn six_scene_deck() -> Document {
        let mut doc = Document::default();
        let scene_xy = |n: usize| (((n - 1) % 3) as f32 * 1700.0, ((n - 1) / 3) as f32 * 1100.0);
        for n in 1..=6 {
            let (x, y) = scene_xy(n);
            doc.elements
                .push(el("scene", &format!("s{n}"), x, y, 1600.0, 900.0));
        }
        for n in 1..=6 {
            let (x, y) = scene_xy(n);
            doc.elements
                .push(el("rect", &format!("bg{n}"), x, y, 1600.0, 900.0));
        }
        // Slide 1 content over bg1, with a bound connector between them.
        doc.elements
            .push(el("rect", "a1", 100.0, 120.0, 200.0, 90.0));
        doc.elements
            .push(el("rect", "a2", 700.0, 500.0, 200.0, 90.0));
        // Unbound, so only the backdrop rule itself can spare bg1: the
        // bound-inside exemption cannot apply without bindings.
        let mut rel = el("arrow", "rel", 0.0, 0.0, 800.0, 470.0);
        rel.points = vec![[300.0, 165.0], [700.0, 545.0]];
        rel.style.route = crate::scene::Route::Elbow;
        doc.elements.push(rel);
        // Slide 3: a connector through a real node (must still warn).
        doc.elements
            .push(el("rect", "p", 3500.0, 300.0, 160.0, 80.0));
        doc.elements
            .push(el("rect", "mid", 3850.0, 290.0, 180.0, 100.0));
        doc.elements
            .push(el("rect", "q", 4300.0, 300.0, 160.0, 80.0));
        let mut thru = el("arrow", "thru", 0.0, 0.0, 960.0, 80.0);
        thru.points = vec![[3660.0, 340.0], [4300.0, 340.0]];
        thru.bindings = Some(crate::scene::Bindings {
            start_id: Some("p".into()),
            end_id: Some("q".into()),
            ..Default::default()
        });
        doc.elements.push(thru);
        // A large panel that matches no scene: a connector across it warns.
        let (sx, sy) = scene_xy(4);
        doc.elements
            .push(el("rect", "panel", sx + 100.0, sy + 100.0, 1200.0, 700.0));
        doc.elements
            .push(el("rect", "in1", sx + 200.0, sy + 400.0, 160.0, 80.0));
        doc.elements
            .push(el("rect", "in2", sx + 1000.0, sy + 400.0, 160.0, 80.0));
        // Unbound across the panel interior: no bound-end exemption, and
        // the panel matches no scene, so the backdrop rule cannot spare it.
        let mut across = el("arrow", "across", 0.0, 0.0, 1000.0, 80.0);
        across.points = vec![[sx + 150.0, sy + 440.0], [sx + 1150.0, sy + 440.0]];
        doc.elements.push(across);
        // Intentional bleed: centred in scene 2, reaching 80 past its edge.
        let (x2, y2) = scene_xy(2);
        doc.elements
            .push(el("rect", "bleed", x2 + 1520.0, y2 + 300.0, 160.0, 80.0));
        // Unassigned content beyond every scene (and beyond 1200x800).
        doc.elements
            .push(el("rect", "stray", 9000.0, 9000.0, 160.0, 80.0));
        doc
    }

    #[test]
    fn six_scene_deck_has_no_false_1200x800_blocker_or_background_crossing() {
        let doc = six_scene_deck();
        // Drawing target: no assumed page, so nothing is off-page.
        let drawing =
            inspect_document_for_target(&doc, InspectTarget::Drawing, &InspectOptions::default());
        assert_eq!(drawing.target.word(), "drawing");
        assert_eq!(drawing.target.label(), "Checking drawing");
        assert!(
            drawing.findings.iter().all(|f| f.code != "off_canvas"),
            "drawing inspection must not assume a 1200x800 page: {:?}",
            drawing
                .findings
                .iter()
                .filter(|f| f.code == "off_canvas")
                .collect::<Vec<_>>()
        );
        assert!(
            find_pair(&drawing, "connector_crosses_shape", "rel", "bg1").is_none(),
            "a connector on its own scene background is not crossing it"
        );
        assert!(find_pair(&drawing, "connector_crosses_shape", "thru", "mid").is_some());
        assert!(
            find_pair(&drawing, "connector_crosses_shape", "across", "panel").is_some(),
            "a large containing panel that matches no scene still warns"
        );
        // Scenes target: per-scene judgement, bleed advisory, stray unassigned.
        let scenes =
            inspect_document_for_target(&doc, InspectTarget::Scenes, &InspectOptions::default());
        assert_eq!(scenes.target.label(), "Checking scenes");
        assert!(
            scenes.findings.iter().all(|f| f.code != "off_canvas"),
            "scene inspection has no page blocker: {:?}",
            scenes
                .findings
                .iter()
                .filter(|f| f.code == "off_canvas")
                .collect::<Vec<_>>()
        );
        assert!(find_pair(&scenes, "connector_crosses_shape", "rel", "bg1").is_none());
        assert!(find_pair(&scenes, "connector_crosses_shape", "thru", "mid").is_some());
        assert!(find_pair(&scenes, "connector_crosses_shape", "across", "panel").is_some());
        let bleed = scenes
            .findings
            .iter()
            .find(|f| f.code == "scene_clip" && f.ids == ["bleed"])
            .expect("bleed past its scene edge is reported");
        assert_eq!(bleed.severity, Severity::Info, "{bleed:?}");
        assert!(
            scenes
                .findings
                .iter()
                .all(|f| !(f.code == "scene_clip" && f.ids.iter().any(|i| i.starts_with("bg")))),
            "scene-matching backgrounds are not clipped by their own scene"
        );
        let stray = scenes
            .findings
            .iter()
            .find(|f| f.code == "scene_unassigned")
            .expect("unassigned advisory");
        assert_eq!(stray.severity, Severity::Info);
        assert!(stray.ids.iter().any(|i| i == "stray"), "{stray:?}");
        assert!(stray.say.contains("closing overview"), "{}", stray.say);
        // Explicit page target: the real 1200x800 crop blocks, with advice
        // in words (no bulk move), and the background crossing stays gone.
        let page = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert_eq!(page.target.label(), "Checking page crop 1200\u{d7}800");
        let off = page
            .findings
            .iter()
            .find(|f| f.code == "off_canvas")
            .expect("real explicit-page overrun is blocking");
        assert_eq!(off.severity, Severity::Blocking);
        assert!(
            off.fix.get("tool").is_none(),
            "no aggregate bulk move is offered: {off:?}"
        );
        assert!(off.details["count"].as_u64().unwrap() > 1, "{off:?}");
        assert!(find_pair(&page, "connector_crosses_shape", "rel", "bg1").is_none());
        assert!(find_pair(&page, "connector_crosses_shape", "thru", "mid").is_some());
        // Headless finish over an explicit canvas still refuses, and its
        // warning carries the advice fix, not a destructive bulk move.
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Diagram);
        d.canvas = [0.0, 0.0, 1200.0, 800.0];
        d.looks = 1;
        let done = run(&mut d, "finish", json!({}));
        assert_eq!(done["finished"], false, "{done}");
        let warning = done["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["code"] == "off_canvas")
            .expect("finish reports the page overrun");
        assert!(
            warning["fix"].get("tool").is_none(),
            "finish must not recommend a bulk move: {warning}"
        );
    }

    fn arc_midpoint(doc: &Document, id: &str) -> Point {
        let index = crate::geometry::Index::new(doc);
        let e = doc.elements.iter().find(|e| e.id == id).unwrap();
        let path = crate::geometry::arrow_points_with(&index, e);
        let total = crate::geometry::path_length(&path);
        crate::geometry::along(&path, total / 2.0)
    }

    fn labelled_box(id: &str, cx: f32, cy: f32, label: &str) -> Element {
        let mut e = el("rect", id, cx - 100.0, cy - 40.0, 200.0, 80.0);
        e.label = Some(label.into());
        e
    }

    #[test]
    fn elbow_connector_label_is_judged_at_its_arc_midpoint_not_bounds_centre() {
        let mut doc = Document::default();
        let mut a = el("rect", "a", 100.0, 100.0, 120.0, 60.0);
        a.label = Some("Alpha".into());
        let mut b = el("rect", "b", 620.0, 440.0, 120.0, 60.0);
        b.label = Some("Beta".into());
        let mut eval = el("arrow", "eval", 0.0, 0.0, 740.0, 500.0);
        eval.points = vec![[220.0, 130.0], [220.0, 500.0], [620.0, 470.0]];
        eval.style.route = crate::scene::Route::Elbow;
        eval.label = Some("evaluate".into());
        eval.bindings = Some(crate::scene::Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        doc.elements.push(a);
        doc.elements.push(b);
        doc.elements.push(eval);
        let mid = arc_midpoint(&doc, "eval");
        // A box whose label sits over the resolved path's bounds centre
        // (where the old bounds-centre placement wrongly put the label).
        // For this L-shaped elbow the arc midpoint is far from that centre.
        let index = crate::geometry::Index::new(&doc);
        let eb = crate::geometry::bounds(
            &index,
            doc.elements.iter().find(|e| &e.id == "eval").unwrap(),
        );
        let centre = [(eb[0] + eb[2]) / 2.0, (eb[1] + eb[3]) / 2.0];
        assert!(
            geometry::distance(mid, centre) > 80.0,
            "fixture: arc midpoint {mid:?} must differ from bounds centre {centre:?}"
        );
        doc.elements
            .push(labelled_box("cover", centre[0], centre[1], "Gamma gamma"));
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert!(
            find_pair(&report, "label_overlap", "eval", "cover").is_none(),
            "no false overlap at the bounds centre: {:?}",
            report
                .findings
                .iter()
                .filter(|f| f.code == "label_overlap")
                .collect::<Vec<_>>()
        );
        // ... while a real collision at the arc midpoint is still found.
        doc.elements
            .push(labelled_box("hit", mid[0], mid[1], "Delta delta"));
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert!(
            find_pair(&report, "label_overlap", "eval", "hit").is_some(),
            "real label collision at the arc midpoint: {:?}",
            report
                .findings
                .iter()
                .filter(|f| f.code == "label_overlap")
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn straight_curved_and_rotated_connector_labels_collide_where_drawn() {
        // Straight, bound: midpoint is the chord centre; a box there collides.
        let mut doc = Document::default();
        doc.elements
            .push(el("rect", "l", 100.0, 700.0, 120.0, 60.0));
        doc.elements
            .push(el("rect", "r", 500.0, 700.0, 120.0, 60.0));
        let mut flow = el("arrow", "flow", 0.0, 0.0, 400.0, 60.0);
        flow.points = vec![[220.0, 730.0], [500.0, 730.0]];
        flow.label = Some("flows".into());
        flow.bindings = Some(crate::scene::Bindings {
            start_id: Some("l".into()),
            end_id: Some("r".into()),
            ..Default::default()
        });
        doc.elements.push(flow);
        let mid = arc_midpoint(&doc, "flow");
        doc.elements
            .push(labelled_box("shot", mid[0], mid[1], "Target text"));
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert!(
            find_pair(&report, "label_overlap", "flow", "shot").is_some(),
            "straight connector real collision"
        );
        // Curved, bound: the arc midpoint bows away from the chord centre,
        // and judging there still finds a real collision.
        let mut doc = Document::default();
        doc.elements
            .push(el("rect", "l2", 100.0, 100.0, 120.0, 60.0));
        doc.elements
            .push(el("rect", "r2", 500.0, 400.0, 120.0, 60.0));
        let mut bend = el("arrow", "bend", 0.0, 0.0, 620.0, 460.0);
        bend.points = vec![[220.0, 130.0], [500.0, 430.0]];
        bend.style.route = crate::scene::Route::Curved;
        bend.label = Some("curves".into());
        bend.bindings = Some(crate::scene::Bindings {
            start_id: Some("l2".into()),
            end_id: Some("r2".into()),
            ..Default::default()
        });
        doc.elements.push(bend);
        let mid = arc_midpoint(&doc, "bend");
        doc.elements
            .push(labelled_box("shot2", mid[0], mid[1], "Target text"));
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert!(
            find_pair(&report, "label_overlap", "bend", "shot2").is_some(),
            "curved connector real collision at its arc midpoint {mid:?}"
        );
        // Rotated, unbound elbow: rotation moves the arc midpoint away from
        // the bounds centre. Nothing collides at the centre; a real box at
        // the rotated midpoint does collide.
        let mut doc = Document::default();
        let mut spin = el("arrow", "spin", 100.0, 300.0, 300.0, 200.0);
        spin.points = vec![[0.0, 0.0], [300.0, 0.0], [300.0, 200.0]];
        spin.rotation = 90.0;
        spin.label = Some("spins".into());
        doc.elements.push(spin);
        let mid = arc_midpoint(&doc, "spin");
        let centre = [250.0, 400.0];
        assert!(
            geometry::distance(mid, centre) > 40.0,
            "fixture: rotated arc midpoint {mid:?} differs from centre {centre:?}"
        );
        doc.elements
            .push(labelled_box("away", centre[0], centre[1], "Elsewhere"));
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert!(
            find_pair(&report, "label_overlap", "spin", "away").is_none(),
            "rotated label is not judged at the bounds centre"
        );
        doc.elements
            .push(labelled_box("hit3", mid[0], mid[1], "Target text"));
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert!(
            find_pair(&report, "label_overlap", "spin", "hit3").is_some(),
            "rotated connector real collision at its arc midpoint {mid:?}"
        );
    }

    #[test]
    fn inspect_is_a_script_binding_and_the_call_changes_nothing() {
        // Both engines bind canvas.<tool> from the registry list (the Rust
        // engine directly, the TS engine from the list sent with each run),
        // so inspect being registered as a Tool binding is what exposes it.
        assert!(
            super::super::registry::script_names().contains(&"inspect"),
            "canvas.inspect is not in the registry script list"
        );
        assert!(
            super::super::registry::engine_tool_names().contains(&"inspect"),
            "canvas.inspect is not sent to the TS engine"
        );
        assert!(super::super::registry::script_callable("inspect"));
        // The same draft call a script makes (arguments minus id/revision)
        // reports the finding and spends no revision and changes nothing,
        // however often a program repeats it.
        let mut d = headless(Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "tiny", "kind": "rect", "at": [40, 40], "box": [160, 30], "label": "Quarterly results", "font_size": 40}]}),
        );
        let (revision, elements) = (d.revision, d.document.elements.len());
        for _ in 0..3 {
            let report = run(&mut d, "inspect", json!({"codes": ["text_clipped"]}));
            assert_eq!(report["summary"]["total"], 1, "{report}");
            assert_eq!(report["findings"][0]["severity"], "blocking", "{report}");
            assert_eq!(report["summary"]["truncated"], false, "{report}");
            assert_eq!(d.revision, revision, "inspect spent a revision");
            assert_eq!(
                d.document.elements.len(),
                elements,
                "inspect changed the drawing"
            );
        }
    }

    #[test]
    fn timeline_label_overlap_is_reported_in_inspect_and_finish() {
        let mut doc = Document::default();
        let mut tl = el("timeline", "story", 40.0, 40.0, 700.0, 420.0);
        tl.timeline = Some(crate::scene::TimelineData {
            text: "timeline
lane work Work
track a #e03131 Alpha
2020 start a work Start
2024 event a Salyut 1 launch mission
2024 event a Apollo 11 mission
"
            .into(),
            until: None,
        });
        doc.elements.push(tl);
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        let finding = report
            .findings
            .iter()
            .find(|f| f.code == "timeline_label_overlap")
            .unwrap_or_else(|| panic!("timeline label overlap missing: {:?}", report.by_code()));
        assert!(finding.ids.contains(&"story".to_owned()), "{finding:?}");
        // The same defect is repeated by finish on a headless draft.
        let mut draft = Draft::new(doc, 0, Profile::Headless, Mode::Diagram);
        draft.canvas = [0.0, 0.0, 1200.0, 800.0];
        let finished = run(&mut draft, "finish", json!({"summary": "timeline"}));
        assert!(
            finished["warnings"]
                .as_array()
                .is_some_and(|w| w.iter().any(|w| w["code"] == "timeline_label_overlap")),
            "{finished}"
        );
    }

    #[test]
    fn an_arrow_label_overlapping_a_shape_is_reported() {
        let mut doc = Document::default();
        let mut edge = el("arrow", "edge", 0.0, 0.0, 360.0, 0.0);
        edge.points = vec![[40.0, 140.0], [420.0, 140.0]];
        edge.label = Some("assigns courier".into());
        edge.style.font_size = Some(16.0);
        doc.elements.push(edge);
        let mut box_el = el("rect", "box", 200.0, 120.0, 150.0, 50.0);
        box_el.label = Some("Box".into());
        doc.elements.push(box_el);
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        let finding = report
            .findings
            .iter()
            .find(|f| f.code == "arrow_label_overlap")
            .unwrap_or_else(|| panic!("arrow label overlap missing: {:?}", report.findings));
        assert!(
            finding.ids.contains(&"edge".to_owned()) && finding.ids.contains(&"box".to_owned())
        );
    }

    #[test]
    fn opposite_arrows_on_top_of_each_other_are_reported() {
        let mut doc = Document::default();
        doc.elements.push(el("rect", "a", 40.0, 80.0, 120.0, 70.0));
        doc.elements.push(el("rect", "b", 500.0, 80.0, 120.0, 70.0));
        let mut forward = el("arrow", "go", 0.0, 0.0, 340.0, 0.0);
        forward.points = vec![[160.0, 115.0], [500.0, 115.0]];
        forward.bindings = Some(crate::scene::Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Default::default()
        });
        let mut back = el("arrow", "back", 0.0, 0.0, 340.0, 0.0);
        back.points = vec![[500.0, 115.0], [160.0, 115.0]];
        back.bindings = Some(crate::scene::Bindings {
            start_id: Some("b".into()),
            end_id: Some("a".into()),
            ..Default::default()
        });
        doc.elements.push(forward);
        doc.elements.push(back);
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        let finding = report
            .findings
            .iter()
            .find(|f| f.code == "opposite_arrows")
            .unwrap_or_else(|| panic!("opposite arrows missing: {:?}", report.findings));
        assert!(finding.ids.contains(&"go".to_owned()) && finding.ids.contains(&"back".to_owned()));
    }

    #[test]
    fn a_callout_box_or_arrow_covering_a_chart_value_label_is_reported() {
        let mut chart = el("chart", "sales", 40.0, 40.0, 600.0, 360.0);
        chart.chart = Some(crate::scene::ChartData {
            text: "chart bar
title Bakery sales
labels values
data
Month,Sales
Jan,120
Feb,150
"
            .into(),
            reveal: None,
        });
        let parts = crate::chart::expand(&chart, None);
        let value = parts
            .iter()
            .find(|p| p.kind == "text" && p.label.as_deref() == Some("120"))
            .expect("a chart value label");
        let vr = virtual_label_rect(value).expect("a glyph rect for the value label");
        // A callout note box drawn over the value.
        let mut doc = Document::default();
        doc.elements.push(chart.clone());
        let mut note = el("rect", "callout_note", vr[0], vr[1], vr[2], vr[3]);
        note.label = Some("Best month".into());
        doc.elements.push(note);
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        let finding = report
            .findings
            .iter()
            .find(|f| {
                f.code == "callout_covers_label" && f.ids.contains(&"callout_note".to_owned())
            })
            .unwrap_or_else(|| {
                panic!(
                    "callout box over chart label missing: {:?}",
                    report.findings
                )
            });
        assert!(finding.ids.contains(&"sales".to_owned()));
        // A callout arrow drawn through the value.
        let mut doc = Document::default();
        doc.elements.push(chart);
        let mut arrow = el("arrow", "callout_arrow", 0.0, 0.0, 0.0, 0.0);
        let y = vr[1] + vr[3] / 2.0;
        arrow.points = vec![[vr[0] - 40.0, y], [vr[0] + vr[2] + 40.0, y]];
        doc.elements.push(arrow);
        let report = inspect_document_for_target(
            &doc,
            InspectTarget::Page([0.0, 0.0, 1200.0, 800.0]),
            &InspectOptions::default(),
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == "callout_covers_label"
                    && f.ids.contains(&"callout_arrow".to_owned())),
            "callout arrow over chart label missing: {:?}",
            report.findings
        );
    }

    #[test]
    fn sweep_pairs_stops_at_the_pair_cap_and_says_so() {
        // A few candidates: complete.
        let few: Vec<(usize, Rect)> = vec![
            (0, [0.0, 0.0, 100.0, 100.0]),
            (1, [50.0, 0.0, 100.0, 100.0]),
            (2, [90.0, 0.0, 100.0, 100.0]),
        ];
        let (pairs, incomplete) = sweep_pairs(&few, 0.0);
        assert_eq!(pairs.len(), 3, "{pairs:?}");
        assert!(!incomplete);
        // 2000 identical boxes offer ~2M candidate pairs: the sweep returns
        // at most the cap and marks itself incomplete, so the overlap check
        // discloses truncated instead of a clean bill over pairs it skipped.
        let dense: Vec<(usize, Rect)> = (0..2000).map(|i| (i, [0.0, 0.0, 100.0, 100.0])).collect();
        let (pairs, incomplete) = sweep_pairs(&dense, 0.0);
        assert!(
            pairs.len() <= MAX_SWEEP_PAIRS,
            "sweep returned {} pairs past the {} cap",
            pairs.len(),
            MAX_SWEEP_PAIRS
        );
        assert!(incomplete, "a capped sweep must say it is incomplete");
        // Boxes stacked in the same column never pair, however many there
        // are: the cap is on pairs produced, not on candidates scanned.
        let stacked: Vec<(usize, Rect)> = (0..2000)
            .map(|i| (i, [0.0, i as f32 * 200.0, 100.0, 100.0]))
            .collect();
        let (pairs, incomplete) = sweep_pairs(&stacked, 0.0);
        assert!(pairs.is_empty(), "{pairs:?}");
        assert!(!incomplete);
    }
    fn free_path(id: &str, points: &[[f32; 2]]) -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = id.into();
        e.x = 0.0;
        e.y = 0.0;
        e.points = points.to_vec();
        e
    }

    #[test]
    fn collinear_overlapping_connectors_are_reported_and_a_fix_separates_them() {
        let mut doc = Document::default();
        doc.elements
            .push(free_path("long", &[[100.0, 100.0], [600.0, 100.0]]));
        doc.elements
            .push(free_path("short", &[[250.0, 100.0], [450.0, 100.0]]));
        let report = inspect_document(&doc, [0.0, 0.0, 1200.0, 800.0], &InspectOptions::default());
        let finding = find_pair(&report, "connector_crossing", "long", "short")
            .expect("collinear overlap must be reported as a connector crossing");
        assert_eq!(
            finding.details["reason"], "connector_overlap",
            "{finding:?}"
        );
        assert_eq!(finding.severity, Severity::Warning);
        let at = finding.at.expect("overlap point");
        assert!(
            (at[0] - 350.0).abs() <= 0.5 && (at[1] - 100.0).abs() <= 0.5,
            "{at:?}"
        );
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Diagram);
        apply_fix(&mut d, &finding.to_json());
        let after = inspect(&mut d);
        assert!(
            find_ids(&after, "connector_crossing", &["long", "short"]).is_none(),
            "the separating fix must clear the overlap: {after}"
        );
    }

    #[test]
    fn elbow_stub_running_onto_another_connector_near_billing_is_reported() {
        // The old automatic route crossed and briefly overlapped the purple
        // Checkout->Audit line at the Billing port stub. The rounded elbow
        // never has a sharp proper X crossing; the overlap must still be found.
        let mut doc = Document::default();
        doc.elements.push(free_path(
            "checkout-audit",
            &[[336.0, 324.0], [336.0, 688.0]],
        ));
        let mut stub = free_path(
            "billing-email",
            &[
                [368.0, 612.0],
                [336.0, 612.0],
                [336.0, 608.0],
                [304.0, 608.0],
                [304.0, 240.0],
                [1256.0, 240.0],
                [1256.0, 272.0],
            ],
        );
        stub.style.route = crate::scene::Route::Elbow;
        stub.style.corner_radius = 16.0;
        stub.style.stroke_width = 4.0;
        doc.elements.push(stub);
        let report = inspect_document(&doc, [0.0, 0.0, 1600.0, 800.0], &InspectOptions::default());
        let finding = find_pair(
            &report,
            "connector_crossing",
            "checkout-audit",
            "billing-email",
        )
        .expect("overlap/touch near the Billing port must be reported");
        assert!(
            matches!(
                finding.details["reason"].as_str(),
                Some("connector_overlap" | "connector_connector")
            ),
            "touch/overlap reason: {finding:?}"
        );
        let at = finding.at.expect("touch point");
        assert!(
            (at[0] - 336.0).abs() <= 1.0 && at[1] >= 607.0 && at[1] <= 612.5,
            "finding should sit at the Billing stub: {at:?}"
        );
    }

    #[test]
    fn t_touch_at_a_connector_end_is_reported_and_a_fix_clears_it() {
        let mut doc = Document::default();
        doc.elements
            .push(free_path("trunk", &[[100.0, 200.0], [500.0, 200.0]]));
        doc.elements
            .push(free_path("branch", &[[300.0, 50.0], [300.0, 200.0]]));
        let report = inspect_document(&doc, [0.0, 0.0, 1200.0, 800.0], &InspectOptions::default());
        let finding = find_pair(&report, "connector_crossing", "trunk", "branch")
            .expect("a connector ending on another's interior must be reported");
        assert_eq!(finding.details["reason"], "connector_connector");
        let at = finding.at.expect("touch point");
        assert!(
            (at[0] - 300.0).abs() <= 0.5 && (at[1] - 200.0).abs() <= 0.5,
            "{at:?}"
        );
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Diagram);
        apply_fix(&mut d, &finding.to_json());
        let after = inspect(&mut d);
        assert!(
            find_ids(&after, "connector_crossing", &["trunk", "branch"]).is_none(),
            "the suggested detour must clear the T-touch: {after}"
        );
    }

    #[test]
    fn connectors_sharing_only_a_junction_are_not_reported_as_crossing() {
        let mut doc = Document::default();
        doc.elements
            .push(free_path("right", &[[100.0, 100.0], [500.0, 100.0]]));
        doc.elements
            .push(free_path("down", &[[100.0, 100.0], [100.0, 500.0]]));
        let report = inspect_document(&doc, [0.0, 0.0, 1200.0, 800.0], &InspectOptions::default());
        assert!(
            find_pair(&report, "connector_crossing", "right", "down").is_none(),
            "connectors meeting at a shared endpoint are a junction, not a crossing: {:?}",
            report.findings
        );
    }
}
