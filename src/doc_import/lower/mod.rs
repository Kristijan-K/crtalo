//! Lowering: one extracted unit to native elements (F08 geometry/paint/text/bindings, F10 join,
//! coverage and fallback). F00 ships the entry point as an explicit refusal, never an empty success.

use super::api::{LocalUnit, LowerCtx};
use super::types::{ConvertOptions, Fault, UnitIR};

pub fn lower(unit: &UnitIR, _opts: &ConvertOptions, _cx: &LowerCtx) -> Result<LocalUnit, Fault> {
    Err(Fault::Unsupported(format!(
        "lowering of unit {} is not implemented yet",
        unit.info.key.as_str()
    )))
}
