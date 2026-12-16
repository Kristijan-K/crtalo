//! Workspace leases in this window (docs/next/script-workspaces.md section 3.2, "visible in an open window").
//!
//! A headless workspace that locks a slice of a drawing holds a lease on it, recorded in the drawing's job folder
//! (canvas_api::headless::window_leases reads and releases them). While this window has that drawing open, it reads
//! the leases every `POLL` and mirrors each one that holds an area as a claim (claims.rs, `Holder::Headless`). That
//! is the claim an AI job takes, so the person's edits, the window's AI results and its chats are refused in the
//! area by the same checks, and the window shows the area with the workspace's name and how long the lease has.
//!
//! The person's Release (the AI panel's row) marks the lease released in its record and drops the claim. The
//! workspace is then refused at its next call and at its commit, and stays discardable (workspace.rs).
use super::AppState;
use super::jobs::GUARD_MESSAGE;
use crate::canvas_api::geometry::element_bounds;
use crate::claims::{Claim, Holder, touches};
use crate::scene::Patch;
use crate::service::window_leases::{self, WindowLease};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often the window reads the leases of the drawing it shows.
pub(crate) const POLL: Duration = Duration::from_secs(2);
/// How often the window looks again for the job folders of its file. A file's folders rarely change.
const FOLDERS_AGAIN: Duration = Duration::from_secs(30);
/// How old a read may be before a person's edit reads the leases again (a gesture asks for a fresh answer).
const FRESH: Duration = Duration::from_millis(250);
/// The colour a lease's frame and label are drawn in: apart from the palette the AI jobs take.
pub const LEASE_COLOUR: &str = "#5f3dc4";

/// What the window knows about the workspace leases of the drawing it shows.
pub struct WorkspaceLeases {
    /// The folder the service keeps drawings in, which the leases are read from: the service's default.
    pub root: PathBuf,
    /// The drawing file the leases were read for.
    pub document: Option<PathBuf>,
    /// The job folders of that file, found by `folders_of` and kept until `FOLDERS_AGAIN`.
    pub folders: Vec<PathBuf>,
    pub folders_checked: Option<Instant>,
    pub checked: Option<Instant>,
    /// The leases this window shows and honours, oldest first. Each one also holds a claim.
    pub shown: Vec<WindowLease>,
}

impl WorkspaceLeases {
    /// The window's view, reading the service's default folder.
    pub fn new() -> Self {
        Self::in_root(crate::paths::jobs_dir())
    }

    /// The view over a service folder of another place (tests use their own).
    pub fn in_root(root: PathBuf) -> Self {
        Self {
            root,
            document: None,
            folders: Vec::new(),
            folders_checked: None,
            checked: None,
            shown: Vec::new(),
        }
    }
}

impl Default for WorkspaceLeases {
    fn default() -> Self {
        Self::new()
    }
}

/// The workspace a claim belongs to, when a lease holds it.
pub(super) fn held_by(claim: &Claim) -> Option<&str> {
    match &claim.holder {
        Holder::Headless { job } => Some(job.as_str()),
        _ => None,
    }
}

/// What the person or an AI result is told when a claim refuses a change: a lease names its workspace,
/// a remote AI names its peer, and a local AI job keeps its own words.
pub(super) fn message_for(claim: &Claim) -> String {
    match &claim.holder {
        Holder::Headless { job } => format!(
            "Workspace {} holds this area: a headless script is working there. Wait for it to commit, be discarded or expire, or Release its lease in the AI panel.",
            window_leases::short_id(job)
        ),
        Holder::RemoteAi {
            peer_name,
            merge: true,
            ..
        } => format!("{peer_name} is merging a copy there — wait for it to finish."),
        Holder::RemoteAi { peer_name, .. } => {
            format!("{peer_name}'s AI is working there — wait for it to finish.")
        }
        Holder::Merge { name } => {
            format!("Merging {name} is working there — finish or cancel the merge first.")
        }
        Holder::Run { .. } | Holder::Chat { .. } => GUARD_MESSAGE.to_owned(),
    }
}

/// How long until a lease expires, in words for its frame and its row.
pub fn expiry_text(expires_at: u64, now: u64) -> String {
    let left = expires_at.saturating_sub(now);
    if left < 60 {
        "expires in under a minute".into()
    } else {
        format!("expires in {} min", left.div_ceil(60))
    }
}

impl AppState {
    /// Reads the workspace leases of the open drawing when they are due, and brings the window's claims in line
    /// with them. Returns how long to wait before looking again, while a drawing is open.
    pub(super) fn tick_workspace_leases(&mut self, now: Instant) -> Option<Duration> {
        let Some(path) = self.file.clone() else {
            self.forget_workspace_leases();
            return None;
        };
        let due = self
            .workspace_leases
            .checked
            .is_none_or(|at| now.saturating_duration_since(at) >= POLL)
            || self.workspace_leases.document.as_ref() != Some(&path);
        if due {
            self.read_workspace_leases(path, now);
        }
        let wait = self.workspace_leases.checked.map_or(POLL, |at| {
            POLL.saturating_sub(now.saturating_duration_since(at))
        });
        Some(wait.max(Duration::from_millis(100)))
    }

    /// Reads the leases now, unless the last read was a moment ago: a person's edit that might change a leased
    /// area checks against what the drawing holds at that moment, not against a read up to `POLL` old.
    pub(super) fn refresh_workspace_leases(&mut self) {
        let Some(path) = self.file.clone() else {
            return;
        };
        let fresh = self
            .workspace_leases
            .checked
            .is_some_and(|at| at.elapsed() < FRESH)
            && self.workspace_leases.document.as_ref() == Some(&path);
        if !fresh {
            self.read_workspace_leases(path, Instant::now());
        }
    }

    fn read_workspace_leases(&mut self, path: PathBuf, now: Instant) {
        if self.workspace_leases.document.as_ref() != Some(&path) {
            // Another file: the claims of the last one go, and its folders are looked for again.
            self.forget_workspace_leases();
            self.workspace_leases.document = Some(path.clone());
        }
        self.workspace_leases.checked = Some(now);
        let folders_due = self
            .workspace_leases
            .folders_checked
            .is_none_or(|at| now.saturating_duration_since(at) >= FOLDERS_AGAIN);
        if folders_due {
            self.workspace_leases.folders =
                window_leases::folders_of(&self.workspace_leases.root, &path);
            self.workspace_leases.folders_checked = Some(now);
        }
        let held =
            window_leases::held_in(&self.workspace_leases.folders, window_leases::unix_now());
        self.apply_workspace_leases(held);
    }

    /// Makes the claims match `held`: a claim for each lease that holds an area, and none for any other. A lease
    /// whose area changed is taken again. Queued AI jobs that the released claims held back start.
    pub(super) fn apply_workspace_leases(&mut self, held: Vec<WindowLease>) {
        let mut promoted = Vec::new();
        let stale: Vec<u64> = self
            .claims
            .iter()
            .filter(|claim| {
                held_by(claim).is_some_and(|workspace| {
                    !held
                        .iter()
                        .any(|lease| lease.workspace == workspace && lease.area == claim.area)
                })
            })
            .map(|claim| claim.id)
            .collect();
        for id in stale {
            promoted.extend(self.claims.release(id));
        }
        for lease in &held {
            let taken = self
                .claims
                .iter()
                .any(|claim| held_by(claim) == Some(lease.workspace.as_str()));
            if taken {
                continue;
            }
            // Queued, not refused: the service granted the lease, and an AI job the window already started may
            // still be working in its area. Either way the claim refuses the person's edits there at once.
            let _ = self.claims.request(
                &self.store.document,
                Holder::Headless {
                    job: lease.workspace.clone(),
                },
                lease.area.clone(),
                &lease.label(),
                true,
            );
        }
        self.workspace_leases.shown = held;
        for next in promoted {
            self.start_job(next);
        }
    }

    /// Drops every lease claim and forgets the file's folders: the file was closed or replaced.
    pub(super) fn forget_workspace_leases(&mut self) {
        let ids: Vec<u64> = self
            .claims
            .iter()
            .filter(|claim| held_by(claim).is_some())
            .map(|claim| claim.id)
            .collect();
        let mut promoted = Vec::new();
        for id in ids {
            promoted.extend(self.claims.release(id));
        }
        self.workspace_leases.shown.clear();
        self.workspace_leases.document = None;
        self.workspace_leases.folders.clear();
        self.workspace_leases.folders_checked = None;
        self.workspace_leases.checked = None;
        for next in promoted {
            self.start_job(next);
        }
    }

    /// The person's Release of a leased workspace: the lease stops holding its area in the drawing's record, and the
    /// window drops its claim. The workspace is refused at its next call or commit, and can still be discarded.
    pub fn release_workspace_lease(&mut self, workspace: &str) {
        let Some(lease) = self
            .workspace_leases
            .shown
            .iter()
            .find(|lease| lease.workspace == workspace)
            .cloned()
        else {
            return;
        };
        match window_leases::release_in(
            &self.workspace_leases.folders,
            workspace,
            window_leases::unix_now(),
        ) {
            Ok(()) => {
                let rest: Vec<WindowLease> = self
                    .workspace_leases
                    .shown
                    .iter()
                    .filter(|other| other.workspace != workspace)
                    .cloned()
                    .collect();
                self.apply_workspace_leases(rest);
                self.error = None;
                self.status = format!(
                    "Released {}: its next call or commit is refused",
                    lease.label()
                );
            }
            Err(message) => {
                self.error = Some(message);
                // The lease is gone from the drawing's record already (it expired or was committed): show that.
                self.refresh_workspace_leases();
            }
        }
    }

    /// Whether a lease claim refuses a change to the ids and rectangle the patch makes. Only leases are checked:
    /// an AI job's own claim covers its own result, so it is not a refusal here.
    pub(super) fn lease_refusal(&self, patch: &Patch) -> Option<String> {
        let changed: Vec<&str> = patch
            .delete_ids
            .iter()
            .map(String::as_str)
            .chain(patch.upsert_elements.iter().map(|e| e.id.as_str()))
            .collect();
        if changed.is_empty() {
            return None;
        }
        self.claims
            .iter()
            .filter(|claim| held_by(claim).is_some())
            .find_map(|claim| {
                let hit = claim.area.is_whole()
                    || changed.iter().any(|id| claim.ids.contains(*id))
                    || claim.area.rect().is_some_and(|rect| {
                        patch.upsert_elements.iter().any(|e| {
                            let [x, y, w, h] = element_bounds(&self.store.document, e);
                            touches(rect, [x, y, x + w, y + h])
                        })
                    });
                hit.then(|| message_for(claim))
            })
    }
}
