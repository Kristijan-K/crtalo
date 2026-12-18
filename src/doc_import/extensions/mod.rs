//! Secondary Smart Import readers (`docs/next/smart-import.md` §11, X41–X50).
//!
//! A reader turns one source into named units. Each unit holds native scene elements with
//! provisional IDs (the host allocates fresh IDs and remaps bindings), the image bytes those
//! elements reference, and warnings with stable codes. Readers never touch a drawing, a file
//! path, the network or a script engine. Package formats (.vsdx, .docx, .odp, .ods) read their
//! parts only through [`PartLookup`], which the host implements with its bounded archive reader.
//!
//! Dependencies: none added. The readers use crates the application already links (roxmltree,
//! serde_json, base64, miniz_oxide, sha2, image).

mod build;
mod docx;
mod drawio;
mod excalidraw;
mod html;
mod ipynb;
mod json;
mod markdown;
mod markup;
mod marp;
mod odf;
mod odp;
mod ods;
mod opc;
mod vsdx;

#[cfg(test)]
mod tests;

use crate::scene::Element;

/// Largest label kept on one element, in bytes.
pub const MAX_LABEL_BYTES: usize = 50_000;
/// Largest text source (drawio, HTML, JSON, notebook, Markdown, Excalidraw) accepted.
pub const MAX_TEXT_BYTES: usize = 8 << 20;
/// Largest single package part, XML or media, read through [`PartLookup`].
pub const MAX_PART_BYTES: usize = 32 << 20;
/// Total package bytes one read may pull through [`PartLookup`].
pub const MAX_PACKAGE_READ_BYTES: usize = 256 << 20;
/// Units one source may produce.
pub const MAX_UNITS: usize = 2_000;
/// Native elements one unit may produce.
pub const MAX_ELEMENTS_PER_UNIT: usize = 10_000;
/// Nesting depth for XML, JSON and group recursion.
pub const MAX_DEPTH: usize = 128;
/// Largest decoded embedded image.
pub const MAX_ASSET_BYTES: usize = 32 << 20;
/// Largest embedded image side, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 8_192;

/// Access to one archive's parts. The host implements it with its bounded, anchored archive
/// reader; the readers only ask for normalized names they derived from relationships.
pub trait PartLookup {
    /// The bytes of one part, or `None` when the archive has no such part.
    ///
    /// `name` has no leading slash and no `.` or `..` segments. `max_bytes` is the largest size
    /// the caller accepts: return an error rather than a truncated part.
    fn part(&self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, ReadError>;
}

/// Why a source could not be read at all. Per-element problems are warnings, not errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadError {
    pub code: &'static str,
    pub message: String,
}

impl ReadError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// Whether a unit is a scene (one camera area) or a canvas section (a labelled part of the canvas).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
    Scene,
    Section,
}

/// Image bytes an element refers to by `name`. Names are `sha256-<hex>.<png|jpg|webp>`.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Natural pixel size, validated from the image header.
    pub natural: [f32; 2],
}

/// A stable problem code with a count. `detail` is a bounded, human-readable example.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub code: &'static str,
    pub count: u32,
    pub detail: String,
}

/// One importable unit: a diagram tab, page, slide, sheet, heading section or Marp slide.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadUnit {
    /// Stable within the source (diagram id, part name, heading ordinal, ...). At most 256 bytes.
    pub key: String,
    /// 1-based position in source order.
    pub ordinal: u32,
    pub name: String,
    pub kind: UnitKind,
    /// World extent of a scene unit, when the source defines one.
    pub size: Option<[f32; 2]>,
    /// Native elements in drawing order, with provisional IDs.
    pub elements: Vec<Element>,
    /// Speaker notes for a scene. Never shown on the canvas.
    pub notes: Option<String>,
    /// Image bytes referenced by `elements`. The host stages them under their names.
    pub assets: Vec<Asset>,
    pub warnings: Vec<Warning>,
}

/// Secondary formats this module reads. Persist no ordinal values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Drawio,
    Vsdx,
    Docx,
    Odp,
    Ods,
    Excalidraw,
    Html,
    Json,
    Ipynb,
    /// Marp Markdown deck. Ordinary Markdown is not read here.
    Marp,
}

impl Format {
    /// The format a file name suggests. Content is still checked by the reader.
    pub fn from_extension(extension: &str) -> Option<Format> {
        let extension = extension.trim().trim_start_matches('.');
        Some(match extension.to_ascii_lowercase().as_str() {
            "drawio" | "dio" => Format::Drawio,
            "vsdx" => Format::Vsdx,
            "docx" => Format::Docx,
            "odp" => Format::Odp,
            "ods" => Format::Ods,
            "excalidraw" => Format::Excalidraw,
            "html" | "htm" => Format::Html,
            "json" => Format::Json,
            "ipynb" => Format::Ipynb,
            "md" | "markdown" => Format::Marp,
            _ => return None,
        })
    }

    /// Whether the format is an archive read through [`PartLookup`].
    pub fn is_package(self) -> bool {
        matches!(
            self,
            Format::Vsdx | Format::Docx | Format::Odp | Format::Ods
        )
    }
}

/// Reader choices. Hidden content is excluded unless the person opted in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub include_hidden: bool,
}

/// Decodes URL-encoded draw.io XML from clipboard text (e.g., `%3CmxGraphModel...` or
/// `%3Cmxfile...`, case-insensitive `%3c`), bounded to [`MAX_TEXT_BYTES`].
pub fn decode_drawio_clipboard(text: &str) -> Option<String> {
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.len() > MAX_TEXT_BYTES {
        return None;
    }
    let prefix = trimmed.get(..3)?;
    if !prefix.eq_ignore_ascii_case("%3c") {
        return None;
    }
    let rest = &trimmed[3..];
    if !(rest.starts_with("mxGraphModel") || rest.starts_with("mxfile")) {
        return None;
    }
    let decoded = opc::percent_decode(trimmed);
    if decoded.len() > MAX_TEXT_BYTES {
        return None;
    }
    if decoded.starts_with("<mxGraphModel") || decoded.starts_with("<mxfile") {
        Some(decoded)
    } else {
        None
    }
}

/// The format a text's own content declares, for pasted text that has no file name.
/// Returns `None` for ordinary text, Markdown without Marp front matter, and HTML.
pub fn sniff(text: &str) -> Option<Format> {
    let raw = text.trim_start_matches('\u{feff}');
    let trimmed = raw.trim_start();
    let xml = skip_xml_prolog(trimmed);
    if xml.starts_with("<mxfile") || xml.starts_with("<mxGraphModel") {
        return Some(Format::Drawio);
    }
    if decode_drawio_clipboard(raw).is_some() {
        return Some(Format::Drawio);
    }
    if trimmed.starts_with('{') {
        if let Ok(value) = json::parse(trimmed)
            && let Some(format) = json::schema(&value)
        {
            return Some(format);
        }
    }
    if marp::looks_like(raw) {
        return Some(Format::Marp);
    }
    None
}

/// Skips an XML declaration, processing instructions and comments before the root element.
fn skip_xml_prolog(mut text: &str) -> &str {
    for _ in 0..64 {
        text = text.trim_start();
        if text.starts_with("<?") {
            let Some(end) = text.find("?>") else {
                return text;
            };
            text = &text[end + 2..];
        } else if text.starts_with("<!--") {
            let Some(end) = text.find("-->") else {
                return text;
            };
            text = &text[end + 3..];
        } else {
            break;
        }
    }
    text
}

/// Reads a text source in one of the text formats.
pub fn read_text(
    format: Format,
    text: &str,
    options: &Options,
) -> Result<Vec<ReadUnit>, ReadError> {
    if format.is_package() {
        return Err(ReadError::new(
            "package_required",
            "this format is an archive; read it with read_package",
        ));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(ReadError::new(
            "too_large",
            format!("source is larger than {MAX_TEXT_BYTES} bytes"),
        ));
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let units = match format {
        Format::Drawio => drawio::read(text, options)?,
        Format::Excalidraw => excalidraw::read(text, options)?,
        Format::Html => html::read(text, options)?,
        Format::Json => json::read(text, options)?,
        Format::Ipynb => ipynb::read(text, options)?,
        Format::Marp => marp::read(text, options)?,
        Format::Vsdx | Format::Docx | Format::Odp | Format::Ods => unreachable!(),
    };
    check_units(units)
}

/// Reads a package format from its parts.
pub fn read_package(
    format: Format,
    parts: &dyn PartLookup,
    options: &Options,
) -> Result<Vec<ReadUnit>, ReadError> {
    let package = opc::Package::new(parts);
    let units = match format {
        Format::Vsdx => vsdx::read(&package, options)?,
        Format::Docx => docx::read(&package, options)?,
        Format::Odp => odp::read(&package, options)?,
        Format::Ods => ods::read(&package, options)?,
        _ => {
            return Err(ReadError::new(
                "text_source",
                "this format is text; read it with read_text",
            ));
        }
    };
    check_units(units)
}

fn check_units(units: Vec<ReadUnit>) -> Result<Vec<ReadUnit>, ReadError> {
    if units.len() > MAX_UNITS {
        return Err(ReadError::new(
            "too_many_units",
            format!("the source has more than {MAX_UNITS} units"),
        ));
    }
    Ok(units)
}
