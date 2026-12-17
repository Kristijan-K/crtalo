//! Dispatch rules for unit runs: concurrency, one run per non-concurrent backend, the attempt
//! deadline, one repair after a rejected answer, retries, cancellation, exclusion and pause.
//!
//! This is a state machine with no threads and no clock of its own: callers pass `now` in, and
//! they perform the side effects the returned values ask for (starting, interrupting, pausing).
//! Results that arrive for an attempt that is no longer current are dropped, so a late answer
//! can never land after a cancel, a retry or a timeout.
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// How long one attempt may run before it is interrupted and counted as timed out.
pub const ATTEMPT_DEADLINE: Duration = Duration::from_secs(180);
/// How many units may run at once by default.
pub const DEFAULT_MAX_ACTIVE: usize = 2;
/// Repair attempts allowed after a rejected answer, per attempt chain.
pub const DEFAULT_REPAIRS: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub max_active: usize,
    pub deadline: Duration,
    pub repairs: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_active: DEFAULT_MAX_ACTIVE,
            deadline: ATTEMPT_DEADLINE,
            repairs: DEFAULT_REPAIRS,
        }
    }
}

/// How an attempt ended. `Rejected` is the only ending a repair can follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    Verified,
    Rejected,
    TimedOut,
    Failed(String),
    Cancelled,
    Excluded,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Pending,
    Running {
        attempt: u32,
        repair: bool,
        session: Option<String>,
        started: Instant,
    },
    Ended(Ending),
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub backend: String,
    /// False means one run at a time on this backend.
    pub concurrent: bool,
    pub attempt: u32,
    pub repairs: u32,
    pub phase: Phase,
}

/// A run the caller must now start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub ordinal: u32,
    pub attempt: u32,
    pub repair: bool,
}

/// What a reported answer did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settle {
    /// The attempt's ending is final.
    Applied,
    /// A rejected answer went back to the queue for its one repair.
    Repairing,
    /// The attempt was not the current one (cancelled, retried or timed out); nothing changed.
    Dropped,
}

#[derive(Clone, Debug)]
pub struct Scheduler {
    pub config: Config,
    slots: BTreeMap<u32, Slot>,
    held: BTreeSet<u32>,
    paused: bool,
}

impl Scheduler {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            slots: BTreeMap::new(),
            held: BTreeSet::new(),
            paused: false,
        }
    }

    /// Adds a unit. Units run in ordinal order, so the order of results never depends on timing.
    pub fn add(&mut self, ordinal: u32, backend: &str, concurrent: bool) -> Result<(), String> {
        if self.slots.contains_key(&ordinal) {
            return Err(format!("Unit {ordinal} is already queued"));
        }
        self.slots.insert(
            ordinal,
            Slot {
                backend: backend.to_owned(),
                concurrent,
                attempt: 1,
                repairs: 0,
                phase: Phase::Pending,
            },
        );
        Ok(())
    }

    /// Keeps a pending unit out of dispatch (the sample gate holds every unit but the sample).
    pub fn hold(&mut self, ordinal: u32, held: bool) {
        if held {
            self.held.insert(ordinal);
        } else {
            self.held.remove(&ordinal);
        }
    }

    pub fn release_all(&mut self) {
        self.held.clear();
    }

    pub fn is_held(&self, ordinal: u32) -> bool {
        self.held.contains(&ordinal)
    }

    pub fn phase(&self, ordinal: u32) -> Option<&Phase> {
        self.slots.get(&ordinal).map(|s| &s.phase)
    }

    pub fn slot(&self, ordinal: u32) -> Option<&Slot> {
        self.slots.get(&ordinal)
    }

    pub fn ordinals(&self) -> Vec<u32> {
        self.slots.keys().copied().collect()
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Runs that are still going, with their sessions when the agent has one.
    pub fn running(&self) -> Vec<(u32, Option<String>)> {
        self.slots
            .iter()
            .filter_map(|(ord, slot)| match &slot.phase {
                Phase::Running { session, .. } => Some((*ord, session.clone())),
                _ => None,
            })
            .collect()
    }

    /// Running attempts that are still draining after a pause. Their turns cannot be paused.
    pub fn draining(&self) -> usize {
        if self.paused { self.running().len() } else { 0 }
    }

    /// True once no unit is pending or running. Held units count as pending.
    pub fn settled(&self) -> bool {
        self.slots
            .values()
            .all(|s| matches!(s.phase, Phase::Ended(_)))
    }

    /// Starts as many pending units as the limits allow, in ordinal order.
    pub fn dispatch(&mut self, now: Instant) -> Vec<Start> {
        if self.paused {
            return Vec::new();
        }
        let max = self.config.max_active.max(1);
        let mut active = self.running().len();
        let mut busy: BTreeSet<String> = self
            .slots
            .values()
            .filter(|s| !s.concurrent && matches!(s.phase, Phase::Running { .. }))
            .map(|s| s.backend.clone())
            .collect();
        let mut starts = Vec::new();
        for (ordinal, slot) in self.slots.iter_mut() {
            if active >= max {
                break;
            }
            if slot.phase != Phase::Pending || self.held.contains(ordinal) {
                continue;
            }
            if !slot.concurrent && busy.contains(&slot.backend) {
                continue;
            }
            let repair = slot.repairs > 0;
            slot.phase = Phase::Running {
                attempt: slot.attempt,
                repair,
                session: None,
                started: now,
            };
            if !slot.concurrent {
                busy.insert(slot.backend.clone());
            }
            active += 1;
            starts.push(Start {
                ordinal: *ordinal,
                attempt: slot.attempt,
                repair,
            });
        }
        starts
    }

    /// Records the agent session for a running attempt. False if that attempt is no longer current.
    pub fn bind(&mut self, ordinal: u32, attempt: u32, session: &str) -> bool {
        match self
            .slots
            .get_mut(&ordinal)
            .map(|s| (s.attempt, &mut s.phase))
        {
            Some((
                current,
                Phase::Running {
                    attempt: a,
                    session: bound,
                    ..
                },
            )) if current == attempt && *a == attempt => {
                *bound = Some(session.to_owned());
                true
            }
            _ => false,
        }
    }

    /// Reports the end of an attempt. A late or superseded report is dropped.
    pub fn settle(
        &mut self,
        ordinal: u32,
        attempt: u32,
        session: Option<&str>,
        ending: Ending,
    ) -> Settle {
        let repairs = self.config.repairs;
        let Some(slot) = self.slots.get_mut(&ordinal) else {
            return Settle::Dropped;
        };
        let Phase::Running {
            attempt: running,
            session: bound,
            ..
        } = &slot.phase
        else {
            return Settle::Dropped;
        };
        if *running != attempt {
            return Settle::Dropped;
        }
        if let (Some(given), Some(bound)) = (session, bound.as_deref())
            && given != bound
        {
            return Settle::Dropped;
        }
        if ending == Ending::Rejected && slot.repairs < repairs {
            slot.repairs += 1;
            slot.attempt += 1;
            slot.phase = Phase::Pending;
            return Settle::Repairing;
        }
        slot.phase = Phase::Ended(ending);
        Settle::Applied
    }

    /// Marks a pending unit verified from the job cache. Nothing runs.
    pub fn complete_cached(&mut self, ordinal: u32) -> bool {
        match self.slots.get_mut(&ordinal) {
            Some(slot) if slot.phase == Phase::Pending => {
                slot.phase = Phase::Ended(Ending::Verified);
                true
            }
            _ => false,
        }
    }

    /// Ends a pending unit that could not even be packeted.
    pub fn fail_pending(&mut self, ordinal: u32, message: String) -> bool {
        match self.slots.get_mut(&ordinal) {
            Some(slot) if slot.phase == Phase::Pending => {
                slot.phase = Phase::Ended(Ending::Failed(message));
                true
            }
            _ => false,
        }
    }

    /// Ends every running attempt past its deadline. Returns those units and their sessions so the
    /// caller can interrupt them. A timed-out attempt is never repaired.
    pub fn expire(&mut self, now: Instant) -> Vec<(u32, Option<String>)> {
        let deadline = self.config.deadline;
        let mut out = Vec::new();
        for (ordinal, slot) in self.slots.iter_mut() {
            if let Phase::Running {
                started, session, ..
            } = &slot.phase
                && now.saturating_duration_since(*started) >= deadline
            {
                out.push((*ordinal, session.clone()));
                slot.phase = Phase::Ended(Ending::TimedOut);
            }
        }
        out
    }

    /// Sends an ended unit back to the queue as a new attempt. Only results the person may act on
    /// can be retried; cancelled and excluded units cannot.
    pub fn retry(&mut self, ordinal: u32) -> bool {
        let Some(slot) = self.slots.get_mut(&ordinal) else {
            return false;
        };
        match &slot.phase {
            Phase::Ended(
                Ending::Verified | Ending::Rejected | Ending::TimedOut | Ending::Failed(_),
            ) => {
                slot.attempt += 1;
                slot.repairs = 0;
                slot.phase = Phase::Pending;
                true
            }
            _ => false,
        }
    }

    /// Stops one unit. Returns its session so the caller can interrupt the agent.
    pub fn cancel(&mut self, ordinal: u32) -> Option<String> {
        let slot = self.slots.get_mut(&ordinal)?;
        let session = match &slot.phase {
            Phase::Running { session, .. } => session.clone(),
            Phase::Pending => None,
            Phase::Ended(_) => return None,
        };
        slot.phase = Phase::Ended(Ending::Cancelled);
        session
    }

    /// Stops every unit that has not ended. Returns the sessions to interrupt.
    pub fn cancel_all(&mut self) -> Vec<String> {
        let mut sessions = Vec::new();
        for slot in self.slots.values_mut() {
            match &slot.phase {
                Phase::Running { session, .. } => {
                    if let Some(s) = session {
                        sessions.push(s.clone());
                    }
                    slot.phase = Phase::Ended(Ending::Cancelled);
                }
                Phase::Pending => slot.phase = Phase::Ended(Ending::Cancelled),
                Phase::Ended(_) => {}
            }
        }
        sessions
    }

    /// Removes a unit from the result: it will use its automatic version.
    pub fn exclude(&mut self, ordinal: u32) -> Option<String> {
        let slot = self.slots.get_mut(&ordinal)?;
        if slot.phase == Phase::Ended(Ending::Excluded) {
            return None;
        }
        let session = match &slot.phase {
            Phase::Running { session, .. } => session.clone(),
            _ => None,
        };
        slot.phase = Phase::Ended(Ending::Excluded);
        session
    }

    /// Stops dispatch. Returns the sessions to pause; a turn that cannot pause keeps draining.
    pub fn pause(&mut self) -> Vec<String> {
        self.paused = true;
        self.running().into_iter().filter_map(|(_, s)| s).collect()
    }

    /// Restarts dispatch. Returns the sessions to resume.
    pub fn resume(&mut self) -> Vec<String> {
        self.paused = false;
        self.running().into_iter().filter_map(|(_, s)| s).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched(max: usize) -> Scheduler {
        Scheduler::new(Config {
            max_active: max,
            ..Config::default()
        })
    }

    #[test]
    fn two_active_and_one_per_nonconcurrent_backend() {
        let t0 = Instant::now();
        let mut s = sched(2);
        s.add(1, "codex", false).unwrap();
        s.add(2, "codex", false).unwrap();
        s.add(3, "claude", false).unwrap();
        let starts = s.dispatch(t0);
        let ords: Vec<u32> = starts.iter().map(|x| x.ordinal).collect();
        assert_eq!(
            ords,
            vec![1, 3],
            "codex runs one unit; claude runs in parallel"
        );
        assert!(s.dispatch(t0).is_empty(), "both slots are busy");
    }

    #[test]
    fn concurrent_backend_fills_the_limit() {
        let t0 = Instant::now();
        let mut s = sched(2);
        for ord in 1..=3 {
            s.add(ord, "opencode", true).unwrap();
        }
        assert_eq!(s.dispatch(t0).len(), 2);
    }

    #[test]
    fn results_leave_slots_for_later_units_in_ordinal_order() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(2, "a", true).unwrap();
        s.add(1, "a", true).unwrap();
        let first = s.dispatch(t0);
        assert_eq!(first[0].ordinal, 1, "ordinal order, not insertion order");
        assert!(s.bind(1, 1, "ses_1"));
        assert_eq!(
            s.settle(1, 1, Some("ses_1"), Ending::Verified),
            Settle::Applied
        );
        assert_eq!(s.dispatch(t0)[0].ordinal, 2);
    }

    #[test]
    fn timeout_interrupts_and_is_never_repaired() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(1, "a", true).unwrap();
        s.dispatch(t0);
        assert!(s.bind(1, 1, "ses_1"));
        let expired = s.expire(t0 + ATTEMPT_DEADLINE);
        assert_eq!(expired, vec![(1, Some("ses_1".to_owned()))]);
        assert_eq!(s.phase(1), Some(&Phase::Ended(Ending::TimedOut)));
    }

    #[test]
    fn rejected_answer_gets_one_repair_then_stays_failed() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(1, "a", true).unwrap();
        s.dispatch(t0);
        s.bind(1, 1, "s1");
        assert_eq!(
            s.settle(1, 1, Some("s1"), Ending::Rejected),
            Settle::Repairing
        );
        let again = s.dispatch(t0);
        assert_eq!(
            again,
            vec![Start {
                ordinal: 1,
                attempt: 2,
                repair: true
            }]
        );
        s.bind(1, 2, "s2");
        assert_eq!(
            s.settle(1, 2, Some("s2"), Ending::Rejected),
            Settle::Applied
        );
        assert_eq!(s.phase(1), Some(&Phase::Ended(Ending::Rejected)));
    }

    #[test]
    fn retry_increments_attempt_and_resets_repairs() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(1, "a", true).unwrap();
        s.dispatch(t0);
        s.bind(1, 1, "s1");
        s.settle(1, 1, Some("s1"), Ending::TimedOut);
        assert!(s.retry(1));
        let start = s.dispatch(t0);
        assert_eq!(
            start,
            vec![Start {
                ordinal: 1,
                attempt: 2,
                repair: false
            }]
        );
        assert!(!s.retry(1), "a running unit cannot be retried");
    }

    #[test]
    fn late_result_after_cancel_is_dropped() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(1, "a", true).unwrap();
        s.dispatch(t0);
        s.bind(1, 1, "s1");
        assert_eq!(s.cancel(1), Some("s1".to_owned()));
        assert_eq!(
            s.settle(1, 1, Some("s1"), Ending::Verified),
            Settle::Dropped
        );
        assert_eq!(s.phase(1), Some(&Phase::Ended(Ending::Cancelled)));
    }

    #[test]
    fn late_result_from_old_attempt_is_dropped_after_retry() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(1, "a", true).unwrap();
        s.dispatch(t0);
        s.bind(1, 1, "s1");
        s.expire(t0 + ATTEMPT_DEADLINE);
        s.retry(1);
        s.dispatch(t0);
        s.bind(1, 2, "s2");
        assert_eq!(
            s.settle(1, 1, Some("s1"), Ending::Verified),
            Settle::Dropped
        );
        assert!(matches!(
            s.phase(1),
            Some(Phase::Running { attempt: 2, .. })
        ));
    }

    #[test]
    fn pause_stops_dispatch_and_reports_draining() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(1, "a", true).unwrap();
        s.add(2, "a", true).unwrap();
        s.dispatch(t0);
        s.bind(1, 1, "s1");
        assert_eq!(s.pause(), vec!["s1".to_owned()]);
        assert!(s.dispatch(t0).is_empty());
        assert_eq!(s.draining(), 1);
        s.settle(1, 1, Some("s1"), Ending::Verified);
        assert!(s.dispatch(t0).is_empty(), "still paused");
        s.resume();
        assert_eq!(s.dispatch(t0)[0].ordinal, 2);
    }

    #[test]
    fn cancel_all_drops_pending_and_running() {
        let t0 = Instant::now();
        let mut s = sched(1);
        s.add(1, "a", true).unwrap();
        s.add(2, "a", true).unwrap();
        s.dispatch(t0);
        s.bind(1, 1, "s1");
        assert_eq!(s.cancel_all(), vec!["s1".to_owned()]);
        assert!(s.settled());
        assert!(!s.retry(1), "cancelled units cannot be retried");
    }

    #[test]
    fn held_units_wait_for_release_and_exclusion_wins() {
        let t0 = Instant::now();
        let mut s = sched(2);
        s.add(1, "a", true).unwrap();
        s.add(2, "a", true).unwrap();
        s.hold(2, true);
        assert_eq!(s.dispatch(t0).len(), 1);
        s.release_all();
        assert_eq!(s.dispatch(t0)[0].ordinal, 2);
        assert_eq!(s.exclude(2), None, "no session was bound yet");
        assert_eq!(s.phase(2), Some(&Phase::Ended(Ending::Excluded)));
    }
}
