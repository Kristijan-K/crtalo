//! A single-stroke handwriting font, drawn for OpenDraw.
//!
//! Glyphs are written as the pen strokes that make them, in hundredths of the size with the
//! baseline at zero, y up, x-height 46 and capitals 70. They are spaced by the white between
//! their shapes rather than by fixed widths, so every pair is kerned.
use super::{
    fit::P,
    hand::Rng,
    path::{self, Cubic},
};
use kurbo::Shape as _;
use std::{collections::HashMap, fmt::Write, sync::OnceLock};

/// Longest text lettered, in characters.
const MAX_TEXT: usize = 20_000;
/// Baseline below the top of a line, and distance between lines, as shares of the size.
const ASCENT: f64 = 0.86;
const LINE: f64 = 1.28;
const SPACE: f64 = 31.0;
/// Punctuation narrower than this (in hundredths of the size) is a mark: a stop, a comma, a colon.
const MARK_WIDTH: f64 = 8.0;
/// The white a letter keeps after a mark, in hundredths of the size.
const MARK_GAP: f64 = 3.0;
/// A nib that suits the letters, as a share of the size.
const PEN: f64 = 0.075;

/// Text as strokes, with its top left corner at the origin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lettering {
    /// In writing order.
    pub strokes: Vec<LetterStroke>,
    pub width: f32,
    pub height: f32,
    /// Distance from the top to the first baseline, and between baselines.
    pub ascent: f32,
    pub line_height: f32,
    /// Suggested brush size.
    pub pen: f32,
    /// Width of each line.
    pub lines: Vec<f32>,
    /// Characters drawn as a box because the font does not have them.
    pub missing: Vec<char>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LetterStroke {
    /// Where the pen goes, as points and as SVG path data. The path is exact: prefer it.
    pub points: Vec<[f32; 2]>,
    pub d: String,
    /// Index of the character this belongs to, and its line.
    pub glyph: usize,
    pub line: usize,
}

impl Lettering {
    /// Bounds of the visible pen strokes, including the nib, as [x, y, width, height].
    /// Unlike `width` and `height` (the layout box), whitespace has no ink bounds.
    pub fn ink_bounds(&self) -> Option<[f32; 4]> {
        let (lo, hi) = extent(self)?;
        let r = f64::from(self.pen) / 2.0;
        Some([
            (lo[0] - r) as f32,
            (lo[1] - r) as f32,
            (hi[0] - lo[0] + 2.0 * r) as f32,
            (hi[1] - lo[1] + 2.0 * r) as f32,
        ])
    }
}

/// Handwritten text as one SVG path: each letter stroke is its own subpath, so the ink engine
/// lifts the pen between them and replays them one at a time. `align` moves each line of the text.
pub fn svg_path(lettering: &Lettering, align: crate::scene::Align) -> String {
    use crate::scene::Align;
    use std::fmt::Write;
    let mut d = String::new();
    for stroke in &lettering.strokes {
        let Some(&first) = stroke.points.first() else {
            continue;
        };
        let used = lettering
            .lines
            .get(stroke.line)
            .copied()
            .unwrap_or(lettering.width);
        let dx = match align {
            Align::Left => 0.0,
            Align::Center => (lettering.width - used) / 2.0,
            Align::Right => lettering.width - used,
        };
        let _ = write!(d, "M{:.2} {:.2}", first[0] + dx, first[1]);
        for p in &stroke.points[1..] {
            let _ = write!(d, "L{:.2} {:.2}", p[0] + dx, p[1]);
        }
    }
    d
}

/// Writes `text` by hand. Line breaks are kept; nothing is wrapped (see [`wrap`]).
pub fn letter(text: &str, size: f32) -> Lettering {
    letter_slanted(text, size, 0.0)
}

/// [`letter`] leaning `slant` degrees to the right, as `HandProfile::slant` measures it.
pub fn letter_slanted(text: &str, size: f32, slant: f32) -> Lettering {
    let mut out = layout(text, size, slant, [0.0; 2], text);
    // Ink reaches past the nominal line box: descenders, accents and the width of the nib. Move
    // the whole text so none of it falls outside the box, and grow the box to cover it.
    let margin = f64::from(out.pen) * 0.5;
    if let Some((lo, _)) = extent(&out) {
        let shift = [(margin - lo[0]).max(0.0), (margin - lo[1]).max(0.0)];
        if shift != [0.0; 2] {
            out = layout(text, size, slant, shift, text);
        }
    }
    if let Some((_, hi)) = extent(&out) {
        out.width = out.width.max((hi[0] + margin) as f32);
        out.height = out.height.max((hi[1] + margin) as f32);
    }
    out
}

/// The exact cubic path extent, rather than a potentially smaller box of sampled points.
fn extent(out: &Lettering) -> Option<([f64; 2], [f64; 2])> {
    let mut found: Option<([f64; 2], [f64; 2])> = None;
    for path in out
        .strokes
        .iter()
        .filter_map(|s| kurbo::BezPath::from_svg(&s.d).ok())
    {
        let b = path.bounding_box();
        found = Some(match found {
            None => ([b.x0, b.y0], [b.x1, b.y1]),
            Some((lo, hi)) => (
                [lo[0].min(b.x0), lo[1].min(b.y0)],
                [hi[0].max(b.x1), hi[1].max(b.y1)],
            ),
        });
    }
    found
}

/// One line of a typeset label written in this hand, as labels in the hand font are drawn: the
/// letters of [`letter`], upright, with the top of the line at the origin and the baseline
/// `ascent` below it. Unlike [`letter`], nothing is moved to fit the ink, so every line of every
/// label sits on the same baseline, and each letter depends only on the letters before it, so a
/// line written one character at a time (as a replay writes it) never changes a letter already
/// written. Only the first line of `text` is written.
pub fn label_line(text: &str, size: f32) -> Lettering {
    let line = text.split('\n').next().unwrap_or("");
    layout(line, size, 0.0, [0.0; 2], "label")
}

/// How wide `text` is written on one line at `size`, without writing it: from the left of the
/// line to the right of the last letter (and any spaces after it), as [`label_line`] writes it.
pub fn advance(text: &str, size: f32) -> f32 {
    let line = text.split('\n').next().unwrap_or("");
    (line_width(&clusters(line)) * scale(size)) as f32
}

/// What a space adds between two words, so that the widths of the words and the spaces between
/// them add up to about the width of the line (letters are kerned across a space).
pub fn space(size: f32) -> f32 {
    static GAP: OnceLock<f64> = OnceLock::new();
    let gap = *GAP.get_or_init(|| {
        let width = |s: &str| line_width(&clusters(s));
        width("n n") - 2.0 * width("n")
    });
    (gap * scale(size)) as f32
}

/// The distance between the lines of [`letter`], and the height of one [`label_line`].
pub fn line_height(size: f32) -> f32 {
    (LINE * scale(size) * 100.0) as f32
}

/// The width of the pen that writes letters `size` tall, as [`letter`] suggests it.
pub fn pen(size: f32) -> f32 {
    ((PEN * scale(size) * 100.0).max(0.6)) as f32
}

/// The text as written, with every point moved by `shift` (in the box's units). `seed` picks how
/// each letter differs from the next.
fn layout(text: &str, size: f32, slant: f32, shift: [f64; 2], seed: &str) -> Lettering {
    let k = scale(size);
    let lean = if slant.is_finite() {
        f64::from(slant).clamp(-30.0, 30.0).to_radians().tan()
    } else {
        0.0
    };
    let font = font();
    let mut out = Lettering {
        ascent: (ASCENT * k * 100.0 + shift[1]) as f32,
        line_height: line_height(size),
        pen: pen(size),
        ..Lettering::default()
    };
    let mut rng = Rng::new(seed, 3);
    let mut index = 0;
    let clusters = clusters(text);
    for (number, line) in clusters.split(|c| c.0 == '\n').enumerate() {
        let baseline = (ASCENT + LINE * number as f64) * k * 100.0;
        let mut right = 0.0f64;
        for placed in place(line) {
            let (c, mark) = placed.cluster;
            let glyph = font.glyph(c);
            if !font.has(c) && !out.missing.contains(&c) {
                out.missing.push(c);
            }
            let vary = Vary::new(&mut rng);
            let middle = (glyph.x0 + glyph.x1) * 0.5;
            let mut draw = |cubics: &[Cubic], offset: P| {
                let moved: Vec<Cubic> = cubics
                    .iter()
                    .map(|cubic| {
                        cubic.map(|q| {
                            let q = vary.apply([q[0] + offset[0], q[1] + offset[1]], middle);
                            let x = placed.x + q[0] + q[1] * lean;
                            right = right.max(x);
                            [x * k + shift[0], baseline - q[1] * k + shift[1]]
                        })
                    })
                    .collect();
                out.strokes.push(stroke(&moved, index, number));
            };
            for cubics in &glyph.strokes {
                draw(cubics, [0.0; 2]);
            }
            if let Some(mark) = mark.and_then(|m| font.mark(m)) {
                let offset = mark.over(glyph);
                for cubics in &mark.strokes {
                    draw(cubics, offset);
                }
            }
            right = right.max(placed.x + glyph.x1);
            index += 1;
        }
        let trailing = line.iter().rev().take_while(|c| c.0 == ' ').count() as f64;
        let width = ((right + trailing * SPACE) * k + shift[0]) as f32;
        out.lines.push(width);
        out.width = out.width.max(width);
    }
    out.height = out.line_height * out.lines.len() as f32 + shift[1] as f32;
    out
}

/// Width and height of the layout box, including all ink and the nib. For the tight visible
/// box without whitespace, use [`Lettering::ink_bounds`].
pub fn measure(text: &str, size: f32) -> [f32; 2] {
    let written = letter(text, size);
    [written.width, written.height]
}

/// Breaks text into lines no wider than `width` where it can, splitting only words that are too
/// long on their own.
pub fn wrap(text: &str, size: f32, width: f32) -> Vec<String> {
    let k = scale(size);
    let room = if width.is_finite() {
        (f64::from(width) / k).max(60.0)
    } else {
        f64::MAX
    };
    let measure = |s: &str| line_width(&clusters(s));
    let mut out = Vec::new();
    let text: String = text.chars().take(MAX_TEXT).collect();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        // Nothing is kerned across a space, so widths add up.
        let mut used = 0.0;
        for (i, word) in paragraph.split(' ').enumerate() {
            let whole = measure(word);
            let candidate = used + SPACE + whole;
            if i == 0 || candidate <= room && !line.is_empty() {
                used = if i == 0 { whole } else { candidate };
                if i > 0 {
                    line.push(' ');
                }
                if used <= room {
                    line.push_str(word);
                    continue;
                }
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            if whole <= room {
                line = word.to_string();
                used = whole;
                continue;
            }
            let mut piece = String::new();
            let mut wide = 0.0;
            for c in word.chars() {
                let more = measure(c.encode_utf8(&mut [0; 4])) + 12.0;
                if wide + more > room && !piece.is_empty() {
                    out.push(std::mem::take(&mut piece));
                    wide = 0.0;
                }
                piece.push(c);
                wide += more;
            }
            used = measure(&piece);
            line = piece;
        }
        out.push(line);
    }
    out
}

fn scale(size: f32) -> f64 {
    if size.is_finite() {
        f64::from(size).clamp(1.0, 5_000.0) / 100.0
    } else {
        0.16
    }
}

fn stroke(cubics: &[Cubic], glyph: usize, line: usize) -> LetterStroke {
    let mut d = String::new();
    let mut points = Vec::new();
    let out = |p: P| [p[0] as f32, p[1] as f32];
    for (i, c) in cubics.iter().enumerate() {
        if i == 0 {
            let _ = write!(d, "M{:.3} {:.3}", c[0][0], c[0][1]);
            points.push(out(c[0]));
        }
        let _ = write!(
            d,
            "C{:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
            c[1][0], c[1][1], c[2][0], c[2][1], c[3][0], c[3][1]
        );
        let n = path::divisions(c, 0.02).clamp(3, 14);
        points.extend((1..=n).map(|k| out(path::point(c, k as f64 / n as f64))));
    }
    LetterStroke {
        points,
        d,
        glyph,
        line,
    }
}

/// How one written letter differs from the next.
struct Vary {
    turn: f64,
    grow: P,
    lift: f64,
    warp: [f64; 4],
}

impl Vary {
    fn new(rng: &mut Rng) -> Self {
        Vary {
            turn: rng.normal() * 0.014,
            grow: [1.0 + rng.normal() * 0.018, 1.0 + rng.normal() * 0.016],
            lift: rng.normal() * 0.8,
            warp: [
                rng.normal() * 0.6,
                rng.range(0.0, std::f64::consts::TAU),
                rng.normal() * 0.6,
                rng.range(0.0, std::f64::consts::TAU),
            ],
        }
    }

    fn apply(&self, q: P, middle: f64) -> P {
        let (x, y) = ((q[0] - middle) * self.grow[0], q[1] * self.grow[1]);
        let x = x + self.warp[0] * (y * 0.085 + self.warp[1]).sin();
        let y = y + self.warp[2] * (x * 0.085 + self.warp[3]).sin() + self.lift;
        [middle + x - y * self.turn, y + x * self.turn]
    }
}

type Cluster = (char, Option<char>);

/// Characters with their combining mark. Controls and joiners disappear.
fn clusters(text: &str) -> Vec<Cluster> {
    let mut out: Vec<Cluster> = Vec::new();
    for c in text.chars().take(MAX_TEXT) {
        match c {
            '\n' => out.push((c, None)),
            '\t' => out.extend([(' ', None); 4]),
            '\u{300}'..='\u{36f}' => {
                if let Some(last) = out.last_mut()
                    && last.0 != '\n'
                    && last.1.is_none()
                {
                    last.1 = Some(c);
                    // Dotted letters lose their dot under a mark.
                    if !matches!(c, '\u{323}' | '\u{326}'..='\u{328}') {
                        last.0 = match last.0 {
                            'i' => 'ı',
                            'j' => 'ȷ',
                            other => other,
                        };
                    }
                }
            }
            c if c.is_control() => {}
            '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' => {}
            '\u{a0}' | '\u{202f}' | '\u{2000}'..='\u{200a}' | '\u{3000}' => out.push((' ', None)),
            c => out.push(match decompose(c) {
                Some((base, mark)) => (base, Some(mark)),
                None => (c, None),
            }),
        }
    }
    out
}

struct Placed {
    cluster: Cluster,
    x: f64,
}

/// Glyph positions along a line, in glyph units. Each glyph is kerned against the ink of every
/// glyph already placed on the line, not just the one before it: a small mark such as `.` has
/// ink at one height only, so against its neighbour alone a digit after it could tuck over the
/// glyph before the mark. Each position depends only on the characters before it.
fn place(line: &[Cluster]) -> Vec<Placed> {
    let font = font();
    let mut out: Vec<Placed> = Vec::with_capacity(line.len());
    // The right edge of all the ink placed so far, at each height bin.
    let mut edge = [f64::NEG_INFINITY; BINS];
    // Where the last glyph ends, if it is a narrow mark such as a stop or comma.
    let mut mark: Option<f64> = None;
    let mut space = 0.0;
    for &cluster in line {
        if cluster.0 == ' ' {
            space += SPACE;
            continue;
        }
        let glyph = font.glyph(cluster.0);
        // The space itself adds on top of the kern.
        let mut x = if out.is_empty() {
            space - glyph.x0 + 2.0
        } else {
            Glyph::kern(&edge, glyph) + space
        };
        // The kern works height by height, so a letter may start left of a mark's ink at a height
        // the mark does not reach (the crossbar of a 4 beside a stop). A letter after a mark starts
        // to its right, so a digit after a decimal point is never tucked under the point.
        if let Some(end) = mark {
            x = x.max(end + MARK_GAP - glyph.x0);
        }
        for (reach, right) in edge.iter_mut().zip(glyph.right) {
            *reach = reach.max(x + right);
        }
        let narrow = glyph.x1 - glyph.x0 < MARK_WIDTH && !cluster.0.is_alphanumeric();
        mark = narrow.then_some(x + glyph.x1);
        space = 0.0;
        out.push(Placed { cluster, x });
    }
    out
}

fn line_width(line: &[Cluster]) -> f64 {
    let spaces = line.iter().rev().take_while(|c| c.0 == ' ').count() as f64;
    place(line)
        .iter()
        .map(|p| p.x + font().glyph(p.cluster.0).x1)
        .fold(0.0, f64::max)
        + spaces * SPACE
}

const BINS: usize = 14;
const BIN: f64 = 9.0;
const BOTTOM: f64 = -27.0;

/// Parsed strokes, with how far the ink reaches left and right at each height.
#[derive(Clone, Debug, Default)]
struct Glyph {
    strokes: Vec<Vec<Cubic>>,
    x0: f64,
    x1: f64,
    top: f64,
    bottom: f64,
    left: [f64; BINS],
    right: [f64; BINS],
}

impl Glyph {
    fn parse(d: &str) -> Glyph {
        let mut g = Glyph {
            x0: f64::INFINITY,
            x1: f64::NEG_INFINITY,
            top: f64::NEG_INFINITY,
            bottom: f64::INFINITY,
            left: [f64::INFINITY; BINS],
            right: [f64::NEG_INFINITY; BINS],
            ..Glyph::default()
        };
        for s in path::subpaths(d).unwrap_or_default() {
            for c in &s.cubics {
                for k in 0..=24 {
                    let q = path::point(c, f64::from(k) / 24.0);
                    g.x0 = g.x0.min(q[0]);
                    g.x1 = g.x1.max(q[0]);
                    g.top = g.top.max(q[1]);
                    g.bottom = g.bottom.min(q[1]);
                    let b = ((q[1] - BOTTOM) / BIN).clamp(0.0, BINS as f64 - 1.0) as usize;
                    g.left[b] = g.left[b].min(q[0]);
                    g.right[b] = g.right[b].max(q[0]);
                }
            }
            g.strokes.push(s.cubics);
        }
        if !g.x0.is_finite() {
            return Glyph {
                x1: 10.0,
                ..Glyph::default()
            };
        }
        g
    }

    /// Where `next` goes on a line whose placed ink reaches `edge` (its right edge at each height
    /// bin, in glyph units from the line's origin): the place that keeps the white between them
    /// even, without tucking it under any of that ink.
    fn kern(edge: &[f64; BINS], next: &Glyph) -> f64 {
        const FAR: f64 = 25.0;
        const WHITE: f64 = 17.0;
        const CLOSEST: f64 = 10.5;
        let reach = edge.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let touching = reach - next.x0;
        let white = |x: f64| {
            let (mut sum, mut n, mut least) = (0.0, 0.0, f64::INFINITY);
            for (b, &r) in edge.iter().enumerate() {
                // A single-bin vertical margin keeps strokes apart without making
                // a T's high crossbar collide with the bowl of a lowercase o.
                let l = next.left[b.saturating_sub(1)..=(b + 1).min(BINS - 1)]
                    .iter()
                    .copied()
                    .fold(f64::INFINITY, f64::min);
                if r == f64::NEG_INFINITY && l == f64::INFINITY {
                    continue;
                }
                let gap = if r == f64::NEG_INFINITY || l == f64::INFINITY {
                    FAR
                } else {
                    x + l - r
                };
                // Tall strokes need a little more air beside a capital's crossbar
                // than a short bowl tucked underneath it.
                let clearance = if BOTTOM + b as f64 * BIN >= 55.0 {
                    15.0
                } else {
                    CLOSEST
                };
                least = least.min(gap - clearance);
                sum += gap.clamp(-FAR, FAR);
                n += 1.0;
            }
            (sum / f64::max(n, 1.0), least)
        };
        // Neither shape may tuck far under the other, or be pushed far from it.
        let (mut low, mut high) = (touching - 25.0, touching + 18.0);
        for _ in 0..18 {
            let middle = (low + high) * 0.5;
            let (even, least) = white(middle);
            if even < WHITE || least < 0.0 {
                low = middle;
            } else {
                high = middle;
            }
        }
        high
    }

    /// Where this mark's origin goes on `base`.
    fn over(&self, base: &Glyph) -> P {
        let middle = (base.x0 + base.x1) * 0.5;
        // Marks below hang from the baseline; the rest sit clear of the letter.
        if self.top <= 0.5 {
            return [middle, base.bottom.min(0.0)];
        }
        if self.x0 > 5.0 {
            // Beside a tall letter, as in ď.
            return [base.x1 - 3.0, 0.0];
        }
        let up = if base.top > 60.0 {
            base.top + 6.0
        } else {
            55.0
        };
        // Lean with the letter's upper part.
        let shift = if base.top > 60.0 { 0.0 } else { 1.0 };
        [middle + shift, up]
    }
}

struct FontData {
    glyphs: HashMap<char, Glyph>,
    marks: HashMap<char, Glyph>,
    fallback: Glyph,
}

impl FontData {
    fn has(&self, c: char) -> bool {
        self.glyphs.contains_key(&c)
    }

    fn glyph(&self, c: char) -> &Glyph {
        self.glyphs.get(&c).unwrap_or(&self.fallback)
    }

    fn mark(&self, c: char) -> Option<&Glyph> {
        self.marks.get(&c)
    }
}

fn font() -> &'static FontData {
    static FONT: OnceLock<FontData> = OnceLock::new();
    FONT.get_or_init(|| FontData {
        glyphs: GLYPHS.iter().map(|&(c, d)| (c, Glyph::parse(d))).collect(),
        marks: MARKS.iter().map(|&(c, d)| (c, Glyph::parse(d))).collect(),
        fallback: Glyph::parse("M7 1 C7 23 7 45 8 66 C18 66 28 67 38 66 C38 45 38 23 39 1 C28 0 18 0 5 1 M15 33 C20 34 26 33 31 33"),
    })
}

/// Precomposed letters as a base and a combining mark.
fn decompose(c: char) -> Option<(char, char)> {
    static TABLE: OnceLock<HashMap<char, (char, char)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for (mark, pairs) in COMPOSED {
                let chars: Vec<char> = pairs.chars().collect();
                for p in chars.as_chunks::<2>().0 {
                    let base = match p[1] {
                        'i' if !matches!(mark, '\u{328}') => 'ı',
                        'j' => 'ȷ',
                        other => other,
                    };
                    table.insert(p[0], (base, *mark));
                }
            }
            table
        })
        .get(&c)
        .copied()
}

/// Each composed letter followed by its base.
const COMPOSED: &[(char, &str)] = &[
    ('\u{300}', "ÀAÈEÌIÒOÙUàaèeìiòoùuǸNǹnẀWẁwỲYỳy"),
    (
        '\u{301}',
        "ÁAÉEÍIÓOÚUÝYáaéeíióoúuýyĆCćcĹLĺlŃNńnŔRŕrŚSśsŹZźzǴGǵgẂWẃwḰKḱk",
    ),
    (
        '\u{302}',
        "ÂAÊEÎIÔOÛUâaêeîiôoûuĈCĉcĜGĝgĤHĥhĴJĵjŜSŝsŴWŵwŶYŷy",
    ),
    ('\u{303}', "ÃAÑNÕOãañnõoĨIĩiŨUũuẼEẽeỸYỹy"),
    ('\u{304}', "ĀAāaĒEēeĪIīiŌOōoŪUūuȲYȳy"),
    ('\u{306}', "ĂAăaĔEĕeĞGğgĬIĭiŎOŏoŬUŭu"),
    ('\u{307}', "ĊCċcĖEėeĠGġgİIŻZżzṄNṅn"),
    ('\u{308}', "ÄAËEÏIÖOÜUäaëeïiöoüuÿyŸYẄWẅw"),
    ('\u{30a}', "ÅAåaŮUůu"),
    ('\u{30b}', "ŐOőoŰUűu"),
    (
        '\u{30c}',
        "ČCčcĎDĚEěeŇNňnŘRřrŠSšsŤTŽZžzǦGǧgǨKǩkǍAǎaǏIǐiǑOǒoǓUǔu",
    ),
    ('\u{315}', "ďdťtľlĽL"),
    ('\u{326}', "ȘSșsȚTțt"),
    ('\u{327}', "ÇCçcĢGĶKķkĻLļlŅNņnŖRŗrŞSşsŢTţt"),
    ('\u{328}', "ĄAąaĘEęeĮIįiŲUųu"),
];

/// Centred on zero, with the lowest point of marks above at zero and the top of marks below there.
const MARKS: &[(char, &str)] = &[
    ('\u{300}', "M-7 14 C-3 10 1 6 5 1"),
    ('\u{301}', "M-4 1 C-1 6 4 11 8 15"),
    ('\u{302}', "M-10 1 C-6 5 -3 9 1 12 C4 9 7 5 10 1"),
    ('\u{303}', "M-12 3 C-9 10 -4 10 0 6 C4 2 9 2 12 9"),
    ('\u{304}', "M-11 6 C-4 6 4 7 11 7"),
    ('\u{306}', "M-10 11 C-8 0 8 0 11 12"),
    ('\u{307}', "M0 5 L1 7"),
    ('\u{308}', "M-8 6 L-7 8 M8 6 L9 8"),
    ('\u{30a}', "M1 15 C-8 15 -8 1 0 1 C9 1 9 16 -1 15"),
    ('\u{30b}', "M-9 1 C-6 6 -3 10 0 14 M3 1 C6 6 9 10 12 14"),
    ('\u{30c}', "M-10 13 L0 2 L11 14"),
    ('\u{315}', "M8 74 C9 69 8 64 5 60"),
    ('\u{326}', "M2 -6 C3 -10 1 -14 -3 -18"),
    ('\u{327}', "M0 0 C0 -4 7 -5 6 -11 C5 -16 -3 -16 -7 -13"),
    ('\u{328}', "M8 0 C0 -5 -1 -14 11 -13"),
    ('\u{323}', "M0 -8 L1 -10"),
];

/// Letters, figures and signs as pen strokes.
#[rustfmt::skip]
const GLYPHS: &[(char, &str)] = &[
    // Lower case
    ('a', "M40 37 C34 47 18 49 9 37 C1 25 3 1 18 0 C30 0 39 17 42 44 C40 30 39 15 43 5 C45 1 49 1 52 4"),
    ('b', "M8 74 C7 50 6 25 7 2 C7 18 10 33 18 41 C28 49 43 44 43 25 C43 7 32 -2 20 0 C14 1 9 5 7 10"),
    ('c', "M38 37 C31 47 18 49 10 38 C1 25 4 3 17 0 C26 -2 34 3 39 10"),
    ('d', "M41 35 C33 47 17 49 9 36 C2 23 5 1 18 0 C30 0 39 13 42 32 M43 74 C42 52 40 24 43 6 C44 1 48 0 52 3"),
    ('e', "M6 24 C17 23 29 25 38 28 C38 42 27 49 17 44 C4 38 2 15 11 5 C19 -3 32 0 40 9"),
    ('f', "M35 68 C28 76 18 73 16 58 C15 40 16 18 15 -1 M3 42 C12 42 22 43 31 44"),
    ('g', "M40 38 C33 48 17 48 9 36 C2 23 7 4 20 3 C31 2 38 15 41 31 M42 46 C41 28 43 8 40 -7 C37 -23 17 -26 6 -15"),
    ('h', "M8 74 C7 50 6 25 7 0 C8 18 12 34 22 42 C32 49 39 42 39 30 C39 20 38 10 40 0"),
    ('i', "M8 46 C7 32 6 18 8 6 C9 1 13 0 17 4 M8 63 L9 65"),
    ('ı', "M8 46 C7 32 6 18 8 6 C9 1 13 0 17 4"),
    ('j', "M15 46 C14 27 16 5 13 -9 C11 -21 1 -24 -7 -17 M15 63 L16 65"),
    ('ȷ', "M15 46 C14 27 16 5 13 -9 C11 -21 1 -24 -7 -17"),
    ('k', "M8 74 C7 50 6 24 7 0 M37 45 C28 37 18 29 8 23 C18 16 29 8 39 0"),
    ('l', "M8 74 C7 52 6 27 8 8 C9 1 13 -1 18 3"),
    ('m', "M7 46 C6 30 6 15 7 0 C8 18 12 36 20 43 C28 49 33 41 33 30 C33 20 32 10 33 1 C34 18 38 36 46 43 C55 49 60 40 60 29 C60 19 59 9 61 0"),
    ('n', "M7 46 C6 30 6 15 7 0 C8 18 12 34 21 42 C31 49 38 42 38 30 C38 20 37 10 39 0"),
    ('o', "M27 46 C12 48 3 35 4 21 C5 7 14 -1 25 0 C38 1 45 13 44 26 C43 39 34 47 22 45"),
    ('p', "M8 45 C7 22 6 -1 7 -24 M7 31 C12 42 23 49 33 44 C45 38 45 16 36 6 C28 -3 14 -1 7 8"),
    ('q', "M40 38 C33 48 17 48 9 36 C2 23 6 2 20 2 C31 2 38 15 41 31 M42 46 C41 22 40 0 42 -20 C43 -25 48 -23 52 -18"),
    ('r', "M7 46 C6 30 6 15 7 0 C8 18 12 34 20 41 C25 45 30 46 35 43"),
    ('s', "M35 39 C29 47 14 49 9 39 C5 28 20 26 28 21 C38 15 35 2 22 0 C14 -1 7 2 3 8"),
    ('t', "M17 65 C16 45 14 24 16 9 C18 -1 27 -2 33 5 M3 45 C12 45 22 46 32 47"),
    ('u', "M7 46 C6 32 5 17 9 7 C14 -3 26 -1 32 9 C37 18 39 32 40 45 C39 32 38 17 41 6 C42 1 46 0 51 4"),
    ('v', "M4 46 C10 31 16 16 21 0 C26 16 32 32 39 46"),
    ('w', "M4 46 C8 30 13 15 18 1 C22 13 27 26 31 38 C35 26 39 13 44 1 C49 16 55 31 59 46"),
    ('x', "M6 46 C16 31 27 15 38 0 M37 46 C26 31 15 15 4 0"),
    ('y', "M5 46 C9 31 14 18 22 9 M40 46 C33 25 24 1 10 -22"),
    ('z', "M6 45 C17 45 27 46 37 45 C26 30 15 15 4 1 C16 0 28 0 40 2"),
    // Capitals
    ('A', "M3 0 C12 23 21 46 29 70 C37 47 46 23 55 0 M13 24 C23 24 35 25 46 25"),
    ('B', "M8 70 C7 46 7 23 8 0 M5 68 C22 74 43 70 41 54 C40 42 25 38 10 37 C29 39 47 34 46 17 C45 1 23 -3 5 2"),
    ('C', "M49 57 C41 73 22 75 12 58 C1 39 5 6 24 0 C36 -4 46 4 53 13"),
    ('D', "M8 70 C7 46 7 23 8 0 M4 68 C33 73 55 57 54 34 C53 10 31 -3 5 1"),
    ('E', "M44 69 C32 70 20 70 8 69 C7 46 7 23 8 1 C20 0 33 0 46 2 M8 37 C18 37 28 38 38 38"),
    ('F', "M44 69 C32 70 20 70 8 69 C7 46 7 23 8 0 M8 36 C18 36 28 37 37 37"),
    ('G', "M49 58 C41 73 21 76 11 57 C1 38 4 7 23 1 C38 -4 51 8 51 29 C44 30 36 30 29 29"),
    ('H', "M8 70 C7 46 7 23 8 0 M51 70 C50 46 50 23 51 0 M8 36 C22 37 37 37 51 38"),
    ('I', "M8 70 C7 46 7 23 8 0"),
    ('J', "M36 70 C35 49 37 26 34 14 C30 -4 12 -4 4 12"),
    ('K', "M8 70 C7 46 7 23 8 0 M47 69 C34 56 22 45 9 34 C22 24 36 11 50 0"),
    ('L', "M8 70 C7 46 7 23 8 1 C20 0 32 0 45 2"),
    ('M', "M6 0 C8 24 10 47 12 70 C19 52 26 34 34 17 C42 34 49 52 57 70 C59 47 61 23 62 0"),
    ('N', "M8 0 C7 24 7 47 8 70 C21 47 35 23 49 1 C49 24 49 47 50 71"),
    ('O', "M34 71 C14 73 3 54 4 34 C5 13 17 -1 33 0 C51 1 61 18 60 38 C59 58 46 72 27 69"),
    ('P', "M8 70 C7 46 7 23 8 0 M5 68 C26 74 46 69 45 51 C44 36 26 31 8 33"),
    ('Q', "M34 71 C14 73 3 54 4 34 C5 13 17 -1 33 0 C51 1 61 18 60 38 C59 58 46 72 27 69 M38 19 C46 11 55 2 63 -6"),
    ('R', "M8 70 C7 46 7 23 8 0 M5 68 C26 74 46 69 45 52 C44 38 27 34 9 34 C22 25 36 12 50 0"),
    ('S', "M44 60 C36 74 14 75 9 58 C6 43 22 40 32 34 C47 25 45 3 26 0 C15 -2 7 3 3 13"),
    ('T', "M2 69 C19 70 37 70 55 71 M29 70 C28 46 28 23 29 0"),
    ('U', "M7 70 C6 48 4 25 10 11 C16 -4 39 -4 45 11 C50 25 50 48 51 70"),
    ('V', "M3 70 C12 46 21 23 29 0 C37 23 46 47 55 71"),
    ('W', "M3 70 C9 46 15 23 21 0 C27 18 33 37 39 56 C45 37 51 18 57 0 C63 23 69 47 75 71"),
    ('X', "M5 70 C20 47 35 23 51 0 M49 70 C34 47 19 23 3 0"),
    ('Y', "M4 70 C12 57 20 46 28 35 M53 70 C44 54 34 41 28 35 C27 24 27 12 28 0"),
    ('Z', "M5 69 C20 70 35 70 50 69 C35 46 19 23 3 1 C19 0 36 0 53 2"),
    // Figures
    ('0', "M26 68 C10 70 3 51 4 33 C5 14 13 -1 25 0 C39 1 45 18 44 36 C43 54 35 69 20 66"),
    ('1', "M5 54 C12 58 18 63 23 69 C22 46 22 23 23 0"),
    ('2', "M5 54 C9 71 37 75 39 54 C40 36 19 17 4 1 C17 0 30 0 43 3"),
    ('3', "M6 60 C14 74 38 72 37 54 C36 42 26 38 15 37 C31 38 42 31 40 16 C37 -4 12 -3 3 11"),
    ('4', "M29 69 C22 52 13 36 3 22 C18 21 33 21 47 23 M35 43 C34 28 34 14 35 -1"),
    ('5', "M39 68 C29 69 19 69 10 68 C9 58 8 49 7 39 C19 48 42 45 41 22 C40 -2 14 -4 3 10"),
    ('6', "M36 67 C20 61 5 41 5 20 C5 6 13 -1 23 0 C36 1 43 11 41 23 C38 37 18 41 7 25"),
    ('7', "M4 67 C17 68 30 69 43 68 C32 46 23 23 16 0"),
    ('8', "M37 58 C31 72 9 71 8 55 C7 40 39 36 40 18 C41 -5 6 -6 5 16 C5 34 37 38 38 56"),
    ('9', "M40 50 C37 65 18 74 9 60 C1 47 9 33 22 33 C32 34 39 44 41 58 C41 38 36 18 28 0"),
    // Punctuation
    ('.', "M6 1 L7 3"),
    (',', "M8 4 C9 -3 7 -8 2 -13"),
    (':', "M7 3 L8 5 M8 34 L9 36"),
    (';', "M9 4 C10 -3 8 -8 3 -13 M9 34 L10 36"),
    ('!', "M9 71 C9 53 8 37 8 20 M7 2 L8 4"),
    ('?', "M4 56 C8 73 37 74 36 54 C35 40 19 37 19 20 M18 2 L19 4"),
    ('\'', "M7 73 C7 66 6 60 5 54"),
    ('"', "M7 73 C7 66 6 60 5 54 M19 73 C19 66 18 60 17 54"),
    ('(', "M20 79 C5 59 5 9 21 -12"),
    (')', "M4 79 C20 59 20 9 4 -12"),
    ('[', "M21 78 C16 78 12 78 7 78 C7 48 7 18 7 -11 C12 -11 17 -11 22 -11"),
    (']', "M4 78 C9 78 14 78 19 78 C19 48 19 18 19 -11 C14 -11 9 -11 3 -11"),
    ('{', "M23 79 C10 79 14 62 14 52 C14 42 11 36 4 33 C11 30 14 24 14 14 C14 4 10 -12 24 -12"),
    ('}', "M4 79 C17 79 13 62 13 52 C13 42 16 36 23 33 C16 30 13 24 13 14 C13 4 17 -12 3 -12"),
    ('/', "M34 77 C24 49 14 20 4 -8"),
    ('\\', "M4 77 C14 49 24 20 34 -8"),
    ('|', "M8 82 C8 49 8 17 8 -16"),
    ('-', "M5 27 C13 27 21 28 29 28"),
    ('_', "M0 -10 C14 -10 28 -9 43 -9"),
    ('+', "M5 28 C17 28 29 29 41 29 M23 47 C22 35 22 23 23 10"),
    ('=', "M6 37 C18 37 29 38 41 38 M6 19 C18 19 29 20 41 20"),
    ('*', "M20 72 C20 63 19 53 19 44 M8 65 C15 61 23 56 31 51 M31 66 C23 61 15 56 8 50"),
    ('#', "M20 66 C16 45 12 24 8 2 M40 67 C36 46 32 25 28 3 M4 45 C18 45 33 46 47 46 M1 22 C15 22 30 23 44 23"),
    ('@', "M47 37 C41 48 25 46 22 31 C20 16 36 12 43 25 C46 31 47 38 48 43 C46 32 45 19 54 19 C65 20 67 37 60 51 C51 68 26 70 12 53 C-2 36 4 6 24 -4 C36 -9 50 -6 59 1"),
    ('&', "M53 2 C38 14 17 38 13 52 C10 68 30 75 34 60 C37 45 7 37 5 17 C4 -5 37 -8 50 29"),
    ('%', "M47 69 C35 46 22 22 9 -1 M15 68 C4 69 2 48 13 47 C25 46 26 66 12 68 M45 22 C34 23 32 1 43 0 C55 -1 56 20 42 22"),
    ('^', "M6 47 C11 54 16 61 21 68 C26 61 31 54 36 47"),
    ('~', "M4 25 C9 37 18 36 24 29 C30 22 38 21 44 33"),
    ('`', "M6 74 C9 69 12 65 16 61"),
    ('<', "M38 51 C27 43 16 36 5 28 C16 21 27 14 39 6"),
    ('>', "M5 51 C16 43 27 36 39 28 C27 21 16 14 4 6"),
    ('$', "M39 56 C32 68 13 68 10 54 C7 41 20 38 29 33 C42 26 41 5 25 3 C14 1 7 6 4 14 M25 79 C24 49 23 20 22 -10"),
    ('¡', "M9 0 C9 18 8 34 8 50 M7 68 L8 70"),
    ('¿', "M36 13 C32 -4 3 -5 4 15 C5 29 21 32 21 49 M22 67 L23 69"),
    // Quotation marks, dashes and dots
    ('‘', "M11 73 C6 67 5 61 8 56"),
    ('’', "M6 74 C10 67 9 61 5 55"),
    ('‚', "M7 5 C10 -2 8 -8 4 -13"),
    ('“', "M11 73 C6 67 5 61 8 56 M23 73 C18 67 17 61 20 56"),
    ('”', "M6 74 C10 67 9 61 5 55 M18 74 C22 67 21 61 17 55"),
    ('„', "M7 5 C10 -2 8 -8 4 -13 M19 5 C22 -2 20 -8 16 -13"),
    ('‹', "M20 44 C15 38 10 32 5 26 C10 20 15 14 21 8"),
    ('›', "M5 44 C10 38 15 32 21 26 C15 20 10 14 4 8"),
    ('«', "M20 44 C15 38 10 32 5 26 C10 20 15 14 21 8 M37 44 C32 38 27 32 22 26 C27 20 32 14 38 8"),
    ('»', "M5 44 C10 38 15 32 21 26 C15 20 10 14 4 8 M22 44 C27 38 32 32 38 26 C32 20 27 14 21 8"),
    ('–', "M4 27 C16 27 27 28 39 28"),
    ('—', "M4 27 C22 27 40 28 58 28"),
    ('−', "M5 28 C17 28 29 29 41 29"),
    ('‑', "M5 27 C13 27 21 28 29 28"),
    ('…', "M6 1 L7 3 M24 1 L25 3 M42 1 L43 3"),
    ('·', "M7 27 L8 29"),
    ('•', "M11 34 C5 34 4 25 10 24 C17 24 18 33 11 33 C8 32 8 28 11 28"),
    ('´', "M6 61 C10 65 13 69 16 74"),
    ('¨', "M7 63 L8 65 M22 63 L23 65"),
    ('¯', "M4 66 C13 66 22 67 31 67"),
    ('¸', "M9 0 C9 -4 16 -5 15 -11 C14 -16 6 -16 2 -13"),
    // Letters with no decomposition
    ('đ', "M41 35 C33 47 17 49 9 36 C2 23 5 1 18 0 C30 0 39 13 42 32 M43 74 C42 52 40 24 43 6 C44 1 48 0 52 3 M27 61 C36 61 45 62 55 63"),
    ('Đ', "M8 70 C7 46 7 23 8 0 M4 68 C33 73 55 57 54 34 C53 10 31 -3 5 1 M-5 35 C5 35 16 36 27 37"),
    ('ð', "M11 71 C29 66 44 45 42 24 C41 8 33 -1 22 0 C9 1 2 13 5 25 C9 41 32 43 40 27 M8 56 C17 60 27 65 36 69"),
    ('Ð', "M8 70 C7 46 7 23 8 0 M4 68 C33 73 55 57 54 34 C53 10 31 -3 5 1 M-5 35 C5 35 16 36 27 37"),
    ('þ', "M8 74 C7 42 6 8 7 -24 M7 31 C12 42 23 49 33 44 C45 38 45 16 36 6 C28 -3 14 -1 7 8"),
    ('Þ', "M8 70 C7 46 7 23 8 0 M6 56 C26 61 45 56 44 39 C43 24 26 19 8 21"),
    ('ł', "M8 74 C7 52 6 27 8 8 C9 1 13 -1 18 3 M-4 29 C4 35 12 41 20 46"),
    ('Ł', "M10 70 C9 46 9 23 10 1 C22 0 34 0 47 2 M-3 27 C7 34 17 40 27 46"),
    ('ø', "M27 46 C12 48 3 35 4 21 C5 7 14 -1 25 0 C38 1 45 13 44 26 C43 39 34 47 22 45 M42 51 C30 34 18 14 6 -5"),
    ('Ø', "M34 71 C14 73 3 54 4 34 C5 13 17 -1 33 0 C51 1 61 18 60 38 C59 58 46 72 27 69 M57 76 C41 50 24 22 8 -6"),
    ('ß', "M7 0 C6 26 3 62 14 71 C23 78 37 70 34 58 C31 48 20 47 21 39 C23 31 41 29 41 14 C41 1 27 -4 17 4"),
    ('ẞ', "M8 0 C7 26 4 58 14 68 C23 75 37 71 46 66 C40 58 34 50 28 43 C46 42 50 24 45 11 C40 -2 26 -3 18 4"),
    ('æ', "M31 38 C25 47 13 49 7 37 C1 25 3 1 14 0 C25 -1 31 14 33 27 C43 26 52 28 60 30 C60 44 48 49 40 43 C29 34 31 10 39 3 C47 -3 56 1 62 9"),
    ('Æ', "M3 0 C13 24 25 48 38 70 C37 47 37 23 38 1 C49 0 60 0 71 2 M38 70 C48 70 59 70 69 69 M14 24 C22 24 30 25 37 25 M38 38 C47 38 55 39 64 39"),
    ('œ', "M25 46 C11 48 3 35 4 21 C5 7 13 -1 23 0 C35 1 41 14 40 27 C48 26 58 28 66 30 C66 44 54 49 46 43 C35 34 36 10 45 3 C53 -3 62 1 68 9"),
    ('Œ', "M45 70 C22 74 4 60 4 35 C4 11 22 -3 46 1 M45 70 C44 47 44 23 45 1 C56 0 67 0 78 2 M45 70 C55 70 66 70 76 69 M45 37 C54 37 62 38 71 38"),
    ('ŋ', "M7 46 C6 30 6 15 7 0 C8 18 12 34 21 42 C31 49 38 42 38 30 C38 16 40 2 37 -10 C35 -19 26 -22 19 -17"),
    ('ħ', "M8 74 C7 50 6 25 7 0 C8 18 12 34 22 42 C32 49 39 42 39 30 C39 20 38 10 40 0 M-3 60 C6 60 15 61 25 62"),
    ('ſ', "M35 68 C28 76 18 73 16 58 C15 40 16 18 15 -1"),
    // Arrows
    ('→', "M4 29 C24 30 44 30 65 29 M47 45 C53 40 59 35 66 29 C59 24 53 19 47 13"),
    ('←', "M66 29 C46 30 26 30 5 29 M23 45 C17 40 11 35 4 29 C11 24 17 19 23 13"),
    ('↑', "M22 0 C23 22 23 45 22 69 M6 51 C11 57 16 63 22 70 C28 63 33 57 38 51"),
    ('↓', "M22 70 C23 47 23 24 22 1 M6 19 C11 13 16 7 22 0 C28 7 33 13 38 19"),
    ('↔', "M6 29 C27 30 48 30 70 29 M22 44 C16 39 11 34 4 29 C11 24 16 19 22 14 M54 44 C60 39 65 34 72 29 C65 24 60 19 54 14"),
    ('↕', "M22 2 C23 24 23 46 22 69 M7 53 C12 59 17 65 22 72 C27 65 32 59 37 53 M7 17 C12 11 17 5 22 -2 C27 5 32 11 37 17"),
    ('↗', "M6 6 C22 22 38 38 54 55 M27 56 C36 56 45 56 55 56 C55 46 55 37 55 28"),
    ('↘', "M6 64 C22 48 38 32 54 15 M55 42 C55 33 55 24 55 14 C46 14 37 14 27 14"),
    ('↙', "M56 64 C40 48 24 32 8 15 M35 14 C26 14 17 14 7 14 C7 24 7 33 7 42"),
    ('↖', "M56 6 C40 22 24 38 8 55 M7 28 C7 37 7 46 7 56 C17 56 26 56 35 56"),
    ('⇒', "M4 37 C22 38 40 38 56 37 M4 20 C22 20 40 20 56 20 M45 50 C53 43 61 36 69 29 C61 22 53 15 45 7"),
    ('⇐', "M66 37 C48 38 30 38 14 37 M66 20 C48 20 30 20 14 20 M25 50 C17 43 9 36 2 29 C9 22 17 15 25 7"),
    ('⇔', "M16 37 C28 38 44 38 60 37 M16 20 C28 20 44 20 60 20 M22 50 C16 43 9 36 3 29 C9 22 16 15 22 7 M54 50 C60 43 67 36 73 29 C67 22 60 15 54 7"),
    ('↦', "M5 46 C5 35 5 24 5 12 M5 29 C25 30 45 30 65 29 M47 45 C53 40 59 35 66 29 C59 24 53 19 47 13"),
    // Signs
    ('°', "M17 72 C5 73 5 53 15 53 C27 53 28 71 14 72"),
    ('×', "M7 46 C17 35 28 23 39 11 M38 46 C28 35 17 23 6 11"),
    ('÷', "M5 28 C17 28 29 29 41 29 M22 47 L23 49 M22 8 L23 10"),
    ('±', "M5 36 C17 36 29 37 41 37 M23 55 C22 43 22 31 23 18 M5 4 C17 4 29 5 41 5"),
    ('¬', "M5 36 C17 36 29 37 41 37 C41 31 41 25 41 18"),
    ('≤', "M38 56 C27 49 16 43 5 36 C16 30 27 23 39 17 M6 2 C17 2 28 3 39 3"),
    ('≥', "M5 56 C16 49 27 43 39 36 C27 30 16 23 4 17 M6 2 C17 2 28 3 39 3"),
    ('≠', "M6 37 C18 37 29 38 41 38 M6 19 C18 19 29 20 41 20 M34 54 C27 37 20 20 13 2"),
    ('≈', "M4 35 C9 46 18 45 24 39 C30 33 38 32 44 43 M4 15 C9 26 18 25 24 19 C30 13 38 12 44 23"),
    ('∞', "M38 28 C28 13 8 8 6 27 C5 47 26 44 38 28 C50 12 71 10 70 29 C69 48 48 43 38 28"),
    ('√', "M3 30 C6 32 8 33 11 35 C15 23 18 11 21 -1 C27 25 33 51 39 77 C47 77 55 77 64 77"),
    ('∑', "M42 68 C30 69 18 69 6 68 C14 57 22 46 29 35 C21 24 12 13 4 1 C17 0 30 0 44 2"),
    ('π', "M3 43 C18 47 33 46 48 46 M15 45 C15 29 13 13 8 0 M34 46 C33 31 31 14 34 6 C36 0 42 -1 46 4"),
    ('µ', "M8 46 C7 24 6 2 6 -22 M8 18 C9 1 25 -3 33 10 C38 18 39 32 40 45 C39 32 38 17 41 6 C42 1 46 0 51 4"),
    ('μ', "M8 46 C7 24 6 2 6 -22 M8 18 C9 1 25 -3 33 10 C38 18 39 32 40 45 C39 32 38 17 41 6 C42 1 46 0 51 4"),
    ('Δ', "M29 70 C21 46 12 23 4 1 C21 0 38 0 55 1 C46 24 38 47 29 70"),
    ('Ω', "M4 1 C10 1 16 1 22 2 C4 14 2 68 32 70 C62 68 60 14 42 2 C48 1 54 1 60 1"),
    ('α', "M48 46 C42 25 32 0 18 0 C6 0 1 22 8 36 C15 50 29 48 35 33 C40 20 42 6 51 2"),
    ('β', "M6 -22 C7 10 6 60 18 70 C28 77 40 64 34 51 C31 44 24 41 17 40 C32 42 44 32 41 16 C38 -2 18 -3 8 8"),
    ('λ', "M5 72 C18 70 26 30 43 1 M24 42 C18 28 11 14 4 0"),
    ('€', "M50 59 C42 72 25 74 16 58 C6 39 8 8 25 1 C36 -3 45 4 51 12 M1 43 C13 43 26 44 38 45 M1 27 C12 27 24 28 35 28"),
    ('£', "M44 56 C40 73 19 74 17 54 C16 37 21 12 5 1 C18 3 31 0 46 4 M5 34 C15 34 26 35 36 35"),
    ('¥', "M4 70 C12 57 20 46 28 35 M53 70 C44 54 34 41 28 35 C27 24 27 12 28 0 M9 30 C22 30 34 31 47 31 M9 16 C22 16 34 17 47 17"),
    ('¢', "M38 41 C31 51 18 53 10 42 C1 29 4 7 17 4 C26 2 34 7 39 14 M27 64 C25 40 23 16 21 -8"),
    ('§', "M34 64 C28 74 11 72 11 61 C11 48 38 46 38 32 C38 21 24 18 16 24 M12 42 C3 37 5 27 16 22 C26 18 36 12 35 2 C34 -9 14 -11 7 1"),
    ('¶', "M30 70 C29 44 29 18 30 -8 M42 70 C41 44 41 18 42 -8 M47 70 C35 70 18 72 10 62 C2 50 12 34 29 36"),
    ('©', "M39 70 C16 73 3 55 4 35 C5 14 20 0 39 0 C58 1 72 16 71 37 C70 56 55 71 35 69 M48 46 C42 54 30 52 27 41 C24 28 30 18 38 18 C43 18 47 21 49 25"),
    ('®', "M39 70 C16 73 3 55 4 35 C5 14 20 0 39 0 C58 1 72 16 71 37 C70 56 55 71 35 69 M29 52 C28 41 28 30 29 19 M28 51 C38 54 48 50 46 43 C45 37 37 36 30 36 C36 31 42 25 48 19"),
    ('™', "M3 69 C11 69 19 70 27 70 M15 69 C15 60 15 51 15 42 M34 42 C35 51 35 60 36 69 C40 63 43 57 46 51 C49 57 52 63 56 70 C57 60 57 51 58 42"),
    ('✓', "M5 30 C10 21 15 12 20 3 C30 26 41 48 54 68"),
    ('✔', "M5 30 C10 21 15 12 20 3 C30 26 41 48 54 68"),
    ('✗', "M7 62 C21 42 36 22 50 2 M48 64 C33 43 19 22 5 0"),
    ('✘', "M7 62 C21 42 36 22 50 2 M48 64 C33 43 19 22 5 0"),
    ('☐', "M7 2 C7 21 7 41 8 61 C27 62 47 62 66 61 C66 41 66 21 67 2 C47 1 27 1 5 2"),
    ('☑', "M7 2 C7 21 7 41 8 61 C27 62 47 62 66 61 C66 41 66 21 67 2 C47 1 27 1 5 2 M20 32 C25 25 29 18 33 11 C43 34 56 56 74 76"),
    ('★', "M15 1 C22 23 28 46 34 70 C40 46 47 23 54 1 C37 15 20 29 4 43 C25 43 45 43 65 44 C48 29 32 15 15 1"),
    ('♥', "M32 4 C18 18 3 33 5 50 C8 66 27 66 33 48 C39 66 58 65 61 49 C62 33 47 18 32 4"),
    ('½', "M4 56 C8 59 11 62 15 67 C15 56 15 46 15 35 M44 70 C34 46 23 22 13 -2 M36 24 C39 36 56 36 56 24 C55 15 45 8 37 1 C44 0 51 0 59 2"),
    ('¼', "M4 56 C8 59 11 62 15 67 C15 56 15 46 15 35 M44 70 C34 46 23 22 13 -2 M52 34 C47 26 41 18 36 11 C44 11 53 11 61 12 M55 21 C55 14 55 7 55 0"),
    ('¾', "M4 62 C8 70 21 69 21 60 C21 54 15 51 11 51 C18 52 23 48 22 43 C20 34 8 34 4 40 M48 70 C38 46 27 22 17 -2 M56 34 C51 26 45 18 40 11 C48 11 57 11 65 12 M59 21 C59 14 59 7 59 0"),
    ('¹', "M4 62 C7 64 10 67 13 70 C13 60 13 50 13 40"),
    ('²', "M4 62 C6 73 24 73 24 62 C23 54 13 47 5 40 C12 39 19 39 26 41"),
    ('³', "M5 66 C9 74 24 72 23 64 C22 58 16 56 12 56 C19 57 25 53 23 47 C21 38 8 38 4 45"),
    ('⁰', "M16 70 C6 71 2 62 4 53 C6 43 13 39 18 41 C27 45 27 66 13 70"),
    ('ª', "M22 60 C18 67 8 66 5 58 C3 48 11 43 17 49 C21 54 23 60 23 65 C22 56 23 48 28 47"),
    ('º', "M16 67 C5 68 3 51 12 48 C23 46 26 63 14 66"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_stays_inside_its_box_with_descenders_and_accents() {
        for text in ["gpjqy Sleeping fox", "ČŽÅ Ťž", "(g)", "Ť\nŽp"] {
            for size in [12.0, 44.0, 200.0] {
                for slant in [0.0, 14.0, -14.0] {
                    let l = letter_slanted(text, size, slant);
                    let margin = f64::from(l.pen) * 0.5;
                    let (lo, hi) = extent(&l).expect("ink");
                    assert!(
                        lo[0] >= margin - 1e-3 && lo[1] >= margin - 1e-3,
                        "{text} {lo:?}"
                    );
                    assert!(hi[0] + margin <= f64::from(l.width) + 1e-3, "{text} width");
                    assert!(
                        hi[1] + margin <= f64::from(l.height) + 1e-3,
                        "{text} height"
                    );
                    assert!(l.ascent > 0.0 && l.ascent < l.height, "{text} ascent");
                }
            }
        }
        // Descenders reach below the baseline and stay in the box.
        let g = letter_slanted("gp", 44.0, 0.0);
        let (_, hi) = extent(&g).expect("ink");
        assert!(
            hi[1] > f64::from(g.ascent) + 1.0,
            "descender {hi:?} base {}",
            g.ascent
        );
    }

    #[test]
    fn the_font_covers_what_it_should() {
        let mut wanted: String = (' '..='~').collect();
        wanted += "čćžšđČĆŽŠĐáéíóúàèìòùâêîôûäëïöüãñõåøæœßçğışłąęńśźżőűřěůďťľ";
        wanted += "ÁÉÍÓÚÀÈÌÒÙÂÊÎÔÛÄËÏÖÜÃÑÕÅØÆŒÇĞİŞŁĄĘŃŚŹŻŐŰŘĚŮĎŤĽ";
        wanted += "→←↑↓↔⇒–—…“”‘’„«»€£°·×÷±≤≥≠✓✗";
        let written = letter(&wanted, 20.0);
        assert_eq!(written.missing, Vec::<char>::new());
        for &(c, d) in GLYPHS.iter().chain(MARKS) {
            let g = Glyph::parse(d);
            assert!(!g.strokes.is_empty(), "{c}");
            assert!(
                g.x1 - g.x0 < 85.0 && g.top < 85.0 && g.bottom > -30.0,
                "{c}"
            );
        }
        let unknown = letter("漢🦊", 20.0);
        assert_eq!(unknown.missing, ['漢', '🦊']);
        assert!(!unknown.strokes.is_empty());
    }

    #[test]
    fn measurement_includes_all_written_ink() {
        for text in ["j", "Ágy", "Šumska životinja\nspava.", "\u{301}", "oo   "] {
            let l = letter(text, 100.0);
            let m = measure(text, 100.0);
            assert!(
                (m[0] - l.width).abs() < 0.01 && (m[1] - l.height).abs() < 0.01,
                "{text:?}: measured {m:?}, written {} x {}",
                l.width,
                l.height
            );
        }
    }

    #[test]
    fn tight_ink_bounds_include_curves_and_pen_but_not_whitespace() {
        assert_eq!(letter("  \n ", 48.0).ink_bounds(), None);
        for slant in [-25.0, 0.0, 25.0] {
            let l = letter_slanted(" Ágy\nj   ", 80.0, slant);
            let [x, y, w, h] = l.ink_bounds().unwrap();
            assert!(
                x >= -0.01 && y >= -0.01 && x + w <= l.width + 0.01 && y + h <= l.height + 0.01,
                "{slant}: {:?} in {} x {}",
                [x, y, w, h],
                l.width,
                l.height
            );
            for stroke in &l.strokes {
                let path = kurbo::BezPath::from_svg(&stroke.d).unwrap();
                let b = path.bounding_box();
                let r = f64::from(l.pen) / 2.0;
                assert!(b.x0 - r >= f64::from(x) - 0.001 && b.y0 - r >= f64::from(y) - 0.001);
                assert!(
                    b.x1 + r <= f64::from(x + w) + 0.001 && b.y1 + r <= f64::from(y + h) + 0.001
                );
            }
        }
    }

    #[test]
    fn lettering_is_measured_broken_and_repeatable() {
        let text = "Šumska životinja\nspava.";
        let written = letter(text, 24.0);
        assert_eq!(written, letter(text, 24.0));
        assert_eq!(written.lines.len(), 2);
        let [w, h] = measure(text, 24.0);
        // The box is the measured line box grown to take the descenders, accents and nib.
        assert!((w - written.width).abs() < 3.0);
        assert!(
            written.height >= h - 0.01 && written.height < h + 24.0 * 0.5,
            "{}",
            written.height
        );
        let points: Vec<[f32; 2]> = written
            .strokes
            .iter()
            .flat_map(|s| s.points.clone())
            .collect();
        for p in points {
            assert!(
                p[0] > -3.0 && p[0] < w + 3.0 && p[1] > -2.0 && p[1] < h,
                "{p:?}"
            );
        }
        assert!(written.strokes.iter().any(|s| s.line == 1));
        // Twice the size is twice the letters.
        assert!((measure(text, 48.0)[0] / w - 2.0).abs() < 1e-3);
        // Two of the same letter are not identical.
        let pair = letter("oo", 100.0);
        let shape =
            |i: usize| -> Vec<f32> { pair.strokes[i].points.iter().map(|p| p[1]).collect() };
        assert_ne!(shape(0), shape(1));
        // Combining marks and precomposed letters agree.
        assert_eq!(
            letter("c\u{30c}", 20.0).strokes.len(),
            letter("č", 20.0).strokes.len()
        );
    }

    #[test]
    fn spacing_is_kerned() {
        let w = |t: &str| measure(t, 100.0)[0];
        for t in ["AV", "AA", "To", "Tl", "T", "o", "l", "A", "V"] {
            println!("{t} {}", w(t));
        }
        assert!(w("AV") < w("AA") && w("To") < w("Tl"));
        assert!(w("a a") > w("aa") + 15.0);
        assert!(w("aa   ") > w("aa"));
    }

    #[test]
    fn wrapping_keeps_lines_within_the_width() {
        let text =
            "The quick brown fox jumps over the lazy dog\nDonaudampfschifffahrtsgesellschaft";
        let lines = wrap(text, 20.0, 120.0);
        assert!(lines.len() > 5);
        for line in &lines {
            assert!(measure(line, 20.0)[0] <= 124.0, "{line}");
        }
        let joined: String = lines.concat().replace(' ', "");
        assert_eq!(joined, text.replace([' ', '\n'], ""));
        assert_eq!(wrap("", 20.0, 100.0), [""]);
    }

    #[test]
    fn label_lines_keep_their_baseline_and_written_letters() {
        // Writing more never changes what is already written.
        let whole = label_line("Hello, Šibenik", 20.0);
        let start = label_line("Hello", 20.0);
        assert_eq!(whole.strokes[..start.strokes.len()], start.strokes[..]);
        // Every line sits on the same baseline, wherever its ink reaches.
        assert_eq!(
            label_line("ČŽ", 20.0).ascent,
            label_line("ace", 20.0).ascent
        );
        assert_eq!(label_line("one\ntwo", 20.0), label_line("one", 20.0));
        // Ink stays near the line: accents a little above it, descenders inside it.
        for text in ["gpjqy", "ČŽÅŤ", "(g)", "Ťž"] {
            let l = label_line(text, 100.0);
            let (lo, hi) = extent(&l).expect("ink");
            assert!(lo[1] > -12.0 && hi[1] < 128.0, "{text} {lo:?} {hi:?}");
        }
        // The width without writing is the width written, and scales with the size.
        for text in ["Payments", "a b c", "Ágy  ", ""] {
            let l = label_line(text, 40.0);
            assert!((advance(text, 40.0) - l.width).abs() < 1.0, "{text}");
        }
        assert!((advance("Payments", 80.0) / advance("Payments", 40.0) - 2.0).abs() < 1e-3);
        // Words and spaces add up to about the width of the line.
        let sum = advance("brown", 20.0) + space(20.0) + advance("fox", 20.0);
        assert!((sum - advance("brown fox", 20.0)).abs() < 2.0, "{sum}");
        assert!((pen(20.0) - letter("a", 20.0).pen).abs() < 1e-4);
    }

    #[test]
    fn hostile_text_is_bounded() {
        assert!(letter(&"x".repeat(100_000), 12.0).strokes.len() <= MAX_TEXT * 2);
        for text in ["", "\n\n", "\u{301}", "\0\u{7f}", " \u{301}"] {
            for size in [0.0, -1.0, f32::NAN, f32::INFINITY, 1e9] {
                let l = letter(text, size);
                assert!(l.width.is_finite() && l.height.is_finite());
            }
        }
        assert!(!wrap(&"word ".repeat(2_000), 12.0, f32::NAN).is_empty());
    }

    /// Each glyph's ink as (height band, lowest x, highest x) of its points, in writing order and
    /// with spaces left out. Written at size 100, so the units are glyph units.
    fn ink_bands(text: &str) -> Vec<Vec<(i32, f64, f64)>> {
        let written = letter(text, 100.0);
        let mut out: Vec<Vec<(i32, f64, f64)>> = Vec::new();
        for stroke in &written.strokes {
            if out.len() <= stroke.glyph {
                out.resize_with(stroke.glyph + 1, Vec::new);
            }
            for p in &stroke.points {
                let y = f64::from(written.ascent) - f64::from(p[1]);
                let band = ((y - BOTTOM) / BIN).floor() as i32;
                let x = f64::from(p[0]);
                match out[stroke.glyph].iter_mut().find(|e| e.0 == band) {
                    Some(e) => {
                        e.1 = e.1.min(x);
                        e.2 = e.2.max(x);
                    }
                    None => out[stroke.glyph].push((band, x, x)),
                }
            }
        }
        out
    }

    #[test]
    fn no_glyph_runs_over_earlier_ink_at_the_same_height() {
        // The jitter of a hand moves points by a unit or two.
        const TOLERANCE: f64 = 2.0;
        for text in ["1.4 m", "10.25 kg", "3.14", "a.b", "i.j", "1,5", "x: y"] {
            let bands = ink_bands(text);
            for j in 1..bands.len() {
                for i in 0..j {
                    for &(band, _, hi) in &bands[i] {
                        if let Some(&(_, lo, _)) = bands[j].iter().find(|e| e.0 == band) {
                            assert!(
                                lo >= hi - TOLERANCE,
                                "{text:?}: glyph {j} starts at {lo:.2}, under glyph {i} which \
                                 ends at {hi:.2} in band {band}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_digit_after_a_mark_starts_right_of_the_mark() {
        for text in ["1.4 m", "10.25 kg", "3.14", "a.b", "i.j", "1,5", "x: y"] {
            let chars: Vec<char> = text.chars().filter(|&c| c != ' ').collect();
            let bands = ink_bands(text);
            // The whole of the next glyph's ink starts right of the whole of the mark's ink.
            let extent = |glyph: &[(i32, f64, f64)]| {
                glyph
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), e| {
                        (lo.min(e.1), hi.max(e.2))
                    })
            };
            for k in 0..chars.len() - 1 {
                if !matches!(chars[k], '.' | ',' | ':') {
                    continue;
                }
                let (_, mark_end) = extent(&bands[k]);
                let (next_start, _) = extent(&bands[k + 1]);
                assert!(
                    next_start > mark_end,
                    "{text:?}: {} starts at {next_start:.2}, the mark {} ends at {mark_end:.2}",
                    chars[k + 1],
                    chars[k]
                );
            }
        }
    }

    #[test]
    fn ordinary_words_keep_their_width_and_typed_letters_stay_put() {
        // Widths at size 100 before a glyph was kerned against all the ink on its line, not just
        // the glyph before it: they moved by well under a per cent.
        for (text, before) in [
            ("Hamburgefonstiv", 674.677),
            ("Fox den", 301.576),
            ("Payments", 367.700),
        ] {
            let now = f64::from(advance(text, 100.0));
            assert!(
                (now - before).abs() / before < 0.05,
                "{text}: {now:.3} was {before:.3}"
            );
        }
        // Writing one character at a time, the letters already written never move.
        let whole = label_line("1.4 m, 10.25 kg", 20.0);
        let mut typed = String::new();
        for c in "1.4 m, 10.25 kg".chars() {
            typed.push(c);
            let part = label_line(&typed, 20.0);
            assert_eq!(
                whole.strokes[..part.strokes.len()],
                part.strokes[..],
                "{typed:?}"
            );
            assert!(
                (advance(&typed, 20.0) - part.width).abs() < 1.0,
                "{typed:?}"
            );
        }
    }
}
