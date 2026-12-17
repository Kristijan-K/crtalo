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
use crate::scene::{Author, Element, SceneSettings, Transition};

use super::intake::sniff;
use super::pdf::{self, Tools as PdfTools};
use super::pptx;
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
    pub format: Format,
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
pub fn available_formats() -> Vec<Format> {
    vec![Format::Pptx, Format::Pdf, Format::Xlsx]
}

/// Whether a format has a registered local reader in this build.
pub fn format_available(format: Format) -> bool {
    match format {
        Format::Pptx | Format::Pdf | Format::Xlsx => true,
    }
}

/// Capabilities advertised by the MCP service for a probed format.
pub fn capabilities(format: Format) -> serde_json::Value {
    let mut formats: Vec<&str> = available_formats().iter().map(|f| f.extension()).collect();
    formats.sort_unstable();
    serde_json::json!({
        "reader": "native",
        "format": format.extension(),
        "formats": formats,
        "conversion": ["editable"],
        "helpers": "optional local pdftoppm for PDF preserved regions; no Office runtime or network",
    })
}

/// Reads the format from the extension hint and the actual bytes. A mismatch between the
/// extension and the container magic is a malformed input, never guessed.
pub fn detect_format(path: &Path, bytes: &[u8]) -> Result<Format, FormatError> {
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
    sniff::check_kind(&extension, sniff::magic(head), tail).map_err(map_core_fault)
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
    format: Format,
    cancel: &dyn Fn() -> bool,
) -> Result<DocumentProbe, FormatError> {
    check_cancel(cancel)?;
    match format {
        Format::Pptx => probe_pptx(bytes, cancel),
        Format::Xlsx => probe_xlsx(bytes, cancel),
        Format::Pdf => probe_pdf(bytes, cancel),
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
        format: Format::Pptx,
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
        format: Format::Xlsx,
        units,
        issues,
    })
}

fn probe_pdf(bytes: &[u8], cancel: &dyn Fn() -> bool) -> Result<DocumentProbe, FormatError> {
    check_cancel(cancel)?;
    let tools = PdfTools::probe(None, None);
    let reader = pdf::PdfReader::open(bytes, pdf::Limits::default()).map_err(map_pdf_fault)?;
    let manifest = reader.manifest(&tools);
    let mut units = Vec::with_capacity(manifest.pages.len());
    for page in &manifest.pages {
        check_cancel(cancel)?;
        let objects = reader
            .extract_page(
                page.ordinal,
                &pdf::ExtractOptions::default(),
                pdf::Deadline::none(),
            )
            .map(|ir| {
                (ir.blocks.len() + ir.shapes.len() + ir.images.len() + ir.tables.len())
                    .min(u32::MAX as usize) as u32
            })
            .unwrap_or(0);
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
    let issues = manifest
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
    Ok(DocumentProbe {
        format: Format::Pdf,
        units,
        issues,
    })
}

/// Converts one unit into native elements, staging any image assets into `assets`. `work_dir`
/// is a caller-owned private directory (used for PDF raster helper scratch files).
pub fn convert_unit(
    bytes: &[u8],
    format: Format,
    ordinal: u32,
    options: &UnitConvertOptions,
    assets: &Assets,
    work_dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    check_cancel(cancel)?;
    let unit = match format {
        Format::Pptx => convert_pptx(bytes, ordinal, options, assets, cancel)?,
        Format::Xlsx => convert_xlsx(bytes, ordinal, options, assets, cancel)?,
        Format::Pdf => convert_pdf(bytes, ordinal, assets, work_dir, cancel)?,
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
    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = format!("xl{ordinal}-scene");
    scene.w = w.max(1.0);
    scene.h = h.max(1.0);
    scene.label = Some(section.heading.clone());
    scene.author = Some(Author::Import);
    scene.scene = Some(SceneSettings {
        order: options.scene_order.max(1),
        transition: Transition::Cut,
        ..SceneSettings::default()
    });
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

fn convert_pdf(
    bytes: &[u8],
    ordinal: u32,
    assets: &Assets,
    work_dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<ConvertedUnit, FormatError> {
    check_cancel(cancel)?;
    std::fs::create_dir_all(work_dir)
        .map_err(|e| FormatError::Failed(format!("cannot create the PDF work folder: {e}")))?;
    let tools = PdfTools::probe(None, None);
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
    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = format!("pdf{ordinal}-scene");
    scene.w = w.max(1.0);
    scene.h = h.max(1.0);
    scene.label = Some(page.label.clone());
    scene.author = Some(Author::Import);
    scene.scene = Some(SceneSettings {
        order: ordinal.max(1),
        transition: Transition::Cut,
        ..SceneSettings::default()
    });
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
