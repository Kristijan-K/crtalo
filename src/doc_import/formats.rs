//! Shared pure format service for Smart Import (docs/next/smart-import.md §3–§8).
//!
//! The editor bridge and the MCP document backend both call these helpers, so a file converts the
//! same way in the window and through `crtalo.documents.*` / `canvas.documents`. Nothing here
//! touches `AppState`, a store, a transaction or a service handle: the caller supplies an
//! [`Assets`] folder for private image staging and, for PDF helper scratch files, a private work
//! directory. Assets are content-addressed by `Assets::add_bytes`; the caller decides how those
//! staged files are installed on Apply.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;

use crate::assets::Assets;
use crate::scene::{Author, Element, Hand, ImageData, SceneSettings, Style, Transition};

use super::extensions;
use super::intake::sniff::{self, Magic};
use super::pdf::{self, Tools as PdfTools};
use super::pptx;
use super::pptx::part::PartSource as _;
use super::types::{Format, IssueCode, Severity, UnitKind};
use super::xlsx;

/// A user-presentable failure from sniffing, probing or converting one source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatError {
    Cancelled,
    Unavailable(String),
    Unsupported(String),
    Malformed(String),
    Failed(String),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::Cancelled => write!(f, "cancelled"),
            FormatError::Unavailable(message)
            | FormatError::Unsupported(message)
            | FormatError::Malformed(message)
            | FormatError::Failed(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for FormatError {}

/// A source format the shared service can probe and convert: the three primary formats plus
/// the secondary extension readers (docs/next/smart-import.md §11). Persisted nowhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputFormat {
    Core(Format),
    Extension(extensions::Format),
}

impl InputFormat {
    pub fn from_extension(extension: &str) -> Option<InputFormat> {
        let extension = extension.trim().trim_start_matches('.');
        if let Some(format) = Format::from_extension(extension) {
            Some(InputFormat::Core(format))
        } else {
            extensions::Format::from_extension(extension).map(InputFormat::Extension)
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            InputFormat::Core(format) => format.extension(),
            InputFormat::Extension(format) => extension_name(format),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            InputFormat::Core(Format::Pptx) => "PowerPoint",
            InputFormat::Core(Format::Pdf) => "PDF",
            InputFormat::Core(Format::Xlsx) => "Excel",
            InputFormat::Extension(format) => extension_label(format),
        }
    }

    pub fn source_format(self) -> Option<Format> {
        match self {
            InputFormat::Core(format) => Some(format),
            InputFormat::Extension(_) => None,
        }
    }
}

fn extension_name(format: extensions::Format) -> &'static str {
    use extensions::Format as E;
    match format {
        E::Drawio => "drawio",
        E::Vsdx => "vsdx",
        E::Docx => "docx",
        E::Odp => "odp",
        E::Ods => "ods",
        E::Excalidraw => "excalidraw",
        E::Html => "html",
        E::Json => "json",
        E::Ipynb => "ipynb",
        E::Marp => "marp",
    }
}

fn extension_label(format: extensions::Format) -> &'static str {
    use extensions::Format as E;
    match format {
        E::Drawio => "draw.io",
        E::Vsdx => "Visio",
        E::Docx => "Word",
        E::Odp => "OpenDocument presentation",
        E::Ods => "OpenDocument spreadsheet",
        E::Excalidraw => "Excalidraw",
        E::Html => "HTML",
        E::Json => "JSON",
        E::Ipynb => "Jupyter notebook",
        E::Marp => "Marp slides",
    }
}

fn all_extension_formats() -> [extensions::Format; 10] {
    use extensions::Format as E;
    [
        E::Drawio,
        E::Vsdx,
        E::Docx,
        E::Odp,
        E::Ods,
        E::Excalidraw,
        E::Html,
        E::Json,
        E::Ipynb,
        E::Marp,
    ]
}

/// A stable finding shared by both hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportIssue {
    pub code: String,
    pub severity: Severity,
    pub unit_key: Option<String>,
    pub ordinal: Option<u32>,
    pub count: u32,
    pub detail: String,
}

/// One probed unit: a slide, page or worksheet.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeUnit {
    pub key: String,
    pub ordinal: u32,
    pub kind: UnitKind,
    pub label: String,
    pub hidden: bool,
    pub size_pt: Option<[f64; 2]>,
    pub objects: u32,
}

/// The result of probing one source. Every format reports units in permanent source order.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentProbe {
    pub format: InputFormat,
    pub units: Vec<ProbeUnit>,
    pub issues: Vec<ReportIssue>,
}

/// One image asset referenced by a converted unit. Its bytes are already in the caller's
/// [`Assets`] folder under `name` (`sha256-<hex>.<ext>`).
#[derive(Clone, Debug, PartialEq)]
pub struct ConvertedAssetRef {
    pub name: String,
    pub natural: [f32; 2],
}

/// How PDF pages are converted: editable native elements or flattened page images.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PdfMode {
    /// Extract native text, shapes, images, and tables (with fallback crops for complex regions).
    #[default]
    Editable,
    /// Render each page to a single PNG image element.
    PageImages,
}

/// The per-unit conversion choices that change content, not placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitConvertOptions {
    pub notes: bool,
    /// Opt in to hidden rows/columns or a hidden sheet for this unit.
    pub include_hidden: bool,
    /// 1-based scene order suggested to the format lowerer.
    pub scene_order: u32,
}

impl Default for UnitConvertOptions {
    fn default() -> Self {
        Self {
            notes: true,
            include_hidden: false,
            scene_order: 1,
        }
    }
}

/// One unit lowered to native Crtalo elements.
#[derive(Clone, Debug, PartialEq)]
pub struct ConvertedUnit {
    pub ordinal: u32,
    pub label: String,
    /// World extent at 96 units per inch (`pt × 4/3` for page formats).
    pub extent: [f32; 2],
    /// Native elements without a scene camera. Paint order.
    pub elements: Vec<Element>,
    /// The format's own scene camera when the unit has one. The host adds it only when explicit
    /// scenes are requested; the MCP backend lets `canvas.documents` make scenes instead.
    pub scene: Option<Element>,
    pub assets: Vec<ConvertedAssetRef>,
    pub issues: Vec<ReportIssue>,
}

/// The formats this build can probe and convert.
///
/// Extension seam: X41–X50 readers add their extension to `types::Format`, add a `probe_*` /
/// `convert_*` branch below and register it here; `detect_format` refuses unknown extensions with a
/// named diagnostic until then.
pub fn available_formats() -> Vec<InputFormat> {
    let mut out = vec![
        InputFormat::Core(Format::Pptx),
        InputFormat::Core(Format::Pdf),
        InputFormat::Core(Format::Xlsx),
    ];
    out.extend(
        all_extension_formats()
            .into_iter()
            .map(InputFormat::Extension),
    );
    out
}

/// Whether a format has a registered local reader in this build.
pub fn format_available(format: InputFormat) -> bool {
    match format {
        InputFormat::Core(Format::Pptx | Format::Pdf | Format::Xlsx) => true,
        InputFormat::Extension(format) => all_extension_formats().contains(&format),
    }
}

/// Capabilities advertised by the MCP service for a probed format.
pub fn capabilities(format: InputFormat) -> serde_json::Value {
    let mut formats: Vec<&str> = available_formats().iter().map(|f| f.extension()).collect();
    formats.sort_unstable();
    let conversion = match format {
        InputFormat::Core(Format::Pdf) => serde_json::json!(["editable", "image"]),
        _ => serde_json::json!(["editable"]),
    };
    serde_json::json!({
        "reader": "native",
        "format": format.extension(),
        "formats": formats,
        "conversion": conversion,
        "helpers": "optional local pdftoppm for PDF preserved regions and page images; no Office runtime or network",
    })
}

/// Reads the format from the extension hint and the actual bytes. A mismatch between the
/// extension and the container magic is a malformed input, never guessed.
pub fn detect_format(path: &Path, bytes: &[u8]) -> Result<InputFormat, FormatError> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let head = &bytes[..bytes.len().min(4096)];
    let tail = if bytes.len() > 1024 {
        &bytes[bytes.len() - 1024..]
    } else {
        bytes
    };
    if Format::from_extension(&extension).is_some() {
        return sniff::check_kind(&extension, sniff::magic(head), tail)
            .map(InputFormat::Core)
            .map_err(map_core_fault);
    }
    let Some(ext) = extensions::Format::from_extension(&extension) else {
        return Err(FormatError::Unsupported(format!(
            "'.{extension}' is not a format this build imports"
        )));
    };
    let magic = sniff::magic(head);
    if magic == Magic::Compound {
        return Err(FormatError::Failed(
            "this is an encrypted or legacy Office file; save an unencrypted copy".into(),
        ));
    }
    if ext.is_package() {
        if magic != Magic::Zip {
            return Err(FormatError::Malformed(
                "the file contents do not match its extension".into(),
            ));
        }
    } else {
        if magic == Magic::Pdf || magic == Magic::Zip {
            return Err(FormatError::Malformed(
                "the file contents do not match its extension".into(),
            ));
        }
        if bytes.iter().take(8192).any(|b| *b == 0) || std::str::from_utf8(bytes).is_err() {
            return Err(FormatError::Malformed(
                "the file is not UTF-8 text matching its extension".into(),
            ));
        }
    }
    Ok(InputFormat::Extension(ext))
}

fn map_core_fault(fault: super::types::Fault) -> FormatError {
    use super::types::Fault as F;
    match fault {
        F::Cancelled => FormatError::Cancelled,
        F::Unsupported(message) => FormatError::Unsupported(message),
        F::Malformed(message) => FormatError::Malformed(message),
        F::Budget(message) => FormatError::Failed(format!("limit reached: {message}")),
        F::Refused(message) => FormatError::Failed(message),
        F::Stale(message) => FormatError::Failed(format!("the source changed: {message}")),
        F::Capability(message) => FormatError::Unavailable(message),
        F::Io(message) => FormatError::Failed(format!("file error: {message}")),
        F::Internal(message) => FormatError::Failed(format!("import error: {message}")),
    }
}

fn map_pptx_fault(error: pptx::error::PptxError) -> FormatError {
    match error.code {
        "malformed_zip"
        | "malformed_part"
        | "malformed_slide_size"
        | "malformed_rels"
        | "malformed_relationship"
        | "unsafe_part_name"
        | "not_utf8"
        | "dtd" => FormatError::Malformed(format!("{}: {}", error.code, error.detail)),
        "budget_exceeded" | "part_count" => {
            FormatError::Failed(format!("limit reached: {}", error.detail))
        }
        "dependency_missing" | "part_missing" => FormatError::Failed(format!(
            "this PowerPoint file is missing {} ({})",
            error.detail, error.code
        )),
        _ => FormatError::Failed(format!("{}: {}", error.code, error.detail)),
    }
}

fn map_xlsx_error(error: xlsx::XlsxError) -> FormatError {
    match error.code {
        "malformed_zip" | "malformed_xml" | "malformed_part" | "not_xlsx_package"
        | "invalid_number" => FormatError::Malformed(format!("{}: {}", error.code, error.detail)),
        "unsupported_active_content" => FormatError::Unsupported(error.detail),
        "budget_exceeded" => FormatError::Failed(format!("limit reached: {}", error.detail)),
        _ => FormatError::Failed(format!("{}: {}", error.code, error.detail)),
    }
}

fn map_pdf_fault(error: pdf::Fault) -> FormatError {
    match error {
        pdf::Fault::Cancelled => FormatError::Cancelled,
        pdf::Fault::Malformed(reason) => FormatError::Malformed(format!("malformed PDF: {reason}")),
        pdf::Fault::Encrypted => FormatError::Unsupported(
            "encrypted PDF is not supported; save an unencrypted copy".into(),
        ),
        pdf::Fault::Budget(reason) => FormatError::Failed(format!("PDF limit reached: {reason}")),
        pdf::Fault::NoSuchPage(n) => FormatError::Failed(format!("the PDF has no page {n}")),
        pdf::Fault::Tool(reason) => {
            FormatError::Unavailable(format!("PDF helper unavailable: {reason}"))
        }
        pdf::Fault::Unsupported(what) => {
            FormatError::Unsupported(format!("unsupported PDF feature: {what}"))
        }
    }
}

fn map_pptx_issue_severity(severity: pptx::IssueSeverity) -> Severity {
    match severity {
        pptx::IssueSeverity::Info => Severity::Info,
        pptx::IssueSeverity::Warning => Severity::Warn,
        pptx::IssueSeverity::Error => Severity::Block,
    }
}

fn map_pdf_severity(severity: pdf::Severity) -> Severity {
    match severity {
        pdf::Severity::Info => Severity::Info,
        pdf::Severity::Warn => Severity::Warn,
        pdf::Severity::Block => Severity::Block,
    }
}

fn map_xlsx_severity(severity: xlsx::Severity) -> Severity {
    match severity {
        xlsx::Severity::Info => Severity::Info,
        xlsx::Severity::Warn => Severity::Warn,
        xlsx::Severity::Block => Severity::Block,
    }
}

fn check_cancel(cancel: &dyn Fn() -> bool) -> Result<(), FormatError> {
    if cancel() {
        Err(FormatError::Cancelled)
    } else {
        Ok(())
    }
}

/// Probes one source with the shared reader for its format. `cancel` is checked between units.
pub fn probe(
    bytes: &[u8],
    format: InputFormat,
    cancel: &dyn Fn() -> bool,
) -> Result<DocumentProbe, FormatError> {
    check_cancel(cancel)?;
    match format {
        InputFormat::Core(Format::Pptx) => probe_pptx(bytes, cancel),
        InputFormat::Core(Format::Xlsx) => probe_xlsx(bytes, cancel),
        InputFormat::Core(Format::Pdf) => probe_pdf(bytes, cancel),
        InputFormat::Extension(format) => probe_extension(bytes, format, cancel),
    }
}

fn probe_pptx(bytes: &[u8], cancel: &dyn Fn() -> bool) -> Result<DocumentProbe, FormatError> {
    let source = pptx::zip::ZipSource::new(bytes).map_err(map_pptx_fault)?;
    let mut cache = pptx::part::PartCache::new(&source);
    let deck = pptx::open(&mut cache).map_err(map_pptx_fault)?;
    let mut units = Vec::with_capacity(deck.slides.len());
    let mut issues = Vec::new();
    for diag in &deck.diags {
        issues.push(ReportIssue {
            code: diag.code.to_owned(),
            severity: Severity::Warn,
            unit_key: None,
            ordinal: None,
            count: 1,
            detail: diag.detail.clone(),
        });
    }
    for slide in &deck.slides {
        check_cancel(cancel)?;
        let ir = pptx::read_slide(&mut cache, &deck, slide).map_err(map_pptx_fault)?;
        let key = format!("slide:{}", ir.ordinal);
        for diag in &ir.diags {
            let severity = match diag.code {
                "hidden_slide_excluded_by_default" | "smartart_not_authored" => Severity::Info,
                _ => Severity::Warn,
            };
            issues.push(ReportIssue {
                code: diag.code.to_owned(),
                severity,
                unit_key: Some(key.clone()),
                ordinal: Some(ir.ordinal),
                count: 1,
                detail: diag.detail.clone(),
            });
        }
        if ir.hidden {
            issues.push(ReportIssue {
                code: IssueCode::HiddenExcluded.as_str().to_owned(),
                severity: Severity::Info,
                unit_key: Some(key.clone()),
                ordinal: Some(ir.ordinal),
                count: 1,
                detail: format!("hidden slide kept at ordinal {}", ir.ordinal),
            });
        }
        units.push(ProbeUnit {
            key,
            ordinal: ir.ordinal,
            kind: UnitKind::Slide,
            label: ir.label.clone(),
            hidden: ir.hidden,
            size_pt: Some(ir.size_pt),
            objects: ir.nodes.len().min(u32::MAX as usize) as u32,
        });
    }
    Ok(DocumentProbe {
        format: InputFormat::Core(Format::Pptx),
        units,
        issues,
    })
}

fn probe_xlsx(bytes: &[u8], cancel: &dyn Fn() -> bool) -> Result<DocumentProbe, FormatError> {
    check_cancel(cancel)?;
    let workbook = xlsx::probe(bytes).map_err(map_xlsx_error)?;
    // Object counts are a review hint only; conversion failures must not fail the probe.
    let worksheet_ordinals: Vec<u32> = workbook
        .sheets
        .iter()
        .filter(|sheet| sheet.kind == xlsx::SheetKind::Worksheet)
        .map(|sheet| sheet.ordinal)
        .collect();
    let counts: HashMap<u32, u32> = if worksheet_ordinals.is_empty() {
        HashMap::new()
    } else {
        let selection = xlsx::Selection {
            sheets: worksheet_ordinals,
            ranges: BTreeMap::new(),
            include_hidden: true,
        };
        xlsx::convert(bytes, &selection)
            .map(|output| {
                output
                    .sheets
                    .into_iter()
                    .map(|sheet| {
                        (
                            sheet.ordinal,
                            sheet.elements.len().min(u32::MAX as usize) as u32,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let key_by_sheet: HashMap<&str, String> = workbook
        .sheets
        .iter()
        .map(|sheet| (sheet.name.as_str(), sheet.key.clone()))
        .collect();
    let mut units = Vec::with_capacity(workbook.sheets.len());
    for sheet in &workbook.sheets {
        check_cancel(cancel)?;
        units.push(ProbeUnit {
            key: sheet.key.clone(),
            ordinal: sheet.ordinal,
            kind: UnitKind::Sheet,
            label: sheet.name.clone(),
            hidden: sheet.hidden,
            size_pt: None,
            objects: counts.get(&sheet.ordinal).copied().unwrap_or(0),
        });
    }
    let mut issues: Vec<ReportIssue> = workbook
        .issues
        .items()
        .iter()
        .map(|issue| ReportIssue {
            code: issue.code.to_owned(),
            severity: map_xlsx_severity(issue.severity),
            unit_key: issue
                .sheet
                .as_deref()
                .and_then(|sheet| key_by_sheet.get(sheet).cloned()),
            ordinal: None,
            count: issue.count.min(u32::MAX as u64) as u32,
            detail: issue.detail.clone(),
        })
        .collect();
    issues.sort_by(|a, b| a.code.cmp(&b.code).then(a.detail.cmp(&b.detail)));
    Ok(DocumentProbe {
        format: InputFormat::Core(Format::Xlsx),
        units,
        issues,
    })
}

const PDF_PRESERVED_WARN_THRESHOLD: usize = 12;

fn probe_pdf(bytes: &[u8], cancel: &dyn Fn() -> bool) -> Result<DocumentProbe, FormatError> {
    check_cancel(cancel)?;
    let tools = PdfTools::probe(None, None);
    let reader = pdf::PdfReader::open(bytes, pdf::Limits::default()).map_err(map_pdf_fault)?;
    let manifest = reader.manifest(&tools);
    let mut issues: Vec<ReportIssue> = manifest
        .issues
        .into_iter()
        .map(|issue| ReportIssue {
            code: issue.code.to_owned(),
            severity: map_pdf_severity(issue.severity),
            unit_key: issue.page.map(|page| format!("page:{page}")),
            ordinal: issue.page,
            count: issue.count,
            detail: issue.detail.to_owned(),
        })
        .collect();
    let mut units = Vec::with_capacity(manifest.pages.len());
    for page in &manifest.pages {
        check_cancel(cancel)?;
        let (objects, preserved_count) = reader
            .extract_page(
                page.ordinal,
                &pdf::ExtractOptions::default(),
                pdf::Deadline::none(),
            )
            .map(|ir| {
                let total = ir.blocks.len()
                    + ir.shapes.len()
                    + ir.images.len()
                    + ir.tables.len()
                    + ir.preserved.len();
                (total.min(u32::MAX as usize) as u32, ir.preserved.len())
            })
            .unwrap_or((0, 0));
        if preserved_count > PDF_PRESERVED_WARN_THRESHOLD {
            issues.push(ReportIssue {
                code: "pdf_many_preserved".into(),
                severity: Severity::Warn,
                unit_key: Some(format!("page:{}", page.ordinal)),
                ordinal: Some(page.ordinal),
                count: preserved_count.min(u32::MAX as usize) as u32,
                detail: format!(
                    "page {} has {} preserved fallback regions; consider Page images mode if the layout is complex",
                    page.ordinal, preserved_count
                ),
            });
        }
        units.push(ProbeUnit {
            key: format!("page:{}", page.ordinal),
            ordinal: page.ordinal,
            kind: UnitKind::Page,
            label: page.label.clone(),
            hidden: false,
            size_pt: Some(page.size_pt),
            objects,
        });
    }
    Ok(DocumentProbe {
        format: InputFormat::Core(Format::Pdf),
        units,
        issues,
    })
}

/// Converts one unit into native elements, staging any image assets into `assets`. `work_dir`
/// is a caller-owned private directory (used for PDF raster helper scratch files).
pub fn convert_unit(
    bytes: &[u8],
    format: InputFormat,
    ordinal: u32,
    options: &UnitConvertOptions,
    assets: &Assets,
    work_dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    convert_unit_with_pdf_mode(
        bytes,
        format,
        ordinal,
        options,
        PdfMode::Editable,
        assets,
        work_dir,
        cancel,
    )
}

/// Converts one unit with an explicit [`PdfMode`] for PDF sources.
#[allow(clippy::too_many_arguments)]
pub fn convert_unit_with_pdf_mode(
    bytes: &[u8],
    format: InputFormat,
    ordinal: u32,
    options: &UnitConvertOptions,
    pdf_mode: PdfMode,
    assets: &Assets,
    work_dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    check_cancel(cancel)?;
    let unit = match format {
        InputFormat::Core(Format::Pptx) => convert_pptx(bytes, ordinal, options, assets, cancel)?,
        InputFormat::Core(Format::Xlsx) => convert_xlsx(bytes, ordinal, options, assets, cancel)?,
        InputFormat::Core(Format::Pdf) => {
            convert_pdf(bytes, ordinal, options.scene_order, pdf_mode, assets, work_dir, cancel)?
        }
        InputFormat::Extension(format) => {
            convert_extension(bytes, format, ordinal, options, assets, cancel)?
        }
    };
    check_cancel(cancel)?;
    Ok(unit)
}

fn convert_pptx(
    bytes: &[u8],
    ordinal: u32,
    options: &UnitConvertOptions,
    assets: &Assets,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    let file = pptx::PptxFile::open(bytes).map_err(map_pptx_fault)?;
    let convert = pptx::ConvertOptions {
        origin: [0.0, 0.0],
        scene_order: options.scene_order.max(1),
        include_notes: options.notes,
    };
    check_cancel(cancel)?;
    let converted = file
        .convert_slide(ordinal, &convert, assets)
        .map_err(map_pptx_fault)?;
    let unit_key = format!("slide:{}", converted.ordinal);
    let issues = converted
        .issues
        .into_iter()
        .map(|issue| ReportIssue {
            code: issue.code.to_owned(),
            severity: map_pptx_issue_severity(issue.severity),
            unit_key: Some(unit_key.clone()),
            ordinal: issue.ordinal,
            count: 1,
            detail: issue.detail,
        })
        .collect();
    let asset_refs = converted
        .assets
        .into_iter()
        .map(|asset| ConvertedAssetRef {
            name: asset.name,
            natural: asset.natural,
        })
        .collect();
    Ok(ConvertedUnit {
        ordinal: converted.ordinal,
        label: converted.label,
        extent: converted.world_size,
        elements: converted.elements,
        scene: Some(converted.scene),
        assets: asset_refs,
        issues,
    })
}

fn convert_xlsx(
    bytes: &[u8],
    ordinal: u32,
    options: &UnitConvertOptions,
    assets: &Assets,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    check_cancel(cancel)?;
    let selection = xlsx::Selection {
        sheets: vec![ordinal],
        ranges: BTreeMap::new(),
        include_hidden: options.include_hidden,
    };
    let output = xlsx::convert(bytes, &selection).map_err(map_xlsx_error)?;
    check_cancel(cancel)?;
    let Some(section) = output.sheets.into_iter().find(|s| s.ordinal == ordinal) else {
        let reason = output
            .skipped
            .iter()
            .find(|s| s.ordinal == ordinal)
            .map(|s| s.reason.to_owned())
            .unwrap_or_else(|| "the selected sheet could not be converted".into());
        return Err(FormatError::Failed(format!(
            "worksheet {ordinal} was not imported: {reason}"
        )));
    };
    let unit_key = format!("sheet:{ordinal}");
    let mut issue_list: Vec<ReportIssue> = section
        .issues
        .items()
        .iter()
        .map(|issue| ReportIssue {
            code: issue.code.to_owned(),
            severity: map_xlsx_severity(issue.severity),
            unit_key: Some(unit_key.clone()),
            ordinal: Some(ordinal),
            count: issue.count.min(u32::MAX as u64) as u32,
            detail: issue.detail.clone(),
        })
        .collect();
    // All workbook assets are staged so an element's reference always resolves; the referenced
    // ones are carried on the converted unit.
    let mut staged_by_name: HashMap<String, ConvertedAssetRef> = HashMap::new();
    for native in &output.assets {
        let added = assets
            .add_bytes(&native.bytes)
            .map_err(|error| FormatError::Failed(format!("cannot stage an image: {error}")))?;
        if added.name != native.name {
            return Err(FormatError::Failed(
                "a workbook image does not match its content name".into(),
            ));
        }
        staged_by_name.insert(
            native.name.clone(),
            ConvertedAssetRef {
                name: native.name.clone(),
                natural: added.natural,
            },
        );
    }
    let mut asset_refs = Vec::new();
    for native in &section.assets {
        if let Some(asset) = staged_by_name.get(&native.name) {
            if !asset_refs
                .iter()
                .any(|a: &ConvertedAssetRef| a.name == asset.name)
            {
                asset_refs.push(asset.clone());
            }
        } else {
            let added = assets
                .add_bytes(&native.bytes)
                .map_err(|error| FormatError::Failed(format!("cannot stage an image: {error}")))?;
            if added.name != native.name {
                return Err(FormatError::Failed(
                    "a workbook image does not match its content name".into(),
                ));
            }
            asset_refs.push(ConvertedAssetRef {
                name: native.name.clone(),
                natural: added.natural,
            });
        }
    }
    let [w, h] = section.size;
    let scene = unit_scene(
        format!("xl{ordinal}-scene"),
        [w, h],
        section.heading.clone(),
        options.scene_order,
        None,
    );
    issue_list.sort_by(|a, b| a.code.cmp(&b.code).then(a.detail.cmp(&b.detail)));
    Ok(ConvertedUnit {
        ordinal,
        label: section.heading,
        extent: [w.max(1.0), h.max(1.0)],
        elements: section.elements,
        scene: Some(scene),
        assets: asset_refs,
        issues: issue_list,
    })
}

/// Builds a top-left-anchored scene camera at `(0, 0)` for one converted unit.
fn unit_scene(
    id: String,
    extent: [f32; 2],
    label: String,
    order: u32,
    notes: Option<String>,
) -> Element {
    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = id;
    scene.x = 0.0;
    scene.y = 0.0;
    scene.w = extent[0].max(1.0);
    scene.h = extent[1].max(1.0);
    scene.label = Some(label);
    scene.author = Some(Author::Import);
    scene.scene = Some(SceneSettings {
        order: order.max(1),
        transition: Transition::Cut,
        notes,
        ..SceneSettings::default()
    });
    scene
}

fn convert_pdf(
    bytes: &[u8],
    ordinal: u32,
    scene_order: u32,
    pdf_mode: PdfMode,
    assets: &Assets,
    work_dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    check_cancel(cancel)?;
    std::fs::create_dir_all(work_dir)
        .map_err(|e| FormatError::Failed(format!("cannot create the PDF work folder: {e}")))?;
    let tools = PdfTools::probe(None, None);
    if pdf_mode == PdfMode::PageImages {
        return convert_pdf_page_image(
            bytes,
            ordinal,
            scene_order,
            &tools,
            assets,
            work_dir,
            cancel,
        );
    }
    let page =
        pdf::convert_page_default(bytes, ordinal, &tools, work_dir).map_err(map_pdf_fault)?;
    check_cancel(cancel)?;
    if let Some(why) = page.refused {
        return Err(FormatError::Failed(format!(
            "page {ordinal} was refused and not imported ({why}); its content is not exposed"
        )));
    }
    let mut asset_refs = Vec::new();
    for asset in &page.assets {
        let added = assets
            .add_bytes(&asset.bytes)
            .map_err(|error| FormatError::Failed(format!("cannot stage a PDF image: {error}")))?;
        if added.name != asset.name {
            return Err(FormatError::Failed(
                "a PDF image does not match its content name".into(),
            ));
        }
        if !asset_refs
            .iter()
            .any(|a: &ConvertedAssetRef| a.name == added.name)
        {
            asset_refs.push(ConvertedAssetRef {
                name: added.name,
                natural: added.natural,
            });
        }
    }
    let unit_key = format!("page:{ordinal}");
    let mut issues: Vec<ReportIssue> = page
        .issues
        .iter()
        .map(|issue| ReportIssue {
            code: issue.code.to_owned(),
            severity: map_pdf_severity(issue.severity),
            unit_key: Some(unit_key.clone()),
            ordinal: issue.page,
            count: issue.count,
            detail: issue.detail.to_owned(),
        })
        .collect();
    for warning in &page.warnings {
        issues.push(ReportIssue {
            code: "pdf_warning".into(),
            severity: Severity::Info,
            unit_key: Some(unit_key.clone()),
            ordinal: Some(page.ordinal),
            count: 1,
            detail: warning.clone(),
        });
    }
    let [w, h] = page.extent_world;
    let scene = unit_scene(
        format!("pdf{ordinal}-scene"),
        [w, h],
        page.label.clone(),
        scene_order.max(1),
        None,
    );
    Ok(ConvertedUnit {
        ordinal: page.ordinal,
        label: page.label,
        extent: [w.max(1.0), h.max(1.0)],
        elements: page.elements,
        scene: Some(scene),
        assets: asset_refs,
        issues,
    })
}

fn convert_pdf_page_image(
    bytes: &[u8],
    ordinal: u32,
    scene_order: u32,
    tools: &PdfTools,
    assets: &Assets,
    work_dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    check_cancel(cancel)?;
    let reader = pdf::PdfReader::open(bytes, pdf::Limits::default()).map_err(map_pdf_fault)?;
    let extract = pdf::ExtractOptions {
        include_images: false,
        include_tables: false,
    };
    let ir = reader
        .extract_page(ordinal, &extract, pdf::Deadline::none())
        .map_err(map_pdf_fault)?;
    check_cancel(cancel)?;
    if let Some(why) = ir.refused {
        return Err(FormatError::Failed(format!(
            "page {ordinal} was refused and not imported ({why}); its content is not exposed"
        )));
    }
    let png =
        pdf::render_page_png(tools, bytes, ordinal, 1600, work_dir).map_err(map_pdf_fault)?;
    check_cancel(cancel)?;
    let added = assets
        .add_bytes(&png)
        .map_err(|error| FormatError::Failed(format!("cannot stage a PDF page image: {error}")))?;
    let scale = 4.0_f32 / 3.0_f32;
    let w = (ir.extent_pt[0] as f32 * scale).max(1.0);
    let h = (ir.extent_pt[1] as f32 * scale).max(1.0);
    let mut element = Element::new("image", 0.0, 0.0);
    element.id = format!("pdf{ordinal}-page");
    element.w = w;
    element.h = h;
    element.image = Some(ImageData {
        asset: added.name.clone(),
        natural: added.natural,
        alt: Some(format!("Page {ordinal}")),
        ..ImageData::default()
    });
    element.style = Style {
        stroke: "transparent".into(),
        fill: "transparent".into(),
        stroke_width: 0.0,
        corner_radius: 0.0,
        roughness: 0.0,
        opacity: 1.0,
        ..Style::default()
    };
    element.author = Some(Author::Import);
    element.hand = Some(Hand::Clean);
    let scene = unit_scene(
        format!("pdf{ordinal}-scene"),
        [w, h],
        ir.label.clone(),
        scene_order.max(1),
        None,
    );
    Ok(ConvertedUnit {
        ordinal: ir.ordinal,
        label: ir.label,
        extent: [w, h],
        elements: vec![element],
        scene: Some(scene),
        assets: vec![ConvertedAssetRef {
            name: added.name,
            natural: added.natural,
        }],
        issues: Vec::new(),
    })
}

fn extension_units(
    bytes: &[u8],
    format: extensions::Format,
    include_hidden: bool,
) -> Result<Vec<extensions::ReadUnit>, FormatError> {
    let options = extensions::Options { include_hidden };
    let units = if format.is_package() {
        let zip = pptx::zip::ZipSource::new(bytes)
            .map_err(|error| FormatError::Malformed(format!("{}: {}", error.code, error.detail)))?;
        let lookup = ZipLookup { zip };
        extensions::read_package(format, &lookup, &options)
    } else {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| FormatError::Malformed("the source is not UTF-8 text".into()))?;
        extensions::read_text(format, text, &options)
    };
    units.map_err(|error| {
        let message = error.message;
        match error.code {
            "too_large" | "too_many_units" | "too_many_elements" | "part_too_large"
            | "budget_exceeded" | "too_many_parts" => {
                FormatError::Failed(format!("limit reached: {message}"))
            }
            "external_entities" | "dtd" => FormatError::Malformed(message),
            "unsupported" | "unsupported_encryption" => FormatError::Unsupported(message),
            _ => FormatError::Failed(message),
        }
    })
}

struct ZipLookup<'a> {
    zip: pptx::zip::ZipSource<'a>,
}

impl extensions::PartLookup for ZipLookup<'_> {
    fn part(&self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, extensions::ReadError> {
        let bytes = self
            .zip
            .read_part(name)
            .map_err(|error| extensions::ReadError {
                code: error.code,
                message: error.detail,
            })?;
        match bytes {
            Some(bytes) if bytes.len() > max_bytes => Err(extensions::ReadError {
                code: "part_too_large",
                message: format!("{name} is larger than {max_bytes} bytes"),
            }),
            other => Ok(other),
        }
    }
}

fn probe_extension(
    bytes: &[u8],
    format: extensions::Format,
    cancel: &dyn Fn() -> bool,
) -> Result<DocumentProbe, FormatError> {
    check_cancel(cancel)?;
    let visible = extension_units(bytes, format, false)?;
    let visible_keys: std::collections::BTreeSet<String> =
        visible.iter().map(|u| u.key.clone()).collect();
    let check_hidden_units = matches!(
        format,
        extensions::Format::Odp | extensions::Format::Ods
    ) || visible.is_empty();
    let (units, visible_warnings) = if check_hidden_units {
        let all = extension_units(bytes, format, true)?;
        let warnings: Vec<ReportIssue> = visible
            .iter()
            .flat_map(|unit| {
                unit.warnings.iter().map(move |warning| ReportIssue {
                    code: warning.code.to_owned(),
                    severity: Severity::Warn,
                    unit_key: Some(unit.key.clone()),
                    ordinal: Some(unit.ordinal),
                    count: warning.count,
                    detail: warning.detail.clone(),
                })
            })
            .collect();
        (all, Some(warnings))
    } else {
        (visible, None)
    };
    let mut out_units = Vec::with_capacity(units.len());
    let mut issues = visible_warnings.unwrap_or_default();
    let collect_unit_warnings = !check_hidden_units;
    for unit in units {
        check_cancel(cancel)?;
        let hidden = check_hidden_units && !visible_keys.contains(&unit.key);
        let kind = match unit.kind {
            extensions::UnitKind::Scene => UnitKind::Slide,
            extensions::UnitKind::Section => UnitKind::Sheet,
        };
        let size_pt = unit
            .size
            .map(|[w, h]| [f64::from(w) * 0.75, f64::from(h) * 0.75]);
        if collect_unit_warnings {
            for warning in &unit.warnings {
                issues.push(ReportIssue {
                    code: warning.code.to_owned(),
                    severity: Severity::Warn,
                    unit_key: Some(unit.key.clone()),
                    ordinal: Some(unit.ordinal),
                    count: warning.count,
                    detail: warning.detail.clone(),
                });
            }
        }
        if hidden {
            let kind_noun = match kind {
                UnitKind::Slide => "slide",
                UnitKind::Page => "page",
                UnitKind::Sheet => "sheet",
            };
            issues.push(ReportIssue {
                code: IssueCode::HiddenExcluded.as_str().to_owned(),
                severity: Severity::Info,
                unit_key: Some(unit.key.clone()),
                ordinal: Some(unit.ordinal),
                count: 1,
                detail: format!("hidden {kind_noun} kept at ordinal {}", unit.ordinal),
            });
        }
        out_units.push(ProbeUnit {
            key: unit.key,
            ordinal: unit.ordinal,
            kind,
            label: unit.name,
            hidden,
            size_pt,
            objects: unit.elements.len().min(u32::MAX as usize) as u32,
        });
    }
    if matches!(format, extensions::Format::Docx)
        && let Ok(all) = extension_units(bytes, format, true)
    {
        let visible_objects: usize = out_units.iter().map(|u| u.objects as usize).sum();
        let all_objects: usize = all.iter().map(|u| u.elements.len()).sum();
        if all_objects > visible_objects {
            let count = (all_objects - visible_objects).min(u32::MAX as usize) as u32;
            issues.push(ReportIssue {
                code: "hidden_content_excluded".into(),
                severity: Severity::Info,
                unit_key: None,
                ordinal: None,
                count,
                detail: format!("{count} hidden object(s) excluded unless include_hidden is set"),
            });
        }
    }
    Ok(DocumentProbe {
        format: InputFormat::Extension(format),
        units: out_units,
        issues,
    })
}

fn convert_extension(
    bytes: &[u8],
    format: extensions::Format,
    ordinal: u32,
    options: &UnitConvertOptions,
    assets: &Assets,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    check_cancel(cancel)?;
    let units = extension_units(bytes, format, options.include_hidden)?;
    let Some(unit) = units.into_iter().find(|u| u.ordinal == ordinal) else {
        return Err(FormatError::Failed(format!(
            "the source has no unit {ordinal}"
        )));
    };
    check_cancel(cancel)?;
    let unit_key = unit.key.clone();
    let mut asset_refs = Vec::new();
    for asset in &unit.assets {
        let added = assets
            .add_bytes(&asset.bytes)
            .map_err(|error| FormatError::Failed(format!("cannot stage an image: {error}")))?;
        if added.name != asset.name || !added.natural.iter().all(|n| n.is_finite() && *n > 0.0) {
            return Err(FormatError::Failed(
                "a document image does not match its content name".into(),
            ));
        }
        if !asset_refs
            .iter()
            .any(|a: &ConvertedAssetRef| a.name == added.name)
        {
            asset_refs.push(ConvertedAssetRef {
                name: added.name,
                natural: added.natural,
            });
        }
    }
    let issues = unit
        .warnings
        .iter()
        .map(|warning| ReportIssue {
            code: warning.code.to_owned(),
            severity: Severity::Warn,
            unit_key: Some(unit_key.clone()),
            ordinal: Some(unit.ordinal),
            count: warning.count,
            detail: warning.detail.clone(),
        })
        .collect();
    let extent = unit.size.unwrap_or_else(|| {
        let mut bounds: Option<[f32; 4]> = None;
        for element in &unit.elements {
            if ![element.x, element.y, element.w, element.h]
                .iter()
                .all(|n| n.is_finite())
            {
                continue;
            }
            let rect = [
                element.x,
                element.y,
                element.x + element.w,
                element.y + element.h,
            ];
            bounds = Some(match bounds {
                None => rect,
                Some(b) => [
                    b[0].min(rect[0]),
                    b[1].min(rect[1]),
                    b[2].max(rect[2]),
                    b[3].max(rect[3]),
                ],
            });
        }
        match bounds {
            Some([l, t, r, b]) => [(r - l).max(1.0), (b - t).max(1.0)],
            None => [640.0, 400.0],
        }
    });
    let scene = unit_scene(
        format!("ext-{ordinal}-scene"),
        extent,
        unit.name.clone(),
        options.scene_order.max(1),
        if options.notes {
            unit.notes.clone()
        } else {
            None
        },
    );
    Ok(ConvertedUnit {
        ordinal: unit.ordinal,
        label: unit.name,
        extent,
        elements: unit.elements,
        scene: Some(scene),
        assets: asset_refs,
        issues,
    })
}

/// Stable wire name of a severity, as used by the MCP issue JSON.
pub fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "info",
        Severity::Warn => "warning",
        Severity::Block => "block",
    }
}

/// JSON issue record shared by the MCP probe and prepare reports.
pub fn issue_json(issue: &ReportIssue) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("code".into(), serde_json::json!(issue.code));
    map.insert(
        "severity".into(),
        serde_json::json!(severity_name(issue.severity)),
    );
    if let Some(unit) = &issue.unit_key {
        map.insert("unit".into(), serde_json::json!(unit));
    }
    map.insert("count".into(), serde_json::json!(issue.count));
    map.insert("detail".into(), serde_json::json!(issue.detail));
    serde_json::Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &byte in data {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let offset = out.len() as u32;
            let crc = crc32(data);
            let len = data.len() as u32;
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);

            central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        let count = entries.len() as u16;
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extension_text_and_package_sources_convert_through_the_shared_service() {
        let drawio = br##"<mxfile><diagram id="t1" name="One"><mxGraphModel><root>
            <mxCell id="0"/><mxCell id="1" parent="0"/>
            <mxCell id="a" value="Hello" vertex="1" parent="1"><mxGeometry x="10" y="20" width="120" height="40" as="geometry"/></mxCell>
        </root></mxGraphModel></diagram></mxfile>"##;
        let format = detect_format(Path::new("diagram.drawio"), drawio).unwrap();
        assert_eq!(format, InputFormat::Extension(extensions::Format::Drawio));
        let probed = probe(drawio, format, &|| false).unwrap();
        assert_eq!(probed.units.len(), 1);
        assert_eq!(probed.units[0].label, "One");
        assert_eq!(probed.units[0].kind, UnitKind::Slide);
        let folder = std::env::temp_dir().join(format!(
            "crtalo-ext-formats-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let assets = Assets::at(folder.clone());
        let converted = convert_unit(
            drawio,
            format,
            1,
            &UnitConvertOptions::default(),
            &assets,
            &folder,
            &|| false,
        )
        .unwrap();
        assert!(
            converted
                .elements
                .iter()
                .any(|e| e.label.as_deref() == Some("Hello"))
        );
        assert!(converted.scene.is_some());
        let _ = std::fs::remove_dir_all(&folder);

        let docx = stored_zip(&[
            (
                "_rels/.rels",
                br##"<Relationships><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"##,
            ),
            (
                "word/document.xml",
                br##"<document><body><p><r><t>Package text</t></r></p></body></document>"##,
            ),
        ]);
        let format = detect_format(Path::new("notes.docx"), &docx).unwrap();
        assert_eq!(format, InputFormat::Extension(extensions::Format::Docx));
        let probed = probe(&docx, format, &|| false).unwrap();
        assert_eq!(probed.units.len(), 1);
        let folder =
            std::env::temp_dir().join(format!("crtalo-ext-docx-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&folder).unwrap();
        let assets = Assets::at(folder.clone());
        let converted = convert_unit(
            &docx,
            format,
            1,
            &UnitConvertOptions::default(),
            &assets,
            &folder,
            &|| false,
        )
        .unwrap();
        let scene = converted.scene.as_ref().expect("extension unit scene");
        assert_eq!((scene.x, scene.y), (0.0, 0.0));
        assert!(converted.elements.iter().any(|e| {
            e.label
                .as_deref()
                .is_some_and(|l| l.contains("Package text"))
                || e.markdown
                    .as_ref()
                    .is_some_and(|m| m.text.contains("Package text"))
        }));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn unit_scene_anchors_at_top_left_origin() {
        let scene = unit_scene(
            "pdf1-scene".into(),
            [1280.0, 720.0],
            "Page 1".into(),
            1,
            None,
        );
        assert_eq!((scene.x, scene.y, scene.w, scene.h), (0.0, 0.0, 1280.0, 720.0));
    }

    fn minimal_pdf(stream: &str) -> Vec<u8> {
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 2000 1000] /Contents 4 0 R >>\nendobj\n".to_string(),
            format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
                stream.len(),
                stream
            ),
        ];
        let mut out = Vec::from(&b"%PDF-1.4\n"[..]);
        let mut offsets = vec![0usize];
        for obj in &objects {
            offsets.push(out.len());
            out.extend_from_slice(obj.as_bytes());
        }
        let xref_pos = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", offsets.len()).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets.iter().skip(1) {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
                offsets.len()
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn probe_pdf_counts_preserved_fallback_regions_and_warns_when_high() {
        // A shape clipped by the page boundary becomes a clipped_shape preserved region.
        let one_clipped = minimal_pdf("-10 10 20 20 re f\n");
        let probed = probe(&one_clipped, InputFormat::Core(Format::Pdf), &|| false).unwrap();
        assert_eq!(probed.units.len(), 1);
        assert!(
            probed.units[0].objects >= 1,
            "preserved region should be counted in preflight objects: {:?}",
            probed.units[0]
        );

        let many_clipped: String = (0..15)
            .map(|i| {
                let y = i * 60 + 10;
                format!("-10 {y} 20 20 re f\n")
            })
            .collect();
        let dense_pdf = minimal_pdf(&many_clipped);
        let dense_probed = probe(&dense_pdf, InputFormat::Core(Format::Pdf), &|| false).unwrap();
        assert!(dense_probed.units[0].objects > 12);
        assert!(
            dense_probed
                .issues
                .iter()
                .any(|i| i.code == "pdf_many_preserved" && i.severity == Severity::Warn),
            "expected pdf_many_preserved warning, got {:?}",
            dense_probed.issues
        );
    }

    #[test]
    fn convert_pdf_page_images_mode_renders_one_image_or_reports_unavailable_tool() {
        let pdf_bytes = minimal_pdf("10 10 m 50 10 l 30 40 l h S\n");
        let folder = std::env::temp_dir().join(format!(
            "crtalo-pdf-page-images-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let assets = Assets::at(folder.clone());
        let result = convert_unit_with_pdf_mode(
            &pdf_bytes,
            InputFormat::Core(Format::Pdf),
            1,
            &UnitConvertOptions::default(),
            PdfMode::PageImages,
            &assets,
            &folder,
            &|| false,
        );
        match result {
            Ok(converted) => {
                assert_eq!(converted.elements.len(), 1);
                assert_eq!(converted.elements[0].kind, "image");
                assert_eq!(converted.assets.len(), 1);
                assert!(converted.scene.is_some());
            }
            Err(FormatError::Unavailable(msg)) => {
                assert!(msg.contains("raster helper"), "unexpected message: {msg}");
            }
            Err(other) => panic!("unexpected error in PageImages mode: {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn pdf_capabilities_advertise_image_and_pdf_convert_honors_scene_order() {
        let caps = capabilities(InputFormat::Core(Format::Pdf));
        assert_eq!(caps["conversion"], serde_json::json!(["editable", "image"]));
        let pptx_caps = capabilities(InputFormat::Core(Format::Pptx));
        assert_eq!(pptx_caps["conversion"], serde_json::json!(["editable"]));

        let pdf_bytes = minimal_pdf("10 10 m 50 10 l 30 40 l h S\n");
        let folder = std::env::temp_dir().join(format!(
            "crtalo-pdf-scene-order-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let assets = Assets::at(folder.clone());
        let converted = convert_unit(
            &pdf_bytes,
            InputFormat::Core(Format::Pdf),
            1,
            &UnitConvertOptions {
                notes: false,
                include_hidden: false,
                scene_order: 7,
            },
            &assets,
            &folder,
            &|| false,
        )
        .unwrap();
        assert_eq!(
            converted
                .scene
                .as_ref()
                .and_then(|s| s.scene.as_ref())
                .map(|s| s.order),
            Some(7)
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn extension_convert_honors_scene_order_and_probe_reports_hidden_odp_slide() {
        let drawio = br#"<mxfile><diagram id="p1" name="One"><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/><mxCell id="2" value="Box" style="rounded=0;" vertex="1" parent="1"><mxGeometry x="0" y="0" width="100" height="50" as="geometry"/></mxCell></root></mxGraphModel></diagram></mxfile>"#;
        let folder = std::env::temp_dir().join(format!(
            "crtalo-ext-scene-order-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let assets = Assets::at(folder.clone());
        let converted = convert_unit(
            drawio,
            InputFormat::Extension(extensions::Format::Drawio),
            1,
            &UnitConvertOptions {
                notes: false,
                include_hidden: false,
                scene_order: 5,
            },
            &assets,
            &folder,
            &|| false,
        )
        .unwrap();
        assert_eq!(
            converted
                .scene
                .as_ref()
                .and_then(|s| s.scene.as_ref())
                .map(|s| s.order),
            Some(5)
        );
        let _ = std::fs::remove_dir_all(&folder);

        // Minimal ODP with slide 2 hidden (display="none").
        let content_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
 xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 office:version="1.2">
 <office:body><office:presentation>
  <draw:page draw:name="Visible 1"/>
  <draw:page draw:name="Hidden 2" draw:display="none"/>
  <draw:page draw:name="Visible 3"/>
 </office:presentation></office:body>
</office:document-content>"#;
        let odp = minimal_zip(&[
            ("mimetype", b"application/vnd.oasis.opendocument.presentation"),
            ("content.xml", content_xml.as_bytes()),
        ]);
        let probed = probe(&odp, InputFormat::Extension(extensions::Format::Odp), &|| false).unwrap();
        assert_eq!(probed.units.len(), 3);
        assert_eq!(
            probed.units.iter().map(|u| (u.ordinal, u.hidden)).collect::<Vec<_>>(),
            vec![(1, false), (2, true), (3, false)]
        );
        assert!(
            probed
                .issues
                .iter()
                .any(|i| i.code == IssueCode::HiddenExcluded.as_str() && i.ordinal == Some(2)),
            "expected hidden_excluded issue for slide 2: {:?}",
            probed.issues
        );
    }

    fn minimal_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
                }
            }
            !crc
        }
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in entries {
            let offset = out.len() as u32;
            let name_b = name.as_bytes();
            let crc = crc32(data);
            let len = data.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_b);
            out.extend_from_slice(data);

            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&len.to_le_bytes());
            cd.extend_from_slice(&len.to_le_bytes());
            cd.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name_b);
        }
        let cd_offset = out.len() as u32;
        let cd_len = cd.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_len.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}
