//! Planning (F11 placement and identities, F12 freeze). F00 ships the entry point as an explicit
//! refusal so no caller can mistake a stub for a prepared import.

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
        "planning {} unit(s) is not implemented yet",
        units.len()
    )))
}
