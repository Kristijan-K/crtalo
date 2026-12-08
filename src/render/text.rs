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

/// How a run of text looks, independent of zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Type {
    pub font: Font,
    pub size: f32,
    pub weight: f32,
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
        TextStyle::new(self.size * zoom, self.weight)
            .family(family)
            .lh(self.size * LINE * zoom)
            .optical_size(self.size)
    }
}

#[derive(Default)]
struct WidthCache {
    entries: HashMap<(String, u32, u32, u8), f32>,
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
        for stroke in hand_line(line).iter() {
            out.push(
                stroke
                    .iter()
                    .map(|p| [left + p[0] * scale, top + p[1] * scale])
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

/// `content` set as the label of `e`, with the font, size, weight, align and wrap width that
/// `place` gives `e`. An inline editor shows the live text with this, so the text it covers is
/// the text the canvas draws once it is saved. Empty text is one blank line, where the first line
/// of a label will go.
pub fn place_text(e: &Element, content: &str) -> Option<Placed> {
    let look = Type {
        font: geometry::font(e),
        size: geometry::font_size(e),
        weight: if e.kind == "sticky" { 450.0 } else { 550.0 },
    };
    let align = geometry::align(e);
    if e.kind == "text" {
        let limit = (e.h / (look.size * LINE)).floor() as usize;
        if e.w <= 0.0 || limit == 0 {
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
    Some(Placed {
        lines: wrapped.lines,
        look,
        at: [(w - width) / 2.0, (h - height) / 2.0],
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
        weight: 500.0,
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
        for kind in ["rect", "ellipse", "diamond", "ui_button", "sticky"] {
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
        assert!(place(&e).is_none(), "a fixed-size line cannot fit");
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
}
