//! Element construction shared by the readers: provisional IDs, bounded text and colours,
//! validated image assets, deduplicated warnings, the vertical flow used by prose formats and
//! table tiling under the workbook limits (§7.4).

use super::{Asset, MAX_ASSET_BYTES, MAX_ELEMENTS_PER_UNIT, MAX_IMAGE_SIDE, ReadError, ReadUnit};
use super::{UnitKind, Warning};
use crate::scene::{Author, CodeData, Element, Font, ImageData, MarkdownData, TableData};
use sha2::{Digest, Sha256};

/// Row height used for table extents, in world units.
pub const ROW_HEIGHT: f32 = 28.0;
/// Longest cell kept in full. Longer cells are clipped and reported as `cell_clipped`.
pub const CELL_BYTES: usize = 2_000;
/// Widest column slice one table tile holds.
pub const TILE_COLUMNS: usize = 40;
/// Most rows one table tile holds, header included.
pub const TILE_ROWS: usize = 200;
/// Cells one tile may hold across its columns, from §7.4 (rows × width ≤ 2,000).
pub const TILE_CELLS: usize = 2_000;
/// Bytes one table tile may hold.
pub const TILE_BYTES: usize = 500_000;

/// Provisional IDs are `<tag>-<n>` and unique within one unit.
pub struct Out {
    tag: String,
    next: u32,
    pub elements: Vec<Element>,
    pub assets: Vec<Asset>,
    pub warnings: Vec<Warning>,
}

impl Out {
    /// A builder for one unit. `format_tag` is the reader's short name; `unit_key` keeps IDs
    /// distinct between units of the same source.
    pub fn new(format_tag: &str, unit_key: &str) -> Self {
        Out {
            tag: format!("{format_tag}-{}", sanitize_key(unit_key)),
            next: 0,
            elements: Vec::new(),
            assets: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// A fresh provisional ID, unique within this builder.
    pub fn fresh_id(&mut self) -> String {
        self.next += 1;
        format!("{}-{}", self.tag, self.next)
    }

    /// Adds an element of `kind` covering `[x, y, w, h]`, authored by the import.
    pub fn push(&mut self, kind: &str, rect: [f32; 4]) -> Result<&mut Element, ReadError> {
        if self.elements.len() >= MAX_ELEMENTS_PER_UNIT {
            return Err(ReadError::new(
                "too_many_elements",
                format!("a unit holds at most {MAX_ELEMENTS_PER_UNIT} elements"),
            ));
        }
        let id = self.fresh_id();
        self.elements.push(new_element(id, kind, rect));
        Ok(self.elements.last_mut().expect("just pushed"))
    }

    /// Records one problem. The first detail of each code is kept, clipped.
    pub fn warn(&mut self, code: &'static str, detail: impl AsRef<str>) {
        add_warning(&mut self.warnings, code, 1, detail.as_ref());
    }

    /// Validates image bytes and stores them once. Returns the asset name and natural size.
    pub fn asset(&mut self, bytes: &[u8]) -> Option<(String, [f32; 2])> {
        if bytes.len() > MAX_ASSET_BYTES {
            self.warn("asset_too_large", "an embedded image exceeds 32 MiB");
            return None;
        }
        let Some(ext) = image_extension(bytes) else {
            self.warn(
                "unsupported_image",
                "an embedded image is not PNG, JPEG or WebP",
            );
            return None;
        };
        let decoded = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok());
        let Some((w, h)) = decoded else {
            self.warn("image_unreadable", "an embedded image header is unreadable");
            return None;
        };
        if w == 0 || h == 0 || w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE {
            self.warn("image_too_large", "an embedded image side exceeds 8,192 px");
            return None;
        }
        let digest: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let name = format!("sha256-{digest}.{ext}");
        let natural = [w as f32, h as f32];
        if !self.assets.iter().any(|a| a.name == name) {
            self.assets.push(Asset {
                name: name.clone(),
                bytes: bytes.to_vec(),
                natural,
            });
        }
        Some((name, natural))
    }

    /// Validates SVG bytes through the shared asset sniffer (no DTDs, no external hrefs, no
    /// scripts) and stores them once under `sha256-<hex>.svg`.
    pub fn svg_asset(&mut self, bytes: &[u8]) -> Option<(String, [f32; 2])> {
        if bytes.len() > crate::assets::MAX_SVG_BYTES {
            self.warn("asset_too_large", "an embedded SVG exceeds 4 MiB");
            return None;
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.warn("unsupported_image", "an embedded SVG is not valid UTF-8");
            return None;
        };
        let lower = text.to_ascii_lowercase();
        if lower.contains("<script") || lower.contains("javascript:") {
            self.warn("unsupported_image", "an embedded SVG contains active content");
            return None;
        }
        let Ok(("svg", natural)) = crate::assets::sniff(bytes) else {
            self.warn("image_unreadable", "an embedded SVG could not be validated");
            return None;
        };
        let digest: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let name = format!("sha256-{digest}.svg");
        if !self.assets.iter().any(|a| a.name == name) {
            self.assets.push(Asset {
                name: name.clone(),
                bytes: bytes.to_vec(),
                natural,
            });
        }
        Some((name, natural))
    }

    /// Finishes the unit and returns it with the given identity.
    pub fn unit(
        self,
        key: &str,
        ordinal: u32,
        name: &str,
        kind: UnitKind,
        size: Option<[f32; 2]>,
    ) -> ReadUnit {
        ReadUnit {
            key: clip(key, 256),
            ordinal,
            name: clip(name, 200),
            kind,
            size,
            elements: self.elements,
            notes: None,
            assets: self.assets,
            warnings: self.warnings,
        }
    }
}

/// Adds a warning, merging into an existing entry with the same code.
pub fn add_warning(list: &mut Vec<Warning>, code: &'static str, count: u32, detail: &str) {
    if let Some(existing) = list.iter_mut().find(|w| w.code == code) {
        existing.count = existing.count.saturating_add(count);
        return;
    }
    list.push(Warning {
        code,
        count,
        detail: clip(detail, 200),
    });
}

/// Merges another list of warnings into `list`.
pub fn merge_warnings(list: &mut Vec<Warning>, other: Vec<Warning>) {
    for w in other {
        add_warning(list, w.code, w.count, &w.detail);
    }
}

/// An element of `kind` at `[x, y, w, h]`, with the kind's default style and no kind data.
pub fn new_element(id: String, kind: &str, rect: [f32; 4]) -> Element {
    let mut e = Element::new(kind, 0.0, 0.0);
    e.id = id;
    e.x = finite(rect[0]);
    e.y = finite(rect[1]);
    e.w = finite(rect[2]).max(0.0);
    e.h = finite(rect[3]).max(0.0);
    e.author = Some(Author::Import);
    e.table = None;
    e.code = None;
    e.markdown = None;
    e.chart = None;
    e.timeline = None;
    e.lane = None;
    e
}

/// A finite coordinate, bounded to the document's limit. Non-finite values become 0.
pub fn finite(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1_000_000.0, 1_000_000.0)
    } else {
        0.0
    }
}

/// Removes control characters, normalises line endings and trims trailing spaces on each line.
/// The result is at most `max` bytes, cut on a character boundary with an ellipsis.
pub fn clean(text: &str, max: usize) -> String {
    let normalised = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalised.len().min(max + 4));
    for (i, line) in normalised.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let cleaned: String = line
            .chars()
            .map(|c| if c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        out.push_str(cleaned.trim_end());
    }
    clip(out.trim_matches('\n'), max)
}

/// `text` cut to at most `max` bytes on a character boundary, ending in an ellipsis when cut.
pub fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub(3);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// A unit key or ID tag made of ASCII letters, digits, `-` and `_`, at most 48 characters.
pub fn sanitize_key(key: &str) -> String {
    let mut out: String = key
        .chars()
        .take(48)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push('u');
    }
    out
}

/// A colour as `#rrggbb`, `transparent` or `auto`. Returns `None` for anything else.
pub fn colour(value: &str) -> Option<String> {
    let v = value.trim().to_ascii_lowercase();
    if let Some(inner) = v.strip_prefix("light-dark(").and_then(|s| s.strip_suffix(')')) {
        // Use the light-mode colour (first argument), handling nested rgb(...) commas.
        let mut depth = 0usize;
        for (idx, ch) in inner.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => return colour(&inner[..idx]),
                _ => {}
            }
        }
        return colour(inner);
    }
    match v.as_str() {
        "none" | "transparent" => return Some("transparent".into()),
        "auto" | "default" => return Some("auto".into()),
        "black" => return Some("#000000".into()),
        "white" => return Some("#ffffff".into()),
        "red" => return Some("#ff0000".into()),
        "green" => return Some("#008000".into()),
        "blue" => return Some("#0000ff".into()),
        "yellow" => return Some("#ffff00".into()),
        "gray" | "grey" => return Some("#808080".into()),
        _ => {}
    }
    if let Some(hex) = v.strip_prefix('#') {
        let hex_ok = |s: &str| s.chars().all(|c| c.is_ascii_hexdigit());
        return match hex.len() {
            3 if hex_ok(hex) => {
                let d: String = hex.chars().flat_map(|c| [c, c]).collect();
                Some(format!("#{d}"))
            }
            6 if hex_ok(hex) => Some(format!("#{hex}")),
            8 if hex_ok(hex) => {
                if &hex[6..8] == "00" {
                    Some("transparent".into())
                } else {
                    Some(format!("#{}", &hex[..6]))
                }
            }
            _ => None,
        };
    }
    let args = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb("))?;
    let args = args.strip_suffix(')')?;
    let parts: Vec<f32> = args
        .split(',')
        .take(4)
        .map(|p| p.trim().parse::<f32>().ok())
        .collect::<Option<_>>()?;
    if parts.len() < 3 || parts[..3].iter().any(|c| !(0.0..=255.0).contains(c)) {
        return None;
    }
    if parts.get(3).is_some_and(|a| *a <= 0.0) {
        return Some("transparent".into());
    }
    Some(format!(
        "#{:02x}{:02x}{:02x}",
        parts[0].round() as u8,
        parts[1].round() as u8,
        parts[2].round() as u8
    ))
}

/// The image format of bytes that start with a PNG, JPEG or WebP signature.
pub fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// The height a wrapped block of `text` needs at `width` and font `size`. An estimate: the
/// renderer owns the real metrics, so the estimate errs on the tall side.
pub fn text_height(text: &str, width: f32, size: f32) -> f32 {
    let per_line = ((width / (size * 0.55)).floor() as usize).max(8);
    let lines: usize = text
        .split('\n')
        .map(|line| line.chars().count().max(1).div_ceil(per_line))
        .sum();
    lines.max(1) as f32 * size * 1.4
}

/// A vertical document flow: headings, paragraphs, code, tables and images, stacked at `x`.
pub struct Flow {
    pub x: f32,
    pub y: f32,
    pub width: f32,
}

const FLOW_GAP: f32 = 16.0;

impl Flow {
    pub fn new(x: f32, y: f32, width: f32) -> Self {
        Flow { x, y, width }
    }

    pub fn gap(&mut self, px: f32) {
        self.y += px;
    }

    /// A heading as a plain text element. Level 1 is largest.
    pub fn heading(&mut self, out: &mut Out, text: &str, level: u8) -> Result<(), ReadError> {
        let size = match level {
            1 => 30.0,
            2 => 24.0,
            3 => 20.0,
            _ => 17.0,
        };
        let label = clean(text, super::MAX_LABEL_BYTES);
        let h = text_height(&label, self.width, size);
        let (x, y, w) = (self.x, self.y, self.width);
        let e = out.push("text", [x, y, w, h])?;
        e.label = Some(label);
        e.style.font = Some(Font::Sans);
        e.style.font_size = Some(size);
        self.y += h + FLOW_GAP;
        Ok(())
    }

    /// Body text as a plain Markdown card, so it wraps and shows exactly as written.
    pub fn paragraph(&mut self, out: &mut Out, text: &str) -> Result<(), ReadError> {
        self.markdown(out, text, true)
    }

    /// A Markdown card. `plain` shows the text verbatim; otherwise Markdown syntax is rendered.
    pub fn markdown(&mut self, out: &mut Out, text: &str, plain: bool) -> Result<(), ReadError> {
        let text = clean(text, super::MAX_LABEL_BYTES);
        if text.trim().is_empty() {
            return Ok(());
        }
        let h = text_height(&text, self.width - 24.0, 16.0) + 24.0;
        let (x, y, w) = (self.x, self.y, self.width);
        let e = out.push("markdown", [x, y, w, h])?;
        e.style.stroke = "transparent".into();
        e.style.fill = "transparent".into();
        e.style.corner_radius = 0.0;
        e.markdown = Some(MarkdownData { text, plain });
        self.y += h + FLOW_GAP;
        Ok(())
    }

    /// Source code as a code card. `lang` is shown and used for highlighting when known.
    pub fn code(&mut self, out: &mut Out, text: &str, lang: Option<&str>) -> Result<(), ReadError> {
        let text = clean(text, super::MAX_LABEL_BYTES);
        let lines = text.split('\n').count().max(1) as f32;
        let h = (lines * 18.0 + 40.0).min(4_000.0);
        let (x, y, w) = (self.x, self.y, self.width);
        let e = out.push("code", [x, y, w, h])?;
        e.code = Some(CodeData {
            text,
            lang: lang.map(|l| clip(l, 32)),
            line_numbers: true,
            start_line: 1,
            ..CodeData::default()
        });
        self.y += h + FLOW_GAP;
        Ok(())
    }

    /// A table, tiled under the workbook limits. Returns nothing; advances the flow.
    pub fn table(
        &mut self,
        out: &mut Out,
        rows: &[Vec<String>],
        header: bool,
    ) -> Result<(), ReadError> {
        let extent = tile(out, [self.x, self.y], rows, header)?;
        if extent[1] > 0.0 {
            self.y += extent[1] + FLOW_GAP;
        }
        Ok(())
    }

    /// A picture scaled to the flow width, referencing an asset already stored in `out`.
    pub fn image(
        &mut self,
        out: &mut Out,
        asset: &str,
        natural: [f32; 2],
        alt: Option<&str>,
    ) -> Result<(), ReadError> {
        let w = natural[0].min(self.width).max(1.0);
        let h = (w * natural[1] / natural[0].max(1.0)).max(1.0);
        let (x, y) = (self.x, self.y);
        let e = out.push("image", [x, y, w, h])?;
        e.style.stroke = "transparent".into();
        e.image = Some(ImageData {
            asset: asset.to_owned(),
            natural,
            alt: alt.map(|a| clip(&clean(a, 512), 512)),
            ..ImageData::default()
        });
        self.y += h + FLOW_GAP;
        Ok(())
    }
}

/// Tiles `rows` into native table elements under the §7.4 limits, starting at `origin`. Column
/// slices go left to right; row slices stack down, and each row slice repeats the header when
/// `header` is set. Returns the extent of the whole block. Every cell lands in exactly one tile
/// (headers aside), so nothing is sampled.
pub fn tile(
    out: &mut Out,
    origin: [f32; 2],
    rows: &[Vec<String>],
    header: bool,
) -> Result<[f32; 2], ReadError> {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if rows.is_empty() || cols == 0 {
        return Ok([0.0, 0.0]);
    }
    let mut grid: Vec<Vec<String>> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = Vec::with_capacity(cols);
        for c in 0..cols {
            let raw = row.get(c).map(String::as_str).unwrap_or("");
            if raw.len() > CELL_BYTES {
                out.warn(
                    "cell_clipped",
                    format!("cell longer than {CELL_BYTES} bytes"),
                );
            }
            cells.push(clean(raw, CELL_BYTES));
        }
        grid.push(cells);
    }
    // grid is non-empty here, so the header row (when present) always exists.
    let (head, body): (Option<&Vec<String>>, &[Vec<String>]) = if header {
        (Some(&grid[0]), &grid[1..])
    } else {
        (None, &grid[..])
    };

    let mut x = origin[0];
    let mut block_h: f32 = 0.0;
    for start in (0..cols).step_by(TILE_COLUMNS) {
        let end = (start + TILE_COLUMNS).min(cols);
        let col_w: Vec<f32> = (start..end)
            .map(|c| {
                let widest = grid
                    .iter()
                    .map(|r| r[c].chars().take(40).count())
                    .max()
                    .unwrap_or(0);
                (widest as f32 * 7.0 + 24.0).clamp(96.0, 280.0)
            })
            .collect();
        let slice_w: f32 = col_w.iter().sum();
        let cut = |row: &Vec<String>| row[start..end].to_vec();
        let head_slice: Option<Vec<String>> = head.map(|h| h[start..end].to_vec());
        // §7.4: at most min(200, floor(2,000 / width)) rows per tile, header included.
        let max_rows = TILE_ROWS.min(TILE_CELLS / (end - start).max(1)).max(2);

        let mut y = origin[1];
        let mut index = 0;
        loop {
            let mut tile_rows: Vec<Vec<String>> = head_slice.iter().cloned().collect();
            let mut bytes: usize = tile_rows.iter().flatten().map(String::len).sum();
            let floor = tile_rows.len();
            while index < body.len() && tile_rows.len() < max_rows {
                let row = cut(&body[index]);
                let row_bytes: usize = row.iter().map(String::len).sum();
                if bytes + row_bytes > TILE_BYTES && tile_rows.len() > floor {
                    break;
                }
                bytes += row_bytes;
                tile_rows.push(row);
                index += 1;
            }
            let h = tile_rows.len() as f32 * ROW_HEIGHT;
            let e = out.push("table", [x, y, slice_w, h])?;
            e.table = Some(TableData {
                rows: tile_rows,
                header: head_slice.is_some(),
                row_ids: Vec::new(),
            });
            y += h + 24.0;
            block_h = block_h.max(y - origin[1] - 24.0);
            if index >= body.len() {
                break;
            }
        }
        x += slice_w + 24.0;
    }
    Ok([x - origin[0] - 24.0, block_h])
}
