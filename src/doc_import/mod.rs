//! Smart Import: source documents become native, reviewable drawing content.
//!
//! Only the AI unit redraw core lives here so far (`redraw`). Readers, lowering and the
//! editor/headless hosts belong to other packages and are not part of this tree.
//!
//! The UI host that drives a job is not wired into the app yet, so the module is allowed to be
//! unused by the binary until that lands.
#![allow(dead_code)]
pub mod redraw;
