//! The host interface for one AI unit redraw.
//!
//! A [`Job`] owns its options, its unit packets, the scheduler and the verified results. It starts
//! isolated runs through a [`Provider`], verifies every answer against its own packet, keeps the
//! automatic draft of each unit, and finally offers one choice per unit. It never writes a Store,
//! never commits, and never touches the active drawing; applying the choices is the host's job.
//!
//! The host drives the job by calling [`Job::tick`] with the current time (the UI calls it on
//! its own schedule, never on a blocking thread) and by sending decisions in between.
use super::packet::{self, Packet, UnitSource};
use super::policy::Options;
use super::scheduler::{Config, Ending, Phase, Scheduler, Settle};
use super::verify::{self, Accepted, Issue};
use crate::scene::{Document, Patch, valid_color};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Instant;

/// The agent backend every unit of a job runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backend {
    pub key: String,
    /// False means one run at a time on this backend.
    pub concurrent: bool,
}

/// An agent's answer for one session.
#[derive(Debug)]
pub enum Reply {
    /// The run ended. `patch` is None when the agent drew nothing. `produced` names the image
    /// assets the provider has already validated and staged privately for this run.
    Finished {
        patch: Option<Patch>,
        produced: BTreeSet<String>,
    },
    Failed(String),
}

/// Starts and polls isolated runs. The real implementation lives in `ai::import`; tests use a fake.
pub trait Provider {
    fn backend(&self) -> Backend;
    /// Starts one isolated run for `packet`. `repair` lists the reasons a rejected answer failed,
    /// quoted to the agent on the repair attempt; it is empty otherwise.
    fn start(&mut self, packet: &Packet, attempt: u32, repair: &[String])
    -> Result<String, String>;
    /// The session's reply once it has arrived; None while it still runs.
    fn poll(&mut self, session: &str) -> Option<Reply>;
    fn interrupt(&mut self, session: &str);
    fn set_paused(&mut self, session: &str, paused: bool);
}

/// The sample gate: a multi-unit job renders one unit first and waits for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// Every unit may run.
    Free,
    /// Only this sample unit runs until the person chooses a style or revises it.
    Sample(u32),
    /// The person chose automatic for everything: no run result is used.
    KeptAutomatic,
}

/// The person's answer about the sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SampleDecision {
    /// Reuse the sample's colours and style for the other units.
    UseStyle,
    /// Run the sample again with these instructions.
    Revise(String),
    /// Use the automatic drawing for every unit.
    KeepAutomatic,
}

/// What the person sees for one unit.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Pending,
    Held,
    Running { attempt: u32, repair: bool },
    Ai,
    Rejected(Vec<Issue>),
    TimedOut,
    Failed(String),
    Excluded,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub ordinal: u32,
    pub status: Status,
}

/// The one choice the final Apply uses for a unit.
#[derive(Debug)]
pub enum Choice<'a> {
    Ai(&'a Accepted),
    /// The automatic draft, with the reason the AI result was not used.
    Automatic(&'a Document, String),
}

pub struct Job {
    options: Options,
    sources: BTreeMap<u32, UnitSource>,
    style_tokens: Vec<String>,
    sched: Scheduler,
    provider: Box<dyn Provider>,
    backend: Backend,
    sessions: HashMap<String, (u32, u32)>,
    packets: BTreeMap<u32, Packet>,
    issues: BTreeMap<u32, Vec<Issue>>,
    accepted: BTreeMap<u32, Accepted>,
    cache: HashMap<[u8; 32], Accepted>,
    gate: Gate,
}

impl Job {
    /// Creates a job. With more than one unit the first unit with content (or `sample`, when
    /// given) runs alone until the person decides about it.
    pub fn new(
        sources: Vec<UnitSource>,
        options: Options,
        provider: Box<dyn Provider>,
        config: Config,
        sample: Option<u32>,
    ) -> Result<Self, String> {
        options.validate()?;
        if sources.is_empty() {
            return Err("Nothing to redraw".into());
        }
        let backend = provider.backend();
        let mut sched = Scheduler::new(config);
        let mut map = BTreeMap::new();
        for source in sources {
            if source.ordinal == 0 {
                return Err("Unit ordinals start at 1".into());
            }
            sched.add(source.ordinal, &backend.key, backend.concurrent)?;
            map.insert(source.ordinal, source);
        }
        let gate = if map.len() > 1 {
            let chosen = match sample {
                Some(ord) if map.contains_key(&ord) => ord,
                Some(_) => return Err("The sample is not one of the units".into()),
                None => map
                    .values()
                    .find(|s| !packet_texts(s).is_empty())
                    .or_else(|| map.values().next())
                    .map(|s| s.ordinal)
                    .unwrap_or(1),
            };
            for ord in map.keys().filter(|o| **o != chosen) {
                sched.hold(*ord, true);
            }
            Gate::Sample(chosen)
        } else {
            Gate::Free
        };
        Ok(Self {
            options,
            sources: map,
            style_tokens: Vec::new(),
            sched,
            provider,
            backend,
            sessions: HashMap::new(),
            packets: BTreeMap::new(),
            issues: BTreeMap::new(),
            accepted: BTreeMap::new(),
            cache: HashMap::new(),
            gate,
        })
    }

    pub fn gate(&self) -> Gate {
        self.gate
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    /// The automatic draft of a unit, kept separate from every AI result.
    pub fn automatic(&self, ordinal: u32) -> Option<&Document> {
        self.sources.get(&ordinal).map(|s| &s.document)
    }

    /// True once no unit is pending or running, so [`Job::final_choices`] can be read.
    pub fn settled(&self) -> bool {
        self.sched.settled()
    }

    /// Advances the job: enforces deadlines, takes in replies, and starts what may now run.
    pub fn tick(&mut self, now: Instant) -> Vec<Notice> {
        let mut notices = Vec::new();
        for (ordinal, session) in self.sched.expire(now) {
            if let Some(session) = session {
                self.sessions.remove(&session);
                self.provider.interrupt(&session);
            }
            notices.push(self.notice(ordinal));
        }
        let mut open: Vec<String> = self.sessions.keys().cloned().collect();
        open.sort();
        for session in open {
            let Some(reply) = self.provider.poll(&session) else {
                continue;
            };
            let Some((ordinal, attempt)) = self.sessions.remove(&session) else {
                continue;
            };
            self.on_reply(ordinal, attempt, &session, reply);
            notices.push(self.notice(ordinal));
        }
        notices.extend(self.start_pending(now));
        notices
    }

    fn on_reply(&mut self, ordinal: u32, attempt: u32, session: &str, reply: Reply) {
        match reply {
            Reply::Failed(message) => {
                self.sched
                    .settle(ordinal, attempt, Some(session), Ending::Failed(message));
            }
            Reply::Finished { patch, produced } => {
                let Some(packet) = self.packets.get(&ordinal) else {
                    return;
                };
                let outcome = match patch {
                    None => Err(vec![Issue {
                        code: "no_answer",
                        message: "The agent drew nothing for this unit".into(),
                        ids: Vec::new(),
                    }]),
                    Some(patch) => verify::verify(packet, &patch, &produced),
                };
                match outcome {
                    Ok(accepted) => {
                        let digest = packet.digest;
                        if self
                            .sched
                            .settle(ordinal, attempt, Some(session), Ending::Verified)
                            == Settle::Applied
                        {
                            self.cache.insert(digest, accepted.clone());
                            self.issues.remove(&ordinal);
                            self.accepted.insert(ordinal, accepted);
                        }
                    }
                    Err(issues) => {
                        let settled =
                            self.sched
                                .settle(ordinal, attempt, Some(session), Ending::Rejected);
                        if settled != Settle::Dropped {
                            self.issues.insert(ordinal, issues);
                        }
                    }
                }
            }
        }
    }

    fn start_pending(&mut self, now: Instant) -> Vec<Notice> {
        let mut out = Vec::new();
        for ordinal in self.sched.ordinals() {
            if !matches!(self.sched.phase(ordinal), Some(Phase::Pending))
                || self.sched.is_held(ordinal)
            {
                continue;
            }
            if !self.packets.contains_key(&ordinal) {
                let source = &self.sources[&ordinal];
                match packet::build(source, &self.options, &self.style_tokens) {
                    Ok(packet) => {
                        self.packets.insert(ordinal, packet);
                    }
                    Err(message) => {
                        self.sched.fail_pending(ordinal, message);
                        out.push(self.notice(ordinal));
                        continue;
                    }
                }
            }
            let digest = self.packets[&ordinal].digest;
            if let Some(hit) = self.cache.get(&digest).cloned()
                && self.sched.complete_cached(ordinal)
            {
                self.accepted.insert(ordinal, hit);
                out.push(self.notice(ordinal));
            }
        }
        for start in self.sched.dispatch(now) {
            let reasons: Vec<String> = if start.repair {
                self.issues
                    .get(&start.ordinal)
                    .map(|v| v.iter().map(|i| i.message.clone()).collect())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let packet = &self.packets[&start.ordinal];
            match self.provider.start(packet, start.attempt, &reasons) {
                Ok(session) => {
                    if self.sched.bind(start.ordinal, start.attempt, &session) {
                        if self.sched.paused() {
                            self.provider.set_paused(&session, true);
                        }
                        self.sessions
                            .insert(session, (start.ordinal, start.attempt));
                    } else {
                        self.provider.interrupt(&session);
                    }
                }
                Err(message) => {
                    self.sched
                        .settle(start.ordinal, start.attempt, None, Ending::Failed(message));
                }
            }
            out.push(self.notice(start.ordinal));
        }
        out
    }

    fn invalidate_packets(&mut self) {
        self.packets.clear();
    }

    pub fn pause(&mut self) {
        for session in self.sched.pause() {
            self.provider.set_paused(&session, true);
        }
    }

    pub fn resume(&mut self) {
        for session in self.sched.resume() {
            self.provider.set_paused(&session, false);
        }
    }

    /// Stops one unit. Its session is interrupted and any late answer is dropped.
    /// A unit that has already ended keeps its result.
    pub fn cancel(&mut self, ordinal: u32) -> Notice {
        if !matches!(self.sched.phase(ordinal), Some(Phase::Ended(_))) {
            if let Some(session) = self.sched.cancel(ordinal) {
                self.drop_session(&session);
            }
            self.accepted.remove(&ordinal);
        }
        self.notice(ordinal)
    }

    /// Stops every unit that has not ended.
    pub fn cancel_all(&mut self) {
        for session in self.sched.cancel_all() {
            self.drop_session(&session);
        }
        self.accepted.clear();
    }

    /// Sends an ended unit back to the queue as a new attempt.
    pub fn retry(&mut self, ordinal: u32) -> bool {
        if !self.sched.retry(ordinal) {
            return false;
        }
        self.accepted.remove(&ordinal);
        self.issues.remove(&ordinal);
        true
    }

    /// Removes a unit from the result: it will use its automatic draft.
    pub fn exclude(&mut self, ordinal: u32) -> Notice {
        if let Some(session) = self.sched.exclude(ordinal) {
            self.drop_session(&session);
        }
        self.accepted.remove(&ordinal);
        self.notice(ordinal)
    }

    fn drop_session(&mut self, session: &str) {
        if self.sessions.remove(session).is_some() {
            self.provider.interrupt(session);
        }
    }

    /// Answers the sample gate. The other units start only after `UseStyle`.
    pub fn decide_sample(&mut self, decision: SampleDecision) -> Result<Vec<Notice>, String> {
        let Gate::Sample(sample) = self.gate else {
            return Err("No sample is waiting for a decision".into());
        };
        let ended = matches!(self.sched.phase(sample), Some(Phase::Ended(_)));
        if !ended {
            return Err("The sample is still running".into());
        }
        match decision {
            SampleDecision::UseStyle => {
                let accepted = self
                    .accepted
                    .get(&sample)
                    .ok_or("The sample has no verified drawing to take a style from; revise it or keep automatic")?;
                self.style_tokens = style_tokens(&accepted.document);
                self.invalidate_packets();
                self.gate = Gate::Free;
                self.sched.release_all();
            }
            SampleDecision::Revise(text) => {
                let previous = std::mem::replace(&mut self.options.instructions, text);
                if let Err(message) = self.options.validate() {
                    self.options.instructions = previous;
                    return Err(message);
                }
                if !self.sched.retry(sample) {
                    return Err("The sample cannot be run again in its current state".into());
                }
                self.accepted.remove(&sample);
                self.issues.remove(&sample);
                self.invalidate_packets();
            }
            SampleDecision::KeepAutomatic => {
                self.cancel_all();
                self.gate = Gate::KeptAutomatic;
            }
        }
        Ok(vec![self.notice(sample)])
    }

    /// The status of one unit, or None for an unknown ordinal.
    pub fn status(&self, ordinal: u32) -> Option<Status> {
        let phase = self.sched.phase(ordinal)?;
        Some(match phase {
            Phase::Pending if self.sched.is_held(ordinal) => Status::Held,
            Phase::Pending => Status::Pending,
            Phase::Running {
                attempt, repair, ..
            } => Status::Running {
                attempt: *attempt,
                repair: *repair,
            },
            Phase::Ended(ending) => match ending {
                Ending::Verified => Status::Ai,
                Ending::Rejected => {
                    Status::Rejected(self.issues.get(&ordinal).cloned().unwrap_or_default())
                }
                Ending::TimedOut => Status::TimedOut,
                Ending::Failed(m) => Status::Failed(m.clone()),
                Ending::Cancelled => Status::Cancelled,
                Ending::Excluded => Status::Excluded,
            },
        })
    }

    /// Every unit's status, in ordinal order.
    pub fn statuses(&self) -> Vec<(u32, Status)> {
        self.sources
            .keys()
            .filter_map(|ord| self.status(*ord).map(|s| (*ord, s)))
            .collect()
    }

    fn notice(&self, ordinal: u32) -> Notice {
        Notice {
            ordinal,
            status: self.status(ordinal).unwrap_or(Status::Cancelled),
        }
    }

    /// The final choice for every unit, in ordinal order. Refuses until every unit has ended, so
    /// nothing is applied while a run could still deliver.
    pub fn final_choices(&self) -> Result<Vec<(u32, Choice<'_>)>, String> {
        if !self.sched.settled() {
            return Err("Some units are still running or waiting".into());
        }
        let mut out = Vec::with_capacity(self.sources.len());
        for (ordinal, source) in &self.sources {
            let automatic = &source.document;
            let choice = if self.gate == Gate::KeptAutomatic {
                Choice::Automatic(automatic, "Automatic was kept for every unit".into())
            } else {
                match self.status(*ordinal) {
                    Some(Status::Ai) => match self.accepted.get(ordinal) {
                        Some(accepted) => Choice::Ai(accepted),
                        None => Choice::Automatic(automatic, "No verified drawing".into()),
                    },
                    Some(Status::Rejected(issues)) => Choice::Automatic(
                        automatic,
                        issues
                            .iter()
                            .map(|i| i.message.clone())
                            .collect::<Vec<_>>()
                            .join("; "),
                    ),
                    Some(Status::TimedOut) => Choice::Automatic(automatic, "Timed out".into()),
                    Some(Status::Failed(m)) => Choice::Automatic(automatic, m),
                    Some(Status::Excluded) => {
                        Choice::Automatic(automatic, "Excluded by the person".into())
                    }
                    _ => Choice::Automatic(automatic, "Cancelled".into()),
                }
            };
            out.push((*ordinal, choice));
        }
        Ok(out)
    }
}

/// The text a unit carries, used only to pick a sample.
fn packet_texts(source: &UnitSource) -> Vec<String> {
    source
        .document
        .elements
        .iter()
        .filter(|e| !e.hidden)
        .flat_map(packet::texts)
        .collect()
}

/// The colours a sample uses, sorted and bounded. They become the style tokens for the others.
pub fn style_tokens(document: &Document) -> Vec<String> {
    let mut colours: BTreeSet<String> = BTreeSet::new();
    for element in &document.elements {
        for value in [
            Some(element.style.stroke.as_str()),
            Some(element.style.fill.as_str()),
            element.style.text_color.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if valid_color(value) && value.starts_with('#') {
                colours.insert(value.to_owned());
            }
        }
    }
    colours.into_iter().take(16).collect()
}
