//! Component commands for the editor: make a master from the selection, insert
//! linked instances, update them from their masters, adopt an instance back into
//! its master, reset overrides, and detach. Each is one commit (one undo step)
//! through the pure operations in crate::components. A later UI pass can add
//! pickers for choosing a master or editing parameters;
//! set_selected_component_param is the callable core those pickers need.
use super::AppState;
use crate::components;
use crate::components::ParamValue;
use std::collections::HashSet;

fn templatable(kind: &str) -> bool {
    !matches!(kind, "scene" | "frame" | "lane")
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
        if self.gesture_active() || self.modal != super::Modal::None || !self.can_create_component()
        {
            return;
        }
        let ids = self.expanded_component_selection();
        let name = self.component_name();
        let mut next = self.store.document.clone();
        match components::create_master_and_replace(&mut next, &name, &ids, Vec::new()) {
            Ok((master_id, root_id)) => {
                let group = components::locate_instance(&next, &root_id).map(|i| i.group);
                if self.commit(next) {
                    self.status = format!("Component {name} created");
                    if let Some(group) = group {
                        self.select_instance_group(&group);
                    }
                    let _ = master_id;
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

    /// Sets one parameter on the first selected instance. This is the callable
    /// core a parameter picker (a later UI pass) drives.
    #[allow(dead_code)] // Driven by that picker and by tests for now.
    pub fn set_selected_component_param(&mut self, name: &str, value: ParamValue) {
        if self.gesture_active() || self.modal != super::Modal::None {
            return;
        }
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
        let group = components::locate_instance(&self.store.document, &id).map(|i| i.group);
        let mut next = self.store.document.clone();
        match components::set_param(&mut next, &id, name, value) {
            Ok(()) => {
                if self.commit(next)
                    && let Some(group) = group
                {
                    self.select_instance_group(&group);
                }
            }
            Err(e) => self.error = Some(e),
        }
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
}
