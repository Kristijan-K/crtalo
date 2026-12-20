//! Browser viewer library (milestone A, `docs/next/web-share.md`).
//!
//! The desktop binary declares its modules in `src/main.rs`; this library root declares
//! only the subset the read-only browser viewer needs, so the same source files build
//! for `wasm32-unknown-unknown` without the editor, service, collab or process code.
//! On native targets the library is an empty stub (the binary is unaffected) — the
//! modules below compile only for wasm, where `cargo test`'s unit-test copies of the
//! shared files (which reference test-only helpers in excluded modules) never run.

#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]

#[cfg(target_arch = "wasm32")]
pub(crate) mod architecture;
#[cfg(target_arch = "wasm32")]
pub(crate) mod ai {
    //! Shim: only `IconLook` (used by `icons`) is referenced by shared code in the
    //! wasm subset; the agent/settings machinery stays native-only.
    #[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "lowercase")]
    pub enum IconLook {
        /// Faithful picture of the SVG.
        #[default]
        Picture,
        /// Converted to a hand-drawn outline with a marker wash.
        Ink,
    }
}
#[cfg(target_arch = "wasm32")]
pub mod assets;
#[cfg(target_arch = "wasm32")]
pub mod camera;
#[cfg(target_arch = "wasm32")]
pub(crate) mod chart;
#[cfg(target_arch = "wasm32")]
pub(crate) mod chart_source;
#[cfg(target_arch = "wasm32")]
pub(crate) mod components;
#[cfg(target_arch = "wasm32")]
pub(crate) mod contrast;
#[cfg(target_arch = "wasm32")]
pub(crate) mod diagram;
#[cfg(target_arch = "wasm32")]
pub(crate) mod flow;
#[cfg(target_arch = "wasm32")]
pub mod geometry;
#[cfg(target_arch = "wasm32")]
pub(crate) mod icons;
#[cfg(target_arch = "wasm32")]
pub(crate) mod import;
#[cfg(target_arch = "wasm32")]
pub(crate) mod ink;
#[cfg(target_arch = "wasm32")]
pub mod merge {
    //! Only the lineage record (and its hash helper) the document model carries.
    //! The merge engine and CLI stay native-only.
    #[path = "../merge/hash.rs"]
    pub mod hash;
    #[path = "../merge/lineage.rs"]
    pub mod lineage;
}
#[cfg(target_arch = "wasm32")]
pub(crate) mod objects;
#[cfg(target_arch = "wasm32")]
pub(crate) mod packs {
    //! Only the pack file format (and its icon-pack builder) the document model
    //! carries. The on-disk pack registry and CLI stay native-only.
    #[path = "../packs/build.rs"]
    pub mod build;
    #[path = "../packs/format.rs"]
    pub mod format;
    /// The bundled packs, as `(id, JSON text)` — keep in sync with `packs/mod.rs`
    /// (the registry there stays native-only; shared import code parses these).
    pub const BUNDLED: &[(&str, &str)] = &[
        (
            "test",
            include_str!("../assets/packs/test.crtalo-pack.json"),
        ),
        ("uml", include_str!("../assets/packs/uml.crtalo-pack.json")),
        (
            "flowchart",
            include_str!("../assets/packs/flowchart.crtalo-pack.json"),
        ),
        (
            "bpmn",
            include_str!("../assets/packs/bpmn.crtalo-pack.json"),
        ),
        ("c4", include_str!("../assets/packs/c4.crtalo-pack.json")),
        (
            "network",
            include_str!("../assets/packs/network.crtalo-pack.json"),
        ),
        (
            "cloud",
            include_str!("../assets/packs/cloud.crtalo-pack.json"),
        ),
        (
            "kubernetes",
            include_str!("../assets/packs/kubernetes.crtalo-pack.json"),
        ),
        ("aws", include_str!("../assets/packs/aws.crtalo-pack.json")),
        (
            "azure",
            include_str!("../assets/packs/azure.crtalo-pack.json"),
        ),
        ("gcp", include_str!("../assets/packs/gcp.crtalo-pack.json")),
    ];
}
#[cfg(target_arch = "wasm32")]
pub(crate) mod paths;
#[cfg(target_arch = "wasm32")]
pub(crate) mod picture_fx;
#[cfg(target_arch = "wasm32")]
pub(crate) mod ports;
#[cfg(target_arch = "wasm32")]
pub mod render;
#[cfg(target_arch = "wasm32")]
pub mod scene;
#[cfg(target_arch = "wasm32")]
pub(crate) mod shape;
#[cfg(target_arch = "wasm32")]
pub(crate) mod source_element;
#[cfg(target_arch = "wasm32")]
pub(crate) mod spatial;
#[cfg(target_arch = "wasm32")]
pub(crate) mod stamps;
#[cfg(target_arch = "wasm32")]
pub(crate) mod svg_colors;
#[cfg(target_arch = "wasm32")]
pub(crate) mod themes;
#[cfg(target_arch = "wasm32")]
pub(crate) mod timeline;
#[cfg(target_arch = "wasm32")]
pub(crate) mod uml;
#[cfg(target_arch = "wasm32")]
pub mod web_edit;
#[cfg(target_arch = "wasm32")]
pub mod web_protocol;
#[cfg(target_arch = "wasm32")]
pub mod web_viewer;
