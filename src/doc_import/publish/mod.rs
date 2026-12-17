//! Validation and promotion (F12). F00 ships the entry point as an explicit refusal.

use super::api::{BaseSnapshot, HostLimits, PreparedImport, Report};
use super::types::Fault;

pub fn validate(
    _base: &BaseSnapshot,
    _prepared: &PreparedImport,
    _limits: &HostLimits,
) -> Result<Report, Fault> {
    Err(Fault::Unsupported(
        "validation is not implemented yet".into(),
    ))
}
