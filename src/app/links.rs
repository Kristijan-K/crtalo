//! Editor state, commands, trust gate, and background launch polling for element links.

use super::{AppState, Modal};
use crate::links;
use crate::links_os::{self, LaunchOutcome, ResolvedFile};
use crate::scene::{Element, ElementLink, LinkTarget};
use rune::{TextEdit, Tx};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

/// Which tab is active in `Modal::LinkEditor`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkEditorTab {
    #[default]
    Web,
    File,
}

/// Form state for `Modal::LinkEditor`.
pub struct LinkEditorForm {
    pub element_id: String,
    pub tab: LinkEditorTab,
    pub url: TextEdit,
    pub path: TextEdit,
    pub line: TextEdit,
    pub column: TextEdit,
    pub label: TextEdit,
    pub keep_relative: bool,
    pub has_existing: bool,
    pub error: Option<String>,
}

/// State for `Modal::ConfirmOpenLink`.
#[derive(Clone, Debug)]
pub struct LinkConfirmState {
    pub element_id: String,
    pub target_display: String,
    pub reason: String,
    pub command_preview: String,
    pub pending: PendingOpen,
}

#[derive(Clone, Debug)]
pub enum PendingOpen {
    Web { url: String },
    File {
        resolved: ResolvedFile,
        line: Option<u32>,
        column: Option<u32>,
        end_line: Option<u32>,
    },
}

/// Boxed per-window link state (keeps `AppState` compact).
pub struct LinkUi {
    pub editor: Option<LinkEditorForm>,
    pub confirm: Option<LinkConfirmState>,
    /// Element id whose corner link badge is currently under the pointer.
    pub hovered_badge: Option<String>,
    /// Element id under the pointer while Ctrl/Cmd is held and the element has a link.
    pub ctrl_hovered_link: Option<String>,
    /// Hovered linked element during presentation mode.
    pub present_hovered: Option<String>,
    pub outcomes_tx: Sender<LaunchOutcome>,
    pub outcomes_rx: Receiver<LaunchOutcome>,
    /// Last view-computed rects of visible link badges `[x0, y0, x1, y1]` in overlay space,
    /// for hit-testing (offset by `camera.pan_delta()` in the tiled view).
    pub badge_rects: std::cell::RefCell<Vec<(String, [f32; 4])>>,
    /// Whether any corner link badges were rendered on the last frame (blocks live-only zoom).
    pub badges_shown: Cell<bool>,
    /// Whether the link hover tooltip was rendered on the last frame (avoids extra rebuilds).
    pub tooltip_shown: Cell<bool>,
    #[cfg(test)]
    pub test_opened_urls: Vec<String>,
    #[cfg(test)]
    pub test_opened_files: Vec<links_os::EditorInvocation>,
}

impl Default for LinkUi {
    fn default() -> Self {
        let (outcomes_tx, outcomes_rx) = mpsc::channel();
        Self {
            editor: None,
            confirm: None,
            hovered_badge: None,
            ctrl_hovered_link: None,
            present_hovered: None,
            outcomes_tx,
            outcomes_rx,
            badge_rects: std::cell::RefCell::new(Vec::new()),
            badges_shown: Cell::new(false),
            tooltip_shown: Cell::new(false),
            #[cfg(test)]
            test_opened_urls: Vec::new(),
            #[cfg(test)]
            test_opened_files: Vec::new(),
        }
    }
}

impl LinkUi {
    pub fn link_hover_active(&self) -> bool {
        self.hovered_badge.is_some() || self.ctrl_hovered_link.is_some()
    }
}

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf())
}

/// Converts an absolute picked file path into a relative path if it lives inside the
/// drawing folder or project root (preferred for portable `.rune-canvas.json` files).
pub fn relativize_picked_path(picked: &Path, drawing_file: Option<&Path>) -> String {
    let Some(drawing) = drawing_file else {
        return picked.to_string_lossy().into_owned();
    };
    let project_root = crate::app::projects::project_root_for(drawing);
    let drawing_dir = drawing.parent();
    for base in [project_root.as_deref(), drawing_dir].into_iter().flatten() {
        if let Ok(rel) = picked.strip_prefix(base) {
            let s = rel.to_string_lossy().replace('\\', "/");
            if !s.is_empty() {
                return s;
            }
        }
    }
    picked.to_string_lossy().into_owned()
}

impl AppState {
    pub(crate) fn can_edit_link(&self) -> bool {
        if self.selected.len() != 1 {
            return false;
        }
        let id = &self.selected[0];
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id)
            .is_some_and(|e| !e.locked)
    }

    pub(crate) fn can_open_link(&self) -> bool {
        if self.selected.len() != 1 {
            return false;
        }
        let id = &self.selected[0];
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id)
            .is_some_and(|e| links::effective_link(e).is_some())
    }

    pub(crate) fn can_remove_link(&self) -> bool {
        self.selected.iter().any(|id| {
            self.store
                .document
                .elements
                .iter()
                .find(|e| &e.id == id)
                .is_some_and(|e| !e.locked && e.link.is_some())
        })
    }

    /// Opens `Modal::LinkEditor` for the currently selected element.
    pub fn open_link_editor(&mut self) {
        if self.selected.len() != 1 {
            return;
        }
        let id = self.selected[0].clone();
        let Some(element) = self.store.document.elements.iter().find(|e| e.id == id) else {
            return;
        };
        if element.locked {
            self.error = Some("Unlock this element to edit its link.".into());
            return;
        }
        let existing = links::effective_link(element);
        let (tab, url, path, line, col, label, has_existing) = match existing {
            Some(ElementLink {
                target: LinkTarget::Web { url },
                label,
            }) => (
                LinkEditorTab::Web,
                url,
                String::new(),
                String::new(),
                String::new(),
                label.unwrap_or_default(),
                element.link.is_some(),
            ),
            Some(ElementLink {
                target:
                    LinkTarget::File {
                        path,
                        line,
                        column,
                        end_line,
                    },
                label,
            }) => (
                LinkEditorTab::File,
                String::new(),
                match (line, column, end_line) {
                    (Some(l), None, Some(e)) if e > l => format!("{path}:{l}-{e}"),
                    _ => path,
                },
                line.map_or_else(String::new, |v| v.to_string()),
                column.map_or_else(String::new, |v| v.to_string()),
                label.unwrap_or_default(),
                element.link.is_some(),
            ),
            None => (
                LinkEditorTab::Web,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                false,
            ),
        };

        let mut url_edit = TextEdit::new(&url);
        let mut path_edit = TextEdit::new(&path);
        if tab == LinkEditorTab::Web {
            url_edit.focused = true;
        } else {
            path_edit.focused = true;
        }

        self.popover = None;
        self.context_menu = None;
        self.link_ui.editor = Some(LinkEditorForm {
            element_id: id,
            tab,
            url: url_edit,
            path: path_edit,
            line: TextEdit::new(&line),
            column: TextEdit::new(&col),
            label: TextEdit::new(&label),
            keep_relative: true,
            has_existing,
            error: None,
        });
        self.modal = Modal::LinkEditor;
    }

    pub fn close_link_editor(&mut self) {
        self.link_ui.editor = None;
        if self.modal == Modal::LinkEditor {
            self.modal = Modal::None;
        }
    }

    pub fn save_link_editor(&mut self) -> bool {
        let Some(form) = self.link_ui.editor.as_ref() else {
            return false;
        };
        let label_opt = Some(form.label.text.as_str());
        let parsed = match form.tab {
            LinkEditorTab::Web => links::parse_web_input(&form.url.text, label_opt),
            LinkEditorTab::File => {
                let line = match form.line.text.trim() {
                    "" => None,
                    s => match s.parse::<u32>() {
                        Ok(n) => Some(n),
                        Err(_) => {
                            if let Some(f) = self.link_ui.editor.as_mut() {
                                f.error = Some("Line must be a positive number.".into());
                            }
                            return false;
                        }
                    },
                };
                let col = match form.column.text.trim() {
                    "" => None,
                    s => match s.parse::<u32>() {
                        Ok(n) => Some(n),
                        Err(_) => {
                            if let Some(f) = self.link_ui.editor.as_mut() {
                                f.error = Some("Column must be a positive number.".into());
                            }
                            return false;
                        }
                    },
                };
                links::parse_file_input(&form.path.text, line, col, label_opt)
            }
        };

        let link = match parsed {
            Ok(l) => l,
            Err(msg) => {
                if let Some(f) = self.link_ui.editor.as_mut() {
                    f.error = Some(msg);
                }
                return false;
            }
        };
        let element_id = form.element_id.clone();
        self.set_link_on_element(&element_id, Some(link));
        self.close_link_editor();
        true
    }

    pub fn remove_link_from_editor(&mut self) {
        let Some(element_id) = self.link_ui.editor.as_ref().map(|f| f.element_id.clone()) else {
            return;
        };
        self.set_link_on_element(&element_id, None);
        self.close_link_editor();
    }

    pub fn pick_file_for_link(&mut self, tx: &mut Tx) {
        let directory = self
            .file
            .as_deref()
            .and_then(|f| f.parent())
            .map(Path::to_path_buf);
        tx.open_file(
            rune::FileDialogOptions {
                title: "Choose file to link".into(),
                directory,
                ..Default::default()
            },
            |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => {
                    if let Some(form) = s.link_ui.editor.as_mut() {
                        let value = if form.keep_relative {
                            relativize_picked_path(&path, s.file.as_deref())
                        } else {
                            path.to_string_lossy().into_owned()
                        };
                        form.path = TextEdit::new(&value);
                        form.tab = LinkEditorTab::File;
                        form.error = None;
                    }
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    /// Updates `element.link` as a single undoable commit.
    pub fn set_link_on_element(&mut self, element_id: &str, link: Option<ElementLink>) {
        if let Some(ref l) = link
            && let Err(e) = links::validate_link(l)
        {
            self.error = Some(e);
            return;
        }
        let mut next = self.store.document.clone();
        let Some(el) = next.elements.iter_mut().find(|e| e.id == element_id) else {
            return;
        };
        if el.link == link {
            return;
        }
        el.link = link;
        self.commit(next);
    }

    pub fn remove_selected_links(&mut self) {
        let selected = self.selected.clone();
        let mut next = self.store.document.clone();
        let mut changed = false;
        for el in &mut next.elements {
            if !el.locked && selected.contains(&el.id) && el.link.is_some() {
                el.link = None;
                changed = true;
            }
        }
        if changed {
            self.commit(next);
        }
    }

    pub fn copy_selected_link(&mut self, tx: &mut Tx) {
        let Some(id) = self.selected.first().cloned() else {
            return;
        };
        let Some(link) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(links::effective_link)
        else {
            return;
        };
        let text = links::copy_text(&link);
        tx.copy(&text);
        self.error = None;
    }

    /// Triggers opening the effective link of `element_id` with full validation & trust gate.
    pub fn trigger_element_link(&mut self, element_id: &str, tx: &mut Tx) {
        let Some(link) = self
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == element_id)
            .and_then(links::effective_link)
        else {
            return;
        };
        self.error = None;

        match link.target {
            LinkTarget::Web { url } => {
                if let Err(e) = links::validate_web_url(&url) {
                    self.error = Some(e);
                    return;
                }
                if self.settings.links.confirm_insecure_http && links::is_insecure_remote_http(&url)
                {
                    self.link_ui.confirm = Some(LinkConfirmState {
                        element_id: element_id.to_string(),
                        target_display: url.clone(),
                        reason: "This link uses unencrypted http:// rather than https://.".into(),
                        command_preview: format!("Default browser → {url}"),
                        pending: PendingOpen::Web { url },
                    });
                    self.modal = Modal::ConfirmOpenLink;
                    return;
                }
                self.dispatch_web_url(&url, tx);
            }
            LinkTarget::File {
                path,
                line,
                column,
                end_line,
            } => {
                let home = home_dir();
                let resolved =
                    match links_os::resolve_file_path(&path, self.file.as_deref(), home.as_deref())
                    {
                        Ok(r) => r,
                        Err(e) => {
                            self.error = Some(e.message());
                            return;
                        }
                    };
                let env = links_os::SystemEnv;
                let inv = match links_os::resolve_editor(
                    &resolved,
                    line,
                    column,
                    end_line,
                    &self.settings.links,
                    &env,
                ) {
                    Ok(i) => i,
                    Err(e) => {
                        self.error = Some(e.message());
                        return;
                    }
                };
                if links_os::needs_file_confirmation(
                    &resolved,
                    &self.settings.links,
                    self.collab.is_active(),
                ) {
                    let mut reasons = Vec::new();
                    if self.collab.is_active() {
                        reasons.push("shared live drawing");
                    }
                    if resolved.is_executable || resolved.is_dangerous_ext {
                        reasons.push("executable or script file");
                    }
                    if !resolved.within_project {
                        reasons.push("outside this project");
                    }
                    let reason = format!(
                        "Confirm opening ({}) in {}:",
                        reasons.join(", "),
                        inv.display_name
                    );
                    self.link_ui.confirm = Some(LinkConfirmState {
                        element_id: element_id.to_string(),
                        target_display: resolved.canonical.display().to_string(),
                        reason,
                        command_preview: inv.command_preview(),
                        pending: PendingOpen::File {
                            resolved,
                            line,
                            column,
                            end_line,
                        },
                    });
                    self.modal = Modal::ConfirmOpenLink;
                    return;
                }
                self.dispatch_file_editor(element_id.to_string(), inv);
            }
        }
    }

    pub fn confirm_open_link(&mut self, tx: &mut Tx) {
        let Some(confirm) = self.link_ui.confirm.take() else {
            return;
        };
        if self.modal == Modal::ConfirmOpenLink {
            self.modal = Modal::None;
        }
        match confirm.pending {
            PendingOpen::Web { url } => {
                self.dispatch_web_url(&url, tx);
            }
            PendingOpen::File {
                resolved,
                line,
                column,
                end_line,
            } => {
                let env = links_os::SystemEnv;
                match links_os::resolve_editor(
                    &resolved,
                    line,
                    column,
                    end_line,
                    &self.settings.links,
                    &env,
                ) {
                    Ok(inv) => self.dispatch_file_editor(confirm.element_id, inv),
                    Err(e) => self.error = Some(e.message()),
                }
            }
        }
    }

    pub fn cancel_open_link(&mut self) {
        self.link_ui.confirm = None;
        if self.modal == Modal::ConfirmOpenLink {
            self.modal = Modal::None;
        }
    }

    fn dispatch_web_url(&mut self, url: &str, tx: &mut Tx) {
        #[cfg(test)]
        {
            let _ = tx;
            self.link_ui.test_opened_urls.push(url.to_string());
        }
        #[cfg(not(test))]
        {
            if let Err(e) = tx.open_url(url) {
                self.error = Some(format!("Could not open browser: {e:?}"));
            }
        }
    }

    fn dispatch_file_editor(&mut self, element_id: String, inv: links_os::EditorInvocation) {
        #[cfg(test)]
        {
            let _ = element_id;
            self.link_ui.test_opened_files.push(inv);
        }
        #[cfg(not(test))]
        {
            links_os::spawn_editor_async(
                element_id,
                inv,
                self.link_ui.outcomes_tx.clone(),
                self.waker.clone(),
            );
        }
    }

    /// Drains outcomes from background editor spawn workers.
    pub fn poll_link_outcomes(&mut self) -> bool {
        let mut changed = false;
        while let Ok(outcome) = self.link_ui.outcomes_rx.try_recv() {
            changed = true;
            if let Err(msg) = outcome.result {
                self.error = Some(msg);
            }
        }
        changed
    }

    /// Screen-space badge hit-test against rects populated by the last view render.
    pub fn badge_at_screen(&self, screen: [f32; 2]) -> Option<String> {
        let [dx, dy] = if self.tiled_view() {
            self.camera.pan_delta().get()
        } else {
            [0.0, 0.0]
        };
        let rects = self.link_ui.badge_rects.borrow();
        for (id, r) in rects.iter().rev() {
            if screen[0] >= r[0] + dx
                && screen[0] <= r[2] + dx
                && screen[1] >= r[1] + dy
                && screen[1] <= r[3] + dy
            {
                return Some(id.clone());
            }
        }
        None
    }

    /// Updates link hover state on pointer move; returns true if the view should rebuild.
    pub fn update_link_hover(&mut self, screen: [f32; 2], mods: rune::Mods) -> bool {
        let new_badge = if self.tool == super::command::Tool::Select && self.modal == Modal::None {
            self.badge_at_screen(screen)
        } else {
            None
        };
        let new_ctrl = if self.tool == super::command::Tool::Select
            && self.modal == Modal::None
            && (mods.ctrl || mods.cmd)
            && !mods.shift
            && !mods.alt
            && new_badge.is_none()
        {
            let world = self.screen_to_world(screen[0], screen[1]);
            crate::geometry::hit_where(&self.store.document, world[0], world[1], |e| !e.hidden)
                .and_then(|id| {
                    self.store
                        .document
                        .elements
                        .iter()
                        .find(|e| e.id == id && links::effective_link(e).is_some())
                        .map(|e| e.id.clone())
                })
        } else {
            None
        };

        let changed = new_badge != self.link_ui.hovered_badge
            || new_ctrl != self.link_ui.ctrl_hovered_link;
        self.link_ui.hovered_badge = new_badge;
        self.link_ui.ctrl_hovered_link = new_ctrl;
        changed
    }

    /// Returns the linked element at a world coordinate, if any.
    pub fn linked_element_at(&self, world: [f32; 2]) -> Option<&Element> {
        let id = crate::geometry::hit_where(&self.store.document, world[0], world[1], |e| !e.hidden)?;
        self.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id && links::effective_link(e).is_some())
    }
}
