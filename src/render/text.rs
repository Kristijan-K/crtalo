//! Text that breaks in the same places at every zoom.
//!
//! Lines are broken here, in world units, and each is drawn unwrapped at the zoomed size. Letting
//! the layout wrap instead would reflow text as you zoom.
use crate::geometry::{self, Point};
use crate::ink::letter;
use crate::scene::{Align, Element, Font};
use rune::tok::{Family, TextStyle};
use rune::{Color, El, LineCap, Shape, canvas, col, el, text};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub const LINE: f32 = 1.3;
const MIN_SIZE: f32 = 9.0;
const MAX_LINES: usize = 1_000;
/// Never ask the text shaper to process an arbitrarily large single field.
const MAX_WRAP_CHARS: usize = 8_192;
const MAX_WIDTH_CACHE_BYTES: usize = 2 * 1024 * 1024;
/// Hand-lettered lines kept written, at most, and the points they may hold between them.
const MAX_HAND_LINES: usize = 2_048;
const MAX_HAND_POINTS: usize = 2_000_000;
/// The size lines are written at in the cache; every other size is the same letters scaled.
const HAND_SIZE: f32 = 100.0;
const SERIF: &str = "Noto Serif, Source Serif 4, Liberation Serif, DejaVu Serif, Georgia";

/// Lines broken to a width, and whether any text was left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub lines: Vec<String>,
    pub cut: bool,
    /// A word had to be split to fit.
    pub split: bool,
}

/// The weight a label is set in: bold when the element's style asks for it.
pub fn weight(e: &Element, base: f32) -> f32 {
    if e.style.bold { base.max(700.0) } else { base }
}

/// Whether a label is italic, from the element's style.
pub fn italic(e: &Element) -> bool {
    e.style.italic
}

/// How a run of text looks, independent of zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Type {
    pub font: Font,
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
}

impl Type {
    /// `size * zoom` points with the metrics of `size`, so widths scale exactly.
    ///
    /// The hand font has no typeface: [`lines`] writes it with the pen. Text that must be a text
    /// node (a table cell, a card) reads as sans in it.
    pub fn at(self, zoom: f32) -> TextStyle {
        let family = match self.font {
            Font::Sans | Font::Hand => Family::Sans,
            Font::Mono => Family::Mono,
            Font::Serif => Family::Named(SERIF),
        };
        let style = TextStyle::new(self.size * zoom, self.weight)
            .family(family)
            .lh(self.size * LINE * zoom)
            .optical_size(self.size);
        if self.italic { style.italic() } else { style }
    }
}

#[derive(Default)]
struct WidthCache {
    entries: HashMap<(String, u32, u32, u8, bool), f32>,
    bytes: usize,
}
thread_local! {
    static WIDTHS: RefCell<WidthCache> = RefCell::default();
}

/// The width of one line in world units.
pub fn advance(line: &str, look: Type) -> f32 {
    if line.is_empty() {
        return 0.0;
    }
    let key = (
        line.to_owned(),
        look.size.to_bits(),
        look.weight.to_bits(),
        look.font as u8,
        look.italic,
    );
    WIDTHS.with_borrow_mut(|cache| {
        if let Some(width) = cache.entries.get(&key) {
            return *width;
        }
        let cost = line.len() + 64;
        if cache.entries.len() >= 8_192 || cache.bytes.saturating_add(cost) > MAX_WIDTH_CACHE_BYTES
        {
            cache.entries.clear();
            cache.bytes = 0;
        }
        let width = match look.font {
            Font::Hand => letter::advance(line, look.size),
            _ => rune::text::advance(line, look.at(1.0)),
        };
        if cost <= MAX_WIDTH_CACHE_BYTES {
            cache.bytes += cost;
            cache.entries.insert(key, width);
        }
        width
    })
}

/// Break text into lines no wider than `width`, at most `limit` of them. The last is ended with
/// an ellipsis when text remains.
pub fn wrap(content: &str, look: Type, width: f32, limit: usize) -> Lines {
    let end = content.char_indices().nth(MAX_WRAP_CHARS).map(|(i, _)| i);
    let truncated = end.is_some();
    let content = end.map_or(content, |i| &content[..i]);
    let limit = limit.clamp(1, MAX_LINES);
    let width = width.max(0.0);
    let space = match look.font {
        // Written letters are kerned across a space, so a space is worth more than its own width.
        Font::Hand => letter::space(look.size),
        _ => advance(" ", look),
    };
    let mut out = Lines::default();
    'text: for paragraph in content.split('\n') {
        let paragraph = paragraph.trim_end_matches('\r').replace('\t', "    ");
        let indent = paragraph.len() - paragraph.trim_start_matches(' ').len();
        let mut line = paragraph[..indent].to_owned();
        let mut used = space * indent as f32;
        let mut empty = true;
        for word in paragraph[indent..].split(' ') {
            if out.lines.len() >= limit {
                out.cut = true;
                break 'text;
            }
            let size = advance(word, look);
            let gap = if empty { 0.0 } else { space };
            if used + gap + size <= width + 0.01 {
                if !empty {
                    line.push(' ');
                }
                line.push_str(word);
                used += gap + size;
                empty = false;
                continue;
            }
            if !empty {
                out.lines.push(std::mem::take(&mut line));
            } else {
                line.clear();
            }
            used = 0.0;
            empty = true;
            let mut rest = word;
            // A word wider than a whole line breaks inside.
            while advance(rest, look) > width && rest.chars().nth(1).is_some() {
                if out.lines.len() >= limit {
                    out.cut = true;
                    break 'text;
                }
                let cut = prefix(rest, look, width);
                out.lines.push(rest[..cut].to_owned());
                out.split = true;
                rest = &rest[cut..];
            }
            if !rest.is_empty() {
                line.push_str(rest);
                used = advance(rest, look);
                empty = false;
            }
        }
        if out.lines.len() >= limit {
            out.cut = true;
            break;
        }
        out.lines.push(line);
    }
    out.cut |= truncated;
    if out.cut
        && let Some(last) = out.lines.last_mut()
    {
        let room = (width - advance("…", look)).max(0.0);
        if advance(last, look) > room {
            let cut = prefix(last, look, room);
            last.truncate(cut);
        }
        last.push('…');
    }
    out
}

/// The byte length of the longest start of `line` that fits, at least one character.
fn prefix(line: &str, look: Type, width: f32) -> usize {
    let ends: Vec<usize> = line
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .take(4_000)
        .collect();
    let fits = ends.partition_point(|&end| advance(&line[..end], look) <= width);
    ends.get(fits.saturating_sub(1))
        .copied()
        .unwrap_or(line.len())
}

/// Text placed in a box, in world units relative to the box.
pub struct Placed {
    pub lines: Vec<String>,
    pub look: Type,
    pub at: Point,
    pub width: f32,
    pub align: Align,
}

impl Placed {
    pub fn height(&self) -> f32 {
        self.lines.len() as f32 * self.look.size * LINE
    }

    pub fn el(&self, zoom: f32, color: Color, offset: Point) -> El {
        lines(&self.lines, self.look, color, self.align, self.width, zoom).absolute(
            (offset[0] + self.at[0]) * zoom,
            (offset[1] + self.at[1]) * zoom,
        )
    }
}

/// Zoom below which tiny projected text switches to horizontal greeking bars.
pub const GREEK_ZOOM: f32 = 0.45;
/// Projected font size (in screen points) below which zoomed-out text switches to greeking bars.
pub const GREEK_POINTS: f32 = 5.0;
/// Alpha multiplier for greeking bars so they read as muted text lines rather than solid blocks.
pub const GREEK_ALPHA: f32 = 0.36;

/// Whether text at `size` world units and `zoom` is too tiny to read and should render as
/// lightweight horizontal greeking bars instead of Parley text nodes.
pub fn should_greek(size: f32, zoom: f32) -> bool {
    zoom.is_finite()
        && size.is_finite()
        && zoom > 0.0
        && zoom < GREEK_ZOOM
        && size * zoom < GREEK_POINTS
}

/// Whether text of this many points is worth drawing: smaller is unreadable and slow to shape,
/// larger than any window only fills memory.
pub fn drawable(points: f32) -> bool {
    (1.5..=1_600.0).contains(&points)
}

/// Lines one under another in a column `width` world units wide.
pub fn lines(
    content: &[String],
    look: Type,
    color: Color,
    align: Align,
    width: f32,
    zoom: f32,
) -> El {
    if should_greek(look.size, zoom) {
        return greek_lines(content, look.size, color, align, width, zoom);
    }
    if look.font == Font::Hand {
        return written(content, look, color, align, width, zoom);
    }
    let style = look.at(zoom);
    let height = look.size * LINE * zoom;
    let mut column = col().w(width * zoom);
    if !drawable(look.size * zoom) {
        return column;
    }
    column = match align {
        Align::Center => column.items_center(),
        Align::Left => column.items_start(),
        Align::Right => column.items_end(),
    };
    for line in content {
        column = column.child(
            el().h(height)
                .child(text(line.clone()).font(style).color(color)),
        );
    }
    column
}

/// Cheap horizontal greeking bars standing in for unreadable zoomed-out text lines, inside a single
/// `canvas(...).pixel_snap(false)` with zero Parley layout or glyph nodes.
fn greek_lines(
    content: &[String],
    size: f32,
    color: Color,
    align: Align,
    width: f32,
    zoom: f32,
) -> El {
    let w = (width * zoom).max(0.0);
    let line_h = (size * LINE * zoom).max(0.0);
    let h = content.len() as f32 * line_h;
    if !w.is_finite()
        || !h.is_finite()
        || w < 1.0
        || h < 0.5
        || color.a <= 0.0
        || content.is_empty()
    {
        return el().size(w.clamp(0.0, 1e6), h.clamp(0.0, 1e6));
    }
    let bar_h = (size * zoom * 0.55).clamp(0.8, (line_h * 0.72).max(0.8));
    let bar_color = color.alpha((color.a * GREEK_ALPHA).clamp(0.0, 1.0));
    let mut shape = Shape::new();
    for (i, line) in content.iter().take(64).enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let est = (trimmed.chars().count() as f32 * size * 0.52).min(width);
        let bar_w = (est * zoom).clamp(2.0_f32.min(w), w);
        let x = match align {
            Align::Left => 0.0,
            Align::Center => ((w - bar_w) * 0.5).max(0.0),
            Align::Right => (w - bar_w).max(0.0),
        };
        let y = i as f32 * line_h + (line_h - bar_h) * 0.5;
        shape = shape.rect([x, y, bar_w, bar_h], bar_color);
    }
    if shape.is_empty() {
        return el().size(w, h);
    }
    canvas(shape).size(w, h).pixel_snap(false)
}

/// Fast-path zoomed-out greeking for an element's box label (`text`, `sticky`, shapes, UI cards,
/// database cards), skipping `place` / `wrap` / Parley advance calls completely.
pub fn greek_in_box(e: &Element, color: Color, zoom: f32) -> Option<El> {
    let content = e.label.as_deref().filter(|t| !t.trim().is_empty())?;
    if color.a <= 0.0 || !e.w.is_finite() || !e.h.is_finite() || e.w <= 0.0 || e.h <= 0.0 {
        return None;
    }
    let w = e.w * zoom;
    let h = e.h * zoom;
    if !w.is_finite() || !h.is_finite() || w < 2.0 || h < 1.0 {
        return None;
    }
    let size = geometry::font_size(e).max(1.0);
    let (pad_x, pad_y) = match e.kind.as_str() {
        "text" => (0.0, 0.0),
        "sticky" => {
            let p = (e.w.min(e.h) * 0.1).min(14.0);
            (p, p)
        }
        "ellipse" => (e.w * 0.16, e.h * 0.16),
        "diamond" => (e.w * 0.24, e.h * 0.24),
        "triangle" => (e.w * 0.26, e.h * 0.26),
        _ => ((e.w * 0.1).min(8.0), (e.h * 0.1).min(4.0)),
    };
    let avail_w = (e.w - pad_x * 2.0).max(0.0);
    let avail_h = (e.h - pad_y * 2.0).max(0.0);
    if avail_w * zoom < 1.5 || avail_h * zoom < 0.8 {
        return None;
    }
    let line_world = size * LINE;
    let max_lines = ((avail_h / line_world).floor() as usize).clamp(1, 24);
    let char_w = (size * 0.52).max(1.0);
    let chars_per_line = (avail_w / char_w).max(1.0);
    let mut line_widths: Vec<f32> = Vec::with_capacity(max_lines.min(8));
    for para in content.split('\n') {
        if line_widths.len() >= max_lines {
            break;
        }
        let trimmed = para.trim();
        if trimmed.is_empty() {
            line_widths.push(0.0);
            continue;
        }
        let chars = trimmed.chars().count() as f32;
        let rows = ((chars / chars_per_line).ceil() as usize).max(1);
        for r in 0..rows {
            if line_widths.len() >= max_lines {
                break;
            }
            let frac = if r + 1 < rows {
                0.92
            } else {
                let rem = chars - r as f32 * chars_per_line;
                (rem / chars_per_line).clamp(0.18, 0.96)
            };
            line_widths.push(avail_w * frac);
        }
    }
    if line_widths.iter().all(|&lw| lw <= 0.0) {
        return None;
    }
    let block_h = line_widths.len() as f32 * line_world;
    let top_world = ((e.h - block_h) * 0.5).max(pad_y);
    let line_h = line_world * zoom;
    let bar_h = (size * zoom * 0.55).clamp(0.8, (line_h * 0.72).max(0.8));
    let bar_color = color.alpha((color.a * GREEK_ALPHA).clamp(0.0, 1.0));
    let align = geometry::align(e);
    let avail_px = avail_w * zoom;
    let pad_x_px = pad_x * zoom;
    let mut shape = Shape::new();
    for (i, lw_world) in line_widths.into_iter().enumerate() {
        if lw_world <= 0.0 {
            continue;
        }
        let bar_w = (lw_world * zoom).clamp(2.0_f32.min(avail_px), avail_px);
        let x = pad_x_px
            + match align {
                Align::Left => 0.0,
                Align::Center => ((avail_px - bar_w) * 0.5).max(0.0),
                Align::Right => (avail_px - bar_w).max(0.0),
            };
        let y = (top_world * zoom) + i as f32 * line_h + (line_h - bar_h) * 0.5;
        if y + bar_h > h {
            break;
        }
        shape = shape.rect([x, y, bar_w, bar_h], bar_color);
    }
    (!shape.is_empty()).then(|| canvas(shape).size(w.max(1.0), h.max(1.0)).pixel_snap(false))
}

/// Fast-path zoomed-out greeking for a single-line title (frames, lanes), skipping `wrap`.
pub fn greek_single_line(
    content: &str,
    size: f32,
    width: f32,
    color: Color,
    align: Align,
    zoom: f32,
) -> Option<El> {
    let trimmed = content.trim();
    if trimmed.is_empty() || color.a <= 0.0 {
        return None;
    }
    let w = width * zoom;
    let line_h = size * LINE * zoom;
    if !w.is_finite() || !line_h.is_finite() || w < 1.5 || line_h < 0.8 {
        return None;
    }
    let bar_h = (size * zoom * 0.55).clamp(0.8, (line_h * 0.72).max(0.8));
    let est = (trimmed.chars().count() as f32 * size * 0.52).min(width);
    let bar_w = (est * zoom).clamp(2.0_f32.min(w), w);
    let x = match align {
        Align::Left => 0.0,
        Align::Center => ((w - bar_w) * 0.5).max(0.0),
        Align::Right => (w - bar_w).max(0.0),
    };
    let y = (line_h - bar_h) * 0.5;
    let bar_color = color.alpha((color.a * GREEK_ALPHA).clamp(0.0, 1.0));
    let shape = Shape::new().rect([x, y, bar_w, bar_h], bar_color);
    Some(canvas(shape).size(w, line_h).pixel_snap(false))
}

/// One written line: its pen paths.
type Strokes = Rc<Vec<Vec<Point>>>;

thread_local! {
    /// Lines written in the hand font at [`HAND_SIZE`] by their text, and the points they hold.
    static HANDS: RefCell<(HashMap<String, Strokes>, usize)> = RefCell::default();
}

/// The pen paths of one line written at [`HAND_SIZE`], top left at the origin.
fn hand_line(line: &str) -> Strokes {
    HANDS.with_borrow_mut(|(cache, points)| {
        if let Some(found) = cache.get(line) {
            return found.clone();
        }
        let strokes: Vec<Vec<Point>> = letter::label_line(line, HAND_SIZE)
            .strokes
            .into_iter()
            .map(|s| s.points)
            .collect();
        let cost = strokes.iter().map(Vec::len).sum::<usize>() + 1;
        if cache.len() >= MAX_HAND_LINES || points.saturating_add(cost) > MAX_HAND_POINTS {
            cache.clear();
            *points = 0;
        }
        let strokes = Rc::new(strokes);
        if cost <= MAX_HAND_POINTS {
            *points += cost;
            cache.insert(line.to_owned(), strokes.clone());
        }
        strokes
    })
}

/// The pen that writes a hand-lettered label: the hand's own nib for the size, a little bolder
/// for the heavier weights labels are set in, as the typeset text is.
pub fn hand_pen(look: Type) -> f32 {
    letter::pen(look.size) * (look.weight / 450.0).clamp(0.8, 1.6)
}

/// Lines in the hand font as pen paths, placed as [`lines`] places typeset lines: one under
/// another in a column `width` wide, each aligned in it and on the middle of its line height.
/// In world units from the column's top left.
pub fn hand_paths(content: &[String], look: Type, align: Align, width: f32) -> Vec<Vec<Point>> {
    let scale = look.size / HAND_SIZE;
    let line_height = look.size * LINE;
    // The written line is a little shorter than a typeset one: centre it in the line height.
    let drop = (line_height - letter::line_height(look.size)) / 2.0;
    let mut out = Vec::new();
    for (number, line) in content.iter().enumerate() {
        let used = advance(line, look);
        let left = match align {
            Align::Left => 0.0,
            Align::Center => (width - used) / 2.0,
            Align::Right => width - used,
        };
        let top = number as f32 * line_height + drop;
        let slant = if look.italic { look.size * 0.22 } else { 0.0 };
        for stroke in hand_line(line).iter() {
            out.push(
                stroke
                    .iter()
                    .map(|p| {
                        let y = p[1] * scale;
                        let lean = slant * (1.0 - (y / look.size).clamp(0.0, 1.0));
                        [left + p[0] * scale + lean, top + y]
                    })
                    .collect(),
            );
        }
    }
    out
}

/// [`lines`] for the hand font: the lines written with the pen. The ink of accents, descenders
/// and the nib may reach a little past the column, so the drawing is that much larger.
fn written(
    content: &[String],
    look: Type,
    color: Color,
    align: Align,
    width: f32,
    zoom: f32,
) -> El {
    let (w, h) = (width * zoom, content.len() as f32 * look.size * LINE * zoom);
    let column = el().w(w).h(h);
    if !drawable(look.size * zoom) || w <= 0.0 || h <= 0.0 || color.a <= 0.0 {
        return column;
    }
    let pad = look.size * 0.5 * zoom;
    let pen = (hand_pen(look) * zoom).max(0.5);
    let mut shape = Shape::new().view_box(w + pad * 2.0, h + pad * 2.0);
    for path in hand_paths(content, look, align, width) {
        let points: Vec<Point> = path
            .iter()
            .map(|p| [pad + p[0] * zoom, pad + p[1] * zoom])
            .collect();
        shape = shape.stroke_with(points, false, pen, LineCap::Round, color);
    }
    column.child(
        canvas(shape)
            .size(w + pad * 2.0, h + pad * 2.0)
            .absolute(-pad, -pad),
    )
}

/// The usable width of a shape for a text block `height` tall in its middle.
fn room(kind: &str, w: f32, h: f32, height: f32) -> f32 {
    let share = (height / h.max(0.01)).min(1.0);
    match kind {
        "ellipse" => w * (1.0 - share * share).sqrt() - 4.0,
        "diamond" => w * (1.0 - share) - 2.0,
        "triangle" => w * (0.66 - share * 0.5).max(0.0) - 4.0,
        _ => w - (w * 0.1).min(8.0) * 2.0,
    }
}

/// Fit text in a box: as large as its size allows, then smaller, then cut with an ellipsis.
fn fit(
    content: &str,
    mut look: Type,
    fixed: bool,
    height: f32,
    room: impl Fn(f32) -> f32,
) -> Option<(Lines, Type, f32)> {
    loop {
        let line = look.size * LINE;
        if height < line {
            if fixed || look.size <= MIN_SIZE {
                return None;
            }
            look.size = (look.size - 1.0).max(MIN_SIZE);
            continue;
        }
        let most = ((height / line).floor() as usize).clamp(1, MAX_LINES);
        // Wide shapes narrow with every line, so try few lines first.
        let mut best = None;
        let mut n = 1;
        while n <= most {
            let width = room(n as f32 * line);
            if width < look.size {
                break;
            }
            let wrapped = wrap(content, look, width, n);
            let fits = !wrapped.cut && !wrapped.split;
            best = Some((wrapped, width));
            if fits {
                let (lines, width) = best.expect("just set");
                return Some((lines, look, width));
            }
            n += if n < 12 { 1 } else { n / 4 };
        }
        if fixed || look.size <= MIN_SIZE {
            let (lines, width) = match best {
                Some(best) => best,
                None => {
                    let width = room(line);
                    if width <= 0.0 {
                        return None;
                    }
                    (wrap(content, look, width, 1), width)
                }
            };
            return Some((lines, look, width));
        }
        look.size = (look.size - 1.0).max(MIN_SIZE);
    }
}

/// The label of a shape, sticky, frame-like box or text element.
pub fn place(e: &Element) -> Option<Placed> {
    let content = e.label.as_deref().filter(|t| !t.trim().is_empty())?;
    place_text(e, content)
}

/// World-space `[left, top, right, bottom]` of the visible glyph block for a `"text"`
/// element (respecting font, wrapping, line height, horizontal alignment, and rotation).
/// Falls back to the stored element box when `e.kind != "text"` or the label is empty.
pub fn visual_bounds(e: &Element) -> [f32; 4] {
    let fallback = [e.x, e.y, e.x + e.w, e.y + e.h];
    if e.kind != "text" {
        return fallback;
    }
    let Some(placed) = place(e) else {
        return fallback;
    };
    let ink_w = placed
        .lines
        .iter()
        .map(|l| advance(l, placed.look))
        .fold(0.0_f32, f32::max)
        .min(placed.width)
        .max(1.0);
    let ink_h = (placed.lines.len().max(1) as f32 * placed.look.size * LINE).max(1.0);
    let local_x = placed.at[0]
        + match placed.align {
            Align::Left => 0.0,
            Align::Center => (placed.width - ink_w) / 2.0,
            Align::Right => placed.width - ink_w,
        };
    let local_y = placed.at[1];
    let left = e.x + local_x;
    let top = e.y + local_y;
    let right = left + ink_w;
    let bottom = top + ink_h;
    if e.rotation == 0.0 {
        return [left, top, right, bottom];
    }
    let about = geometry::centre(e);
    let corners = [
        geometry::rotate([left, top], about, e.rotation),
        geometry::rotate([right, top], about, e.rotation),
        geometry::rotate([right, bottom], about, e.rotation),
        geometry::rotate([left, bottom], about, e.rotation),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for [x, y] in corners {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    [min_x, min_y, max_x, max_y]
}

const NEW_TEXT_PAD_X: f32 = 16.0;
const NEW_TEXT_PAD_Y: f32 = 8.0;
const NEW_TEXT_MIN_W: f32 = 28.0;
const NEW_TEXT_MIN_H: f32 = 24.0;
const NEW_TEXT_MAX_UNWRAPPED_W: f32 = 480.0;

/// Sizes a newly created `"text"` element snugly around its typed content while
/// preserving its visual anchor point (`Align::Left` keeps left edge, `Center`
/// keeps horizontal centre, `Right` keeps right edge; vertical centre stays fixed).
pub fn fit_new_text_box(e: &mut Element) {
    if e.kind != "text" {
        return;
    }
    let Some(content) = e.label.as_deref().filter(|t| !t.trim().is_empty()) else {
        return;
    };
    let look = Type {
        font: geometry::font(e),
        size: geometry::font_size(e),
        weight: weight(e, 550.0),
        italic: italic(e),
    };
    let line_h = (look.size * LINE).max(1.0);
    let align = geometry::align(e);

    let mut widest_line: f32 = 0.0;
    let mut widest_word: f32 = 0.0;
    for paragraph in content.split('\n') {
        let paragraph = paragraph.trim_end_matches('\r').replace('\t', "    ");
        widest_line = widest_line.max(advance(&paragraph, look));
        for word in paragraph.split(' ') {
            if !word.is_empty() {
                widest_word = widest_word.max(advance(word, look));
            }
        }
    }

    let desired_w = widest_line.min(NEW_TEXT_MAX_UNWRAPPED_W);
    let min_w = if widest_word.is_finite() {
        (widest_word + 2.0).ceil().min(1_000_000.0)
    } else {
        0.0
    };
    let new_w = ((desired_w + NEW_TEXT_PAD_X).ceil())
        .max(min_w)
        .max(NEW_TEXT_MIN_W)
        .min(1_000_000.0);

    let wrapped = wrap(content, look, new_w, MAX_LINES);
    let line_count = wrapped.lines.len().max(1);

    let mut new_h = (line_count as f32 * line_h + NEW_TEXT_PAD_Y)
        .ceil()
        .max(NEW_TEXT_MIN_H)
        .min(1_000_000.0);
    while (new_h / line_h).floor() < line_count as f32 && new_h < 1_000_000.0 {
        new_h += 1.0;
    }

    let dw = new_w - e.w;
    e.x -= match align {
        Align::Left => 0.0,
        Align::Center => dw / 2.0,
        Align::Right => dw,
    };
    e.y -= (new_h - e.h) / 2.0;
    e.w = new_w;
    e.h = new_h;
}

/// Expands a `"text"` element's box when needed so its label stays visible after a font, size or
/// text change. Never shrinks the box below its current dimensions.
pub fn fit_text_box(e: &mut Element) {
    if e.kind != "text" {
        return;
    }
    let look = Type {
        font: geometry::font(e),
        size: geometry::font_size(e),
        weight: weight(e, 550.0),
        italic: italic(e),
    };
    let line_h = (look.size * LINE).max(1.0);
    let align = geometry::align(e);
    let old_w = if e.w.is_finite() { e.w.max(0.0) } else { 0.0 };
    let old_h = if e.h.is_finite() { e.h.max(0.0) } else { 0.0 };

    let (needed_w, line_count) = match e.label.as_deref().filter(|t| !t.trim().is_empty()) {
        Some(content) => {
            let mut widest_word: f32 = 0.0;
            for paragraph in content.split('\n') {
                let paragraph = paragraph.trim_end_matches('\r').replace('\t', "    ");
                for word in paragraph.split(' ') {
                    if !word.is_empty() {
                        widest_word = widest_word.max(advance(word, look));
                    }
                }
            }
            let min_w = if widest_word.is_finite() {
                (widest_word + 2.0).ceil().min(1_000_000.0)
            } else {
                0.0
            };
            let target_w = old_w.max(min_w);
            let wrapped = wrap(content, look, target_w, MAX_LINES);
            (target_w, wrapped.lines.len().max(1))
        }
        None => (old_w, 1),
    };

    let raw_h = (line_count as f32 * line_h + 0.01).ceil();
    let mut needed_h = if raw_h.is_finite() {
        old_h.max(raw_h).min(1_000_000.0)
    } else {
        old_h
    };
    while (needed_h / line_h).floor() < line_count as f32 && needed_h < 1_000_000.0 {
        needed_h += 1.0;
    }

    let dw = (needed_w - old_w).max(0.0);
    let dh = (needed_h - old_h).max(0.0);
    if dw > 0.0 {
        e.w = needed_w;
        e.x -= match align {
            Align::Left => 0.0,
            Align::Center => dw / 2.0,
            Align::Right => dw,
        };
    }
    if dh > 0.0 {
        e.h = needed_h;
        e.y -= dh / 2.0;
    }
}

/// The box height a label needs to show in full, or `None` when it already shows in full (or has no
/// label). A `text` box is grown by `fit_text_box` when it is made, so for it this is the height
/// its words need. For other shapes it is the height at the font size they were given, with their
/// own inset: a label that only fits by shrinking does not count.
pub fn height_needed(e: &Element) -> Option<f32> {
    let content = e.label.as_deref().filter(|t| !t.trim().is_empty())?;
    let size = geometry::font_size(e);
    let placed = place(e);
    // A text box always draws its first line now, so its height is measured from its words.
    if let Some(p) = placed.as_ref().filter(|_| e.kind != "text") {
        let whole = wrap(content, p.look, p.width, MAX_LINES).lines.len();
        if p.lines.len() >= whole {
            return None;
        }
    }
    let look = Type {
        font: geometry::font(e),
        size,
        weight: weight(e, if e.kind == "sticky" { 450.0 } else { 550.0 }),
        italic: italic(e),
    };
    let width = placed.as_ref().map_or(e.w, |p| p.width);
    let lines = wrap(content, look, width, MAX_LINES).lines.len().max(1) as f32;
    let words = lines * size * LINE;
    let needed = match e.kind.as_str() {
        "text" => words,
        "sticky" => words + 2.0 * (e.w.min(words + 28.0) * 0.1).min(14.0),
        _ => words + 8.0,
    };
    let needed = needed.ceil();
    (needed.is_finite() && needed > e.h + 0.5).then_some(needed)
}

/// `content` set as the label of `e`, with the font, size, weight, align and wrap width that
/// `place` gives `e`. An inline editor shows the live text with this, so the text it covers is
/// the text the canvas draws once it is saved. Empty text is one blank line, where the first line
/// of a label will go.
pub fn place_text(e: &Element, content: &str) -> Option<Placed> {
    let look = Type {
        font: geometry::font(e),
        size: geometry::font_size(e),
        weight: weight(e, if e.kind == "sticky" { 450.0 } else { 550.0 }),
        italic: italic(e),
    };
    let align = geometry::align(e);
    if e.kind == "text" {
        // A box shorter than one line still shows its first line, hanging below the box, rather than
        // losing the words: a text box is grown to its words when it is made (see `fit_text_box`).
        let limit = ((e.h / (look.size * LINE)).floor() as usize).max(1);
        if e.w <= 0.0 {
            return None;
        }
        let wrapped = wrap(content, look, e.w, limit);
        let height = wrapped.lines.len() as f32 * look.size * LINE;
        return Some(Placed {
            lines: wrapped.lines,
            look,
            at: [0.0, ((e.h - height) / 2.0).max(0.0)],
            width: e.w,
            align,
        });
    }
    let fixed = e.style.font_size.is_some();
    if e.kind == "sticky" {
        let pad = (e.w.min(e.h) * 0.1).min(14.0);
        let width = (e.w - pad * 2.0).max(1.0);
        let (wrapped, look, _) = fit(content, look, fixed, e.h - pad * 2.0, |_| width)?;
        // The block is centred both ways: its lines are centred in the inset width by the
        // default align, and it sits in the middle of the note.
        let height = wrapped.lines.len() as f32 * look.size * LINE;
        return Some(Placed {
            lines: wrapped.lines,
            look,
            at: [pad, ((e.h - height) / 2.0).max(pad)],
            width,
            align,
        });
    }
    let (w, h) = (e.w, e.h);
    let inner = h - (h * 0.1).min(4.0) * 2.0;
    let (wrapped, look, width) = fit(content, look, fixed, inner, |t| room(&e.kind, w, h, t))?;
    let height = wrapped.lines.len() as f32 * look.size * LINE;
    let y = if e.kind == "triangle" {
        let pad = (h * 0.1).min(4.0);
        let max_y = (h - height - pad).max(0.0);
        let min_y = (h * 0.25).min(max_y);
        (h * 0.66 - height / 2.0).clamp(min_y, max_y)
    } else {
        (h - height) / 2.0
    };
    Some(Placed {
        lines: wrapped.lines,
        look,
        at: [(w - width) / 2.0, y],
        width,
        align,
    })
}

/// A connector's label, centred on `middle` in world coordinates.
pub fn place_on_line(e: &Element, middle: Point) -> Option<Placed> {
    let content = e.label.as_deref().filter(|t| !t.trim().is_empty())?;
    place_on_line_text(e, content, middle)
}

/// `content` set on a connector's line, centred on `middle`, as `place_on_line` sets the label.
pub fn place_on_line_text(e: &Element, content: &str, middle: Point) -> Option<Placed> {
    let look = Type {
        font: geometry::font(e),
        size: e.style.font_size.unwrap_or(13.0),
        weight: weight(e, 500.0),
        italic: italic(e),
    };
    let wrapped = wrap(content, look, 180.0_f32.max(look.size * 8.0), 8);
    let width = wrapped
        .lines
        .iter()
        .map(|l| advance(l, look))
        .fold(1.0, f32::max)
        .ceil();
    let height = wrapped.lines.len() as f32 * look.size * LINE;
    Some(Placed {
        lines: wrapped.lines,
        look,
        at: [middle[0] - width / 2.0, middle[1] - height / 2.0],
        width,
        align: geometry::align(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Type = Type {
        font: Font::Sans,
        size: 14.0,
        weight: 550.0,
        italic: false,
    };

    fn widest(lines: &[String], look: Type) -> f32 {
        lines.iter().map(|l| advance(l, look)).fold(0.0, f32::max)
    }

    #[test]
    fn wrapping_never_exceeds_the_width_and_keeps_every_word() {
        let content = "The quick brown fox jumps over the lazy dog\n\nand_a_really_long_identifier_that_cannot_fit";
        let wrapped = wrap(content, LOOK, 90.0, 100);
        assert!(widest(&wrapped.lines, LOOK) <= 90.5);
        assert!(wrapped.split && !wrapped.cut);
        let joined: String = wrapped.lines.concat().replace(' ', "");
        assert_eq!(joined, content.replace([' ', '\n'], ""));
        let short = wrap(content, LOOK, 90.0, 2);
        assert!(short.cut && short.lines.len() == 2 && short.lines[1].ends_with('…'));
        assert!(widest(&short.lines, LOOK) <= 90.5);
        assert_eq!(wrap("", LOOK, 50.0, 3).lines, [""]);
    }

    #[test]
    fn labels_stay_inside_their_shape() {
        for kind in ["rect", "ellipse", "diamond", "triangle", "ui_button", "sticky"] {
            let mut e = Element::new(kind, 0.0, 0.0);
            (e.w, e.h) = (150.0, 70.0);
            e.label = Some("Payment authorisation service with a long name".into());
            let placed = place(&e).unwrap();
            assert!(placed.height() <= e.h, "{kind}: {}", placed.height());
            assert!(
                widest(&placed.lines, placed.look) <= placed.width + 1.0,
                "{kind}"
            );
            assert!(placed.width <= e.w, "{kind}");
            // The corners of the block are within the outline.
            let (hw, hh) = (
                widest(&placed.lines, placed.look) / e.w,
                placed.height() / e.h,
            );
            match kind {
                "ellipse" => assert!(hw * hw + hh * hh <= 1.02, "{kind} {hw} {hh}"),
                "diamond" => assert!(hw + hh <= 1.02, "{kind} {hw} {hh}"),
                _ => {}
            }
        }
    }

    #[test]
    fn text_wraps_in_its_box_and_a_set_size_is_kept() {
        let mut e = Element::new("text", 0.0, 0.0);
        (e.w, e.h) = (100.0, 78.0);
        e.style.font_size = Some(20.0);
        e.label = Some("Several words that need more than one line".into());
        let placed = place(&e).unwrap();
        assert_eq!(placed.look.size, 20.0);
        assert_eq!(placed.lines.len(), 3);
        assert_eq!(
            placed.at,
            [0.0, 0.0],
            "starts at the top once it fills the box"
        );
        assert!(placed.lines.last().unwrap().ends_with('…'));
        assert!(widest(&placed.lines, placed.look) <= 100.5);
        e.h = 20.0;
        assert_eq!(
            place(&e)
                .expect("a text box shorter than one line still shows it")
                .lines
                .len(),
            1,
            "one line, hanging below the box, rather than nothing"
        );
        e.h = 400.0;
        assert!(place(&e).unwrap().at[1] > 0.0);
        let mut small = Element::new("rect", 0.0, 0.0);
        (small.w, small.h) = (40.0, 14.0);
        small.label = Some("Overflowing".into());
        small.style.font_size = Some(30.0);
        assert!(place(&small).is_none(), "the fixed-size label cannot fit");
        (e.w, e.h) = (4.0, 100.0);
        assert!(place(&e).unwrap().width <= e.w, "narrow boxes stay boxed");
    }

    #[test]
    fn widths_scale_exactly_with_zoom() {
        let line = "Payments 1234 gateway";
        let base = rune::text::advance(line, LOOK.at(1.0));
        for zoom in [0.25, 2.0, 4.0] {
            let scaled = rune::text::advance(line, LOOK.at(zoom));
            assert!((scaled / zoom - base).abs() < base * 0.02, "{zoom}");
        }
    }

    #[test]
    fn hand_lettering_is_measured_and_wrapped_by_its_own_letters() {
        let hand = Type {
            font: Font::Hand,
            ..LOOK
        };
        let line = "Payments gateway";
        assert!((advance(line, hand) - letter::advance(line, 14.0)).abs() < 1e-4);
        assert_ne!(
            advance(line, hand),
            advance(line, LOOK),
            "not measured as sans"
        );
        let content = "The quick brown fox jumps over the lazy dog";
        let wrapped = wrap(content, hand, 90.0, 100);
        assert!(wrapped.lines.len() > 1 && !wrapped.cut);
        for line in &wrapped.lines {
            assert!(letter::advance(line, 14.0) <= 90.0 + 3.0, "{line}");
        }
        // A label in the hand font is drawn with pen paths, inside its shape.
        let mut e = Element::new("rect", 0.0, 0.0);
        (e.w, e.h) = (160.0, 80.0);
        e.label = Some("Payment authorisation".into());
        e.style.font = Some(Font::Hand);
        let placed = place(&e).unwrap();
        assert_eq!(placed.look.font, Font::Hand);
        let paths = hand_paths(&placed.lines, placed.look, placed.align, placed.width);
        assert!(!paths.is_empty());
        let pad = hand_pen(placed.look);
        for p in paths.iter().flatten() {
            let [x, y] = [placed.at[0] + p[0], placed.at[1] + p[1]];
            assert!(
                x > -pad && x < e.w + pad && y > -pad && y < e.h + pad,
                "{p:?}"
            );
        }
        // Aligning moves the letters, not their shapes.
        let words = ["ab".to_owned()];
        let left = hand_paths(&words, hand, Align::Left, 100.0);
        let right = hand_paths(&words, hand, Align::Right, 100.0);
        let shift = 100.0 - advance("ab", hand);
        assert!((right[0][0][0] - left[0][0][0] - shift).abs() < 1e-3);
        assert_eq!(right[0][0][1], left[0][0][1]);
    }

    #[test]
    fn long_unbroken_untrusted_text_is_bounded_and_indicates_truncation() {
        let text = "long_identifier".repeat(4_000);
        let wrapped = wrap(&text, LOOK, 100.0, 3);
        assert!(wrapped.cut);
        assert!(wrapped.lines.len() <= 3);
        assert!(wrapped.lines.last().unwrap().ends_with('…'));
        assert!(widest(&wrapped.lines, LOOK) <= 100.5);
        WIDTHS.with_borrow(|cache| assert!(cache.bytes <= MAX_WIDTH_CACHE_BYTES));
    }

    #[test]
    fn fit_text_box_expands_so_large_or_multi_line_text_never_disappears() {
        let mut e = Element::new("text", 200.0, 200.0);
        e.label = Some("asdas".into());
        assert_eq!((e.w, e.h), (160.0, 36.0));

        // Increasing size past `h / LINE` used to make `place` return `None`.
        e.style.font_size = Some(80.0);
        // Too tall for its box: the first line still shows, hanging below the box, never nothing.
        assert!(place(&e).is_some(), "text stays visible");
        fit_text_box(&mut e);
        let placed = place(&e).expect("text stays visible after fitting");
        assert_eq!(placed.lines, ["asdas"]);
        assert_eq!(placed.look.size, 80.0);
        assert!(e.h >= 80.0 * LINE);

        // Switching to Hand or Mono keeps the single word unbroken and visible.
        e.style.font = Some(Font::Hand);
        fit_text_box(&mut e);
        assert_eq!(place(&e).expect("hand fits").lines, ["asdas"]);
    }

    #[test]
    fn a_label_too_tall_for_its_box_reports_the_height_it_needs() {
        let mut e = Element::new("rect", 0.0, 0.0);
        (e.w, e.h) = (160.0, 30.0);
        e.label = Some("Hello".into());
        e.style.font_size = Some(40.0);
        assert!(place(&e).is_none(), "the label is not drawn at this height");
        let need = height_needed(&e).expect("a label too tall for its box reports its height");
        assert_eq!(need, 60.0);
        e.h = need;
        assert!(
            place(&e).is_some(),
            "the label is drawn at the height it needs"
        );
        assert_eq!(height_needed(&e), None);

        // Text that only fits by shrinking is shown in full, so it is not reported.
        e.style.font_size = None;
        e.h = 30.0;
        assert_eq!(height_needed(&e), None);
    }

    #[test]
    fn a_text_box_grown_by_fit_has_no_height_to_report() {
        let mut e = Element::new("text", 0.0, 0.0);
        (e.w, e.h) = (900.0, 60.0);
        e.label = Some("Quarterly results".into());
        e.style.font_size = Some(48.0);
        assert!(height_needed(&e).is_some());
        fit_text_box(&mut e);
        assert!(place(&e).is_some());
        assert_eq!(height_needed(&e), None);
    }

    #[test]
    fn visual_bounds_respects_align_and_fallback() {
        let mut rect = Element::new("rect", 0.0, 0.0);
        (rect.x, rect.y, rect.w, rect.h) = (10.0, 20.0, 120.0, 60.0);
        rect.label = Some("Box".into());
        assert_eq!(visual_bounds(&rect), [10.0, 20.0, 130.0, 80.0]);

        let mut empty_text = Element::new("text", 0.0, 0.0);
        (empty_text.x, empty_text.y, empty_text.w, empty_text.h) = (15.0, 25.0, 160.0, 36.0);
        assert_eq!(visual_bounds(&empty_text), [15.0, 25.0, 175.0, 61.0]);

        let mut t = Element::new("text", 0.0, 0.0);
        (t.x, t.y, t.w, t.h) = (100.0, 200.0, 160.0, 36.0);
        t.label = Some("A".into());

        t.style.align = Some(Align::Left);
        let left_b = visual_bounds(&t);
        assert!((left_b[0] - 100.0).abs() < 0.01);
        assert!(left_b[2] < 140.0);

        t.style.align = Some(Align::Center);
        let center_b = visual_bounds(&t);
        let box_cx = t.x + t.w / 2.0;
        assert!(((center_b[0] + center_b[2]) / 2.0 - box_cx).abs() < 0.01);
        assert!(center_b[2] - center_b[0] < 40.0);

        t.style.align = Some(Align::Right);
        let right_b = visual_bounds(&t);
        assert!((right_b[2] - (t.x + t.w)).abs() < 0.01);
        assert!(right_b[0] > 220.0);
    }

    #[test]
    fn visual_bounds_handles_multiline_and_rotation() {
        let mut t = Element::new("text", 50.0, 80.0);
        (t.w, t.h) = (200.0, 100.0);
        t.label = Some("Hello\nWorld wide".into());
        t.style.align = Some(Align::Left);
        let unrotated = visual_bounds(&t);
        let look = Type {
            font: geometry::font(&t),
            size: geometry::font_size(&t),
            weight: 550.0,
            italic: italic(&t),
        };
        let expected_h = 2.0 * look.size * LINE;
        assert!((unrotated[3] - unrotated[1] - expected_h).abs() < 0.01);

        // Rotate 90 degrees around box centre: width and height swap in the AABB.
        t.rotation = 90.0;
        let rotated = visual_bounds(&t);
        let rot_w = rotated[2] - rotated[0];
        let rot_h = rotated[3] - rotated[1];
        assert!((rot_w - (unrotated[3] - unrotated[1])).abs() < 0.1);
        assert!((rot_h - (unrotated[2] - unrotated[0])).abs() < 0.1);
    }

    #[test]
    fn fit_new_text_box_snugs_short_wraps_long_and_preserves_anchors() {
        let mut short = Element::new("text", 100.0, 100.0);
        short.label = Some("A".into());
        short.style.align = Some(Align::Center);
        let orig_cx = short.x + short.w / 2.0;
        let orig_cy = short.y + short.h / 2.0;
        fit_new_text_box(&mut short);
        assert!(
            short.w < 60.0,
            "short text shrinks below default 160px: {}",
            short.w
        );
        assert!(short.w >= NEW_TEXT_MIN_W);
        assert!(short.h >= NEW_TEXT_MIN_H);
        assert!(((short.x + short.w / 2.0) - orig_cx).abs() < 0.01);
        assert!(((short.y + short.h / 2.0) - orig_cy).abs() < 0.01);
        assert_eq!(place(&short).expect("short text visible").lines, ["A"]);

        // Long paragraph wraps at NEW_TEXT_MAX_UNWRAPPED_W + padding.
        let mut long = Element::new("text", 0.0, 0.0);
        long.label = Some(
            "This is a very long paragraph of text that should automatically wrap across multiple lines instead of stretching infinitely wide across the canvas."
                .into(),
        );
        fit_new_text_box(&mut long);
        assert!(long.w <= NEW_TEXT_MAX_UNWRAPPED_W + NEW_TEXT_PAD_X + 1.0);
        let placed = place(&long).expect("long text visible");
        assert!(placed.lines.len() >= 2);
        assert!(!placed.lines.last().is_some_and(|l| l.ends_with('…')));

        // Anchor preservation across Left, Center, Right.
        for align in [Align::Left, Align::Center, Align::Right] {
            let mut e = Element::new("text", 200.0, 300.0);
            (e.w, e.h) = (160.0, 36.0);
            e.label = Some("Anchor".into());
            e.style.align = Some(align);
            let old_left = e.x;
            let old_cx = e.x + e.w / 2.0;
            let old_right = e.x + e.w;
            let old_cy = e.y + e.h / 2.0;
            fit_new_text_box(&mut e);
            assert!(((e.y + e.h / 2.0) - old_cy).abs() < 0.01);
            match align {
                Align::Left => assert!((e.x - old_left).abs() < 0.01),
                Align::Center => assert!(((e.x + e.w / 2.0) - old_cx).abs() < 0.01),
                Align::Right => assert!(((e.x + e.w) - old_right).abs() < 0.01),
            }
        }
    }
}
