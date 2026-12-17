//! The host bridge to the document-import backend (docs/next/smart-import.md sections 3, 10).
//!
//! The readers, lowering and planner that turn a PowerPoint, PDF or workbook into native elements
//! are not in this baseline (they are the F05/F07/F12 packages). The service and the drawing run
//! reach them only through [`DocumentBackend`], so the MCP surface (`crtalo.documents.*` and
//! `canvas.documents`) is real and testable now, and the readers plug in later without changing a
//! caller.
//!
//! The default backend is [`Unavailable`]: it refuses every request with a named reason, so a build
//! without a reader never reports a fake import. Tests use [`fixture::FixtureBackend`], which
//! answers from fixed data and is never a production path.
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
                    size_pt: Some([960.0, 540.0]),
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
                });
            }
            Ok(out)
        }
    }
}
