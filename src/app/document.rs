//! Opening, saving, exporting and closing documents.
use super::{AppState, DocumentAction, Modal, Tool, UNSAVED_STATUS};
use crate::ai::{self, Event};
use crate::assets::{self, Assets};
use crate::geometry;
use crate::persistence::{self, Persistence};
use crate::scene::{Document, Store};
use rune::{CloseResponse, FileDialogOptions, Tx};
use std::path::{Path, PathBuf};

pub(super) type OpenedDocument = (PathBuf, Vec<u8>);

pub(crate) fn app_data() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
        .join("opendraw")
}

pub(super) fn startup_document(
    path: Option<PathBuf>,
) -> (Document, Option<OpenedDocument>, Option<String>) {
    let Some(path) = path else {
        return (Document::default(), None, None);
    };
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    match persistence::load(&path) {
        Ok((document, Some(bytes))) => (document, Some((path, bytes)), None),
        Ok((_, None)) => (
            Document::default(),
            None,
            Some(format!(
                "Cannot open {}: file does not exist.",
                path.display()
            )),
        ),
        Err(e) => (Document::default(), None, Some(e)),
    }
}

fn drawings_directory() -> Result<PathBuf, String> {
    let dirs = directories::UserDirs::new().ok_or("Cannot determine your home directory")?;
    Ok(dirs
        .picture_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| dirs.home_dir().join("Pictures"))
        .join("OpenDraw"))
}

impl AppState {
    pub(super) fn commit_without_save(&mut self, document: Document) {
        if let Err(e) = self.store.commit(document) {
            self.error = Some(e);
        }
    }

    pub(super) fn queue_save(&mut self) {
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
        if let Some(path) = self.file.clone() {
            let embed = self.store.document.embed_assets;
            let home = assets::home_folder(&path, embed);
            if self.assets.folder() != home {
                self.assets
                    .copy_to(&home, &self.store.document, self.store.history())?;
                self.assets = Assets::for_document(&path, embed).with_waker_of(&self.assets);
            }
        }
        persistence::embedded(&self.store.document, &self.assets.folders())
    }

    pub(super) fn perform_document_action(&mut self, action: DocumentAction) -> Result<(), String> {
        // Whatever was untitled is being replaced; its recovery copy goes with it.
        self.forget_recovery();
        let (document, opened) = match action {
            DocumentAction::New => (Document::default(), None),
            DocumentAction::Open {
                path,
                document,
                bytes,
            } => (document, Some((path, bytes))),
        };
        let next = Store::new(document)?;
        if let Some(p) = &self.persistence {
            p.flush()
                .map_err(|e| format!("Save the current drawing as a copy before switching: {e}"))?;
        }
        // Revisions and AI requests are local to a document.
        self.cancel_ai();
        self.paste_choice = None;
        self.store = next;
        self.persistence = opened.as_ref().map(|(path, bytes)| {
            Persistence::start(path.clone(), bytes.clone(), self.waker.clone())
        });
        self.file = opened.map(|(path, _)| path);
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
        Ok(())
    }

    pub(super) fn request_document_action(&mut self, action: DocumentAction) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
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

    pub fn open_file(&mut self, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        tx.open_file(
            FileDialogOptions {
                title: "Open drawing".into(),
                ..Default::default()
            }
            .filter("OpenDraw", &["json"]),
            |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => {
                    // Flush before reading, including when reopening the current file.
                    if let Some(p) = &s.persistence
                        && let Err(e) = p.flush()
                    {
                        s.error = Some(format!(
                            "Save the current drawing as a copy before switching: {e}"
                        ));
                        return;
                    }
                    match persistence::load(&path) {
                        Ok((document, Some(bytes))) => {
                            s.request_document_action(DocumentAction::Open {
                                path,
                                document,
                                bytes: Some(bytes),
                            })
                        }
                        Ok((_, None)) => {
                            s.error = Some("The selected drawing no longer exists.".into())
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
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
        self.file = Some(path.clone());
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
        self.settle_text();
        if self.gesture.is_some() || self.modal != Modal::None {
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

    /// Writes the drawing to `path`, a new file. `embed` says whether its images go in the file;
    /// the drawing takes that setting, and its images move to where it keeps them.
    pub(super) fn save_named(&mut self, path: PathBuf, embed: bool) -> Result<(), String> {
        if self.file.as_ref() == Some(&path) && embed == self.store.document.embed_assets {
            return self.save_current();
        }
        if let Some(p) = &self.persistence {
            // Save As is also the escape hatch for a conflicted original.
            let _ = p.flush();
        }
        if path.exists() {
            return Err("Choose a new file to avoid overwriting an existing drawing.".into());
        }
        let mut document = self.store.document.clone();
        document.embed_assets = embed;
        self.copy_assets(&path, embed)?;
        let written = persistence::embedded(&document, &self.assets.folders())?;
        let bytes = persistence::create_new(&path, &written)?
            .ok_or("Choose a new file to avoid overwriting an existing drawing.")?;
        if embed != self.store.document.embed_assets {
            // The file holds this setting now, so the drawing does too; it is one undo step.
            self.commit_without_save(document);
        }
        self.adopt_saved_file(path, bytes);
        Ok(())
    }

    pub fn save_as(&mut self, tx: &mut Tx) {
        self.save_as_with(tx, self.store.document.embed_assets);
    }

    /// Save As, into one file that holds every image the drawing uses.
    pub fn save_as_single(&mut self, tx: &mut Tx) {
        self.save_as_with(tx, true);
    }

    fn save_as_with(&mut self, tx: &mut Tx, embed: bool) {
        self.settle_text();
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let title = if embed {
            "Save drawing as a single file"
        } else {
            "Save drawing as"
        };
        tx.save_file(
            FileDialogOptions {
                title: title.into(),
                directory: drawings_directory().ok().filter(|p| p.is_dir()),
                file_name: Some("drawing.rune-canvas.json".into()),
                ..Default::default()
            }
            .filter("OpenDraw", &["json"]),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("rune-canvas.json");
                    }
                    if let Err(e) = s.save_named(path, embed) {
                        s.error = Some(e);
                    }
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    /// File > Embed images in file: turns the setting on or off for this drawing.
    pub fn toggle_embed_images(&mut self) {
        self.settle_text();
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        next.embed_assets = !next.embed_assets;
        self.commit(next);
    }

    /// File > Export: asks for a file, then writes the whole drawing in that format.
    pub fn export_as(&mut self, tx: &mut Tx, format: ExportFormat) {
        self.settle_text();
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        tx.save_file(
            FileDialogOptions {
                title: format.title().into(),
                file_name: Some(format!("drawing.{}", format.extension())),
                ..Default::default()
            }
            .filter(format.filter(), &[format.extension()]),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => {
                    if path.exists() {
                        s.error = Some(format!(
                            "Choose a new {} file to avoid overwriting an existing file.",
                            format.extension().to_uppercase()
                        ));
                        return;
                    }
                    let document = s.store.document.clone();
                    let folder = s.assets.folder().to_path_buf();
                    let dark = s.dark.get();
                    let tx = s.tx.clone();
                    let waker = s.waker.clone();
                    s.status = format!("Exporting {}…", format.extension().to_uppercase());
                    std::thread::spawn(move || {
                        let result = export_worker(&document, &folder, dark, path, format);
                        let _ = tx.send(Event::Exported(result));
                        ai::wake(&waker);
                    });
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }
}

/// The formats File > Export offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Png,
    Svg,
    Pdf,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Pdf => "pdf",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Png => "Export PNG",
            Self::Svg => "Export SVG",
            Self::Pdf => "Export PDF",
        }
    }

    fn filter(self) -> &'static str {
        match self {
            Self::Png => "PNG image",
            Self::Svg => "SVG drawing",
            Self::Pdf => "PDF document",
        }
    }
}

/// The picture an export makes: the content with a margin, at twice its size unless that is too
/// large for the GPU.
pub(super) struct Export {
    pub(super) view: [f32; 4],
    pub(super) size: [f32; 2],
    pub(super) scale: f32,
}

const EXPORT_PADDING: f32 = 32.0;
pub(super) const MAX_EXPORT_SIDE: f32 = 8_000.0;

pub(super) fn export_area(document: &Document) -> Result<Export, String> {
    let b =
        geometry::content_bounds(document, |_| true).ok_or("There is nothing to export yet.")?;
    // Screen-space texture and antialiasing need a few pixels even if a huge drawing
    // has to shrink; 32 world units alone can be much less than one pixel.
    let side = (b[2] - b[0]).max(b[3] - b[1]);
    let pad = EXPORT_PADDING.max(side * 4.0 / MAX_EXPORT_SIDE);
    let [x, y] = [b[0] - pad, b[1] - pad].map(f32::floor);
    let w = (b[2] + pad - x).ceil().max(64.0);
    let h = (b[3] + pad - y).ceil().max(64.0);
    // Huge drawings shrink to fit; very large ones also lose the double resolution.
    let shrink = (MAX_EXPORT_SIDE / w.max(h)).min(1.0);
    let size = [(w * shrink).round().max(1.0), (h * shrink).round().max(1.0)];
    Ok(Export {
        view: [x, y, w, h],
        size,
        scale: (MAX_EXPORT_SIDE / size[0].max(size[1])).clamp(1.0, 2.0),
    })
}

fn export_worker(
    document: &Document,
    assets: &Path,
    dark: bool,
    path: PathBuf,
    format: ExportFormat,
) -> Result<PathBuf, String> {
    let area = export_area(document)?;
    let parent = path.parent().ok_or("The file has no parent directory")?;
    let temp = parent.join(format!(
        ".opendraw-{}.{}",
        uuid::Uuid::new_v4().simple(),
        format.extension()
    ));
    let temp_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("opendraw-export");
    std::fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let scene = temp_dir.join(format!("{}.json", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<PathBuf, String> {
        std::fs::write(
            &scene,
            serde_json::to_vec(document).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let mut command =
            std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        command
            .args([
                "--headless-document",
                &scene.to_string_lossy(),
                "--canvas-only",
                "--plain",
                "--view",
                &area.view.map(|n| n.to_string()).join(","),
                "--size",
                &format!("{}x{}", area.size[0], area.size[1]),
                "--theme",
                if dark { "dark" } else { "light" },
            ])
            .arg("--assets")
            .arg(assets);
        match format {
            ExportFormat::Png => {
                command
                    .args([
                        "--snap",
                        &temp.to_string_lossy(),
                        "--frames",
                        "1",
                        "--scale",
                    ])
                    .arg(area.scale.to_string());
            }
            // The export flag writes the file itself and needs no window.
            ExportFormat::Svg | ExportFormat::Pdf => {
                command.arg("--export").arg(&temp);
            }
        }
        let output = command
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() || !temp.is_file() {
            let error = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Could not write the {}: {}",
                format.extension().to_uppercase(),
                error.trim()
            ));
        }
        // A hard link is atomic and refuses to replace a file created after the dialog closed.
        std::fs::hard_link(&temp, &path)
            .map_err(|e| format!("Cannot save the {}: {e}", format.extension().to_uppercase()))?;
        Ok(path)
    })();
    let _ = std::fs::remove_file(scene);
    let _ = std::fs::remove_file(temp);
    result
}

/// The drawing, or only the elements in `only`, as PNG bytes. Drawn by this program in snapshot
/// mode, the same way File > Export > PNG draws it.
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
    let temp_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("opendraw-export");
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
            std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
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
            eprintln!("OpenDraw: closing without keeping the unsaved drawing: {e}");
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
    if s.modal == Modal::Text {
        s.finish_text(false);
        if s.modal == Modal::Text && s.persistence.is_some() {
            let text = s.edit.text.clone();
            match first_accepting(dirs, |dir| persistence::save_text_recovery(dir, &text)) {
                Ok(path) => eprintln!("OpenDraw: unsaved text recovered to {}", path.display()),
                Err(e) => failures.push(format!("could not recover the unsaved text: {e}")),
            }
        }
    }
    // A drawing with a file is saved by its autosave, which closing flushes. An untitled drawing is
    // never written until the user saves it.
    let flushed = s.persistence.as_ref().map_or(Ok(()), Persistence::flush);
    if let Err(e) = flushed {
        match first_accepting(dirs, |dir| {
            persistence::save_recovery(dir, &s.store.document, Some(&s.assets))
        }) {
            Ok(path) => eprintln!("OpenDraw: {e}; recovered the drawing to {}", path.display()),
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
    if !std::mem::take(&mut s.recovery.kept_for_close)
        && let Err(e) = keep_unsaved_work(s, &super::recovery::close_recovery_dirs())
    {
        eprintln!("OpenDraw: {e}");
    }
    s.cancel_ai();
    // Removes the private image folder of a drawing that was never saved.
    drop(std::mem::replace(&mut s.assets, Assets::untitled()));
}
