<<<<<<< HEAD
//! Smart Import core: turns an accepted source file (PowerPoint, PDF, workbook) into native Crtalo
//! elements through one pipeline — intake, probe, extract, lower, plan, validate, publish.
//!
//! Design: `docs/next/smart-import.md` (commit d8fb977). This module owns the shared contracts and
//! the format-independent stages. Format readers implement [`api::Reader`] and never receive
//! `AppState`, a `Store`, a transaction, a path or a service handle.
//!
//! Dependency direction: host → coordinator → reader / lowering / plan → data types.
//!
//! Status: F00 contracts/disabled registry/synthetic reader, F04 capabilities, F05 intake/budgets,
//! F06 bounded OPC ZIP/XML reader (`opc::PartSource`), private asset staging (`stage::AssetStage`),
//! F07 event/cancel controller (`jobs::ImportController`), F11 planning helpers (`plan::layout`,
//! `plan::ids`, `plan::scenes`, `plan::draft`) and F12 candidate validation (`publish::validate_*`)
//! are in place. The public [`plan`] entry point and [`lower`] remain explicit `Unsupported`
//! refusals until the integration lowerer/planner land. No entry point is enabled:
//! [`registry::IMPORT_ENABLED`] is `false`.
//!
//! Adapter flow (the synthetic reader in `fake.rs` runs this path in tests; the lowering and plan
//! steps are filled in by their rows):
//!
//! ```text
//! let cx = ReadCtx { blobs, stage, caps, cancel, deadline: None, events };
//! let manifest = reader.probe(&snapshot, &cx)?;          // units in source order
//! let unit = reader.extract(&snapshot, &spec, &cx)?;     // UnitIR, paths never present
//! let local = api::lower(&unit, &convert, &lower_cx)?;   // LocalUnit with provisional ids
//! let prepared = api::plan(&base, &[local], &plan_opts, job, generation)?;
//! let report = api::validate(&base, &prepared, &HostLimits::default())?;
//! ```

pub mod api;
pub mod budget;
pub mod capabilities;
pub mod intake;
pub mod jobs;
pub mod lower;
pub mod opc;
pub mod plan;
pub mod publish;
pub mod registry;
pub mod stage;
pub mod types;

// Format readers. They are lowered to native elements by their own modules; wiring them into the
// host bridge and service backend happens in the app layer.
pub mod pptx;
pub mod redraw;
pub mod xlsx;

// Isolated render host (R10): killable helper RPC, capabilities and unavailable-backend fallback.
pub(crate) mod render_host;

pub use xlsx::{
    ChartMode, ChartRecord, DateSystem, DefinedName, ExcludedSheet, ImportOptions, Issue, Issues,
    JobBudget, Limits, NativeAsset, NativeSection, Rect, Selection, Severity, SheetKind,
    SheetProbe, SheetState, Stats, TileRecord, VisualRecord, WorkbookOutput, WorkbookProbe,
    XlsxError, XlsxResult, convert, convert_with, probe, probe_with,
};

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;
=======
//! Smart Import: source documents become native, reviewable drawing content.
//!
//! Only the AI unit redraw core lives here so far (`redraw`). Readers, lowering and the
//! editor/headless hosts belong to other packages and are not part of this tree.
//!
//! The UI host that drives a job is not wired into the app yet, so the module is allowed to be
//! unused by the binary until that lands.
#![allow(dead_code)]
pub mod redraw;
>>>>>>> feat/si-ai
