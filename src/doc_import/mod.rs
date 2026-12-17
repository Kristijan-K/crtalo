//! Smart import (docs/next/smart-import.md). Only the isolated render host exists so far; the
//! readers, lowering and UI are other work packages and are not declared here.

// Nothing outside its own tests calls the host until the lead wires the helper entry and the
// readers land (R10 -> P13/D20). Same convention as `styles` and `templates` in main.rs.
#[allow(dead_code)]
pub(crate) mod render_host;
