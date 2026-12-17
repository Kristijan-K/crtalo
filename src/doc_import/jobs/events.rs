//! The event protocol between workers and the job controller (§3.2). Workers post by value and
//! never touch UI or document state; the controller accepts only the current identity.

use super::super::types::{Fault, Issue, JobId, UnitKey};

/// What happened. Terminal kinds (`Prepared`, `Failed`, `Cancelled`) are never coalesced away.
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    Probed { units: u32 },
    ThumbReady,
    Extracted,
    Lowered,
    AiProgress { done: u32, of: u32 },
    UnitReady,
    Issue(Issue),
    Prepared,
    Failed(Fault),
    Cancelled,
}

impl EventKind {
    /// Whether the kind ends work for its unit or the job. These are never dropped.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            EventKind::Prepared | EventKind::Failed(_) | EventKind::Cancelled
        )
    }
}

/// One event. `generation` and `attempt` identify the work that produced it.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub job: JobId,
    pub generation: u64,
    pub unit: Option<UnitKey>,
    pub attempt: u32,
    /// Monotone per producer (job, unit, attempt).
    pub seq: u64,
    pub kind: EventKind,
}
