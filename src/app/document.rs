//! Opening, saving, exporting and closing documents.
use super::{AppState, DocumentAction, Modal, Tool, UNSAVED_STATUS};
use crate::assets::{self, Assets};
use crate::geometry;
use crate::persistence::{self, Persistence};
use crate::scene::{Document, Store};
use rune::{CloseResponse, Tx};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) type OpenedDocument = (PathBuf, Vec<u8>);

#[cfg(test)]
thread_local! {
    static TEST_DATA: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Points this thread's app data at a test's own folder, so no test touches the real one.
#[cfg(test)]
pub(crate) fn use_test_data(dir: PathBuf) {
    TEST_DATA.with(|d| *d.borrow_mut() = Some(dir));
}

pub(crate) fn app_data() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = TEST_DATA.with(|d| d.borrow().clone()) {
        return dir;
    }
    crate::paths::data_dir()
}

pub(super) fn startup_document(
    path: Option<PathBuf>,
) -> (Document, Option<OpenedDocument>, Option<String>) {
    let Some(path) = path else {
        return (new_drawing(), None, None);
    };
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    match persistence::load(&path) {
        Ok((mut document, Some(bytes))) => {
            migrate_legacy(&path, &mut document);
            (document, Some((path, bytes)), None)
        }
        Ok((_, None)) => (
            new_drawing(),
            None,
            Some(format!(
                "Cannot open {}: file does not exist.",
                path.display()
            )),
        ),
        Err(e) => (new_drawing(), None, Some(e)),
    }
}

/// A drawing with no file yet. It embeds its images, so the file it is first saved to is one file.
pub(super) fn new_drawing() -> Document {
    Document {
        embed_assets: true,
        ..Document::default()
    }
}

/// A drawing opened from a version 2 file keeps its images in a `name.assets` folder beside it. Its
/// images are copied into the shared embedded folder and the drawing embeds them, so the next save
/// writes one self-contained file. The old folder is only read. If an image cannot be copied, the
/// drawing keeps its folder and saves as before. This is not an edit, so it is not an undo step.
pub(super) fn migrate_legacy(path: &Path, document: &mut Document) {
    if document.embed_assets {
        return;
    }
    let sidecar = Assets::at(assets::folder_for(path));
    let embedded = assets::embedded_folder();
    let names: Vec<String> = assets::referenced(document)
        .into_iter()
        .map(str::to_owned)
        .collect();
    for name in names {
        let copied = sidecar
            .load(&name)
            .and_then(|bytes| assets::keep_embedded(&embedded, &name, &bytes));
        if copied.is_err() {
            return;
        }
    }
    document.embed_assets = true;
}

pub(super) fn drawings_directory() -> Result<PathBuf, String> {
    let dirs = directories::UserDirs::new().ok_or("Cannot determine your home directory")?;
    Ok(dirs
        .picture_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| dirs.home_dir().join("Pictures"))
        .join("Crtalo"))
}

impl AppState {
    pub(super) fn commit_without_save(&mut self, document: Document) {
        if let Err(e) = self.store.commit(document) {
            self.error = Some(e);
        }
    }

    pub(super) fn queue_save(&mut self) {
        // Autosave is off for a drawing a newer build wrote; its file is left as it is.
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            self.saving = false;
            self.status = message;
            return;
        }
        if self.persistence.is_none() {
            self.saving = false;
            self.status = UNSAVED_STATUS.into();
            return;
        }
        match self.written() {
            Ok(document) => {
                self.saving = true;
                self.status = "Saving…".into();
                if let Some(p) = &self.persistence {
                    p.save(document, self.store.revision);
                }
            }
            Err(e) => {
                self.saving = false;
                self.error = Some(e);
                self.status = "Autosave paused".into();
            }
        }
    }

    /// The drawing as its file is written. The images are first moved to where the document's
    /// setting keeps them, so the file and the editor agree, and then embedded if it embeds them.
    fn written(&mut self) -> Result<Document, String> {
        // A drawing keeps its id from its first save on (see merge/lineage.rs).
        crate::merge::lineage::ensure_drawing_id(&mut self.store.document);
        if let Some(path) = self.file.clone() {
            let embed = self.store.document.embed_assets;
            let home = assets::home_folder(&path, embed);
            if self.assets.folder() != home {
                self.assets
                    .copy_to(&home, &self.store.document, self.store.history())?;
                self.assets = Assets::for_document(&path, embed).with_waker_of(&self.assets);
            }
        }
        self.file_form(&self.store.document)
    }

    /// The drawing as its file keeps it: its images embedded when the setting asks, and the view
    /// the file had when it was opened. Viewing a drawing never changes what its file holds.
    pub(super) fn file_form(&self, document: &Document) -> Result<Document, String> {
        let mut copy = persistence::embedded(document, &self.assets.folders())?;
        copy.viewport = self.file_viewport.clone();
        Ok(copy)
    }

    pub(super) fn perform_document_action(&mut self, action: DocumentAction) -> Result<(), String> {
        // Whatever was untitled is being replaced; its recovery copy goes with it.
        self.forget_recovery();
        let (document, opened) = match action {
            DocumentAction::New => (new_drawing(), None),
            DocumentAction::Open {
                path,
                mut document,
                bytes,
            } => {
                migrate_legacy(&path, &mut document);
                (document, Some((path, bytes)))
            }
        };
        let opening = opened.is_some();
        let file_viewport = document.viewport.clone();
        let next = Store::new(document)?;
        if let Some(p) = &self.persistence {
            p.flush()
                .map_err(|e| format!("Save the current drawing as a copy before switching: {e}"))?;
        }
        // Revisions, AI requests, and Live Share sessions belong to one open document.
        self.stop_collab();
        self.cancel_ai();
        self.paste_choice = None;
        self.store = next;
        self.file_viewport = file_viewport;
        // The tiles belong to the old drawing: move the camera to the new view at once.
        self.camera.snap_tile_zoom(&self.store.document.viewport);
        // A drawing opened here is fitted to the window once the window has measured itself.
        self.fit_pending = opening && self.fits_opened_drawings;
        self.persistence = opened.as_ref().map(|(path, bytes)| {
            Persistence::start(path.clone(), bytes.clone(), self.waker.clone())
        });
        self.file = opened.map(|(path, _)| path);
        self.tick_lease(Instant::now());
        if let Some(path) = self.file.clone() {
            self.remember_recent(&path);
        }
        self.assets = match &self.file {
            Some(path) => Assets::for_document(path, self.store.document.embed_assets),
            None => Assets::untitled(),
        }
        .with_waker_of(&self.assets);
        self.selected.clear();
        self.region = None;
        self.tool = Tool::Select;
        self.cursor = None;
        self.preview = None;
        self.versions.preview = None;
        self.versions.renaming = None;
        self.saving = false;
        self.error = None;
        self.status = if self.file.is_some() {
            "Opened"
        } else {
            UNSAVED_STATUS
        }
        .into();
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            self.status = message;
        }
        Ok(())
    }

    pub(super) fn request_document_action(&mut self, action: DocumentAction) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        // Another drawing replaces this one: an unapplied merge of it is dropped.
        self.drop_merge_for_document_action();
        if self.persistence.is_none() && self.store.revision > 0 {
            self.pending_action = Some(action);
            self.error = None;
            self.modal = Modal::ConfirmDiscard;
        } else if let Err(e) = self.perform_document_action(action) {
            self.error = Some(e);
        }
    }

    pub fn new_document(&mut self) {
        self.request_document_action(DocumentAction::New);
    }

    pub fn cancel_document_action(&mut self) {
        self.pending_action = None;
        self.modal = Modal::None;
        self.error = None;
    }

    pub fn confirm_document_action(&mut self, save: bool) {
        if save && let Err(e) = self.save_current() {
            self.error = Some(e);
            return;
        }
        if let Some(action) = self.pending_action.take() {
            self.modal = Modal::None;
            if let Err(e) = self.perform_document_action(action) {
                self.error = Some(e);
            }
        }
    }

    pub(super) fn adopt_saved_file(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.persistence = Some(Persistence::start_at_revision(
            path.clone(),
            Some(bytes),
            self.store.revision,
            self.waker.clone(),
        ));
        // The images were copied to where the new file keeps them before it was written.
        self.assets = Assets::for_document(&path, self.store.document.embed_assets)
            .with_waker_of(&self.assets);
        self.collab_refresh_asset_paths();
        self.file = Some(path.clone());
        self.tick_lease(Instant::now());
        self.remember_recent(&path);
        self.forget_recovery();
        self.saving = false;
        self.error = None;
        self.status = format!("Saved: {}", path.display());
    }

    /// Put every image the drawing needs where a file with this setting keeps them, before the
    /// file is written.
    fn copy_assets(&self, path: &Path, embed: bool) -> Result<(), String> {
        self.assets.copy_to(
            &assets::home_folder(path, embed),
            &self.store.document,
            self.store.history(),
        )
    }

    pub(super) fn save_default_in(&mut self, directory: &Path, date: &str) -> Result<(), String> {
        let embed = self.store.document.embed_assets;
        for index in 1u64..=u64::MAX {
            let path = directory.join(format!("{date}-{index}.rune-canvas.json"));
            if path.exists() {
                continue;
            }
            self.copy_assets(&path, embed)?;
            let written = self.written()?;
            if let Some(bytes) = persistence::create_new(&path, &written)? {
                self.adopt_saved_file(path, bytes);
                return Ok(());
            }
        }
        Err("No available filename for today's drawing".into())
    }

    pub(super) fn save_current(&mut self) -> Result<(), String> {
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            return Err(message);
        }
        if self.persistence.is_some() {
            let document = self.written()?;
            let Some(p) = &self.persistence else {
                return Ok(());
            };
            p.save(document, self.store.revision);
            p.flush()?;
            self.saving = false;
            self.error = None;
            self.status = "Saved locally".into();
            Ok(())
        } else {
            let directory = drawings_directory()?;
            let date = chrono::Local::now().format("%Y-%m-%d").to_string();
            self.save_default_in(&directory, &date)
        }
    }

    pub fn save_drawing(&mut self) {
        if self.collab.is_owner() {
            // The service writes a linked drawing; saving only confirms that the window is in step.
            self.status = "Synced with the Crtalo service".into();
            return;
        }
        self.settle_text();
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if self.collab.is_ended() {
            self.status = super::collab::SESSION_ENDED_REFUSAL.into();
            return;
        }
        if self.is_collab_guest() {
            self.status = "Synced to host".into();
            return;
        }
        if let Err(e) = self.save_current() {
            self.error = Some(e);
            self.saving = false;
            self.status = if self.persistence.is_some() {
                "Autosave paused"
            } else {
                UNSAVED_STATUS
            }
            .into();
        }
    }

    /// Writes the drawing to `path`, a new file, with its images embedded in it. The drawing moves
    /// to that file.
    pub(super) fn save_named(&mut self, path: PathBuf) -> Result<(), String> {
        // Save As would write a copy without what a newer build added, so it is refused too.
        if let Some(message) = crate::scene::read_only_refusal(&self.store.document) {
            return Err(message);
        }
        if self.file.as_ref() == Some(&path) {
            return self.save_current();
        }
        if let Some(p) = &self.persistence {
            // Save As is also the escape hatch for a conflicted original.
            let _ = p.flush();
        }
        if path.exists() {
            return Err("Choose a new file to avoid overwriting an existing drawing.".into());
        }
        // The copy is a fork of this drawing: it keeps the drawing's id and records where it came from.
        let how = if self.collab.is_guest_window() {
            crate::merge::lineage::ForkHow::LiveCopy
        } else {
            crate::merge::lineage::ForkHow::SaveAs
        };
        let mut document = self.fork_for_copy(how);
        document.embed_assets = true;
        self.copy_assets(&path, true)?;
        let written = self.file_form(&document)?;
        let bytes = persistence::create_new(&path, &written)?
            .ok_or("Choose a new file to avoid overwriting an existing drawing.")?;
        if !self.collab.is_guest_window() {
            if !self.store.document.embed_assets {
                // Only a drawing that could not move its images out of its folder (see migrate_legacy)
                // gets here. The file holds them now, so the drawing takes the setting too.
                self.commit_without_save(document);
            } else {
                // The window becomes the copy: it keeps the copy's lineage, and nothing else changes.
                // Set directly, not as an undo step: the lineage is not an edit.
                self.store.document.meta.lineage = document.meta.lineage.clone();
            }
        }
        if self.collab.is_guest_window() {
            let _ = bytes;
            self.remember_recent(&path);
            self.error = None;
            self.status = format!("Saved local copy: {}", path.display());
            return Ok(());
        }
        self.adopt_saved_file(path, bytes);
        Ok(())
    }
}

/// The formats the File menu and the Export dialog offer. Shared with the headless service so the
/// two sides cannot drift.
pub use crate::export::spec::Format as ExportFormat;

const EXPORT_PADDING: f32 = 32.0;
pub(super) const MAX_EXPORT_SIDE: f32 = 8_000.0;

/// The drawing, or only the elements in `only`, as PNG bytes. Drawn by this program in snapshot
/// mode, as the Export dialog draws a picture.
pub(super) fn render_png(
    document: &Document,
    assets: &Path,
    dark: bool,
    only: Option<&std::collections::HashSet<String>>,
) -> Result<Vec<u8>, String> {
    let keep = |e: &crate::scene::Element| only.is_none_or(|ids| ids.contains(&e.id));
    let b = geometry::content_bounds(document, keep).ok_or("There is nothing to copy yet.")?;
    let [x, y] = [b[0] - EXPORT_PADDING, b[1] - EXPORT_PADDING].map(f32::floor);
    let w = (b[2] + EXPORT_PADDING - x).ceil().max(64.0);
    let h = (b[3] + EXPORT_PADDING - y).ceil().max(64.0);
    let shrink = (MAX_EXPORT_SIDE / w.max(h)).min(1.0);
    let size = [(w * shrink).round().max(1.0), (h * shrink).round().max(1.0)];
    let scale = (MAX_EXPORT_SIDE / size[0].max(size[1])).clamp(1.0, 2.0);
    let temp_dir = crate::paths::runtime_base().join("crtalo-export");
    std::fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;
    let scene = temp_dir.join(format!("{}.json", uuid::Uuid::new_v4().simple()));
    let png = temp_dir.join(format!("{}.png", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<Vec<u8>, String> {
        std::fs::write(
            &scene,
            serde_json::to_vec(document).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let mut command =
            std::process::Command::new(crate::process::this_program().map_err(|e| e.to_string())?);
        command
            .args([
                "--headless-document",
                &scene.to_string_lossy(),
                "--canvas-only",
                "--plain",
                "--view",
                &[x, y, w, h].map(|n| n.to_string()).join(","),
                "--size",
                &format!("{}x{}", size[0], size[1]),
                "--theme",
                if dark { "dark" } else { "light" },
            ])
            .arg("--assets")
            .arg(assets);
        if let Some(ids) = only {
            let mut ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            ids.sort_unstable();
            command.args(["--only", &ids.join(",")]);
        }
        command
            .args(["--snap", &png.to_string_lossy(), "--frames", "1", "--scale"])
            .arg(scale.to_string());
        crate::process::hide_console(&mut command);
        let output = command
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() || !png.is_file() {
            let error = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Could not draw the picture: {}", error.trim()));
        }
        std::fs::read(&png).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(scene);
    let _ = std::fs::remove_file(png);
    result
}

/// Rune asks before the window closes. The drawing and its recovery copies are kept first. If
/// neither can be written, the window stays open and says why; a second close request closes it
/// anyway, and the reason is still written to stderr.
pub fn close_request(s: &mut AppState, _: &mut Tx) -> CloseResponse {
    decide_close(s, &super::recovery::close_recovery_dirs())
}

pub(super) fn decide_close(s: &mut AppState, dirs: &[PathBuf]) -> CloseResponse {
    match keep_unsaved_work(s, dirs) {
        Ok(()) => {
            s.recovery.refused_close = false;
            s.recovery.kept_for_close = true;
            CloseResponse::Close
        }
        Err(e) if s.recovery.refused_close => {
            eprintln!("Crtalo: closing without keeping the unsaved drawing: {e}");
            s.recovery.refused_close = false;
            s.recovery.kept_for_close = true;
            CloseResponse::Close
        }
        Err(e) => {
            s.recovery.refused_close = true;
            s.error = Some(format!(
                "Could not keep your unsaved work: {e}. The window stays open; close it again to close without keeping it."
            ));
            CloseResponse::Defer
        }
    }
}

/// Keeps what closing would lose, in the first folder of `dirs` that takes each copy: the text
/// being typed, the drawing's pending autosave (or a copy of the drawing when the autosave cannot
/// be flushed), and an untitled drawing's changes. Each step runs even when an earlier one fails,
/// so a forced close still saves everything it can. Safe to repeat.
pub(super) fn keep_unsaved_work(s: &mut AppState, dirs: &[PathBuf]) -> Result<(), String> {
    let mut failures = Vec::new();
    s.cancel_gesture();
    if s.modal == Modal::Table {
        s.finish_table_edit(false);
    }
    if s.modal == Modal::Text {
        s.finish_text(false);
        if s.modal == Modal::Text && s.persistence.is_some() {
            let text = s.edit.text.clone();
            match first_accepting(dirs, |dir| persistence::save_text_recovery(dir, &text)) {
                Ok(path) => eprintln!("Crtalo: unsaved text recovered to {}", path.display()),
                Err(e) => failures.push(format!("could not recover the unsaved text: {e}")),
            }
        }
    }
    // A drawing with a file is saved by its autosave, which closing flushes. An untitled drawing is
    // never written until the user saves it.
    let flushed = s.persistence.as_ref().map_or(Ok(()), Persistence::flush);
    if let Err(e) = flushed {
        // The recovery copy keeps the view the file keeps, as the file itself does.
        let mut recovered = s.store.document.clone();
        recovered.viewport = s.file_viewport.clone();
        match first_accepting(dirs, |dir| {
            persistence::save_recovery(dir, &recovered, Some(&s.assets))
        }) {
            Ok(path) => eprintln!("Crtalo: {e}; recovered the drawing to {}", path.display()),
            Err(recovery) => {
                failures.push(format!("{e}; could not write a recovery copy: {recovery}"))
            }
        }
    }
    // An untitled drawing with changes is kept for the next start; the banner offers it back.
    if let Err(e) = first_accepting(dirs, |dir| s.write_recovery_to(dir)) {
        failures.push(format!("could not keep the unsaved drawing: {e}"));
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// Runs `write` on each folder in turn until one takes the copy. The error names every refusal.
fn first_accepting<T>(
    dirs: &[PathBuf],
    mut write: impl FnMut(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let mut refusals = Vec::new();
    for dir in dirs {
        match write(dir.as_path()) {
            Ok(value) => return Ok(value),
            Err(e) => refusals.push(format!("{}: {e}", dir.display())),
        }
    }
    Err(refusals.join("; "))
}

/// Closing by a route that does not ask first (quitting, or a close the app asks for itself).
/// Work the close request already kept is not copied again.
pub fn close(s: &mut AppState, _: &mut Tx) {
    s.stop_collab();
    s.release_lease();
    if !std::mem::take(&mut s.recovery.kept_for_close)
        && let Err(e) = keep_unsaved_work(s, &super::recovery::close_recovery_dirs())
    {
        eprintln!("Crtalo: {e}");
    }
    s.cancel_ai();
    // Removes the private image folder of a drawing that was never saved.
    drop(std::mem::replace(&mut s.assets, Assets::untitled()));
    // A restart from the Updates dialog starts the new build only now, after this window has let go
    // of its drawing and its lease.
    if let Some((launcher, args)) = s.updates.take_relaunch() {
        super::updates::relaunch(&launcher, &args);
    }
}
