//! The `uml_class` element: a class box with stereotypes, attributes, operations and enum
//! literals. Its saved data is structured ([`crate::scene::UmlClassData`]), and it registers as a
//! source element (DS1) so render, export, replay, inspect, search and marks all use ordinary
//! children with no extra hooks in those passes.
use crate::geometry::{self, Point};
use crate::render::text::{self, Type};
use crate::scene::{Align, ClassKind, Element, Font, Member, Style, UmlClassData};
use crate::source_element::{Ctx, SourceError, SourceKind};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use uuid::Uuid;

/// Largest number of members one class may carry.
pub const MAX_MEMBERS: usize = 500;
/// Largest number of characters in a member's text, stereotype or name.
pub const MAX_MEMBER_CHARS: usize = 500;
/// Padding inside the box, top/bottom of each compartment and left/right of each row.
pub const PAD_X: f32 = 10.0;
pub const PAD_Y: f32 = 8.0;
/// Font sizes in world units; row height follows the text metrics.
pub const HEADER_SIZE: f32 = 15.0;
pub const STEREO_SIZE: f32 = 10.5;
pub const MEMBER_SIZE: f32 = 12.0;
const UNDERLINE_WIDTH: f32 = 1.0;

/// A fresh stable member id: `m_` plus eight hex characters, unique within the class that calls it.
pub fn new_member_id(taken: &HashSet<String>) -> String {
    loop {
        let id = format!("m_{}", &Uuid::new_v4().simple().to_string()[..8]);
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// A sample class for a newly inserted `uml_class` element.
pub fn sample_data() -> UmlClassData {
    UmlClassData {
        name: "Order".into(),
        kind: ClassKind::Class,
        stereotypes: Vec::new(),
        attributes: vec![Member {
            id: format!("m_{}", &Uuid::new_v4().simple().to_string()[..8]),
            text: "- id: OrderId".into(),
            is_static: false,
            is_abstract: false,
        }],
        operations: vec![Member {
            id: format!("m_{}", &Uuid::new_v4().simple().to_string()[..8]),
            text: "+ place(): void".into(),
            is_static: false,
            is_abstract: false,
        }],
        literals: Vec::new(),
        hide_empty: true,
    }
}

/// A new member for a class, with a fresh id not already in `data`.
pub fn new_member(data: &UmlClassData, text: impl Into<String>) -> Member {
    let taken: HashSet<String> = data.members().map(|m| m.id.clone()).collect();
    Member {
        id: new_member_id(&taken),
        text: text.into(),
        is_static: false,
        is_abstract: false,
    }
}

fn class_font(e: &Element) -> Font {
    e.style.font.unwrap_or(Font::Sans)
}

fn text_look(font: Font, size: f32, weight: f32, italic: bool) -> Type {
    Type {
        font,
        size,
        weight,
        italic,
    }
}

fn stereo_look(font: Font) -> Type {
    text_look(font, STEREO_SIZE, 550.0, false)
}

fn header_look(font: Font, data: &UmlClassData) -> Type {
    text_look(font, HEADER_SIZE, 700.0, data.kind == ClassKind::Abstract)
}

fn member_look(font: Font, italic: bool) -> Type {
    text_look(font, MEMBER_SIZE, 550.0, italic)
}

/// The stereotype words the box shows: the person's, then a `«kind»` derived from the class kind
/// unless that same word is already written.
fn shown_stereotypes(data: &UmlClassData) -> Vec<String> {
    let mut out: Vec<String> = data
        .stereotypes
        .iter()
        .map(|s| strip_guillemets(s).trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if data.kind != ClassKind::Class {
        let word = data.kind.name().to_owned();
        if !out.iter().any(|s| s.eq_ignore_ascii_case(&word)) {
            out.push(word);
        }
    }
    out
}

fn strip_guillemets(s: &str) -> &str {
    s.trim().trim_start_matches('«').trim_end_matches('»')
}

fn styled_stereotype(s: &str) -> String {
    if s.starts_with('«') && s.ends_with('»') {
        s.to_owned()
    } else {
        format!("«{}»", strip_guillemets(s).trim())
    }
}

/// Clips one line to `width`, ending it with an ellipsis when it does not fit.
fn clip_text(content: &str, look: Type, width: f32) -> (String, bool) {
    if text::advance(content, look) <= width {
        return (content.to_owned(), false);
    }
    let ellipsis = "…";
    let room = width - text::advance(ellipsis, look);
    if room <= 0.0 {
        return (ellipsis.to_owned(), true);
    }
    let ends: Vec<usize> = content
        .char_indices()
        .map(|(i, ch)| i + ch.len_utf8())
        .collect();
    let mut lo = 0usize;
    let mut hi = ends.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if text::advance(&content[..ends[mid]], look) <= room {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let best = if lo > 0 { ends[lo - 1] } else { 0 };
    let mut out = content[..best].to_owned();
    out.push('…');
    (out, true)
}

#[derive(Clone)]
struct TextLine {
    text: String,
    rect: [f32; 4],
    size: f32,
    weight: f32,
    align: Align,
    bold: bool,
    italic: bool,
}

#[derive(Clone)]
struct RowInfo {
    id: String,
    text: String,
    rect: [f32; 4],
    is_static: bool,
    is_abstract: bool,
}

#[derive(Clone)]
struct ClassLayout {
    stereotypes: Vec<TextLine>,
    name: TextLine,
    rows: Vec<RowInfo>,
    dividers: Vec<f32>,
    height: f32,
    clipped: Vec<String>,
}

const LAYOUT_CACHE_LIMIT: usize = 512;

#[derive(Default)]
struct ClassLayoutCache {
    map: HashMap<u64, ClassLayout>,
    order: VecDeque<u64>,
}

thread_local! {
    static LAYOUT_CACHE: RefCell<ClassLayoutCache> = RefCell::default();
}

fn layout_key(data: &UmlClassData, width: f32, font: Font) -> u64 {
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    width.max(1.0).to_bits().hash(&mut h);
    std::mem::discriminant(&font).hash(&mut h);
    h.finish()
}

fn line_height(size: f32) -> f32 {
    size * text::LINE
}

fn layout_at(data: &UmlClassData, x: f32, y: f32, width: f32, font: Font) -> ClassLayout {
    let key = layout_key(data, width, font);
    let mut layout = LAYOUT_CACHE
        .with_borrow(|c| c.map.get(&key).cloned())
        .unwrap_or_else(|| {
            let built = layout_local(data, width, font);
            LAYOUT_CACHE.with_borrow_mut(|c| {
                if !c.map.contains_key(&key) {
                    if c.map.len() >= LAYOUT_CACHE_LIMIT {
                        let drop_n = LAYOUT_CACHE_LIMIT / 2;
                        for _ in 0..drop_n {
                            if let Some(old) = c.order.pop_front() {
                                c.map.remove(&old);
                            }
                        }
                    }
                    c.order.push_back(key);
                    c.map.insert(key, built.clone());
                }
            });
            built
        });
    if x != 0.0 || y != 0.0 {
        for s in &mut layout.stereotypes {
            s.rect[0] += x;
            s.rect[1] += y;
        }
        layout.name.rect[0] += x;
        layout.name.rect[1] += y;
        for row in &mut layout.rows {
            row.rect[0] += x;
            row.rect[1] += y;
        }
        for div in &mut layout.dividers {
            *div += y;
        }
    }
    layout
}

fn layout_local(data: &UmlClassData, width: f32, font: Font) -> ClassLayout {
    let (x, y) = (0.0_f32, 0.0_f32);
    let width = width.max(1.0);
    let inner = (width - 2.0 * PAD_X).max(1.0);
    let mut y_cursor = y + PAD_Y;
    let mut clipped = Vec::new();

    let mut stereotypes = Vec::new();
    for word in shown_stereotypes(data) {
        let full = styled_stereotype(&word);
        let look = stereo_look(font);
        let (display, cut) = clip_text(&full, look, inner);
        if cut {
            clipped.push(full.clone());
        }
        let h = line_height(STEREO_SIZE);
        let rect = [x + PAD_X, y_cursor, inner, h];
        stereotypes.push(TextLine {
            text: display,
            rect,
            size: STEREO_SIZE,
            weight: 550.0,
            align: Align::Center,
            bold: false,
            italic: false,
        });
        y_cursor += h;
    }

    let name_look = header_look(font, data);
    let (name_text, name_clipped) = clip_text(&data.name, name_look, inner);
    if name_clipped {
        clipped.push(data.name.clone());
    }
    let name_h = line_height(HEADER_SIZE);
    let name = TextLine {
        text: name_text,
        rect: [x + PAD_X, y_cursor, inner, name_h],
        size: HEADER_SIZE,
        weight: 700.0,
        align: Align::Center,
        bold: true,
        italic: name_look.italic,
    };
    y_cursor += name_h;
    // Bottom padding of the name compartment.
    y_cursor += PAD_Y;

    let sections: [(&[Member], bool); 3] = [
        (
            &data.literals,
            data.kind == ClassKind::Enum || !data.literals.is_empty(),
        ),
        (&data.attributes, true),
        (&data.operations, true),
    ];
    let mut rows = Vec::new();
    let mut dividers = Vec::new();
    let row_h = line_height(MEMBER_SIZE);
    for (members, applies) in sections {
        if !applies {
            continue;
        }
        let visible = !members.is_empty() || !data.hide_empty;
        if !visible {
            continue;
        }
        dividers.push(y_cursor);
        y_cursor += 1.0;
        y_cursor += PAD_Y;
        for member in members {
            let look = member_look(font, member.is_abstract);
            let (display, cut) = clip_text(&member.text, look, inner);
            if cut {
                clipped.push(member.text.clone());
            }
            let rect = [x + PAD_X, y_cursor, inner, row_h];
            let _ = cut;
            rows.push(RowInfo {
                id: member.id.clone(),
                text: display,
                rect,
                is_static: member.is_static,
                is_abstract: member.is_abstract,
            });
            y_cursor += row_h;
        }
        y_cursor += PAD_Y;
    }
    if rows.is_empty() && dividers.is_empty() {
        // Keep at least the name compartment's bottom padding out of the height.
        y_cursor -= PAD_Y;
    }
    ClassLayout {
        stereotypes,
        name,
        rows,
        dividers,
        height: y_cursor.max(32.0),
        clipped,
    }
}

/// The natural height of a class box at `width` for its current data.
pub fn natural_height(data: &UmlClassData, width: f32) -> f32 {
    layout_at(data, 0.0, 0.0, width, Font::Sans).height
}

/// Updates a class box's height to its content, keeping its top-left corner fixed.
pub fn sync_height(e: &mut Element) {
    if let Some(data) = e.uml_class.as_ref() {
        let font = class_font(e);
        e.h = if font == Font::Sans {
            natural_height(data, e.w)
        } else {
            layout_at(data, 0.0, 0.0, e.w, font).height
        };
    }
}

/// The width a class needs so no name, stereotype or member is clipped, clipped at 4000.
pub fn needed_width(e: &Element) -> f32 {
    let Some(data) = e.uml_class.as_ref() else {
        return e.w;
    };
    let mut widest = 0.0_f32;
    let font = class_font(e);
    let stereo = stereo_look(font);
    for word in shown_stereotypes(data) {
        widest = widest.max(text::advance(&styled_stereotype(&word), stereo));
    }
    widest = widest.max(text::advance(&data.name, header_look(font, data)));
    for member in data.members() {
        let look = member_look(font, member.is_abstract);
        widest = widest.max(text::advance(&member.text, look));
    }
    (widest + 2.0 * PAD_X).ceil().clamp(60.0, 4_000.0)
}

/// The full labels that are clipped in the box at its current width.
pub fn clipped_labels(e: &Element) -> Vec<String> {
    let Some(data) = e.uml_class.as_ref() else {
        return Vec::new();
    };
    layout_at(data, e.x, e.y, e.w, class_font(e)).clipped
}

/// The world rectangle of a member's row, when the member exists.
pub fn member_row(e: &Element, member_id: &str) -> Option<[f32; 4]> {
    let data = e.uml_class.as_ref()?;
    layout_at(data, e.x, e.y, e.w, class_font(e))
        .rows
        .into_iter()
        .find(|r| r.id == member_id)
        .map(|r| r.rect)
}

/// The member whose row contains `point` (world coordinates), if any.
pub fn member_at(e: &Element, point: Point) -> Option<String> {
    if e.kind != "uml_class" {
        return None;
    }
    let local = geometry::rotate(point, geometry::centre(e), -e.rotation);
    let data = e.uml_class.as_ref()?;
    layout_at(data, e.x, e.y, e.w, class_font(e))
        .rows
        .into_iter()
        .find(|row| {
            local[0] >= row.rect[0]
                && local[0] <= row.rect[0] + row.rect[2]
                && local[1] >= row.rect[1]
                && local[1] <= row.rect[1] + row.rect[3]
        })
        .map(|row| row.id)
}

fn text_style(color: Option<&str>, opacity: f32, look: Type, align: Align, bold: bool) -> Style {
    Style {
        stroke: color.map(str::to_owned).unwrap_or_else(|| "auto".into()),
        fill: "transparent".into(),
        stroke_width: 0.0,
        font: Some(look.font),
        font_size: Some(look.size),
        align: Some(align),
        text_color: color.map(str::to_owned),
        bold,
        italic: look.italic,
        opacity,
        corner_radius: 0.0,
        ..Style::default()
    }
}

fn line_style(color: &str, width: f32, opacity: f32, dash: crate::scene::Dash) -> Style {
    Style {
        stroke: color.to_owned(),
        fill: "transparent".into(),
        stroke_width: width,
        corner_radius: 0.0,
        dash,
        opacity,
        ..Style::default()
    }
}

fn make_text(e: &Element, id: String, line: &TextLine, color: Option<&str>) -> Element {
    let mut child = Element::new("text", 0.0, 0.0);
    child.id = id;
    child.x = line.rect[0];
    child.y = line.rect[1];
    child.w = line.rect[2];
    child.h = line.rect[3];
    child.label = Some(line.text.clone());
    child.style = text_style(
        color,
        e.style.opacity,
        Type {
            font: class_font(e),
            size: line.size,
            weight: line.weight,
            italic: line.italic,
        },
        line.align,
        line.bold,
    );
    child.hand = e.hand;
    child
}

fn contrasting_text_color(e: &Element, theme: &crate::render::Theme) -> Option<String> {
    if let Some(explicit) = e.style.text_color.as_deref() {
        return Some(explicit.to_owned());
    }
    if e.style.fill_style == crate::scene::FillStyle::None {
        return None;
    }
    let raw = e.style.fill.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("transparent") || raw.eq_ignore_ascii_case("none")
    {
        return None;
    }
    let bg = theme.fill(e);
    (bg.a >= 0.5).then(|| crate::contrast::color_to_hex(theme.on(bg)))
}

/// Expands the class into ordinary elements: the box, header texts, dividers, member rows and
/// static underlines. Uses the default light theme when no active theme is supplied; prefer
/// [`expand_with_theme`] when rendering.
pub fn expand(e: &Element) -> Result<Vec<Element>, SourceError> {
    expand_with_theme(e, &crate::render::Theme::on_paper(None, false))
}

/// Expands the class using `theme` so standalone text and underline children stay legible on any
/// opaque fill and theme.
pub fn expand_with_theme(
    e: &Element,
    theme: &crate::render::Theme,
) -> Result<Vec<Element>, SourceError> {
    let Some(data) = e.uml_class.as_ref() else {
        return Err(SourceError::new("this class has no class data"));
    };
    let font = class_font(e);
    let layout = layout_at(data, e.x, e.y, e.w, font);
    let text_color = contrasting_text_color(e, theme);
    let mut children = Vec::new();

    let mut box_child = Element::new("rect", 0.0, 0.0);
    box_child.id = format!("{}/box", e.id);
    box_child.x = e.x;
    box_child.y = e.y;
    box_child.w = e.w;
    box_child.h = e.h;
    box_child.style = e.style.clone();
    box_child.hand = e.hand;
    box_child.label = None;
    children.push(box_child);

    for (i, stereo) in layout.stereotypes.iter().enumerate() {
        children.push(make_text(
            e,
            format!("{}/stereotype/{i}", e.id),
            stereo,
            text_color.as_deref(),
        ));
    }
    children.push(make_text(
        e,
        format!("{}/name", e.id),
        &layout.name,
        text_color.as_deref(),
    ));

    let divider_color = e.style.stroke.clone();
    for (i, y) in layout.dividers.iter().enumerate() {
        let mut line = Element::new("line", 0.0, 0.0);
        line.id = format!("{}/divider/{i}", e.id);
        line.x = e.x;
        line.y = *y;
        line.w = e.w;
        line.h = 0.0;
        line.points = vec![[0.0, 0.0], [e.w, 0.0]];
        line.style = line_style(
            &divider_color,
            1.0,
            e.style.opacity,
            crate::scene::Dash::Solid,
        );
        line.hand = e.hand;
        children.push(line);
    }

    for row in &layout.rows {
        let look = member_look(font, row.is_abstract);
        let line = TextLine {
            text: row.text.clone(),
            rect: row.rect,
            size: MEMBER_SIZE,
            weight: 550.0,
            align: Align::Left,
            bold: false,
            italic: row.is_abstract,
        };
        let child = make_text(
            e,
            format!("{}/member/{}", e.id, row.id),
            &line,
            text_color.as_deref(),
        );
        children.push(child);
        if row.is_static {
            let used = text::advance(&row.text, look).min(row.rect[2]).max(1.0);
            let underline_y = row.rect[1] + row.rect[3] * 0.86;
            let mut underline = Element::new("line", 0.0, 0.0);
            underline.id = format!("{}/underline/{}", e.id, row.id);
            underline.x = row.rect[0];
            underline.y = underline_y;
            underline.w = used;
            underline.h = 0.0;
            underline.points = vec![[0.0, 0.0], [used, 0.0]];
            let color = text_color.clone().unwrap_or_else(|| "auto".into());
            underline.style = line_style(
                &color,
                UNDERLINE_WIDTH,
                e.style.opacity,
                crate::scene::Dash::Solid,
            );
            underline.hand = e.hand;
            children.push(underline);
        }
    }
    Ok(children)
}

/// The member row's edge midpoint that faces `towards`, for connector attachment.
fn mark_side_point(e: &Element, row: &RowInfo, towards: Option<Point>) -> Point {
    let centre_x = e.x + e.w / 2.0;
    let right = towards.is_none_or(|towards| towards[0] >= centre_x);
    let x = if right { e.x + e.w } else { e.x };
    let y = row.rect[1] + row.rect[3] / 2.0;
    geometry::rotate([x, y], geometry::centre(e), e.rotation)
}

fn mark_row(e: &Element, id: &str) -> Option<RowInfo> {
    let data = e.uml_class.as_ref()?;
    layout_at(data, e.x, e.y, e.w, class_font(e))
        .rows
        .into_iter()
        .find(|row| row.id == id)
}

/// All member ids in display order.
pub fn mark_ids(e: &Element) -> Vec<String> {
    e.uml_class
        .as_ref()
        .map(|d| d.members().map(|m| m.id.clone()).collect())
        .unwrap_or_default()
}

/// The default point of a member mark: the midpoint of the row's right edge.
pub fn mark_point(e: &Element, id: &str) -> Option<Point> {
    mark_row(e, id).map(|row| mark_side_point(e, &row, None))
}

/// The member mark facing `towards`: the row's left or right edge midpoint.
pub fn mark_toward(e: &Element, id: &str, towards: Point) -> Option<Point> {
    let local_towards = geometry::rotate(towards, geometry::centre(e), -e.rotation);
    mark_row(e, id).map(|row| mark_side_point(e, &row, Some(local_towards)))
}

/// The member whose row mark is nearest `at` within `within` world units.
pub fn nearest_mark(e: &Element, at: Point, within: f32) -> Option<String> {
    let data = e.uml_class.as_ref()?;
    let local = geometry::rotate(at, geometry::centre(e), -e.rotation);
    layout_at(data, e.x, e.y, e.w, class_font(e))
        .rows
        .into_iter()
        .filter_map(|row| {
            let y = row.rect[1] + row.rect[3] / 2.0;
            let left = [e.x, y];
            let right = [e.x + e.w, y];
            let d = ((left[0] - local[0]).powi(2) + (left[1] - local[1]).powi(2))
                .sqrt()
                .min(((right[0] - local[0]).powi(2) + (right[1] - local[1]).powi(2)).sqrt());
            (d <= within).then_some((d, row.id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// The member whose id or name matches `name`: a member id, or the leading name of its text
/// (after a visibility sign such as `+` or `-`, before `(` or `:` or whitespace).
pub fn member_by_name<'a>(data: &'a UmlClassData, name: &str) -> Option<&'a Member> {
    let wanted = name.trim();
    if wanted.is_empty() {
        return None;
    }
    data.members()
        .find(|m| m.id == wanted)
        .or_else(|| data.members().find(|m| member_name(&m.text) == wanted))
        .or_else(|| data.members().find(|m| m.text.trim() == wanted))
}

fn member_name(text: &str) -> &str {
    let trimmed = text.trim();
    let trimmed = trimmed
        .strip_prefix(['+', '-', '#', '~', '/'])
        .unwrap_or(trimmed)
        .trim_start();
    let end = trimmed.find(['(', ':', ' ', '\t']).unwrap_or(trimmed.len());
    &trimmed[..end]
}

/// Converts a class to the text editor's format.
pub fn editor_text(e: &Element) -> Option<String> {
    let data = e.uml_class.as_ref()?;
    let mut lines = Vec::new();
    let mut header = String::new();
    for stereo in &data.stereotypes {
        let word = strip_guillemets(stereo).trim();
        if !word.is_empty() {
            header.push_str(&format!("«{word}» "));
        }
    }
    header.push_str(&data.name);
    lines.push(header);
    if !data.kind.is_default() {
        lines.push(format!("kind {}", data.kind.name()));
    }
    if !data.hide_empty {
        lines.push("hide_empty false".into());
    }
    let member_line = |(index, member): (usize, &Member)| {
        let mut flags = Vec::new();
        if member.is_static {
            flags.push("static");
        }
        if member.is_abstract {
            flags.push("abstract");
        }
        let suffix = if flags.is_empty() {
            String::new()
        } else {
            format!(" {{{}}}", flags.join(" "))
        };
        format!("#{} {}{}", index + 1, member.text, suffix)
    };
    lines.push("--".into());
    for (index, member) in data.attributes.iter().enumerate() {
        lines.push(member_line((index, member)));
    }
    lines.push("--".into());
    let offset = data.attributes.len();
    for (index, member) in data.operations.iter().enumerate() {
        lines.push(member_line((offset + index, member)));
    }
    if data.kind == ClassKind::Enum || !data.literals.is_empty() {
        lines.push("--".into());
        let offset = offset + data.operations.len();
        for (index, member) in data.literals.iter().enumerate() {
            lines.push(member_line((offset + index, member)));
        }
    }
    Some(lines.join("\n"))
}

fn parse_name_line(line: &str) -> (Vec<String>, String) {
    let mut rest = line.trim();
    let mut stereotypes = Vec::new();
    while rest.starts_with('«') {
        let Some(end) = rest.find('»') else {
            break;
        };
        let word = rest['«'.len_utf8()..end].trim();
        if !word.is_empty() {
            stereotypes.push(strip_guillemets(word).trim().to_owned());
        }
        rest = rest[end + '»'.len_utf8()..].trim_start();
    }
    (stereotypes, rest.trim().to_owned())
}

fn split_member_flags(body: &str) -> (String, bool, bool) {
    let trimmed = body.trim();
    if let Some(start) = trimmed.rfind('{')
        && trimmed.ends_with('}')
    {
        let inner = &trimmed[start + 1..trimmed.len() - 1];
        let tokens: Vec<&str> = inner
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .collect();
        if !tokens.is_empty() && tokens.iter().all(|t| matches!(*t, "static" | "abstract")) {
            let text = trimmed[..start].trim_end().to_owned();
            if !text.is_empty() {
                return (
                    text,
                    tokens.contains(&"static"),
                    tokens.contains(&"abstract"),
                );
            }
        }
    }
    (trimmed.to_owned(), false, false)
}

fn parse_member_line(
    line_no: usize,
    line: &str,
    old_flat: &[Member],
    used_markers: &mut HashSet<usize>,
    used_ids: &mut HashSet<String>,
) -> Result<Member, String> {
    let text = line.trim();
    let (id, body) = if let Some(rest) = text.strip_prefix('#') {
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if digits == 0 {
            return Err(format!(
                "line {line_no}: # needs a member number, or omit it for a new member"
            ));
        }
        let Ok(number) = rest[..digits].parse::<usize>() else {
            return Err(format!("line {line_no}: invalid member marker"));
        };
        if number == 0 || number > old_flat.len() {
            return Err(format!(
                "line {line_no}: unknown member marker #{number}; reopen the editor and keep each #number once"
            ));
        }
        if !used_markers.insert(number) {
            return Err(format!(
                "line {line_no}: repeated member marker #{number}; keep each #number once"
            ));
        }
        let after = rest[digits..].trim_start();
        (old_flat[number - 1].id.clone(), after)
    } else {
        let taken: HashSet<String> = old_flat
            .iter()
            .map(|m| m.id.clone())
            .chain(used_ids.iter().cloned())
            .collect();
        (new_member_id(&taken), text)
    };
    let (member_text, is_static, is_abstract) = split_member_flags(body);
    if member_text.trim().is_empty() {
        return Err(format!("line {line_no}: a member needs text"));
    }
    if member_text.chars().count() > MAX_MEMBER_CHARS {
        return Err(format!(
            "line {line_no}: a member may have at most {MAX_MEMBER_CHARS} characters"
        ));
    }
    if !used_ids.insert(id.clone()) {
        return Err(format!("line {line_no}: duplicate member id {id}"));
    }
    Ok(Member {
        id,
        text: member_text,
        is_static,
        is_abstract,
    })
}

/// Parses the editor's text format against an existing class element, preserving the stable ids
/// named by `#number` markers and giving unmarked lines fresh ids.
pub fn parse_editor(e: &Element, text: &str) -> Result<UmlClassData, String> {
    let old = e
        .uml_class
        .as_ref()
        .ok_or_else(|| "This element is not a UML class.".to_owned())?;
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.first().copied().unwrap_or("");
    let (stereotypes, name) = parse_name_line(first);
    let mut kind = ClassKind::Class;
    let mut hide_empty = true;
    let mut section = 0usize;
    let mut sections: Vec<Vec<(usize, &str)>> = vec![Vec::new(), Vec::new()];
    for (idx, line) in lines.iter().enumerate().skip(1) {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed == "--" {
            section += 1;
            if section > 3 {
                return Err(format!(
                    "line {line_no}: at most three -- separators (attributes, operations, literals)"
                ));
            }
            if sections.len() <= section {
                sections.push(Vec::new());
            }
            continue;
        }
        if section == 0 {
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("kind")
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            {
                let value = rest.trim();
                kind = ClassKind::parse(value).ok_or_else(|| {
                    format!(
                        "line {line_no}: kind must be one of {}",
                        ClassKind::NAMES.join(", ")
                    )
                })?;
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("hide_empty")
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            {
                let rest = rest.trim();
                hide_empty = match rest {
                    "false" | "0" | "no" => false,
                    "true" | "1" | "yes" | "" => true,
                    other => {
                        return Err(format!(
                            "line {line_no}: hide_empty must be true or false, got {other:?}"
                        ));
                    }
                };
                continue;
            }
            return Err(format!(
                "line {line_no}: expected kind or hide_empty in the class header"
            ));
        }
        if !trimmed.is_empty() {
            sections[section - 1].push((line_no, *line));
        }
    }
    let old_flat: Vec<Member> = old.members().cloned().collect();
    let mut used_markers = HashSet::new();
    let mut used_ids = HashSet::new();
    let mut parsed: Vec<Vec<Member>> = Vec::new();
    for group in sections.into_iter().take(3) {
        let mut members = Vec::new();
        for (line_no, line) in group {
            members.push(parse_member_line(
                line_no,
                line,
                &old_flat,
                &mut used_markers,
                &mut used_ids,
            )?);
        }
        parsed.push(members);
    }
    while parsed.len() < 2 {
        parsed.push(Vec::new());
    }
    let attributes = std::mem::take(&mut parsed[0]);
    let operations = std::mem::take(&mut parsed[1]);
    let literals = parsed.get_mut(2).map(std::mem::take).unwrap_or_default();
    if name.chars().count() > MAX_MEMBER_CHARS {
        return Err(format!(
            "line 1: the class name may have at most {MAX_MEMBER_CHARS} characters"
        ));
    }
    if stereotypes.len() > 50
        || stereotypes
            .iter()
            .any(|s| s.chars().count() > MAX_MEMBER_CHARS)
    {
        return Err("the class has too many or too long stereotypes".to_owned());
    }
    let total = attributes.len() + operations.len() + literals.len();
    if total > MAX_MEMBERS {
        return Err(format!(
            "a class may have at most {MAX_MEMBERS} members (got {total})"
        ));
    }
    Ok(UmlClassData {
        name,
        kind,
        stereotypes,
        attributes,
        operations,
        literals,
        hide_empty,
    })
}

/// Applies an editor text edit to class `id` atomically, keeping member marks bound to their rows
/// and refusing to delete a member an arrow or pin still uses. Returns arrow ids unchanged.
pub fn apply_editor(
    document: &mut crate::scene::Document,
    id: &str,
    text: &str,
) -> Result<(), String> {
    let index = document
        .elements
        .iter()
        .position(|e| e.id == id && e.kind == "uml_class")
        .ok_or_else(|| "The class no longer exists.".to_owned())?;
    let old = document.elements[index]
        .uml_class
        .clone()
        .ok_or_else(|| "This element is not a UML class.".to_owned())?;
    let new = parse_editor(&document.elements[index], text)?;
    let new_ids: HashSet<&str> = new.members().map(|m| m.id.as_str()).collect();
    let removed: Vec<&Member> = old
        .members()
        .filter(|m| !new_ids.contains(m.id.as_str()))
        .collect();
    if !removed.is_empty() {
        let mut arrows = Vec::new();
        let mut pins = Vec::new();
        for member in &removed {
            if let Some(crate::timeline::Attachment::Arrow(arrow)) =
                crate::timeline::attached_to(document, id, &member.id)
                && !arrows.contains(&arrow)
            {
                arrows.push(arrow);
            }
            if let Some(crate::timeline::Attachment::Pin(pin)) =
                crate::timeline::attached_to(document, id, &member.id)
                && !pins.contains(&pin)
            {
                pins.push(pin);
            }
        }
        if !arrows.is_empty() || !pins.is_empty() {
            let mut users = Vec::new();
            if !arrows.is_empty() {
                users.push(format!(
                    "arrow{} {}",
                    if arrows.len() == 1 { "" } else { "s" },
                    arrows.join(", ")
                ));
            }
            if !pins.is_empty() {
                users.push(format!(
                    "pin{} {}",
                    if pins.len() == 1 { "" } else { "s" },
                    pins.join(", ")
                ));
            }
            return Err(format!(
                "member {} of {} is used by {}; keep that member, or detach it first",
                removed[0].id,
                id,
                users.join(" and ")
            ));
        }
    }
    let element = &mut document.elements[index];
    element.uml_class = Some(new);
    sync_height(element);
    Ok(())
}

/// The class as a registered source element.
pub const KIND: ClassKindSource = ClassKindSource;
pub struct ClassKindSource;

impl SourceKind for ClassKindSource {
    fn kind(&self) -> &'static str {
        "uml_class"
    }

    fn title(&self) -> &'static str {
        "UML class"
    }

    fn source<'e>(&self, _e: &'e Element) -> Option<&'e str> {
        None
    }

    fn source_mut<'e>(&self, _e: &'e mut Element) -> Option<&'e mut String> {
        None
    }

    fn set_source(&self, _e: &mut Element, _text: String) -> Result<Vec<String>, SourceError> {
        Err(SourceError::new(
            "a class has structured data; use the class editor",
        ))
    }

    fn clear(&self, e: &mut Element) {
        e.uml_class = None;
    }

    fn uses_own_fill(&self) -> bool {
        false
    }

    fn expand(
        &self,
        e: &Element,
        ctx: &Ctx,
        _reveal: Option<f32>,
    ) -> Result<Vec<Element>, SourceError> {
        expand_with_theme(e, &ctx.resolved_theme())
    }

    fn error_parts(&self, e: &Element, err: &SourceError) -> Vec<Element> {
        let frame = Element {
            id: format!("{}/error", e.id),
            kind: "rect".into(),
            x: e.x,
            y: e.y,
            w: e.w,
            h: e.h,
            style: Style {
                stroke: "#c92a2a".into(),
                fill: "transparent".into(),
                stroke_width: 1.5,
                corner_radius: 6.0,
                ..Style::default()
            },
            ..Element::default()
        };
        let text = Element {
            id: format!("{}/error-text", e.id),
            kind: "text".into(),
            x: e.x + 10.0,
            y: e.y + 10.0,
            w: (e.w - 20.0).max(24.0),
            h: (e.h - 20.0).max(24.0),
            label: Some(format!("Class error: {}", err.full())),
            style: Style {
                stroke: "#c92a2a".into(),
                fill: "transparent".into(),
                stroke_width: 0.0,
                font_size: Some(13.0),
                align: Some(Align::Left),
                text_color: Some("#c92a2a".into()),
                ..Style::default()
            },
            ..Element::default()
        };
        vec![frame, text]
    }

    fn mark_ids(&self, e: &Element, _ctx: &Ctx) -> Vec<String> {
        mark_ids(e)
    }

    fn mark_point(&self, e: &Element, _ctx: &Ctx, id: &str) -> Option<Point> {
        mark_point(e, id)
    }

    fn mark_toward(&self, e: &Element, _ctx: &Ctx, id: &str, towards: Point) -> Option<Point> {
        mark_toward(e, id, towards)
    }

    fn nearest_mark(&self, e: &Element, _ctx: &Ctx, at: Point, within: f32) -> Option<String> {
        nearest_mark(e, at, within)
    }

    fn mark_noun(&self) -> &'static str {
        "member"
    }

    fn searchable(&self, e: &Element) -> Vec<String> {
        let Some(data) = e.uml_class.as_ref() else {
            return Vec::new();
        };
        let mut out = vec![data.name.clone()];
        out.extend(shown_stereotypes(data));
        out.extend(data.members().map(|m| m.text.clone()));
        out
    }

    fn max_chars(&self) -> usize {
        MAX_MEMBER_CHARS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::inspect::{InspectOptions, inspect_document};
    use crate::scene::{Anchor, Arrowhead, Bindings, ConnectorExtras, Document, Relation};
    use crate::source_element;

    fn class_element(id: &str, data: UmlClassData) -> Element {
        let mut e = Element::new("uml_class", 160.0, 120.0);
        e.id = id.into();
        e.w = 260.0;
        e.uml_class = Some(data);
        sync_height(&mut e);
        e
    }

    fn sample_class() -> UmlClassData {
        UmlClassData {
            name: "Order".into(),
            kind: ClassKind::Class,
            stereotypes: vec!["entity".into()],
            attributes: vec![
                Member {
                    id: "m_11111111".into(),
                    text: "- id: OrderId".into(),
                    is_static: false,
                    is_abstract: false,
                },
                Member {
                    id: "m_22222222".into(),
                    text: "- lines: List<Line>".into(),
                    is_static: true,
                    is_abstract: false,
                },
            ],
            operations: vec![Member {
                id: "m_33333333".into(),
                text: "+ place(): void".into(),
                is_static: false,
                is_abstract: true,
            }],
            literals: Vec::new(),
            hide_empty: true,
        }
    }

    fn arrow(id: &str, start: &str, end: &str, relation: Option<Relation>) -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = id.into();
        e.bindings = Some(Bindings {
            start_id: Some(start.into()),
            end_id: Some(end.into()),
            ..Bindings::default()
        });
        if let Some(relation) = relation {
            let (dash, tail, head, _) = crate::uml::relation::preset(relation);
            e.connector = Some(ConnectorExtras {
                relation: Some(relation),
                ..ConnectorExtras::default()
            });
            e.style.dash = dash;
            e.style.arrow_start = Some(tail.unwrap_or(Arrowhead::None));
            e.style.arrow_end = Some(head.unwrap_or(Arrowhead::None));
        }
        e
    }

    #[test]
    fn class_round_trips_through_save_and_load() {
        let data = UmlClassData {
            name: "Repository<T>".into(),
            kind: ClassKind::Interface,
            stereotypes: vec!["service".into(), "entity".into()],
            attributes: sample_class().attributes,
            operations: sample_class().operations,
            literals: vec![Member {
                id: "m_44444444".into(),
                text: "READY".into(),
                is_static: true,
                is_abstract: false,
            }],
            hide_empty: false,
        };
        let mut e = class_element("repo", data.clone());
        e.x = 40.0;
        e.y = 60.0;
        let mut doc = Document::default();
        doc.elements.push(e.clone());
        doc.validate().expect("a class document is valid");
        let bytes = crate::persistence::document_bytes(&doc).expect("it saves");
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("\"uml_class\""), "{text}");
        assert!(text.contains("\"is_static\""), "{text}");
        let loaded = crate::persistence::read_document(&bytes).expect("it reads back");
        assert_eq!(loaded, doc);
        assert_eq!(loaded.elements[0].uml_class, Some(data));
        assert_eq!(loaded.elements[0].h, e.h);
    }

    #[test]
    fn abstract_class_and_members_are_italic_in_their_regular_font() {
        let data = UmlClassData {
            name: "Repository".into(),
            kind: ClassKind::Abstract,
            stereotypes: vec!["service".into()],
            attributes: vec![
                Member {
                    id: "m_aaaaaaa1".into(),
                    text: "- id: Id".into(),
                    is_static: false,
                    is_abstract: false,
                },
                Member {
                    id: "m_aaaaaaa2".into(),
                    text: "- cache: Map".into(),
                    is_static: true,
                    is_abstract: true,
                },
            ],
            operations: vec![Member {
                id: "m_aaaaaaa3".into(),
                text: "+ find(): T".into(),
                is_static: false,
                is_abstract: true,
            }],
            literals: Vec::new(),
            hide_empty: true,
        };
        for font in [None, Some(Font::Mono), Some(Font::Serif)] {
            let mut e = class_element("c1", data.clone());
            e.style.font = font;
            let children = expand(&e).unwrap();
            let find = |id: &str| {
                children
                    .iter()
                    .find(|child| child.id == id)
                    .unwrap_or_else(|| panic!("{id}"))
                    .clone()
            };
            let regular = find("c1/member/m_aaaaaaa1");
            let abstract_attr = find("c1/member/m_aaaaaaa2");
            let abstract_op = find("c1/member/m_aaaaaaa3");
            let name = find("c1/name");
            let stereotype = find("c1/stereotype/0");
            let expected_font = font.unwrap_or(Font::Sans);
            for child in [&regular, &abstract_attr, &abstract_op, &name] {
                assert_eq!(child.style.font, Some(expected_font), "{}", child.id);
            }
            assert!(name.style.bold && name.style.italic, "abstract class name");
            assert!(abstract_attr.style.italic, "abstract member");
            assert!(abstract_op.style.italic, "abstract operation");
            assert!(!regular.style.italic, "regular member stays upright");
            assert!(!stereotype.style.italic, "stereotype stays upright");
            assert!(text::place(&name).unwrap().look.italic);
            assert!(text::place(&abstract_op).unwrap().look.italic);
            assert!(!text::place(&regular).unwrap().look.italic);
            assert!(text::place(&name).unwrap().look.at(1.0).italic);

            let concrete = class_element(
                "c2",
                UmlClassData {
                    kind: ClassKind::Class,
                    ..data.clone()
                },
            );
            let concrete_name = expand(&concrete)
                .unwrap()
                .into_iter()
                .find(|c| c.id == "c2/name")
                .unwrap();
            assert!(!concrete_name.style.italic, "concrete class name");
        }
    }

    #[test]
    fn editor_kind_and_member_flags_drive_italic_and_keep_the_font() {
        let mut data = sample_class();
        data.kind = ClassKind::Abstract;
        data.attributes[0].is_abstract = false;
        data.attributes[1].is_abstract = true;
        data.operations[0].is_abstract = true;
        let mut e = class_element("c1", data);
        e.style.font = Some(Font::Mono);
        let mut doc = Document::default();
        doc.elements.push(e);
        let editor = editor_text(&doc.elements[0]).unwrap();
        assert!(editor.contains("kind abstract"), "{editor}");
        assert!(editor.contains("{abstract}"), "{editor}");
        let changed = editor
            .lines()
            .map(|line| {
                let line = line.replace("kind abstract", "kind class");
                line.split(" {").next().unwrap_or(&line).to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        apply_editor(&mut doc, "c1", &changed).unwrap();
        let children = expand(&doc.elements[0]).unwrap();
        for child in &children {
            if child.kind == "text" {
                assert_eq!(child.style.font, Some(Font::Mono));
                assert!(!child.style.italic, "{}", child.id);
            }
        }
        apply_editor(&mut doc, "c1", &editor).unwrap();
        let children = expand(&doc.elements[0]).unwrap();
        let name = children.iter().find(|c| c.id == "c1/name").unwrap();
        let op = children
            .iter()
            .find(|c| c.id == "c1/member/m_33333333")
            .unwrap();
        let attr = children
            .iter()
            .find(|c| c.id == "c1/member/m_11111111")
            .unwrap();
        let abstract_attr = children
            .iter()
            .find(|c| c.id == "c1/member/m_22222222")
            .unwrap();
        assert!(name.style.italic && name.style.font == Some(Font::Mono));
        assert!(op.style.italic && op.style.font == Some(Font::Mono));
        assert!(abstract_attr.style.italic && abstract_attr.style.font == Some(Font::Mono));
        assert!(!attr.style.italic && attr.style.font == Some(Font::Mono));
    }

    #[test]
    fn italic_survives_svg_and_pdf_exports_with_the_regular_family() {
        let mut data = sample_class();
        data.name = "Repository".into();
        data.kind = ClassKind::Abstract;
        data.operations[0].is_abstract = true;
        let mut e = class_element("c1", data);
        e.style.font = Some(Font::Mono);
        let mut doc = Document::default();
        doc.elements.push(e.clone());
        let viewport = crate::scene::Viewport::default();
        let svg = crate::export::svg(
            &doc,
            &crate::export::Options {
                viewport: &viewport,
                size: [900.0, 700.0],
                dark: false,
                paper: None,
                only: None,
                assets: &[],
                mine: None,
            },
        );
        let line_with = |needle: &str| {
            svg.lines()
                .find(|line| line.contains(needle))
                .unwrap_or_else(|| panic!("SVG is missing {needle}:\n{svg}"))
        };
        let name = line_with(">Repository<");
        let op = line_with(">+ place(): void<");
        let attr = line_with(">- id: OrderId<");
        for line in [name, op] {
            assert!(line.contains("font-style='italic'"), "{line}");
            assert!(line.contains("font-family='monospace'"), "{line}");
        }
        assert!(!attr.contains("font-style='italic'"), "{attr}");
        assert!(attr.contains("font-family='monospace'"), "{attr}");

        let pdf = crate::export::pdf::from_svg(&svg).unwrap();
        let pdf = crate::export::pdf::inflated(&pdf);
        let pdf_line = |needle: &str| {
            pdf.lines()
                .find(|line| line.contains(needle) && line.contains("Tj ET"))
                .unwrap_or_else(|| panic!("PDF is missing {needle}:\n{pdf}"))
        };
        let name_line = pdf_line("(Repository)");
        let op_line = pdf_line("(+ place\\(\\): void)");
        let attr_line = pdf_line("(- id: OrderId)");
        assert!(name_line.contains("/F12 "), "{name_line}");
        assert!(op_line.contains("/F12 "), "{op_line}");
        assert!(attr_line.contains("/F10 "), "{attr_line}");
        assert!(
            pdf.contains("/BaseFont /Courier-BoldOblique"),
            "italic face resource"
        );
    }

    #[test]
    fn italic_text_outside_winansi_gets_synthetic_oblique_in_pdf() {
        let export = |kind: ClassKind| {
            let mut data = sample_class();
            data.name = "Đakovo".into();
            data.kind = kind;
            let mut e = class_element("c1", data);
            e.style.font = Some(Font::Sans);
            let mut doc = Document::default();
            doc.elements.push(e);
            let viewport = crate::scene::Viewport::default();
            let svg = crate::export::svg(
                &doc,
                &crate::export::Options {
                    viewport: &viewport,
                    size: [900.0, 700.0],
                    dark: false,
                    paper: None,
                    only: None,
                    assets: &[],
                    mine: None,
                },
            );
            let pdf = crate::export::pdf::from_svg(&svg).unwrap();
            (svg, crate::export::pdf::inflated(&pdf))
        };
        let (svg, pdf) = export(ClassKind::Abstract);
        assert!(
            svg.lines()
                .any(|line| line.contains(">Đakovo<") && line.contains("font-style='italic'")),
            "{svg}"
        );
        assert!(
            pdf.lines().any(|line| line.contains("/FE2 ")
                && line.contains("1 0 0.21256 -1")
                && line.contains("Tj ET")),
            "{pdf}"
        );
        let (_, regular) = export(ClassKind::Class);
        assert!(
            !regular.contains("0.21256"),
            "regular non-WinAnsi text stays upright"
        );
    }

    #[test]
    fn expand_draws_compartments_rows_underlines_and_clips_long_members() {
        let mut data = sample_class();
        data.attributes.push(Member {
            id: "m_55555555".into(),
            text: "- very_long_attribute_name_that_cannot_fit_inside_the_class_box_at_all: Type"
                .into(),
            is_static: false,
            is_abstract: false,
        });
        let e = class_element("c1", data);
        let natural = natural_height(e.uml_class.as_ref().unwrap(), e.w);
        assert!((e.h - natural).abs() < 0.01);
        let children = expand(&e).unwrap();
        assert_eq!(children[0].id, "c1/box");
        assert_eq!(children[0].kind, "rect");
        assert_eq!(
            [children[0].x, children[0].y, children[0].w, children[0].h],
            [e.x, e.y, e.w, e.h]
        );
        assert!(
            children
                .iter()
                .any(|c| c.label.as_deref() == Some("«entity»"))
        );
        assert!(children.iter().any(|c| c.label.as_deref() == Some("Order")));
        assert!(
            children
                .iter()
                .any(|c| c.label.as_deref() == Some("+ place(): void"))
        );
        assert!(
            children
                .iter()
                .any(|c| c.id == "c1/underline/m_22222222" && c.kind == "line"),
            "static members get an underline child"
        );
        assert!(
            children
                .iter()
                .any(|c| c.kind == "text" && c.label.as_deref().is_some_and(|l| l.ends_with('…'))),
            "long members are clipped with an ellipsis"
        );
        assert_eq!(clipped_labels(&e).len(), 1);
        let ops = children.iter().filter(|c| c.kind == "line").count();
        assert!(ops >= 3, "two dividers and one underline: {ops}");
    }

    #[test]
    fn marks_follow_member_rows_and_keep_ids_through_reorder() {
        let data = sample_class();
        let e = class_element("c1", data);
        let ids = mark_ids(&e);
        assert_eq!(ids, ["m_11111111", "m_22222222", "m_33333333"]);
        let row = member_row(&e, "m_22222222").unwrap();
        let point = mark_point(&e, "m_22222222").unwrap();
        assert!((point[0] - (e.x + e.w)).abs() < 0.01);
        assert!((point[1] - (row[1] + row[3] / 2.0)).abs() < 0.01);
        let left = mark_toward(&e, "m_22222222", [e.x - 50.0, point[1]]).unwrap();
        let right = mark_toward(&e, "m_22222222", [e.x + e.w + 50.0, point[1]]).unwrap();
        assert!((left[0] - e.x).abs() < 0.01);
        assert!((right[0] - (e.x + e.w)).abs() < 0.01);
        let nearest = nearest_mark(&e, [e.x + 2.0, point[1] + 1.0], 20.0).unwrap();
        assert_eq!(nearest, "m_22222222");
        assert_eq!(
            member_by_name(e.uml_class.as_ref().unwrap(), "place")
                .unwrap()
                .id,
            "m_33333333"
        );

        let mut doc = Document::default();
        let mut other = class_element(
            "c2",
            UmlClassData {
                name: "Other".into(),
                ..Default::default()
            },
        );
        other.x = 600.0;
        let mut link = arrow("a1", "c1", "c2", None);
        link.bindings.as_mut().unwrap().start_anchor = Some(Anchor::Mark("m_22222222".into()));
        doc.elements = vec![e.clone(), other.clone(), link];
        doc.validate().unwrap();
        let before = geometry::anchor_point(
            &doc.elements[0],
            Some(Anchor::Mark("m_22222222".into())),
            Some([other.x, other.y]),
        )
        .unwrap();
        let first_row = member_row(&doc.elements[0], "m_11111111").unwrap();
        // Reordering through the text format keeps every member id.
        let editor = editor_text(&doc.elements[0]).unwrap();
        let mut edited_doc = doc.clone();
        let mut lines: Vec<String> = editor.lines().map(str::to_owned).collect();
        let attr_start = lines.iter().position(|l| l == "--").unwrap() + 1;
        lines.swap(attr_start, attr_start + 1);
        let reordered_text = lines.join("\n");
        apply_editor(&mut edited_doc, "c1", &reordered_text).unwrap();
        let after_reorder = edited_doc.elements[0].uml_class.as_ref().unwrap();
        assert_eq!(after_reorder.attributes[0].id, "m_22222222");
        assert_eq!(after_reorder.attributes[1].id, "m_11111111");
        let after = geometry::anchor_point(
            &edited_doc.elements[0],
            Some(Anchor::Mark("m_22222222".into())),
            Some([other.x, other.y]),
        )
        .unwrap();
        assert!(
            (after[1] - (first_row[1] + first_row[3] / 2.0)).abs() < 0.01,
            "the bound arrow stays on its moved member row: {before:?} -> {after:?}"
        );
    }

    #[test]
    fn editor_format_round_trips_preserves_ids_and_adds_new_members() {
        let mut data = sample_class();
        data.kind = ClassKind::Abstract;
        data.literals = vec![Member {
            id: "m_44444444".into(),
            text: "A".into(),
            is_static: false,
            is_abstract: false,
        }];
        data.hide_empty = false;
        let e = class_element("c1", data.clone());
        let text = editor_text(&e).unwrap();
        assert!(text.contains("kind abstract"), "{text}");
        assert!(text.contains("hide_empty false"), "{text}");
        assert_eq!(parse_editor(&e, &text).unwrap(), data);
        let alternate = parse_editor(
            &e,
            "«dto» «entity» Order\nkind record\n--\n#1 - id: OrderId\n--\n#2 + place(): void\n+ extra(): bool\n",
        )
        .unwrap();
        assert_eq!(alternate.name, "Order");
        assert_eq!(alternate.kind, ClassKind::Record);
        assert_eq!(alternate.stereotypes, ["dto", "entity"]);

        let mut doc = Document::default();
        doc.elements.push(e);
        let new_text = text.replacen(
            "+ place(): void {abstract}",
            "+ place(): void {abstract}\n+ cancel(): void",
            1,
        );
        apply_editor(&mut doc, "c1", &new_text).unwrap();
        let after = doc.elements[0].uml_class.as_ref().unwrap();
        assert_eq!(after.operations.len(), 2);
        assert_eq!(after.operations[0].id, "m_33333333");
        assert_eq!(after.operations[1].text, "+ cancel(): void");
        assert!(after.operations[1].id.starts_with("m_"));
        assert_eq!(after.attributes, data.attributes);
        let _ = doc.elements[0].h;
        assert!(parse_editor(&doc.elements[0], &editor_text(&doc.elements[0]).unwrap()).is_ok());
        assert!(parse_editor(&doc.elements[0], "Order\nkind nope\n").is_err());
        assert!(parse_editor(&doc.elements[0], "Order\n--\n#9 bad\n").is_err());
    }

    #[test]
    fn deleting_a_bound_member_is_refused_with_its_arrow_or_pin_id() {
        let mut doc = Document::default();
        doc.elements.push(class_element("c1", sample_class()));
        doc.elements.push(class_element(
            "c2",
            UmlClassData {
                name: "Other".into(),
                ..Default::default()
            },
        ));
        let mut link = arrow("arrow-9", "c1", "c2", None);
        link.bindings.as_mut().unwrap().start_anchor = Some(Anchor::Mark("m_22222222".into()));
        let mut pin = Element::new("ellipse", 0.0, 0.0);
        pin.id = "pin-7".into();
        pin.pin = true;
        pin.bindings = Some(Bindings {
            start_id: Some("c1".into()),
            start_anchor: Some(Anchor::Mark("m_33333333".into())),
            ..Bindings::default()
        });
        doc.elements.push(link);
        doc.elements.push(pin);
        doc.validate().unwrap();
        let before = doc.clone();
        let editor = editor_text(&doc.elements[0]).unwrap();
        let without_bound = editor
            .lines()
            .filter(|line| !line.starts_with("#2") && !line.contains("+ place(): void"))
            .collect::<Vec<_>>()
            .join("\n");
        let error = apply_editor(&mut doc, "c1", &without_bound).unwrap_err();
        assert!(error.contains("arrow-9"), "{error}");
        assert_eq!(doc, before, "a refused edit changes nothing");
        let without_pin = editor
            .lines()
            .filter(|line| !line.contains("+ place(): void"))
            .collect::<Vec<_>>()
            .join("\n");
        let error = apply_editor(&mut doc, "c1", &without_pin).unwrap_err();
        assert!(error.contains("pin-7"), "{error}");
        assert_eq!(doc, before);
        let without_attr = editor
            .lines()
            .filter(|line| !line.starts_with("#1"))
            .collect::<Vec<_>>()
            .join("\n");
        apply_editor(&mut doc, "c1", &without_attr).unwrap();
        assert_eq!(
            doc.elements[0].uml_class.as_ref().unwrap().attributes.len(),
            1
        );
        assert!(doc.elements[0].h < before.elements[0].h);
    }

    #[test]
    fn class_replays_its_children_in_pen_order_and_ends_as_the_document() {
        let mut doc = Document::default();
        doc.elements.push(class_element("c1", sample_class()));
        let e = &doc.elements[0];
        let kind = source_element::of(e).expect("registered source kind");
        let ctx = Ctx::new(Some(&doc), false);
        let children = kind.expand(e, &ctx, None).unwrap();
        let parts = kind.replay_parts(e, &ctx);
        assert_eq!(parts.len(), children.len());
        let part_ids: Vec<&str> = parts.iter().map(|(child, _)| child.id.as_str()).collect();
        assert_eq!(part_ids[0], "c1/box");
        assert!(part_ids.contains(&"c1/name"));
        assert!(part_ids.iter().any(|id| id.starts_with("c1/member/")));
        assert!(parts.iter().all(|(_, share)| *share > 0.0));
        let plan = crate::replay::ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a replay");
        assert!(duration > 0.0);
        let middle = plan.moment(&doc, duration * 0.5, false);
        assert!(
            middle.elements.iter().any(|el| el
                .source
                .as_ref()
                .is_some_and(|s| s.format == "crtalo-replay" && s.text == "c1")),
            "the class has partial replay ink in the middle"
        );
        assert_eq!(plan.moment(&doc, duration, false), doc);
    }

    #[test]
    fn lint_reports_class_and_relation_findings_with_fixes() {
        let mut doc = Document::default();
        let mut a = class_element(
            "a",
            UmlClassData {
                name: "A".into(),
                ..Default::default()
            },
        );
        a.x = 40.0;
        a.y = 40.0;
        let mut b = class_element(
            "b",
            UmlClassData {
                name: "B".into(),
                ..Default::default()
            },
        );
        b.x = 360.0;
        b.y = 40.0;
        let mut unnamed = class_element("u", UmlClassData::default());
        unnamed.x = 40.0;
        unnamed.y = 360.0;
        let mut clipped = sample_class();
        clipped.attributes.push(Member {
            id: "m_99999999".into(),
            text:
                "- this member is far too long to fit inside any narrow class box: SomeVeryLongType"
                    .into(),
            is_static: false,
            is_abstract: false,
        });
        let mut long = class_element("long", clipped);
        long.x = 360.0;
        long.y = 360.0;
        long.w = 160.0;
        sync_height(&mut long);
        let mut w1 = class_element(
            "w1",
            UmlClassData {
                name: "Whole1".into(),
                ..Default::default()
            },
        );
        w1.x = 700.0;
        let mut w2 = class_element(
            "w2",
            UmlClassData {
                name: "Whole2".into(),
                ..Default::default()
            },
        );
        w2.x = 700.0;
        w2.y = 240.0;
        let mut p = class_element(
            "part",
            UmlClassData {
                name: "Part".into(),
                ..Default::default()
            },
        );
        p.x = 1000.0;
        let mut mismatch = arrow("mismatch", "a", "b", Some(Relation::Generalization));
        mismatch.style.arrow_end = Some(Arrowhead::Arrow);
        doc.elements = vec![
            a,
            b,
            unnamed,
            long,
            w1,
            w2,
            p,
            arrow("gen-ab", "a", "b", Some(Relation::Generalization)),
            arrow("gen-ba", "b", "a", Some(Relation::Generalization)),
            arrow("comp-1", "w1", "part", Some(Relation::Composition)),
            arrow("comp-2", "w2", "part", Some(Relation::Composition)),
            mismatch,
        ];
        doc.validate().unwrap();
        let report = inspect_document(&doc, [0.0, 0.0, 1600.0, 1000.0], &InspectOptions::default());
        let by_code = |code: &str| {
            report
                .findings
                .iter()
                .find(|f| f.code == code)
                .unwrap_or_else(|| panic!("missing finding {code}; got {:?}", report.by_code()))
        };
        let unnamed = by_code("uml_unnamed_class");
        assert_eq!(unnamed.ids, ["u"]);
        assert!(!unnamed.fix.is_null());
        let clipped = by_code("label_clipped");
        assert_eq!(clipped.ids, ["long"]);
        assert!(!clipped.fix.is_null());
        let cycle = by_code("uml_inheritance_cycle");
        assert!(cycle.ids.contains(&"a".to_string()) && cycle.ids.contains(&"b".to_string()));
        assert!(
            cycle.ids.contains(&"gen-ab".to_string()) && cycle.ids.contains(&"gen-ba".to_string())
        );
        assert!(!cycle.fix.is_null());
        let owners = by_code("uml_composition_two_owners");
        assert!(owners.ids.contains(&"part".to_string()));
        assert!(
            owners.ids.contains(&"comp-1".to_string())
                && owners.ids.contains(&"comp-2".to_string())
        );
        assert!(!owners.fix.is_null());
        let mismatch = by_code("uml_relation_heads_mismatch");
        assert_eq!(mismatch.ids, ["mismatch"]);
        assert!(!mismatch.fix.is_null());
    }

    #[test]
    fn canvas_shapes_resolves_a_class_field_to_the_member_mark() {
        use crate::canvas_api::testing::run;
        use crate::canvas_api::{Draft, Mode, Profile};
        let mut doc = Document::default();
        doc.elements.push(class_element("c1", sample_class()));
        let mut other = class_element(
            "other",
            UmlClassData {
                name: "Other".into(),
                ..Default::default()
            },
        );
        other.x = 600.0;
        doc.elements.push(other);
        let mut draft = Draft::new(doc, 0, Profile::Headless, Mode::Diagram);
        let result = run(
            &mut draft,
            "shapes",
            serde_json::json!({"arrows": [{
                "id": "bind",
                "from": {"id": "c1", "field": "place"},
                "to": "other",
                "relation": "dependency"
            }]}),
        );
        assert!(result.get("ok").is_none_or(|v| v != false), "{result}");
        let link = draft.element("bind").expect("arrow made");
        let b = link.bindings.as_ref().expect("bound");
        assert_eq!(b.start_id.as_deref(), Some("c1"));
        assert_eq!(b.start_anchor, Some(Anchor::Mark("m_33333333".into())));
        assert_eq!(
            link.connector.as_ref().and_then(|c| c.relation),
            Some(Relation::Dependency)
        );
    }
}
