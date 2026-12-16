//! Merge drawing… with several files (docs/next/collab-finish.md, Track B item 5): the drawings are reviewed one
//! after another, each an ordinary merge review with its place shown ("2 of 3"). Apply moves on to the next file;
//! Cancel stops the queue, and the files not yet reviewed are not merged.
use std::path::PathBuf;

use super::AppState;
use super::merge::{MergeReview, Stage};
use crate::persistence;

/// " · 2 of 3" for a drawing reviewed in a queue of several, "" for a single merge.
pub(crate) fn place_label(review: &MergeReview) -> String {
    match review.position {
        Some((index, total)) => format!(" · {index} of {total}"),
        None => String::new(),
    }
}

impl AppState {
    /// Starts the review of the first of `paths`; the rest wait in the review, in order.
    pub(crate) fn start_merge_queue(
        &mut self,
        paths: Vec<PathBuf>,
        stage: Stage,
    ) -> Result<(), String> {
        let total = paths.len();
        let mut paths = paths.into_iter();
        let Some(first) = paths.next() else {
            return Err("Choose a drawing to merge.".into());
        };
        let rest: Vec<PathBuf> = paths.collect();
        let (theirs, _) = persistence::load(&first)?;
        self.begin_merge(theirs, Some(first), false, stage);
        match self.merge.as_mut() {
            Some(review) => {
                review.queue = rest;
                review.position = (total > 1).then_some((1, total));
                Ok(())
            }
            None => Err(self
                .error
                .clone()
                .unwrap_or_else(|| "The merge did not start".into())),
        }
    }

    /// After Apply: the next drawing of the queue opens for review, at its place in the queue.
    pub(crate) fn merge_next_in_queue(
        &mut self,
        mut queue: Vec<PathBuf>,
        position: Option<(usize, usize)>,
    ) {
        if queue.is_empty() {
            return;
        }
        let path = queue.remove(0);
        let (index, total) = position.unwrap_or((1, 1));
        match persistence::load(&path) {
            Ok((theirs, _)) => {
                self.begin_merge(theirs, Some(path.clone()), false, Stage::Analysis);
                if let Some(review) = self.merge.as_mut() {
                    review.queue = queue;
                    review.position = Some((index + 1, total));
                }
            }
            Err(e) => self.error = Some(format!("{}: {e}", path.display())),
        }
    }

    /// Merge drawing… with the drawings chosen so far, plus the one clicked (if any) and the selected one.
    pub(crate) fn merge_from_dialog(&mut self, clicked: Option<PathBuf>) -> Result<(), String> {
        let Some(dialog) = self.files.as_ref() else {
            return Err("Choose a drawing to merge.".into());
        };
        let mut paths = dialog.merge_picks.clone();
        for path in clicked.into_iter().chain(dialog.selected.clone()) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        self.start_merge_queue(paths, Stage::Analysis)
    }

    /// The Add to merge button: the selected drawing joins the list, and the selection clears so the
    /// next one can be chosen.
    pub fn files_add_merge_pick(&mut self) {
        let Some(dialog) = self.files.as_mut() else {
            return;
        };
        let Some(path) = dialog.selected.take() else {
            dialog.error = Some("Choose a drawing to add.".into());
            return;
        };
        if !dialog.merge_picks.contains(&path) {
            dialog.merge_picks.push(path);
        }
        dialog.error = None;
    }
}
