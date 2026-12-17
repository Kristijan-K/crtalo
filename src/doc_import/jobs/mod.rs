//! Job controller and event protocol (F07). Events are posted by value; the controller in
//! [`controller`] accepts only the current job/generation/attempt and coalesces progress.

pub mod controller;
pub mod events;

#[allow(unused_imports)]
pub use controller::{ImportController, PROGRESS_INTERVAL};
