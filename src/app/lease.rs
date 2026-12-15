//! The window's writer lease on its drawing file. While a file is open here the window holds its
//! lease and refreshes it, so an AI chat in the headless service sees that the drawing is open and
//! refuses to write it. When another holder has the file, the window shows a notice with Take over
//! and tries again on each tick, so it takes the file as soon as the other holder goes quiet.
//! See file_lease.rs.
use super::AppState;
use crate::file_lease::{Holder, Lease, Refusal};
use std::path::Path;
use std::time::{Duration, Instant};

/// How often a held lease is refreshed, and how often a notice looks again.
pub(super) const HEARTBEAT: Duration = Duration::from_secs(10);

impl AppState {
    /// Gives up this window's lease now: the drawing was closed, or Untitled replaces it.
    pub(super) fn release_lease(&mut self) {
        if let Some((_, lease)) = self.lease.take() {
            lease.release();
        }
        self.lease_notice = None;
        self.lease_checked = None;
        self.lease_path_checked = None;
    }

    /// Keeps the lease in step with the open file: refreshes it, moves it when the file changed,
    /// or tries to acquire it. Returns how long to wait before looking again, if a file is open.
    pub(super) fn tick_lease(&mut self, now: Instant) -> Option<Duration> {
        self.follow_drawing();
        if self.collab.is_owner()
            || self.share_links.watch.phase == super::share_links::Phase::Checking
        {
            // The service writes a linked drawing, and a drawing still being checked is not ours yet.
            self.release_lease();
            return Some(Duration::from_millis(50));
        }
        let Some(path) = self.file.clone() else {
            self.release_lease();
            return None;
        };
        let held_here = self.lease.as_ref().is_some_and(|(held, _)| *held == path);
        // Throttle both the refresh and, while another holder has the file, the retry: this runs
        // on every poll, and each look takes a file lock.
        if (held_here || (self.lease.is_none() && self.lease_path_checked.as_ref() == Some(&path)))
            && let Some(checked) = self.lease_checked
            && now.saturating_duration_since(checked) < HEARTBEAT
        {
            return Some(HEARTBEAT - now.saturating_duration_since(checked));
        }
        if !held_here {
            // A lease, if there is one, was for the file this window had before.
            self.release_lease();
        }
        self.lease_path_checked = Some(path.clone());
        self.lease_checked = Some(now);
        match self.lease.as_mut().map(|(_, lease)| lease.heartbeat()) {
            Some(Ok(())) => return Some(HEARTBEAT),
            // Another holder took the file over since; this window no longer holds it.
            Some(Err(_)) => self.lease = None,
            None => {}
        }
        let label = self.lease_label(&path);
        match Lease::acquire(&path, Holder::Window, &label) {
            Ok(lease) => {
                self.lease = Some((path, lease));
                self.lease_notice = None;
            }
            Err(Refusal::Held(held)) => self.lease_notice = Some(held),
            Err(Refusal::Failed(e)) => {
                self.lease_notice = None;
                eprintln!("Crtalo: {e}");
            }
        }
        Some(HEARTBEAT)
    }

    /// The notice's Take over: this window becomes the one writer of the open file.
    pub fn take_over_lease(&mut self) {
        let Some(path) = self.file.clone() else {
            return;
        };
        if self.lease.as_ref().is_some_and(|(held, _)| *held == path) {
            return;
        }
        self.release_lease();
        let label = self.lease_label(&path);
        match Lease::take_over(&path, Holder::Window, &label) {
            Ok(lease) => {
                self.lease = Some((path, lease));
                self.lease_notice = None;
                self.lease_checked = Some(Instant::now());
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// The name other holders see: the drawing's title, or else its file name.
    fn lease_label(&self, path: &Path) -> String {
        let title = self.store.document.meta.title.trim();
        if title.is_empty() {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            title.to_owned()
        }
    }
}
