//! Jobs: the AI runs and OpenCode chats working on this drawing. Each job holds a claim on its area
//! (see claims.rs), so several can work at once, and a job waits only while its area overlaps
//! another claim. Events reach a job by its session ID (see assist.rs). A finished job's result
//! is rebased onto the canvas as it is then, so edits made elsewhere while it worked are kept.
//! The canvas shows the drawing plus every running job's work; a person's edit may not touch what
//! a claim owns (see `claim_refusal`).
use super::assist::{PendingCommit, RunView};
use super::inspect::InspectFix;
use super::{AppState, Tool};
use crate::ai::{self, Scope};
use crate::canvas_api::geometry::element_bounds;
use crate::claims::{self, Area, ClaimState, Holder};
use crate::scene::{Document, Element, Patch, Stage};
use rune::{TextEdit, Tx};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a finished or failed job stays in the Jobs list.
pub const SETTLED_FOR: Duration = Duration::from_secs(8);
/// What the person is told when an edit would touch an area an AI job is working on.
pub const GUARD_MESSAGE: &str = "AI is working there — wait, or Pause, Take over or Stop the job.";
/// Jobs are drawn in these colours, each taking the colour of its claim number.
pub const PALETTE: [&str; 6] = [
    "#1971c2", "#2f9e44", "#e8590c", "#9c36b5", "#c2255c", "#0c8599",
];
pub const PALETTE_SIZE: usize = PALETTE.len();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobHolder {
    /// A request from the AI panel.
    Run,
    /// An OpenCode chat drawing in this window.
    Chat,
    /// A merge review's claim: it holds an area while the person decides, with no AI session.
    Merge,
}

#[derive(Clone, Debug, PartialEq)]
pub enum JobState {
    /// Waiting for the claims its area overlaps to finish. It has no session yet, or it is a
    /// follow-up waiting for its turn.
    Queued,
    Running,
    /// Finished and committed (`changed` says whether the drawing changed).
    Done {
        at: Instant,
        changed: bool,
    },
    Failed {
        at: Instant,
        message: String,
    },
}

/// One AI request or chat drawing, from its claim to its end.
pub struct Job {
    /// The claim this job holds while it is working; also its stable key in the UI.
    pub claim: u64,
    /// The OpenCode session (or the chat's draft) once it has one.
    pub session: Option<String>,
    pub holder: JobHolder,
    pub mode: ai::Mode,
    /// What the person asked, as typed.
    pub prompt: String,
    /// The model for this job. Empty means the saved default at submit time.
    pub model: String,
    /// The style an Ask AI request chose (its slug, Default included). None for every other job.
    pub style: Option<String>,
    /// The prompt shortened for a row or a canvas label.
    pub label: String,
    pub area: Area,
    /// The frozen document the job was built from; None while queued.
    pub base: Option<Document>,
    /// What the job has drawn so far, shown on the canvas until it commits.
    pub run: RunView,
    /// The job's latest cumulative preview, when it sent one after its last strokes.
    pub preview_patch: Option<Patch>,
    /// When the job started running; None while queued.
    pub started: Option<Instant>,
    pub state: JobState,
    /// Index into the claim palette; see `colour`.
    pub colour_index: usize,
    /// The last progress line the job sent.
    pub progress: String,
    /// Set only for an inspector "Ask AI to fix" job: the finding identity
    /// and target it repairs, and the explicit edit allowlist (the affected
    /// editable elements plus disclosed dependents). The job's claim may own
    /// more than this (everything inside its area rectangle); editing is
    /// confined to the allowlist, enforced at start and again at commit.
    pub inspect_fix: Option<InspectFix>,
}

impl Job {
    pub(super) fn new(
        claim: u64,
        holder: JobHolder,
        mode: ai::Mode,
        prompt: String,
        area: Area,
    ) -> Self {
        let label = match holder {
            JobHolder::Run => label_for(&prompt),
            JobHolder::Chat => crate::agents::Agent::chat_label(None),
            JobHolder::Merge => String::new(),
        };
        Self {
            claim,
            session: None,
            holder,
            mode,
            prompt,
            model: String::new(),
            style: None,
            label,
            area,
            base: None,
            run: RunView::default(),
            preview_patch: None,
            started: None,
            state: JobState::Queued,
            colour_index: claim as usize % PALETTE_SIZE,
            progress: String::new(),
            inspect_fix: None,
        }
    }

    /// Queued or running: still holds, or waits for, its claim.
    pub fn working(&self) -> bool {
        matches!(self.state, JobState::Queued | JobState::Running)
    }

    pub fn running(&self) -> bool {
        self.state == JobState::Running
    }

    /// Finished or failed: waiting to be dismissed.
    pub fn settled(&self) -> bool {
        matches!(self.state, JobState::Done { .. } | JobState::Failed { .. })
    }

    /// The word the panel and the canvas use for what the job does.
    pub fn mode_name(&self) -> &'static str {
        match self.holder {
            JobHolder::Chat => "Chat",
            JobHolder::Merge => "Merge",
            JobHolder::Run => match self.mode {
                ai::Mode::Draw => "Draw",
                ai::Mode::Annotate => "Annotate",
                ai::Mode::Diagram => "Diagram",
                ai::Mode::Tidy => "Tidy",
            },
        }
    }

    /// The job's colour as a hex string.
    pub fn hex(&self) -> &'static str {
        PALETTE[self.colour_index]
    }

    /// How long the job has been running; None while it is queued or settled.
    pub fn elapsed(&self) -> Option<Duration> {
        match self.state {
            JobState::Running => self.started.map(|started| started.elapsed()),
            _ => None,
        }
    }

    /// What the job is called in its caption: a merge's own label ("Merging Ana's copy"), else its mode.
    pub fn kind_name(&self) -> String {
        match self.holder {
            JobHolder::Merge => self.label.clone(),
            _ => self.mode_name().to_owned(),
        }
    }

    /// The label drawn on the canvas beside the job's frame.
    pub fn caption(&self) -> String {
        match &self.state {
            JobState::Queued => format!("Queued · {}", self.kind_name()),
            JobState::Running => {
                let secs = self.elapsed().unwrap_or_default().as_secs();
                format!("⟳ {} · {}:{:02}", self.kind_name(), secs / 60, secs % 60)
            }
            JobState::Done { .. } => format!("✓ {} · done", self.kind_name()),
            JobState::Failed { .. } => format!("✕ {} · failed", self.kind_name()),
        }
    }
}

/// The prompt shortened to one line of about forty characters, for a row or a label.
pub fn label_for(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return "AI request".to_owned();
    }
    let mut label: String = line.chars().take(40).collect();
    if line.chars().count() > 40 {
        label.push('…');
    }
    label
}

/// Sets what a job's request carries from the job itself. A fresh ask takes its per-ask model. Every request
/// names the job's style, a follow-up included: the follow-up reuses the job's own style, so its prompt repeats
/// the style line the session was started with. A follow-up keeps its session's model.
pub(super) fn carry_job_fields(
    request: &mut ai::Request,
    fresh: bool,
    model: String,
    style: Option<String>,
) {
    if fresh {
        request.model = model;
    }
    request.style = style;
}

/// The run's staged strokes and removals applied to a document.
pub(super) fn apply_run_view(document: &Document, run: &RunView) -> Document {
    let mut next = document.clone();
    let mut elements: Vec<Element> = next
        .elements
        .into_iter()
        .filter(|e| !run.removed.contains(&e.id))
        .collect();
    for staged in &run.staged {
        match elements.iter_mut().find(|e| e.id == staged.id) {
            Some(slot) => *slot = staged.clone(),
            None => elements.push(staged.clone()),
        }
    }
    next.elements = elements;
    next
}

/// The ids whose element differs between two documents: changed, added or removed.
pub(super) fn changed_ids(before: &Document, after: &Document) -> Vec<String> {
    let old: HashMap<&str, &Element> = before.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut ids: Vec<String> = Vec::new();
    for e in &after.elements {
        if old.get(e.id.as_str()) != Some(&e) {
            ids.push(e.id.clone());
        }
    }
    for e in &before.elements {
        if !after.elements.iter().any(|n| n.id == e.id) {
            ids.push(e.id.clone());
        }
    }
    ids
}

impl AppState {
    /// Jobs that hold or wait for a claim.
    pub fn working_jobs(&self) -> usize {
        // A merge review's claim is not an AI job: the AI counts, spinners and refusals leave it out.
        self.jobs
            .iter()
            .filter(|j| j.working() && j.holder != JobHolder::Merge)
            .count()
    }

    /// Total working AI jobs across the local window and any connected Live Share room.
    pub fn room_working_jobs(&self) -> usize {
        self.working_jobs()
            + self
                .collab
                .remote_working_jobs()
                .iter()
                .filter(|j| !j.merge)
                .count()
    }

    pub fn job_by_claim(&self, claim: u64) -> Option<&Job> {
        self.jobs.iter().find(|j| j.claim == claim)
    }

    /// The job whose session (or chat draft) this is.
    pub fn job(&self, session: &str) -> Option<&Job> {
        self.jobs
            .iter()
            .find(|j| j.session.as_deref() == Some(session))
    }

    /// The newest job that is still working, if any.
    pub fn newest_working(&self) -> Option<u64> {
        self.jobs
            .iter()
            .rev()
            .find(|j| j.working())
            .map(|j| j.claim)
    }

    /// The running job with this session, by its position in `jobs`.
    pub(super) fn running_index(&self, session: &str) -> Option<usize> {
        self.jobs
            .iter()
            .position(|j| j.running() && j.session.as_deref() == Some(session))
    }

    fn index_of(&self, claim: u64) -> Option<usize> {
        self.jobs.iter().position(|j| j.claim == claim)
    }

    /// Whether a chat is drawing in this window now.
    #[cfg(test)]
    pub fn live_drawing(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| j.holder == JobHolder::Chat && j.working())
    }

    /// Whether the job is paused, by the person or by the AI's own wait.
    pub fn job_paused(&self, claim: u64) -> bool {
        match (self.job_by_claim(claim), &self.client) {
            (Some(job), Some(client)) => job
                .session
                .as_deref()
                .is_some_and(|id| client.is_paused(id)),
            _ => false,
        }
    }

    /// The scope a job's session may change; chats have none in the client.
    fn scope_of(&self, session: Option<&str>) -> Scope {
        match (session, &self.client) {
            (Some(id), Some(client)) => client.scope(id),
            _ => Scope::default(),
        }
    }

    /// The area an AI request claims: the marked region, else the selection's padded box, else
    /// the whole drawing. Selected elements another claim owns are left out.
    pub(super) fn area_for_ai(&self) -> Area {
        if let Some(rect) = self.region_for_ai() {
            return Area::Region(rect);
        }
        let free: Vec<String> = self
            .selected
            .iter()
            .filter(|id| self.claims.blocking_ids(std::slice::from_ref(id)).is_none())
            .cloned()
            .collect();
        if !free.is_empty()
            && let Some(area) = claims::padded_selection(&self.store.document, &free)
        {
            return area;
        }
        Area::Whole
    }

    /// The request for a job's area: what it may see and change, frozen now.
    pub(super) fn request_for_area(
        &self,
        area: &Area,
        mode: ai::Mode,
        text: String,
    ) -> ai::Request {
        let doc = if self.merge.is_some() {
            self.drawn_document()
        } else {
            &self.store.document
        };
        let selection: Vec<String> = match area {
            Area::Whole => Vec::new(),
            Area::Region(_) | Area::Scene { .. } => {
                let mut ids: Vec<String> = claims::owned_ids(doc, area).into_iter().collect();
                ids.sort();
                ids
            }
            Area::Elements { ids, .. } => ids
                .iter()
                .filter(|id| doc.elements.iter().any(|e| &e.id == *id))
                .cloned()
                .collect(),
        };
        ai::Request {
            document: doc.clone(),
            revision: self.store.revision,
            selection,
            region: area.rect(),
            pointer: self.cursor_world(),
            window: self.canvas_size,
            dark: self.dark.get(),
            text,
            mode,
            model: String::new(),
            style: None,
            assets: Some(self.assets.folder().to_path_buf()),
        }
    }

    /// Takes a claim for a new job and starts it, or queues it behind the claims it overlaps.
    /// Returns the claim's ID.
    pub(super) fn queue_job(
        &mut self,
        mode: ai::Mode,
        text: String,
        area: Area,
        model: String,
        inspect_fix: Option<InspectFix>,
        style: Option<String>,
    ) -> Option<u64> {
        if let Some(message) = self.collab.read_only_refusal() {
            self.error = Some(message);
            return None;
        }
        let claim = self
            .claims
            .request(
                &self.store.document,
                Holder::Run {
                    session: String::new(),
                },
                area.clone(),
                &label_for(&text),
                true,
            )
            .ok()?;
        let running = self
            .claims
            .get(claim)
            .is_some_and(|c| c.state == ClaimState::Running);
        let mut job = Job::new(claim, JobHolder::Run, mode, text, area.clone());
        let label = job.label.clone();
        job.model = model;
        job.style = style;
        job.inspect_fix = inspect_fix;
        job.state = JobState::Queued;
        self.jobs.push(job);
        self.begin_or_queue_job(claim, mode, label, area, running);
        Some(claim)
    }

    /// Takes the claim of a merge review and queues it as an AI request is queued: the review's area is
    /// held in the room too, and its job waits behind the claims it overlaps. None: the window refused it.
    pub(super) fn queue_merge_claim(&mut self, name: &str, area: Area) -> Option<u64> {
        if let Some(message) = self.collab.read_only_refusal() {
            self.error = Some(message);
            return None;
        }
        let label = format!("Merging {name}");
        let claim = self
            .claims
            .request(
                &self.store.document,
                Holder::Merge {
                    name: name.to_owned(),
                },
                area.clone(),
                &label,
                true,
            )
            .ok()?;
        let running = self
            .claims
            .get(claim)
            .is_some_and(|c| c.state == ClaimState::Running);
        let mut job = Job::new(
            claim,
            JobHolder::Merge,
            ai::Mode::Draw,
            String::new(),
            area.clone(),
        );
        job.label = label.clone();
        job.state = JobState::Queued;
        self.jobs.push(job);
        self.begin_or_queue_job(claim, ai::Mode::Draw, label, area, running);
        Some(claim)
    }

    fn begin_or_queue_job(
        &mut self,
        claim: u64,
        mode: ai::Mode,
        label: String,
        area: Area,
        running: bool,
    ) {
        if self.is_collab_active() {
            let merge = self
                .job_by_claim(claim)
                .is_some_and(|j| j.holder == JobHolder::Merge);
            self.collab_register_local_job(claim, mode, label, area, merge);
            if self.is_collab_host() && running {
                self.start_job(claim);
            } else {
                self.status = if self.is_collab_guest() {
                    "Requesting AI slot from host…".into()
                } else {
                    "Queued: it waits for the AI job its area overlaps".into()
                };
            }
        } else if running {
            self.start_job(claim);
        } else {
            self.status = "Queued: it waits for the AI job its area overlaps".into();
        }
    }

    /// Starts a queued or new job: a new session, or a follow-up of its earlier one, on a canvas
    /// frozen now. A failure ends the job as failed.
    pub(super) fn start_job(&mut self, claim: u64) {
        let Some(index) = self.index_of(claim) else {
            return;
        };
        if self.jobs[index].holder == JobHolder::Merge {
            // A merge review has no AI session: it runs as soon as its claim does.
            let job = &mut self.jobs[index];
            job.state = JobState::Running;
            job.started = Some(Instant::now());
            job.progress = "Reviewing the merge".into();
            return;
        }
        let job = &self.jobs[index];
        let (mode, text, area, session, model, inspect_fix, style) = (
            job.mode,
            job.prompt.clone(),
            job.area.clone(),
            job.session.clone(),
            job.model.clone(),
            job.inspect_fix.clone(),
            job.style.clone(),
        );
        // An inspector repair is revalidated when its job actually starts:
        // a job that queued behind another claim may start against a drawing
        // where the finding is gone or its elements are no longer editable.
        // A stale job ends failed here and changes nothing.
        if let Some(tag) = &inspect_fix
            && let Err(reason) = self.revalidate_inspect_fix_start(tag, claim)
        {
            self.end_job(
                claim,
                JobState::Failed {
                    at: Instant::now(),
                    message: reason,
                },
            );
            return;
        }
        let mut request = self.request_for_area(&area, mode, text);
        if let Some(tag) = &inspect_fix {
            // The session scope is built from the request selection: for a
            // repair that is the explicit allowlist, not the broader set the
            // claim owns inside the area rectangle.
            request.selection = tag.allowlist.clone();
        }
        carry_job_fields(&mut request, session.is_none(), model, style);
        let base = request.document.clone();
        let started = match (&self.client, &session) {
            (None, _) => {
                Err("AI is offline. Check the MCP port and OpenCode installation.".to_owned())
            }
            (Some(client), None) => client.submit(request, self.tx.clone(), self.waker.clone()),
            (Some(client), Some(id)) => client
                .follow_up(id, request, self.tx.clone(), self.waker.clone())
                .map(|()| id.clone()),
        };
        match started {
            Ok(id) => {
                self.claims.attach(
                    claim,
                    Holder::Run {
                        session: id.clone(),
                    },
                );
                let job = &mut self.jobs[index];
                job.session = Some(id.clone());
                job.base = Some(base);
                job.state = JobState::Running;
                job.started = Some(Instant::now());
                job.run = RunView::default();
                job.preview_patch = None;
                job.progress = "Working…".into();
                self.ai_panel.last = Some((id, mode));
                self.error = None;
                self.preview_revision = None;
            }
            Err(message) => {
                self.error = Some(message.clone());
                self.end_job(
                    claim,
                    JobState::Failed {
                        at: Instant::now(),
                        message,
                    },
                );
            }
        }
    }

    /// Ends a job's claim: the job keeps its listing in `state`, and the queued claims that no
    /// longer overlap a running one start.
    pub(super) fn end_job(&mut self, claim: u64, state: JobState) {
        if matches!(state, JobState::Failed { .. }) {
            self.collab_cancel_local_job(claim);
        }
        let promoted = self.claims.release(claim);
        let inspect_fix = self
            .jobs
            .iter()
            .find(|j| j.claim == claim)
            .and_then(|j| j.inspect_fix.clone());
        if let Some(job) = self.jobs.iter_mut().find(|j| j.claim == claim) {
            job.state = state.clone();
            job.base = None;
            job.run = RunView::default();
            job.preview_patch = None;
        }
        for next in promoted {
            self.start_job(next);
        }
        self.clear_stale_guard_warning();
        self.settle_preview();
        self.reclaim_merge();
        // An inspector repair reports against its finding, not merely that
        // a job ended: resolved, still present, no change, or failed.
        if let Some(tag) = inspect_fix {
            self.report_inspect_fix(&tag, &state);
        }
    }

    /// The guard's warning was about a claim; once no claim is held it no longer applies.
    fn clear_stale_guard_warning(&mut self) {
        if self.claims.iter().next().is_none() && self.error.as_deref() == Some(GUARD_MESSAGE) {
            self.error = None;
        }
    }

    /// Removes a job from the list at once, releasing its claim and starting what it held back.
    pub(super) fn remove_job(&mut self, index: usize) {
        let job = self.jobs.remove(index);
        let promoted = self.claims.release(job.claim);
        for next in promoted {
            self.start_job(next);
        }
        self.clear_stale_guard_warning();
        self.settle_preview();
    }

    /// Shows the drawing with the jobs' work as it is now, unless a gesture is going.
    pub(super) fn settle_preview(&mut self) {
        if self.gesture.is_none() {
            self.rebuild_preview();
        } else {
            self.preview_revision = None;
        }
    }

    /// Submits the prompt as a job. Never refuses because other jobs run: it waits only when its
    /// area overlaps one of them. The mode is guessed from the prompt text.
    pub fn submit_prompt(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() {
            return;
        }
        let mode = ai::Mode::guess(&self.prompt.text);
        if self.client.is_none() {
            self.error =
                Some("AI is offline. Check the MCP port and OpenCode installation.".into());
            return;
        }
        let text = self.prompt.text.trim().to_owned();
        if text.is_empty() {
            self.error = Some("Enter a prompt first".into());
            return;
        }
        let area = self.area_for_ai();
        let model = self.ai_panel.ask_model.trim().to_owned();
        // An ask always names its style, so the agent knows which one applies: the one picked, else the default.
        let style = self
            .ai_panel
            .ask_style
            .clone()
            .unwrap_or_else(crate::styles::default_slug);
        // A style not compiled since its last edit is never sent: the prompt stays and says what to do.
        if let Some(message) = self.ask_style_block(&style) {
            self.error = Some(message);
            return;
        }
        if self
            .queue_job(mode, text, area, model, None, Some(style))
            .is_some()
        {
            // The request owns what it was about: the selection does not outlive it.
            self.selected.clear();
            self.prompt = TextEdit::new("");
            self.prompt.focused = false;
            self.ai_panel.follow_up.focused = false;
            self.clear_region();
            self.error = None;
            self.close_ai_panel();
            tx.wake_after(Duration::from_millis(100));
        }
    }

    /// Whether the follow-up field under the panel has a successful request to continue.
    /// A failed request gets no follow-up: there is nothing to continue, and Run is the way back.
    pub fn can_follow_up(&self) -> bool {
        self.ai_panel
            .last
            .as_ref()
            .and_then(|(session, _)| self.job(session))
            .is_some_and(|job| matches!(job.state, JobState::Done { .. }))
    }

    /// Continues the last request with the follow-up field's text, re-claiming its area.
    pub fn send_follow_up(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() {
            return;
        }
        if let Some(message) = self.collab.read_only_refusal() {
            self.error = Some(message);
            return;
        }
        let text = self.ai_panel.follow_up.text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some((session, _)) = self.ai_panel.last.clone() else {
            self.error = Some("Start a request before following up.".into());
            return;
        };
        let Some(index) = self.jobs.iter().position(|j| {
            j.holder == JobHolder::Run && j.session.as_deref() == Some(session.as_str())
        }) else {
            self.error = Some("That request can no longer be continued; start a new one.".into());
            return;
        };
        if self.jobs[index].working() {
            self.error = Some("That request is still working; follow up when it is done.".into());
            return;
        }
        let area = self.jobs[index].area.clone();
        let mode = self.jobs[index].mode;
        // The follow-up is the same job's request: it keeps the style the job was asked with, explicitly.
        let style = self.jobs[index].style.clone();
        let label = label_for(&text);
        let Ok(claim) = self.claims.request(
            &self.store.document,
            Holder::Run {
                session: session.clone(),
            },
            area.clone(),
            &label,
            true,
        ) else {
            return;
        };
        let running = self
            .claims
            .get(claim)
            .is_some_and(|c| c.state == ClaimState::Running);
        self.ai_panel.follow_up = TextEdit::new("");
        self.ai_panel.follow_up.focused = false;
        let job = &mut self.jobs[index];
        job.claim = claim;
        job.mode = mode;
        job.style = style;
        job.area = area.clone();
        // A follow-up is a new, ordinary request reusing this job slot: it
        // does not inherit the inspector repair's identity or allowlist.
        job.inspect_fix = None;
        job.prompt = text;
        job.label = label.clone();
        job.holder = JobHolder::Run;
        job.state = JobState::Queued;
        job.base = None;
        job.started = None;
        job.run = RunView::default();
        job.preview_patch = None;
        job.colour_index = claim as usize % PALETTE_SIZE;
        self.error = None;
        self.begin_or_queue_job(claim, mode, label, area, running);
        self.close_ai_panel();
        tx.wake_after(Duration::from_millis(100));
    }

    /// Pauses a running AI job. Chats cannot be paused; they are taken over or stopped.
    pub fn pause_job(&mut self, claim: u64) {
        if let (Some(job), Some(client)) = (self.job_by_claim(claim), &self.client)
            && job.holder == JobHolder::Run
            && let Some(id) = job.session.as_deref()
        {
            client.pause(id);
        }
    }

    pub fn resume_job(&mut self, claim: u64) {
        if let (Some(job), Some(client)) = (self.job_by_claim(claim), &self.client)
            && job.holder == JobHolder::Run
            && let Some(id) = job.session.as_deref()
        {
            client.resume(id);
        }
    }

    /// The person takes the pen: the AI stops, and what it has drawn is committed as one step
    /// through the usual Finished event. A chat is stopped instead.
    pub fn take_over_job(&mut self, claim: u64) {
        let Some(job) = self.job_by_claim(claim) else {
            return;
        };
        if job.holder == JobHolder::Chat {
            self.stop_job(claim);
            return;
        }
        let (Some(session), Some(client)) = (job.session.clone(), &self.client) else {
            return;
        };
        if client.finish_now(&session) {
            self.tool = Tool::Pen;
            self.status = "Keeping what is drawn…".into();
        }
    }

    /// Stops a job and discards what it has drawn. A queued job just leaves the queue.
    pub fn stop_job(&mut self, claim: u64) {
        // A merge's claim is its review: stopping it here is Cancel. The review gives its claim up first,
        // so cancelling does not come back here.
        if let Some(review) = self.merge.as_mut()
            && review.claim == Some(claim)
        {
            review.claim = None;
            self.cancel_merge();
        }
        // An AI job on a merge box: when it is stopped, the box is no longer with an AI job.
        let box_job = self
            .merge
            .as_mut()
            .and_then(|r| r.jobs.remove(&claim))
            .is_some();
        let Some(index) = self.index_of(claim) else {
            return;
        };
        let job = &self.jobs[index];
        match job.holder {
            JobHolder::Merge => {}
            JobHolder::Chat => {
                if let Some(live) = &self.live {
                    live.end("Stopped in this window");
                }
            }
            JobHolder::Run => {
                if job.running()
                    && let (Some(session), Some(client)) = (&job.session, &self.client)
                {
                    client.cancel(session);
                }
            }
        }
        let was_working = job.working();
        self.collab_cancel_local_job(claim);
        self.remove_job(index);
        if was_working {
            self.status = "AI stopped".into();
        }
        if box_job {
            self.reclaim_merge();
        }
    }

    /// Removes a finished or failed job from the Jobs list.
    pub fn dismiss_job(&mut self, claim: u64) {
        if let Some(index) = self.index_of(claim)
            && self.jobs[index].settled()
        {
            self.jobs.remove(index);
        }
    }

    /// Stops every job that is working (a document is being closed or replaced).
    pub fn cancel_ai(&mut self) {
        while let Some(claim) = self.newest_working() {
            self.stop_job(claim);
        }
    }

    /// Shift+Esc: stops the newest working job.
    pub fn stop_newest_job(&mut self) {
        if let Some(claim) = self.newest_working() {
            self.stop_job(claim);
        }
    }

    /// Drops finished and failed jobs once they have been listed long enough. Returns whether any
    /// went.
    pub(super) fn expire_settled_jobs(&mut self, now: Instant) -> bool {
        let before = self.jobs.len();
        self.jobs.retain(|j| match &j.state {
            JobState::Done { at, .. } | JobState::Failed { at, .. } => {
                now.saturating_duration_since(*at) < SETTLED_FOR
            }
            _ => true,
        });
        before != self.jobs.len()
    }

    /// The canvas shows the drawing with every running job's work on it. Jobs' areas are disjoint,
    /// so their work composes; each is applied in the order the jobs started.
    pub(super) fn rebuild_preview(&mut self) {
        // An Automation proposal owns the shown preview until it is applied or
        // discarded; job previews must not overwrite it (see automation.rs).
        if let Some(preview) = self.automation.proposal.as_ref().map(|p| p.preview.clone()) {
            self.preview_revision = Some(self.store.revision);
            if self.preview.is_none() {
                self.preview = Some(preview);
            }
            return;
        }
        // A merge under review owns the shown preview until Apply or Cancel (see merge.rs).
        // If an on-demand AI merge job is running on a hunk, overlay its staged strokes onto the review document.
        if let Some(review) = self.merge.as_ref() {
            self.preview_revision = Some(self.store.revision);
            if review.edit.is_some() {
                return;
            }
            let mut document = super::merge::review_document(review, &self.store.document);
            document.viewport = self.store.document.viewport.clone();
            for job in self
                .jobs
                .iter()
                .filter(|j| j.running() && review.jobs.contains_key(&j.claim))
            {
                match &job.preview_patch {
                    Some(patch) => {
                        let scope = self.scope_of(job.session.as_deref());
                        if let Ok(next) = scope.apply(&document, patch) {
                            document = next;
                        }
                    }
                    None => document = apply_run_view(&document, &job.run),
                }
            }
            self.preview = Some(document);
            return;
        }
        self.preview_revision = Some(self.store.revision);
        let mut running: Vec<usize> = (0..self.jobs.len())
            .filter(|&i| self.jobs[i].running())
            .collect();
        running.sort_by_key(|&i| self.jobs[i].started);
        let remote_jobs = self.collab.remote_working_jobs();
        let has_remote_work = remote_jobs
            .iter()
            .any(|j| !j.preview_elements.is_empty() || !j.preview_removed.is_empty());
        let has_work = running.iter().any(|&i| {
            let job = &self.jobs[i];
            job.preview_patch.is_some() || !job.run.staged.is_empty() || !job.run.removed.is_empty()
        }) || has_remote_work;
        if !has_work {
            self.preview = None;
            return;
        }
        let mut document = self.store.document.clone();
        for i in running {
            let job = &self.jobs[i];
            match &job.preview_patch {
                Some(patch) => {
                    let scope = self.scope_of(job.session.as_deref());
                    let scope = match &job.inspect_fix {
                        Some(tag) => scope.restricted_to(&tag.allowlist),
                        None => scope,
                    };
                    if let Ok(next) = scope.apply(&document, patch) {
                        document = next;
                    }
                }
                None => document = apply_run_view(&document, &job.run),
            }
        }
        for remote in remote_jobs {
            if !remote.preview_elements.is_empty() || !remote.preview_removed.is_empty() {
                let run = RunView {
                    staged: remote.preview_elements.clone(),
                    removed: remote.preview_removed.clone(),
                    ..RunView::default()
                };
                document = apply_run_view(&document, &run);
            }
        }
        self.preview = Some(document);
    }

    /// Rebuilds the shown preview when a job's work or the store changed. Not during a gesture.
    pub(super) fn refresh_run_preview(&mut self) {
        if self.gesture.is_some() || self.preview_revision == Some(self.store.revision) {
            return;
        }
        self.rebuild_preview();
    }

    /// Whether an edit would change or add something an AI job owns or is working on, or a workspace lease
    /// holds (workspace_leases.rs). Returns the message to show, or None when the edit may go ahead. A
    /// whole-drawing claim refuses any change; a region claim refuses elements it owns and anything that lands
    /// inside its rect.
    pub(crate) fn claim_refusal(&self, before: &Document, after: &Document) -> Option<String> {
        self.claims.iter().next()?;
        let changed = changed_ids(before, after);
        let whole = self.claims.iter().find(|c| c.area.rect().is_none());
        let meta_changed = before.meta != after.meta;
        if let Some(claim) = whole
            && (meta_changed || !changed.is_empty())
        {
            return Some(super::workspace_leases::message_for(claim));
        }
        if let Some(claim) = self.claims.blocking_ids(&changed) {
            return Some(super::workspace_leases::message_for(claim));
        }
        for e in after.elements.iter().filter(|e| changed.contains(&e.id)) {
            let [x, y, w, h] = element_bounds(after, e);
            if let Some(claim) = self.claims.blocking_rect([x, y, x + w, y + h]) {
                return Some(super::workspace_leases::message_for(claim));
            }
        }
        None
    }

    /// The message for a gesture that would edit, starting at `point` inside a claim; None when nothing claims it.
    pub(crate) fn claim_message_at(&self, point: crate::geometry::Point) -> Option<String> {
        self.claims
            .blocking_point(point)
            .map(super::workspace_leases::message_for)
    }

    /// Takes what an AI job owns out of the selection: the person may not select it.
    pub(crate) fn drop_claimed_selection(&mut self) {
        let claims = &self.claims;
        self.selected
            .retain(|id| claims.blocking_ids(std::slice::from_ref(id)).is_none());
    }

    /// Accepts one AI chunk of a running job: its staged elements and removals, shown at once.
    pub(super) fn stage_strokes(
        &mut self,
        index: usize,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
        stage: Option<Stage>,
    ) {
        let job = &mut self.jobs[index];
        let run = &mut job.run;
        if let Some(stage) = stage {
            run.stage = Some(stage);
        }
        for id in removed_ids {
            let before = run.staged.len();
            run.staged.retain(|e| e.id != id);
            if run.staged.len() == before {
                run.removed.push(id);
            }
        }
        for element in elements {
            match run.staged.iter_mut().find(|e| e.id == element.id) {
                Some(slot) => *slot = element,
                None => run.staged.push(element),
            }
        }
        job.preview_patch = None;
        self.preview_revision = None;
        if self.gesture.is_none() {
            self.rebuild_preview();
        }
    }

    /// A job's run finished: its result commits once no gesture is going.
    pub(super) fn finish_job(&mut self, index: usize, patch: Option<Patch>) {
        let job = &mut self.jobs[index];
        let claim = job.claim;
        let session = job.session.clone().unwrap_or_default();
        let base = job.base.take();
        job.run = RunView::default();
        job.preview_patch = None;
        self.ai_panel.follow_up.focused = self.ai_panel.open;
        self.preview_revision = None;
        let now = Instant::now();
        let Some(patch) = patch else {
            self.status = "No changes".into();
            let doc = self.store.document.clone();
            self.collab_finish_local_job(claim, &doc, &doc, true);
            self.end_job(
                claim,
                JobState::Done {
                    at: now,
                    changed: false,
                },
            );
            return;
        };
        let Some(base) = base else {
            self.status = "No changes".into();
            let message = "That request can no longer be applied; start a new one.".to_owned();
            self.error = Some(message.clone());
            let doc = self.store.document.clone();
            self.collab_finish_local_job(claim, &doc, &doc, false);
            self.end_job(claim, JobState::Failed { at: now, message });
            return;
        };
        let scope = self
            .client
            .as_ref()
            .map(|client| client.scope(&session))
            .unwrap_or_default();
        // Belt and braces at commit: an inspector repair's patch is checked
        // against its allowlist even if its session scope somehow widened.
        let scope = match &self.jobs[index].inspect_fix {
            Some(tag) => scope.restricted_to(&tag.allowlist),
            None => scope,
        };
        let pending = PendingCommit {
            claim,
            scope,
            base,
            patch,
        };
        if self.gesture.is_some() {
            // The person is drawing or moving: the result lands as soon as that ends.
            self.status = "Adding the AI result when your edit ends…".into();
            self.pending_commits.push(pending);
        } else {
            self.apply_run_commit(pending);
        }
    }

    /// Commits one finished run as one undo step, rebased onto the canvas as it is now.
    pub(super) fn apply_run_commit(&mut self, pending: PendingCommit) {
        let before = self.store.document.clone();
        let now = Instant::now();
        // A library-changing result commits only under the whole-drawing
        // claim this window granted the job (its registry entry and retained
        // area), not on the scope the run carries: a scoped run that somehow
        // produced a library patch is refused whole, and lands nothing.
        // A read-only window (view-only, or a Live Share session that ended) keeps its drawing, so a
        // result that started before the change is refused here too, as `commit` refuses an edit.
        let result =
            match self.collab.read_only_refusal().or_else(|| {
                self.library_claim_refusal(pending.claim, &pending.patch, &pending.base)
            }) {
                Some(message) => Err(message),
                None => match self.lease_refusal(&pending.patch) {
                    // A workspace lease granted after this job began holds part of its result's area.
                    Some(message) => Err(message),
                    None => {
                        pending
                            .scope
                            .commit_rebased(&mut self.store, &pending.base, &pending.patch)
                    }
                },
            };
        match result {
            Ok(changed) => {
                if changed {
                    self.changes = super::changes::between(&before, &self.store.document);
                    self.queue_save();
                    self.status = "AI result added".into();
                } else {
                    self.status = "No changes".into();
                }
                self.collab_finish_local_job(
                    pending.claim,
                    &before,
                    &self.store.document.clone(),
                    true,
                );
                self.end_job(pending.claim, JobState::Done { at: now, changed });
            }
            Err(message) => {
                self.status = "No changes".into();
                self.error = Some(message.clone());
                self.collab_finish_local_job(pending.claim, &before, &before, false);
                self.end_job(pending.claim, JobState::Failed { at: now, message });
            }
        }
    }

    /// A job failed: its claim is released and the error is shown.
    pub(super) fn fail_job(&mut self, index: usize, message: String) {
        let claim = self.jobs[index].claim;
        self.status = "AI unavailable".into();
        self.error = Some(message.clone());
        let doc = self.store.document.clone();
        self.collab_finish_local_job(claim, &doc, &doc, false);
        self.end_job(
            claim,
            JobState::Failed {
                at: Instant::now(),
                message,
            },
        );
    }

    /// Applies the results of runs that finished while a canvas gesture was going, once none is.
    pub(super) fn apply_pending_commits(&mut self) {
        if self.gesture.is_some() {
            return;
        }
        for pending in std::mem::take(&mut self.pending_commits) {
            self.apply_run_commit(pending);
        }
    }
}
