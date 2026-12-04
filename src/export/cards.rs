//! Tables, code cards, frames and connector labels for SVG and PDF: placed as the renderer
//! places them, so an export reads the same as the screen.
use super::{css, esc, polygon, stroke_path};
use crate::geometry::{self, FRAME_TITLE, TITLE_BAR};
use crate::render::Theme;
use crate::render::text::{self, Type};
use crate::render::{CodeTheme, code_theme};
use crate::scene::{Align, Element, Font, LaneOrientation};
use rune::Color;
use rune_kit::syntax;
use std::fmt::Write as _;

/// Cells drawn in one table, as on screen.
const MAX_CELLS: usize = 2_000;

/// Lines of text placed in a box: `top` is the top of the first line, `left` and `width` the box.
pub(super) struct Block<'a> {
    pub lines: &'a [String],
    pub look: Type,
    pub color: Color,
    pub align: Align,
    pub left: f32,
    pub width: f32,
    pub top: f32,
}

/// The CSS families of a font: the app's own first, then a generic one that is always there.
pub(super) fn family(font: Font) -> &'static str {
    match font {
        Font::Mono => "JetBrains Mono, monospace",
        Font::Serif => "serif",
        _ => "Inter, sans-serif",
    }
}

/// Each line as its own text, centred on its line height, as `text::lines` lays them out.
pub(super) fn text_block(out: &mut String, b: &Block) {
    let line = b.look.size * text::LINE;
    let (anchor, x) = match b.align {
        Align::Left => ("start", b.left),
        Align::Center => ("middle", b.left + b.width / 2.0),
        Align::Right => ("end", b.left + b.width),
    };
    for (i, t) in b.lines.iter().enumerate() {
        let y = b.top + (i as f32 + 0.5) * line;
        let _ = writeln!(
            out,
            "<text x='{x:.2}' y='{y:.2}' font-family='{}' font-size='{:.2}' font-weight='{:.0}' fill='{}' text-anchor='{anchor}' dominant-baseline='middle' xml:space='preserve'>{}</text>",
            family(b.look.font),
            b.look.size,
            b.look.weight,
            css(b.color),
            esc(t)
        );
    }
}

/// A run of one line of text on a single centre line, with its own colour.
fn run(out: &mut String, text: &str, x: f32, y: f32, look: Type, color: Color) {
    let _ = writeln!(
        out,
        "<text x='{x:.2}' y='{y:.2}' font-family='{}' font-size='{:.2}' font-weight='{:.0}' fill='{}' text-anchor='start' dominant-baseline='middle' xml:space='preserve'>{}</text>",
        family(look.font),
        look.size,
        look.weight,
        css(color),
        esc(text)
    );
}

/// Opens a group that turns the element, when it is turned. Close with `</g>` if this returns
/// true.
pub(super) fn open_turned(out: &mut String, e: &Element) -> bool {
    if e.rotation == 0.0 {
        return false;
    }
    let c = geometry::centre(e);
    let _ = writeln!(
        out,
        "<g transform='rotate({:.2} {:.2} {:.2})'>",
        e.rotation, c[0], c[1]
    );
    true
}

fn rect(out: &mut String, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Color) {
    let _ = writeln!(
        out,
        "<rect x='{x:.2}' y='{y:.2}' width='{w:.2}' height='{h:.2}' rx='{radius:.2}' fill='{}' fill-opacity='{:.3}'/>",
        css(fill),
        fill.a
    );
}

/// A true rounded rectangle, so the PDF exporter can use circular cubic corners for the border.
fn border(out: &mut String, e: &Element, color: Color, width: f32) {
    let radius = e.style.corner_radius.min(e.w / 2.0).min(e.h / 2.0).max(0.0);
    let _ = writeln!(
        out,
        "<rect x='{:.2}' y='{:.2}' width='{:.2}' height='{:.2}' rx='{radius:.2}' fill='none' stroke='{}' stroke-opacity='{:.3}' stroke-width='{width:.2}' stroke-linecap='round' stroke-linejoin='round'/>",
        e.x,
        e.y,
        e.w,
        e.h,
        css(color),
        color.a
    );
}

/// The title of a frame, above its top-left corner as on screen.
pub(super) fn frame_title(out: &mut String, e: &Element, theme: &Theme) {
    let Some(title) = e.label.as_deref().filter(|t| !t.trim().is_empty()) else {
        return;
    };
    let look = Type {
        font: geometry::font(e),
        size: e.style.font_size.unwrap_or(13.0).min(FRAME_TITLE - 4.0),
        weight: 600.0,
    };
    let width = e.w.max(40.0);
    let lines = text::wrap(title, look, width, 1);
    let color = match &e.style.text_color {
        Some(c) => theme.color(c),
        None => theme.muted,
    };
    text_block(
        out,
        &Block {
            lines: &lines.lines,
            look,
            color,
            align: Align::Left,
            left: e.x,
            width,
            top: e.y + 4.0 - FRAME_TITLE,
        },
    );
}

/// A table: its card, header band, rules and cell text, placed as the renderer places them.
pub(super) fn table(out: &mut String, e: &Element, theme: &Theme) {
    let (Some(table), Some(layout)) = (e.table.as_ref(), geometry::table_layout(e)) else {
        return;
    };
    let turned = open_turned(out, e);
    let ink = theme.color(&e.style.stroke);
    let line = if e.style.stroke == "auto" {
        ink.alpha(0.28)
    } else {
        ink
    };
    let header = theme.color(&e.style.fill);
    let header_rows = usize::from(table.header && !table.rows.is_empty());
    let radius = e.style.corner_radius;
    rect(out, e.x, e.y, e.w, e.h, radius, theme.panel);
    if header_rows > 0 && header.a > 0.0 {
        rect(out, e.x, e.y, e.w, layout.rows[1] - e.y, radius, header);
    }
    let lw = if e.style.stroke_width > 0.0 {
        e.style.stroke_width.min(3.0)
    } else {
        0.0
    };
    let title_spans = header_rows > 0 && spans_all(&table.rows[0], &layout);
    let rules_top = if title_spans { layout.rows[1] } else { e.y };
    if lw > 0.0 && line.a > 0.0 {
        let last_row = layout.rows.len() - 1;
        for y in &layout.rows[1..last_row] {
            stroke_path(out, &[[e.x, *y], [e.x + e.w, *y]], false, line, lw * 0.75);
        }
        let last_col = layout.columns.len() - 1;
        for x in &layout.columns[1..last_col] {
            stroke_path(
                out,
                &[[*x, rules_top], [*x, e.y + e.h]],
                false,
                line,
                lw * 0.75,
            );
        }
    }
    let align = geometry::align(e);
    let size = layout.font_size;
    let font = geometry::font(e);
    let mut drawn = 0;
    for (r, row) in table.rows.iter().enumerate() {
        drawn += row.len();
        if drawn > MAX_CELLS {
            break;
        }
        let (top, bottom) = (layout.rows[r], layout.rows[r + 1]);
        let room = bottom - top - 4.0;
        let most = ((room / (size * text::LINE)).floor() as usize).min(40);
        let heading = r < header_rows;
        let look = Type {
            font,
            size: if most == 0 {
                (room / text::LINE).clamp(4.0, size)
            } else {
                size
            },
            weight: if heading { 600.0 } else { 450.0 },
        };
        let color = match (&e.style.text_color, heading && header.a > 0.1) {
            (Some(c), _) => theme.color(c),
            (None, true) => theme.on(header),
            (None, false) => theme.on(theme.panel),
        };
        let spanning = r < header_rows && spans_all(row, &layout);
        for (c, cell) in row.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
            let (left, right) = if spanning {
                (layout.columns[0], layout.columns[layout.columns.len() - 1])
            } else {
                (layout.columns[c], layout.columns[c + 1])
            };
            let pad = 10.0_f32.min((right - left) * 0.15);
            let width = right - left - pad * 2.0;
            let wrapped = text::wrap(cell, look, width, most.max(1));
            let height = wrapped.lines.len() as f32 * look.size * text::LINE;
            text_block(
                out,
                &Block {
                    lines: &wrapped.lines,
                    look,
                    color,
                    align,
                    left: left + pad,
                    width,
                    top: (top + bottom - height) / 2.0,
                },
            );
        }
    }
    if lw > 0.0 {
        border(out, e, line, lw);
    }
    if turned {
        out.push_str("</g>\n");
    }
}

pub(super) fn lane(out: &mut String, e: &Element, theme: &Theme) {
    let turned = open_turned(out, e);
    let vertical = e
        .lane
        .as_ref()
        .is_some_and(|l| l.orientation == LaneOrientation::Vertical);
    let (bw, bh) = if vertical {
        (e.w, e.h.min(40.0))
    } else {
        (e.w.min(112.0), e.h)
    };
    let band = theme.color(&e.style.fill);
    rect(out, e.x, e.y, bw, bh, 0.0, band);
    border(out, e, theme.color(&e.style.stroke), e.style.stroke_width);
    let look = Type {
        font: geometry::font(e),
        size: e.style.font_size.unwrap_or(13.0),
        weight: 600.0,
    };
    let width = (bw - 20.0).max(1.0);
    let wrapped = text::wrap(e.label.as_deref().unwrap_or(""), look, width, 3);
    let height = wrapped.lines.len() as f32 * look.size * text::LINE;
    text_block(
        out,
        &Block {
            lines: &wrapped.lines,
            look,
            color: e
                .style
                .text_color
                .as_deref()
                .map(|c| theme.color(c))
                .unwrap_or_else(|| theme.on(band)),
            align: Align::Left,
            left: e.x + 10.0,
            width,
            top: e.y + ((bh - height) / 2.0).max(2.0),
        },
    );
    if turned {
        out.push_str("</g>\n");
    }
}

/// A row holding one cell, in a table with more than one column: that cell spans the table.
fn spans_all(row: &[String], layout: &geometry::TableLayout) -> bool {
    row.len() == 1 && layout.columns.len() > 2
}

/// A code card: its window dots and title, highlighted lines, line numbers and syntax colours.
pub(super) fn code(out: &mut String, e: &Element, theme: &Theme) {
    let (Some(code), Some(layout)) = (e.code.as_ref(), geometry::code_layout(e)) else {
        return;
    };
    super::shadow::element(out, e);
    let turned = open_turned(out, e);
    let app_dark = match code.theme.as_deref() {
        Some(name) => name == "dark",
        None => theme.dark,
    };
    let card_fill = if e.style.fill == "auto" {
        code_theme(app_dark).card
    } else {
        theme.color(&e.style.fill)
    };
    let dark = if code.theme.is_none() && card_fill.a > 0.5 {
        card_fill.luminance() < 0.18
    } else {
        app_dark
    };
    let look = code_theme(dark);
    let text_color = e.style.text_color.as_deref().map(|c| theme.color(c));
    let (border, lw) = if e.style.stroke == "auto" {
        (look.border, 1.0)
    } else {
        (
            theme.color(&e.style.stroke),
            if e.style.stroke_width > 0.0 {
                e.style.stroke_width
            } else {
                0.0
            },
        )
    };
    let radius = e.style.corner_radius;
    rect(out, e.x, e.y, e.w, e.h, radius, card_fill);
    let step = layout.line_height;
    for line in &code.highlight {
        let line = *line as usize;
        if (1..=layout.visible).contains(&line) {
            rect(
                out,
                e.x,
                layout.top + (line - 1) as f32 * step,
                e.w,
                step,
                0.0,
                look.band,
            );
        }
    }
    for (i, color) in ["#ff5f57", "#febc2e", "#28c840"].iter().enumerate() {
        let at = [e.x + 18.0 + i as f32 * 15.0, e.y + TITLE_BAR * 0.5];
        polygon(
            out,
            &geometry::ellipse(at, [4.6, 4.6], 0.05),
            rune::color::hex(color).expect("a constant colour"),
        );
    }
    let lang = code.lang.as_deref().unwrap_or("");
    let caption = match &code.link {
        Some(_) if lang.is_empty() => "linked to file".to_owned(),
        Some(_) => format!("{lang} · linked to file"),
        None => lang.to_owned(),
    };
    let mono = Type {
        font: Font::Mono,
        size: 12.0,
        weight: 400.0,
    };
    let small = Type {
        font: Font::Sans,
        size: 11.0,
        weight: 450.0,
    };
    let caption_width = if caption.is_empty() || e.w < 200.0 {
        0.0
    } else {
        text::advance(&caption, small).min(e.w * 0.4)
    };
    let mid = e.y + TITLE_BAR * 0.5;
    let faint_or_text = text_color.unwrap_or(look.faint);
    if let Some(title) = code.title.as_deref() {
        let room = e.w - 84.0 - caption_width;
        if room > 20.0 {
            let first = title.lines().next().unwrap_or("");
            run(out, first, e.x + 68.0, mid, mono, faint_or_text);
        }
    }
    if caption_width > 0.0 {
        let _ = writeln!(
            out,
            "<text x='{:.2}' y='{mid:.2}' font-family='Inter, sans-serif' font-size='11' fill='{}' text-anchor='end' dominant-baseline='middle'>{}</text>",
            e.x + e.w - 16.0,
            css(faint_or_text),
            esc(&caption)
        );
    }
    if layout.visible > 0 {
        code_lines(out, e, &layout, &look, text_color);
    }
    if lw > 0.0 {
        self::border(out, e, border, lw);
    }
    if turned {
        out.push_str("</g>\n");
    }
}

/// Line numbers and code, only as many lines as show, in the renderer's own colours.
fn code_lines(
    out: &mut String,
    e: &Element,
    layout: &geometry::CodeLayout,
    look: &CodeTheme,
    text_color: Option<Color>,
) {
    let Some(code) = &e.code else {
        return;
    };
    let most = (e.w / (layout.font_size * 0.5)) as usize + 2;
    let shown: Vec<String> = code
        .text
        .split('\n')
        .take(layout.visible)
        .map(|l| {
            l.trim_end_matches('\r')
                .replace('\t', "    ")
                .chars()
                .take(most.min(1_000))
                .collect()
        })
        .collect();
    let body = shown.join("\n");
    let spans = if text_color.is_some() {
        Vec::new()
    } else {
        look.syntax
            .spans(&syntax::highlight(code.lang.as_deref(), &body), 0)
    };
    let step = layout.line_height;
    let mut start = 0;
    for (i, line) in shown.iter().enumerate() {
        let end = start + line.len();
        let y = layout.top + i as f32 * step + step / 2.0;
        if code.line_numbers {
            // The numbers sit right-aligned in the gutter, left of the code.
            let right = layout.left - layout.font_size * 1.2;
            let _ = writeln!(
                out,
                "<text x='{right:.2}' y='{y:.2}' font-family='JetBrains Mono, monospace' font-size='{:.2}' fill='{}' text-anchor='end' dominant-baseline='middle' xml:space='preserve'>{}</text>",
                layout.font_size,
                css(text_color.unwrap_or(look.faint)),
                code.start_line as usize + i
            );
        }
        if !line.is_empty() {
            let pieces = pieces(
                line,
                start,
                end,
                &spans,
                text_color.unwrap_or(look.text),
                look.text,
            );
            // One text per line, with a span per colour: the line is laid out by the viewer.
            let _ = write!(
                out,
                "<text x='{:.2}' y='{y:.2}' font-family='JetBrains Mono, monospace' font-size='{:.2}' text-anchor='start' dominant-baseline='middle' xml:space='preserve'>",
                layout.left, layout.font_size
            );
            for (text, colour) in pieces {
                let _ = write!(out, "<tspan fill='{}'>{}</tspan>", css(colour), esc(&text));
            }
            out.push_str("</text>\n");
        }
        start = end + 1;
    }
}

/// The text of one line, cut where the highlighted spans change colour. `start` is where the
/// line begins in the code, so spans (which count the whole code) line up with it.
fn pieces(
    line: &str,
    start: usize,
    end: usize,
    spans: &[rune::Span],
    plain: Color,
    fallback: Color,
) -> Vec<(String, Color)> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for s in spans
        .iter()
        .filter(|s| (s.start as usize) < end && (s.end as usize) > start)
    {
        let a = snap_down(line, (s.start as usize).max(start) - start);
        let b = snap_up(line, (s.end as usize).min(end) - start);
        if a < cursor || b <= a {
            continue;
        }
        if a > cursor {
            out.push((line[cursor..a].to_owned(), plain));
        }
        out.push((line[a..b].to_owned(), s.color.unwrap_or(fallback)));
        cursor = b;
    }
    if cursor < line.len() {
        out.push((line[cursor..].to_owned(), plain));
    }
    out
}

fn snap_down(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn snap_up(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use crate::export::{Options, svg};
    use crate::scene::Viewport;

    /// The showcase document as SVG, with nothing missing but the image file.
    fn showcase_svg() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/showcase.json");
        let (document, _) = crate::persistence::load(std::path::Path::new(path)).unwrap();
        let viewport = Viewport::default();
        svg(
            &document,
            &Options {
                viewport: &viewport,
                size: [1200.0, 800.0],
                dark: false,
                paper: None,
                only: None,
                assets: &[],
                mine: None,
            },
        )
    }

    /// The text of one SVG line, without its tags.
    fn strip_tags(line: &str) -> String {
        let mut out = String::new();
        let mut inside = false;
        for c in line.chars() {
            match c {
                '<' => inside = true,
                '>' => inside = false,
                _ if !inside => out.push(c),
                _ => {}
            }
        }
        out.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    }

    #[test]
    fn table_cells_are_in_the_svg() {
        let text = showcase_svg();
        for cell in ["Method", "GET", "/orders/:id", "POST", "DELETE"] {
            assert!(
                text.contains(&format!(">{cell}</text>")),
                "missing cell {cell}"
            );
        }
    }

    #[test]
    fn code_and_table_borders_keep_circular_corners_in_both_formats() {
        let svg = showcase_svg();
        for (x, y) in [("610.00", "400.00"), ("300.00", "380.00")] {
            assert!(
                svg.lines()
                    .any(|line| line.starts_with(&format!("<rect x='{x}' y='{y}'"))
                        && line.contains("fill='none'")
                        && line.contains("stroke=")),
                "missing rounded border at {x},{y}"
            );
        }
        let pdf = crate::export::pdf::from_svg(&svg).unwrap();
        let pdf = String::from_utf8_lossy(&pdf);
        assert!(pdf.contains("966.418 400.000 970.000 403.582 970.000 408.000 c"));
    }

    #[test]
    fn code_cards_have_their_title_numbers_and_syntax_colours() {
        let text = showcase_svg();
        assert!(text.contains(">retry.rs</text>"));
        assert!(text.contains(">rust · linked to file</text>"));
        assert!(text.contains(">10</text>"), "line numbers");
        // The line reads back as the code, spaces and all.
        let line = text
            .lines()
            .find(|l| l.contains(">async"))
            .expect("the first line of code");
        assert_eq!(
            strip_tags(line),
            "async fn charge(req: Order) -> Result<Id> {"
        );
        // Syntax colours come as separate tspans, not one colour for the whole line.
        assert!(text.matches("<tspan fill=").count() > 40);
    }

    #[test]
    fn connector_labels_are_in_the_svg() {
        assert!(showcase_svg().contains(">calls</text>"));
    }

    #[test]
    fn frame_titles_are_above_their_frames() {
        let text = showcase_svg();
        assert!(text.contains(">Frame · behind its children</text>"));
        assert!(text.contains(">Dashed frame</text>"));
    }

    #[test]
    fn mono_text_wraps_where_the_screen_wraps_it() {
        // The label is 170 wide in mono at 12: two lines on screen.
        let text = showcase_svg();
        assert!(text.contains(">Right, mono, explicit</text>"), "{text}");
        assert!(text.contains(">colour</text>"));
    }

    #[test]
    fn a_missing_image_keeps_its_alt_text_and_dashed_border() {
        let text = showcase_svg();
        assert!(text.contains("The image file is missing</text>"));
    }

    #[test]
    fn the_pdf_is_written_from_the_showcase() {
        let pdf = crate::export::pdf::from_svg(&showcase_svg()).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        assert!(pdf.len() > 2_000);
    }
}
