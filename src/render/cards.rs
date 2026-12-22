//! Stickies, frames, tables, code cards and images.
use super::text::{self, Placed, Type};
use super::{Local, Theme, shapes};
use crate::assets::Picture;
use crate::geometry::{self, FRAME_TITLE, TITLE_BAR};
use crate::scene::{Align, Dash, Element, FillStyle, Font, LaneOrientation, MarkdownData};
use rune::tok::{Family, TextStyle};
use rune::{Color, El, LineCap, Shape, canvas, el, rich, text as label};
use rune_kit::syntax::{self, SyntaxTheme};
use rune_kit::{Markdown, MarkdownStyle};

/// Cells drawn in one table.
const MAX_CELLS: usize = 2_000;

/// Opacity of the black that dims a picture outside its spotlight. The window and the exports
/// both use it, so a spotlight looks the same on screen and in a file.
pub const SPOTLIGHT_DIM: f32 = 0.35;

/// An upright box the size of the element, at its place in the wrapper.
fn card(local: &Local, e: &Element) -> El {
    let [x, y] = local.at([e.x, e.y]);
    el().absolute(x, y)
        .size((e.w * local.zoom).max(1.0), (e.h * local.zoom).max(1.0))
        .radius(e.style.corner_radius * local.zoom)
}

/// The soft shadow of an elevated UI box, beneath everything the box draws: the card shadow the
/// vector exports draw, cast by the whole box as if it were clear. An opaque fill covers its
/// middle, and a clear one shows it, as in the exports. It turns and fades with the box.
pub fn elevation(local: &Local, e: &Element) -> Option<El> {
    if !matches!(e.kind.as_str(), "ui_card" | "ui_modal") {
        return None;
    }
    let (dy, blur, alpha) = geometry::CARD_SHADOW;
    let z = local.zoom;
    let shadow = card(local, e).key(format!("shadow-{}", e.id)).shadow(
        dy * z,
        blur * z,
        Color::BLACK.alpha(alpha),
    );
    Some(shadow)
}

pub fn sticky(local: &Local, e: &Element, theme: &Theme) -> El {
    let z = local.zoom;
    let fill = if e.style.fill_style == FillStyle::None {
        Color::TRANSPARENT
    } else {
        theme.fill(e)
    };
    let mut note = card(local, e).fill(fill);
    if fill.a > 0.01 {
        note = note
            .shadow(2.0 * z, 8.0 * z, Color::BLACK.alpha(0.16))
            .shadow(0.5 * z, 1.5 * z, Color::BLACK.alpha(0.12));
    }
    let ink = theme.color(&e.style.stroke);
    if let Some(lw) = shapes::line_width(e, z).filter(|_| ink.a > 0.0) {
        note = note.border(lw, ink);
    }
    if text::should_greek(geometry::font_size(e), z) {
        if let Some(bars) = text::greek_in_box(e, theme.label(e), z) {
            note = note.child(bars.absolute(0.0, 0.0));
        }
    } else if let Some(placed) = text::place(e) {
        note = note.child(
            el().absolute(0.0, 0.0)
                .size(e.w * z, e.h * z)
                .clip_rounded(0.0)
                .child(placed.el(z, theme.label(e), [0.0, 0.0])),
        );
    }
    note
}

pub fn frame(local: &Local, e: &Element, theme: &Theme) -> El {
    let z = local.zoom;
    let fill = if e.style.fill_style == FillStyle::None {
        Color::TRANSPARENT
    } else {
        theme.fill(e)
    };
    let mut out = card(local, e).fill(fill);
    let mut ink = theme.color(&e.style.stroke);
    if e.style.stroke == "auto" {
        ink = ink.alpha(0.35);
    }
    if let Some(lw) = shapes::line_width(e, z) {
        out = out.border(lw, ink);
        match e.style.dash {
            Dash::Solid => {}
            Dash::Dashed => out = out.border_dash(6.0 * z, 4.0 * z),
            Dash::Dotted => out = out.border_dash(lw.max(1.0), lw.max(1.0) * 2.0),
        }
    }
    if let Some(title) = e.label.as_deref().filter(|t| !t.trim().is_empty()) {
        let title_size = e.style.font_size.unwrap_or(13.0).min(FRAME_TITLE - 4.0);
        if text::should_greek(title_size, z) {
            if let Some(bar) = text::greek_single_line(
                title,
                title_size,
                e.w.max(40.0),
                frame_title_color(e, theme),
                Align::Left,
                z,
            ) {
                out = out.child(bar.absolute(0.0, (4.0 - FRAME_TITLE) * z));
            }
        } else {
            out = out.child(frame_title_place(e, title).el(
                z,
                frame_title_color(e, theme),
                [0.0, 0.0],
            ));
        }
    }
    out
}

/// A frame's title, set above its top edge: one line, in the frame's own size up to the title
/// band's height, and the width of the frame. Relative to the frame's top left corner. The title
/// is drawn with this placement and the inline editor covers it with the same one.
pub(crate) fn frame_title_place(e: &Element, content: &str) -> Placed {
    let width = e.w.max(40.0);
    let look = Type {
        font: geometry::font(e),
        size: e.style.font_size.unwrap_or(13.0).min(FRAME_TITLE - 4.0),
        weight: 600.0,
        italic: text::italic(e),
    };
    Placed {
        lines: text::wrap(content, look, width, 1).lines,
        look,
        at: [0.0, 4.0 - FRAME_TITLE],
        width,
        align: Align::Left,
    }
}

/// A frame title's colour: its own text colour, else the theme's muted ink.
pub(crate) fn frame_title_color(e: &Element, theme: &Theme) -> Color {
    match &e.style.text_color {
        Some(c) => theme.color(c),
        None => theme.muted,
    }
}

/// The header band of a lane as (width, height) in world units. A vertical lane's band is a strip
/// along its top; a horizontal lane's is a narrow strip down its left side.
fn lane_band(e: &Element) -> (f32, f32) {
    let vertical = e
        .lane
        .as_ref()
        .is_some_and(|l| l.orientation == LaneOrientation::Vertical);
    if vertical {
        (e.w, e.h.min(40.0))
    } else {
        (e.w.min(112.0), e.h)
    }
}

/// A lane's title, set in its header band: inset from the left and centred vertically in the band,
/// up to three lines. Relative to the lane's top left corner, as `lane` draws it.
pub(crate) fn lane_title_place(e: &Element, content: &str) -> Placed {
    let (bw, bh) = lane_band(e);
    let look = Type {
        font: geometry::font(e),
        size: e.style.font_size.unwrap_or(13.0),
        weight: 600.0,
        italic: text::italic(e),
    };
    let width = (bw - 20.0).max(1.0);
    let lines = text::wrap(content, look, width, 3).lines;
    let height = lines.len() as f32 * look.size * text::LINE;
    Placed {
        lines,
        look,
        at: [10.0, ((bh - height) / 2.0).max(2.0)],
        width,
        align: Align::Left,
    }
}

/// A lane title's colour: its own text colour, else the ink that reads on the header band.
pub(crate) fn lane_title_color(e: &Element, theme: &Theme) -> Color {
    let band = theme.lane_band(e);
    e.style
        .text_color
        .as_deref()
        .map(|c| theme.color(c))
        .unwrap_or_else(|| theme.on(band))
}

/// A lane is a translucent header and an empty body, so objects stay readable on any paper.
pub fn lane(local: &Local, e: &Element, theme: &Theme) -> El {
    let z = local.zoom;
    let (bw, bh) = lane_band(e);
    let ink = theme.lane_stroke(e);
    let band = theme.lane_band(e);
    let mut out = card(local, e)
        .child(el().absolute(0.0, 0.0).size(bw * z, bh * z).fill(band))
        .border(shapes::line_width(e, z).unwrap_or(0.0), ink);
    let title = e.label.as_deref().unwrap_or("");
    let title_size = e.style.font_size.unwrap_or(13.0);
    if text::should_greek(title_size, z) {
        let width = (bw - 20.0).max(1.0);
        if let Some(bar) = text::greek_single_line(
            title,
            title_size,
            width,
            lane_title_color(e, theme),
            Align::Left,
            z,
        ) {
            let line_h = title_size * text::LINE;
            out = out.child(bar.absolute(10.0 * z, ((bh - line_h) / 2.0).max(2.0) * z));
        }
    } else {
        out = out.child(lane_title_place(e, title).el(z, lane_title_color(e, theme), [0.0, 0.0]));
    }
    out
}

pub fn table(local: &Local, e: &Element, theme: &Theme) -> Option<El> {
    let z = local.zoom;
    let table = e.table.as_ref()?;
    let layout = geometry::table_layout(e)?;
    let (w, h) = (e.w * z, e.h * z);
    let line = theme.table_rule(e);
    let header = theme.table_header(e);
    let body_fill = if e.style.fill_style == FillStyle::None {
        Color::TRANSPARENT
    } else {
        theme.panel
    };
    let mut out = card(local, e)
        .fill(body_fill)
        .clip_rounded(e.style.corner_radius * z);
    let header_rows = usize::from(table.header && !table.rows.is_empty());
    if header_rows > 0 && header.a > 0.0 {
        out = out.child(
            el().absolute(0.0, 0.0)
                .size(w, (layout.rows[1] - e.y) * z)
                .fill(header),
        );
    }
    let lw = shapes::line_width(e, z)
        .unwrap_or(0.0)
        .min(3.0 * z.max(1.0));
    // A header that is a single cell spans every column, so column rules start below it.
    let title_spans = header_rows > 0 && spans_all(&table.rows[0], &layout);
    let rules_top = if title_spans {
        (layout.rows[1] - e.y) * z
    } else {
        0.0
    };
    if lw > 0.0 {
        let mut rules = Shape::new();
        let last = layout.rows.len() - 1;
        for y in &layout.rows[1..last] {
            let y = (y - e.y) * z;
            rules = rules.line([0.0, y], [w, y], lw * 0.75, LineCap::Butt, line);
        }
        let last = layout.columns.len() - 1;
        for x in &layout.columns[1..last] {
            let x = (x - e.x) * z;
            rules = rules.line([x, rules_top], [x, h], lw * 0.75, LineCap::Butt, line);
        }
        out = out.child(canvas(rules).size(w, h).absolute(0.0, 0.0));
    }
    let align = geometry::align(e);
    let size = layout.font_size;
    if text::should_greek(size, z) {
        // Draw every table cell's zoomed-out text placeholder inside one canvas instead of
        // wrapping and laying out hundreds of Parley text nodes.
        let mut bars = Shape::new();
        let mut drawn = 0;
        for (r, row) in table.rows.iter().enumerate() {
            drawn += row.len();
            if drawn > MAX_CELLS {
                break;
            }
            let (top, bottom) = (layout.rows[r], layout.rows[r + 1]);
            let row_h = (bottom - top) * z;
            if row_h < 1.0 {
                continue;
            }
            let heading = r < header_rows;
            let base_color = theme.table_cell_text(e, heading, header);
            let alpha_scale = if heading { 0.48 } else { 0.34 };
            let bar_color = base_color.alpha((base_color.a * alpha_scale).clamp(0.0, 1.0));
            if bar_color.a <= 0.0 {
                continue;
            }
            let bar_h = (size * z * 0.55).clamp(0.8, (row_h * 0.62).max(0.8));
            let spanning = r < header_rows && spans_all(row, &layout);
            for (c, cell) in row.iter().enumerate() {
                let trimmed = cell.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let (left, right) = if spanning {
                    (layout.columns[0], layout.columns[layout.columns.len() - 1])
                } else {
                    (layout.columns[c], layout.columns[c + 1])
                };
                let pad = 10.0_f32.min((right - left) * 0.15);
                let avail_w = (right - left - pad * 2.0).max(0.0);
                let avail_px = avail_w * z;
                if avail_px < 1.5 {
                    continue;
                }
                let est = (trimmed.chars().count() as f32 * size * 0.52).min(avail_w);
                let bar_w = (est * z).clamp(2.0_f32.min(avail_px), avail_px);
                let bx = (left - e.x + pad) * z
                    + match align {
                        Align::Left => 0.0,
                        Align::Center => ((avail_px - bar_w) * 0.5).max(0.0),
                        Align::Right => (avail_px - bar_w).max(0.0),
                    };
                let by = ((top + bottom) * 0.5 - e.y) * z - bar_h * 0.5;
                bars = bars.rect([bx, by, bar_w, bar_h], bar_color);
            }
        }
        if !bars.is_empty() {
            out = out.child(canvas(bars).size(w, h).absolute(0.0, 0.0).pixel_snap(false));
        }
    } else {
        let mut drawn = 0;
        for (r, row) in table.rows.iter().enumerate() {
            drawn += row.len();
            if drawn > MAX_CELLS {
                break;
            }
            let (top, bottom) = (layout.rows[r], layout.rows[r + 1]);
            // Rows squeezed below one readable line show nothing rather than a smear.
            let room = bottom - top - 4.0;
            let most = ((room / (size * text::LINE)).floor() as usize).min(40);
            let heading = r < header_rows;
            let look = Type {
                font: geometry::font(e),
                size: if most == 0 {
                    (room / text::LINE).clamp(4.0, size)
                } else {
                    size
                },
                weight: if heading { 600.0 } else { 450.0 },
                italic: text::italic(e),
            };
            let color = theme.table_cell_text(e, heading, header);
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
                out = out.child(
                    text::lines(&wrapped.lines, look, color, align, width, z).absolute(
                        (left - e.x + pad) * z,
                        ((top + bottom - height) / 2.0 - e.y) * z,
                    ),
                );
            }
        }
    }
    if lw > 0.0 {
        out = out.child(
            el().absolute(0.0, 0.0)
                .size(w, h)
                .radius(e.style.corner_radius * z)
                .border(lw, line),
        );
    }
    Some(out)
}

/// A row holding one cell, in a table with more than one column: that cell spans the table.
fn spans_all(row: &[String], layout: &geometry::TableLayout) -> bool {
    row.len() == 1 && layout.columns.len() > 2
}

pub(crate) struct CodeTheme {
    pub(crate) card: Color,
    pub(crate) border: Color,
    pub(crate) text: Color,
    pub(crate) faint: Color,
    pub(crate) band: Color,
    pub(crate) syntax: SyntaxTheme,
}

pub(crate) fn code_theme(dark: bool) -> CodeTheme {
    let c = |hex: &str| rune::color::hex(hex).expect("a constant colour");
    if dark {
        CodeTheme {
            card: c("#1e1c2b"),
            border: c("#3b3650"),
            text: c("#e6e3f4"),
            faint: c("#7d7896"),
            band: c("#3d3560"),
            syntax: SyntaxTheme::neutral(true),
        }
    } else {
        CodeTheme {
            card: c("#ffffff"),
            border: c("#dcd8ea"),
            text: c("#282839"),
            faint: c("#9a96ac"),
            band: c("#ece7ff"),
            syntax: SyntaxTheme::neutral(false),
        }
    }
}

pub(crate) fn code_theme_for(theme: &Theme, dark_override: Option<bool>) -> CodeTheme {
    let dark = dark_override.unwrap_or(theme.dark);
    if dark == theme.dark {
        CodeTheme {
            card: theme.panel,
            border: theme.border,
            text: theme.ink,
            faint: theme.muted,
            band: theme.wash,
            syntax: SyntaxTheme::neutral(theme.dark),
        }
    } else {
        code_theme(dark)
    }
}

/// Whether a Markdown card is drawn in the dark look: the app's theme, unless its own opaque
/// fill is set, in which case the fill decides.
fn markdown_dark(e: &Element, theme: &Theme) -> bool {
    if e.style.fill == "auto" {
        return theme.dark;
    }
    let fill = theme.color(&e.style.fill);
    if fill.a > 0.5 {
        fill.luminance() < 0.18
    } else {
        theme.dark
    }
}

/// The Markdown a card renders. A plain card escapes every punctuation mark, so that nothing in
/// its text is read as syntax.
pub fn markdown_source(md: &MarkdownData) -> String {
    if !md.plain {
        return md.text.clone();
    }
    let mut out = String::with_capacity(md.text.len() * 2);
    for c in md.text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A text style at `size` world units, scaled to the zoom.
fn face(size: f32, weight: f32, line: f32, z: f32) -> TextStyle {
    TextStyle::new(size * z, weight)
        .family(Family::Sans)
        .lh(line * z)
        .optical_size(size)
}

/// The Markdown look of a card: the card's own colours, with every size and space scaled by the
/// zoom so the card reads the same at any zoom. Links read as text, since a card cannot be
/// clicked on the canvas.
fn markdown_style(dark: bool, look: &CodeTheme, text: Color, z: f32) -> MarkdownStyle {
    use crate::geometry::{
        MARKDOWN_BODY, MARKDOWN_BODY_LINE, MARKDOWN_CODE, MARKDOWN_CODE_LINE, MARKDOWN_GAP,
        MARKDOWN_HEADINGS,
    };
    let mono = TextStyle::new(MARKDOWN_CODE * z, 400.0)
        .family(Family::Mono)
        .lh(MARKDOWN_CODE * MARKDOWN_CODE_LINE * z)
        .optical_size(MARKDOWN_CODE);
    let mut style = MarkdownStyle::neutral(dark)
        .text(text)
        .muted(look.faint)
        .link(text)
        .link_underline(look.faint)
        .inline_code_bg(look.band)
        .code_block(look.band.alpha(0.35), look.border)
        .code_block_text(text)
        .plain_code_text(text)
        .code_block_padding(12.0 * z, 8.0 * z)
        .code_block_radius(6.0 * z)
        .inline_code_pad(3.5 * z)
        .quote_rule(look.border)
        .rule(look.border)
        .list(24.0 * z, 4.0 * z)
        .body_font(face(
            MARKDOWN_BODY,
            400.0,
            MARKDOWN_BODY * MARKDOWN_BODY_LINE,
            z,
        ))
        .code_block_font(mono)
        .paragraph_margin(0.0, MARKDOWN_GAP * z)
        .list_margin(0.0, 0.0)
        .code_margin(MARKDOWN_GAP * z, MARKDOWN_GAP * z)
        .quote_margin(MARKDOWN_GAP * z, MARKDOWN_GAP * z)
        .rule_margin(MARKDOWN_GAP * z, MARKDOWN_GAP * z);
    for (i, size) in MARKDOWN_HEADINGS.into_iter().enumerate() {
        let level = i as u8 + 1;
        style = style
            .heading_font(level, face(size, 600.0, size * 1.3, z))
            .heading_margin(level, 0.0, 0.6 * size * z);
    }
    style
}

/// The scroll thumb and the fade at the bottom of a scrolling Markdown card, drawn only in the
/// window where the card can scroll further.
pub(super) fn markdown_overlay(
    e: &Element,
    scroll: f32,
    fill: Color,
    theme: &Theme,
    z: f32,
) -> Vec<El> {
    let pad = geometry::MARKDOWN_PAD;
    let track = e.h - 2.0 * pad;
    let content = geometry::markdown_height(e);
    if track <= 0.0 || content <= track {
        return Vec::new();
    }
    let max = content - track;
    let length = (track * track / content).clamp(12.0, track);
    let top = pad + (scroll / max).clamp(0.0, 1.0) * (track - length);
    let mut out = vec![
        el().absolute((e.w - pad + 4.0) * z, top * z)
            .size(3.0 * z, length * z)
            .radius(1.5 * z)
            .fill(theme.muted.alpha(0.5)),
    ];
    if scroll < max - 0.5 {
        // Six bands, each a little more opaque, fade the last 12 units into the card.
        for i in 0..6 {
            let y = e.h - 12.0 + 2.0 * i as f32;
            out.push(
                el().absolute(0.0, y * z)
                    .size(e.w * z, 2.0 * z)
                    .fill(fill.alpha((i as f32 + 1.0) / 6.0)),
            );
        }
    }
    out
}

/// A Markdown card: its source set as formatted text, clipped to the card. In the window, a card
/// whose text is taller than it shows the part it is scrolled to, with a thumb and a fade.
pub fn markdown(local: &Local, e: &Element, theme: &Theme) -> Option<El> {
    let z = local.zoom;
    let md = e.markdown.as_ref()?;
    let dark = markdown_dark(e, theme);
    let look = code_theme_for(theme, Some(dark));
    let card_fill = if e.style.fill_style == FillStyle::None {
        Color::TRANSPARENT
    } else if e.style.fill == "auto" {
        look.card
    } else {
        theme.color(&e.style.fill)
    };
    let text = e
        .style
        .text_color
        .as_deref()
        .map_or(look.text, |c| theme.color(c));
    let (border, lw) = if e.style.stroke == "auto" {
        (look.border, (1.0 * z).max(0.7))
    } else {
        (
            theme.color(&e.style.stroke),
            shapes::line_width(e, z).unwrap_or(0.0),
        )
    };
    let (w, h) = (e.w * z, e.h * z);
    let radius = e.style.corner_radius * z;
    let pad = geometry::MARKDOWN_PAD * z;
    let scroll = local.scroll.unwrap_or(0.0);
    let mut inner = el().absolute(0.0, 0.0).size(w, h).clip_rounded(radius);
    if text::should_greek(geometry::MARKDOWN_BODY, z) {
        let mut bars = Shape::new();
        let pad_w = geometry::MARKDOWN_PAD;
        let inner_w = (e.w - 2.0 * pad_w).max(0.0);
        let inner_h = (e.h - 2.0 * pad_w).max(0.0);
        if inner_w * z >= 2.0 && inner_h * z >= 1.0 && text.a > 0.0 {
            let mut y = -scroll;
            let mut count = 0usize;
            for raw in md.text.lines() {
                if y > inner_h || count >= 96 {
                    break;
                }
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    y += geometry::MARKDOWN_GAP;
                    continue;
                }
                let heading = !md.plain && trimmed.starts_with('#');
                let (size, line_h, alpha_scale) = if heading {
                    let level = trimmed.bytes().take_while(|&b| b == b'#').count().min(6);
                    let hs = geometry::MARKDOWN_HEADINGS[level.saturating_sub(1)];
                    (hs, hs * 1.3, 0.48)
                } else {
                    (
                        geometry::MARKDOWN_BODY,
                        geometry::MARKDOWN_BODY * geometry::MARKDOWN_BODY_LINE,
                        0.34,
                    )
                };
                let content = if heading {
                    trimmed.trim_start_matches('#').trim()
                } else {
                    trimmed
                };
                let chars = content.chars().count();
                if chars == 0 {
                    y += line_h;
                    continue;
                }
                let chars_per_line = (inner_w / (size * 0.52)).max(4.0);
                let wrapped = ((chars as f32 / chars_per_line).ceil() as usize).clamp(1, 6);
                let bar_h = (size * z * 0.54).clamp(0.8, (line_h * z * 0.72).max(0.8));
                let bar_color = text.alpha((text.a * alpha_scale).clamp(0.0, 1.0));
                for l in 0..wrapped {
                    if y > inner_h || count >= 96 {
                        break;
                    }
                    if y + line_h >= 0.0 {
                        let frac = if l + 1 < wrapped {
                            0.92
                        } else {
                            let rem = chars as f32 - l as f32 * chars_per_line;
                            (rem / chars_per_line).clamp(0.22, 0.94)
                        };
                        let bw = (inner_w * frac * z).max(2.0_f32.min(inner_w * z));
                        let by = (pad_w + y) * z + (line_h * z - bar_h) * 0.5;
                        bars = bars.rect([pad, by, bw, bar_h], bar_color);
                        count += 1;
                    }
                    y += line_h;
                }
                if heading {
                    y += 0.6 * size;
                }
            }
        }
        if !bars.is_empty() {
            inner = inner.child(canvas(bars).size(w, h).absolute(0.0, 0.0).pixel_snap(false));
        }
    } else {
        let body = Markdown::new(markdown_source(md))
            .hard_breaks(md.plain)
            .render(&markdown_style(dark, &look, text, z));
        inner = inner.child(
            el().absolute(pad, pad - scroll * z)
                .w((e.w - 2.0 * geometry::MARKDOWN_PAD) * z)
                .child(body),
        );
    }
    if local.scroll.is_some() {
        inner = inner.children(markdown_overlay(e, scroll, card_fill, theme, z));
    }
    let (dy, blur, alpha) = geometry::CARD_SHADOW;
    let out = card(local, e)
        .fill(card_fill)
        .shadow(dy * z, blur * z, Color::BLACK.alpha(alpha))
        .child(inner);
    Some(
        out.child(
            el().absolute(0.0, 0.0)
                .size(w, h)
                .radius(radius)
                .border(lw, border),
        ),
    )
}

pub fn code(local: &Local, e: &Element, theme: &Theme) -> Option<El> {
    let z = local.zoom;
    let code = e.code.as_ref()?;
    let layout = geometry::code_layout(e)?;
    let app_dark = match code.theme.as_deref() {
        Some(name) => name == "dark",
        None => theme.dark,
    };
    let card_fill = if e.style.fill_style == FillStyle::None {
        Color::TRANSPARENT
    } else if e.style.fill == "auto" {
        code_theme_for(theme, Some(app_dark)).card
    } else {
        theme.color(&e.style.fill)
    };
    let dark = if code.theme.is_none() && card_fill.a > 0.5 {
        card_fill.luminance() < 0.18
    } else {
        app_dark
    };
    let look = code_theme_for(theme, Some(dark));
    let text_color = e.style.text_color.as_deref().map(|c| theme.color(c));
    let (border, lw) = if e.style.stroke == "auto" {
        (look.border, (1.0 * z).max(0.7))
    } else {
        (
            theme.color(&e.style.stroke),
            shapes::line_width(e, z).unwrap_or(0.0),
        )
    };
    let (w, h) = (e.w * z, e.h * z);
    let radius = e.style.corner_radius * z;
    let mut inner = el().absolute(0.0, 0.0).size(w, h).clip_rounded(radius);
    let top = (layout.top - e.y) * z;
    let step = layout.line_height * z;
    for line in &code.highlight {
        let line = *line as usize;
        if (1..=layout.visible).contains(&line) {
            inner = inner.child(
                el().absolute(0.0, top + (line - 1) as f32 * step)
                    .size(w, step)
                    .fill(look.band),
            );
        }
    }
    // Window dots, title and language.
    let mut dots = Shape::new();
    for (i, color) in ["#ff5f57", "#febc2e", "#28c840"].iter().enumerate() {
        let at = [(18.0 + i as f32 * 15.0) * z, TITLE_BAR * 0.5 * z];
        dots = dots.fill(
            geometry::ellipse(at, [4.6 * z, 4.6 * z], 0.05),
            rune::color::hex(color).expect("a constant colour"),
        );
    }
    inner = inner.child(canvas(dots).size(w, TITLE_BAR * z).absolute(0.0, 0.0));
    if text::should_greek(layout.font_size, z) {
        let mut bars = Shape::new();
        let faint_color = text_color.unwrap_or(look.faint);
        let body_color = text_color.unwrap_or(look.text);
        if let Some(title) = code.title.as_deref()
            && let Some(first) = title
                .lines()
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && faint_color.a > 0.0
        {
            let room = (e.w - 84.0).max(0.0);
            if room * z >= 2.0 {
                let bh = (12.0 * z * 0.5).clamp(0.8, (TITLE_BAR * z * 0.45).max(0.8));
                let bw = ((first.chars().count() as f32 * 6.5).min(room) * z)
                    .clamp(2.0_f32.min(room * z), room * z);
                let by = (TITLE_BAR * z - bh) * 0.5;
                bars = bars.rect(
                    [68.0 * z, by, bw, bh],
                    faint_color.alpha((faint_color.a * 0.4).clamp(0.0, 1.0)),
                );
            }
        }
        if layout.visible > 0 && body_color.a > 0.0 {
            let bar_color = body_color.alpha((body_color.a * text::GREEK_ALPHA).clamp(0.0, 1.0));
            let char_w = layout.font_size * 0.56;
            let bh = (layout.font_size * z * 0.52).clamp(0.8, (step * 0.7).max(0.8));
            let right_edge = (e.w - 12.0).max(0.0) * z;
            for (i, raw) in code
                .text
                .split('\n')
                .take(layout.visible.min(80))
                .enumerate()
            {
                let line = raw.trim_end_matches('\r');
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let mut indent = 0usize;
                for ch in line.chars() {
                    match ch {
                        ' ' => indent += 1,
                        '\t' => indent += 4,
                        _ => break,
                    }
                }
                let x = ((layout.left - e.x) + indent as f32 * char_w) * z;
                let max_w = (right_edge - x).max(0.0);
                if max_w < 1.5 {
                    continue;
                }
                let bw =
                    (trimmed.chars().count() as f32 * char_w * z).clamp(2.0_f32.min(max_w), max_w);
                let by = top + i as f32 * step + (step - bh) * 0.5;
                bars = bars.rect([x, by, bw, bh], bar_color);
            }
        }
        if !bars.is_empty() {
            inner = inner.child(canvas(bars).size(w, h).absolute(0.0, 0.0).pixel_snap(false));
        }
    } else {
        let lang = code.lang.as_deref().unwrap_or("");
        let caption = match &code.link {
            Some(_) if lang.is_empty() => "linked to file".to_owned(),
            Some(_) => format!("{lang} · linked to file"),
            None => lang.to_owned(),
        };
        let mono = |size: f32| {
            TextStyle::new(size * z, 400.0)
                .family(Family::Mono)
                .lh(TITLE_BAR * z)
                .optical_size(size)
        };
        let small = Type {
            font: Font::Sans,
            size: 11.0,
            weight: 450.0,
            italic: false,
        };
        let caption_width = if caption.is_empty() || e.w < 200.0 {
            0.0
        } else {
            text::advance(&caption, small).min(e.w * 0.4)
        };
        if text::drawable(z * 11.0) {
            if let Some(title) = code.title.as_deref() {
                let room = e.w - 84.0 - caption_width;
                if room > 20.0 {
                    inner = inner.child(
                        label(title.lines().next().unwrap_or(""))
                            .font(mono(12.0))
                            .color(text_color.unwrap_or(look.faint))
                            .truncate()
                            .w(room * z)
                            .absolute(68.0 * z, 0.0),
                    );
                }
            }
            if caption_width > 0.0 {
                inner = inner.child(
                    label(caption)
                        .font(
                            TextStyle::new(11.0 * z, 450.0)
                                .lh(TITLE_BAR * z)
                                .optical_size(11.0),
                        )
                        .color(text_color.unwrap_or(look.faint))
                        .truncate()
                        .w((caption_width + 2.0) * z)
                        .absolute((e.w - 16.0 - caption_width) * z, 0.0),
                );
            }
            if text::drawable(layout.font_size * z) && layout.visible > 0 {
                inner = inner.children(code_lines(local, e, &layout, &look, text_color));
            }
        }
    }
    let (dy, blur, alpha) = geometry::CARD_SHADOW;
    let mut out =
        card(local, e)
            .fill(card_fill)
            .shadow(dy * z, blur * z, Color::BLACK.alpha(alpha));
    out = out.child(inner);
    Some(
        out.child(
            el().absolute(0.0, 0.0)
                .size(w, h)
                .radius(radius)
                .border(lw, border),
        ),
    )
}

/// Line numbers and highlighted code, only as many lines as show.
fn code_lines(
    local: &Local,
    e: &Element,
    layout: &geometry::CodeLayout,
    look: &CodeTheme,
    text_color: Option<Color>,
) -> Vec<El> {
    let z = local.zoom;
    let Some(code) = &e.code else {
        return Vec::new();
    };
    let style = TextStyle::new(layout.font_size * z, 400.0)
        .family(Family::Mono)
        .lh(layout.line_height * z)
        .optical_size(layout.font_size);
    // Nothing past the card's edge is worth shaping.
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
        look.syntax.spans(
            &syntax::Highlighter::builtin().highlight(code.lang.as_deref(), &body),
            0,
        )
    };
    let top = (layout.top - e.y) * z;
    let mut out = Vec::new();
    // Each line is its own text at an exact height, so anchors and bands stay on it.
    let mut start = 0;
    for (i, line) in shown.iter().enumerate() {
        let end = start + line.len();
        let local_spans: Vec<rune::Span> = spans
            .iter()
            .filter(|s| (s.start as usize) < end && (s.end as usize) > start)
            .map(|s| {
                let mut s = s.clone();
                s.start = (s.start as usize).max(start).saturating_sub(start) as u32;
                s.end = ((s.end as usize).min(end) - start) as u32;
                s
            })
            .collect();
        let y = top + i as f32 * layout.line_height * z;
        if code.line_numbers {
            let width = layout.left - e.x - layout.font_size * 1.2;
            out.push(
                el().absolute(0.0, y)
                    .size(width.max(1.0) * z, layout.line_height * z)
                    .justify_end()
                    .child(
                        label((code.start_line as usize + i).to_string())
                            .font(style)
                            .color(text_color.unwrap_or(look.faint)),
                    ),
            );
        }
        if !line.is_empty() {
            let line = rich(line.clone(), local_spans)
                .font(style)
                .color(text_color.unwrap_or(look.text))
                .absolute((layout.left - e.x) * z, y)
                // Wider than any shown line, so it never wraps.
                .w((e.w * 2.0 + 400.0) * z);
            out.push(line);
        }
        start = end + 1;
    }
    out
}

#[allow(dead_code)]
pub fn image(local: &Local, e: &Element, theme: &Theme, picture: Option<&Picture>) -> Option<El> {
    image_with_fallback(local, e, theme, picture, None)
}

/// Like [`image`], with the unprocessed picture available as a fail-closed fallback while the
/// processed picture with obscure regions is not ready.
pub fn image_with_fallback(
    local: &Local,
    e: &Element,
    theme: &Theme,
    picture: Option<&Picture>,
    plain: Option<&Picture>,
) -> Option<El> {
    let z = local.zoom;
    let data = e.image.as_ref()?;
    let (w, h) = (e.w * z, e.h * z);
    let radius = e.style.corner_radius * z;
    let mut out = card(local, e);
    // The processed picture is what gets drawn. While it is loading or failed, a picture with
    // obscure regions may draw the unprocessed texture instead, but only under opaque neutral
    // boxes over every hidden region; the original pixels there are never drawn.
    let (pixels, obscure_boxes) = match picture {
        Some(Picture::Ready(image)) => (Some(image.pixels().clone()), false),
        _ if !data.obscure.is_empty() => match plain {
            Some(Picture::Ready(image)) => (Some(image.pixels().clone()), true),
            _ => (None, false),
        },
        _ => (None, false),
    };
    match pixels {
        Some(pixels) => {
            // The whole picture is laid out and the crop is the window onto it.
            let [cx, cy, cw, ch] = data.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let (fw, fh) = (w / cw.max(0.001), h / ch.max(0.001));
            let mut window = el()
                .absolute(0.0, 0.0)
                .size(w, h)
                .clip_rounded(radius)
                .child(
                    el().absolute(-cx * fw, -cy * fh)
                        .size(fw, fh)
                        .pixels(&pixels),
                );
            if obscure_boxes {
                let fallback = rune::color::hex("#8a8f98").expect("a constant colour");
                for region in &data.obscure {
                    let [rx, ry, rw, rh] = region.rect;
                    window = window.child(
                        el().absolute((rx - cx) * fw, (ry - cy) * fh)
                            .size(rw * fw, rh * fh)
                            .fill(fallback),
                    );
                }
            }
            for [rx, ry, rw, rh] in &data.redact {
                window = window.child(
                    el().absolute((rx - cx) * fw, (ry - cy) * fh)
                        .size(rw * fw, rh * fh)
                        .fill(Color::BLACK),
                );
            }
            // The spotlight leaves its area lit and dims the rest of the picture.
            if let Some([sx, sy, sw, sh]) = data.spotlight {
                let (l, t) = ((sx - cx) * fw, (sy - cy) * fh);
                let (r, b) = (l + sw * fw, t + sh * fh);
                let dim = Color::BLACK.alpha(SPOTLIGHT_DIM);
                let parts = [
                    (0.0, 0.0, w, t.max(0.0)),
                    (0.0, b, w, (h - b).max(0.0)),
                    (0.0, t, l.max(0.0), (b - t).max(0.0)),
                    (r, t, (w - r).max(0.0), (b - t).max(0.0)),
                ];
                for (x, y, pw, ph) in parts {
                    window = window.child(el().absolute(x, y).size(pw, ph).fill(dim));
                }
            }
            out = out.child(window);
        }
        None => {
            let reason = match picture {
                Some(Picture::Ready(_)) => picture,
                _ => plain
                    .filter(|p| matches!(p, Picture::Broken(_)))
                    .or(picture),
            };
            out = out.child(placeholder(e, theme, reason, z));
        }
    }
    let ink = theme.color(&e.style.stroke);
    if let Some(lw) = shapes::line_width(e, z).filter(|_| ink.a > 0.0) {
        out = out.child(
            el().absolute(0.0, 0.0)
                .size(w, h)
                .radius(radius)
                .border(lw, ink),
        );
    }
    Some(out)
}

fn placeholder(e: &Element, theme: &Theme, picture: Option<&Picture>, z: f32) -> El {
    let alt = e
        .image
        .as_ref()
        .and_then(|i| i.alt.as_deref())
        .filter(|a| !a.trim().is_empty());
    let state = match picture {
        Some(Picture::Broken(why)) => why.as_str(),
        Some(Picture::Loading) => "Loading image…",
        _ => "Image",
    };
    let mut stand_in = e.clone();
    (stand_in.x, stand_in.y) = (0.0, 0.0);
    stand_in.kind = "rect".into();
    stand_in.label = Some(match alt {
        Some(alt) => format!("{alt}\n{state}"),
        None => state.to_owned(),
    });
    stand_in.style.font_size = None;
    let mut out = el()
        .absolute(0.0, 0.0)
        .size(e.w * z, e.h * z)
        .radius(e.style.corner_radius * z)
        .fill(theme.ink.alpha(0.05))
        .border((1.5 * z).max(1.0), theme.muted.alpha(0.6))
        .border_dash(6.0 * z, 4.0 * z);
    let color = e
        .style
        .text_color
        .as_deref()
        .map_or(theme.muted, |c| theme.color(c));
    if text::should_greek(geometry::font_size(&stand_in), z) {
        if let Some(bars) = text::greek_in_box(&stand_in, color, z) {
            out = out.child(bars.absolute(0.0, 0.0));
        }
    } else if let Some(placed) = text::place(&stand_in) {
        out = out.child(placed.el(z, color, [0.0, 0.0]));
    }
    out
}
