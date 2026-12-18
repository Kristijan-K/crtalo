//! Content-stream interpreter. It walks the painted operators of one page, following bounded form
//! XObjects and annotation appearances, and records glyphs, paths and images in paint order.
//!
//! It never runs scripts, never follows actions and never reads embedded files. Invisible text
//! (render mode 3) and clip-only text (mode 7) are not recorded as visible glyphs.

use std::collections::HashMap;
use std::rc::Rc;

use super::display::{
    Affine, Glyph, IDENTITY, ImageObj, PathObj, PathSeg, RectPt, apply, bbox_of, rect_intersect,
    then,
};
use super::document::Doc;
use super::error::{Fault, IssueLog, Res, Severity};
use super::filter::Decoded;
use super::font::Font;
use super::lexer::{Dict, Lexer, Obj, Tok, dict_get, is_whitespace, parse_obj};
use super::limits::{Deadline, Limits};
use super::pages::{PageGeom, PageNode, rect4};

#[derive(Clone)]
struct Gs {
    ctm: Affine,
    /// `ctm` followed by the page transform: user space → display space.
    dm: Affine,
    fill: [u8; 3],
    stroke: [u8; 3],
    line_width: f64,
    fill_alpha: f64,
    normal_blend: bool,
    soft_mask: bool,
    clip: Option<RectPt>,
    clip_uncertain: bool,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    tfs: f64,
    trise: f64,
    tmode: u8,
    font: Option<Rc<Font>>,
}

/// Everything the interpreter learned about one page, before text grouping.
#[derive(Default)]
pub struct Scan {
    pub glyphs: Vec<Glyph>,
    pub paths: Vec<PathObj>,
    pub images: Vec<ImageObj>,
    pub ops: u64,
    pub forms: u32,
    pub annotations: u32,
    pub inline_images: u32,
    pub suppressed_by_clip: u32,
    /// Count of glyphs shown with render mode 3 (invisible, not painted).
    pub invisible_glyphs: u32,
    pub issues: IssueLog,
    /// Set when the page must not be exposed as native content (for example a redaction).
    pub refused: Option<&'static str>,
}

pub struct Interp<'d, 'a> {
    doc: &'d Doc<'a>,
    lim: Limits,
    dl: Deadline,
    page: u32,
    page_affine: Affine,
    gs: Gs,
    gs_stack: Vec<Gs>,
    tm: Affine,
    tlm: Affine,
    text_clip: bool,
    path: Vec<[f64; 2]>,
    segs: Vec<PathSeg>,
    cur: [f64; 2],
    start: [f64; 2],
    axis_ok: bool,
    curve: bool,
    pending_clip: bool,
    fonts: HashMap<u32, Rc<Font>>,
    order: u32,
    size: [f64; 2],
    out: Scan,
}

impl<'d, 'a> Interp<'d, 'a> {
    fn new(doc: &'d Doc<'a>, page: &PageNode, dl: Deadline) -> Self {
        let geom = PageGeom::new(page);
        let page_affine = geom.affine();
        let display_size = geom.display_size();
        let gs = Gs {
            ctm: IDENTITY,
            dm: page_affine,
            fill: [0, 0, 0],
            stroke: [0, 0, 0],
            line_width: 1.0,
            fill_alpha: 1.0,
            normal_blend: true,
            soft_mask: false,
            // The visible page is the crop box transformed to display space. Nothing painted
            // outside it (for example MediaBox-only content) may become visible content.
            clip: Some([0.0, 0.0, display_size[0], display_size[1]]),
            clip_uncertain: false,
            tc: 0.0,
            tw: 0.0,
            th: 1.0,
            tl: 0.0,
            tfs: 0.0,
            trise: 0.0,
            tmode: 0,
            font: None,
        };
        Self {
            doc,
            lim: doc.lim,
            dl,
            page: page.ordinal,
            page_affine,
            gs,
            gs_stack: Vec::new(),
            tm: IDENTITY,
            tlm: IDENTITY,
            text_clip: false,
            path: Vec::new(),
            segs: Vec::new(),
            cur: [0.0, 0.0],
            start: [0.0, 0.0],
            axis_ok: true,
            curve: false,
            pending_clip: false,
            fonts: HashMap::new(),
            order: 0,
            size: display_size,
            out: Scan::default(),
        }
    }

    fn refresh_dm(&mut self) {
        self.gs.dm = then(&self.gs.ctm, &self.page_affine);
    }

    fn budget_op(&mut self) -> Res<()> {
        self.out.ops += 1;
        if self.out.ops > self.lim.max_ops {
            return Err(Fault::Budget("content operators"));
        }
        if self.out.ops % 4096 == 0 {
            self.dl.check()?;
            if self.out.paths.len() + self.out.images.len() > self.lim.max_objects_per_page {
                return Err(Fault::Budget("paths and images on page"));
            }
        }
        Ok(())
    }

    fn next_order(&mut self) -> u32 {
        self.order += 1;
        self.order
    }

    /// Runs one content byte string with the given resource dictionary.
    fn run(&mut self, data: &[u8], res: &Rc<Obj>, depth: u32) -> Res<()> {
        let mut lx = Lexer::new(data, 0);
        let mut ops: Vec<Obj> = Vec::new();
        loop {
            let start = lx.pos;
            match lx.next_tok()? {
                Tok::Eof => break,
                Tok::Scalar(o) => ops.push(o),
                Tok::ArrOpen | Tok::DictOpen => {
                    lx.pos = start;
                    match parse_obj(&mut lx, 0) {
                        Ok(o) => ops.push(o),
                        Err(Fault::Budget(w)) => return Err(Fault::Budget(w)),
                        Err(_) => {
                            // Malformed container: drop operands and resynchronize at the next token.
                            ops.clear();
                            lx.pos = start + 1;
                        }
                    }
                }
                Tok::Key(b"BI") => {
                    self.budget_op()?;
                    self.inline_image(&mut lx)?;
                    ops.clear();
                }
                Tok::Key(k) => {
                    self.budget_op()?;
                    let k = k.to_vec();
                    self.op(&k, &ops, res, depth)?;
                    ops.clear();
                }
                Tok::ArrClose | Tok::DictClose => ops.clear(),
            }
            if ops.len() > 4096 {
                ops.clear();
            }
        }
        Ok(())
    }

    fn op(&mut self, k: &[u8], a: &[Obj], res: &Rc<Obj>, depth: u32) -> Res<()> {
        let n = |i: usize| a.get(i).and_then(Obj::as_f64).unwrap_or(0.0);
        let has = |c: usize| a.len() >= c && a[..c].iter().all(|o| o.as_f64().is_some());
        match k {
            b"q" => {
                if self.gs_stack.len() < 256 {
                    self.gs_stack.push(self.gs.clone());
                }
            }
            b"Q" => {
                if let Some(g) = self.gs_stack.pop() {
                    self.gs = g;
                }
            }
            b"cm" if has(6) => {
                let m = [n(0), n(1), n(2), n(3), n(4), n(5)];
                self.gs.ctm = then(&m, &self.gs.ctm);
                self.refresh_dm();
            }
            b"w" if has(1) => self.gs.line_width = n(0).clamp(0.0, 200.0),
            b"d" => {}
            b"gs" => {
                if let Some(Obj::Name(name)) = a.first() {
                    self.ext_gstate(res, name)?;
                }
            }
            b"rg" if has(3) => self.gs.fill = rgb(n(0), n(1), n(2)),
            b"RG" if has(3) => self.gs.stroke = rgb(n(0), n(1), n(2)),
            b"g" if has(1) => self.gs.fill = gray(n(0)),
            b"G" if has(1) => self.gs.stroke = gray(n(0)),
            b"k" if has(4) => self.gs.fill = cmyk(n(0), n(1), n(2), n(3)),
            b"K" if has(4) => self.gs.stroke = cmyk(n(0), n(1), n(2), n(3)),
            b"sc" | b"scn" => {
                if let Some(c) = color_from(a) {
                    self.gs.fill = c;
                }
            }
            b"SC" | b"SCN" => {
                if let Some(c) = color_from(a) {
                    self.gs.stroke = c;
                }
            }
            b"m" if has(2) => {
                self.cur = self.dev(n(0), n(1));
                self.start = self.cur;
                self.path.push(self.cur);
                self.segs.push(PathSeg::Move(self.cur));
            }
            b"l" if has(2) => {
                let p = self.dev(n(0), n(1));
                self.seg(p);
            }
            b"c" if has(6) => {
                self.curve = true;
                let c1 = self.dev(n(0), n(1));
                let c2 = self.dev(n(2), n(3));
                let p = self.dev(n(4), n(5));
                self.path.extend_from_slice(&[c1, c2, p]);
                self.segs.push(PathSeg::Cubic(c1, c2, p));
                self.cur = p;
            }
            b"v" if has(4) => {
                self.curve = true;
                let c1 = self.cur;
                let c2 = self.dev(n(0), n(1));
                let p = self.dev(n(2), n(3));
                self.path.extend_from_slice(&[c2, p]);
                self.segs.push(PathSeg::Cubic(c1, c2, p));
                self.cur = p;
            }
            b"y" if has(4) => {
                self.curve = true;
                let c1 = self.dev(n(0), n(1));
                let p = self.dev(n(2), n(3));
                self.path.extend_from_slice(&[c1, p]);
                self.segs.push(PathSeg::Cubic(c1, p, p));
                self.cur = p;
            }
            b"h" => {
                self.seg_close();
            }
            b"re" if has(4) => {
                let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                let p0 = self.dev(x, y);
                self.cur = p0;
                self.start = p0;
                self.path.push(p0);
                self.segs.push(PathSeg::Move(p0));
                for (px, py) in [(x + w, y), (x + w, y + h), (x, y + h)] {
                    let p = self.dev(px, py);
                    self.seg(p);
                }
                self.seg_close();
            }
            b"W" | b"W*" => self.pending_clip = true,
            b"n" => self.paint(false, false),
            b"f" | b"F" | b"f*" => self.paint(true, false),
            b"S" => self.paint(false, true),
            b"s" => {
                self.seg_close();
                self.paint(false, true);
            }
            b"B" | b"B*" => self.paint(true, true),
            b"b" | b"b*" => {
                self.seg_close();
                self.paint(true, true);
            }
            b"sh" => self.shading(),
            b"BT" => {
                self.tm = IDENTITY;
                self.tlm = IDENTITY;
            }
            b"ET" => {
                if self.text_clip {
                    self.gs.clip_uncertain = true;
                    self.text_clip = false;
                }
            }
            b"Tc" if has(1) => self.gs.tc = n(0),
            b"Tw" if has(1) => self.gs.tw = n(0),
            b"Tz" if has(1) => self.gs.th = n(0) / 100.0,
            b"TL" if has(1) => self.gs.tl = n(0),
            b"Ts" if has(1) => self.gs.trise = n(0),
            b"Tr" if has(1) => {
                self.gs.tmode = n(0).clamp(0.0, 7.0) as u8;
                if self.gs.tmode >= 4 {
                    self.text_clip = true;
                }
            }
            b"Tf" if a.len() >= 2 => {
                // Operands: font resource name, then size (the name is not numeric).
                if let Some(Obj::Name(name)) = a.first() {
                    self.gs.font = Some(self.font_for(res, name));
                }
                self.gs.tfs = n(1);
            }
            b"Td" if has(2) => self.move_text(n(0), n(1)),
            b"TD" if has(2) => {
                self.gs.tl = -n(1);
                self.move_text(n(0), n(1));
            }
            b"Tm" if has(6) => {
                self.tlm = [n(0), n(1), n(2), n(3), n(4), n(5)];
                self.tm = self.tlm;
            }
            b"T*" => self.move_text(0.0, -self.gs.tl),
            b"Tj" => {
                if let Some(Obj::Str(s)) = a.first() {
                    self.show(s)?;
                }
            }
            b"TJ" => {
                if let Some(items) = a.first().and_then(Obj::as_array) {
                    for item in items {
                        match item {
                            Obj::Str(s) => self.show(s)?,
                            other => {
                                if let Some(adj) = other.as_f64() {
                                    let tx = -adj / 1000.0 * self.gs.tfs * self.gs.th;
                                    self.tm = then(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], &self.tm);
                                }
                            }
                        }
                    }
                }
            }
            b"'" => {
                self.move_text(0.0, -self.gs.tl);
                if let Some(Obj::Str(s)) = a.first() {
                    self.show(s)?;
                }
            }
            b"\"" if has(2) => {
                self.gs.tw = n(0);
                self.gs.tc = n(1);
                self.move_text(0.0, -self.gs.tl);
                if let Some(Obj::Str(s)) = a.get(2) {
                    self.show(s)?;
                }
            }
            b"Do" => {
                if let Some(Obj::Name(name)) = a.first() {
                    self.do_xobject(name, res, depth)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn dev(&self, x: f64, y: f64) -> [f64; 2] {
        apply(&self.gs.dm, x, y)
    }

    fn seg(&mut self, p: [f64; 2]) {
        let prev = self.cur;
        let axis = (prev[0] - p[0]).abs() < 1e-6 || (prev[1] - p[1]).abs() < 1e-6;
        self.axis_ok &= axis;
        self.path.push(p);
        self.segs.push(PathSeg::Line(p));
        self.cur = p;
    }

    fn seg_close(&mut self) {
        let s = self.start;
        if !self.path.is_empty() {
            let prev = self.cur;
            let axis = (prev[0] - s[0]).abs() < 1e-6 || (prev[1] - s[1]).abs() < 1e-6;
            self.axis_ok &= axis;
            self.path.push(s);
            self.segs.push(PathSeg::Close);
            self.cur = s;
        }
    }

    fn paint(&mut self, fill: bool, stroke: bool) {
        let pts = std::mem::take(&mut self.path);
        let segs = std::mem::take(&mut self.segs);
        if pts.len() >= 2 && (fill || stroke) {
            if let Some(bbox) = bbox_of(&pts) {
                let rect = is_axis_rect(&pts) && !self.curve;
                let opaque = fill && self.gs.fill_alpha >= 0.999 && self.gs.normal_blend && !self.gs.soft_mask;
                let order = self.next_order();
                let uncertain = self.gs.clip_uncertain || !self.gs.normal_blend || self.gs.soft_mask;
                let scale = ((self.gs.dm[0] * self.gs.dm[0] + self.gs.dm[1] * self.gs.dm[1]).sqrt()
                    * (self.gs.dm[2] * self.gs.dm[2] + self.gs.dm[3] * self.gs.dm[3]).sqrt()).sqrt();
                let corner_radius = if !rect && self.curve {
                    detect_rounded_rect(&segs, &bbox)
                } else {
                    0.0
                };
                let ellipse = !rect && corner_radius <= 0.0 && self.curve && detect_ellipse(&segs, &bbox);
                let line_pts = if !rect && !self.curve && !fill && stroke {
                    detect_two_point_line(&segs)
                } else {
                    None
                };
                let closed = fill || segs.iter().any(|s| matches!(s, PathSeg::Close));
                let keep_segs = if !rect && corner_radius <= 0.0 && !ellipse && line_pts.is_none() && segs.len() <= 256 {
                    segs
                } else {
                    Vec::new()
                };
                self.out.paths.push(PathObj {
                    bbox,
                    rect,
                    straight_axis: self.axis_ok && !self.curve,
                    fill,
                    stroke,
                    fill_alpha: self.gs.fill_alpha,
                    opaque: opaque && rect && !uncertain,
                    order,
                    fill_rgb: self.gs.fill,
                    stroke_rgb: self.gs.stroke,
                    line_width: self.gs.line_width * scale,
                    corner_radius,
                    ellipse,
                    line_pts,
                    segs: keep_segs,
                    closed,
                    uncertain,
                });
            }
        }
        if self.pending_clip && pts.len() >= 2 {
            if let Some(bbox) = bbox_of(&pts) {
                if is_axis_rect(&pts) && !self.curve {
                    self.gs.clip = Some(match self.gs.clip {
                        Some(c) => rect_intersect(&c, &bbox),
                        None => bbox,
                    });
                } else {
                    self.gs.clip_uncertain = true;
                }
            }
        }
        self.pending_clip = false;
        self.axis_ok = true;
        self.curve = false;
        self.cur = [0.0, 0.0];
        self.start = [0.0, 0.0];
    }

    fn shading(&mut self) {
        // A shading paints an unknown region. It is recorded as an uncertain occluder so text
        // under it is kept as a region rather than exposed as native text.
        self.out.issues.add("shading_unsupported", Severity::Info, Some(self.page), 1, "shading painted; treated as uncertain");
        let bbox = self.gs.clip.unwrap_or([0.0, 0.0, self.size[0], self.size[1]]);
        let order = self.next_order();
        self.out.paths.push(PathObj {
            bbox,
            rect: true,
            straight_axis: false,
            fill: true,
            stroke: false,
            fill_alpha: 1.0,
            opaque: false,
            order,
            fill_rgb: self.gs.fill,
            stroke_rgb: self.gs.stroke,
            line_width: 0.0,
            corner_radius: 0.0,
            ellipse: false,
            line_pts: None,
            segs: Vec::new(),
            closed: true,
            uncertain: true,
        });
    }

    fn move_text(&mut self, tx: f64, ty: f64) {
        self.tlm = then(&[1.0, 0.0, 0.0, 1.0, tx, ty], &self.tlm);
        self.tm = self.tlm;
    }

    fn ext_gstate(&mut self, res: &Rc<Obj>, name: &[u8]) -> Res<()> {
        let Some(gs) = self.res_entry(res, b"ExtGState", name)? else {
            return Ok(());
        };
        let Some(d) = gs.as_dict() else { return Ok(()) };
        if let Some(v) = dict_get(d, "ca").and_then(Obj::as_f64) {
            self.gs.fill_alpha = v.clamp(0.0, 1.0);
        }
        if let Some(bm) = dict_get(d, "BM") {
            let name = match bm {
                Obj::Name(n) => Some(n.as_slice()),
                Obj::Array(a) => a.first().and_then(Obj::as_name),
                _ => None,
            };
            self.gs.normal_blend = matches!(name, None | Some(b"Normal") | Some(b"Compatible"));
        }
        if let Some(sm) = dict_get(d, "SMask") {
            self.gs.soft_mask = !matches!(sm, Obj::Name(n) if n == b"None");
        }
        Ok(())
    }

    /// Resource lookup by category and name, with the raw value (Ref or inline) returned.
    fn res_raw(&self, res: &Rc<Obj>, cat: &[u8], name: &[u8]) -> Res<Option<Obj>> {
        let Some(rd) = res.as_dict() else { return Ok(None) };
        let Some(cat_obj) = dict_get_bytes(rd, cat) else { return Ok(None) };
        let cat_obj = self.doc.resolve(cat_obj)?;
        let Some(cd) = cat_obj.as_dict() else { return Ok(None) };
        Ok(dict_get_bytes(cd, name).cloned())
    }

    fn res_entry(&self, res: &Rc<Obj>, cat: &[u8], name: &[u8]) -> Res<Option<Rc<Obj>>> {
        match self.res_raw(res, cat, name)? {
            Some(raw) => Ok(Some(self.doc.resolve(&raw)?)),
            None => Ok(None),
        }
    }

    fn font_for(&mut self, res: &Rc<Obj>, name: &[u8]) -> Rc<Font> {
        let raw = self.res_raw(res, b"Font", name).ok().flatten();
        let key = match raw {
            Some(Obj::Ref(n, _)) => Some(n),
            _ => None,
        };
        if let Some(n) = key {
            if let Some(f) = self.fonts.get(&n) {
                return f.clone();
            }
        }
        let loaded = match raw.as_ref().map(|r| self.doc.resolve(r)) {
            Some(Ok(obj)) => match obj.as_dict() {
                Some(d) => Rc::new(Font::load(self.doc, d)),
                None => Rc::new(Font::missing()),
            },
            _ => {
                self.out.issues.add("font_missing", Severity::Warn, Some(self.page), 1, "font resource not found");
                Rc::new(Font::missing())
            }
        };
        for note in &loaded.notes {
            let sev = if *note == "width_missing" || *note == "encoding_unmapped" { Severity::Info } else { Severity::Warn };
            self.out.issues.add(note, sev, Some(self.page), 1, "font feature not fully supported");
        }
        if let Some(n) = key {
            self.fonts.insert(n, loaded.clone());
        }
        loaded
    }

    fn show(&mut self, bytes: &[u8]) -> Res<()> {
        let font = self.gs.font.clone().unwrap_or_else(|| Rc::new(Font::missing()));
        let tfs = self.gs.tfs;
        let th = self.gs.th;
        let (tc, tw, rise, mode) = (self.gs.tc, self.gs.tw, self.gs.trise, self.gs.tmode);
        let mut i = 0usize;
        while i < bytes.len() {
            let (code, n) = font.next_code(bytes, i);
            i += n;
            let space_code = n == 1 && code == 32;
            let w0 = font.width(code) / 1000.0;
            let adv_ts = w0 * tfs + tc + if space_code { tw } else { 0.0 };
            let adv_h = adv_ts * th;
            let trm = [tfs * th, 0.0, 0.0, tfs, 0.0, rise];
            let m = then(&then(&trm, &self.tm), &self.gs.dm);
            let origin = apply(&m, 0.0, 0.0);
            let dir_end = apply(&m, 1.0, 0.0);
            let dv = [dir_end[0] - origin[0], dir_end[1] - origin[1]];
            let dlen = (dv[0] * dv[0] + dv[1] * dv[1]).sqrt();
            let dir = if dlen > 1e-12 { [dv[0] / dlen, dv[1] / dlen] } else { [1.0, 0.0] };
            let size_end = apply(&m, 0.0, 1.0);
            let size = ((size_end[0] - origin[0]).powi(2) + (size_end[1] - origin[1]).powi(2)).sqrt();
            let base = then(&self.tm, &self.gs.dm);
            let a0 = apply(&base, 0.0, 0.0);
            let a1 = apply(&base, if font.vertical { 0.0 } else { adv_h }, if font.vertical { -(tfs + tc) } else { 0.0 });
            let advance = ((a1[0] - a0[0]) * dir[0] + (a1[1] - a0[1]) * dir[1]).abs();
            let visible = mode != 3 && mode != 7;
            if mode == 3 {
                self.out.invisible_glyphs += 1;
            }
            if visible {
                let mut glyph = Glyph {
                    text: None,
                    origin,
                    dir,
                    advance,
                    size,
                    ascent: font.ascent / 1000.0 * size,
                    descent: font.descent / 1000.0 * size,
                    bold: font.bold,
                    italic: font.italic,
                    family: font.family,
                    fill: self.gs.fill,
                    order: 0,
                    vertical: font.vertical,
                    space_code,
                    clip: 0,
                    unreadable: font.unsupported.is_some(),
                };
                if !glyph.unreadable {
                    glyph.text = font.text_for(code).map(str::to_string);
                }
                let bbox = glyph.bbox();
                let mut keep = true;
                if let Some(c) = self.gs.clip {
                    let inter = rect_intersect(&c, &bbox);
                    let ia = super::display::rect_area(&inter);
                    let ga = super::display::rect_area(&bbox);
                    if ia <= 1e-9 && ga > 0.0 {
                        keep = false;
                        self.out.suppressed_by_clip += 1;
                    } else if ia < ga * 0.999 {
                        glyph.clip = 1;
                    }
                }
                if keep && self.gs.clip_uncertain && glyph.clip == 0 {
                    glyph.clip = 2;
                }
                if keep {
                    if self.out.glyphs.len() >= self.lim.max_glyphs {
                        return Err(Fault::Budget("glyph count"));
                    }
                    glyph.order = self.next_order();
                    self.out.glyphs.push(glyph);
                }
            }
            // Advance the text matrix. Vertical fonts move down the page instead.
            let step = if font.vertical { [1.0, 0.0, 0.0, 1.0, 0.0, -(tfs + tc)] } else { [1.0, 0.0, 0.0, 1.0, adv_h, 0.0] };
            self.tm = then(&step, &self.tm);
        }
        Ok(())
    }

    fn do_xobject(&mut self, name: &[u8], res: &Rc<Obj>, depth: u32) -> Res<()> {
        let Some(obj) = self.res_entry(res, b"XObject", name)? else {
            self.out.issues.add("xobject_missing", Severity::Warn, Some(self.page), 1, "XObject not found");
            return Ok(());
        };
        let Some(s) = obj.as_stream() else { return Ok(()) };
        match dict_get(&s.dict, "Subtype").and_then(Obj::as_name) {
            Some(b"Image") => self.place_image(&obj, false),
            Some(b"Form") => self.form(&obj, res, depth, None)?,
            _ => self.out.issues.add("xobject_unknown", Severity::Info, Some(self.page), 1, "XObject subtype not rendered"),
        }
        Ok(())
    }

    fn form(&mut self, obj: &Rc<Obj>, parent: &Rc<Obj>, depth: u32, extra: Option<Affine>) -> Res<()> {
        if depth >= self.lim.max_form_depth {
            self.out.issues.add("form_depth", Severity::Warn, Some(self.page), 1, "form nesting too deep; not rendered");
            return Ok(());
        }
        let Some(s) = obj.as_stream() else { return Ok(()) };
        let matrix = dict_get(&s.dict, "Matrix").and_then(|m| m.as_nums(6)).map(|v| [v[0], v[1], v[2], v[3], v[4], v[5]]).unwrap_or(IDENTITY);
        let bbox = dict_get(&s.dict, "BBox").and_then(rect4);
        let form_res = match dict_get(&s.dict, "Resources") {
            Some(r) => match self.doc.resolve(r)? {
                o if o.as_dict().is_some() => o,
                _ => parent.clone(),
            },
            None => parent.clone(),
        };
        let data = match self.doc.stream_bytes(s)? {
            Decoded::Bytes(b) => b,
            Decoded::Image { .. } => return Ok(()),
        };
        self.out.forms += 1;
        let map = extra.unwrap_or(IDENTITY);
        let fm = then(&matrix, &map);
        self.gs_stack.push(self.gs.clone());
        let saved_tm = (self.tm, self.tlm);
        self.gs.ctm = then(&fm, &self.gs.ctm);
        self.refresh_dm();
        if let Some(b) = bbox {
            let corners = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
                .map(|c| apply(&self.gs.dm, c[0], c[1]));
            let r = bbox_of(&corners).unwrap_or(b);
            if !is_axis_aligned(&corners, &r) {
                self.gs.clip_uncertain = true;
            }
            self.gs.clip = Some(match self.gs.clip {
                Some(c) => rect_intersect(&c, &r),
                None => r,
            });
        }
        let depth_next = depth + 1;
        let res_ret = self.run(&data, &form_res, depth_next);
        self.gs = self.gs_stack.pop().unwrap_or(self.gs.clone());
        (self.tm, self.tlm) = saved_tm;
        res_ret
    }

    fn place_image(&mut self, obj: &Rc<Obj>, inline: bool) {
        let Some(s) = obj.as_stream() else { return };
        let d = &s.dict;
        let int = |k: &str| dict_get(d, k).and_then(Obj::as_i64);
        let stencil = matches!(dict_get(d, "ImageMask"), Some(Obj::Bool(true)));
        let width = int("Width").unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
        let height = int("Height").unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
        let bpc = if stencil { 1 } else { int("BitsPerComponent").unwrap_or(8).clamp(0, 16) as u32 };
        let components = if stencil { 1 } else { self.components(d) };
        let has_mask = dict_get(d, "SMask").is_some_and(|m| !matches!(m, Obj::Null))
            || dict_get(d, "Mask").is_some_and(|m| !matches!(m, Obj::Null));
        self.push_image(width, height, bpc, components, stencil, has_mask, Some(obj.clone()), inline);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_image(&mut self, width: u32, height: u32, bpc: u32, components: u32, stencil: bool, has_mask: bool, stream: Option<Rc<Obj>>, inline: bool) {
        let dm = self.gs.dm;
        let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|c| apply(&dm, c[0], c[1]));
        let Some(bbox) = bbox_of(&corners) else { return };
        let axis = is_axis_aligned(&corners, &bbox);
        let opaque = axis && !stencil && !has_mask && self.gs.fill_alpha >= 0.999 && self.gs.normal_blend && !self.gs.soft_mask && !inline;
        let uncertain = !axis || self.gs.clip_uncertain || inline || stencil;
        let order = self.next_order();
        self.out.images.push(ImageObj {
            bbox,
            dm,
            width,
            height,
            bpc,
            components,
            stencil,
            has_mask,
            fill_rgb: self.gs.fill,
            stream,
            order,
            opaque: opaque && !uncertain,
            uncertain,
            inline,
        });
    }

    fn components(&self, d: &Dict) -> u32 {
        let cs = match dict_get(d, "ColorSpace") {
            Some(c) => c.clone(),
            None => return 0,
        };
        let cs = match &cs {
            Obj::Ref(n, _) => match self.doc.get(*n) {
                Ok(o) => (*o).clone(),
                Err(_) => return 0,
            },
            other => other.clone(),
        };
        match &cs {
            Obj::Name(n) => match n.as_slice() {
                b"DeviceGray" | b"G" | b"CalGray" => 1,
                b"DeviceRGB" | b"RGB" | b"CalRGB" => 3,
                _ => 0,
            },
            Obj::Array(a) => match a.first().and_then(Obj::as_name) {
                Some(b"ICCBased") => {
                    let Some(Obj::Ref(n, _)) = a.get(1) else { return 0 };
                    match self.doc.get(*n) {
                        Ok(o) => o.as_dict().and_then(|x| dict_get(x, "N")).and_then(Obj::as_i64).map_or(0, |v| v as u32),
                        Err(_) => 0,
                    }
                }
                Some(b"CalRGB") => 3,
                Some(b"CalGray") => 1,
                _ => 0,
            },
            _ => 0,
        }
    }

    fn inline_image(&mut self, lx: &mut Lexer<'_>) -> Res<()> {
        let mut dict: Dict = Vec::new();
        loop {
            let save = lx.pos;
            match lx.next_tok()? {
                Tok::Key(b"ID") => break,
                Tok::Eof => return Ok(()),
                Tok::Scalar(Obj::Name(k)) => {
                    let v = parse_obj(lx, 1)?;
                    dict.push((k, v));
                }
                _ => {
                    let _ = save;
                }
            }
        }
        let buf = lx.buf;
        let mut p = lx.pos;
        if p < buf.len() && is_whitespace(buf[p]) {
            p += 1;
        }
        let mut end = buf.len();
        let mut q = p;
        while q + 1 < buf.len() {
            if &buf[q..q + 2] == b"EI" && (q == p || is_whitespace(buf[q - 1])) && (q + 2 == buf.len() || is_whitespace(buf[q + 2])) {
                end = q + 2;
                break;
            }
            q += 1;
        }
        lx.pos = end;
        self.out.inline_images += 1;
        let int = |k: &[u8]| dict.iter().find(|(n, _)| n.as_slice() == k).and_then(|(_, v)| v.as_i64());
        let width = int(b"W").unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
        let height = int(b"H").unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
        let stencil = dict.iter().any(|(n, v)| n.as_slice() == b"IM" && matches!(v, Obj::Bool(true)));
        self.push_image(width, height, 8, 0, stencil, false, None, true);
        Ok(())
    }

    /// Annotations: visible appearance streams only. Redaction annotations refuse the page.
    fn annotations(&mut self, page: &Obj, res: &Rc<Obj>) -> Res<()> {
        let Some(pd) = page.as_dict() else { return Ok(()) };
        let Some(annots) = self.doc.entry(pd, "Annots")? else { return Ok(()) };
        let Some(list) = annots.as_array() else { return Ok(()) };
        for item in list.iter().take(10_000) {
            let annot = self.doc.resolve(item)?;
            let Some(ad) = annot.as_dict() else { continue };
            let subtype = dict_get(ad, "Subtype").and_then(Obj::as_name).unwrap_or(b"");
            if subtype == b"Redact" {
                self.out.refused = Some("redaction annotation");
                self.out.issues.add("redaction_refused", Severity::Block, Some(self.page), 1, "page has a redaction annotation; not exposed natively");
                continue;
            }
            let flags = dict_get(ad, "F").and_then(Obj::as_i64).unwrap_or(0);
            if flags & (2 | 32) != 0 || matches!(subtype, b"Popup" | b"Link") {
                continue;
            }
            let Some(rect) = dict_get(ad, "Rect").and_then(rect4) else { continue };
            let Some(ap) = self.doc.entry(ad, "AP")? else { continue };
            let Some(apd) = ap.as_dict() else { continue };
            let Some(normal) = self.doc.entry(apd, "N")? else { continue };
            let form = match normal.as_dict() {
                Some(_) if normal.as_stream().is_some() => normal.clone(),
                Some(states) => {
                    let state = dict_get(ad, "AS").and_then(Obj::as_name).map(|s| s.to_vec());
                    let Some(state) = state else { continue };
                    let Some(v) = dict_get_bytes(states, &state) else { continue };
                    self.doc.resolve(v)?
                }
                None => continue,
            };
            let Some(fs) = form.as_stream() else { continue };
            let bbox = dict_get(&fs.dict, "BBox").and_then(rect4);
            let matrix = dict_get(&fs.dict, "Matrix").and_then(|m| m.as_nums(6)).map(|v| [v[0], v[1], v[2], v[3], v[4], v[5]]).unwrap_or(IDENTITY);
            let Some(bb) = bbox else { continue };
            let tb = bbox_of(&[[bb[0], bb[1]], [bb[2], bb[3]]].map(|c| apply(&matrix, c[0], c[1]))).unwrap_or(bb);
            let sx = (rect[2] - rect[0]) / (tb[2] - tb[0]).max(1e-9);
            let sy = (rect[3] - rect[1]) / (tb[3] - tb[1]).max(1e-9);
            let map = [sx, 0.0, 0.0, sy, rect[0] - tb[0] * sx, rect[1] - tb[1] * sy];
            self.gs = self.default_gs();
            self.tm = IDENTITY;
            self.tlm = IDENTITY;
            self.form(&form, res, 0, Some(map))?;
            self.out.annotations += 1;
        }
        Ok(())
    }

    fn default_gs(&self) -> Gs {
        Gs {
            ctm: IDENTITY,
            dm: self.page_affine,
            fill: [0, 0, 0],
            stroke: [0, 0, 0],
            line_width: 1.0,
            fill_alpha: 1.0,
            normal_blend: true,
            soft_mask: false,
            clip: Some([0.0, 0.0, self.size[0], self.size[1]]),
            clip_uncertain: false,
            tc: 0.0,
            tw: 0.0,
            th: 1.0,
            tl: 0.0,
            tfs: 0.0,
            trise: 0.0,
            tmode: 0,
            font: None,
        }
    }
}

/// Runs one page: concatenated content streams, then annotation appearances.
pub fn scan_page(doc: &Doc<'_>, page: &PageNode, dl: Deadline) -> Res<Scan> {
    let mut it = Interp::new(doc, page, dl);
    let res: Rc<Obj> = match &page.resources {
        Some(r) => r.clone(),
        None => Rc::new(Obj::Dict(Vec::new())),
    };
    let pd = page.dict.as_dict().ok_or(Fault::Malformed("page is not a dictionary"))?;
    let mut content = Vec::new();
    if let Some(c) = doc.entry(pd, "Contents")? {
        let parts: Vec<Rc<Obj>> = match c.as_array() {
            Some(items) => items.iter().map(|i| doc.resolve(i)).collect::<Res<_>>()?,
            None => vec![c.clone()],
        };
        for part in parts {
            if let Some(s) = part.as_stream() {
                if let Decoded::Bytes(b) = doc.stream_bytes(s)? {
                    if content.len() + b.len() > doc.lim.max_decoded_bytes {
                        return Err(Fault::Budget("page content size"));
                    }
                    content.extend_from_slice(&b);
                    content.push(b'\n');
                }
            }
        }
    }
    it.run(&content, &res, 0)?;
    it.gs = it.default_gs();
    it.tm = IDENTITY;
    it.tlm = IDENTITY;
    it.annotations(&page.dict, &res)?;
    let mut out = it.out;
    out.issues.add("annotations_rendered", Severity::Info, Some(page.ordinal), out.annotations, "appearance streams rendered");
    Ok(out)
}

/// Direct lookup by byte-string key.
pub fn dict_get_bytes<'a>(d: &'a Dict, key: &[u8]) -> Option<&'a Obj> {
    d.iter().find(|(k, _)| k.as_slice() == key).map(|(_, v)| v)
}

fn rgb(r: f64, g: f64, b: f64) -> [u8; 3] {
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [c(r), c(g), c(b)]
}

fn gray(v: f64) -> [u8; 3] {
    rgb(v, v, v)
}

fn cmyk(c: f64, m: f64, y: f64, k: f64) -> [u8; 3] {
    rgb((1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k))
}

fn color_from(a: &[Obj]) -> Option<[u8; 3]> {
    let v: Option<Vec<f64>> = a.iter().map(Obj::as_f64).collect();
    let v = v?;
    match v.len() {
        1 => Some(gray(v[0])),
        3 => Some(rgb(v[0], v[1], v[2])),
        4 => Some(cmyk(v[0], v[1], v[2], v[3])),
        _ => None,
    }
}

/// True when the four points are the corners of their bounding box (an axis-aligned rectangle).
fn is_axis_aligned(corners: &[[f64; 2]; 4], r: &RectPt) -> bool {
    let eps = 1e-6 * (1.0 + (r[2] - r[0]).abs() + (r[3] - r[1]).abs());
    corners.iter().all(|c| {
        ((c[0] - r[0]).abs() < eps || (c[0] - r[2]).abs() < eps) && ((c[1] - r[1]).abs() < eps || (c[1] - r[3]).abs() < eps)
    })
}

/// True when the points form exactly one axis-aligned rectangle (four corners, edges axis-aligned).
pub fn is_axis_rect(pts: &[[f64; 2]]) -> bool {
    let mut q: Vec<[f64; 2]> = Vec::with_capacity(pts.len());
    for &p in pts {
        if q.last().is_none_or(|l| (l[0] - p[0]).abs() > 1e-9 || (l[1] - p[1]).abs() > 1e-9) {
            q.push(p);
        }
    }
    if q.len() > 1 {
        let (f, l) = (q[0], q[q.len() - 1]);
        if (f[0] - l[0]).abs() < 1e-9 && (f[1] - l[1]).abs() < 1e-9 {
            q.pop();
        }
    }
    if q.len() != 4 {
        return false;
    }
    let Some(r) = bbox_of(&q) else { return false };
    let edges_ok = (0..4).all(|i| {
        let a = q[i];
        let b = q[(i + 1) % 4];
        (a[0] - b[0]).abs() < 1e-6 || (a[1] - b[1]).abs() < 1e-6
    });
    edges_ok && is_axis_aligned(&[q[0], q[1], q[2], q[3]], &r)
}

#[derive(Clone, Copy)]
enum NormSeg {
    Line([f64; 2], [f64; 2]),
    Cubic([f64; 2], [f64; 2], [f64; 2], [f64; 2]),
}

fn pt_dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Normalizes a single closed subpath into non-degenerate `Line` and `Cubic` segments.
fn normalize_closed_subpath(segs: &[PathSeg]) -> Option<Vec<NormSeg>> {
    let mut it = segs.iter();
    let PathSeg::Move(m0) = *it.next()? else { return None };
    let mut cur = m0;
    let mut out = Vec::with_capacity(segs.len());
    for &s in it {
        match s {
            PathSeg::Move(_) => return None,
            PathSeg::Line(p) => {
                if pt_dist(cur, p) > 1e-3 {
                    out.push(NormSeg::Line(cur, p));
                    cur = p;
                }
            }
            PathSeg::Cubic(c1, c2, p) => {
                out.push(NormSeg::Cubic(cur, c1, c2, p));
                cur = p;
            }
            PathSeg::Close => {
                if pt_dist(cur, m0) > 1e-3 {
                    out.push(NormSeg::Line(cur, m0));
                    cur = m0;
                }
            }
        }
    }
    if pt_dist(cur, m0) > 0.5 || out.is_empty() {
        return None;
    }
    Some(out)
}

fn in_bbox(p: [f64; 2], b: &RectPt, tol: f64) -> bool {
    p[0] >= b[0] - tol && p[0] <= b[2] + tol && p[1] >= b[1] - tol && p[1] <= b[3] + tol
}

/// Detects an axis-aligned rounded rectangle (4 straight edges + 4 cubic Bezier corners).
/// Returns the corner radius in display points, or `0.0` if not a rounded rectangle.
fn detect_rounded_rect(segs: &[PathSeg], bbox: &RectPt) -> f64 {
    let Some(mut items) = normalize_closed_subpath(segs) else { return 0.0 };
    if items.len() != 8 {
        return 0.0;
    }
    if matches!(items[0], NormSeg::Cubic(..)) {
        items.rotate_left(1);
    }
    let mut radii = Vec::with_capacity(4);
    let mut prev_horiz: Option<bool> = None;
    for pair in items.chunks_exact(2) {
        let (NormSeg::Line(a, b), NormSeg::Cubic(p0, c1, c2, p3)) = (pair[0], pair[1]) else {
            return 0.0;
        };
        let dx = (a[0] - b[0]).abs();
        let dy = (a[1] - b[1]).abs();
        if dx > 0.25 && dy > 0.25 {
            return 0.0;
        }
        let horiz = dy <= 0.25;
        if prev_horiz.is_some_and(|ph| ph == horiz) {
            return 0.0;
        }
        prev_horiz = Some(horiz);
        let rx = (p3[0] - p0[0]).abs();
        let ry = (p3[1] - p0[1]).abs();
        if rx <= 0.5 || ry <= 0.5 || (rx - ry).abs() > 1.5 {
            return 0.0;
        }
        if !in_bbox(c1, bbox, 0.5) || !in_bbox(c2, bbox, 0.5) {
            return 0.0;
        }
        radii.push(0.5 * (rx + ry));
    }
    let min_r = radii.iter().copied().fold(f64::INFINITY, f64::min);
    let max_r = radii.iter().copied().fold(0.0_f64, f64::max);
    if max_r - min_r > 2.0 {
        return 0.0;
    }
    let avg_r = radii.iter().sum::<f64>() / 4.0;
    let max_allowed = ((bbox[2] - bbox[0]).min(bbox[3] - bbox[1]) * 0.5).max(0.0);
    avg_r.min(max_allowed)
}

/// Detects an axis-aligned circle or ellipse formed by 4 cubic Bezier arcs.
fn detect_ellipse(segs: &[PathSeg], bbox: &RectPt) -> bool {
    let Some(items) = normalize_closed_subpath(segs) else { return false };
    if items.len() != 4 {
        return false;
    }
    let cx = 0.5 * (bbox[0] + bbox[2]);
    let cy = 0.5 * (bbox[1] + bbox[3]);
    let rx = 0.5 * (bbox[2] - bbox[0]);
    let ry = 0.5 * (bbox[3] - bbox[1]);
    if rx <= 0.5 || ry <= 0.5 {
        return false;
    }
    let cardinals = [[cx + rx, cy], [cx, cy + ry], [cx - rx, cy], [cx, cy - ry]];
    let mut visited = [false; 4];
    for item in items {
        let NormSeg::Cubic(p0, c1, c2, _p3) = item else { return false };
        if !in_bbox(c1, bbox, 0.5) || !in_bbox(c2, bbox, 0.5) {
            return false;
        }
        let Some(idx) = cardinals.iter().position(|&c| pt_dist(p0, c) <= 1.0) else {
            return false;
        };
        visited[idx] = true;
    }
    visited.iter().all(|&v| v)
}

/// Detects a simple 2-point line segment (`Move` followed by `Line`).
fn detect_two_point_line(segs: &[PathSeg]) -> Option<[[f64; 2]; 2]> {
    if segs.len() != 2 {
        return None;
    }
    if let (PathSeg::Move(p0), PathSeg::Line(p1)) = (segs[0], segs[1]) {
        if pt_dist(p0, p1) > 1e-3 {
            return Some([p0, p1]);
        }
    }
    None
}

