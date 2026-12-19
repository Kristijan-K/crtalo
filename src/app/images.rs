//! The active drawing lives in AppState, as it does in a single-document window.
//! Park only document state: no second view, input loop, tile cache or live camera.
use super::{AppState, DocumentAction, Modal, Tool, UNSAVED_STATUS, document, files};
use crate::assets::Assets;
use crate::persistence::Persistence;
use crate::scene::{Store, Viewport};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Images {
    active: usize,
    /// In display order, skipping the active slot. No documents are cloned on switch.
    parked: Vec<Parked>,
    /// Restore the previous focus after closing (or cancelling a close of) another row.
    return_to: Option<usize>,
    last_tick: Option<Instant>,
}

// Keep the list of document-owned fields and the operation that transfers them together.
macro_rules! parked_fields {
    ($($name:ident: $ty:ty),* $(,)?) => {
        struct Parked { $($name: $ty,)* }

        impl Parked {
            fn exchange(&mut self, s: &mut AppState) {
                $(std::mem::swap(&mut self.$name, &mut s.$name);)*
                // Only the copy and its deadline travel with a drawing. The
                // startup offer and close-request handshake belong to the window.
                std::mem::swap(&mut self.recovery.offer, &mut s.recovery.offer);
                std::mem::swap(&mut self.recovery.refused_close, &mut s.recovery.refused_close);
                std::mem::swap(&mut self.recovery.kept_for_close, &mut s.recovery.kept_for_close);
            }
        }
    };
}

parked_fields! {
    store: Store,
    file: Option<PathBuf>,
    file_viewport: Viewport,
    persistence: Option<Persistence>,
    assets: Assets,
    saved_revision: u64,
    saving: bool,
    recovery: super::recovery::RecoveryState,
    lease: Option<(PathBuf, crate::file_lease::Lease)>,
    lease_notice: Option<crate::file_lease::Held>,
    lease_checked: Option<Instant>,
    lease_path_checked: Option<PathBuf>,
    selected: Vec<String>,
    region: Option<[f32; 4]>,
    tool: Tool,
    fit_pending: bool,
    md_scroll: std::collections::HashMap<String, f32>,
    versions: super::history::VersionState,
    changes: super::changes::ChangeSet,
    ai_panel: super::AiPanel,
    prompt: rune::TextEdit,
    automation: super::AutomationState,
    inspect: super::inspect::InspectState,
    scene_notes_edit: Option<(String, rune::TextEdit)>,
    narration_edits: Box<super::scene_edit::NarrationEdits>,
    renaming: Option<(String, rune::TextEdit)>,
    status: String,
    error: Option<String>,
}

impl Parked {
    fn new(s: &AppState, action: DocumentAction) -> Result<Self, String> {
        let mut from_template = false;
        let (document, file, bytes, assets_override) = match action {
            DocumentAction::New => (document::new_drawing(), None, None, None),
            DocumentAction::Open {
                path,
                mut document,
                bytes,
            } => {
                document::migrate_legacy(&path, &mut document);
                (document, Some(path), bytes, None)
            }
            DocumentAction::NewFromTemplate {
                mut document,
                source_assets,
            } => {
                from_template = true;
                document.meta.lineage = None;
                document.meta.stamp = None;
                document.meta.title = "Untitled drawing".into();
                document.embed_assets = true;
                let assets = Assets::untitled().with_waker_of(&s.assets);
                crate::templates::materialise_document_assets(
                    &document,
                    source_assets.as_deref(),
                    &assets,
                )?;
                document.embedded_assets.clear();
                (document, None, None, Some(assets))
            }
        };
        let store = Store::new(document)?;
        let file_viewport = store.document.viewport.clone();
        let assets = match assets_override {
            Some(assets) => assets,
            None => match &file {
                Some(path) => Assets::for_document(path, store.document.embed_assets),
                None => Assets::untitled(),
            }
            .with_waker_of(&s.assets),
        };
        let status = crate::scene::read_only_refusal(&store.document).unwrap_or_else(|| {
            if file.is_some() {
                "Opened"
            } else {
                UNSAVED_STATUS
            }
            .into()
        });
        let persistence = file
            .as_ref()
            .map(|path| Persistence::start(path.clone(), bytes, s.waker.clone()));
        // A file opened here fits (an empty one takes the default view). A template only fits when it
        // has something to frame, so a blank template keeps the view it stores.
        let has_elements = !store.document.elements.is_empty();
        Ok(Self {
            fit_pending: (file.is_some() || (from_template && has_elements))
                && s.fits_opened_drawings,
            store,
            file,
            file_viewport,
            assets,
            status,
            persistence,
            saved_revision: 0,
            saving: false,
            error: None,
            recovery: Default::default(),
            lease: None,
            lease_notice: None,
            lease_checked: None,
            lease_path_checked: None,
            selected: Vec::new(),
            region: None,
            tool: Tool::Select,
            md_scroll: Default::default(),
            versions: Default::default(),
            changes: Default::default(),
            ai_panel: Default::default(),
            prompt: Default::default(),
            automation: Default::default(),
            inspect: Default::default(),
            scene_notes_edit: None,
            narration_edits: Box::new(super::scene_edit::NarrationEdits::new()),
            renaming: None,
        })
    }
}

impl AppState {
    /// Whether `path` is an internal style board or template board that should not clutter Recent drawings.
    pub(crate) fn is_internal_board_path(&self, path: &Path) -> bool {
        crate::styles::slug_of_board(path).is_some()
            || self.slug_of_user_board(path).is_some()
    }

    pub fn image_count(&self) -> usize {
        self.images.parked.len() + 1
    }

    pub fn active_image(&self) -> usize {
        self.images.active
    }

    fn parked_index(&self, index: usize) -> Option<usize> {
        if index == self.images.active || index >= self.image_count() {
            return None;
        }
        Some(index - usize::from(index > self.images.active))
    }

    fn parked_image(&self, index: usize) -> Option<&Parked> {
        self.parked_index(index).map(|pos| &self.images.parked[pos])
    }

    pub(crate) fn image_data(&self, index: usize) -> (u64, &Store, &Assets) {
        let (store, assets) = match self.parked_image(index) {
            Some(image) => (&image.store, &image.assets),
            None => (&self.store, &self.assets),
        };
        (store.identity(), store, assets)
    }

    pub(crate) fn image_path(&self, index: usize) -> Option<&Path> {
        match self.parked_image(index) {
            Some(image) => image.file.as_deref(),
            None => self.file.as_deref(),
        }
    }

    pub(super) fn open_image_index(&self, path: &Path) -> Option<usize> {
        let canonical = path.canonicalize().ok();
        (0..self.image_count()).find(|&i| {
            self.image_path(i).is_some_and(|other| {
                other == path
                    || canonical
                        .as_ref()
                        .is_some_and(|p| other.canonicalize().ok().as_ref() == Some(p))
            })
        })
    }

    pub fn image_title(&self, index: usize) -> String {
        let title = self.image_data(index).1.document.meta.title.trim();
        if title.is_empty() || title == "Untitled drawing" {
            return self
                .image_path(index)
                .map(files::label)
                .unwrap_or_else(|| "Untitled drawing".into());
        }
        title.to_owned()
    }

    pub fn image_dirty(&self, index: usize) -> bool {
        match self.parked_image(index) {
            Some(image) => image.saved_revision != image.store.revision,
            None => !self.collab.is_guest_window() && self.saved_revision != self.store.revision,
        }
    }

    pub fn toggle_images(&mut self) {
        self.popover = None;
        self.images_open = !self.images_open;
    }

    fn can_change_image(&mut self) -> bool {
        self.settle_text();
        if self.modal != Modal::None
            || self.gesture.is_some()
            || self.style_drag.is_some()
            || self.slideshow.is_some()
        {
            return false;
        }
        // A live writer must never be silently rebound to another document.
        if self.is_collab_active() || self.collab.is_ended() {
            self.error =
                Some("Leave Live Share or open a local copy before switching drawings.".into());
            return false;
        }
        if self.working_jobs() != 0
            || !self.pending_commits.is_empty()
            || self.automation.running.is_some()
        {
            self.error = Some("Finish or stop the running job before switching drawings.".into());
            return false;
        }
        true
    }

    /// Save only work already queued by normal autosave. A failed writer stays
    /// with its tab so the user can still switch, return and use Save As.
    fn finish_autosave(&mut self) {
        if self.saving
            && let Some(p) = &self.persistence
        {
            self.saving = false;
            match p.flush() {
                Ok(()) => {
                    self.saved_revision = self.store.revision;
                    self.status = "Saved locally".into();
                }
                Err(e) => {
                    self.status = "Autosave paused".into();
                    self.error = Some(e);
                }
            }
        }
    }

    fn leave_image(&mut self) {
        self.finish_autosave();
        self.drop_merge_for_document_action();
        self.forget_workspace_leases();
        self.cancel_connector();
        self.close_replay();
        self.close_auto_layout();
        self.space_pan = None;
        self.components_panel = Default::default();
        self.jobs.clear();
        self.claims = Default::default();
        self.live = None;
        self.preview = None;
        self.preview_revision = None;
        self.pending_commits.clear();
        self.cursor = None;
        self.paste_choice = None;
        self.popover = None;
        self.context_menu = None;
        self.scene_suggestions = None;
        self.presentation_preview = None;
        self.presentation_intro_cache.clear();
        self.presentation_motion = None;
        self.image_tool = Default::default();
        self.svg_source.get_mut().take();
        self.svg_colour = None;
        self.laser_trail.clear();
        self.snap_guides.clear();
        self.tiles.clear();
        self.overview_tiles.clear();
    }

    fn entered_image(&mut self) {
        self.camera.snap_tile_zoom(&self.store.document.viewport);
        self.last_zoom.set(self.store.document.viewport.zoom);
        self.tick_lease(Instant::now());
        self.refresh_workspace_leases();
        self.apply_pending_fit();
    }

    pub fn switch_image(&mut self, index: usize) {
        let Some(pos) = self.parked_index(index) else {
            return;
        };
        if !self.can_change_image() {
            return;
        }
        self.leave_image();
        let mut next = self.images.parked.remove(pos);
        next.exchange(self);
        // Park the former active drawing at its original logical index,
        // skipping the newly active slot if it came before it.
        let old_pos = self.images.active - usize::from(index < self.images.active);
        self.images.parked.insert(old_pos, next);
        self.images.active = index;
        self.entered_image();
    }

    pub(super) fn request_document_action(&mut self, action: DocumentAction) {
        if let DocumentAction::Open { path, .. } = &action
            && let Some(index) = self.open_image_index(path)
        {
            self.switch_image(index);
            return;
        }
        if !self.can_change_image() {
            return;
        }
        // Reuse only the untouched start screen when opening the first file or template.
        let replace = matches!(
            action,
            DocumentAction::Open { .. } | DocumentAction::NewFromTemplate { .. }
        )
            && self.image_count() == 1
            && self.file.is_none()
            && self.store.revision == 0
            && self.store.document.elements.is_empty()
            && self.recovery.offer.is_none();
        if let Err(e) = self.install_image(action, replace) {
            self.error = Some(e);
        }
    }

    /// Explicit replacement (e.g. leaving a live guest session for its local copy).
    pub(super) fn perform_document_action(&mut self, action: DocumentAction) -> Result<(), String> {
        self.install_image(action, true)
    }

    fn install_image(&mut self, action: DocumentAction, replace: bool) -> Result<(), String> {
        let mut next = Parked::new(self, action)?;
        if replace {
            self.stop_collab();
            self.cancel_ai();
            self.forget_recovery();
        }
        self.leave_image();
        next.exchange(self);
        if !replace {
            self.images.parked.insert(self.images.active, next);
            self.images.active = self.images.parked.len();
        }
        self.entered_image();
        self.resume_pending_merge();
        if let Some(path) = self.file.clone()
            && !self.is_internal_board_path(&path)
        {
            self.remember_recent(&path);
        }
        Ok(())
    }

    pub fn close_image(&mut self, index: usize) {
        if index >= self.image_count() || !self.can_change_image() {
            return;
        }
        let current = self.active_image();
        if let Some(pos) = self.parked_index(index) {
            if !self.image_dirty(index) {
                self.images.parked.remove(pos);
                if index < current {
                    self.images.active -= 1;
                }
                return;
            }
            self.switch_image(index);
            self.images.return_to = Some(current);
        }
        self.finish_autosave();
        if self.image_dirty(index) {
            self.modal = Modal::ConfirmDiscard;
        } else {
            self.finish_close_image();
        }
    }

    fn finish_close_image(&mut self) {
        let focus = self.images.return_to.take();
        if self.images.parked.is_empty() {
            if let Err(e) = self.perform_document_action(DocumentAction::New) {
                self.error = Some(e);
            }
            return;
        }
        let closing = self.images.active;
        let next = focus.map_or(closing.min(self.images.parked.len() - 1), |i| {
            i - usize::from(i > closing)
        });
        self.leave_image();
        self.forget_recovery();
        let mut replacement = self.images.parked.remove(next);
        replacement.exchange(self);
        self.images.active = next;
        self.entered_image();
    }

    pub fn cancel_document_action(&mut self) {
        self.modal = Modal::None;
        if let Some(index) = self.images.return_to.take() {
            self.switch_image(index);
        }
    }

    pub fn confirm_document_action(&mut self, save: bool) {
        if self.modal != Modal::ConfirmDiscard {
            return;
        }
        if save && let Err(e) = self.save_current() {
            self.error = Some(e);
            return;
        }
        self.modal = Modal::None;
        self.finish_close_image();
    }

    /// Inactive drawings have no render ticks. Keep their file leases and
    /// untitled recovery copies alive at the same cadence as the active file.
    pub(super) fn tick_parked_images(&mut self, now: Instant, tx: &mut rune::Tx) {
        if self.images.parked.is_empty() {
            return;
        }
        let heartbeat = super::lease::HEARTBEAT;
        if let Some(last) = self.images.last_tick {
            let wait = heartbeat.saturating_sub(now.saturating_duration_since(last));
            if !wait.is_zero() {
                tx.wake_after(wait);
                return;
            }
        }
        self.images.last_tick = Some(now);
        self.with_parked(|s| {
            if let Some((_, lease)) = &mut s.lease
                && lease.heartbeat().is_err()
            {
                s.lease = None;
                s.lease_checked = None;
            }
            s.tick_recovery(now);
        });
        tx.wake_after(heartbeat);
    }

    /// Borrow each drawing with the existing save/recovery helpers. No camera,
    /// claims, window state or event processing participates in this operation.
    pub(super) fn with_parked(&mut self, mut visit: impl FnMut(&mut Self)) {
        let mut parked = std::mem::take(&mut self.images.parked);
        for image in &mut parked {
            image.exchange(self);
            visit(self);
            image.exchange(self);
        }
        self.images.parked = parked;
    }
}
