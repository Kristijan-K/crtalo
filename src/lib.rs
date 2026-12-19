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
