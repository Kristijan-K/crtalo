//! Events from import workers to the window. A worker never touches window state: it sends one of these
//! and wakes the window. The window accepts an event only when its job, generation and attempt are the
//! current ones and its sequence number is newer than the last accepted from that job. Anything else is
//! a late result from a cancelled, replanned or retried run, and is dropped.
use super::bridge::{Additions, Mode, Probe, RenderedReference};

/// A random-enough identity for one probe-to-review run. Distinct from the generation: a new job
/// starts whenever the window starts work on a new file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct JobId(pub u64);

impl JobId {
    /// A fresh id: a counter mixed with the clock, so two windows never share one.
    pub fn next() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        Self(nanos.rotate_left(17) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }
}

/// One message from a worker.
#[derive(Debug)]
pub struct Event {
    pub job: JobId,
    pub generation: u64,
    /// The unit this is about; `None` for job-level events.
    pub unit: Option<String>,
    /// The attempt on that unit this result belongs to.
    pub attempt: u32,
    /// Increases by one per event from the same worker.
    pub seq: u64,
    pub kind: Kind,
}

#[derive(Debug)]
pub enum Kind {
    /// The probe finished, with its manifest or the reason it could not.
    Probed(Result<Box<Probe>, String>),
    /// One unit's conversion in one mode finished.
    Converted {
        mode: Mode,
        result: Result<Box<Additions>, String>,
    },
    /// One unit's independent original render finished, or the honest reason it was not rendered.
    Reference(Result<Box<RenderedReference>, String>),
    /// The worker has run every unit it was given. Always the last event of a worker.
    Finished,
}
