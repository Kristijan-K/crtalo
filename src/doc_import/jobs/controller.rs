//! F07 minimal job controller: accepts events only from the current job, generation and attempt,
//! enforces strictly increasing sequence numbers per producer, coalesces rapid progress events to
//! at most 10 Hz while never dropping terminal events, and owns the generation's cancel flag.

use super::super::api::EventSink;
use super::super::types::{CancelFlag, Fault, JobId, UnitKey};
use super::events::{Event, EventKind};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Minimum gap between emitted passive-progress events per producer (10 Hz ceiling).
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Producer {
    unit: Option<UnitKey>,
    attempt: u32,
}

struct ProducerState {
    last_seq: Option<u64>,
    pending: Option<PendingProgress>,
}

struct PendingProgress {
    event: Event,
    due: Instant,
}

/// Coordinates one import job's events and cancellation. Workers only post events; the sink is the
/// only place events leave the controller, and no event from a superseded job/generation/attempt
/// or a non-monotone sequence is ever emitted.
pub struct ImportController {
    job: JobId,
    generation: u64,
    cancel: CancelFlag,
    sink: Arc<dyn EventSink>,
    attempts: HashMap<Option<UnitKey>, u32>,
    producers: BTreeMap<Producer, ProducerState>,
    progress_clock: HashMap<Producer, Instant>,
    terminal: bool,
}

impl ImportController {
    pub fn new(job: JobId, generation: u64, sink: Arc<dyn EventSink>) -> ImportController {
        ImportController {
            job,
            generation,
            cancel: CancelFlag::new(),
            sink,
            attempts: HashMap::new(),
            producers: BTreeMap::new(),
            progress_clock: HashMap::new(),
            terminal: false,
        }
    }

    pub fn job(&self) -> JobId {
        self.job
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The cancel flag current workers share through their `ReadCtx`.
    pub fn cancel_flag(&self) -> CancelFlag {
        self.cancel.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_set()
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal
    }

    /// Starts a new cleaning generation. The old generation's cancel flag is set so its workers
    /// stop; events from the old generation or its attempts are refused from then on.
    pub fn advance_generation(&mut self, generation: u64) -> Result<(), Fault> {
        if generation <= self.generation {
            return Err(Fault::Refused(
                "a new generation must be greater than the current one".into(),
            ));
        }
        self.cancel.cancel();
        self.cancel = CancelFlag::new();
        self.generation = generation;
        self.attempts.clear();
        self.producers.clear();
        self.progress_clock.clear();
        self.terminal = false;
        Ok(())
    }

    /// Starts the next attempt for one unit (or `None` for job-level work). Returns the new
    /// attempt number. The old attempt's later events are stale.
    pub fn retry_unit(&mut self, unit: &UnitKey) -> Result<u32, Fault> {
        if self.terminal {
            return Err(Fault::Stale("the job has already finished".into()));
        }
        let key = Some(unit.clone());
        let next = self.attempts.get(&key).copied().unwrap_or(0) + 1;
        self.attempts.insert(key, next);
        Ok(next)
    }

    /// Current attempt for a producer key (0 before any retry).
    pub fn attempt(&self, unit: Option<&UnitKey>) -> u32 {
        self.attempts.get(&unit.cloned()).copied().unwrap_or(0)
    }

    /// Posts an event using the wall clock.
    pub fn post(&mut self, event: Event) -> Result<(), Fault> {
        self.post_at(event, Instant::now())
    }

    /// Posts an event at an explicit time, for deterministic coalescing tests.
    pub fn post_at(&mut self, event: Event, now: Instant) -> Result<(), Fault> {
        if event.job != self.job {
            return Err(Fault::Stale("event belongs to another job".into()));
        }
        if event.generation != self.generation {
            return Err(Fault::Stale("event belongs to another generation".into()));
        }
        if self.terminal {
            return Err(Fault::Stale("the job has already finished".into()));
        }
        let expected_attempt = self.attempts.get(&event.unit).copied().unwrap_or(0);
        if event.attempt != expected_attempt {
            return Err(Fault::Stale("event belongs to a superseded attempt".into()));
        }
        let producer = Producer {
            unit: event.unit.clone(),
            attempt: event.attempt,
        };
        {
            let state = self
                .producers
                .entry(producer.clone())
                .or_insert(ProducerState {
                    last_seq: None,
                    pending: None,
                });
            if let Some(last) = state.last_seq {
                if event.seq <= last {
                    return Err(Fault::Stale(
                        "event sequence is not increasing for its producer".into(),
                    ));
                }
            }
            state.last_seq = Some(event.seq);
        }
        if event.kind.is_terminal() {
            self.flush_all_pending();
            self.emit(&event);
            self.terminal = true;
            return Ok(());
        }
        if is_coalescable(&event.kind) {
            let last_emit = self.progress_clock.get(&producer).copied();
            let due = last_emit.map(|last| last + PROGRESS_INTERVAL);
            match due {
                Some(due) if now < due => {
                    if let Some(state) = self.producers.get_mut(&producer) {
                        state.pending = Some(PendingProgress { event, due });
                    }
                }
                _ => {
                    if let Some(state) = self.producers.get_mut(&producer) {
                        state.pending = None;
                    }
                    self.progress_clock.insert(producer, now);
                    self.emit(&event);
                }
            }
            return Ok(());
        }
        // A stage/issue event flushes the latest pending progress for that producer first, so the
        // order seen at the edge remains progress then the event that followed it.
        if let Some(state) = self.producers.get_mut(&producer) {
            if let Some(pending) = state.pending.take() {
                self.emit(&pending.event);
            }
        }
        self.emit(&event);
        Ok(())
    }

    /// Emits any pending coalesced progress whose interval has elapsed. Call periodically (for
    /// example from the host's UI tick); terminal events flush pending progress themselves.
    pub fn tick(&mut self, now: Instant) {
        let due: Vec<Producer> = self
            .producers
            .iter()
            .filter_map(|(producer, state)| {
                state
                    .pending
                    .as_ref()
                    .filter(|pending| now >= pending.due)
                    .map(|_| producer.clone())
            })
            .collect();
        for producer in due {
            if let Some(state) = self.producers.get_mut(&producer) {
                if let Some(pending) = state.pending.take() {
                    self.progress_clock.insert(producer, now);
                    self.emit(&pending.event);
                }
            }
        }
    }

    /// Requests cancellation. Sets the shared flag and emits one terminal `Cancelled` event;
    /// later calls are idempotent and return false.
    pub fn request_cancel(&mut self) -> bool {
        self.cancel.cancel();
        if self.terminal {
            return false;
        }
        self.flush_all_pending();
        let unit = None;
        let attempt = self.attempts.get(&unit).copied().unwrap_or(0);
        let producer = Producer {
            unit: unit.clone(),
            attempt,
        };
        let previous = self
            .producers
            .get(&producer)
            .and_then(|state| state.last_seq)
            .unwrap_or(0);
        let seq = previous.saturating_add(1);
        let state = self.producers.entry(producer).or_insert(ProducerState {
            last_seq: None,
            pending: None,
        });
        state.last_seq = Some(seq);
        let event = Event {
            job: self.job,
            generation: self.generation,
            unit,
            attempt,
            seq,
            kind: EventKind::Cancelled,
        };
        self.emit(&event);
        self.terminal = true;
        true
    }

    fn flush_all_pending(&mut self) {
        let pending: Vec<Event> = self
            .producers
            .values_mut()
            .filter_map(|state| state.pending.take().map(|pending| pending.event))
            .collect();
        for event in pending {
            self.emit(&event);
        }
    }

    fn emit(&self, event: &Event) {
        self.sink.emit(event.kind.clone());
    }
}

fn is_coalescable(kind: &EventKind) -> bool {
    matches!(kind, EventKind::AiProgress { .. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_import::jobs::events::Event;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture {
        events: Mutex<Vec<EventKind>>,
    }

    impl EventSink for Capture {
        fn emit(&self, kind: EventKind) {
            self.events.lock().unwrap().push(kind);
        }
    }

    fn event(
        job: JobId,
        generation: u64,
        unit: Option<&str>,
        attempt: u32,
        seq: u64,
        kind: EventKind,
    ) -> Event {
        Event {
            job,
            generation,
            unit: unit.map(|u| UnitKey::new(u).unwrap()),
            attempt,
            seq,
            kind,
        }
    }

    fn controller() -> (ImportController, Arc<Capture>) {
        let capture = Arc::new(Capture::default());
        let controller = ImportController::new(JobId::random(), 1, capture.clone());
        (controller, capture)
    }

    #[test]
    fn stale_identity_generation_attempt_and_out_of_order_events_are_refused() {
        let (mut controller, capture) = controller();
        let job = controller.job();
        controller
            .post(event(job, 1, Some("u1"), 0, 1, EventKind::Extracted))
            .unwrap();
        assert!(matches!(
            controller.post(event(
                JobId::random(),
                1,
                Some("u1"),
                0,
                2,
                EventKind::Lowered
            )),
            Err(Fault::Stale(_))
        ));
        assert!(matches!(
            controller.post(event(job, 2, Some("u1"), 0, 2, EventKind::Lowered)),
            Err(Fault::Stale(_))
        ));
        assert!(matches!(
            controller.post(event(job, 1, Some("u1"), 1, 2, EventKind::Lowered)),
            Err(Fault::Stale(_))
        ));
        assert!(matches!(
            controller.post(event(job, 1, Some("u1"), 0, 1, EventKind::Lowered)),
            Err(Fault::Stale(_))
        ));
        assert_eq!(capture.events.lock().unwrap().len(), 1);
    }

    #[test]
    fn rapid_progress_is_coalesced_but_the_latest_is_flushed_and_terminals_never_drop() {
        let (mut controller, capture) = controller();
        let job = controller.job();
        let start = Instant::now();
        controller
            .post_at(
                event(
                    job,
                    1,
                    Some("u1"),
                    0,
                    1,
                    EventKind::AiProgress { done: 1, of: 10 },
                ),
                start,
            )
            .unwrap();
        for seq in 2..=6 {
            controller
                .post_at(
                    event(
                        job,
                        1,
                        Some("u1"),
                        0,
                        seq,
                        EventKind::AiProgress {
                            done: seq as u32,
                            of: 10,
                        },
                    ),
                    start + Duration::from_millis(10),
                )
                .unwrap();
        }
        // Only the first progress emitted at start; the rest are pending as the latest.
        assert_eq!(capture.events.lock().unwrap().len(), 1);
        // Once the interval elapses, tick emits the latest progress.
        controller.tick(start + PROGRESS_INTERVAL);
        {
            let events = capture.events.lock().unwrap();
            assert_eq!(events.len(), 2);
            assert_eq!(events[1], EventKind::AiProgress { done: 6, of: 10 });
        }
        // A terminal event flushes any pending progress and is emitted itself.
        controller
            .post_at(
                event(
                    job,
                    1,
                    Some("u1"),
                    0,
                    7,
                    EventKind::AiProgress { done: 9, of: 10 },
                ),
                start + PROGRESS_INTERVAL,
            )
            .unwrap();
        controller
            .post_at(
                event(job, 1, Some("u1"), 0, 8, EventKind::Prepared),
                start + PROGRESS_INTERVAL,
            )
            .unwrap();
        let events = capture.events.lock().unwrap();
        assert_eq!(events.last(), Some(&EventKind::Prepared));
        assert!(events.contains(&EventKind::AiProgress { done: 9, of: 10 }));
        controller
            .post(event(job, 1, Some("u1"), 0, 9, EventKind::UnitReady))
            .unwrap_err();
    }

    #[test]
    fn retry_accepts_a_new_attempt_and_rejects_the_old_one() {
        let (mut controller, _) = controller();
        let job = controller.job();
        let unit = UnitKey::new("u1").unwrap();
        controller
            .post(event(job, 1, Some("u1"), 0, 1, EventKind::Extracted))
            .unwrap();
        let next = controller.retry_unit(&unit).unwrap();
        assert_eq!(next, 1);
        assert_eq!(controller.attempt(Some(&unit)), 1);
        assert!(matches!(
            controller.post(event(job, 1, Some("u1"), 0, 2, EventKind::Lowered)),
            Err(Fault::Stale(_))
        ));
        controller
            .post(event(job, 1, Some("u1"), 1, 1, EventKind::Extracted))
            .unwrap();
    }

    #[test]
    fn cancelling_sets_the_flag_emits_once_and_advancing_generation_cancels_old_workers() {
        let (mut controller, capture) = controller();
        let old_flag = controller.cancel_flag();
        assert!(!old_flag.is_set());
        assert!(controller.request_cancel());
        assert!(old_flag.is_set());
        assert!(!controller.request_cancel(), "cancel is idempotent");
        assert_eq!(
            capture
                .events
                .lock()
                .unwrap()
                .iter()
                .filter(|kind| matches!(kind, EventKind::Cancelled))
                .count(),
            1
        );

        let capture2 = Arc::new(Capture::default());
        let mut controller = ImportController::new(JobId::random(), 1, capture2);
        let old_flag = controller.cancel_flag();
        let job = controller.job();
        controller.advance_generation(2).unwrap();
        assert!(
            old_flag.is_set(),
            "old generation workers must see cancellation"
        );
        assert!(!controller.cancel_flag().is_set());
        assert!(matches!(
            controller.post(event(job, 1, None, 0, 1, EventKind::Probed { units: 1 })),
            Err(Fault::Stale(_))
        ));
        controller
            .post(event(job, 2, None, 0, 1, EventKind::Probed { units: 1 }))
            .unwrap();
        assert!(matches!(
            controller.advance_generation(2),
            Err(Fault::Refused(_))
        ));
    }
}
