//! Stamps: a selection saved as a small drawing to place again, in any window.
//!
//! A stamp is a document with one JSON file (`<slug>.rune-canvas.json`, the title is its name)
//! and a folder of the images it uses (`<slug>.assets`), in the stamps folder of Crtalo's data folder.
#[cfg(not(target_arch = "wasm32"))]
use crate::app::{AppState, Modal, Popover};
use crate::assets::{Assets, referenced};
#[cfg(not(target_arch = "wasm32"))]
use crate::canvas_api::render::{private_directory, replace_private};
// The browser viewer never writes stamp files (its filesystem calls would fail
// anyway); these keep the pure stamp helpers compiling there.
#[cfg(target_arch = "wasm32")]
fn private_directory(_dir: &Path) -> Result<(), String> {
    Ok(())
}
#[cfg(target_arch = "wasm32")]
fn replace_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
/// Whether a stamp file may be written: native builds consult the data migration;
/// there is no migrated data directory in a browser.
fn write_allowed() -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::migrate::write_allowed()
    }
    #[cfg(target_arch = "wasm32")]
    {
        Ok(())
    }
}
use crate::geometry;
use crate::scene::{ColorSwap, Document, Element, ImageData, PaletteTags};
#[cfg(not(target_arch = "wasm32"))]
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

const SUFFIX: &str = ".rune-canvas.json";
/// Larger stamp files are not read.
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_NAME: usize = 80;
/// Most palette entries a stamp keeps; colours beyond them fold into the nearest kept one.
pub const MAX_PALETTE: usize = 12;
/// Longest name a palette entry may have.
const MAX_PALETTE_NAME: usize = 40;
/// Two colours whose channels all differ by at most this are one palette entry.
const MERGE_WITHIN: i32 = 6;

/// What a stamp is: one image, one shape, or a drawing of anything else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StampKind {
    Image,
    Shape,
    /// Also what stamps saved before kinds existed are.
    #[default]
    Drawing,
}

impl StampKind {
    /// The kind's name in tool answers.
    pub fn name(self) -> &'static str {
        match self {
            StampKind::Image => "image",
            StampKind::Shape => "shape",
            StampKind::Drawing => "drawing",
        }
    }
}

/// A colour a stamp was saved with, under a name, for choosing colours later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaletteEntry {
    pub name: String,
    /// `#rrggbb`, or `#rrggbbaa` when the colour has alpha.
    pub color: String,
}

/// What a stamp file records beside its drawing: its kind, a short description and its palette.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StampMeta {
    #[serde(default)]
    pub kind: StampKind,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub palette: Vec<PaletteEntry>,
}

/// A caller's choice for one captured colour: the colour as captured (`from`), the name it gets
/// and an optional default colour the saved stamp uses in its place.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteChoice {
    pub from: String,
    pub name: String,
    pub color: Option<String>,
}

/// A saved stamp, as listed.
#[derive(Clone)]
pub struct Stamp {
    pub slug: String,
    pub name: String,
    /// Width and height in document units.
    pub size: [f32; 2],
    pub kind: StampKind,
    /// A short description, such as "Shape · Rect" or "Drawing · 14 elements".
    pub detail: String,
    /// The colours the stamp was saved with, named; empty for stamps saved before palettes.
    pub palette: Vec<PaletteEntry>,
    pub document: Document,
    /// The stamp's own image folder and its preview cache.
    pub assets: Arc<Assets>,
}

/// The stamps folder in Crtalo's data folder, or `None` when no home folder can be found.
pub fn dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(folder) = TEST_DIR.with(|f| f.borrow().clone()) {
        return Some(folder);
    }
    crate::paths::try_current()
        .ok()
        .map(|dirs| dirs.data.join("stamps"))
}

// Tests point the stamps folder at their own temporary folder on their own thread, so the
// service's stamp routing (which reads `dir`) never touches the user's real stamps.
#[cfg(test)]
thread_local! {
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Sets, or with `None` clears, the stamps folder `dir` reports on this thread.
#[cfg(test)]
pub fn set_test_dir(folder: Option<PathBuf>) {
    TEST_DIR.with(|f| *f.borrow_mut() = folder);
}

/// A file-name safe name: lower case words joined by dashes.
pub fn slug_of(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(60).collect();
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "stamp".to_owned()
    } else {
        out.to_owned()
    }
}

/// Only what `slug` makes, so a name from outside cannot reach another folder.
fn checked(slug: &str) -> Result<&str, String> {
    let ok = !slug.is_empty()
        && slug.len() <= 80
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(slug)
    } else {
        Err("That is not a stamp name".into())
    }
}

fn file_of(dir: &Path, slug: &str) -> PathBuf {
    dir.join(format!("{slug}{SUFFIX}"))
}

/// The folder of a stamp's images.
pub fn assets_folder(dir: &Path, slug: &str) -> PathBuf {
    dir.join(format!("{slug}.assets"))
}

/// A slug not used by any stamp yet, from `base`: base, base-2, base-3...
fn unique(dir: &Path, base: &str) -> String {
    let mut candidate = base.to_owned();
    let mut n = 2;
    while file_of(dir, &candidate).exists() || assets_folder(dir, &candidate).exists() {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    candidate
}

fn clean_name(name: &str) -> String {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        "Stamp".to_owned()
    } else {
        name
    }
}

/// The size of what a document draws, or none when it is empty.
fn size_of(document: &Document) -> [f32; 2] {
    geometry::content_bounds(document, |_| true).map_or([0.0, 0.0], |b| [b[2] - b[0], b[3] - b[1]])
}

/// Reads one stamp.
pub fn load(dir: &Path, slug: &str) -> Result<Stamp, String> {
    let slug = checked(slug)?;
    let path = file_of(dir, slug);
    let meta = std::fs::metadata(&path).map_err(|e| format!("No such stamp: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("That stamp file is not a plain file of a sensible size".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let document = crate::scene::parse_document(&bytes).map_err(|e| e.to_string())?;
    document.validate()?;
    // A stamp saved before kinds existed has no record: it is a drawing with no palette.
    let meta = document.meta.stamp.clone().unwrap_or_else(|| StampMeta {
        kind: StampKind::Drawing,
        detail: drawing_detail(document.elements.len()),
        palette: Vec::new(),
    });
    Ok(Stamp {
        slug: slug.to_owned(),
        name: document.meta.title.clone(),
        size: size_of(&document),
        kind: meta.kind,
        detail: meta.detail,
        palette: meta.palette,
        document,
        assets: Arc::new(Assets::at(assets_folder(dir, slug))),
    })
}

/// What a set of elements is, and a short description of it: exactly one image, or exactly one
/// shape (anything but a stroke, a path or a connector), is named as such; anything else is a
/// drawing. A label is part of its shape, and parents and children play no part.
pub fn classify(elements: &[Element]) -> (StampKind, String) {
    if let [only] = elements {
        if only.kind == "image" {
            let extension = only
                .image
                .as_ref()
                .and_then(|image| image.asset.rsplit_once('.'))
                .map(|(_, extension)| extension.to_ascii_uppercase())
                .filter(|extension| !extension.is_empty() && extension.len() <= 5);
            let detail = match extension {
                Some(extension) => format!("Image · {extension}"),
                None => "Image".to_owned(),
            };
            return (StampKind::Image, detail);
        }
        if !geometry::is_path(only) {
            return (
                StampKind::Shape,
                format!("Shape · {}", kind_label(&only.kind)),
            );
        }
    }
    (StampKind::Drawing, drawing_detail(elements.len()))
}

fn drawing_detail(count: usize) -> String {
    format!(
        "Drawing · {count} element{}",
        if count == 1 { "" } else { "s" }
    )
}

/// An element kind as a short label: `rect` is "Rect", `ui_button` is "UI button".
fn kind_label(kind: &str) -> String {
    if let Some(rest) = kind.strip_prefix("ui_") {
        return format!("UI {}", rest.replace('_', " "));
    }
    let text = kind.replace('_', " ");
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

/// A colour as `#rrggbb`, or `#rrggbbaa` with alpha, in lower case. Anything that is not a literal
/// hex colour (`transparent`, `auto`, a token reference) is `None`.
pub fn hex_colour(text: &str) -> Option<String> {
    let text = text.trim().to_ascii_lowercase();
    let digits = text.strip_prefix('#')?;
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match digits.len() {
        3 | 4 => Some(format!(
            "#{}",
            digits.chars().flat_map(|c| [c, c]).collect::<String>()
        )),
        6 | 8 => Some(format!("#{digits}")),
        _ => None,
    }
}

/// The channels of a normalised colour, with alpha 255 when it has none.
fn channels(colour: &str) -> Option<[i32; 4]> {
    let digits = colour.strip_prefix('#')?;
    let byte = |i: usize| {
        u8::from_str_radix(digits.get(i..i + 2)?, 16)
            .ok()
            .map(i32::from)
    };
    let alpha = if digits.len() == 8 { byte(6)? } else { 255 };
    Some([byte(0)?, byte(2)?, byte(4)?, alpha])
}

/// The largest channel difference between two colours; colours that cannot be compared, or that
/// differ in having alpha, are infinitely far apart.
fn distance(a: &str, b: &str) -> i32 {
    match (channels(a), channels(b)) {
        (Some(x), Some(y)) if a.len() == b.len() => x
            .iter()
            .zip(y)
            .map(|(p, q)| (p - q).abs())
            .max()
            .unwrap_or(0),
        _ => i32::MAX,
    }
}

/// The colours a set of elements paints, with how much each paints. A fill weighs its box's
/// area; a stroke weighs its outline (the perimeter times the width), which is less; text weighs
/// a small share of its box. SVG pictures paint the colours they are drawn in (see
/// [`image_palette`]). `folders` are where the pictures' files are read from.
fn tally(elements: &[Element], folders: &[PathBuf]) -> Vec<(String, f32)> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<(String, f32)> = Vec::new();
    let mut add = |colour: String, weight: f32| {
        let weight = weight.max(1.0);
        match index.get(&colour) {
            Some(&i) => out[i].1 += weight,
            None => {
                index.insert(colour.clone(), out.len());
                out.push((colour, weight));
            }
        }
    };
    for e in elements {
        let (w, h) = (e.w.abs(), e.h.abs());
        if let Some(colour) = hex_colour(&e.style.fill) {
            add(colour, w * h);
        }
        if let Some(colour) = hex_colour(&e.style.stroke) {
            add(colour, (w + h) * e.style.stroke_width.max(1.0) * 0.5);
        }
        if e.label.is_some()
            && let Some(colour) = e.style.text_color.as_deref().and_then(hex_colour)
        {
            add(colour, w * h * 0.05);
        }
    }
    for (colour, weight) in image_palette(elements, folders) {
        if let Some(colour) = hex_colour(&colour) {
            add(colour, weight);
        }
    }
    out
}

/// The colours an SVG picture is drawn in, as the palette sees them: each colour the file uses,
/// with the picture's colour swap applied, weighted by the picture's area shared among its colours.
/// Raster pictures have no colours the palette can take, and neither has an SVG that cannot be read.
fn image_palette(elements: &[Element], folders: &[PathBuf]) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    for e in elements {
        let Some(data) = e.image.as_ref() else {
            continue;
        };
        let Some(source) = svg_source(data, folders) else {
            continue;
        };
        if source.is_empty() {
            continue;
        }
        let share = (e.w.abs() * e.h.abs()).max(1.0) / source.len() as f32;
        for from in &source {
            out.push((shown_as(from, &data.colors), share));
        }
    }
    out
}

/// The colours an SVG picture's file uses, as `#rrggbb`, when the picture is an SVG whose file can
/// be read. The file is the picture's asset, found in the first of `folders` that holds it.
fn svg_source(data: &ImageData, folders: &[PathBuf]) -> Option<Vec<String>> {
    if !data.asset.ends_with(".svg") {
        return None;
    }
    let bytes = crate::assets::load_from(folders, &data.asset).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    Some(crate::svg_colors::colors(&text))
}

/// The colour a colour of an SVG file is drawn in: its swap's `to`, or the colour itself.
fn shown_as(from: &str, swaps: &[ColorSwap]) -> String {
    swaps
        .iter()
        .find(|c| c.from.eq_ignore_ascii_case(from))
        .map_or_else(|| from.to_owned(), |c| c.to.clone())
}

/// Merges colours that are one colour within `MERGE_WITHIN` per channel (heaviest first, so the
/// group keeps its heaviest colour), then keeps the `MAX_PALETTE` heaviest groups.
fn merged(mut tally: Vec<(String, f32)>) -> Vec<(String, f32)> {
    // A stable sort: colours that paint the same amount keep the order they were first used in.
    tally.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut groups: Vec<(String, f32)> = Vec::new();
    for (colour, weight) in tally {
        match groups
            .iter_mut()
            .find(|(rep, _)| distance(rep, &colour) <= MERGE_WITHIN)
        {
            Some(group) => group.1 += weight,
            None => groups.push((colour, weight)),
        }
    }
    groups.sort_by(|a, b| b.1.total_cmp(&a.1));
    groups.truncate(MAX_PALETTE);
    groups
}

/// The colours a selection uses, as named palette entries ("Colour 1" is the one that paints
/// most), as they are drawn now: SVG pictures contribute the colours of their files as recoloured.
/// Colours that are near one another are one entry; at most `MAX_PALETTE` entries.
pub fn capture_palette(elements: &[Element], folders: &[PathBuf]) -> Vec<PaletteEntry> {
    merged(tally(elements, folders))
        .into_iter()
        .enumerate()
        .map(|(i, (color, _))| PaletteEntry {
            name: format!("Colour {}", i + 1),
            color,
        })
        .collect()
}

/// The entry a colour belongs to: the nearest one of the palette. Colours that were folded into
/// the palette map to their nearest kept entry.
fn entry_of(colour: &str, palette: &[PaletteEntry]) -> Option<usize> {
    palette
        .iter()
        .enumerate()
        .filter(|(_, e)| e.color.len() == colour.len())
        .min_by_key(|(_, e)| distance(&e.color, colour))
        .filter(|(_, e)| distance(&e.color, colour) != i32::MAX)
        .map(|(i, _)| i)
}

/// Applies a caller's names and default colours to the captured palette. Every `from` must be a
/// colour captured from the selection; the error lists the ones that were.
fn apply_choices(palette: &mut [PaletteEntry], choices: &[PaletteChoice]) -> Result<(), String> {
    let captured = palette
        .iter()
        .map(|e| e.color.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut named = HashSet::new();
    for choice in choices {
        let index = hex_colour(&choice.from)
            .and_then(|from| palette.iter().position(|e| e.color == from))
            .ok_or_else(|| {
                format!(
                    "{} is not a colour captured from this selection. The captured colours are: {captured}",
                    choice.from
                )
            })?;
        if !named.insert(index) {
            return Err(format!("{} is named more than once", choice.from));
        }
        let name = choice.name.trim();
        if name.is_empty() || name.chars().count() > MAX_PALETTE_NAME {
            return Err(format!(
                "A palette name must be 1 to {MAX_PALETTE_NAME} characters"
            ));
        }
        palette[index].name = name.to_owned();
        if let Some(text) = &choice.color {
            palette[index].color = hex_colour(text)
                .ok_or_else(|| format!("{text} is not a colour; write it as #rrggbb"))?;
        }
    }
    for (i, entry) in palette.iter().enumerate() {
        if palette[..i].iter().any(|other| other.name == entry.name) {
            return Err(format!("Two palette entries are called {}", entry.name));
        }
    }
    Ok(())
}

/// Replaces a colour with its entry's new default, when the entry has one.
fn recolour(colour: &mut String, captured: &[PaletteEntry], palette: &[PaletteEntry]) {
    if let Some(i) = hex_colour(colour).and_then(|c| entry_of(&c, captured))
        && palette[i].color != captured[i].color
    {
        colour.clone_from(&palette[i].color);
    }
}

/// The palette tags and default colours of one saved element. Tags name the entry each colour
/// came from, read before any default is applied. An SVG picture's colour swaps are named the same
/// way, and each takes its entry's default: the colour it is drawn in when the default is the
/// captured colour, so a stamp saved as it is draws as it was.
fn tag_and_recolour(
    e: &mut Element,
    stamp: &str,
    captured: &[PaletteEntry],
    palette: &[PaletteEntry],
    folders: &[PathBuf],
) {
    let named = |colour: &str| {
        hex_colour(colour)
            .and_then(|c| entry_of(&c, captured))
            .map(|i| palette[i].name.clone())
    };
    let tags = PaletteTags {
        stamp: Some(stamp.to_owned()),
        fill: named(&e.style.fill),
        stroke: named(&e.style.stroke),
        text: e.style.text_color.as_deref().and_then(named),
    };
    recolour(&mut e.style.fill, captured, palette);
    recolour(&mut e.style.stroke, captured, palette);
    if let Some(text) = &mut e.style.text_color {
        recolour(text, captured, palette);
    }
    e.palette = Some(tags);
    if let Some(data) = e.image.as_mut() {
        tag_svg(data, folders, captured, palette);
    }
}

/// Names an SVG picture's colour swaps by their palette entries, and sets each to its entry's
/// default. A colour the palette does not hold keeps the swap it had.
fn tag_svg(
    data: &mut ImageData,
    folders: &[PathBuf],
    captured: &[PaletteEntry],
    palette: &[PaletteEntry],
) {
    let Some(source) = svg_source(data, folders) else {
        return;
    };
    let mut swaps = Vec::new();
    for from in &source {
        let shown = shown_as(from, &data.colors);
        let entry = hex_colour(&shown).and_then(|c| entry_of(&c, captured));
        match entry {
            Some(i) => {
                let to = if palette[i].color == captured[i].color {
                    shown
                } else {
                    palette[i].color.clone()
                };
                swaps.push(ColorSwap {
                    from: from.clone(),
                    to,
                    name: Some(palette[i].name.clone()),
                });
            }
            None => swaps.extend(
                data.colors
                    .iter()
                    .find(|c| c.from.eq_ignore_ascii_case(from))
                    .cloned(),
            ),
        }
    }
    data.colors = swaps;
}

/// Every readable stamp, by name.
pub fn list(dir: &Path) -> Vec<Stamp> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut stamps: Vec<Stamp> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let slug = name.strip_suffix(SUFFIX)?;
            load(dir, slug).ok()
        })
        .collect();
    stamps.sort_by_key(|s| s.name.to_lowercase());
    stamps
}

/// Makes elements independent copies, for a stamp snapshot: drops the link to a component
/// master, the named-style reference and any named connector port from each element.
///
/// Everything visible stays: geometry, the resolved concrete style (a valid element's colours
/// are literals, not token references), groups, parents and bindings. A port's fraction is kept
/// as its ordinary anchor, so a connector still attaches at the same point, just without the
/// port name. Only the elements given are touched; callers pass copies they own, so a source
/// drawing, its live elements and any stamp file on disk are never changed here.
pub fn make_independent(elements: &mut [Element]) {
    for e in elements {
        e.component = None;
        e.style_ref = None;
        if let Some(bindings) = &mut e.bindings {
            bindings.start_port = None;
            bindings.end_port = None;
        }
    }
}

/// Saves `elements` as a stamp named `name`, moved to the origin, with fresh ids and the images
/// they use copied from the first of `images` folders that holds them. The stamp records its kind
/// and its palette. `palette` names the captured colours (and may give them default colours);
/// without it the captured names and colours are kept. Returns the stamp's slug.
pub fn save(
    dir: &Path,
    name: &str,
    elements: Vec<Element>,
    images: &[PathBuf],
    palette: Option<&[PaletteChoice]>,
) -> Result<String, String> {
    write_allowed()?;
    if elements.is_empty() {
        return Err("Select something to save as a stamp".into());
    }
    let name = clean_name(name);
    let mut document = Document::default();
    document.meta.title = name.clone();
    document.elements = elements;
    let [left, top, _, _] = geometry::content_bounds(&document, |_| true).unwrap_or([0.0; 4]);
    // Fresh ids, and links only to what is in the stamp.
    let ids: HashMap<String, String> = document
        .elements
        .iter()
        .map(|e| (e.id.clone(), format!("el_{}", Uuid::new_v4().simple())))
        .collect();
    for e in &mut document.elements {
        e.x -= left;
        e.y -= top;
        e.id = ids[&e.id].clone();
        e.parent = e.parent.as_ref().and_then(|p| ids.get(p).cloned());
        if let Some(bindings) = &mut e.bindings {
            bindings.start_id = bindings
                .start_id
                .as_ref()
                .and_then(|id| ids.get(id).cloned());
            bindings.end_id = bindings.end_id.as_ref().and_then(|id| ids.get(id).cloned());
        }
    }
    // A stamp is a snapshot: no master list, token or named style is saved with it, so the
    // elements must not carry links to one. This document's lists stay empty, as `default` made
    // them, and the elements keep their resolved look.
    make_independent(&mut document.elements);
    // The kind and colours come from the saved elements. The default colours are applied after
    // the palette is captured, so the captured colours still map each element to its entry.
    let (kind, detail) = classify(&document.elements);
    let captured = capture_palette(&document.elements, images);
    let mut palette_entries = captured.clone();
    if let Some(choices) = palette {
        apply_choices(&mut palette_entries, choices)?;
    }
    for e in &mut document.elements {
        tag_and_recolour(e, &name, &captured, &palette_entries, images);
    }
    document.meta.stamp = Some(StampMeta {
        kind,
        detail,
        palette: palette_entries,
    });
    document.validate()?;
    private_directory(dir)?;
    let slug = unique(dir, &slug_of(&name));
    let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    replace_private(&file_of(dir, &slug), &bytes)?;
    if let Err(e) = copy_images(images, &assets_folder(dir, &slug), &document) {
        let _ = std::fs::remove_file(file_of(dir, &slug));
        return Err(e);
    }
    Ok(slug)
}

/// Copies the images `document` uses into `target`, each from the first folder that holds it.
fn copy_images(folders: &[PathBuf], target: &Path, document: &Document) -> Result<(), String> {
    for name in referenced(document) {
        let bytes = crate::assets::load_from(folders, name)
            .map_err(|e| format!("An image in this drawing cannot be saved: {e}"))?;
        crate::assets::keep_embedded(target, name, &bytes)?;
    }
    Ok(())
}

/// Renames a stamp. Returns its slug, which changes with the name.
///
/// The images move first, then the new document is written, then the old document is removed. A
/// failure at any step undoes the steps before it, so the stamp stays usable under its old name.
pub fn rename(dir: &Path, slug: &str, name: &str) -> Result<String, String> {
    write_allowed()?;
    let mut stamp = load(dir, slug)?;
    let name = clean_name(name);
    stamp.document.meta.title = name.clone();
    let base = slug_of(&name);
    let next = if base == slug {
        slug.to_owned()
    } else {
        unique(dir, &base)
    };
    let bytes = serde_json::to_vec_pretty(&stamp.document).map_err(|e| e.to_string())?;
    if next == slug {
        return replace_private(&file_of(dir, slug), &bytes).map(|()| next);
    }
    let old_assets = assets_folder(dir, slug);
    let moved = old_assets.is_dir();
    if moved {
        std::fs::rename(&old_assets, assets_folder(dir, &next)).map_err(|e| e.to_string())?;
    }
    let undo_images = || {
        if moved {
            let _ = std::fs::rename(assets_folder(dir, &next), &old_assets);
        }
    };
    if let Err(e) = replace_private(&file_of(dir, &next), &bytes) {
        undo_images();
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(file_of(dir, slug)) {
        let _ = std::fs::remove_file(file_of(dir, &next));
        undo_images();
        return Err(e.to_string());
    }
    Ok(next)
}

/// Deletes a stamp and its images.
pub fn delete(dir: &Path, slug: &str) -> Result<(), String> {
    write_allowed()?;
    let slug = checked(slug)?;
    std::fs::remove_file(file_of(dir, slug))
        .map_err(|e| format!("Cannot delete the stamp: {e}"))?;
    let assets = assets_folder(dir, slug);
    if assets.is_dir() {
        std::fs::remove_dir_all(&assets).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The palette entry names the elements use, in the order they first appear: the names their
/// colours were tagged with, and the names of their SVG colour swaps.
pub fn entry_names(elements: &[Element]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut note = |name: &Option<String>| {
        if let Some(name) = name
            && !names.contains(name)
        {
            names.push(name.clone());
        }
    };
    for e in elements {
        if let Some(tags) = &e.palette {
            note(&tags.fill);
            note(&tags.stroke);
            note(&tags.text);
        }
        if let Some(data) = &e.image {
            for swap in &data.colors {
                note(&swap.name);
            }
        }
    }
    names
}

/// The colour an entry is drawn in across the elements: the first one tagged or named with it.
fn current_colour_of(elements: &[Element], name: &str) -> Option<String> {
    elements.iter().find_map(|e| {
        let tags = e.palette.as_ref();
        let tagged = |slot: &Option<String>| slot.as_deref() == Some(name);
        if tags.is_some_and(|t| tagged(&t.fill)) {
            return Some(e.style.fill.clone());
        }
        if tags.is_some_and(|t| tagged(&t.stroke)) {
            return Some(e.style.stroke.clone());
        }
        if tags.is_some_and(|t| tagged(&t.text)) {
            return e.style.text_color.clone();
        }
        e.image.as_ref().and_then(|data| {
            data.colors
                .iter()
                .find(|c| c.name.as_deref() == Some(name))
                .map(|c| c.to.clone())
        })
    })
}

/// Recolours palette entries of the elements: `colors` maps an entry name to its new `#rrggbb`.
/// A fill, outline or text colour tagged with the entry takes the colour; an SVG colour swap named
/// with the entry is drawn in it. Only these elements change, and nothing is saved anywhere.
///
/// Errors, with nothing changed, when an entry is not among the elements (the error lists the
/// names they have) or a colour is not a `#` colour.
pub fn recolor(elements: &mut [Element], colors: &HashMap<String, String>) -> Result<(), String> {
    let present = entry_names(elements);
    let mut wanted: Vec<(&String, &String)> = colors.iter().collect();
    wanted.sort();
    let mut resolved: HashMap<String, String> = HashMap::new();
    for (name, colour) in wanted {
        if !present.contains(name) {
            return Err(if present.is_empty() {
                format!("These elements have no stamp colours, so {name} cannot be changed")
            } else {
                format!(
                    "No palette colour called {name}. The colours in these elements are: {}",
                    present.join(", ")
                )
            });
        }
        let hex = hex_colour(colour)
            .ok_or_else(|| format!("{colour} is not a colour; write it as #rrggbb"))?;
        resolved.insert(name.clone(), hex);
    }
    for e in elements {
        if let Some(tags) = &e.palette {
            if let Some(colour) = tags.fill.as_ref().and_then(|n| resolved.get(n)) {
                e.style.fill = colour.clone();
            }
            if let Some(colour) = tags.stroke.as_ref().and_then(|n| resolved.get(n)) {
                e.style.stroke = colour.clone();
            }
            if let Some(colour) = tags.text.as_ref().and_then(|n| resolved.get(n)) {
                e.style.text_color = Some(colour.clone());
            }
        }
        if let Some(data) = e.image.as_mut() {
            for swap in &mut data.colors {
                if let Some(colour) = swap.name.as_ref().and_then(|n| resolved.get(n)) {
                    swap.to = colour.clone();
                }
            }
        }
    }
    Ok(())
}

/// Rewrites a stamp's palette: `entries` are the stamp's entries in their order, each with the
/// name and default colour it should have. The stamp's elements follow: their tags are renamed, and
/// their colours and SVG colour swaps take the new defaults. Placed copies are not touched.
pub fn update_palette(dir: &Path, slug: &str, entries: &[PaletteEntry]) -> Result<(), String> {
    write_allowed()?;
    let stamp = load(dir, slug)?;
    if entries.len() != stamp.palette.len() {
        return Err(format!(
            "This stamp has {} palette colours; {} were given",
            stamp.palette.len(),
            entries.len()
        ));
    }
    let mut next: Vec<PaletteEntry> = Vec::new();
    for entry in entries {
        let name = entry.name.trim();
        if name.is_empty() || name.chars().count() > MAX_PALETTE_NAME {
            return Err(format!(
                "A palette name must be 1 to {MAX_PALETTE_NAME} characters"
            ));
        }
        if next.iter().any(|other| other.name == name) {
            return Err(format!("Two palette entries are called {name}"));
        }
        let color = hex_colour(&entry.color)
            .ok_or_else(|| format!("{} is not a colour; write it as #rrggbb", entry.color))?;
        next.push(PaletteEntry {
            name: name.to_owned(),
            color,
        });
    }
    // Each stored name maps to its new name and default colour.
    let renamed: HashMap<String, (String, String)> = stamp
        .palette
        .iter()
        .zip(&next)
        .map(|(old, new)| (old.name.clone(), (new.name.clone(), new.color.clone())))
        .collect();
    let mut document = stamp.document;
    for e in &mut document.elements {
        if let Some(tags) = e.palette.as_mut() {
            if let Some((name, colour)) = tags.fill.as_ref().and_then(|n| renamed.get(n)) {
                tags.fill = Some(name.clone());
                e.style.fill = colour.clone();
            }
            if let Some((name, colour)) = tags.stroke.as_ref().and_then(|n| renamed.get(n)) {
                tags.stroke = Some(name.clone());
                e.style.stroke = colour.clone();
            }
            if let Some((name, colour)) = tags.text.as_ref().and_then(|n| renamed.get(n)) {
                tags.text = Some(name.clone());
                e.style.text_color = Some(colour.clone());
            }
        }
        if let Some(data) = e.image.as_mut() {
            for swap in &mut data.colors {
                if let Some((name, colour)) = swap.name.as_ref().and_then(|n| renamed.get(n)) {
                    swap.name = Some(name.clone());
                    swap.to = colour.clone();
                }
            }
        }
    }
    if let Some(meta) = document.meta.stamp.as_mut() {
        meta.palette = next;
    }
    document.validate()?;
    let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    replace_private(&file_of(dir, slug), &bytes)
}

#[cfg(not(target_arch = "wasm32"))]
impl AppState {
    fn stamp_folder(&self) -> Option<PathBuf> {
        self.stamp_dir.clone().or_else(dir)
    }

    /// Re-reads the stamps. Called when the list opens and after any change to it.
    pub fn refresh_stamps(&mut self) {
        self.stamps = self.stamp_folder().map(|d| list(&d)).unwrap_or_default();
        for stamp in &mut self.stamps {
            // Share the window's bounded cache, decoder limit and waker, but keep the stamp's
            // own folder. In snapshot mode this also keeps image decoding synchronous.
            stamp.assets = Arc::new(self.assets.for_folder(stamp.assets.folder().to_path_buf()));
        }
    }

    pub fn open_stamps(&mut self) {
        self.refresh_stamps();
        self.popover = Some(Popover::Stamps);
    }

    /// What saving the selection would make: its kind, its description and its colours. The name
    /// dialog shows this before the stamp is saved.
    pub fn stamp_preview(&self) -> StampMeta {
        let elements: Vec<Element> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .cloned()
            .collect();
        let (kind, detail) = classify(&elements);
        StampMeta {
            kind,
            detail,
            palette: capture_palette(&elements, &self.assets.folders()),
        }
    }

    /// The selected elements, copied, in drawing order.
    fn selected_elements(&self) -> Vec<Element> {
        self.store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .cloned()
            .collect()
    }

    /// The palette entries the selection uses, each with its current colour, in the order they
    /// first appear. Empty when nothing selected came from a stamp.
    pub fn selected_stamp_colours(&self) -> Vec<(String, String)> {
        let elements = self.selected_elements();
        entry_names(&elements)
            .into_iter()
            .filter_map(|name| {
                let colour = current_colour_of(&elements, &name)?;
                Some((name, colour))
            })
            .collect()
    }

    /// The name of the stamp the selection's palette came from, when the selection has one.
    pub fn selected_stamp_name(&self) -> Option<String> {
        self.selected_elements()
            .iter()
            .find_map(|e| e.palette.as_ref().and_then(|t| t.stamp.clone()))
    }

    /// Makes a palette entry the one being changed, and shows its colour in the hex field.
    pub fn select_stamp_colour(&mut self, name: &str) {
        let colour = current_colour_of(&self.selected_elements(), name).unwrap_or_default();
        self.stamp_colour = Some(name.to_owned());
        self.sync_stamp_hex(&colour);
    }

    /// Keeps the stamp colour's hex field on `colour`, unless the person is typing in it.
    pub fn sync_stamp_hex(&self, colour: &str) {
        if !self.stamp_hex.borrow().focused {
            *self.stamp_hex.borrow_mut() = TextEdit::new(colour.trim_start_matches('#'));
        }
    }

    /// Recolours a palette entry in the selected elements only, as one undo step.
    pub fn set_stamp_colour(&mut self, name: &str, colour: &str) {
        if self.modal != Modal::None {
            return;
        }
        let Some(hex) = hex_colour(colour) else {
            self.error = Some(format!("{colour} is not a colour; write it as #rrggbb"));
            return;
        };
        let colors = HashMap::from([(name.to_owned(), hex.clone())]);
        if self.recolour_selected(&colors) {
            self.sync_stamp_hex(&hex);
        }
    }

    /// Applies palette colours to the selected elements, as one undo step. Returns whether the
    /// drawing changed. Naming an entry the selection does not hold is refused, as `recolor` is.
    fn recolour_selected(&mut self, colors: &HashMap<String, String>) -> bool {
        let mut next = self.store.document.clone();
        let mut picked: Vec<Element> = next
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .cloned()
            .collect();
        if let Err(e) = recolor(&mut picked, colors) {
            self.error = Some(e);
            return false;
        }
        for copy in picked {
            if let Some(slot) = next.elements.iter_mut().find(|e| e.id == copy.id) {
                *slot = copy;
            }
        }
        self.commit(next)
    }

    /// Whether the stamp called `name` is still in the library. The list from the last refresh
    /// answers first; otherwise the stamp's file is looked for by its name, since the list is only
    /// read when the library opens. Stamps are saved under their names' slugs.
    pub fn stamp_exists(&self, name: &str) -> bool {
        if self.stamps.iter().any(|s| s.name == name) {
            return true;
        }
        self.stamp_folder()
            .is_some_and(|folder| file_of(&folder, &slug_of(name)).is_file())
    }

    /// Applies the hex typed in the stamp colour field to the entry being changed.
    pub fn apply_stamp_hex(&mut self) {
        let Some(name) = self.stamp_colour.clone() else {
            return;
        };
        let text = self.stamp_hex.borrow().text.clone();
        if let Some(hex) = hex_colour(&format!("#{}", text.trim_start_matches('#'))) {
            self.set_stamp_colour(&name, &hex);
        }
    }

    /// Restores the selection's palette colours to the defaults of the stamp they came from, as
    /// one undo step. Entries the stamp no longer has keep their colours.
    pub fn reset_stamp_colours(&mut self) {
        let Some(name) = self.selected_stamp_name() else {
            return;
        };
        // The defaults are read fresh from the library, so a stamp changed elsewhere is up to date.
        let stamp = self
            .stamp_folder()
            .map(|folder| list(&folder))
            .unwrap_or_default()
            .into_iter()
            .find(|s| s.name == name);
        let Some(stamp) = stamp else {
            self.error = Some(format!("The stamp “{name}” no longer exists"));
            return;
        };
        let present = entry_names(&self.selected_elements());
        let colors: HashMap<String, String> = stamp
            .palette
            .into_iter()
            .filter(|entry| present.contains(&entry.name))
            .map(|entry| (entry.name, entry.color))
            .collect();
        self.recolour_selected(&colors);
    }

    /// Asks to edit a stamp's palette: each entry's name and default colour.
    pub fn begin_edit_stamp_palette(&mut self, slug: &str) {
        let Some(stamp) = self.stamps.iter().find(|s| s.slug == slug) else {
            return;
        };
        self.stamp_palette_edit = stamp
            .palette
            .iter()
            .map(|e| {
                (
                    TextEdit::new(e.name.clone()),
                    TextEdit::new(e.color.clone()),
                )
            })
            .collect();
        self.stamp_palette_target = Some(slug.to_owned());
        self.modal = Modal::StampPalette;
    }

    pub fn close_stamp_palette(&mut self) {
        self.modal = Modal::None;
        self.stamp_palette_target = None;
        self.stamp_palette_edit.clear();
    }

    /// Saves the edited names and default colours into the stamp's file. Placed copies keep theirs.
    pub fn confirm_stamp_palette(&mut self) {
        let Some(slug) = self.stamp_palette_target.clone() else {
            return;
        };
        let Some(folder) = self.stamp_folder() else {
            self.error = Some("No folder to keep stamps in".into());
            return;
        };
        let entries: Vec<PaletteEntry> = self
            .stamp_palette_edit
            .iter()
            .map(|(name, colour)| PaletteEntry {
                name: name.text.clone(),
                color: colour.text.trim().to_owned(),
            })
            .collect();
        match update_palette(&folder, &slug, &entries) {
            Ok(()) => {
                self.status = "Stamp colours saved".into();
                self.close_stamp_palette();
                self.refresh_stamps();
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Asks for a name, then saves the selection as a stamp.
    pub fn begin_save_stamp(&mut self) {
        if self.selected.is_empty() || self.modal != Modal::None {
            return;
        }
        let count = self.stamps.len() + 1;
        self.stamp_target = None;
        self.stamp_name = TextEdit::new(format!("Stamp {count}"));
        self.modal = Modal::StampName;
    }

    /// Asks for a new name for a stamp.
    pub fn begin_rename_stamp(&mut self, slug: &str) {
        let Some(stamp) = self.stamps.iter().find(|s| s.slug == slug) else {
            return;
        };
        self.stamp_name = TextEdit::new(stamp.name.clone());
        self.stamp_target = Some(slug.to_owned());
        self.modal = Modal::StampName;
    }

    pub fn close_stamp_name(&mut self) {
        self.modal = Modal::None;
        self.stamp_target = None;
    }

    /// Saves the selection under the typed name, or renames the stamp being renamed.
    pub fn confirm_stamp_name(&mut self) {
        let Some(folder) = self.stamp_folder() else {
            self.error = Some("No folder to keep stamps in".into());
            return;
        };
        let name = self.stamp_name.text.clone();
        let result = match self.stamp_target.clone() {
            Some(slug) => rename(&folder, &slug, &name).map(|_| ()),
            None => {
                let elements: Vec<Element> = self
                    .store
                    .document
                    .elements
                    .iter()
                    .filter(|e| self.selected.contains(&e.id))
                    .cloned()
                    .collect();
                save(&folder, &name, elements, &self.assets.folders(), None).map(|_| ())
            }
        };
        match result {
            Ok(()) => {
                self.status = format!("Stamp “{}” saved", clean_name(&name));
                self.close_stamp_name();
                self.refresh_stamps();
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn delete_stamp(&mut self, slug: &str) {
        let Some(folder) = self.stamp_folder() else {
            return;
        };
        match delete(&folder, slug) {
            Ok(()) => self.refresh_stamps(),
            Err(e) => self.error = Some(e),
        }
    }

    /// Places a stamp at the pointer, with fresh ids, and selects it.
    pub fn insert_stamp(&mut self, slug: &str) {
        let Some(folder) = self.stamp_folder() else {
            return;
        };
        let stamp = match load(&folder, slug) {
            Ok(stamp) => stamp,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        // Images are stored by content, so the same name works in this window's folder.
        let source = Assets::at(assets_folder(&folder, slug));
        for name in referenced(&stamp.document) {
            match source
                .load(name)
                .and_then(|bytes| self.assets.add_bytes(&bytes))
            {
                Ok(_) => {}
                Err(e) => {
                    self.error = Some(format!("An image in this stamp cannot be used: {e}"));
                    return;
                }
            }
        }
        self.popover = None;
        // Stamps saved before snapshots were independent may still carry component, style and
        // port links. They are stripped from this placement's copies only: the loaded stamp is
        // a fresh read of the file, and nothing writes it back.
        let mut elements = stamp.document.elements;
        make_independent(&mut elements);
        self.paste_elements(elements, self.cursor_world());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{
        ComponentLink, ComponentMaster, ComponentOverrides, ConnectionPort, DesignToken,
        NamedStyle, ParamValue, TokenKind,
    };
    use crate::scene::{Anchor, Bindings, Element, ImageData};

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("crtalo-stamps-{name}-{}", Uuid::new_v4().simple()))
    }

    fn png(side: u32) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(side, side)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 60.0, 40.0);
        e
    }

    #[cfg(unix)]
    #[test]
    fn a_rename_that_cannot_move_the_images_leaves_the_stamp_as_it_was() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("rename");
        let source = Assets::at(folder("rename-source"));
        let added = source.add_bytes(&png(4)).unwrap();
        let mut e = boxed("a", 0.0, 0.0);
        e.kind = "image".into();
        e.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..ImageData::default()
        });
        let slug = save(&dir, "Fox", vec![e], &source.folders(), None).unwrap();
        let before = std::fs::read(file_of(&dir, &slug)).unwrap();

        // The folder refuses new names, so the first step fails before anything has moved.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = rename(&dir, &slug, "Owl");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert!(result.is_err());
        assert_eq!(std::fs::read(file_of(&dir, &slug)).unwrap(), before);
        assert!(assets_folder(&dir, &slug).is_dir());
        assert!(!file_of(&dir, "owl").exists());
        let stamp = load(&dir, &slug).expect("the stamp still loads under its old name");
        assert_eq!(stamp.name, "Fox");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_become_file_names_and_never_paths() {
        assert_eq!(slug_of("Fox & Friends!"), "fox-friends");
        assert_eq!(slug_of("  Café 2  "), "caf-2");
        assert_eq!(slug_of("   "), "stamp");
        assert_eq!(slug_of("../../etc"), "etc");
        assert!(checked("../escape").is_err());
        assert!(checked("").is_err());
        assert!(checked("fox-2").is_ok());
    }

    #[test]
    fn a_saved_stamp_starts_at_the_origin_with_fresh_ids_and_lists() {
        let dir = folder("save");
        let mut a = boxed("a", 100.0, 200.0);
        let mut b = boxed("b", 140.0, 260.0);
        b.parent = Some("a".into());
        a.parent = Some("gone".into());
        let source = Assets::at(folder("src"));
        let slug = save(&dir, "Fox box", vec![a, b], &source.folders(), None).expect("saves");
        assert_eq!(slug, "fox-box");

        let listed = list(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Fox box");
        // Painted size: the box plus the stroke's edge, as the canvas draws it.
        assert!((listed[0].size[0] - 100.0).abs() < 4.0 && (listed[0].size[1] - 100.0).abs() < 4.0);

        let stamp = load(&dir, &slug).expect("loads");
        let (first, second) = (&stamp.document.elements[0], &stamp.document.elements[1]);
        // Moved so the painted area starts at the origin, with the layout kept.
        let painted = geometry::content_bounds(&stamp.document, |_| true).expect("content");
        assert!(painted[0].abs() < 0.01 && painted[1].abs() < 0.01);
        assert_eq!((second.x - first.x, second.y - first.y), (40.0, 60.0));
        assert!(first.id.starts_with("el_") && first.id != "a" && second.id != "b");
        assert_eq!(
            second.parent.as_deref(),
            Some(first.id.as_str()),
            "links follow"
        );
        assert_eq!(first.parent, None, "links to what is outside are dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_same_name_twice_gets_its_own_file_and_images_are_copied() {
        let dir = folder("twice");
        let source = Assets::at(folder("images"));
        let added = source.add_bytes(&png(4)).expect("image stored");
        let mut picture = boxed("p", 0.0, 0.0);
        picture.kind = "image".into();
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..Default::default()
        });
        let first =
            save(&dir, "Fox", vec![picture.clone()], &source.folders(), None).expect("saves");
        let second = save(
            &dir,
            "Fox",
            vec![boxed("q", 0.0, 0.0)],
            &source.folders(),
            None,
        )
        .expect("saves");
        assert_eq!((first.as_str(), second.as_str()), ("fox", "fox-2"));
        assert!(
            dir.join("fox.assets").join(&added.name).is_file(),
            "the image comes along"
        );
        assert_eq!(list(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_moves_the_file_and_images_and_delete_removes_both() {
        let dir = folder("rename");
        let source = Assets::at(folder("images"));
        let added = source.add_bytes(&png(4)).expect("image stored");
        let mut picture = boxed("p", 0.0, 0.0);
        picture.kind = "image".into();
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..Default::default()
        });
        let slug = save(&dir, "Fox", vec![picture], &source.folders(), None).expect("saves");

        let renamed = rename(&dir, &slug, "Owl").expect("renames");
        assert_eq!(renamed, "owl");
        assert!(!file_of(&dir, "fox").exists() && !dir.join("fox.assets").exists());
        assert!(dir.join("owl.assets").join(&added.name).is_file());
        assert_eq!(load(&dir, "owl").expect("loads").name, "Owl");

        let same = rename(&dir, "owl", "Owl!").expect("renames in place");
        assert_eq!(same, "owl", "a name that makes the same file keeps it");

        delete(&dir, "owl").expect("deletes");
        assert!(list(&dir).is_empty());
        assert!(!dir.join("owl.assets").exists());
        assert!(delete(&dir, "owl").is_err(), "nothing left to delete");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Component-instance boxes with a named style, a parent, and connectors bound to named
    /// ports (with the port fraction kept as the anchor), in resolved literal colours. The
    /// last-derived baseline and the target definitions below disagree with those colours, so a
    /// copy that followed either would be visibly different.
    fn linked_elements() -> Vec<Element> {
        let mut derived = boxed("derived-a", 100.0, 200.0);
        derived.style.stroke = "#ff0000".into();
        derived.style.fill = "#00ff00".into();
        let link = |template: &str, root: bool, derived: Option<Element>| {
            Some(ComponentLink {
                master_id: "master-1".into(),
                template_id: template.into(),
                root,
                params: if root {
                    [("accent".to_owned(), ParamValue::Text("$accent".into()))].into()
                } else {
                    Default::default()
                },
                last_derived: derived.map(Box::new),
                overrides: Some(ComponentOverrides {
                    stroke: Some("#123456".into()),
                    ..Default::default()
                }),
            })
        };
        let mut a = boxed("inst-a", 100.0, 200.0);
        (a.w, a.h) = (80.0, 50.0);
        a.label = Some("A".into());
        a.style.stroke = "#123456".into();
        a.style.fill = "#abcdef".into();
        a.style.stroke_width = 3.0;
        a.component = link("tpl-a", true, Some(derived));
        a.style_ref = Some("style-1".into());
        a.group = Some("pair".into());
        let mut b = boxed("inst-b", 200.0, 220.0);
        b.kind = "ellipse".into();
        (b.w, b.h) = (60.0, 40.0);
        b.style.stroke = "#123456".into();
        b.style.fill = "#abcdef".into();
        b.component = link("tpl-b", false, None);
        b.style_ref = Some("style-1".into());
        b.parent = Some("inst-a".into());
        b.group = Some("pair".into());
        let mut wire = Element::new("arrow", 180.0, 245.0);
        wire.id = "wire".into();
        (wire.w, wire.h) = (20.0, 0.0);
        wire.points = vec![[0.0, 0.0], [20.0, 0.0]];
        wire.style_ref = Some("style-1".into());
        wire.bindings = Some(Bindings {
            start_id: Some("inst-a".into()),
            end_id: Some("inst-b".into()),
            start_anchor: Some(Anchor::At([1.0, 0.5])),
            end_anchor: Some(Anchor::At([0.0, 0.5])),
            start_port: Some("out".into()),
            end_port: Some("in".into()),
        });
        // Bound to the instance at one end and to something outside the stamp at the other.
        let mut outside = wire.clone();
        outside.id = "outside-wire".into();
        outside.y = 280.0;
        if let Some(bindings) = &mut outside.bindings {
            bindings.start_anchor = Some(Anchor::At([0.5, 1.0]));
            bindings.end_anchor = Some(Anchor::At([0.25, 0.0]));
            bindings.end_id = Some("elsewhere".into());
        }
        vec![a, b, wire, outside]
    }

    fn target_master() -> ComponentMaster {
        let mut a = boxed("tpl-a", 0.0, 0.0);
        a.style.stroke = "#ff0000".into();
        ComponentMaster {
            id: "master-1".into(),
            name: "Target master".into(),
            description: String::new(),
            revision: 1,
            root_template_id: "tpl-a".into(),
            size: [140.0, 50.0],
            elements: vec![a, boxed("tpl-b", 100.0, 0.0)],
            ports: vec![
                ConnectionPort {
                    name: "out".into(),
                    template_id: "tpl-a".into(),
                    at: [1.0, 0.5],
                },
                ConnectionPort {
                    name: "in".into(),
                    template_id: "tpl-b".into(),
                    at: [0.0, 0.5],
                },
            ],
            parameters: Vec::new(),
        }
    }

    fn target_definitions(document: &mut Document) {
        document.components = vec![target_master()];
        document.tokens = vec![DesignToken {
            name: "accent".into(),
            kind: TokenKind::Color,
            value: "#0000ff".into(),
        }];
        document.named_styles = vec![NamedStyle {
            id: "style-1".into(),
            name: "Target style".into(),
            stroke: Some("#ff0000".into()),
            fill: Some("$accent".into()),
            text_color: None,
            stroke_width: None,
            corner_radius: None,
            opacity: None,
            font_size: None,
            dash: None,
            fill_style: None,
            font: None,
            align: None,
        }];
    }

    /// Writes a stamp the way the old `save` did: fresh ids were assigned, but component, style
    /// and port links were copied verbatim and no definitions were saved with it.
    fn write_legacy_stamp(dir: &Path, slug: &str, elements: Vec<Element>) -> Vec<u8> {
        let mut document = Document::default();
        document.meta.title = "Legacy".into();
        document.elements = elements;
        // A binding to outside the stamp lost its target id when the old save remapped ids.
        for e in &mut document.elements {
            if let Some(bindings) = &mut e.bindings
                && bindings.end_id.as_deref() == Some("elsewhere")
            {
                bindings.end_id = None;
            }
        }
        std::fs::create_dir_all(dir).expect("made");
        let bytes = serde_json::to_vec_pretty(&document).expect("serializes");
        std::fs::write(file_of(dir, slug), &bytes).expect("written");
        bytes
    }

    fn assert_independent(placed: &[Element], source: &[Element], fresh_group: bool) {
        assert_eq!(placed.len(), source.len());
        for (copy, original) in placed.iter().zip(source) {
            assert!(copy.component.is_none(), "no master link on {}", copy.id);
            assert!(copy.style_ref.is_none(), "no style link on {}", copy.id);
            if let Some(bindings) = &copy.bindings {
                assert!(
                    bindings.start_port.is_none(),
                    "no start port on {}",
                    copy.id
                );
                assert!(bindings.end_port.is_none(), "no end port on {}", copy.id);
            }
            assert_eq!(
                copy.style, original.style,
                "resolved look kept on {}",
                copy.id
            );
            assert_eq!(copy.label, original.label);
            assert_ne!(copy.id, original.id, "fresh id");
        }
        // Parent and connector structure follow the copies, with anchors untouched.
        assert_eq!(placed[1].parent.as_deref(), Some(placed[0].id.as_str()));
        let wire = placed[2].bindings.as_ref().expect("wire bindings");
        assert_eq!(wire.start_id.as_deref(), Some(placed[0].id.as_str()));
        assert_eq!(wire.end_id.as_deref(), Some(placed[1].id.as_str()));
        assert_eq!(wire.start_anchor, Some(Anchor::At([1.0, 0.5])));
        assert_eq!(wire.end_anchor, Some(Anchor::At([0.0, 0.5])));
        let outside = placed[3].bindings.as_ref().expect("outside bindings");
        assert_eq!(outside.start_id.as_deref(), Some(placed[0].id.as_str()));
        assert_eq!(
            outside.end_id, None,
            "a target outside the stamp is dropped"
        );
        assert_eq!(outside.start_anchor, Some(Anchor::At([0.5, 1.0])));
        assert_eq!(outside.end_anchor, Some(Anchor::At([0.25, 0.0])));
        assert_eq!(placed[0].group, placed[1].group, "the group stays together");
        if fresh_group {
            assert_ne!(
                placed[0].group.as_deref(),
                Some("pair"),
                "placed in a fresh group"
            );
        } else {
            assert_eq!(
                placed[0].group.as_deref(),
                Some("pair"),
                "a saved stamp keeps its group name"
            );
        }
    }

    #[test]
    fn saving_a_stamp_snapshots_linked_elements_and_copies_their_images() {
        let dir = folder("linked-save");
        let source_assets = Assets::at(folder("linked-src"));
        let added = source_assets.add_bytes(&png(4)).expect("image stored");
        let mut elements = linked_elements();
        let mut picture = boxed("inst-pic", 100.0, 260.0);
        picture.kind = "image".into();
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..Default::default()
        });
        picture.component = Some(ComponentLink {
            master_id: "master-1".into(),
            template_id: "tpl-a".into(),
            root: false,
            params: Default::default(),
            last_derived: None,
            overrides: None,
        });
        picture.style_ref = Some("style-1".into());
        elements.push(picture);
        let before = elements.clone();

        let slug = save(&dir, "Linked", elements, &source_assets.folders(), None).expect("saves");
        let stamp = load(&dir, &slug).expect("loads");
        assert!(
            stamp.document.components.is_empty()
                && stamp.document.tokens.is_empty()
                && stamp.document.named_styles.is_empty(),
            "no definitions are saved with a stamp"
        );
        assert_independent(&stamp.document.elements[..4], &before[..4], false);
        let saved_picture = stamp.document.elements.last().expect("picture");
        assert!(saved_picture.component.is_none() && saved_picture.style_ref.is_none());
        assert_eq!(
            saved_picture.image.as_ref().unwrap().asset,
            added.name,
            "the image asset is kept"
        );
        assert!(
            assets_folder(&dir, &slug).join(&added.name).is_file(),
            "the image bytes are copied"
        );
        // The elements the caller handed over were its own clones; saving changed none of them.
        assert_eq!(before[0].component.as_ref().unwrap().master_id, "master-1");
        assert_eq!(before[0].style_ref.as_deref(), Some("style-1"));
        assert_eq!(
            before[2].bindings.as_ref().unwrap().start_port.as_deref(),
            Some("out")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn editor_placement_of_new_and_legacy_stamps_is_independent_and_leaves_the_rest_alone() {
        let dir = folder("editor-linked");
        let source_elements = linked_elements();
        let mut s = crate::app::tests::state();
        s.stamp_dir = Some(dir.clone());
        let mut document = s.store.document.clone();
        document.elements = source_elements.clone();
        // The outside wire's other end exists in this drawing but is not selected, so saving
        // the selection drops that end (as a real stamp save would).
        document.elements.push(boxed("elsewhere", 300.0, 280.0));
        target_definitions(&mut document);
        document.validate().expect("the target drawing is valid");
        s.commit(document);
        s.selected = source_elements.iter().map(|e| e.id.clone()).collect();
        s.begin_save_stamp();
        s.stamp_name = TextEdit::new("Linked");
        s.confirm_stamp_name();
        assert!(s.error.is_none(), "{:?}", s.error);
        let slug = s.stamps[0].slug.clone();
        // Saving touched only the clones handed to `save`: the live elements are still linked.
        for e in &s.store.document.elements {
            if e.id == "elsewhere" {
                continue;
            }
            assert_eq!(
                e.component.is_some(),
                matches!(e.id.as_str(), "inst-a" | "inst-b"),
                "{}",
                e.id
            );
            assert_eq!(e.style_ref.as_deref(), Some("style-1"), "{}", e.id);
        }
        let saved_bytes = std::fs::read(file_of(&dir, &slug)).expect("stamp file");
        let saved = load(&dir, &slug).expect("loads");
        assert!(
            saved
                .document
                .elements
                .iter()
                .all(|e| e.component.is_none() && e.style_ref.is_none()),
            "a new stamp is saved independent"
        );

        s.cursor = Some([500.0, 400.0]);
        s.insert_stamp(&slug);
        s.insert_stamp(&slug);
        assert!(s.error.is_none(), "{:?}", s.error);
        let placed: Vec<Element> = s.store.document.elements.iter().skip(5).cloned().collect();
        assert_eq!(placed.len(), 8);
        let (first, second) = (&placed[..4], &placed[4..]);
        assert_independent(first, &source_elements, true);
        assert_independent(second, &source_elements, true);
        assert_ne!(
            first[0].group, second[0].group,
            "each placement its own group"
        );
        assert!(
            first
                .iter()
                .all(|e| !second.iter().any(|other| other.id == e.id)),
            "placements do not share ids"
        );
        assert_eq!(
            std::fs::read(file_of(&dir, &slug)).expect("stamp file"),
            saved_bytes,
            "placing a stamp does not rewrite it"
        );
        assert_eq!(s.store.document.components.len(), 1, "no master copied in");
        assert_eq!(s.store.document.named_styles.len(), 1, "no style copied in");

        // A legacy stamp carries the old links verbatim; placement strips its copies only.
        let legacy_bytes = write_legacy_stamp(&dir, "legacy", linked_elements());
        let legacy = load(&dir, "legacy").expect("a legacy stamp loads");
        assert!(
            legacy.document.elements[0].component.is_some(),
            "the legacy file really carries links"
        );
        s.insert_stamp("legacy");
        assert!(s.error.is_none(), "{:?}", s.error);
        let after: Vec<Element> = s.store.document.elements.iter().skip(13).cloned().collect();
        assert_independent(&after, &source_elements, true);
        assert_eq!(
            std::fs::read(file_of(&dir, "legacy")).expect("legacy file"),
            legacy_bytes,
            "the legacy original is not rewritten"
        );
        // And the elements that were already on the canvas never changed.
        assert!(s.store.document.elements[0].component.is_some());
        assert_eq!(
            s.store.document.elements[2]
                .bindings
                .as_ref()
                .unwrap()
                .start_port
                .as_deref(),
            Some("out")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_stamp_is_refused_in_the_editor_and_places_nothing() {
        let dir = folder("editor-broken");
        let mut s = crate::app::tests::state();
        s.stamp_dir = Some(dir.clone());
        let mut broken = boxed("bad", 0.0, 0.0);
        broken.style.stroke = "$accent".into();
        let bytes = write_legacy_stamp(&dir, "broken", vec![broken]);
        let before = s.store.document.elements.len();
        s.insert_stamp("broken");
        assert_eq!(s.store.document.elements.len(), before, "nothing placed");
        assert!(s.error.is_some(), "the refusal is reported");
        assert_eq!(
            std::fs::read(file_of(&dir, "broken")).expect("file"),
            bytes,
            "the broken original is untouched"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_files_are_skipped_and_empty_selections_are_refused() {
        let dir = folder("junk");
        std::fs::create_dir_all(&dir).expect("made");
        std::fs::write(file_of(&dir, "junk"), "{not a drawing").expect("written");
        assert!(list(&dir).is_empty());
        let source = Assets::at(folder("none"));
        assert!(save(&dir, "Nothing", Vec::new(), &source.folders(), None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A rectangle or other element of `w` by `h`, with no stroke, so only its fill is painted.
    fn painted(kind: &str, id: &str, w: f32, h: f32) -> Element {
        let mut e = Element::new(kind, 0.0, 0.0);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (0.0, 0.0, w, h);
        e.style.stroke = "transparent".into();
        e
    }

    #[test]
    fn a_selection_is_an_image_a_shape_or_a_drawing() {
        let picture = |asset: &str| {
            let mut e = painted("image", "pic", 40.0, 30.0);
            e.image = Some(ImageData {
                asset: asset.into(),
                ..Default::default()
            });
            e
        };
        assert_eq!(
            classify(&[picture("sha256-abc.png")]),
            (StampKind::Image, "Image · PNG".to_owned())
        );
        assert_eq!(
            classify(&[picture("sha256-abc.svg")]),
            (StampKind::Image, "Image · SVG".to_owned())
        );
        assert_eq!(
            classify(&[painted("rect", "a", 10.0, 10.0)]),
            (StampKind::Shape, "Shape · Rect".to_owned())
        );
        assert_eq!(
            classify(&[painted("ui_button", "b", 10.0, 10.0)]),
            (StampKind::Shape, "Shape · UI button".to_owned()),
            "a labelled shape is one shape, label and all"
        );
        assert_eq!(
            classify(&[painted("freehand", "f", 10.0, 10.0)]).0,
            StampKind::Drawing,
            "a stroke is a drawing"
        );
        assert_eq!(
            classify(&[painted("arrow", "r", 10.0, 0.0)]).0,
            StampKind::Drawing,
            "a connector is a drawing"
        );
        assert_eq!(
            classify(&[
                painted("rect", "a", 1.0, 1.0),
                painted("rect", "b", 1.0, 1.0)
            ]),
            (StampKind::Drawing, "Drawing · 2 elements".to_owned())
        );
    }

    #[test]
    fn a_stamp_saved_before_kinds_existed_loads_as_a_drawing_with_no_palette() {
        let dir = folder("old-kind");
        write_legacy_stamp(&dir, "old", vec![boxed("a", 0.0, 0.0)]);
        let stamp = load(&dir, "old").expect("an old stamp loads");
        assert_eq!(stamp.kind, StampKind::Drawing);
        assert_eq!(stamp.detail, "Drawing · 1 element");
        assert!(stamp.palette.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn palette_capture_merges_near_colours_and_orders_by_area() {
        let mut big = painted("rect", "big", 200.0, 200.0);
        big.style.fill = "#ff0000".into();
        // Within 6 per channel of the big red, so it is the same entry.
        let mut near = painted("rect", "near", 10.0, 10.0);
        near.style.fill = "#FE0101".into();
        let mut blue = painted("rect", "blue", 50.0, 50.0);
        blue.style.fill = "#0000ff".into();
        // Seven apart from the red in one channel: a colour of its own.
        let mut apart = painted("rect", "apart", 5.0, 5.0);
        apart.style.fill = "#ff0007".into();
        let mut words = painted("text", "words", 100.0, 20.0);
        words.label = Some("Hi".into());
        words.style.fill = "transparent".into();
        words.style.text_color = Some("#00ff00".into());
        let mut frame = painted("rect", "frame", 30.0, 30.0);
        frame.style.fill = "transparent".into();
        frame.style.stroke = "auto".into();

        let palette = capture_palette(&[big, near, blue, apart, words, frame], &[]);
        let found: Vec<(&str, &str)> = palette
            .iter()
            .map(|e| (e.name.as_str(), e.color.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("Colour 1", "#ff0000"),
                ("Colour 2", "#0000ff"),
                ("Colour 3", "#00ff00"),
                ("Colour 4", "#ff0007"),
            ],
            "merged, heaviest first; transparent and theme colours are skipped"
        );

        assert_eq!(hex_colour("#F0A"), Some("#ff00aa".to_owned()));
        assert_eq!(hex_colour("#abcdef80"), Some("#abcdef80".to_owned()));
        assert_eq!(hex_colour("transparent"), None);
        assert_eq!(hex_colour("auto"), None);
        assert_eq!(hex_colour("$accent"), None);

        // Fourteen separate colours keep the twelve that paint most.
        let many: Vec<Element> = (0..14)
            .map(|i| {
                let mut e = painted("rect", &format!("r{i}"), 10.0 + i as f32, 10.0);
                e.style.fill = format!("#{:02x}0000", i * 17);
                e
            })
            .collect();
        assert_eq!(capture_palette(&many, &[]).len(), MAX_PALETTE);
    }

    #[test]
    fn saving_records_the_kind_and_palette_and_tags_each_element() {
        let dir = folder("palette-save");
        let mut e = painted("rect", "box", 80.0, 40.0);
        e.style.fill = "#ff0000".into();
        e.style.stroke = "#000000".into();
        e.style.stroke_width = 4.0;
        e.label = Some("Go".into());
        e.style.text_color = Some("#ffffff".into());

        let slug = save(&dir, "Button", vec![e.clone()], &[], None).expect("saves");
        let stamp = load(&dir, &slug).expect("loads");
        assert_eq!(stamp.kind, StampKind::Shape);
        assert_eq!(stamp.detail, "Shape · Rect");
        // Fill paints most, then the outline, then the text.
        let colours: Vec<(&str, &str)> = stamp
            .palette
            .iter()
            .map(|p| (p.name.as_str(), p.color.as_str()))
            .collect();
        assert_eq!(
            colours,
            [
                ("Colour 1", "#ff0000"),
                ("Colour 2", "#000000"),
                ("Colour 3", "#ffffff")
            ]
        );
        assert_eq!(
            stamp.document.elements[0].palette,
            Some(PaletteTags {
                stamp: Some("Button".into()),
                fill: Some("Colour 1".into()),
                stroke: Some("Colour 2".into()),
                text: Some("Colour 3".into()),
            })
        );

        // A caller's names and default colours are what the file keeps.
        let choice = PaletteChoice {
            from: "#ff0000".into(),
            name: "Brand".into(),
            color: Some("#00aa00".into()),
        };
        let branded = save(&dir, "Brand", vec![e.clone()], &[], Some(&[choice])).expect("saves");
        let stamp = load(&dir, &branded).expect("loads");
        assert_eq!(stamp.palette[0].name, "Brand");
        assert_eq!(stamp.palette[0].color, "#00aa00");
        let saved = &stamp.document.elements[0];
        assert_eq!(
            saved.style.fill, "#00aa00",
            "the default colour is in the file"
        );
        assert_eq!(
            saved.palette.as_ref().and_then(|t| t.fill.as_deref()),
            Some("Brand")
        );

        // A colour the selection does not use is refused, and the error lists the ones it has.
        let unknown = PaletteChoice {
            from: "#123456".into(),
            name: "Nope".into(),
            color: None,
        };
        let error = save(&dir, "Nope", vec![e], &[], Some(&[unknown])).unwrap_err();
        assert!(
            error.contains("#123456") && error.contains("#ff0000"),
            "{error}"
        );
        assert!(!file_of(&dir, "nope").exists(), "nothing is saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn images_come_from_whichever_folder_holds_them() {
        let dir = folder("two-folders");
        let first = folder("first-images");
        let second = folder("second-images");
        let added = Assets::at(second.clone())
            .add_bytes(&png(4))
            .expect("image stored");
        let mut picture = painted("image", "p", 40.0, 40.0);
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..Default::default()
        });
        let slug = save(
            &dir,
            "Photo",
            vec![picture],
            &[first.clone(), second.clone()],
            None,
        )
        .expect("saves");
        assert!(assets_folder(&dir, &slug).join(&added.name).is_file());
        assert_eq!(load(&dir, &slug).unwrap().kind, StampKind::Image);
        for folder in [dir, first, second] {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    /// An SVG with a red rectangle and a blue circle.
    const RED_AND_BLUE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect x="0" y="0" width="100" height="50" fill="#ff0000"/><circle cx="50" cy="75" r="20" fill="#0000ff"/></svg>"##;

    /// A picture of the red and blue SVG, stored in `source`, with the given colour swaps.
    fn svg_picture(source: &Assets, id: &str, swaps: Vec<ColorSwap>) -> Element {
        let added = source
            .add_bytes(RED_AND_BLUE.as_bytes())
            .expect("svg stored");
        let mut e = painted("image", id, 100.0, 100.0);
        e.style.fill = "transparent".into();
        e.image = Some(ImageData {
            asset: added.name,
            natural: added.natural,
            colors: swaps,
            ..Default::default()
        });
        e
    }

    #[test]
    fn an_svg_pictures_palette_is_the_colours_it_is_drawn_in_and_they_are_named() {
        let dir = folder("svg-palette");
        let source = Assets::at(folder("svg-palette-src"));
        // The red is drawn green, so the palette holds green (not the file's red), and blue.
        let picture = svg_picture(
            &source,
            "pic",
            vec![ColorSwap {
                from: "#ff0000".into(),
                to: "#00ff00".into(),
                name: None,
            }],
        );
        let palette = capture_palette(std::slice::from_ref(&picture), &source.folders());
        let colours: Vec<&str> = palette.iter().map(|e| e.color.as_str()).collect();
        assert!(
            colours.contains(&"#00ff00") && colours.contains(&"#0000ff"),
            "{colours:?}"
        );
        assert!(
            !colours.contains(&"#ff0000"),
            "the file's colour is not drawn: {colours:?}"
        );

        let slug =
            save(&dir, "Two colours", vec![picture], &source.folders(), None).expect("saves");
        let stamp = load(&dir, &slug).expect("loads");
        assert_eq!(stamp.kind, StampKind::Image);
        let swaps = &stamp.document.elements[0]
            .image
            .as_ref()
            .expect("picture")
            .colors;
        let green = stamp
            .palette
            .iter()
            .find(|e| e.color == "#00ff00")
            .expect("green entry");
        let swap = swaps
            .iter()
            .find(|c| c.from == "#ff0000")
            .expect("the red is swapped");
        assert_eq!(swap.to, "#00ff00", "the default is what it is drawn in");
        assert_eq!(swap.name.as_deref(), Some(green.name.as_str()));
        assert!(
            swaps.iter().all(|c| c.name.is_some()),
            "every palette colour is named"
        );
        for folder in [dir, source.folders()[0].clone()] {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_drawing_with_a_shape_and_a_picture_has_one_palette_for_both() {
        let source = Assets::at(folder("merged-src"));
        // The rectangle is the blue the circle is: one entry, with the red picture's, not two blues.
        let mut shape = painted("rect", "box", 200.0, 200.0);
        shape.style.fill = "#0000ff".into();
        let picture = svg_picture(&source, "pic", Vec::new());
        let palette = capture_palette(&[shape, picture], &source.folders());
        let colours: Vec<&str> = palette.iter().map(|e| e.color.as_str()).collect();
        assert_eq!(colours.len(), 2, "{colours:?}");
        assert!(
            colours.contains(&"#0000ff") && colours.contains(&"#ff0000"),
            "{colours:?}"
        );
        let _ = std::fs::remove_dir_all(&source.folders()[0]);
    }

    #[test]
    fn recolour_changes_named_entries_on_shapes_and_pictures_and_refuses_what_it_cannot_do() {
        let source = Assets::at(folder("recolor-src"));
        let mut shape = painted("rect", "box", 50.0, 50.0);
        shape.style.fill = "#ff0000".into();
        shape.palette = Some(PaletteTags {
            stamp: Some("Button".into()),
            fill: Some("Brand".into()),
            stroke: None,
            text: None,
        });
        let mut picture = svg_picture(
            &source,
            "pic",
            vec![ColorSwap {
                from: "#ff0000".into(),
                to: "#ff0000".into(),
                name: Some("Accent".into()),
            }],
        );
        picture.palette = None;
        let mut elements = vec![shape, picture];
        let colors = HashMap::from([
            ("Brand".to_owned(), "#112233".to_owned()),
            ("Accent".to_owned(), "#445566".to_owned()),
        ]);
        recolor(&mut elements, &colors).expect("recolours");
        assert_eq!(elements[0].style.fill, "#112233");
        let swap = &elements[1].image.as_ref().expect("picture").colors[0];
        assert_eq!(
            (swap.from.as_str(), swap.to.as_str()),
            ("#ff0000", "#445566")
        );

        let unknown = HashMap::from([("Nope".to_owned(), "#000000".to_owned())]);
        let error = recolor(&mut elements, &unknown).unwrap_err();
        assert!(
            error.contains("Brand") && error.contains("Accent"),
            "{error}"
        );
        let not_hex = HashMap::from([("Brand".to_owned(), "red".to_owned())]);
        assert!(
            recolor(&mut elements, &not_hex)
                .unwrap_err()
                .contains("#rrggbb")
        );
        assert_eq!(
            elements[0].style.fill, "#112233",
            "a refused call changes nothing"
        );
        let mut plain = vec![painted("rect", "x", 1.0, 1.0)];
        let error = recolor(&mut plain, &colors).unwrap_err();
        assert!(error.contains("no stamp colours"), "{error}");
        let _ = std::fs::remove_dir_all(&source.folders()[0]);
    }

    #[test]
    fn updating_a_palette_renames_entries_and_changes_defaults_in_the_file_only() {
        let dir = folder("update-palette");
        let source = Assets::at(folder("update-src"));
        let mut shape = painted("rect", "box", 80.0, 40.0);
        shape.style.fill = "#ff0000".into();
        let picture = svg_picture(&source, "pic", Vec::new());
        let slug =
            save(&dir, "Badge", vec![shape, picture], &source.folders(), None).expect("saves");

        let before = load(&dir, &slug).expect("loads");
        let mut entries = before.palette.clone();
        let red = entries
            .iter_mut()
            .find(|e| e.color == "#ff0000")
            .expect("the red entry");
        red.name = "Brand".into();
        red.color = "#00aa00".into();
        update_palette(&dir, &slug, &entries).expect("updates");

        let after = load(&dir, &slug).expect("loads after the change");
        assert!(
            after
                .palette
                .iter()
                .any(|e| e.name == "Brand" && e.color == "#00aa00")
        );
        let shape = &after.document.elements[0];
        assert_eq!(
            shape.palette.as_ref().and_then(|t| t.fill.as_deref()),
            Some("Brand")
        );
        assert_eq!(
            shape.style.fill, "#00aa00",
            "the default colour is the new one"
        );
        let swap = after.document.elements[1]
            .image
            .as_ref()
            .expect("picture")
            .colors
            .iter()
            .find(|c| c.from == "#ff0000")
            .expect("the red swap")
            .clone();
        assert_eq!(
            (swap.name.as_deref(), swap.to.as_str()),
            (Some("Brand"), "#00aa00")
        );

        // A palette of the wrong length, or with a repeated name, is refused and the file is kept.
        let bytes = std::fs::read(file_of(&dir, &slug)).expect("file");
        assert!(update_palette(&dir, &slug, &entries[1..]).is_err());
        let mut repeated = entries.clone();
        repeated[1].name = repeated[0].name.clone();
        assert!(update_palette(&dir, &slug, &repeated).is_err());
        assert_eq!(std::fs::read(file_of(&dir, &slug)).expect("file"), bytes);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&source.folders()[0]);
    }

    /// A stamp named `name` made of one red box, in `dir`; returns its file name.
    fn red_box_stamp(dir: &Path, name: &str) -> String {
        let source = Assets::at(folder("app-src"));
        let mut e = painted("rect", "orig", 60.0, 40.0);
        e.style.fill = "#ff0000".into();
        save(dir, name, vec![e], &source.folders(), None).expect("saves")
    }

    #[test]
    fn a_placed_copy_recolours_one_entry_as_one_undo_step_and_resets_to_the_stamp() {
        let dir = folder("app-reset");
        let slug = red_box_stamp(&dir, "Brand");
        let mut s = crate::app::tests::state();
        s.stamp_dir = Some(dir.clone());
        s.refresh_stamps();
        // A copy of the stamp, recoloured green, and selected.
        let mut copy = painted("rect", "copy", 60.0, 40.0);
        copy.style.fill = "#00ff00".into();
        copy.palette = Some(PaletteTags {
            stamp: Some("Brand".into()),
            fill: Some("Colour 1".into()),
            stroke: None,
            text: None,
        });
        let mut document = s.store.document.clone();
        document.elements = vec![copy];
        s.commit(document);
        s.selected = vec!["copy".into()];
        assert_eq!(
            s.selected_stamp_colours(),
            vec![("Colour 1".to_owned(), "#00ff00".to_owned())]
        );
        assert_eq!(s.selected_stamp_name().as_deref(), Some("Brand"));

        s.set_stamp_colour("Colour 1", "#0000ff");
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.store.document.elements[0].style.fill, "#0000ff");
        s.undo(false);
        assert_eq!(
            s.store.document.elements[0].style.fill, "#00ff00",
            "one undo step"
        );
        s.undo(true);
        s.selected = vec!["copy".into()];

        s.reset_stamp_colours();
        assert_eq!(
            s.store.document.elements[0].style.fill, "#ff0000",
            "back to the stamp's default"
        );

        // A stamp that is gone is reported, and the copy keeps its colour.
        s.set_stamp_colour("Colour 1", "#00ff00");
        delete(&dir, &slug).expect("deletes");
        s.refresh_stamps();
        assert!(!s.stamp_exists("Brand"));
        s.reset_stamp_colours();
        assert!(
            s.error
                .as_deref()
                .is_some_and(|e| e.contains("no longer exists")),
            "{:?}",
            s.error
        );
        assert_eq!(s.store.document.elements[0].style.fill, "#00ff00");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn editing_a_stamps_palette_renames_it_and_saves_the_file() {
        let dir = folder("app-edit");
        let slug = red_box_stamp(&dir, "Brand");
        let mut s = crate::app::tests::state();
        s.stamp_dir = Some(dir.clone());
        s.refresh_stamps();
        s.begin_edit_stamp_palette(&slug);
        assert!(s.modal == Modal::StampPalette);
        assert_eq!(s.stamp_palette_edit.len(), 1);
        s.stamp_palette_edit[0] = (TextEdit::new("Accent"), TextEdit::new("#00aa00"));
        s.confirm_stamp_palette();
        assert!(s.error.is_none(), "{:?}", s.error);
        assert!(s.modal == Modal::None);
        let after = load(&dir, &slug).expect("loads");
        assert_eq!(after.palette[0].name, "Accent");
        assert_eq!(after.palette[0].color, "#00aa00");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The red and blue SVG, stored in the window's own folder, as a picture of 100 by 100.
    fn svg_in_window(s: &mut AppState, swaps: Vec<ColorSwap>) -> Element {
        let added = s
            .assets
            .add_bytes(RED_AND_BLUE.as_bytes())
            .expect("svg stored");
        let mut e = painted("image", "pic", 100.0, 100.0);
        e.style.fill = "transparent".into();
        e.image = Some(ImageData {
            asset: added.name,
            natural: added.natural,
            colors: swaps,
            ..Default::default()
        });
        e
    }

    #[test]
    fn an_svg_colour_keeps_its_stamp_name_and_a_failed_conversion_says_why() {
        let mut s = crate::app::tests::state();
        let picture = svg_in_window(
            &mut s,
            vec![ColorSwap {
                from: "#ff0000".into(),
                to: "#ff0000".into(),
                name: Some("Accent".into()),
            }],
        );
        let mut document = s.store.document.clone();
        document.elements = vec![picture];
        s.commit(document);
        s.selected = vec!["pic".into()];

        s.set_svg_colour("#ff0000", "#00ff00");
        let swap = s.store.document.elements[0]
            .image
            .as_ref()
            .expect("picture")
            .colors[0]
            .clone();
        assert_eq!(
            (swap.to.as_str(), swap.name.as_deref()),
            ("#00ff00", Some("Accent"))
        );

        s.reset_svg_colours();
        let swap = s.store.document.elements[0]
            .image
            .as_ref()
            .expect("picture")
            .colors[0]
            .clone();
        assert_eq!(
            (swap.from.as_str(), swap.to.as_str(), swap.name.as_deref()),
            ("#ff0000", "#ff0000", Some("Accent")),
            "reset keeps the named colour, drawn as the file has it"
        );

        // A picture with no shapes to make says so, and changes nothing.
        let bad = s
            .assets
            .add_bytes(
                b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"></svg>",
            )
            .expect("svg stored");
        let mut document = s.store.document.clone();
        document.elements[0].image.as_mut().expect("picture").asset = bad.name;
        document.elements[0]
            .image
            .as_mut()
            .expect("picture")
            .colors
            .clear();
        s.commit(document);
        let before = s.store.document.elements.clone();
        s.error = None;
        assert!(!s.convert_selected_svg());
        assert!(s.error.is_some(), "the failure is shown");
        assert_eq!(s.store.document.elements, before);
    }
}
