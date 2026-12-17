//! AI unit redraw for Smart Import.
//!
//! The pipeline for one job: [`packet`] freezes a sanitized packet per unit; [`policy`] holds the
//! options and the scope an answer is checked against; [`job`] runs the packets through a
//! [`job::Provider`] under [`scheduler`] rules and verifies every answer with [`verify`]; the
//! workbook dashboard in [`dashboard`] computes grounded summaries from selected cells.
//!
//! Nothing here writes a Store, commits a patch or touches the active drawing. A host applies the
//! final choices (see [`job::Job::final_choices`]) through its own reviewed path.
pub mod dashboard;
pub mod job;
pub mod packet;
pub mod policy;
pub mod scheduler;
pub mod verify;

#[cfg(test)]
mod tests;

// Host surface for the UI agent; nothing in the app calls it yet.
#[allow(unused_imports)]
pub use job::{Backend, Choice, Gate, Job, Notice, Provider, Reply, SampleDecision, Status};
#[allow(unused_imports)]
pub use packet::{ReferenceImage, UnitSource};
#[allow(unused_imports)]
pub use policy::{Content, Images, Layout, Options};
#[allow(unused_imports)]
pub use scheduler::{ATTEMPT_DEADLINE, Config};
#[allow(unused_imports)]
pub use verify::{Accepted, Issue};
