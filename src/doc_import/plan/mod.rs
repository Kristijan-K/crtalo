//! Planning utilities (F11) and the frozen entry-point stub.
//!
//! Real, tested helpers live in [`layout`] (deterministic grid/vertical placement), [`ids`]
//! (fresh IDs and remapping avoiding existing IDs), [`scenes`] (camera generation preserving
//! frame-only presentations) and [`draft`] (a composed plan-draft helper for an integration
//! backend). The public [`plan`] entry point remains an explicit `Unsupported` refusal until the
//! integration row freezes the remaining `PreparedImport` option/AI hash plumbing.

pub mod draft;
pub mod ids;
pub mod layout;
pub mod scenes;

use super::api::{BaseSnapshot, LocalUnit, PreparedImport};
use super::types::{Fault, JobId, PlanOptions};

pub fn plan(
    _base: &BaseSnapshot,
    units: &[LocalUnit],
    _opts: &PlanOptions,
    _job: JobId,
    _generation: u64,
) -> Result<PreparedImport, Fault> {
    Err(Fault::Unsupported(format!(
        "planning {} unit(s) through the public entry point is not implemented yet; use plan::draft::plan_draft or the layout/ids/scenes helpers",
        units.len()
    )))
}
