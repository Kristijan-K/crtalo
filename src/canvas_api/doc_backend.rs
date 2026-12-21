//! The host bridge to the document-import backend (docs/next/smart-import.md sections 3, 10).
//!
//! The service and the drawing run reach document readers only through [`DocumentBackend`].
//! Production uses [`NativeBackend`], which delegates to the shared pure format service
//! (`crate::doc_import::formats`) for PPTX, PDF, XLSX and secondary extension formats, and uses
//! [`crate::app::doc_import::backend::LiveReference`] for sandboxed Poppler PDF reference renders.
//! [`Unavailable`] remains available for builds or tests that explicitly disable readers.
//! Tests use [`fixture::FixtureBackend`], which answers from fixed data and is never a production
//! path.
//!
//! Coordinates in [`PreparedImport`] are unit-local: each unit's elements start at (0, 0) with its
//! own extent. The drawing run places each unit (`canvas_api::documents`). Element ids are local
//! strings; the drawing run allocates fresh ids, so the backend never chooses them for the drawing.
use crate::scene::Element;
use serde_json::Value;
use std::path::Path;

/// The largest source file the service will admit, in bytes (smart-import.md section 4.2).
pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
/// The most units a selection may take in one prepare (section 4.2: 250 selected per job).
pub const MAX_SELECTED_UNITS: usize = 250;
/// The most elements one prepared import may carry. Stricter than the drawing's own limit so one
/// import cannot take the whole budget.
pub const MAX_PREPARED_ELEMENTS: usize = 10_000;

/// The reason every request is refused when no backend is linked into this build.
pub const UNAVAILABLE: &str = "backend_unavailable: Document import is not available in this build: the document reader is not linked. Nothing was read or changed.";

/// What a probe found in one source: its format, its units in source order, and the issues it saw.
#[derive(Clone, Debug, PartialEq)]
pub struct Probed {
    /// The format name, as the reader names it (for example `pptx`).
    pub format: String,
    /// Units in permanent source order; ordinals are 1-based and stable.
    pub units: Vec<UnitInfo>,
    /// Issue records (`{code, severity, unit?, count, action, detail}`), already truncated.
    pub issues: Vec<Value>,
    /// What this build can read for the format, as a JSON object.
    pub capabilities: Value,
}

/// One unit of a probed source: a slide, page or sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitInfo {
    /// 1-based permanent source ordinal.
    pub ordinal: u32,
    /// Opaque key within the source (for example a part name). At most 256 bytes.
    pub key: String,
    /// The label the review shows.
    pub label: String,
    /// `slide`, `page` or `sheet`.
    pub kind: String,
    /// Whether the source hides this unit. Hidden units are excluded unless selected explicitly.
    pub hidden: bool,
    /// The unit's size in points, when the format has one.
    pub size_pt: Option<[f64; 2]>,
    /// Source objects the unit holds, for review.
    pub objects: u32,
}

/// The options a prepare freezes. Defaults: `editable`, scenes on, notes off.
#[derive(Clone, Debug, PartialEq)]
pub struct PrepareOptions {
    /// `editable` (native elements) or `image` (one locked picture per unit).
    pub conversion: String,
    /// Whether each unit becomes an explicit scene.
    pub scenes: bool,
    /// Whether speaker notes are kept (as scene notes, never visible elements).
    pub notes: bool,
}

/// A picture the backend rendered for one unit (a reference, or the image conversion).
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedPicture {
    /// The file type of `bytes`, as an extension (`png`, `jpg`).
    pub extension: String,
    pub bytes: Vec<u8>,
}

/// One selected unit of a prepared import, with its local element range.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedUnit {
    pub ordinal: u32,
    pub key: String,
    pub label: String,
    /// The unit's extent in world units, from its origin.
    pub extent: [f32; 2],
    /// Index of the unit's first element in [`PreparedImport::elements`].
    pub first: usize,
    /// How many elements the unit owns.
    pub count: usize,
    /// The reference picture, when the backend rendered one.
    pub reference: Option<PreparedPicture>,
    /// Bounded facts about the unit's objects, for review (at most 100 entries).
    pub objects: Vec<Value>,
    /// Speaker notes for this unit's scene, when requested and present.
    pub notes: Option<String>,
}

/// An asset a prepared import needs. `key` is the local name an image element refers to.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedAsset {
    pub key: String,
    pub extension: String,
    pub bytes: Vec<u8>,
}

/// The immutable conversion of a selection, frozen when prepared. Every drawing run that imports it
/// reads this one value; nothing in it refers to the source file.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedImport {
    /// Selected units, in source order.
    pub units: Vec<PreparedUnit>,
    /// Every element of every selected unit, unit-local, in unit order.
    pub elements: Vec<Element>,
    /// Assets the elements refer to.
    pub assets: Vec<PreparedAsset>,
    /// Whether the import creates one scene per unit.
    pub scenes: bool,
    /// Issues found while converting (already truncated).
    pub issues: Vec<Value>,
}

/// The shared reader backend. Implementations must bound their own work: the service calls
/// [`probe`](DocumentBackend::probe) and [`prepare`](DocumentBackend::prepare) on worker threads,
/// never on a drawing lock, and never hands them a drawing.
pub trait DocumentBackend: Send + Sync {
    /// Whether this backend can read documents in this build.
    fn available(&self) -> bool;
    /// Reads the source's structure: formats, units and issues. `source` is an admitted absolute path.
    fn probe(&self, source: &Path) -> Result<Probed, String>;
    /// Converts the selected units (ordinals, ascending, validated) with the frozen options.
    fn prepare(
        &self,
        source: &Path,
        probed: &Probed,
        selection: &[u32],
        options: &PrepareOptions,
    ) -> Result<PreparedImport, String>;
}

/// The backend a build without a reader uses. It refuses every request by name.
#[derive(Debug, Default)]
#[allow(dead_code)]
pub struct Unavailable;

impl DocumentBackend for Unavailable {
    fn available(&self) -> bool {
        false
    }
    fn probe(&self, _source: &Path) -> Result<Probed, String> {
        Err(UNAVAILABLE.into())
    }
    fn prepare(
        &self,
        _source: &Path,
        _probed: &Probed,
        _selection: &[u32],
        _options: &PrepareOptions,
    ) -> Result<PreparedImport, String> {
        Err(UNAVAILABLE.into())
    }
}

/// The production document backend. It calls the same pure format service as the editor bridge
/// (`crate::doc_import::formats`) for PPTX, PDF and XLSX, converts the selected units into local
/// elements, and carries the referenced asset bytes in the frozen plan. It never touches a
/// drawing or a service handle; `canvas.documents` stages assets and places elements on import.
#[derive(Debug, Default)]
pub struct NativeBackend;

fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| "the source file cannot be read".to_string())?;
    if !meta.is_file() {
        return Err("the source is not a regular file".into());
    }
    if meta.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "source_too_large: the file is {} bytes; one document may be up to {} MiB",
            meta.len(),
            MAX_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    let file = options
        .open(path)
        .map_err(|_| "the source file cannot be read".to_string())?;
    let mut bytes = Vec::with_capacity(meta.len().min(1024 * 1024) as usize);
    file.take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "the source file cannot be read".to_string())?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(format!(
            "source_too_large: the file grew past {} MiB while it was read",
            MAX_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

impl DocumentBackend for NativeBackend {
    fn available(&self) -> bool {
        !crate::doc_import::formats::available_formats().is_empty()
    }

    fn probe(&self, source: &Path) -> Result<Probed, String> {
        let bytes = read_bounded(source)?;
        let format =
            crate::doc_import::formats::detect_format(source, &bytes).map_err(|e| e.to_string())?;
        let probed = crate::doc_import::formats::probe(&bytes, format, &|| false)
            .map_err(|e| e.to_string())?;
        Ok(Probed {
            format: format.extension().to_owned(),
            units: probed
                .units
                .into_iter()
                .map(|unit| UnitInfo {
                    ordinal: unit.ordinal,
                    key: unit.key,
                    label: unit.label,
                    kind: match unit.kind {
                        crate::doc_import::types::UnitKind::Slide => "slide".into(),
                        crate::doc_import::types::UnitKind::Page => "page".into(),
                        crate::doc_import::types::UnitKind::Sheet => "sheet".into(),
                    },
                    hidden: unit.hidden,
                    size_pt: unit.size_pt,
                    objects: unit.objects,
                })
                .collect(),
            issues: probed
                .issues
                .iter()
                .map(crate::doc_import::formats::issue_json)
                .collect(),
            capabilities: crate::doc_import::formats::capabilities(format),
        })
    }

    fn prepare(
        &self,
        source: &Path,
        probed: &Probed,
        selection: &[u32],
        options: &PrepareOptions,
    ) -> Result<PreparedImport, String> {
        let bytes = read_bounded(source)?;
        let format =
            crate::doc_import::formats::detect_format(source, &bytes).map_err(|e| e.to_string())?;
        let is_pdf = matches!(
            format,
            crate::doc_import::formats::InputFormat::Core(crate::doc_import::types::Format::Pdf)
        );
        let pdf_mode = match options.conversion.as_str() {
            "editable" => crate::doc_import::formats::PdfMode::Editable,
            "image" if is_pdf => crate::doc_import::formats::PdfMode::PageImages,
            other => {
                return Err(format!(
                    "unsupported: '{other}' conversion is not available for {} sources; use conversion: 'editable'",
                    format.label()
                ));
            }
        };
        let private = crate::doc_import::intake::private::PrivateDir::create_under(
            &std::env::temp_dir(),
            "crtalo-docimport",
        )
        .map_err(|e| e.to_string())?;
        let assets = crate::assets::Assets::at(private.path().to_path_buf());
        let pdf_reference = if is_pdf {
            let input = private.path().join("reference-source.pdf");
            crate::canvas_api::render::replace_private(&input, &bytes)
                .map_err(|e| format!("cannot stage the PDF for reference rendering: {e}"))?;
            Some((
                input,
                private.path().join("reference-render"),
                crate::app::doc_import::backend::LiveReference::default(),
                crate::app::doc_import::bridge::Cancel::new(),
            ))
        } else {
            None
        };
        let mut reference_unavailable: Option<String> = None;
        let mut out = PreparedImport {
            units: Vec::new(),
            elements: Vec::new(),
            assets: Vec::new(),
            scenes: options.scenes,
            issues: Vec::new(),
        };
        let mut asset_keys = std::collections::BTreeSet::new();
        for &ordinal in selection {
            let unit = probed
                .units
                .iter()
                .find(|u| u.ordinal == ordinal)
                .ok_or_else(|| format!("unit {ordinal} is not in the probed source"))?;
            let converted = crate::doc_import::formats::convert_unit_with_pdf_mode(
                &bytes,
                format,
                ordinal,
                &crate::doc_import::formats::UnitConvertOptions {
                    notes: options.notes,
                    include_hidden: unit.hidden,
                    scene_order: ordinal,
                },
                pdf_mode,
                &assets,
                private.path(),
                &|| false,
            )
            .map_err(|e| e.to_string())?;
            let reference = if let Some((input, work_root, driver, cancel)) = &pdf_reference {
                if let Some(reason) = &reference_unavailable {
                    out.issues.push(serde_json::json!({
                        "code": "reference_unavailable",
                        "severity": "info",
                        "unit": unit.key,
                        "count": 1,
                        "detail": reason,
                    }));
                    None
                } else {
                    use crate::app::doc_import::backend::ReferenceDriver as _;
                    use crate::app::doc_import::bridge::Fault as BridgeFault;
                    match driver.render_pdf(input, ordinal, &unit.key, work_root, cancel) {
                        Ok(raster) => Some(PreparedPicture {
                            extension: "png".into(),
                            bytes: raster.png,
                        }),
                        Err(BridgeFault::Unavailable(reason)) => {
                            out.issues.push(serde_json::json!({
                                "code": "reference_unavailable",
                                "severity": "info",
                                "unit": unit.key,
                                "count": 1,
                                "detail": reason,
                            }));
                            reference_unavailable = Some(reason);
                            None
                        }
                        Err(BridgeFault::Failed(reason)) => {
                            out.issues.push(serde_json::json!({
                                "code": "reference_failed",
                                "severity": "warning",
                                "unit": unit.key,
                                "count": 1,
                                "detail": reason,
                            }));
                            None
                        }
                        Err(BridgeFault::Cancelled) => None,
                    }
                }
            } else {
                None
            };
            let notes = if options.notes {
                converted
                    .scene
                    .as_ref()
                    .and_then(|s| s.scene.as_ref())
                    .and_then(|s| s.notes.clone())
            } else {
                None
            };
            let first = out.elements.len();
            let count = converted.elements.len();
            let objects = converted
                .elements
                .iter()
                .take(100)
                .map(|element| {
                    serde_json::json!({
                        "key": element.id,
                        "kind": element.kind,
                    })
                })
                .collect();
            out.elements.extend(converted.elements);
            out.units.push(PreparedUnit {
                ordinal,
                key: unit.key.clone(),
                label: converted.label,
                extent: converted.extent,
                first,
                count,
                reference,
                objects,
                notes,
            });
            for asset in converted.assets {
                if !asset_keys.insert(asset.name.clone()) {
                    continue;
                }
                let data = assets
                    .load(&asset.name)
                    .map_err(|e| format!("asset {}: {e}", asset.name))?;
                let extension = asset.name.rsplit('.').next().unwrap_or("png").to_owned();
                out.assets.push(PreparedAsset {
                    key: asset.name,
                    extension,
                    bytes: data,
                });
            }
            out.issues.extend(
                converted
                    .issues
                    .iter()
                    .map(crate::doc_import::formats::issue_json),
            );
        }
        Ok(out)
    }
}

/// The fixture mock: fixed units, elements and assets, for tests of the service and the drawing
/// run. Never a production path: it is compiled for tests only.
#[cfg(test)]
pub mod fixture {
    use super::*;
    use crate::scene::Element;

    /// Three slides. Slide 2 is hidden. Each slide has one rectangle at (10, 10) and 200 × 120.
    #[derive(Debug, Default)]
    pub struct FixtureBackend {
        /// When set, `probe` fails with this message (for failure tests).
        pub fail_probe: Option<String>,
    }

    impl FixtureBackend {
        pub fn units() -> Vec<UnitInfo> {
            (1..=3)
                .map(|n| UnitInfo {
                    ordinal: n,
                    key: format!("slide{n}"),
                    label: format!("Slide {n}"),
                    kind: "slide".into(),
                    hidden: n == 2,
                    size_pt: Some([720.0, 405.0]),
                    objects: 1,
                })
                .collect()
        }
    }

    impl DocumentBackend for FixtureBackend {
        fn available(&self) -> bool {
            true
        }

        fn probe(&self, _source: &Path) -> Result<Probed, String> {
            if let Some(message) = &self.fail_probe {
                return Err(message.clone());
            }
            Ok(Probed {
                format: "pptx".into(),
                units: Self::units(),
                issues: vec![],
                capabilities: serde_json::json!({"reader": "fixture", "conversion": ["editable"]}),
            })
        }

        fn prepare(
            &self,
            _source: &Path,
            _probed: &Probed,
            selection: &[u32],
            options: &PrepareOptions,
        ) -> Result<PreparedImport, String> {
            let units = Self::units();
            let mut out = PreparedImport {
                units: vec![],
                elements: vec![],
                assets: vec![],
                scenes: options.scenes,
                issues: vec![],
            };
            for &ordinal in selection {
                let info = units
                    .iter()
                    .find(|u| u.ordinal == ordinal)
                    .ok_or_else(|| format!("no unit {ordinal}"))?;
                let first = out.elements.len();
                let mut rect = Element::new("rect", 10.0, 10.0);
                rect.id = format!("{}-box", info.key);
                rect.w = 200.0;
                rect.h = 120.0;
                out.elements.push(rect);
                out.units.push(PreparedUnit {
                    ordinal,
                    key: info.key.clone(),
                    label: info.label.clone(),
                    extent: [960.0, 540.0],
                    first,
                    count: 1,
                    reference: Some(PreparedPicture {
                        extension: "png".into(),
                        bytes: crate::canvas_api::testing::png(8, 6),
                    }),
                    objects: vec![
                        serde_json::json!({"key": format!("{}-box", info.key), "kind": "rect"}),
                    ],
                    notes: options.notes.then(|| format!("Notes for {}", info.label)),
                });
            }
            Ok(out)
        }
    }
}
