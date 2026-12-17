//! Native `.pptx` reader for Smart Import (`docs/next/smart-import.md` section 5, P10–P14).
//!
//! Standalone while the shared core (F00/F06) is pending: it depends only on `roxmltree`
//! and std, takes an abstract `PartSource` instead of a ZIP handle, and defines no
//! imports from `crate::`. The shared core adapts `PartSource` to its bounded OPC
//! reader and maps this module's IR onto `UnitIR`.

pub mod charts;
pub mod color;
pub mod error;
pub mod ir;
pub mod master;
pub mod package;
pub mod part;
pub mod rels;
pub mod shapes;
pub mod tables;
pub mod text;
pub mod theme;
pub mod transform;
pub mod xml;

#[cfg(test)]
mod tests;
