//! What this build can do for an import, probed at runtime and reported in every manifest. An
//! unavailable capability is a normal result, never a silent success: the affected unit reports the
//! missing helper and keeps its automatic native result.

use serde::{Deserialize, Serialize};

/// One optional capability. `Available` carries the version the probe read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Capability {
    Available { version: String },
    Unavailable { reason: String },
}

impl Capability {
    pub fn is_available(&self) -> bool {
        matches!(self, Capability::Available { .. })
    }

    pub fn unavailable(reason: &str) -> Capability {
        Capability::Unavailable {
            reason: reason.to_owned(),
        }
    }
}

/// The capabilities a probe ran with. Defaults to nothing available.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caps {
    /// An isolated page renderer (F02/R10). Not approved yet, so unavailable by default.
    pub renderer: Capability,
    /// Local OCR (D23). No engine is approved yet, so unavailable by default.
    pub ocr: Capability,
}

impl Default for Caps {
    fn default() -> Self {
        Caps {
            renderer: Capability::unavailable(
                "no renderer is approved yet (F02 gate not recorded)",
            ),
            ocr: Capability::unavailable("no OCR engine is approved yet"),
        }
    }
}
