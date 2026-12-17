//! Smart Import core: turns an accepted source file (PowerPoint, PDF, workbook) into native Crtalo
//! elements through one pipeline — intake, probe, extract, lower, plan, validate, publish.
//!
//! Design: `docs/next/smart-import.md` (commit d8fb977). This module owns the shared contracts and
//! the format-independent stages. Format readers implement [`api::Reader`] and never receive
//! `AppState`, a `Store`, a transaction, a path or a service handle.
//!
//! Dependency direction: host → coordinator → reader / lowering / plan → data types.
//!
//! Status: F00 (contracts, disabled registry, synthetic reader) is in place. Stages marked
//! `Unsupported` in [`lower`], [`plan`] and [`publish`] are explicit refusals until their rows land.
//! No entry point is enabled: [`registry::IMPORT_ENABLED`] is `false`.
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
pub mod capabilities;
pub mod jobs;
pub mod lower;
pub mod plan;
pub mod publish;
pub mod registry;
pub mod types;

// Format readers. They are not registered with the F00 adapter registry yet; wiring them to
// the shared lowering and planning stages remains the next integration step.
pub mod pptx;
pub mod xlsx;

// Isolated render host (R10): killable helper RPC, capabilities and unavailable-backend fallback.
// Nothing outside its own tests calls the host until the lead wires the helper entry and the
// readers land (R10 -> P13/D20).
#[allow(dead_code)]
pub(crate) mod render_host;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;
