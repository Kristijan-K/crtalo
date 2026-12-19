//! Auto-layout panel state: engines, scopes and options for the native layout
//! engines in crate::canvas_api::auto_layout, with a live preview on the real
//! canvas and one-step undo. Window state only: never saved, never undone.
//!
//! The panel is a distinct module hooked into the editor in a few small places:
//! AppState::layoutui, the Tidy/selection/region bars and the diagram menu open
//! it, Alt+Shift+L toggles it, Alt+Shift+R reroutes connectors only, and the
//! command palette can call open_auto_layout / reroute_connectors_only /
//! Command::ToggleAutoLayout / Command::RerouteConnectors directly.
//!
//! Performance: a layout is computed only when the panel opens or an option
//! changes (a button press, a gap submit, a scope change), never during a
//! render. The computed document is cached in preview_doc together with a
//! PreviewKey (store revision, captured scope ids and every option); the view
//! only reads the cached summary. Any commit elsewhere discards the preview,
//! and Apply always plans fresh from the current document, so a stale cache
//! can never be applied.
use super::{AppState, Modal};
use crate::canvas_api::auto_layout::{
    Direction, LayoutKind, LayoutOptions, is_layout_box, layout_document, reroute_document,
};
use crate::scene::Document;
use rune::TextEdit;

/// Inclusive gap range the panel offers, matching the engine's 0 to 1000.
pub const GAP_MIN: f32 = 0.0;
pub const GAP_MAX: f32 = 1_000.0;
/// The step one press of a gap stepper applies.
pub const LAYOUT_GAP_STEP: f32 = 8.0;

/// The width the view gives the auto-layout panel in a window of this size.
/// Mirrors view::layoutui::panel_width at the window's UI scale, so opening
/// the panel can pan the preview clear of where the panel will sit.
pub fn layout_panel_width(w: f32, h: f32) -> f32 {
    let scale = (w / 1200.0).min(h / 760.0).clamp(0.76, 1.0);
    (300.0 * scale)
        .round()
        .clamp(232.0, 300.0)
        .min((w - 24.0).max(200.0))
}

/// What a layout acts on. Captured when the panel opens or the scope chip is
/// pressed, so moving the selection later does not silently retarget a preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutScope {
    #[default]
    Selection,
    Region,
    Drawing,
}

/// Structural properties of the captured scope, used to gate engines and options
/// so the panel only offers controls that actually apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScopeProfile {
    pub box_count: usize,
    pub edge_count: usize,
    pub bound_connector_count: usize,
    pub lane_count: usize,
    pub erd_table_count: usize,
    pub has_varied_sizes: bool,
    pub has_lifeline_shape: bool,
}

/// Which direction control a resolved engine actually supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectionMode {
    None,
    FourWay,
    LineTwoWay,
    MindMapThreeWay,
    SequenceTwoWay,
}

/// Which spacing controls a resolved engine actually uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacingMode {
    Both,
    SingleRing,
    HorizontalOnly,
}

/// Why an engine is unavailable for this scope, or `None` when it can run meaningfully.
pub fn engine_unavailable_reason(kind: LayoutKind, profile: &ScopeProfile) -> Option<&'static str> {
    match kind {
        LayoutKind::Auto | LayoutKind::Grid | LayoutKind::Radial => None,
        LayoutKind::Flow => None, // Acts as "Line" when edge_count == 0
        LayoutKind::Graph | LayoutKind::Tree | LayoutKind::MindMap => {
            (profile.edge_count == 0).then_some("Needs arrows connecting shapes")
        }
        LayoutKind::Masonry => {
            (!profile.has_varied_sizes).then_some("Boxes are the same size — same as Grid")
        }
        LayoutKind::Swimlane => (profile.lane_count == 0).then_some("Needs swimlane containers"),
        LayoutKind::Erd => (profile.erd_table_count == 0).then_some("Needs database tables"),
        LayoutKind::Sequence => (profile.edge_count == 0 && !profile.has_lifeline_shape)
            .then_some("Needs arrows or lifeline shapes"),
    }
}

/// Which direction control the resolved engine supports.
pub fn direction_mode(kind: LayoutKind, profile: &ScopeProfile) -> DirectionMode {
    match kind {
        LayoutKind::Flow if profile.edge_count == 0 => DirectionMode::LineTwoWay,
        LayoutKind::Flow | LayoutKind::Graph | LayoutKind::Tree | LayoutKind::Erd => {
            DirectionMode::FourWay
        }
        LayoutKind::MindMap => DirectionMode::MindMapThreeWay,
        LayoutKind::Sequence => DirectionMode::SequenceTwoWay,
        LayoutKind::Auto
        | LayoutKind::Radial
        | LayoutKind::Swimlane
        | LayoutKind::Grid
        | LayoutKind::Masonry => DirectionMode::None,
    }
}

/// Which spacing controls the resolved engine uses.
pub fn spacing_mode(kind: LayoutKind) -> SpacingMode {
    match kind {
        LayoutKind::Radial => SpacingMode::SingleRing,
        LayoutKind::Sequence => SpacingMode::HorizontalOnly,
        _ => SpacingMode::Both,
    }
}

/// Whether the root picker applies to this resolved engine kind.
pub fn root_relevant(kind: LayoutKind) -> bool {
    matches!(
        kind,
        LayoutKind::Tree | LayoutKind::MindMap | LayoutKind::Radial | LayoutKind::Sequence
    )
}

/// Whether the columns stepper applies to this resolved engine kind.
pub fn columns_relevant(kind: LayoutKind) -> bool {
    matches!(kind, LayoutKind::Grid | LayoutKind::Masonry)
}

/// Whether connector rerouting controls apply to this scope.
pub fn reroute_relevant(profile: &ScopeProfile) -> bool {
    profile.bound_connector_count > 0
}

/// One computed plan, as the panel summarises it. Built with the plan, never
/// during a render.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutSummary {
    pub kind: LayoutKind,
    pub direction: Direction,
    /// Elements whose stored form differs from the current document.
    pub changed: usize,
    pub moved: usize,
    pub rerouted: usize,
    pub resolved_root: Option<String>,
    pub warnings: Vec<String>,
}

impl LayoutSummary {
    /// Context-aware summary line that notes `Auto -> <kind>` and omits
    /// direction or `0 rerouted` when they do not apply.
    pub fn line_for(&self, requested_kind: LayoutKind, profile: &ScopeProfile) -> String {
        let resolved_name = match (self.kind, profile.edge_count) {
            (LayoutKind::Flow, 0) => "Line",
            (LayoutKind::Graph, _) => "Flow",
            _ => self.kind.name(),
        };
        let kind_label = if requested_kind == LayoutKind::Auto && self.kind != LayoutKind::Auto {
            format!("Auto \u{2192} {}", title_case_kind(resolved_name))
        } else {
            title_case_kind(resolved_name).to_owned()
        };
        let dir_part = match direction_mode(self.kind, profile) {
            DirectionMode::None => String::new(),
            DirectionMode::MindMapThreeWay => match self.direction {
                Direction::LeftRight => " (right)".to_owned(),
                Direction::RightLeft => " (left)".to_owned(),
                _ => " (balanced)".to_owned(),
            },
            DirectionMode::LineTwoWay => match self.direction {
                Direction::LeftRight | Direction::RightLeft => " (vertical)".to_owned(),
                _ => " (horizontal)".to_owned(),
            },
            DirectionMode::FourWay | DirectionMode::SequenceTwoWay => {
                let d = match self.direction {
                    Direction::TopDown => "top-down",
                    Direction::LeftRight => "left-right",
                    Direction::RightLeft => "right-left",
                    Direction::BottomUp => "bottom-up",
                };
                format!(" ({d})")
            }
        };
        if self.changed == 0 {
            format!("{kind_label}{dir_part} \u{2014} already laid out")
        } else if self.rerouted > 0 {
            format!(
                "{kind_label}{dir_part} \u{00b7} {moved} moved, {rerouted} rerouted",
                moved = self.moved,
                rerouted = self.rerouted,
            )
        } else {
            format!(
                "{kind_label}{dir_part} \u{00b7} {moved} moved",
                moved = self.moved
            )
        }
    }
}

fn title_case_kind(name: &str) -> &'static str {
    match name {
        "auto" => "Auto",
        "flow" => "Flow",
        "graph" => "Flow",
        "tree" => "Tree",
        "mindmap" => "Mind map",
        "radial" => "Radial",
        "swimlane" => "Swimlane",
        "erd" => "ERD",
        "sequence" => "Sequence",
        "grid" => "Grid",
        "masonry" => "Masonry",
        "Line" => "Line",
        "Flow" => "Flow",
        _ => "Auto-layout",
    }
}

/// Identity of a cached preview: the revision it was planned from, the captured
/// scope and every option that affects the plan.
#[derive(Clone, Debug, PartialEq)]
struct PreviewKey {
    revision: u64,
    ids: Vec<String>,
    region: Option<[f32; 4]>,
    kind: LayoutKind,
    direction: Option<Direction>,
    h_gap: f32,
    v_gap: f32,
    columns: Option<usize>,
    root: Option<String>,
    route: bool,
}

/// The auto-layout panel and its preview. Window state only.
pub struct LayoutUi {
    /// Whether the panel is shown.
    pub open: bool,
    pub scope: LayoutScope,
    /// Element ids captured for the current scope.
    pub scope_ids: Vec<String>,
    /// The marked region at capture time, for Region scope.
    pub scope_region: Option<[f32; 4]>,
    /// Why the captured scope is empty, when it is.
    pub scope_note: Option<String>,
    /// Structural profile of the captured scope for gating engines and options.
    pub profile: ScopeProfile,
    pub kind: LayoutKind,
    /// None follows the kind default (graph and ERD left-to-right, the rest top-down).
    pub direction: Option<Direction>,
    pub h_gap: f32,
    pub v_gap: f32,
    pub h_gap_text: TextEdit,
    pub v_gap_text: TextEdit,
    /// Grid and masonry columns. None derives them from the scope width.
    pub columns: Option<usize>,
    pub root: Option<String>,
    /// Box elements in scope that can be the root, in document order.
    pub root_candidates: Vec<String>,
    /// Display names parallel to root_candidates.
    pub root_labels: Vec<String>,
    /// Reroute bound connectors around boxes after placing nodes.
    pub route_connectors: bool,
    /// Whether the canvas shows the preview document.
    pub preview_on: bool,
    /// The planned document, shown on the canvas while previewing.
    pub preview_doc: Option<Document>,
    /// The store revision the preview was planned from.
    pub preview_revision: Option<u64>,
    preview_key: Option<PreviewKey>,
    /// The last computed plan's summary.
    pub summary: Option<LayoutSummary>,
    /// The last refused input, shown in the panel.
    pub error: Option<String>,
}

impl Default for LayoutUi {
    fn default() -> Self {
        Self {
            open: false,
            scope: LayoutScope::Selection,
            scope_ids: Vec::new(),
            scope_region: None,
            scope_note: None,
            profile: ScopeProfile::default(),
            kind: LayoutKind::Auto,
            direction: None,
            h_gap: 48.0,
            v_gap: 48.0,
            h_gap_text: TextEdit::new("48"),
            v_gap_text: TextEdit::new("48"),
            columns: None,
            root: None,
            root_candidates: Vec::new(),
            root_labels: Vec::new(),
            route_connectors: true,
            preview_on: true,
            preview_doc: None,
            preview_revision: None,
            preview_key: None,
            summary: None,
            error: None,
        }
    }
}

fn format_gap(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i32)
    } else {
        let text = format!("{value:.1}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn friendly_kind_name(kind: &str) -> &'static str {
    if let Some(source) = crate::source_element::named(kind) {
        return source.title();
    }
    match kind {
        "ellipse" => "Circle",
        "rect" => "Box",
        "diamond" => "Diamond",
        "sticky" => "Sticky",
        "text" => "Text",
        "database" => "Database",
        "code" => "Code",
        "table" => "Table",
        "markdown" => "Markdown",
        "image" => "Image",
        "ui_button" => "Button",
        "ui_input" => "Input",
        "ui_card" => "Card",
        "ui_modal" => "Modal",
        "ui_navbar" => "Navbar",
        _ => "Shape",
    }
}

/// A display name for a root candidate: its label when it has one, else a
/// human-readable shape kind + index (never a raw internal id).
fn root_label(
    document: &crate::scene::Document,
    tree: &crate::canvas_api::containment::ContainmentTree,
    e: &crate::scene::Element,
    kind_counts: &mut std::collections::HashMap<&'static str, usize>,
) -> String {
    let kind_name = friendly_kind_name(&e.kind);
    let idx = kind_counts.entry(kind_name).or_insert(0);
    *idx += 1;
    let label = if tree.is_compound_node(&e.id) {
        tree.display_label(document, &e.id)
    } else {
        e.label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    label.unwrap_or_else(|| format!("{kind_name} #{idx}"))
}

impl AppState {
    /// Whether a modal, a drag, a presentation or a read-only version preview
    /// blocks layout work right now, with the reason left in the status line.
    fn layout_blocked(&mut self) -> bool {
        if self.modal != Modal::None {
            return true;
        }
        if self.gesture.is_some() {
            self.status = "Finish the current drag before using auto-layout".into();
            return true;
        }
        if self.presenting() {
            self.status = "Auto-layout is not available while presenting".into();
            return true;
        }
        if self.versions.preview.is_some() {
            self.status = "Close the version preview to use auto-layout".into();
            return true;
        }
        false
    }

    fn blur_layout_fields(&mut self) {
        self.layoutui.h_gap_text.focused = false;
        self.layoutui.v_gap_text.focused = false;
    }

    /// Captures the scope's element ids and root candidates from the current
    /// document, region and selection.
    fn capture_layout_scope(&mut self, scope: LayoutScope) {
        let document = &self.store.document;
        let tree = crate::canvas_api::containment::ContainmentTree::build(document);
        let (ids, region, note) = match scope {
            LayoutScope::Selection => {
                let mut expanded: std::collections::HashSet<String> =
                    self.selected.iter().cloned().collect();
                for id in &self.selected {
                    if tree.is_compound_node(id) {
                        expanded.extend(tree.compound_descendants(id));
                    } else if tree.is_structural_container(id) {
                        let mut stack: Vec<&str> =
                            tree.children_of(id).iter().map(String::as_str).collect();
                        let mut seen = std::collections::HashSet::new();
                        seen.insert(id.as_str());
                        while let Some(c) = stack.pop() {
                            if !seen.insert(c) || !tree.parent_is_explicit(c) {
                                continue;
                            }
                            expanded.insert(c.to_owned());
                            if tree.is_compound_node(c) {
                                expanded.extend(tree.compound_descendants(c));
                            }
                            for gc in tree.children_of(c) {
                                stack.push(gc.as_str());
                            }
                        }
                    }
                }
                let ids: Vec<String> = document
                    .elements
                    .iter()
                    .filter(|e| expanded.contains(&e.id))
                    .map(|e| e.id.clone())
                    .collect();
                (
                    ids,
                    None,
                    (!self.selected.is_empty()).then_some(String::new()),
                )
            }
            LayoutScope::Region => match self.region {
                Some(rect) => (
                    self.pickable_ids_in(document, rect),
                    Some(rect),
                    None,
                ),
                None => (
                    Vec::new(),
                    None,
                    Some("No region is marked. Press Z and drag a rectangle, or choose Selection or Drawing.".to_owned()),
                ),
            },
            LayoutScope::Drawing => (
                document.elements.iter().map(|e| e.id.clone()).collect(),
                None,
                None,
            ),
        };
        let wanted: std::collections::BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        let header_texts: std::collections::HashSet<String> = document
            .elements
            .iter()
            .filter(|e| !e.hidden && tree.is_structural_container(&e.id))
            .filter_map(|e| tree.container_header_text(document, &e.id))
            .collect();
        let mut candidates = Vec::new();
        let mut labels = Vec::new();
        let mut kind_counts = std::collections::HashMap::new();
        let mut min_w = f32::INFINITY;
        let mut max_w = f32::NEG_INFINITY;
        let mut min_h = f32::INFINITY;
        let mut max_h = f32::NEG_INFINITY;
        let mut box_count = 0usize;
        let mut lane_count = 0usize;
        let mut erd_table_count = 0usize;
        let mut has_lifeline_shape = false;

        let lane_ids: std::collections::BTreeSet<&str> = document
            .elements
            .iter()
            .filter(|e| e.kind == "lane")
            .map(|e| e.id.as_str())
            .collect();

        for e in &document.elements {
            if !wanted.contains(e.id.as_str()) || e.hidden {
                continue;
            }
            let unit_root = tree.effective_unit_root(&e.id);
            if unit_root != e.id && wanted.contains(unit_root) {
                continue;
            }
            if header_texts.contains(&e.id) {
                continue;
            }
            if e.kind == "lane" {
                lane_count += 1;
            }
            if e.kind == "table" && e.table.as_ref().is_some_and(|t| !t.row_ids.is_empty()) {
                erd_table_count += 1;
            }
            if !e.pin && !tree.is_structural_container(&e.id) && is_layout_box(&e.kind) {
                box_count += 1;
                min_w = min_w.min(e.w);
                max_w = max_w.max(e.w);
                min_h = min_h.min(e.h);
                max_h = max_h.max(e.h);
                if e.h > e.w * 2.0 {
                    has_lifeline_shape = true;
                }
                if e.parent.as_deref().is_some_and(|p| lane_ids.contains(p)) {
                    lane_count += 1;
                }
                candidates.push(e.id.clone());
                labels.push(root_label(document, &tree, e, &mut kind_counts));
            }
        }
        let mut edge_count = 0usize;
        let mut bound_connector_count = 0usize;
        for e in &document.elements {
            if !matches!(e.kind.as_str(), "line" | "arrow") || e.hidden {
                continue;
            }
            let Some(b) = &e.bindings else {
                continue;
            };
            let start_root = b.start_id.as_deref().map(|s| tree.effective_unit_root(s));
            let end_root = b.end_id.as_deref().map(|s| tree.effective_unit_root(s));
            let start_in = start_root.is_some_and(|s| wanted.contains(s));
            let end_in = end_root.is_some_and(|s| wanted.contains(s));
            if start_in && end_in && start_root != end_root {
                edge_count += 1;
            }
            if !e.locked
                && e.rotation == 0.0
                && (wanted.contains(e.id.as_str()) || start_in || end_in)
            {
                bound_connector_count += 1;
            }
        }
        let has_varied_sizes = box_count >= 2 && ((max_w - min_w) > 1.0 || (max_h - min_h) > 1.0);
        let profile = ScopeProfile {
            box_count,
            edge_count,
            bound_connector_count,
            lane_count,
            erd_table_count,
            has_varied_sizes,
            has_lifeline_shape,
        };

        let ui = &mut self.layoutui;
        ui.scope = scope;
        ui.scope_ids = ids;
        ui.scope_region = region;
        ui.profile = profile;
        ui.root_candidates = candidates;
        ui.root_labels = labels;
        if engine_unavailable_reason(ui.kind, &profile).is_some() {
            ui.kind = LayoutKind::Auto;
            ui.direction = None;
        }
        if ui
            .root
            .as_ref()
            .is_some_and(|root| !ui.root_candidates.contains(root))
        {
            ui.root = None;
        }
        ui.scope_note = match note {
            Some(text) if !text.is_empty() => Some(text),
            _ if ui.scope_ids.is_empty() => Some(match scope {
                LayoutScope::Selection => {
                    "Nothing is selected. Select elements, mark a region, or choose Drawing."
                        .to_owned()
                }
                LayoutScope::Region => "This region holds no objects.".to_owned(),
                LayoutScope::Drawing => "The drawing is empty.".to_owned(),
            }),
            _ => None,
        };
    }

    /// The engine options the panel currently describes.
    fn layout_options(&self) -> LayoutOptions {
        let ui = &self.layoutui;
        LayoutOptions {
            kind: ui.kind,
            direction: ui.direction,
            h_gap: ui.h_gap,
            v_gap: ui.v_gap,
            columns: ui.columns,
            origin: match ui.scope {
                LayoutScope::Region => ui.scope_region.map(|r| [r[0], r[1]]),
                _ => None,
            },
            width: match ui.scope {
                LayoutScope::Region => ui.scope_region.map(|r| r[2] - r[0]),
                _ => None,
            },
            root: ui.root.clone(),
            lane_order: Vec::new(),
            route_connectors: ui.route_connectors,
        }
    }

    fn current_preview_key(&self) -> PreviewKey {
        let ui = &self.layoutui;
        PreviewKey {
            revision: self.store.revision,
            ids: ui.scope_ids.clone(),
            region: ui.scope_region,
            kind: ui.kind,
            direction: ui.direction,
            h_gap: ui.h_gap,
            v_gap: ui.v_gap,
            columns: ui.columns,
            root: ui.root.clone(),
            route: ui.route_connectors,
        }
    }

    /// Computes the preview now, when previewing is on and the cached plan does
    /// not already match the current key. Called only from option changes, never
    /// from the view, so a render never pays for a layout.
    fn recompute_layout_preview(&mut self) {
        if !self.layoutui.preview_on || self.layoutui.scope_ids.is_empty() {
            self.layoutui.preview_doc = None;
            self.layoutui.preview_revision = None;
            self.layoutui.preview_key = None;
            if self.layoutui.scope_ids.is_empty() {
                self.layoutui.summary = None;
            }
            return;
        }
        let key = self.current_preview_key();
        if self.layoutui.preview_key.as_ref() == Some(&key) && self.layoutui.preview_doc.is_some() {
            return;
        }
        let ids = self.layoutui.scope_ids.clone();
        let opts = self.layout_options();
        let laid = layout_document(&self.store.document, &ids, &opts);
        let changed = laid
            .document
            .elements
            .iter()
            .zip(&self.store.document.elements)
            .filter(|(a, b)| a != b)
            .count();
        let summary = LayoutSummary {
            kind: laid.kind,
            direction: laid.direction,
            changed,
            moved: laid.moved.len(),
            rerouted: laid.rerouted.len(),
            resolved_root: laid.resolved_root,
            warnings: laid.warnings,
        };
        let line = summary.line_for(self.layoutui.kind, &self.layoutui.profile);
        let ui = &mut self.layoutui;
        ui.summary = Some(summary);
        ui.preview_revision = Some(self.store.revision);
        ui.preview_key = Some(key);
        ui.preview_doc = Some(laid.document);
        if ui.open {
            self.status = format!("Auto-layout \u{00b7} {line}");
        }
        self.ensure_layout_preview_visible();
    }

    /// Drops the preview document, leaving the last summary in place. Any commit
    /// elsewhere calls this, so a preview never outlives the document it was
    /// planned from.
    pub fn discard_layout_preview(&mut self) {
        let ui = &mut self.layoutui;
        ui.preview_doc = None;
        ui.preview_revision = None;
        ui.preview_key = None;
        ui.preview_on = false;
    }

    /// Whether the canvas is showing a layout preview.
    pub fn layout_preview_active(&self) -> bool {
        self.layoutui.preview_doc.is_some()
    }

    /// Pans the view just enough that a fresh preview sits clear of the panel
    /// on the right and the status bar at the bottom. A no-op when the plan
    /// already fits, so option changes only move the view when the new plan
    /// would otherwise hide behind the panel. A plain pan, like Fit, never
    /// enters the undo history.
    fn ensure_layout_preview_visible(&mut self) {
        let [w, h] = self.canvas_size;
        if w < 200.0 || h < 120.0 {
            return;
        }
        let Some(doc) = self.layoutui.preview_doc.as_ref() else {
            return;
        };
        let ids: std::collections::BTreeSet<&str> =
            self.layoutui.scope_ids.iter().map(String::as_str).collect();
        let Some(bounds) = crate::geometry::content_bounds(doc, |e| ids.contains(e.id.as_str()))
        else {
            return;
        };
        let avail_w = (w - layout_panel_width(w, h) - 36.0).max(160.0);
        let viewport = &self.store.document.viewport;
        let zoom = viewport.zoom;
        if !zoom.is_finite() || zoom <= 0.0 {
            return;
        }
        let mut pan_x = viewport.pan_x;
        let mut pan_y = viewport.pan_y;
        // content_bounds is [left, top, right, bottom].
        let bw = (bounds[2] - bounds[0]) * zoom;
        if bw <= avail_w {
            let left = bounds[0] * zoom + pan_x;
            if left < 8.0 {
                pan_x += 8.0 - left;
            } else if left + bw > 8.0 + avail_w {
                pan_x -= left + bw - (8.0 + avail_w);
            }
        }
        let avail_h = (h - 84.0).max(120.0);
        let bh = (bounds[3] - bounds[1]) * zoom;
        if bh <= avail_h {
            let top = bounds[1] * zoom + pan_y;
            if top < 8.0 {
                pan_y += 8.0 - top;
            } else if top + bh > 8.0 + avail_h {
                pan_y -= top + bh - (8.0 + avail_h);
            }
        }
        if pan_x != viewport.pan_x || pan_y != viewport.pan_y {
            self.store.document.viewport.pan_x = pan_x;
            self.store.document.viewport.pan_y = pan_y;
            self.tiles.set_panning(false);
            self.overview_tiles.set_panning(false);
            self.overview_tiles.clear();
            self.camera.snap_tile_zoom(&self.store.document.viewport);
        }
    }

    /// Opens the auto-layout panel on the region when one is marked, else the
    /// selection, else the whole drawing, and previews the layout on the canvas.
    /// Closes the Ask AI, Layers and History panels so the preview stays visible.
    pub fn open_auto_layout(&mut self) {
        if self.layout_blocked() || self.layoutui.open {
            return;
        }
        self.popover = None;
        self.context_menu = None;
        if self.ai_panel.open {
            self.close_ai_panel();
        }
        self.layers_panel = false;
        if self.versions.open {
            self.close_history();
        }
        let scope = if self.region.is_some() {
            LayoutScope::Region
        } else if !self.selected.is_empty() {
            LayoutScope::Selection
        } else {
            LayoutScope::Drawing
        };
        self.capture_layout_scope(scope);
        self.layoutui.open = true;
        self.layoutui.preview_on = true;
        self.recompute_layout_preview();
        self.status = match &self.layoutui.summary {
            Some(summary) => format!(
                "Auto-layout \u{00b7} {}",
                summary.line_for(self.layoutui.kind, &self.layoutui.profile)
            ),
            None => self
                .layoutui
                .scope_note
                .clone()
                .unwrap_or_else(|| "Auto-layout".to_owned()),
        };
    }

    /// Closes the panel, discarding any preview. The drawing is untouched.
    pub fn close_auto_layout(&mut self) {
        self.discard_layout_preview();
        self.layoutui.open = false;
        self.blur_layout_fields();
    }

    /// Toggles the panel: opens it on the current scope, or closes it and
    /// discards the preview. Bound to Alt+Shift+L and Command::ToggleAutoLayout.
    pub fn toggle_auto_layout(&mut self) {
        if self.layoutui.open {
            self.close_auto_layout();
        } else {
            self.open_auto_layout();
        }
    }

    /// Turns the canvas preview on or off. Turning it on plans the layout now;
    /// turning it off restores the drawing exactly as it was.
    pub fn set_layout_preview(&mut self, on: bool) {
        if self.layout_blocked() {
            return;
        }
        self.layoutui.preview_on = on;
        if on {
            self.recompute_layout_preview();
        } else {
            self.discard_layout_preview();
        }
    }

    /// Switches the captured scope and re-plans. Region needs a marked region.
    pub fn set_layout_scope(&mut self, scope: LayoutScope) {
        if self.layout_blocked() {
            return;
        }
        self.capture_layout_scope(scope);
        self.layoutui.error = None;
        self.recompute_layout_preview();
    }

    /// Switches the engine and re-plans.
    pub fn set_layout_kind(&mut self, kind: LayoutKind) {
        if self.layout_blocked() {
            return;
        }
        if engine_unavailable_reason(kind, &self.layoutui.profile).is_some() {
            return;
        }
        self.layoutui.kind = kind;
        self.layoutui.direction = None;
        self.layoutui.error = None;
        self.recompute_layout_preview();
    }

    /// The resolved engine kind (if `Auto`, returns what `Auto` inferred when available).
    pub fn resolved_layout_kind(&self) -> LayoutKind {
        if self.layoutui.kind == LayoutKind::Auto {
            self.layoutui
                .summary
                .as_ref()
                .map(|s| s.kind)
                .unwrap_or(LayoutKind::Auto)
        } else {
            self.layoutui.kind
        }
    }

    /// Switches the direction (None follows the kind default) and re-plans.
    pub fn set_layout_direction(&mut self, direction: Option<Direction>) {
        if self.layout_blocked() {
            return;
        }
        self.layoutui.direction = direction;
        self.recompute_layout_preview();
    }

    /// Turns connector rerouting after placement on or off, and re-plans.
    pub fn toggle_layout_route(&mut self) {
        if self.layout_blocked() {
            return;
        }
        self.layoutui.route_connectors = !self.layoutui.route_connectors;
        self.recompute_layout_preview();
    }

    /// Steps one gap by the panel step (clamped to 0 to 1000) and re-plans.
    /// In `SingleRing` spacing mode (Radial), updates both horizontal and vertical
    /// gaps together so ring spacing behaves as one control.
    pub fn step_layout_gap(&mut self, horizontal: bool, delta: f32) {
        if self.layout_blocked() {
            return;
        }
        self.layoutui.error = None;
        if spacing_mode(self.resolved_layout_kind()) == SpacingMode::SingleRing {
            let next = (self.layoutui.h_gap + delta).clamp(GAP_MIN, GAP_MAX);
            self.layoutui.h_gap = next;
            self.layoutui.v_gap = next;
            let text = format_gap(next);
            self.layoutui.h_gap_text = TextEdit::new(text.clone());
            self.layoutui.v_gap_text = TextEdit::new(text);
        } else if horizontal {
            let next = (self.layoutui.h_gap + delta).clamp(GAP_MIN, GAP_MAX);
            self.layoutui.h_gap = next;
            self.layoutui.h_gap_text = TextEdit::new(format_gap(next));
        } else {
            let next = (self.layoutui.v_gap + delta).clamp(GAP_MIN, GAP_MAX);
            self.layoutui.v_gap = next;
            self.layoutui.v_gap_text = TextEdit::new(format_gap(next));
        }
        self.recompute_layout_preview();
    }

    /// Applies a typed gap now. Typing alone never re-plans; Enter (or leaving
    /// the field through the stepper) does, so a render never pays for a layout.
    pub fn submit_layout_gap(&mut self, horizontal: bool) {
        if self.layout_blocked() {
            return;
        }
        let text = if horizontal {
            self.layoutui.h_gap_text.text.clone()
        } else {
            self.layoutui.v_gap_text.text.clone()
        };
        let parsed = text
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v >= GAP_MIN && *v <= GAP_MAX);
        match parsed {
            Some(value) => {
                self.layoutui.error = None;
                if spacing_mode(self.resolved_layout_kind()) == SpacingMode::SingleRing {
                    self.layoutui.h_gap = value;
                    self.layoutui.v_gap = value;
                    let fmt = format_gap(value);
                    self.layoutui.h_gap_text = TextEdit::new(fmt.clone());
                    self.layoutui.v_gap_text = TextEdit::new(fmt);
                } else if horizontal {
                    self.layoutui.h_gap = value;
                    self.layoutui.h_gap_text = TextEdit::new(format_gap(value));
                } else {
                    self.layoutui.v_gap = value;
                    self.layoutui.v_gap_text = TextEdit::new(format_gap(value));
                }
                self.recompute_layout_preview();
            }
            None => {
                self.layoutui.error = Some("Gap must be a number from 0 to 1000.".to_owned());
                let current = if horizontal {
                    self.layoutui.h_gap
                } else {
                    self.layoutui.v_gap
                };
                if horizontal {
                    self.layoutui.h_gap_text = TextEdit::new(format_gap(current));
                } else {
                    self.layoutui.v_gap_text = TextEdit::new(format_gap(current));
                }
            }
        }
    }

    /// Steps the grid/masonry column count. Zero steps back to Auto.
    pub fn step_layout_columns(&mut self, delta: isize) {
        if self.layout_blocked() {
            return;
        }
        let current = self.layoutui.columns.unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, 100);
        self.layoutui.columns = if next == 0 { None } else { Some(next as usize) };
        self.recompute_layout_preview();
    }

    /// Cycles the root through the scope's boxes, wrapping at both ends.
    pub fn cycle_layout_root(&mut self, delta: isize) {
        if self.layout_blocked() {
            return;
        }
        let candidates = self.layoutui.root_candidates.clone();
        if candidates.is_empty() {
            self.layoutui.root = None;
            return;
        }
        let len = candidates.len() as isize;
        let next = match self
            .layoutui
            .root
            .as_ref()
            .and_then(|root| candidates.iter().position(|c| c == root))
        {
            Some(index) => (index as isize + delta).rem_euclid(len) as usize,
            None if delta < 0 => candidates.len() - 1,
            None => 0,
        };
        self.layoutui.root = Some(candidates[next].clone());
        self.recompute_layout_preview();
    }

    /// Clears the chosen root so the engine infers it again.
    pub fn clear_layout_root(&mut self) {
        if self.layout_blocked() {
            return;
        }
        self.layoutui.root = None;
        self.recompute_layout_preview();
    }

    /// The label shown for a given element id when it is a root candidate.
    pub fn layout_label_for(&self, id: &str) -> Option<String> {
        let index = self.layoutui.root_candidates.iter().position(|c| c == id)?;
        Some(
            self.layoutui
                .root_labels
                .get(index)
                .cloned()
                .unwrap_or_else(|| "Shape".to_owned()),
        )
    }

    /// The label shown for the current root choice (explicit or inferred).
    pub fn layout_root_name(&self) -> Option<String> {
        let root = self.layoutui.root.as_ref().or_else(|| {
            self.layoutui
                .summary
                .as_ref()
                .and_then(|s| s.resolved_root.as_ref())
        })?;
        self.layout_label_for(root)
    }

    /// The resolved root element id for canvas highlighting, if a rooted engine is active.
    pub fn layout_resolved_root_id(&self) -> Option<&str> {
        if !root_relevant(self.resolved_layout_kind()) {
            return None;
        }
        self.layoutui.root.as_deref().or_else(|| {
            self.layoutui
                .summary
                .as_ref()
                .and_then(|s| s.resolved_root.as_deref())
        })
    }

    /// Picks a root/centre element directly from a canvas click when the panel is open
    /// on a rooted engine. Returns true when a candidate was clicked and handled.
    pub fn layout_pick_root_at(&mut self, point: [f32; 2]) -> bool {
        if !self.layoutui.open
            || self.layout_blocked()
            || !root_relevant(self.resolved_layout_kind())
            || self.layoutui.root_candidates.is_empty()
        {
            return false;
        }
        let doc = self.drawn_document();
        let tree = crate::canvas_api::containment::ContainmentTree::build(doc);
        let candidates = &self.layoutui.root_candidates;
        let hit = crate::geometry::hit_where(doc, point[0], point[1], |e| {
            let root = tree.effective_unit_root(&e.id);
            candidates.iter().any(|c| c == root)
        });
        let Some(hit_id) = hit else {
            return false;
        };
        self.layoutui.root = Some(tree.effective_unit_root(&hit_id).to_owned());
        self.recompute_layout_preview();
        true
    }

    /// Applies the planned layout as one undo step and closes the panel.
    /// Always plans fresh from the current document, so it never applies a
    /// stale cache. Locked and rotated elements, parents, groups, bindings
    /// and scene frames are preserved by the engine, and claims are enforced
    /// by commit exactly as for any other edit.
    pub fn apply_auto_layout(&mut self) {
        if self.layout_blocked() || !self.layoutui.open {
            return;
        }
        if self.layoutui.scope_ids.is_empty() {
            self.status = self
                .layoutui
                .scope_note
                .clone()
                .unwrap_or_else(|| "Nothing to lay out here".to_owned());
            return;
        }
        let ids = self.layoutui.scope_ids.clone();
        let opts = self.layout_options();
        let laid = layout_document(&self.store.document, &ids, &opts);
        let changed = laid
            .document
            .elements
            .iter()
            .zip(&self.store.document.elements)
            .filter(|(a, b)| a != b)
            .count();
        let summary = LayoutSummary {
            kind: laid.kind,
            direction: laid.direction,
            changed,
            moved: laid.moved.len(),
            rerouted: laid.rerouted.len(),
            resolved_root: laid.resolved_root,
            warnings: laid.warnings.clone(),
        };
        if changed == 0 {
            self.layoutui.summary = Some(summary);
            self.discard_layout_preview();
            self.status = "Already laid out — nothing moved".to_owned();
            return;
        }
        self.discard_layout_preview();
        if self.commit(laid.document) {
            self.layoutui.open = false;
            self.layoutui.summary = Some(summary.clone());
            self.blur_layout_fields();
            self.status = format!(
                "Laid out · {moved} moved, {rerouted} rerouted · Ctrl+Z undo",
                moved = summary.moved,
                rerouted = summary.rerouted,
            );
        } else {
            // A claim, a lock from a newer build, or another refusal kept the
            // drawing as it was. Show the plan again so the person can cancel
            // or narrow the scope.
            self.layoutui.summary = Some(summary);
            self.layoutui.preview_on = true;
            self.recompute_layout_preview();
            if self.error.is_none() {
                self.status = "Layout was not applied".to_owned();
            }
        }
    }

    /// The ids a standalone reroute acts on when the panel is not holding a
    /// captured scope: the region's, else the selection's, else the drawing's.
    fn live_layout_scope_ids(&self) -> Vec<String> {
        if let Some(rect) = self.region {
            self.pickable_ids_in(&self.store.document, rect)
        } else if !self.selected.is_empty() {
            self.selected.clone()
        } else {
            self.store
                .document
                .elements
                .iter()
                .map(|e| e.id.clone())
                .collect()
        }
    }

    /// Whether the standalone reroute command would have anything to consider:
    /// idle, not presenting, and at least one bound connector exists.
    pub fn can_reroute_connectors(&self) -> bool {
        self.modal == Modal::None
            && !self.gesture_active()
            && !self.presenting()
            && self.versions.preview.is_none()
            && self
                .store
                .document
                .elements
                .iter()
                .any(|e| matches!(e.kind.as_str(), "line" | "arrow") && e.bindings.is_some())
    }

    /// Reroutes only the bound connectors in scope orthogonally around the
    /// boxes, without moving any box, as one undo step. The scope is the
    /// panel's captured scope while it is open, else the region, the
    /// selection, or the whole drawing. Bound to Alt+Shift+R and
    /// Command::RerouteConnectors; the palette can call this directly.
    pub fn reroute_connectors_only(&mut self) {
        if self.layout_blocked() {
            return;
        }
        self.discard_layout_preview();
        let ids = if self.layoutui.open && !self.layoutui.scope_ids.is_empty() {
            self.layoutui.scope_ids.clone()
        } else {
            self.live_layout_scope_ids()
        };
        let out = reroute_document(&self.store.document, &ids);
        if out.candidates == 0 {
            self.status = "No bound connectors in this scope to reroute".to_owned();
            return;
        }
        if out.rerouted.is_empty() {
            self.status = match out.warnings.first() {
                Some(warning) => warning.clone(),
                None => "Connectors already routed around boxes".to_owned(),
            };
            return;
        }
        let n = out.routes.len();
        if self.commit(out.document) {
            self.status = format!(
                "Rerouted {n} connector{plural} around boxes · Ctrl+Z undo",
                plural = if n == 1 { "" } else { "s" },
            );
            // The panel, if open, plans again from the new document next time
            // an option changes; its old summary described the pre-reroute plan.
            self.layoutui.summary = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::scene::{Bindings, Element};

    fn boxed(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e
    }

    fn bound(id: &str, from: &str, to: &str) -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = id.into();
        e.points = vec![[0.0, 0.0], [10.0, 0.0]];
        e.bindings = Some(Bindings {
            start_id: Some(from.into()),
            end_id: Some(to.into()),
            ..Default::default()
        });
        e
    }

    fn el<'a>(s: &'a AppState, id: &str) -> &'a Element {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("{id} missing"))
    }

    fn preview_el<'a>(s: &'a AppState, id: &str) -> &'a Element {
        s.layoutui
            .preview_doc
            .as_ref()
            .expect("a preview is showing")
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("{id} missing from preview"))
    }

    /// A messy left-to-right chain with a blocker box between a and b.
    fn messy() -> AppState {
        let mut s = state();
        s.store.document.elements = vec![
            boxed("a", 600.0, 420.0, 140.0, 60.0),
            boxed("b", 40.0, 40.0, 140.0, 60.0),
            boxed("c", 320.0, 240.0, 140.0, 60.0),
            boxed("block", 220.0, 130.0, 90.0, 80.0),
            bound("ab", "a", "b"),
            bound("bc", "b", "c"),
        ];
        s
    }

    #[test]
    fn opening_previews_on_the_canvas_without_touching_the_drawing() {
        let mut s = messy();
        s.selected = vec!["a".into(), "b".into(), "c".into()];
        let before = s.store.document.clone();
        let revision = s.store.revision;
        s.open_auto_layout();
        assert!(s.layoutui.open);
        assert_eq!(s.layoutui.scope, LayoutScope::Selection);
        assert!(s.layout_preview_active(), "the canvas shows the plan");
        assert_eq!(s.store.document, before, "nothing is applied yet");
        assert_eq!(s.store.revision, revision, "preview spends no revision");
        assert!(!s.store.can_undo(), "preview is not an undo step");
        let summary = s.layoutui.summary.clone().expect("a summary");
        assert!(summary.changed >= 3, "{summary:?}");
        assert_eq!(
            s.drawn_document().elements.len(),
            before.elements.len(),
            "the preview document replaces the drawing on screen"
        );
        // a is a predecessor of b, so in the auto plan it sits before b.
        let a = preview_el(&s, "a").clone();
        let b = preview_el(&s, "b").clone();
        assert!(
            a.y < b.y || a.x < b.x,
            "predecessors sit before successors: a={a:?} b={b:?}"
        );
    }

    #[test]
    fn apply_is_one_undo_step_and_cancel_discards_the_preview() {
        let mut s = messy();
        s.selected = vec!["a".into(), "b".into(), "c".into()];
        let before = s.store.document.clone();
        s.open_auto_layout();
        s.apply_auto_layout();
        assert!(!s.layoutui.open, "apply closes the panel");
        assert!(!s.layout_preview_active());
        assert_ne!(s.store.document, before, "applied");
        assert!(s.store.undo(), "one undo step");
        assert_eq!(s.store.document, before, "undo restores the exact drawing");

        let mut s = messy();
        s.selected = vec!["a".into(), "b".into(), "c".into()];
        let before = s.store.document.clone();
        s.open_auto_layout();
        assert!(s.layout_preview_active());
        s.close_auto_layout();
        assert!(!s.layoutui.open);
        assert!(!s.layout_preview_active(), "cancel drops the preview");
        assert_eq!(s.store.document, before);
        assert!(!s.store.can_undo(), "cancel leaves no undo step behind");
    }

    #[test]
    fn region_scope_only_plans_inside_the_region_and_drawing_scope_takes_all() {
        let mut s = messy();
        s.store
            .document
            .elements
            .push(boxed("far", 900.0, 600.0, 120.0, 60.0));
        s.set_region([0.0, 0.0, 500.0, 500.0]);
        let before = s.store.document.clone();
        s.open_auto_layout();
        assert_eq!(s.layoutui.scope, LayoutScope::Region);
        let moved = s.layoutui.summary.clone().unwrap().moved;
        assert!(moved >= 2, "region boxes move in the preview");
        let far_before = el(&s, "far").clone();
        assert_eq!(
            preview_el(&s, "far"),
            &far_before,
            "far stays in the preview"
        );
        s.close_auto_layout();
        // Opening may pan the view to show the preview; the elements are the drawing.
        assert_eq!(s.store.document.elements, before.elements);

        let mut s = messy();
        s.open_auto_layout();
        assert_eq!(s.layoutui.scope, LayoutScope::Drawing);
        assert!(
            s.layoutui.scope_ids.contains(&"block".to_owned()),
            "drawing scope captures every element"
        );
        s.apply_auto_layout();
        assert_ne!(el(&s, "c").x, 320.0, "drawing scope laid out far boxes");
    }

    #[test]
    fn locks_scenes_parents_and_bindings_survive_apply() {
        let mut s = messy();
        let mut locked = boxed("pin-box", 800.0, 100.0, 120.0, 60.0);
        locked.locked = true;
        let locked_before = locked.clone();
        let mut scene = Element::new("scene", 50.0, 50.0);
        scene.id = "scene-1".into();
        scene.x = 50.0;
        scene.y = 50.0;
        scene.w = 400.0;
        scene.h = 300.0;
        s.store.document.elements.push(locked);
        s.store.document.elements.push(scene);
        s.selected = vec![
            "a".into(),
            "b".into(),
            "c".into(),
            "pin-box".into(),
            "scene-1".into(),
        ];
        s.open_auto_layout();
        assert_eq!(
            preview_el(&s, "pin-box"),
            &locked_before,
            "locked never previews a move"
        );
        s.apply_auto_layout();
        assert_eq!(
            el(&s, "pin-box"),
            &locked_before,
            "locked keeps its exact box"
        );
        let scene_after = el(&s, "scene-1");
        assert_eq!(scene_after.kind, "scene");
        assert_eq!(
            (scene_after.x, scene_after.y, scene_after.w, scene_after.h),
            (50.0, 50.0, 400.0, 300.0),
            "scene frames never move"
        );
        let ab = el(&s, "ab");
        assert_eq!(ab.bindings.as_ref().unwrap().start_id.as_deref(), Some("a"));
        assert_eq!(ab.bindings.as_ref().unwrap().end_id.as_deref(), Some("b"));
        assert_eq!(el(&s, "a").kind, "rect", "still an editable box");
    }

    #[test]
    fn reroute_only_redraws_bound_connectors_and_leaves_boxes() {
        let mut s = state();
        s.store.document.elements = vec![
            boxed("a", 0.0, 0.0, 100.0, 60.0),
            boxed("b", 400.0, 0.0, 100.0, 60.0),
            boxed("block", 170.0, -20.0, 60.0, 100.0),
            bound("call", "a", "b"),
        ];
        let mut loose = Element::new("arrow", 10.0, 200.0);
        loose.id = "loose".into();
        loose.points = vec![[0.0, 0.0], [200.0, 0.0]];
        loose.w = 200.0;
        let loose_before = loose.clone();
        s.store.document.elements.push(loose);
        s.selected = vec!["a".into(), "b".into()];
        let before = s.store.document.clone();
        assert!(s.can_reroute_connectors());
        s.reroute_connectors_only();
        assert_eq!(el(&s, "a").x, 0.0, "boxes never move");
        assert_eq!(el(&s, "b").x, 400.0);
        assert_eq!(
            el(&s, "loose"),
            &loose_before,
            "unbound connectors untouched"
        );
        let call = el(&s, "call");
        assert!(call.points.len() >= 2);
        assert_ne!(
            *call,
            bound("call", "a", "b"),
            "the bound connector was redrawn"
        );
        assert!(s.store.can_undo(), "reroute is one undo step");
        assert!(s.store.undo());
        assert_eq!(s.store.document, before);
        // Already routed now: a second command on the restored drawing routes again,
        // and on its own output it is a stable no-op.
        s.reroute_connectors_only();
        let routed = s.store.document.clone();
        s.reroute_connectors_only();
        assert_eq!(
            s.store.document, routed,
            "rerouting its own output changes nothing"
        );
    }

    #[test]
    fn kind_direction_gaps_and_columns_change_the_cached_plan() {
        let mut s = messy();
        s.selected = vec!["a".into(), "b".into(), "c".into()];
        s.open_auto_layout();
        s.set_layout_kind(LayoutKind::Grid);
        s.step_layout_columns(2);
        assert_eq!(s.layoutui.columns, Some(2));
        let first = preview_el(&s, "a").clone();
        // Typing a gap without submitting must not re-plan: the preview is cached.
        s.layoutui.h_gap_text = TextEdit::new("400");
        assert_eq!(preview_el(&s, "a"), &first, "no recompute while typing");
        s.submit_layout_gap(true);
        assert_eq!(s.layoutui.h_gap, 400.0);
        let wider = preview_el(&s, "b");
        assert!(
            wider.x != first.x || s.layoutui.summary.as_ref().unwrap().changed >= 2,
            "a submitted gap re-plans"
        );
        s.step_layout_gap(false, -LAYOUT_GAP_STEP);
        assert_eq!(s.layoutui.v_gap, 40.0);
        s.set_layout_direction(Some(Direction::LeftRight));
        s.set_layout_kind(LayoutKind::Graph);
        let a = preview_el(&s, "a").clone();
        let b = preview_el(&s, "b").clone();
        assert!(a.x < b.x, "graph LR: predecessor left of successor");
        s.layoutui.h_gap_text = TextEdit::new("junk");
        s.submit_layout_gap(true);
        assert!(
            s.layoutui.error.is_some(),
            "a bad gap is refused in the panel"
        );
        assert_eq!(s.layoutui.h_gap, 400.0, "the last good gap is kept");
    }

    #[test]
    fn a_claim_keeps_apply_from_touching_claimed_work() {
        let mut s = messy();
        s.selected = vec!["a".into(), "b".into(), "c".into()];
        let before = s.store.document.clone();
        crate::app::tests::start_job_in(&mut s, "ses_layout", crate::claims::Area::Whole);
        s.open_auto_layout();
        s.apply_auto_layout();
        assert_eq!(s.store.document, before, "claimed work is not laid out");
        assert!(s.layoutui.open, "the panel stays open after a refusal");
        assert!(s.error.is_some(), "the refusal is shown: {:?}", s.error);
    }

    #[test]
    fn an_empty_drawing_opens_with_a_note_and_applies_nothing() {
        let mut s = state();
        s.open_auto_layout();
        assert!(s.layoutui.open);
        assert_eq!(s.layoutui.scope, LayoutScope::Drawing);
        assert!(s.layoutui.summary.is_none(), "nothing to plan");
        assert!(!s.layout_preview_active());
        s.apply_auto_layout();
        assert!(!s.store.can_undo(), "nothing was committed");
    }

    #[test]
    fn unconnected_equal_circles_gate_engines_and_use_friendly_root_names() {
        let mut s = state();
        for i in 0..5 {
            let mut c = Element::new("ellipse", 40.0 + i as f32 * 80.0, 100.0);
            c.id = format!("el_raw_{i}");
            c.w = 64.0;
            c.h = 64.0;
            s.store.document.elements.push(c);
            s.selected.push(format!("el_raw_{i}"));
        }
        s.open_auto_layout();
        let p = &s.layoutui.profile;
        assert_eq!(p.box_count, 5);
        assert_eq!(p.edge_count, 0);
        assert_eq!(p.bound_connector_count, 0);
        assert!(!p.has_varied_sizes);
        assert!(engine_unavailable_reason(LayoutKind::Tree, p).is_some());
        assert!(engine_unavailable_reason(LayoutKind::MindMap, p).is_some());
        assert!(engine_unavailable_reason(LayoutKind::Masonry, p).is_some());
        assert!(engine_unavailable_reason(LayoutKind::Radial, p).is_none());
        assert!(engine_unavailable_reason(LayoutKind::Grid, p).is_none());

        s.set_layout_kind(LayoutKind::Radial);
        assert_eq!(s.layout_resolved_root_id(), Some("el_raw_0"));
        assert_eq!(s.layout_root_name().as_deref(), Some("Circle #1"));

        // Click Circle #3 on the canvas preview to make it Centre
        let c2 = preview_el(&s, "el_raw_2").clone();
        assert!(s.layout_pick_root_at([c2.x + c2.w / 2.0, c2.y + c2.h / 2.0]));
        assert_eq!(s.layoutui.root.as_deref(), Some("el_raw_2"));
        assert_eq!(s.layout_root_name().as_deref(), Some("Circle #3"));
    }

    #[test]
    fn mindmap_directions_balance_or_place_branches_on_one_side() {
        let mut s = messy();
        s.selected = vec!["a".into(), "b".into(), "c".into()];
        s.open_auto_layout();
        s.set_layout_kind(LayoutKind::MindMap);
        s.set_layout_direction(Some(Direction::LeftRight));
        let root_x = preview_el(&s, "a").x;
        assert!(
            preview_el(&s, "b").x > root_x,
            "LeftRight places branches right"
        );

        s.set_layout_direction(Some(Direction::RightLeft));
        let root_x = preview_el(&s, "a").x;
        assert!(
            preview_el(&s, "b").x < root_x,
            "RightLeft places branches left"
        );
    }

    fn overhanging_text(id: &str, text: &str, rect: &Element) -> Element {
        let mut t = Element::new("text", 0.0, 0.0);
        t.id = id.into();
        t.x = rect.x - 10.0;
        t.y = rect.y + (rect.h - 24.0) / 2.0;
        t.w = rect.w + 20.0;
        t.h = 24.0;
        t.style.align = Some(crate::scene::Align::Center);
        t.label = Some(text.into());
        t
    }

    fn frame1_state() -> AppState {
        let mut s = state();
        let b1 = boxed("box1", 40.0, 40.0, 140.0, 60.0);
        let b2 = boxed("box2", 280.0, 180.0, 140.0, 60.0);
        let b3 = boxed("box3", 520.0, 320.0, 140.0, 60.0);
        let t1 = overhanging_text("t_a", "A", &b1);
        let t2 = overhanging_text("t_b", "B", &b2);
        let t3 = overhanging_text("t_c", "C", &b3);
        s.store.document.elements = vec![
            b1,
            t1,
            b2,
            t2,
            b3,
            t3,
            bound("e12", "box1", "box2"),
            bound("e23", "box2", "box3"),
        ];
        s
    }

    #[test]
    fn frame1_compound_rects_and_overhanging_texts_count_as_three_boxes_and_pick_root() {
        let mut s = frame1_state();
        s.open_auto_layout();
        assert_eq!(s.layoutui.scope, LayoutScope::Drawing);
        assert_eq!(s.layoutui.profile.box_count, 3);
        assert_eq!(s.layoutui.profile.edge_count, 2);
        assert_eq!(s.layoutui.root_candidates, vec!["box1", "box2", "box3"]);
        assert_eq!(s.layoutui.root_labels, vec!["A", "B", "C"]);

        // Clicking on "A"'s center selects Box 1 as layoutui.root.
        s.set_layout_kind(LayoutKind::Tree);
        let ta = preview_el(&s, "t_a").clone();
        assert!(s.layout_pick_root_at([ta.x + ta.w / 2.0, ta.y + ta.h / 2.0]));
        assert_eq!(s.layoutui.root.as_deref(), Some("box1"));
    }

    #[test]
    fn frame1_selection_of_rects_expands_scope_ids_to_include_overhanging_texts() {
        let mut s = frame1_state();
        s.selected = vec!["box1".into(), "box2".into(), "box3".into()];
        s.open_auto_layout();
        assert_eq!(s.layoutui.scope, LayoutScope::Selection);
        assert_eq!(s.layoutui.profile.box_count, 3);
        assert_eq!(s.layoutui.profile.edge_count, 2);
        assert_eq!(s.layoutui.root_labels, vec!["A", "B", "C"]);
        for id in ["box1", "t_a", "box2", "t_b", "box3", "t_c"] {
            assert!(
                s.layoutui.scope_ids.iter().any(|x| x == id),
                "expected {id} in scope_ids: {:?}",
                s.layoutui.scope_ids
            );
        }
    }
}
