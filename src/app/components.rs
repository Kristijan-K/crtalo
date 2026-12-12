//! Component commands for the editor: make a master from the selection, insert
//! linked instances, update them from their masters, adopt an instance back into
//! its master, reset overrides, and detach. Each is one commit (one undo step)
//! through the pure operations in crate::components. The Components library
//! panel (view/components_panel.rs) drives the picker, parameter, port, token
//! and style operations here; set_selected_component_param is the same core
//! without a panel.
use super::{AppState, Modal, Popover};
use crate::components::{self, ParamKind, ParamValue};
use crate::scene::Document;
use rune::{FileDialogOptions, TextEdit, Tx};
use std::collections::HashSet;
use std::path::PathBuf;

fn templatable(kind: &str) -> bool {
    !matches!(kind, "scene" | "frame" | "lane")
}

/// Window state for the Components library panel: which master the picker shows,
/// the half-typed names and values, and the library file waiting for its import
/// choice. Never saved and never undoable; every change it makes to the drawing
/// is one `commit` (one undo step) through crate::components.
#[derive(Clone)]
pub struct PendingLibraryImport {
    /// The chosen library file.
    pub path: PathBuf,
    /// The exact JSON text read for the preview. Applying imports this text,
    /// and refuses (asking for a fresh preview) when the file on disk no
    /// longer holds it.
    pub text: String,
    /// The parsed library, as the preview shows it.
    pub library: components::ComponentLibrary,
    /// Pictures the imported masters need that are in neither the sibling assets
    /// folder, this drawing's assets folder, nor the drawing itself.
    pub missing_assets: Vec<String>,
}

pub struct ComponentsPanelState {
    /// The master whose detail (ports, defaults) the panel shows, by id.
    pub selected_master: Option<String>,
    /// The name being typed for a new master from the selection.
    pub create_name: TextEdit,
    /// The master being renamed in place: its id and the name field.
    pub renaming_master: Option<(String, TextEdit)>,
    /// An instance parameter being edited: root element id, parameter name, field.
    pub editing_param: Option<(String, String, TextEdit)>,
    /// The new connection point being described for the selected master.
    pub new_port_name: TextEdit,
    pub new_port_x: TextEdit,
    pub new_port_y: TextEdit,
    /// The template element the new point sits on; None means the master root.
    pub new_port_template: Option<String>,
    /// The connection point being renamed: master id, its old name, the field.
    pub renaming_port: Option<(String, String, TextEdit)>,
    /// The token being defined by the panel fields.
    pub new_token_name: TextEdit,
    pub new_token_value: TextEdit,
    pub new_token_is_color: bool,
    /// The token being renamed / revalued in place.
    pub renaming_token: Option<(String, TextEdit)>,
    pub editing_token_value: Option<(String, TextEdit)>,
    /// The name being typed for a named style from the selection.
    pub new_style_name: TextEdit,
    /// A library file chosen but not yet imported (the preview is showing).
    pub pending_import: Option<PendingLibraryImport>,
    /// How the pending import resolves names that already exist here.
    pub import_conflict: components::ImportConflict,
    /// A master whose deletion waits for a second, confirming click.
    pub confirm_delete_master: Option<String>,
}

impl Default for ComponentsPanelState {
    fn default() -> Self {
        Self {
            selected_master: None,
            create_name: TextEdit::new(""),
            renaming_master: None,
            editing_param: None,
            new_port_name: TextEdit::new(""),
            new_port_x: TextEdit::new(""),
            new_port_y: TextEdit::new(""),
            new_port_template: None,
            renaming_port: None,
            new_token_name: TextEdit::new(""),
            new_token_value: TextEdit::new(""),
            new_token_is_color: true,
            renaming_token: None,
            editing_token_value: None,
            new_style_name: TextEdit::new(""),
            pending_import: None,
            import_conflict: components::ImportConflict::Rename,
            confirm_delete_master: None,
        }
    }
}

/// The sibling assets folder of a library file, as in crate::components.
fn library_assets_folder(file: &std::path::Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".assets");
    PathBuf::from(name)
}

/// How a parameter value is shown in its edit field.
fn param_value_text(value: &ParamValue) -> String {
    match value {
        ParamValue::Text(s) => s.clone(),
        ParamValue::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        ParamValue::Bool(b) => b.to_string(),
    }
}

/// Reads the field text of one parameter back as a value of its kind.
fn param_value_from_text(kind: ParamKind, text: &str) -> Result<ParamValue, String> {
    match kind {
        ParamKind::Text | ParamKind::Color => Ok(ParamValue::Text(text.trim().to_owned())),
        ParamKind::Number => text
            .trim()
            .parse::<f64>()
            .map(ParamValue::Number)
            .map_err(|_| format!("{text:?} is not a number")),
        ParamKind::Bool => match text.trim() {
            "true" | "1" => Ok(ParamValue::Bool(true)),
            "false" | "0" => Ok(ParamValue::Bool(false)),
            other => Err(format!("{other:?} is not true or false")),
        },
    }
}

impl AppState {
    /// The selection expanded for component making: the selected elements, their
    /// descendants, and everything sharing a group with them, in document order.
    fn expanded_component_selection(&self) -> Vec<String> {
        let expanded = crate::objects::descendants(&self.store.document, &self.selected);
        let mut wanted: HashSet<String> = expanded.iter().cloned().collect();
        let groups: HashSet<String> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| self.selected.contains(&e.id))
            .filter_map(|e| e.group.clone())
            .collect();
        if !groups.is_empty() {
            for e in &self.store.document.elements {
                if e.group.as_ref().is_some_and(|g| groups.contains(g)) {
                    wanted.insert(e.id.clone());
                }
            }
        }
        self.store
            .document
            .elements
            .iter()
            .filter(|e| wanted.contains(&e.id))
            .map(|e| e.id.clone())
            .collect()
    }

    /// Whether the selection holds anything a component can be made from.
    pub fn can_create_component(&self) -> bool {
        self.expanded_component_selection().iter().any(|id| {
            self.store
                .document
                .elements
                .iter()
                .find(|e| e.id == *id)
                .is_some_and(|e| templatable(&e.kind))
        })
    }

    fn component_name(&self) -> String {
        let mut n = self.store.document.components.len() + 1;
        loop {
            let candidate = format!("Component {n}");
            if components::master_by_name(&self.store.document, &candidate).is_none() {
                return candidate;
            }
            n += 1;
        }
    }

    fn select_instance_group(&mut self, group: &str) {
        if let Some(info) = components::instances(&self.store.document, None)
            .into_iter()
            .find(|i| i.group == group)
        {
            self.selected = components::instance_elements(&self.store.document, &info.group)
                .into_iter()
                .map(|e| e.id.clone())
                .collect();
        }
    }

    /// Makes a reusable component from the selection and replaces the selection,
    /// in place, with a linked instance of it.
    pub fn create_component_from_selection(&mut self) {
        self.create_component_from_selection_named("");
    }

    /// Makes a master from the selection under `name` (an auto name when blank)
    /// and shows it in the library panel.
    pub fn create_component_from_selection_named(&mut self, name: &str) {
        if self.gesture_active() || self.modal != super::Modal::None || !self.can_create_component()
        {
            return;
        }
        let ids = self.expanded_component_selection();
        let name = if name.trim().is_empty() {
            self.component_name()
        } else {
            name.trim().to_owned()
        };
        let mut next = self.store.document.clone();
        match components::create_master_and_replace(&mut next, &name, &ids, Vec::new()) {
            Ok((master_id, root_id)) => {
                let group = components::locate_instance(&next, &root_id).map(|i| i.group);
                if self.commit(next) {
                    self.status = format!("Component {name} created");
                    self.components_panel.selected_master = Some(master_id);
                    self.components_panel.create_name = TextEdit::new("");
                    if let Some(group) = group {
                        self.select_instance_group(&group);
                    }
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Places a linked instance of a master at the pointer and selects it.
    pub fn insert_component(&mut self, master_id: &str) {
        if self.gesture_active() || self.modal != super::Modal::None {
            return;
        }
        let centre = self.cursor_world();
        let mut next = self.store.document.clone();
        match components::instantiate(&mut next, master_id, centre, &Default::default()) {
            Ok(ids) => {
                if self.commit(next) {
                    self.selected = ids;
                    self.tool = super::command::Tool::Select;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Places an instance of the most recently made master at the pointer.
    pub fn insert_latest_component(&mut self) {
        let Some(m) = self.store.document.components.last() else {
            return;
        };
        let id = m.id.clone();
        self.insert_component(&id);
    }

    /// Whether any selected element belongs to a component instance.
    pub fn has_selected_instance(&self) -> bool {
        self.selected_any(|e| e.component.is_some())
    }

    /// Whether the drawing holds an instance whose master is present to update from.
    pub fn has_updatable_instance(&self) -> bool {
        components::instances(&self.store.document, None)
            .iter()
            .any(|i| components::master(&self.store.document, &i.master_id).is_some())
    }

    fn selected_instance_roots(&self) -> Vec<(String, String)> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        for id in &self.selected {
            if let Some(info) = components::locate_instance(&self.store.document, id)
                && seen.insert(info.group.clone())
            {
                out.push((info.group, info.root_id));
            }
        }
        out
    }

    /// Updates the selected instances from their masters, keeping manual edits
    /// as overrides.
    pub fn update_selected_components(&mut self) {
        if self.gesture_active() || self.modal != super::Modal::None {
            return;
        }
        let roots = self.selected_instance_roots();
        if roots.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        for (_, root) in &roots {
            if let Err(e) = components::update_instance(&mut next, root) {
                self.error = Some(e);
                return;
            }
        }
        if self.commit(next) {
            self.status = "Components updated from their masters".into();
            if let Some((group, _)) = roots.first() {
                self.select_instance_group(group);
            }
        }
    }

    /// Updates every instance in the drawing from its master.
    pub fn update_all_components(&mut self) {
        if self.gesture_active() || self.modal != super::Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::update_all(&mut next, None) {
            Ok(count) => {
                if self.commit(next) {
                    self.status = format!("{count} component parts updated from their masters");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Writes the selected instance back into its master and updates every
    /// instance of that master from it.
    pub fn adopt_selected_component(&mut self) {
        if self.gesture_active() || self.modal != super::Modal::None {
            return;
        }
        let Some((group, root)) = self.selected_instance_roots().into_iter().next() else {
            return;
        };
        let mut next = self.store.document.clone();
        match components::adopt_to_master(&mut next, &root) {
            Ok(_master_id) => {
                let group = Some(group);
                if self.commit(next) {
                    self.status =
                        "Master updated from this instance; all its instances followed".into();
                    if let Some(group) = group {
                        self.select_instance_group(&group);
                    }
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Resets the selected instances to their masters exactly (parameters back to
    /// defaults, overrides cleared).
    pub fn reset_selected_components(&mut self) {
        if self.gesture_active() || self.modal != super::Modal::None {
            return;
        }
        let roots = self.selected_instance_roots();
        if roots.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        for (_, root) in &roots {
            if let Err(e) = components::reset_instance(&mut next, root) {
                self.error = Some(e);
                return;
            }
        }
        if self.commit(next) {
            self.status = "Components reset to their masters".into();
            if let Some((group, _)) = roots.first() {
                self.select_instance_group(group);
            }
        }
    }

    /// Detaches the selected instances: the elements stay, the master link goes.
    pub fn detach_selected_components(&mut self) {
        if self.gesture_active() || self.modal != super::Modal::None {
            return;
        }
        let roots = self.selected_instance_roots();
        if roots.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        for (_, root) in &roots {
            if let Err(e) = components::detach_instance(&mut next, root) {
                self.error = Some(e);
                return;
            }
        }
        if self.commit(next) {
            self.status = "Components detached; the elements are now ordinary shapes".into();
        }
    }

    /// Sets one parameter on the instance identified by any of its elements
    /// (usually its root) and re-derives it, keeping manual edits as overrides.
    /// One commit, so one undo step. Returns whether the change landed.
    pub fn set_component_param(&mut self, root_id: &str, name: &str, value: ParamValue) -> bool {
        if self.gesture_active() || self.modal != Modal::None {
            return false;
        }
        let group = components::locate_instance(&self.store.document, root_id).map(|i| i.group);
        let mut next = self.store.document.clone();
        match components::set_param(&mut next, root_id, name, value) {
            Ok(()) => {
                if self.commit(next) {
                    if let Some(group) = group {
                        self.select_instance_group(&group);
                    }
                    true
                } else {
                    false
                }
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }

    /// Sets one parameter on the first selected instance.
    #[allow(dead_code)] // The panel sets parameters on a named instance; this stays for tests.
    pub fn set_selected_component_param(&mut self, name: &str, value: ParamValue) {
        let Some(id) = self
            .selected
            .iter()
            .find(|id| {
                self.store
                    .document
                    .elements
                    .iter()
                    .any(|e| e.id == **id && e.component.is_some())
            })
            .cloned()
        else {
            return;
        };
        self.set_component_param(&id, name, value);
    }

    /// The instance holding the first selected element that belongs to one.
    pub fn selected_component_instance(&self) -> Option<components::InstanceInfo> {
        self.selected
            .iter()
            .find_map(|id| components::locate_instance(&self.store.document, id))
    }

    /// Opens the Components library panel, showing the selected instance's
    /// master when one is selected, else the last shown master that still
    /// exists, else the first master.
    pub fn open_components_library(&mut self) {
        if self.modal != Modal::None {
            return;
        }
        if let Some(info) = self.selected_component_instance() {
            self.components_panel.selected_master = Some(info.master_id);
        } else if self
            .components_panel
            .selected_master
            .as_ref()
            .is_none_or(|id| components::master(&self.store.document, id).is_none())
        {
            self.components_panel.selected_master =
                self.store.document.components.first().map(|m| m.id.clone());
        }
        self.popover = Some(Popover::Components);
    }

    /// Shows the Components library panel, or hides it when it is showing.
    pub fn toggle_components_library(&mut self) {
        if self.popover == Some(Popover::Components) {
            self.popover = None;
        } else {
            self.open_components_library();
        }
    }

    /// Places a linked instance of a master in the middle of the part of the
    /// canvas no panel covers, cascading repeats of the same master a little so
    /// each new one is visible, and selects it. The panel stays open.
    pub fn insert_component_at_view_centre(&mut self, master_id: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let [left, top, right, bottom] = self.unobstructed_canvas_rect();
        let centre = if right > left && bottom > top {
            let screen = [(left + right) / 2.0, (top + bottom) / 2.0];
            let mut centre = self.screen_to_world(screen[0], screen[1]);
            let placed = components::instances(&self.store.document, Some(master_id)).len();
            let offset = (placed % 5) as f32 * 36.0;
            centre[0] += offset;
            centre[1] += offset;
            centre
        } else {
            self.cursor_world()
        };
        let mut next = self.store.document.clone();
        match components::instantiate(&mut next, master_id, centre, &Default::default()) {
            Ok(ids) => {
                if self.commit(next) {
                    self.selected = ids;
                    self.tool = super::command::Tool::Select;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Updates every instance of one master from it, keeping manual edits.
    pub fn update_master_components(&mut self, master_id: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let Some(name) =
            components::master(&self.store.document, master_id).map(|m| m.name.clone())
        else {
            return;
        };
        let mut next = self.store.document.clone();
        match components::update_all(&mut next, Some(master_id)) {
            Ok(count) => {
                if self.commit(next) {
                    self.status = format!("{count} parts of {name} updated from their master");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Starts renaming a master in its panel row.
    pub fn begin_rename_master(&mut self, master_id: &str) {
        let Some(name) =
            components::master(&self.store.document, master_id).map(|m| m.name.clone())
        else {
            return;
        };
        self.components_panel.renaming_master = Some((master_id.to_owned(), TextEdit::new(name)));
    }

    /// Applies the name typed in a master row's rename field.
    pub fn apply_master_rename_edit(&mut self) {
        let Some((master_id, edit)) = self.components_panel.renaming_master.take() else {
            return;
        };
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::rename_master(&mut next, &master_id, &edit.text) {
            Ok(()) => {
                let name = edit.text.trim().to_owned();
                if self.commit(next) {
                    self.status = format!("Component renamed to {name}");
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.components_panel.renaming_master = Some((master_id, edit));
            }
        }
    }

    /// Deletes a master. Its instances stay as detached ordinary elements;
    /// undoing brings the master and the links back.
    pub fn delete_master_ui(&mut self, master_id: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let Some(name) =
            components::master(&self.store.document, master_id).map(|m| m.name.clone())
        else {
            return;
        };
        let mut next = self.store.document.clone();
        match components::delete_master(&mut next, master_id) {
            Ok(detached) => {
                if self.commit(next) {
                    self.status = format!(
                        "Component {name} deleted; its {detached} parts are ordinary shapes now"
                    );
                    if self.components_panel.selected_master.as_deref() == Some(master_id) {
                        self.components_panel.selected_master = None;
                    }
                    self.components_panel.confirm_delete_master = None;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Puts one instance parameter into its edit field, filled with the value
    /// the instance actually has (its own, or the master default).
    pub fn begin_edit_component_param(&mut self, root_id: &str, name: &str) {
        let document = &self.store.document;
        let Some(info) = components::locate_instance(document, root_id) else {
            return;
        };
        let Some(master) = components::master(document, &info.master_id) else {
            return;
        };
        let Some(def) = master.parameters.iter().find(|p| p.name == name) else {
            return;
        };
        let current = info
            .params
            .get(name)
            .cloned()
            .unwrap_or_else(|| def.default.clone());
        self.components_panel.editing_param = Some((
            root_id.to_owned(),
            name.to_owned(),
            TextEdit::new(param_value_text(&current)),
        ));
    }

    /// Applies the parameter value typed in the panel.
    pub fn apply_component_param_edit(&mut self) {
        let Some((root_id, name, edit)) = self.components_panel.editing_param.take() else {
            return;
        };
        let kind = components::locate_instance(&self.store.document, &root_id).and_then(|info| {
            components::master(&self.store.document, &info.master_id)
                .and_then(|m| m.parameters.iter().find(|p| p.name == name).map(|d| d.kind))
        });
        let Some(kind) = kind else { return };
        match param_value_from_text(kind, &edit.text) {
            Ok(value) => {
                if self.set_component_param(&root_id, &name, value) {
                    self.status = format!("Parameter {name} set");
                } else if self.error.is_none() {
                    self.components_panel.editing_param = Some((root_id, name, edit));
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.components_panel.editing_param = Some((root_id, name, edit));
            }
        }
    }

    /// Leaves a parameter edit without changing the instance.
    pub fn cancel_component_param_edit(&mut self) {
        self.components_panel.editing_param = None;
    }

    /// Adds the connection point described in the panel fields to a master:
    /// name, template element (the root unless one was picked) and fractions
    /// (blank means the right-middle point, 1 / 0.5).
    pub fn add_port_from_panel(&mut self, master_id: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let panel = &self.components_panel;
        let name = panel.new_port_name.text.clone();
        let parse = |text: &str, fallback: f32| -> Result<f32, String> {
            let text = text.trim();
            if text.is_empty() {
                Ok(fallback)
            } else {
                text.parse::<f32>()
                    .map_err(|_| format!("{text:?} is not a number from 0 to 1"))
            }
        };
        let (x, y) = match (
            parse(&panel.new_port_x.text, 1.0),
            parse(&panel.new_port_y.text, 0.5),
        ) {
            (Ok(x), Ok(y)) => (x, y),
            (Err(e), _) | (_, Err(e)) => {
                self.error = Some(e);
                return;
            }
        };
        let template_id = self.components_panel.new_port_template.clone().or_else(|| {
            components::master(&self.store.document, master_id).map(|m| m.root_template_id.clone())
        });
        let Some(template_id) = template_id else {
            return;
        };
        let mut next = self.store.document.clone();
        match components::add_port(&mut next, master_id, &name, &template_id, [x, y]) {
            Ok(()) => {
                if self.commit(next) {
                    self.status = format!("Connection point {} added", name.trim());
                    self.components_panel.new_port_name = TextEdit::new("");
                    self.components_panel.new_port_template = None;
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Picks (or unpicks) the template element the new connection point sits on.
    pub fn choose_new_port_template(&mut self, template_id: &str) {
        if self.components_panel.new_port_template.as_deref() == Some(template_id) {
            self.components_panel.new_port_template = None;
        } else {
            self.components_panel.new_port_template = Some(template_id.to_owned());
        }
    }

    /// Starts renaming one of a master's connection points.
    pub fn begin_rename_port(&mut self, master_id: &str, old: &str) {
        self.components_panel.renaming_port =
            Some((master_id.to_owned(), old.to_owned(), TextEdit::new(old)));
    }

    /// Applies the point name typed in the panel; connectors bound to the old
    /// name follow.
    pub fn apply_port_rename_edit(&mut self) {
        let Some((master_id, old, edit)) = self.components_panel.renaming_port.take() else {
            return;
        };
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::rename_port(&mut next, &master_id, &old, &edit.text) {
            Ok(()) => {
                if self.commit(next) {
                    self.status = format!("Connection point renamed to {}", edit.text.trim());
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.components_panel.renaming_port = Some((master_id, old, edit));
            }
        }
    }

    /// Removes a connection point. Connectors bound to it keep their place as
    /// plain fraction anchors.
    pub fn remove_port_ui(&mut self, master_id: &str, name: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::remove_port(&mut next, master_id, name) {
            Ok(()) => {
                if self.commit(next) {
                    self.status = format!("Connection point {name} removed");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Switches the new-token kind between colour and text.
    pub fn toggle_new_token_is_color(&mut self) {
        self.components_panel.new_token_is_color = !self.components_panel.new_token_is_color;
    }

    /// Defines the token typed into the panel fields.
    pub fn define_token_from_panel(&mut self) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let panel = &self.components_panel;
        let (name, value, kind) = (
            panel.new_token_name.text.clone(),
            panel.new_token_value.text.clone(),
            if panel.new_token_is_color {
                components::TokenKind::Color
            } else {
                components::TokenKind::Text
            },
        );
        let mut next = self.store.document.clone();
        match components::define_token(&mut next, &name, kind, &value) {
            Ok(()) => {
                if self.commit(next) {
                    self.status = format!("Token {} defined", name.trim());
                    self.components_panel.new_token_name = TextEdit::new("");
                    self.components_panel.new_token_value = TextEdit::new("");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Starts renaming a token in its panel row.
    pub fn begin_rename_token(&mut self, name: &str) {
        self.components_panel.renaming_token = Some((name.to_owned(), TextEdit::new(name)));
    }

    /// Applies the token name typed in the panel, references included.
    pub fn apply_token_rename_edit(&mut self) {
        let Some((old, edit)) = self.components_panel.renaming_token.take() else {
            return;
        };
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::rename_token(&mut next, &old, &edit.text) {
            Ok(()) => {
                if self.commit(next) {
                    self.status = format!("Token renamed to {}", edit.text.trim());
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.components_panel.renaming_token = Some((old, edit));
            }
        }
    }

    /// Starts editing a token's value in its panel row.
    pub fn begin_token_value_edit(&mut self, name: &str) {
        let Some(value) = components::token(&self.store.document, name).map(|t| t.value.clone())
        else {
            return;
        };
        self.components_panel.editing_token_value = Some((name.to_owned(), TextEdit::new(value)));
    }

    /// Applies the token value typed in the panel; styles and instances that
    /// use the token re-resolve in the same undo step.
    pub fn apply_token_value_edit(&mut self) {
        let Some((name, edit)) = self.components_panel.editing_token_value.take() else {
            return;
        };
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::set_token(&mut next, &name, &edit.text) {
            Ok(changed) => {
                if self.commit(next) {
                    self.status = format!("Token {name} updated ({changed} styles re-resolved)");
                }
            }
            Err(e) => {
                self.error = Some(e);
                self.components_panel.editing_token_value = Some((name, edit));
            }
        }
    }

    /// Deletes a token no named style references.
    pub fn delete_token_ui(&mut self, name: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::delete_token(&mut next, name) {
            Ok(()) => {
                if self.commit(next) {
                    self.status = format!("Token {name} deleted");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// The first selected element a style can be taken from, with its style.
    fn selected_style_source(&self) -> Option<crate::scene::Style> {
        self.selected.iter().find_map(|id| {
            self.store
                .document
                .elements
                .iter()
                .find(|e| &e.id == id && e.kind != "scene")
                .map(|e| e.style.clone())
        })
    }

    /// Saves the selection's style as a named style under the panel name.
    pub fn define_named_style_from_panel(&mut self) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let Some(style) = self.selected_style_source() else {
            self.error = Some("Select a shape to save its style".into());
            return;
        };
        let name = self.components_panel.new_style_name.text.clone();
        let mut next = self.store.document.clone();
        match components::define_named_style(&mut next, &name, &style) {
            Ok(_id) => {
                if self.commit(next) {
                    self.status = format!("Style {} saved", name.trim());
                    self.components_panel.new_style_name = TextEdit::new("");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Applies a named style to the selection (component overrides still win
    /// on instance elements).
    pub fn apply_named_style_to_selection(&mut self, style_id: &str) {
        if self.gesture_active() || self.modal != Modal::None || self.selected.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        match components::apply_named_style(&mut next, &self.selected.clone(), style_id) {
            Ok(count) => {
                if self.commit(next) {
                    self.status = format!("Style applied to {count} elements");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Redefines a named style from the selection's style, keeping its name;
    /// every element that uses it re-resolves in the same undo step.
    pub fn update_named_style_from_selection(&mut self, style_id: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let Some(style) = self.selected_style_source() else {
            self.error = Some("Select a shape to update the style from".into());
            return;
        };
        let Some(existing) = components::named_style(&self.store.document, style_id).cloned()
        else {
            return;
        };
        let updated =
            components::NamedStyle::from_style(style_id.to_owned(), existing.name.clone(), &style);
        let mut next = self.store.document.clone();
        match components::update_named_style(&mut next, style_id, &updated) {
            Ok(changed) => {
                if self.commit(next) {
                    self.status = format!(
                        "Style {} updated ({changed} elements re-resolved)",
                        existing.name
                    );
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Deletes a named style. Elements keep their resolved look, without the link.
    pub fn remove_named_style_ui(&mut self, style_id: &str) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let mut next = self.store.document.clone();
        match components::remove_named_style(&mut next, style_id) {
            Ok(count) => {
                if self.commit(next) {
                    self.status = format!("Style deleted ({count} elements keep the look)");
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Drops the named-style link from the selection; the look stays.
    pub fn clear_style_ref_of_selection(&mut self) {
        if self.gesture_active() || self.modal != Modal::None || self.selected.is_empty() {
            return;
        }
        let mut next = self.store.document.clone();
        let count = components::clear_style_ref(&mut next, &self.selected.clone());
        if count > 0 && self.commit(next) {
            self.status = format!("Style link removed from {count} elements");
        }
    }

    /// Asks where to write a component library file: the given masters (all of
    /// them when the list is empty), with every token and style when full,
    /// else only the ones those masters reference. Pictures the masters use are
    /// copied into a sibling assets folder beside the file.
    pub fn export_component_library(&mut self, tx: &mut Tx, full: bool, master_ids: Vec<String>) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let document = &self.store.document;
        if document.components.is_empty()
            && document.tokens.is_empty()
            && document.named_styles.is_empty()
        {
            self.error = Some("This drawing has no components, tokens or styles to export".into());
            return;
        }
        let directory = self
            .file
            .as_deref()
            .and_then(|f| f.parent().map(|p| p.to_path_buf()));
        tx.save_file(
            FileDialogOptions {
                title: "Export component library".into(),
                directory,
                file_name: Some("components.crtalo-components.json".into()),
                ..Default::default()
            }
            .filter("Component libraries", &["json"]),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("json");
                    }
                    let source = s.assets.folder().to_path_buf();
                    let result = if full {
                        components::export_library_file_full(
                            &s.store.document,
                            &master_ids,
                            &path,
                            Some(&source),
                        )
                    } else {
                        components::export_library_file(
                            &s.store.document,
                            &master_ids,
                            &path,
                            Some(&source),
                        )
                    };
                    match result {
                        Ok(copied) => {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            s.status = format!(
                                "Component library exported to {name} ({copied} media files copied)"
                            );
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    /// Asks for a component library file to preview and import.
    pub fn choose_component_library_import(&mut self, tx: &mut Tx) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let directory = self
            .file
            .as_deref()
            .and_then(|f| f.parent().map(|p| p.to_path_buf()));
        tx.open_file(
            FileDialogOptions {
                title: "Import a component library".into(),
                directory,
                ..Default::default()
            }
            .filter("Component libraries", &["json"]),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => s.begin_component_library_import(path),
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    /// Reads and validates a library file and shows its preview in the panel,
    /// without changing the drawing. A file that is not a plain library, is too
    /// large, or names pictures that are nowhere to be found is refused here
    /// with the reason; the import itself is apply_component_library_import.
    pub fn begin_component_library_import(&mut self, path: PathBuf) {
        // A plain regular file only (never a link or a folder), size-capped;
        // the text read here is the text Apply imports, byte for byte.
        let text = match components::read_library_file(&path) {
            Ok(text) => text,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let library: components::ComponentLibrary = match serde_json::from_str(&text) {
            Ok(library) => library,
            Err(e) => {
                self.error = Some(format!("That is not a component library: {e}"));
                return;
            }
        };
        if library.format != components::LIBRARY_FORMAT || library.version != 1 {
            self.error = Some("That file is not a Crtalo component library (version 1)".into());
            return;
        }
        let mut probe = self.store.document.clone();
        if let Err(e) =
            components::import_library(&mut probe, &text, components::ImportConflict::Rename)
        {
            self.error = Some(e);
            return;
        }
        let sibling = library_assets_folder(&path);
        let mut needed: Vec<String> = Vec::new();
        for master in &library.masters {
            for e in &master.elements {
                if let Some(image) = &e.image {
                    if !crate::scene::valid_asset(&image.asset) {
                        self.error = Some(format!(
                            "A component picture name {:?} is not a valid picture name",
                            image.asset
                        ));
                        return;
                    }
                    if !needed.contains(&image.asset) {
                        needed.push(image.asset.clone());
                    }
                }
            }
        }
        // Usable means the validated bytes are actually there: a link, a
        // folder, or bytes that do not match their name count as missing in
        // the preview, and Apply then refuses with the precise reason.
        let usable = |folder: &std::path::Path, name: &str| {
            matches!(components::asset_bytes_at(folder, name), Ok(Some(_)))
        };
        let missing_assets: Vec<String> = needed
            .into_iter()
            .filter(|name| {
                !usable(&sibling, name)
                    && !usable(self.assets.folder(), name)
                    && !self
                        .store
                        .document
                        .elements
                        .iter()
                        .any(|e| e.image.as_ref().is_some_and(|i| &i.asset == name))
            })
            .collect();
        self.components_panel.pending_import = Some(PendingLibraryImport {
            path,
            text,
            library,
            missing_assets,
        });
        self.components_panel.import_conflict = components::ImportConflict::Rename;
        self.popover = Some(Popover::Components);
        self.status =
            "Library preview below: choose how name conflicts are handled, then Import".into();
    }

    /// Imports the previewed library as one undo step, resolving conflicts by
    /// the chosen policy and copying any pictures it needs from the sibling
    /// assets folder. The file on disk must still hold the exact text that
    /// was previewed: when it changed (or cannot be read as a plain file),
    /// the import refuses, the preview is dropped, and importing again
    /// previews the new contents. Other failures (for example a picture
    /// missing beside the file) keep the preview so it can be retried once
    /// fixed; the drawing is unchanged in every failure case.
    pub fn apply_component_library_import(&mut self) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let Some(pending) = self.components_panel.pending_import.clone() else {
            return;
        };
        match components::read_library_file(&pending.path) {
            Ok(now) if now == pending.text => {}
            Ok(_) => {
                self.components_panel.pending_import = None;
                self.error = Some(
                    "That library file changed since its preview. Import it again to preview the new contents."
                        .into(),
                );
                return;
            }
            Err(e) => {
                self.components_panel.pending_import = None;
                self.error = Some(e);
                return;
            }
        }
        let mut next: Document = self.store.document.clone();
        let target = self.assets.folder().to_path_buf();
        match components::import_library_text(
            &mut next,
            &pending.text,
            Some(&pending.path),
            Some(&target),
            self.components_panel.import_conflict,
        ) {
            Ok(report) => {
                let status = format!(
                    "Library imported: {} components, {} tokens, {} styles added",
                    report.masters_added.len(),
                    report.tokens_added,
                    report.styles_added
                );
                if self.commit(next) {
                    self.components_panel.pending_import = None;
                    self.status = status;
                    if let Some(id) = report.masters_added.first() {
                        self.components_panel.selected_master = Some(id.clone());
                    }
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Drops the library preview without importing anything.
    pub fn cancel_component_library_import(&mut self) {
        self.components_panel.pending_import = None;
    }

    /// Chooses how name conflicts in the pending import are resolved.
    pub fn set_component_library_conflict(&mut self, conflict: components::ImportConflict) {
        self.components_panel.import_conflict = conflict;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::Element;

    #[test]
    fn editor_component_flow_create_param_detach_undo() {
        let mut s = state();
        let mut bg = Element::new("rect", 180.0, 124.0);
        bg.id = "bg".into();
        let mut txt = Element::new("text", 180.0, 124.0);
        txt.id = "txt".into();
        txt.label = Some("Save".into());
        s.store.document.elements.push(bg);
        s.store.document.elements.push(txt);
        s.selected = vec!["bg".into(), "txt".into()];
        assert!(s.can_create_component());
        s.create_component_from_selection();
        assert_eq!(s.store.document.components.len(), 1);
        assert!(s.selected.iter().all(|id| {
            s.store
                .document
                .elements
                .iter()
                .any(|e| e.id == *id && e.component.is_some())
        }));
        assert!(s.has_selected_instance());
        s.set_selected_component_param("label", ParamValue::Text("Delete".into()));
        let label = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "text" && e.component.is_some())
            .and_then(|e| e.label.clone());
        assert_eq!(label.as_deref(), Some("Delete"));
        s.detach_selected_components();
        assert!(
            s.store
                .document
                .elements
                .iter()
                .all(|e| e.component.is_none())
        );
        s.undo(false);
        assert!(
            s.store
                .document
                .elements
                .iter()
                .any(|e| e.component.is_some()),
            "undoing the detach relinks the instance"
        );
    }

    fn two_shapes(s: &mut AppState) {
        let mut bg = Element::new("rect", 180.0, 124.0);
        bg.id = "bg".into();
        let mut txt = Element::new("text", 180.0, 124.0);
        txt.id = "txt".into();
        txt.label = Some("Save".into());
        s.store.document.elements.push(bg);
        s.store.document.elements.push(txt);
        s.selected = vec!["bg".into(), "txt".into()];
    }

    #[test]
    fn panel_create_rename_insert_and_ports_are_one_undo_each() {
        let mut s = state();
        two_shapes(&mut s);
        s.create_component_from_selection_named("  Server button  ");
        assert_eq!(s.store.document.components.len(), 1);
        assert_eq!(s.store.document.components[0].name, "Server button");
        let master_id = s.store.document.components[0].id.clone();
        assert_eq!(
            s.components_panel.selected_master.as_deref(),
            Some(master_id.as_str())
        );
        // Rename through the panel's edit field.
        s.begin_rename_master(&master_id);
        s.components_panel.renaming_master.as_mut().unwrap().1 =
            rune::TextEdit::new("Primary button");
        s.apply_master_rename_edit();
        assert_eq!(s.store.document.components[0].name, "Primary button");
        assert!(s.error.is_none(), "{:?}", s.error);
        s.undo(false);
        assert_eq!(s.store.document.components[0].name, "Server button");
        // A blank name is refused and the edit stays open.
        s.begin_rename_master(&master_id);
        s.components_panel.renaming_master.as_mut().unwrap().1.text = "  ".into();
        s.apply_master_rename_edit();
        assert!(s.error.is_some());
        s.components_panel.renaming_master = None;
        s.error = None;
        // Insert through the picker lands an instance and selects it.
        let before = s.store.document.elements.len();
        s.insert_component_at_view_centre(&master_id);
        assert!(s.store.document.elements.len() > before);
        assert!(s.has_selected_instance());
        let instance = s.selected_component_instance().expect("an instance");
        assert_eq!(instance.master_id, master_id);
        // Ports: add on the root by fractions, rename, remove; undo brings it back.
        s.components_panel.new_port_name = rune::TextEdit::new("inlet");
        s.components_panel.new_port_x = rune::TextEdit::new("0.25");
        s.components_panel.new_port_y = rune::TextEdit::new("");
        s.add_port_from_panel(&master_id);
        let ports = &s.store.document.components[0].ports;
        let inlet = ports
            .iter()
            .find(|p| p.name == "inlet")
            .expect("inlet port");
        assert_eq!(inlet.at, [0.25, 0.5]);
        s.begin_rename_port(&master_id, "inlet");
        s.components_panel.renaming_port.as_mut().unwrap().2.text = "feed".into();
        s.apply_port_rename_edit();
        assert!(
            s.store.document.components[0]
                .ports
                .iter()
                .any(|p| p.name == "feed")
        );
        s.remove_port_ui(&master_id, "feed");
        assert!(
            !s.store.document.components[0]
                .ports
                .iter()
                .any(|p| p.name == "feed")
        );
        s.undo(false);
        assert!(
            s.store.document.components[0]
                .ports
                .iter()
                .any(|p| p.name == "feed")
        );
    }

    #[test]
    fn panel_param_edit_and_token_style_flow() {
        let mut s = state();
        two_shapes(&mut s);
        s.create_component_from_selection_named("Widget");
        let root = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.component.as_ref().is_some_and(|l| l.root))
            .map(|e| e.id.clone())
            .expect("instance root");
        // Edit the label parameter through the panel field.
        s.begin_edit_component_param(&root, "label");
        s.components_panel.editing_param.as_mut().unwrap().2.text = "Launch".into();
        s.apply_component_param_edit();
        assert!(s.error.is_none(), "{:?}", s.error);
        let label = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "text" && e.component.is_some())
            .and_then(|e| e.label.clone());
        assert_eq!(label.as_deref(), Some("Launch"));
        // Tokens: define, revalue, rename, delete.
        s.components_panel.new_token_name = rune::TextEdit::new("brand");
        s.components_panel.new_token_value = rune::TextEdit::new("#5541bf");
        s.define_token_from_panel();
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.store.document.tokens.len(), 1);
        s.begin_token_value_edit("brand");
        s.components_panel
            .editing_token_value
            .as_mut()
            .unwrap()
            .1
            .text = "#000000".into();
        s.apply_token_value_edit();
        assert_eq!(s.store.document.tokens[0].value, "#000000");
        s.begin_rename_token("brand");
        s.components_panel.renaming_token.as_mut().unwrap().1.text = "ink".into();
        s.apply_token_rename_edit();
        assert_eq!(s.store.document.tokens[0].name, "ink");
        // Styles: save from the selection, apply, update, delete.
        s.components_panel.new_style_name = rune::TextEdit::new("Ink outline");
        s.define_named_style_from_panel();
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.store.document.named_styles.len(), 1);
        let style_id = s.store.document.named_styles[0].id.clone();
        s.apply_named_style_to_selection(&style_id);
        assert!(
            s.store
                .document
                .elements
                .iter()
                .any(|e| e.style_ref.as_deref() == Some(style_id.as_str()))
        );
        // Updating the style from the selection redefines it under the same name.
        let first = s.selected[0].clone();
        s.store
            .document
            .elements
            .iter_mut()
            .find(|e| e.id == first)
            .unwrap()
            .style
            .stroke = "#123456".into();
        s.update_named_style_from_selection(&style_id);
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(
            s.store.document.named_styles[0].stroke.as_deref(),
            Some("#123456")
        );
        // Point the style at the token, so deleting the token is refused while it is used.
        s.store.document.named_styles[0].stroke = Some("$ink".into());
        s.delete_token_ui("ink");
        assert_eq!(
            s.store.document.tokens.len(),
            1,
            "still referenced by the style"
        );
        assert!(s.error.is_some(), "deleting a used token explains itself");
        s.error = None;
        s.remove_named_style_ui(&style_id);
        assert!(s.store.document.named_styles.is_empty());
        s.delete_token_ui("ink");
        assert!(s.store.document.tokens.is_empty(), "{:?}", s.error);
        s.undo(false);
        assert_eq!(
            s.store.document.tokens.len(),
            1,
            "undoing the delete restores it"
        );
    }

    #[test]
    fn panel_library_import_previews_then_imports_as_one_undo() {
        // A library file written the way the panel exports one.
        let mut source = state();
        two_shapes(&mut source);
        source.create_component_from_selection_named("Chip");
        source.components_panel.new_token_name = rune::TextEdit::new("chip-bg");
        source.components_panel.new_token_value = rune::TextEdit::new("#eeebff");
        source.define_token_from_panel();
        let folder = std::env::temp_dir().join(format!(
            "crtalo-panel-library-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("kit.crtalo-components.json");
        let copied =
            components::export_library_file_full(&source.store.document, &[], &file, None).unwrap();
        assert_eq!(copied, 0);
        // A fresh drawing previews it without changing, then imports it.
        let mut s = state();
        s.begin_component_library_import(file.clone());
        assert!(s.error.is_none(), "{:?}", s.error);
        let pending = s
            .components_panel
            .pending_import
            .as_ref()
            .expect("a preview");
        assert_eq!(pending.library.masters.len(), 1);
        assert_eq!(pending.library.tokens.len(), 1);
        assert!(pending.missing_assets.is_empty());
        assert!(
            s.store.document.components.is_empty(),
            "preview changes nothing"
        );
        s.apply_component_library_import();
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.store.document.components.len(), 1);
        assert_eq!(s.store.document.components[0].name, "Chip");
        assert_eq!(s.store.document.tokens.len(), 1);
        assert!(s.components_panel.pending_import.is_none());
        s.undo(false);
        assert!(
            s.store.document.components.is_empty() && s.store.document.tokens.is_empty(),
            "the whole import is one undo step"
        );
        // Importing again over the restored drawing with Keep both renames a clash.
        s.begin_component_library_import(file.clone());
        s.apply_component_library_import();
        s.begin_component_library_import(file.clone());
        assert!(s.components_panel.pending_import.is_some());
        s.apply_component_library_import();
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.store.document.components.len(), 2);
        assert!(s.store.document.components.iter().any(|m| m.name != "Chip"));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
