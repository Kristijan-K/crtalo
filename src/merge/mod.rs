//! Merging drawings: lineage records, canonical content hashes, the merge engine and the
//! "crtalo merge" command. The design is docs/next/merge-drawings.md. This layer has no window and
//! no service; the window and the MCP functions call it in later phases.
#![allow(dead_code)] // Some entry points are for the window and the service, which come later.

pub mod cli;
pub mod compose;
pub mod engine;
pub mod hash;
pub mod keys;
pub mod lineage;
pub mod order;
pub mod references;
pub mod rules;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod track_b_tests;
