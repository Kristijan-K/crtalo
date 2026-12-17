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

const NO_RENDERER: &str = "no renderer is approved yet (F02 gate not recorded)";
const NO_OCR: &str = "no OCR engine is approved yet";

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
            renderer: Capability::unavailable(NO_RENDERER),
            ocr: Capability::unavailable(NO_OCR),
        }
    }
}

/// An optional helper the import may use, and the gate that must pass before it is built in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HelperPlan {
    pub name: &'static str,
    /// The row whose evidence approves the helper.
    pub gate: &'static str,
    /// Whether a dependency or binary for it is approved. Nothing is, in this build.
    pub approved: bool,
    /// The capability the helper provides when approved.
    pub provides: &'static str,
}

/// The optional helpers and their gates. A helper is added to `Cargo.toml` (F04 is the sole owner)
/// only after its F02 evidence is on `main`. The built-in readers (ZIP, XML, PDF objects) need none.
pub const HELPERS: &[HelperPlan] = &[
    HelperPlan {
        name: "isolated page renderer",
        gate: "F02 / R10",
        approved: false,
        provides: "reference rasters and isolated object rendering (P13, D20)",
    },
    HelperPlan {
        name: "local OCR",
        gate: "F02 / D23",
        approved: false,
        provides: "word boxes and confidence for scanned pages (D23)",
    },
];

/// Runtime probe. Reports only what this build can prove: no helper is approved, so nothing is
/// reported available. A later row that approves a helper changes this function and its test.
pub fn probe() -> Caps {
    Caps::default()
}

/// Whether any helper is approved and therefore part of this build's capability set.
pub fn any_helper_approved() -> bool {
    HELPERS.iter().any(|helper| helper.approved)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Until F02 approves a backend, the probe must say so: no capability is reported available.
    #[test]
    fn nothing_is_reported_available_without_an_approved_helper() {
        assert!(!any_helper_approved());
        let caps = probe();
        assert!(!caps.renderer.is_available());
        assert!(!caps.ocr.is_available());
    }

    #[test]
    fn every_helper_names_the_gate_that_approves_it() {
        for helper in HELPERS {
            assert!(
                helper.gate.starts_with("F02"),
                "{} has no F02 gate",
                helper.name
            );
            assert!(
                !helper.approved,
                "{} approved without evidence",
                helper.name
            );
        }
    }

    #[test]
    fn unavailable_capabilities_serialize_with_a_reason() {
        let text = serde_json::to_string(&probe()).unwrap();
        assert!(text.contains("\"state\":\"unavailable\""));
        assert!(text.contains("F02 gate"));
    }
}
