//! Shapes panel: a searchable browser over the bundled and user shape packs
//! (`docs/next/shape-packs.md` §5.1). Window state and all actions live here; the view is
//! `view/shapes_panel.rs`. Insertions, favourites, recents and pack management are one undo step
//! each (management edits settings, not the drawing).
use super::{AppState, Modal, Popover};
use crate::ai::{IconLook, Settings};
use crate::assets::Assets;
use crate::canvas_api::stencils;
use crate::canvas_api::{Host, ImageSource, LookRequest};
use crate::packs::format::{PackShape, ShapeType};
use crate::packs::{Filter, LoadedPack, Registry};
use crate::scene::{Author, Document, Element, Hand, LaneOrientation, Port};
use rune::{Drag, FileDialogOptions, Phase, TextEdit, Tx};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// One synthetic entry in the elements browser that is not a pack shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticTile {
    /// UML activity partition: the existing horizontal lane.
    PartitionHorizontal,
    /// UML activity partition: the existing vertical lane.
    PartitionVertical,
    /// Native UML Class element (`uml_class`).
    UmlClass,
    /// Mermaid sequence diagram starter (`diagram` block).
    UmlSequence,
    /// ERD table (`configure_insert(InsertKind::Erd)`).
    ErdTable,
    /// Database cylinder (`database`).
    DatabaseCylinder,
    /// Table (`configure_insert(InsertKind::Table)`).
    Table,
}

const ALL_SYNTHETIC_TILES: &[SyntheticTile] = &[
    SyntheticTile::UmlClass,
    SyntheticTile::UmlSequence,
    SyntheticTile::PartitionHorizontal,
    SyntheticTile::PartitionVertical,
    SyntheticTile::ErdTable,
    SyntheticTile::DatabaseCylinder,
    SyntheticTile::Table,
];

/// Starter Mermaid sequence diagram inserted by the Elements drawer and UML submenu.
pub const SEQUENCE_STARTER: &str = "\
sequenceDiagram
  participant A as Alice
  participant B as Bob
  A->>B: Hello
  B-->>A: Hi
";

/// One row or tile in the current Shapes browser.
#[derive(Clone, Debug)]
pub enum ShapeEntry {
    Header {
        key: String,
        title: String,
        /// A pack category header can be expanded/collapsed; Recent and Favourites cannot.
        toggle: Option<(String, String)>,
        collapsed: bool,
    },
    Tile {
        key: String,
        pack: String,
        id: String,
        name: String,
        synthetic: Option<SyntheticTile>,
    },
}

impl ShapeEntry {
    pub fn key(&self) -> &str {
        match self {
            ShapeEntry::Header { key, .. } | ShapeEntry::Tile { key, .. } => key,
        }
    }
}

/// Shapes panel window state. Never saved with the drawing.
pub struct ShapesPanelState {
    pub query: TextEdit,
    /// None means every enabled pack; Some is a subset of pack ids chosen with the chips.
    pub selected_packs: Option<HashSet<String>>,
    /// True when the panel was opened by Change shape… and choosing replaces the selection.
    pub replace_mode: bool,
    /// The pack manager view is showing instead of the shape browser.
    pub manager_open: bool,
    /// Expanded pack categories on the top-level browser.
    pub expanded: HashSet<(String, String)>,
    /// Pack of the latest placed shape whose categories are expanded by default.
    pub last_used_pack: Option<String>,
    /// Whether the fresh-install default category was expanded once (no recents yet).
    pub default_expanded: bool,
    pub entries: Vec<ShapeEntry>,
    pub header_rows: Vec<usize>,
    /// Bumped whenever `entries` changes, for the virtual grid's key reconciliation.
    pub version: u64,
    /// Bumped whenever `shapes_registry` membership or enabled flags change.
    pub registry_version: u64,
    /// Icon stencil key (`pack/id`) to the in-memory asset name holding its SVG.
    pub icon_assets: HashMap<String, String>,
    /// In-memory image cache for icon thumbnails; created lazily on first panel open.
    pub thumbs: Option<Assets>,
    /// First click arms removing a user pack; the second confirms it.
    pub confirm_remove: Option<String>,
    /// Set on a tile drag so the trailing on_press after a drag does not insert twice.
    pub suppress_tile_click: bool,
}

impl Default for ShapesPanelState {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            selected_packs: None,
            replace_mode: false,
            manager_open: false,
            expanded: HashSet::new(),
            last_used_pack: None,
            default_expanded: false,
            entries: Vec::new(),
            header_rows: Vec::new(),
            version: 0,
            registry_version: 0,
            icon_assets: HashMap::new(),
            thumbs: None,
            confirm_remove: None,
            suppress_tile_click: false,
        }
    }
}

impl ShapesPanelState {
    /// Registers every pack icon's SVG in the panel's in-memory asset cache. Parsing an icon's
    /// thumbnail is done by the normal assets pipeline at 64 logical pixels (through
    /// `svg_pixels`), cached by the Assets cache for subsequent views.
    pub fn register_icons(&mut self, registry: &Registry) {
        let thumbs = Assets::in_memory();
        let mut names = HashMap::new();
        for pack in registry.packs() {
            for shape in &pack.shapes {
                if let Some(svg) = shape.svg.as_deref() {
                    let name = crate::assets::name_for(svg.as_bytes(), "svg");
                    thumbs.put_memory(&name, svg.as_bytes().to_vec());
                    names.insert(format!("{}/{}", pack.meta.id, shape.id), name);
                }
            }
        }
        self.thumbs = Some(thumbs);
        self.icon_assets = names;
    }

    /// Expands the categories of the most recently used pack (and collapses every other pack)
    /// when that pack changed since the browser last opened.
    pub fn expand_last_used(&mut self, registry: &Registry) {
        let last = registry
            .recents()
            .iter()
            .find_map(|key| key.split_once('/').map(|(pack, _)| pack.to_owned()));
        if last != self.last_used_pack {
            self.expanded.clear();
            self.last_used_pack = last.clone();
            self.default_expanded = false;
            if let Some(pack_id) = last
                && let Some(pack) = registry.packs().iter().find(|p| p.meta.id == pack_id)
            {
                for category in &pack.meta.categories {
                    self.expanded
                        .insert((pack.meta.id.clone(), category.id.clone()));
                }
            }
        }
        // Fresh install with no recents: show real shapes on first opening by expanding the
        // first non-empty category of the first real enabled pack (never the test fixture).
        if self.last_used_pack.is_none() && !self.default_expanded {
            let chosen = registry
                .packs()
                .iter()
                .filter(|pack| pack.enabled && pack.meta.id != "test")
                .find_map(|pack| {
                    pack.meta.categories.iter().find_map(|category| {
                        pack.shapes
                            .iter()
                            .any(|shape| {
                                shape.kind != ShapeType::Component
                                    && shape.category.as_deref() == Some(category.id.as_str())
                            })
                            .then(|| (pack.meta.id.clone(), category.id.clone()))
                    })
                });
            if let Some(key) = chosen {
                self.expanded.insert(key);
            }
            self.default_expanded = true;
        }
    }

    pub fn toggle_category(&mut self, pack: &str, category: &str) {
        let key = (pack.to_owned(), category.to_owned());
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
    }

    /// Rebuilds the visible entries from the registry, query, pack filter and expanded state.
    pub fn rebuild(&mut self, registry: &Registry) {
        self.version = self.version.wrapping_add(1);
        self.entries.clear();
        self.header_rows.clear();
        let query = self.query.text.trim().to_lowercase();
        let selected_packs = self.selected_packs.clone();
        let allowed = |pack: &str| selected_packs.as_ref().is_none_or(|set| set.contains(pack));
        let shape_hit = |pack_id: &str, id: &str| -> Option<(LoadedPack, PackShape)> {
            let pack = registry.packs().iter().find(|p| p.meta.id == pack_id)?;
            let shape = pack.shapes.iter().find(|s| s.id == id)?;
            Some((pack.clone(), shape.clone()))
        };
        if query.is_empty() {
            // Recent, Favourites, then each pack's categories.
            let mut recent = Vec::new();
            for key in registry.recents() {
                let Some((pack, id)) = key.split_once('/') else {
                    continue;
                };
                if !allowed(pack) {
                    continue;
                }
                if let Some((loaded, shape)) = shape_hit(pack, id)
                    && loaded.enabled
                {
                    recent.push(ShapeEntry::Tile {
                        key: format!("tile:recent:{pack}/{id}"),
                        pack: pack.to_owned(),
                        id: id.to_owned(),
                        name: shape.name.clone(),
                        synthetic: None,
                    });
                }
            }
            self.push_section("Recent", recent);

            let mut favourite = Vec::new();
            for key in registry.favourites() {
                let Some((pack, id)) = key.split_once('/') else {
                    continue;
                };
                if !allowed(pack) {
                    continue;
                }
                if let Some((loaded, shape)) = shape_hit(pack, id)
                    && loaded.enabled
                {
                    favourite.push(ShapeEntry::Tile {
                        key: format!("tile:fav:{pack}/{id}"),
                        pack: pack.to_owned(),
                        id: id.to_owned(),
                        name: shape.name.clone(),
                        synthetic: None,
                    });
                }
            }
            self.push_section("Favourites", favourite);

            if allowed("data") {
                let tiles = vec![
                    synthetic_tile(SyntheticTile::ErdTable, "cat"),
                    synthetic_tile(SyntheticTile::DatabaseCylinder, "cat"),
                    synthetic_tile(SyntheticTile::Table, "cat"),
                ];
                self.push_toggle_section("data", "tables", "Data & Tables", tiles);
            }

            if allowed("uml") {
                let tiles = vec![
                    synthetic_tile(SyntheticTile::UmlClass, "cat"),
                    synthetic_tile(SyntheticTile::UmlSequence, "cat"),
                ];
                self.push_toggle_section("uml", "diagrams", "UML · Diagrams", tiles);
            }

            for pack in registry.packs() {
                if !pack.enabled || !allowed(&pack.meta.id) {
                    continue;
                }
                for category in &pack.meta.categories {
                    let mut tiles = Vec::new();
                    for shape in pack.shapes.iter().filter(|s| {
                        s.category.as_deref() == Some(category.id.as_str())
                            && s.kind != ShapeType::Component
                    }) {
                        tiles.push(ShapeEntry::Tile {
                            key: format!("tile:cat:{}/{}", pack.meta.id, shape.id),
                            pack: pack.meta.id.clone(),
                            id: shape.id.clone(),
                            name: shape.name.clone(),
                            synthetic: None,
                        });
                    }
                    if pack.meta.id == "uml" && category.id == "activity" {
                        tiles.push(synthetic_tile(SyntheticTile::PartitionHorizontal, "cat"));
                        tiles.push(synthetic_tile(SyntheticTile::PartitionVertical, "cat"));
                    }
                    let title = if pack.meta.categories.len() > 1 || pack.meta.id != "uml" {
                        format!("{} · {}", pack.meta.name, category.name)
                    } else {
                        category.name.clone()
                    };
                    self.push_toggle_section(&pack.meta.id, &category.id, &title, tiles);
                }
            }
        } else {
            // One flat ranked grid of matches across the selected packs.
            let mut scored: Vec<(i32, usize, ShapeEntry)> = Vec::new();
            let mut order = 0usize;
            for (pack, shape, score) in registry.search(&query, &Filter::all(), 10_000) {
                if !allowed(&pack.meta.id) {
                    continue;
                }
                scored.push((
                    score,
                    order,
                    ShapeEntry::Tile {
                        key: format!("tile:search:{}/{}", pack.meta.id, shape.id),
                        pack: pack.meta.id.clone(),
                        id: shape.id.clone(),
                        name: shape.name.clone(),
                        synthetic: None,
                    },
                ));
                order += 1;
            }
            for &tile in ALL_SYNTHETIC_TILES {
                let (pack, _, name, keywords, category_hint) = synthetic_meta(tile);
                if !allowed(pack) {
                    continue;
                }
                if let Some(score) = crate::packs::score_text(
                    &query,
                    &[(name, 100), (keywords, 40), (category_hint, 20)],
                ) {
                    scored.push((score, order, synthetic_tile(tile, "search")));
                    order += 1;
                }
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            self.entries.extend(scored.into_iter().map(|(_, _, e)| e));
            self.header_rows.clear();
        }
    }

    fn push_toggle_section(
        &mut self,
        pack: &str,
        category: &str,
        title: &str,
        tiles: Vec<ShapeEntry>,
    ) {
        let collapsed = !self.expanded.contains(&(pack.to_owned(), category.to_owned()));
        let header = ShapeEntry::Header {
            key: format!("header:{pack}:{category}"),
            title: title.to_owned(),
            toggle: Some((pack.to_owned(), category.to_owned())),
            collapsed,
        };
        self.header_rows.push(self.entries.len());
        self.entries.push(header);
        if !collapsed {
            self.entries.extend(tiles);
        }
    }

    fn push_section(&mut self, title: &str, tiles: Vec<ShapeEntry>) {
        self.header_rows.push(self.entries.len());
        self.entries.push(ShapeEntry::Header {
            key: format!("header:{}", title.to_lowercase().replace(' ', "-")),
            title: title.to_owned(),
            toggle: None,
            collapsed: false,
        });
        self.entries.extend(tiles);
    }
}

fn synthetic_meta(
    tile: SyntheticTile,
) -> (&'static str, &'static str, &'static str, &'static str, &'static str) {
    match tile {
        SyntheticTile::PartitionHorizontal => (
            "uml",
            "partition-horizontal",
            "Partition (horizontal lane)",
            "partition horizontal swimlane lane activity uml",
            "uml activity",
        ),
        SyntheticTile::PartitionVertical => (
            "uml",
            "partition-vertical",
            "Partition (vertical lane)",
            "partition vertical swimlane lane activity uml",
            "uml activity",
        ),
        SyntheticTile::UmlClass => (
            "uml",
            "native-class",
            "Class",
            "uml class diagram native box attributes operations oop",
            "uml diagrams",
        ),
        SyntheticTile::UmlSequence => (
            "uml",
            "native-sequence",
            "Sequence diagram",
            "uml sequence diagram mermaid participant lifeline message",
            "uml diagrams",
        ),
        SyntheticTile::ErdTable => (
            "data",
            "erd-table",
            "ERD table",
            "erd entity relationship database table schema field sql data",
            "data tables",
        ),
        SyntheticTile::DatabaseCylinder => (
            "data",
            "database-cylinder",
            "Database cylinder",
            "database cylinder db storage sql data",
            "data tables",
        ),
        SyntheticTile::Table => (
            "data",
            "table",
            "Table",
            "table grid rows columns spreadsheet data",
            "data tables",
        ),
    }
}

fn synthetic_tile(tile: SyntheticTile, scope: &str) -> ShapeEntry {
    let (pack, id, name, _, _) = synthetic_meta(tile);
    ShapeEntry::Tile {
        key: format!("tile:{scope}:{pack}/{id}"),
        pack: pack.into(),
        id: id.into(),
        name: name.into(),
        synthetic: Some(tile),
    }
}

/// A minimal canvas-API host for storing an SVG icon as a drawing asset from the editor UI.
struct UiHost<'a> {
    assets: &'a Assets,
}

impl Host for UiHost<'_> {
    fn look(&mut self, _request: &LookRequest) -> Result<Vec<u8>, String> {
        Err("The shapes panel does not render".into())
    }
    fn read_image(&mut self, _source: &ImageSource) -> Result<Vec<u8>, String> {
        Err("The shapes panel does not read images".into())
    }
    fn place_image(&mut self, bytes: &[u8], _extension: &str) -> Result<String, String> {
        self.assets
            .add_bytes(bytes)
            .map(|added| added.name)
            .map_err(|e| format!("Cannot store the shape's image: {e}"))
    }
    fn strokes_added(&mut self, _change: &crate::canvas_api::Change) {}
}

impl AppState {
    fn ensure_shapes_registry(&mut self) -> bool {
        let loaded = self.shapes_registry.borrow().is_none();
        if loaded {
            let registry = if self.snapshot_only || self.canvas_only {
                Registry::load_in(&crate::paths::data_dir(), &self.settings)
            } else {
                Registry::load()
            };
            *self.shapes_registry.borrow_mut() = Some(registry);
        }
        if self.shapes_panel.thumbs.is_none() || self.shapes_panel.icon_assets.is_empty() {
            let reg = self.shapes_registry.borrow();
            if let Some(reg) = reg.as_ref() {
                self.shapes_panel.register_icons(reg);
            }
        }
        loaded
    }

    fn sync_shape_settings(&mut self) {
        let reg = self.shapes_registry.borrow();
        let Some(reg) = reg.as_ref() else {
            return;
        };
        self.settings.packs_disabled = reg
            .packs()
            .iter()
            .filter(|p| !p.enabled)
            .map(|p| p.meta.id.clone())
            .collect();
        self.settings.shape_favourites = reg.favourites().to_vec();
        self.settings.shape_recents = reg.recents().to_vec();
    }

    /// Opens the Shapes panel in its normal insert mode.
    pub fn open_shapes_panel(&mut self) {
        if self.modal != Modal::None || self.presenting() {
            return;
        }
        self.context_menu = None;
        self.ensure_shapes_registry();
        {
            let reg = self.shapes_registry.borrow();
            if let Some(reg) = reg.as_ref() {
                self.shapes_panel.expand_last_used(reg);
            }
        }
        self.sync_shape_settings();
        self.shapes_panel.replace_mode = false;
        self.shapes_panel.manager_open = false;
        self.shapes_panel.query.focused = true;
        {
            let reg = self.shapes_registry.borrow();
            if let Some(reg) = reg.as_ref() {
                self.shapes_panel.rebuild(reg);
            }
        }
        self.popover = Some(Popover::Shapes);
    }

    /// Opens the Elements drawer narrowed to a single pack or synthetic category id
    /// (e.g. `"uml"`, `"ui"`, `"data"`).
    pub fn open_shapes_panel_pack(&mut self, pack_id: &str) {
        if self.modal != Modal::None || self.presenting() {
            return;
        }
        self.context_menu = None;
        self.ensure_shapes_registry();
        self.sync_shape_settings();
        let mut set = HashSet::new();
        set.insert(pack_id.to_owned());
        self.shapes_panel.selected_packs = Some(set);
        self.shapes_panel.replace_mode = false;
        self.shapes_panel.manager_open = false;
        self.shapes_panel.query = TextEdit::new("");
        self.shapes_panel.query.focused = true;
        self.expand_pack_categories(pack_id);
        {
            let reg = self.shapes_registry.borrow();
            if let Some(reg) = reg.as_ref() {
                self.shapes_panel.rebuild(reg);
            }
        }
        self.popover = Some(Popover::Shapes);
    }

    fn expand_pack_categories(&mut self, pack_id: &str) {
        match pack_id {
            "data" => {
                self.shapes_panel
                    .expanded
                    .insert(("data".into(), "tables".into()));
            }
            "uml" => {
                self.shapes_panel
                    .expanded
                    .insert(("uml".into(), "diagrams".into()));
                let reg = self.shapes_registry.borrow();
                if let Some(pack) = reg
                    .as_ref()
                    .and_then(|r| r.packs().iter().find(|p| p.meta.id == "uml"))
                {
                    for category in &pack.meta.categories {
                        self.shapes_panel
                            .expanded
                            .insert((pack.meta.id.clone(), category.id.clone()));
                    }
                }
            }
            other => {
                let reg = self.shapes_registry.borrow();
                if let Some(pack) = reg
                    .as_ref()
                    .and_then(|r| r.packs().iter().find(|p| p.meta.id == other))
                {
                    for category in &pack.meta.categories {
                        self.shapes_panel
                            .expanded
                            .insert((pack.meta.id.clone(), category.id.clone()));
                    }
                }
            }
        }
    }

    /// Toggles the Shapes panel when already open.
    #[allow(dead_code)]
    pub fn toggle_shapes_panel(&mut self) {
        if self.popover == Some(Popover::Shapes) {
            self.close_shapes_panel();
        } else {
            self.open_shapes_panel();
        }
    }

    pub fn close_shapes_panel(&mut self) {
        if self.popover == Some(Popover::Shapes) {
            self.popover = None;
        }
        self.shapes_panel.query.focused = false;
        self.shapes_panel.manager_open = false;
        self.shapes_panel.replace_mode = false;
    }

    /// Whether at least one selected unlocked element can change shape.
    pub fn can_change_shape(&self) -> bool {
        self.gesture.is_none()
            && self.modal == Modal::None
            && self.selected.iter().any(|id| {
                self.store
                    .document
                    .elements
                    .iter()
                    .find(|e| &e.id == id)
                    .is_some_and(replaceable)
            })
    }

    /// Opens the Shapes panel in replace mode from the context menu or palette.
    pub fn open_change_shape_panel(&mut self) {
        if !self.can_change_shape() {
            return;
        }
        self.context_menu = None;
        self.ensure_shapes_registry();
        {
            let reg = self.shapes_registry.borrow();
            if let Some(reg) = reg.as_ref() {
                self.shapes_panel.expand_last_used(reg);
                self.shapes_panel.rebuild(reg);
            }
        }
        self.shapes_panel.replace_mode = true;
        self.shapes_panel.manager_open = false;
        self.shapes_panel.query = TextEdit::new("");
        self.shapes_panel.query.focused = true;
        self.popover = Some(Popover::Shapes);
    }

    /// Rebuilds the browser after the query, filter or a pack changed.
    pub fn refresh_shapes_browser(&mut self) {
        self.ensure_shapes_registry();
        let reg = self.shapes_registry.borrow();
        if let Some(reg) = reg.as_ref() {
            self.shapes_panel.rebuild(reg);
        }
    }

    /// Esc in the search field clears a non-empty query first, then closes the panel.
    pub fn shapes_search_key(&mut self, ev: &rune::KeyEvent) -> bool {
        if !matches!(ev.key, rune::Key::Escape) {
            return false;
        }
        if !self.shapes_panel.query.text.is_empty() {
            self.shapes_panel.query = TextEdit::new("");
            self.shapes_panel.query.focused = true;
            self.refresh_shapes_browser();
        } else {
            self.close_shapes_panel();
        }
        true
    }

    /// Selects a pack chip by soloing it; clicking the already-soloed pack returns to `All`.
    pub fn select_shape_pack_chip(&mut self, pack: Option<&str>) {
        match pack {
            None => self.shapes_panel.selected_packs = None,
            Some(id) => {
                let already_solo = self
                    .shapes_panel
                    .selected_packs
                    .as_ref()
                    .is_some_and(|set| set.len() == 1 && set.contains(id));
                if already_solo {
                    self.shapes_panel.selected_packs = None;
                } else {
                    let mut set = HashSet::new();
                    set.insert(id.to_owned());
                    self.shapes_panel.selected_packs = Some(set);
                    self.expand_pack_categories(id);
                }
            }
        }
        self.refresh_shapes_browser();
    }

    /// Right-click or long-press on a pack chip narrows to just that pack.
    pub fn solo_shape_pack_chip(&mut self, pack: &str) {
        let mut set = HashSet::new();
        set.insert(pack.to_owned());
        self.shapes_panel.selected_packs = Some(set);
        self.expand_pack_categories(pack);
        self.refresh_shapes_browser();
    }

    pub fn toggle_shape_category(&mut self, pack: &str, category: &str) {
        self.shapes_panel.toggle_category(pack, category);
        self.refresh_shapes_browser();
    }

    /// Whether the installed packs contain any icon shape (so the Picture/Ink toggle is offered).
    pub fn packs_have_icons(&self) -> bool {
        let reg = self.shapes_registry.borrow();
        reg.as_ref().is_some_and(|reg| {
            reg.packs().iter().any(|pack| {
                pack.shapes
                    .iter()
                    .any(|shape| shape.kind == ShapeType::Icon)
            })
        })
    }

    /// Sets the default inserted-icon look, saving settings when the window is interactive.
    pub fn set_icon_look(&mut self, look: IconLook) {
        if self.settings.icon_look == look {
            return;
        }
        self.settings.icon_look = look;
        if !(self.snapshot_only || self.canvas_only) {
            match Settings::update(|s| s.icon_look = look) {
                Ok(updated) => self.settings = updated,
                Err(error) => self.error = Some(format!("Settings: {error}")),
            }
        }
        self.status = match look {
            IconLook::Picture => "Icons: Picture look".into(),
            IconLook::Ink => "Icons: Ink look".into(),
        };
    }

    pub fn toggle_shape_favourite(&mut self, pack: &str, id: &str) {
        self.ensure_shapes_registry();
        let key = format!("{pack}/{id}");
        let now = {
            let mut reg = self.shapes_registry.borrow_mut();
            let Some(reg) = reg.as_mut() else { return };
            reg.toggle_favourite(&key)
        };
        self.sync_shape_settings();
        self.refresh_shapes_browser();
        self.status = if now {
            format!("Added {key} to favourites")
        } else {
            format!("Removed {key} from favourites")
        };
    }

    /// The centre at which a click-inserted shape lands: the centre of the unobstructed canvas,
    /// cascading repeats of the same stencil by 36 units, like component instances.
    fn shape_insert_centre(&self, stencil_key: &str) -> [f32; 2] {
        let [left, top, right, bottom] = self.unobstructed_canvas_rect();
        if right <= left || bottom <= top {
            return self.cursor_world();
        }
        let screen = [(left + right) / 2.0, (top + bottom) / 2.0];
        let mut centre = self.screen_to_world(screen[0], screen[1]);
        let placed = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|s| format!("{}/{}", s.pack, s.id) == stencil_key)
            })
            .count();
        let offset = (placed % 5) as f32 * 36.0;
        centre[0] += offset;
        centre[1] += offset;
        centre
    }

    /// A tile press from the UI: ignored when it is the trailing press of a drag (the drag's
    /// ShapeDrop already inserted the shape at the drop point).
    pub fn click_shape_tile(&mut self, pack: &str, id: &str, synthetic: Option<SyntheticTile>) {
        if self.shapes_panel.suppress_tile_click {
            self.shapes_panel.suppress_tile_click = false;
            return;
        }
        self.choose_shape_tile(pack, id, synthetic);
    }

    pub fn choose_shape_tile(&mut self, pack: &str, id: &str, synthetic: Option<SyntheticTile>) {
        if let Some(tile) = synthetic {
            match tile {
                SyntheticTile::PartitionHorizontal => {
                    let centre = self.shape_insert_centre(&format!("uml/{id}"));
                    self.insert_partition_lane(LaneOrientation::Horizontal, centre);
                }
                SyntheticTile::PartitionVertical => {
                    let centre = self.shape_insert_centre(&format!("uml/{id}"));
                    self.insert_partition_lane(LaneOrientation::Vertical, centre);
                }
                SyntheticTile::UmlClass => self.insert("uml_class"),
                SyntheticTile::UmlSequence => self.insert_sequence_diagram(),
                SyntheticTile::ErdTable => self.configure_insert(super::InsertKind::Erd),
                SyntheticTile::DatabaseCylinder => self.insert("database"),
                SyntheticTile::Table => self.configure_insert(super::InsertKind::Table),
            }
            return;
        }
        if self.shapes_panel.replace_mode {
            self.replace_selection_with_stencil(pack, id);
        } else {
            self.arm_stencil(pack, id);
        }
    }

    /// Arms a stencil for repeated click-to-place on the canvas until Esc.
    pub fn arm_stencil(&mut self, pack: &str, id: &str) {
        self.ensure_shapes_registry();
        let meta = {
            let reg = self.shapes_registry.borrow();
            let reg = reg.as_ref().expect("registry loaded");
            reg.shape(pack, id)
                .filter(|(_, s)| s.kind != ShapeType::Component)
                .map(|(_, s)| (s.name.clone(), s.size))
        };
        let Some((name, size)) = meta else {
            self.insert_stencil_at_view_centre(pack, id);
            return;
        };
        self.armed_stencil = Some(super::ArmedStencil {
            pack: pack.to_owned(),
            id: id.to_owned(),
            name: name.clone(),
            size,
        });
        self.popover = None;
        self.status = format!("Click on canvas to place {name} · Esc to stop");
    }

    /// Inserts a Mermaid `sequenceDiagram` starter block at the cursor world position.
    pub fn insert_sequence_diagram(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None || self.presenting() {
            return;
        }
        let [x, y] = self.cursor_world();
        let mut element = self.defaults.element("diagram", x, y);
        element.author = Some(Author::User);
        element.diagram = Some(crate::scene::DiagramData {
            lang: crate::scene::DiagramLang::Mermaid,
            text: SEQUENCE_STARTER.into(),
            placed: std::collections::BTreeMap::new(),
            direction: None,
            reveal: None,
        });
        let id = element.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(element);
        crate::architecture::adopt(&mut next, std::slice::from_ref(&id));
        if self.commit(next) {
            self.selected = vec![id];
            self.tool = super::command::Tool::Select;
            self.status = "Inserted sequence diagram".into();
        }
    }

    pub fn insert_stencil_at_view_centre(&mut self, pack: &str, id: &str) {
        let key = format!("{pack}/{id}");
        let centre = self.shape_insert_centre(&key);
        self.insert_stencil_at(pack, id, centre);
    }

    /// Inserts a shape at `centre` (world units); used by click and drag inserts.
    pub fn insert_stencil_at(&mut self, pack: &str, id: &str, centre: [f32; 2]) {
        if self.gesture_active()
            && !matches!(
                self.gesture,
                Some(super::gesture::Gesture::ShapeDrop { .. })
            )
        {
            return;
        }
        if self.modal != Modal::None || self.presenting() {
            return;
        }
        self.ensure_shapes_registry();
        let Some((top_left, default_size)) = ({
            let reg = self.shapes_registry.borrow();
            let reg = reg.as_ref().expect("registry loaded");
            let Some((_loaded, shape)) = reg.shape(pack, id) else {
                self.error = Some(format!("No shape {pack}/{id} in the enabled packs"));
                return;
            };
            let size = shape.size;
            if shape.kind == ShapeType::Component {
                self.error = Some(format!("{pack}/{id} is a component, not a shape"));
                return;
            }
            Some(([centre[0] - size[0] / 2.0, centre[1] - size[1] / 2.0], size))
        }) else {
            return;
        };
        let _ = default_size;
        let mut next = self.store.document.clone();
        let defaults = self.defaults.as_ref().clone();
        let settings = self.settings.clone();
        let result = {
            let reg = self.shapes_registry.borrow();
            let reg = reg.as_ref().expect("registry loaded");
            let Some((loaded, shape)) = reg.shape(pack, id) else {
                return;
            };
            place_for_ui(
                &mut next,
                &self.assets,
                loaded,
                shape,
                top_left,
                None,
                &defaults,
                settings.icon_look,
                None,
            )
        };
        let mut elems = match result {
            Ok(elems) => elems,
            Err(message) => {
                self.error = Some(message);
                return;
            }
        };
        let main_id = elems[0].id.clone();
        for e in &mut elems {
            e.author = Some(Author::User);
        }
        next.elements.append(&mut elems);
        crate::architecture::adopt(&mut next, std::slice::from_ref(&main_id));
        if next
            .elements
            .iter()
            .any(|e| e.id == main_id && e.kind == "frame")
        {
            crate::architecture::adopt_children_into_frame(&mut next, &main_id);
        }
        if self.commit(next) {
            self.selected = vec![main_id];
            self.tool = super::command::Tool::Select;
            let name = {
                let reg = self.shapes_registry.borrow();
                reg.as_ref()
                    .and_then(|reg| reg.shape(pack, id))
                    .map(|(_, shape)| shape.name.clone())
                    .unwrap_or_else(|| id.to_owned())
            };
            self.status = format!("Inserted {name}");
            {
                let mut reg = self.shapes_registry.borrow_mut();
                if let Some(reg) = reg.as_mut() {
                    reg.record_recent(&format!("{pack}/{id}"));
                }
            }
            self.sync_shape_settings();
            {
                let reg = self.shapes_registry.borrow();
                if let Some(reg) = reg.as_ref() {
                    self.shapes_panel.expand_last_used(reg);
                    self.shapes_panel.rebuild(reg);
                }
            }
        }
    }

    fn insert_partition_lane(&mut self, orientation: LaneOrientation, centre: [f32; 2]) {
        if self.modal != Modal::None || self.presenting() {
            return;
        }
        let mut next = self.store.document.clone();
        let mut lane = crate::architecture::lane(centre[0], centre[1], orientation, "Partition");
        lane.author = Some(Author::User);
        let id = lane.id.clone();
        next.elements.push(lane);
        if self.commit(next) {
            self.selected = vec![id];
            self.tool = super::command::Tool::Select;
            self.status = "Inserted activity partition".into();
        }
    }

    fn replace_selection_with_stencil(&mut self, pack: &str, id: &str) {
        let targets: Vec<String> = self
            .selected
            .iter()
            .filter(|id| {
                self.store
                    .document
                    .elements
                    .iter()
                    .find(|e| &e.id == *id)
                    .is_some_and(replaceable)
            })
            .cloned()
            .collect();
        if targets.is_empty() {
            self.error = Some("Select an unlocked shape to replace".into());
            return;
        }
        self.ensure_shapes_registry();
        let wanted = format!("{pack}/{id}");
        let mut next = self.store.document.clone();
        let mut draft = crate::canvas_api::Draft::new(
            next.clone(),
            self.store.revision,
            crate::canvas_api::Profile::Editor,
            crate::canvas_api::Mode::Draw,
        );
        let mut host = UiHost {
            assets: &self.assets,
        };
        let error = {
            let reg = self.shapes_registry.borrow();
            let Some(reg) = reg.as_ref() else { return };
            let mut error = None;
            for target in &targets {
                let look = next
                    .elements
                    .iter()
                    .find(|e| &e.id == target)
                    .and_then(crate::icons::look_of)
                    .or(Some(self.settings.icon_look));
                if let Err(message) = stencils::replace_stencil(
                    &mut draft, &mut next, target, &wanted, reg, &mut host, look,
                ) {
                    error = Some(message);
                    break;
                }
            }
            error
        };
        if let Some(message) = error {
            self.error = Some(message);
            return;
        }
        if self.commit(next) {
            self.status = format!("Changed shape to {wanted}");
            {
                let mut reg = self.shapes_registry.borrow_mut();
                if let Some(reg) = reg.as_mut() {
                    reg.record_recent(&wanted);
                }
            }
            self.sync_shape_settings();
            self.close_shapes_panel();
        }
    }

    /// Starts or updates a drag from a shapes tile. `ShapeDrop` carries the drop point in world
    /// units; releasing inserts the shape there, and Esc cancels.
    pub fn shape_tile_drag(&mut self, pack: &str, id: &str, drag: &Drag, _tx: &mut Tx) {
        match drag.phase {
            Phase::Down => {
                // A plain click also delivers drag Down/Up without a Move; wait for movement so
                // the tile's on_press is the only insert path for a click.
                self.shapes_panel.suppress_tile_click = false;
            }
            Phase::Move => {
                if self.modal != Modal::None || self.presenting() {
                    return;
                }
                self.shapes_panel.suppress_tile_click = true;
                let at = self.screen_to_world(drag.window[0], drag.window[1]);
                match &mut self.gesture {
                    Some(super::gesture::Gesture::ShapeDrop {
                        pack: p,
                        id: i,
                        at: current,
                    }) if p == pack && i == id => *current = at,
                    _ => {
                        self.gesture = Some(super::gesture::Gesture::ShapeDrop {
                            pack: pack.to_owned(),
                            id: id.to_owned(),
                            at,
                        });
                    }
                }
            }
            Phase::Up => {
                let at = self.screen_to_world(drag.window[0], drag.window[1]);
                let ours = matches!(
                    &self.gesture,
                    Some(super::gesture::Gesture::ShapeDrop { pack: p, id: i, .. })
                        if p == pack && i == id
                );
                if !ours {
                    return;
                }
                self.gesture = None;
                if drag.cancelled() {
                    return;
                }
                if pack == "uml" && id == "partition-horizontal" {
                    self.insert_partition_lane(LaneOrientation::Horizontal, at);
                } else if pack == "uml" && id == "partition-vertical" {
                    self.insert_partition_lane(LaneOrientation::Vertical, at);
                } else if let Some(tile) = ALL_SYNTHETIC_TILES.iter().copied().find(|t| {
                    let (p, i, _, _, _) = synthetic_meta(*t);
                    p == pack && i == id
                }) {
                    let prev = self.cursor;
                    self.cursor = Some(self.world_to_screen(at[0], at[1]));
                    self.choose_shape_tile(pack, id, Some(tile));
                    self.cursor = prev;
                } else {
                    self.insert_stencil_at(pack, id, at);
                }
            }
        }
    }

    pub fn choose_pack_install(&mut self, tx: &mut Tx) {
        if self.gesture_active() || self.modal != Modal::None {
            return;
        }
        let directory = self
            .file
            .as_deref()
            .and_then(|f| f.parent().map(|p| p.to_path_buf()));
        tx.open_file(
            FileDialogOptions {
                title: "Install a shape pack".into(),
                directory,
                ..Default::default()
            }
            .filter("Crtalo shape packs", &["json"]),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => s.install_pack_file(path),
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }

    pub fn install_pack_file(&mut self, path: PathBuf) {
        self.ensure_shapes_registry();
        let installed = {
            let mut reg = self.shapes_registry.borrow_mut();
            let Some(reg) = reg.as_mut() else { return };
            reg.install(&path)
        };
        match installed {
            Ok(meta) => {
                self.shapes_panel.registry_version = self.shapes_panel.registry_version.wrapping_add(1);
                self.sync_shape_settings();
                {
                    let reg = self.shapes_registry.borrow();
                    if let Some(reg) = reg.as_ref() {
                        self.shapes_panel.register_icons(reg);
                        self.shapes_panel.expand_last_used(reg);
                        self.shapes_panel.rebuild(reg);
                    }
                }
                self.status = format!("Installed {} {}", meta.name, meta.version);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Cannot install pack: {e}")),
        }
    }

    pub fn remove_pack(&mut self, id: &str) {
        self.ensure_shapes_registry();
        let removed = {
            let mut reg = self.shapes_registry.borrow_mut();
            let Some(reg) = reg.as_mut() else { return };
            reg.remove(id)
        };
        match removed {
            Ok(()) => {
                self.shapes_panel.registry_version = self.shapes_panel.registry_version.wrapping_add(1);
                self.shapes_panel.confirm_remove = None;
                self.sync_shape_settings();
                {
                    let reg = self.shapes_registry.borrow();
                    if let Some(reg) = reg.as_ref() {
                        self.shapes_panel.register_icons(reg);
                        self.shapes_panel.expand_last_used(reg);
                        self.shapes_panel.rebuild(reg);
                    }
                }
                self.status = format!("Removed pack {id}");
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Cannot remove pack: {e}")),
        }
    }

    pub fn set_pack_enabled(&mut self, id: &str, on: bool) {
        self.ensure_shapes_registry();
        {
            let mut reg = self.shapes_registry.borrow_mut();
            let Some(reg) = reg.as_mut() else { return };
            reg.set_enabled(id, on);
        }
        self.shapes_panel.registry_version = self.shapes_panel.registry_version.wrapping_add(1);
        self.sync_shape_settings();
        self.refresh_shapes_browser();
    }

    pub fn show_pack_manager(&mut self, open: bool) {
        self.shapes_panel.manager_open = open;
        self.shapes_panel.query.focused = !open;
        if !open {
            self.refresh_shapes_browser();
        }
    }
}

fn replaceable(e: &Element) -> bool {
    !e.locked
        && (matches!(e.kind.as_str(), "shape" | "rect" | "ellipse" | "diamond")
            || (e.kind == "image" && e.stencil.is_some()))
}

/// Inserts elements for a pack stencil from the app UI. This reuses the script API's
/// `place_stencil` for all pack parsing, colour tokens, icons and ports, then applies the
/// editor's current hand and default style where the pack does not set a style. UML system
/// boundaries and packages become `frame` elements carrying the pack outline, so they adopt
/// their children; the shape description keeps its ports and default relation.
#[allow(clippy::too_many_arguments)]
fn place_for_ui(
    doc: &mut Document,
    assets: &Assets,
    pack: &LoadedPack,
    shape: &PackShape,
    at: [f32; 2],
    size: Option<[f32; 2]>,
    defaults: &super::command::Defaults,
    icon_look: IconLook,
    ports_override: Option<Vec<Port>>,
) -> Result<Vec<Element>, String> {
    let icon_style = crate::icons::IconStyle {
        stroke: defaults.stroke.clone(),
        stroke_width: defaults.shape.width,
        hand: (defaults.shape.hand != Hand::Clean).then_some(defaults.shape.hand),
        opacity: defaults.opacity,
        font: Some(defaults.font),
        font_size: Some(defaults.font_size),
        text_color: None,
        align: Some(defaults.align),
    };
    let mut host = UiHost { assets };
    let look = match shape.kind {
        ShapeType::Icon => Some(icon_look),
        ShapeType::Path | ShapeType::Component => None,
    };
    let mut elems = stencils::place_stencil(
        doc,
        &mut host,
        pack,
        shape,
        at,
        size,
        None,
        look,
        &icon_style,
        ports_override,
    )?;
    for e in &mut elems {
        e.author = Some(Author::User);
    }
    if let Some(main) = elems.first_mut() {
        main.hand = (defaults.shape.hand != Hand::Clean).then_some(defaults.shape.hand);
        if shape.kind == ShapeType::Path {
            if shape.style.is_none() {
                // Packs without an explicit style keep the pack's default paper fill and
                // shape hand; the current style supplies stroke, width, opacity and type.
                main.style.stroke = defaults.stroke.clone();
                main.style.stroke_width = defaults.shape.width;
                main.style.opacity = defaults.opacity;
                main.style.font = Some(defaults.font);
                main.style.font_size = Some(defaults.font_size);
                main.style.align = Some(defaults.align);
            } else {
                main.style.opacity = defaults.opacity;
            }
            if pack.meta.id == "uml" && matches!(shape.id.as_str(), "system-boundary" | "package") {
                main.kind = "frame".into();
                main.style.corner_radius = 0.0;
            }
        }
    }
    Ok(elems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::app::{InsertKind, Modal, Popover, on_key};
    use crate::scene::Element;
    use rune::{Key, KeyEvent, Mods, Tx};

    fn isolated(label: &str) -> (AppState, PathBuf) {
        let mut s = state();
        let root = std::env::temp_dir().join(format!(
            "crtalo-sp4-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let reg = Registry::load_in(&root, &s.settings);
        s.shapes_panel.register_icons(&reg);
        *s.shapes_registry.borrow_mut() = Some(reg);
        (s, root)
    }

    fn entry_ids(s: &AppState) -> Vec<String> {
        s.shapes_panel
            .entries
            .iter()
            .map(|e| match e {
                ShapeEntry::Tile { pack, id, .. } => format!("{pack}/{id}"),
                ShapeEntry::Header { key, .. } => format!("HEADER {key}"),
            })
            .collect()
    }

    fn open_panel(s: &mut AppState) {
        s.open_shapes_panel();
    }

    fn search(s: &mut AppState, text: &str) {
        s.shapes_panel.query = TextEdit::new(text);
        s.shapes_panel.query.focused = true;
        s.refresh_shapes_browser();
    }

    #[test]
    fn slash_s_and_the_insert_menu_open_the_shapes_panel() {
        let (mut s, root) = isolated("open");
        let mut tx = Tx::default();
        let key = |k: Key| KeyEvent {
            key: k,
            mods: Mods::default(),
        };
        assert!(on_key(&mut s, &key(Key::Text("/".into())), &mut tx));
        assert_eq!(s.popover, Some(Popover::DiagramMenu));
        assert!(on_key(&mut s, &key(Key::Text("s".into())), &mut tx));
        assert_eq!(s.popover, Some(Popover::Shapes));
        assert!(s.shapes_panel.query.focused);
        assert!(entry_ids(&s).iter().any(|e| e == "HEADER header:recent"));
        assert!(
            entry_ids(&s)
                .iter()
                .any(|e| e == "HEADER header:favourites")
        );
        search(&mut s, "gateway");
        assert!(s.shapes_search_key(&key(Key::Escape)));
        assert_eq!(s.popover, Some(Popover::Shapes));
        assert!(s.shapes_panel.query.text.is_empty());
        assert!(s.shapes_search_key(&key(Key::Escape)));
        assert_eq!(s.popover, None);
        s.configure_insert(InsertKind::Erd);
        assert_eq!(s.modal, Modal::InsertOptions);
        s.cancel_insert_options();
        let _ = InsertKind::Table;
        open_panel(&mut s);
        assert_eq!(s.popover, Some(Popover::Shapes));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fresh_install_expands_a_real_category_and_shows_shapes_not_the_test_pack() {
        let (mut s, root) = isolated("fresh");
        open_panel(&mut s);
        assert!(
            s.shapes_panel
                .expanded
                .contains(&("network".into(), "devices".into())),
            "fresh install expands the first real category: {:?}",
            s.shapes_panel.expanded
        );
        let ids = entry_ids(&s);
        assert!(ids.iter().any(|e| e == "network/user"), "{ids:?}");
        assert!(
            !ids.iter().any(|e| e.starts_with("test/")),
            "the test fixture is collapsed and not shown as a fresh category: {ids:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn typing_gateway_finds_bpmn_gateways_in_one_flat_grid() {
        let (mut s, root) = isolated("search");
        open_panel(&mut s);
        search(&mut s, "gateway");
        let ids = entry_ids(&s);
        assert!(
            ids.iter().all(|e| !e.starts_with("HEADER ")),
            "search results are one flat grid, got {ids:?}"
        );
        for expected in [
            "bpmn/gateway-exclusive",
            "bpmn/gateway-parallel",
            "bpmn/gateway-inclusive",
            "bpmn/gateway-event",
        ] {
            assert!(
                ids.iter().any(|e| e == expected),
                "missing {expected}: {ids:?}"
            );
        }
        s.solo_shape_pack_chip("bpmn");
        let ids = entry_ids(&s);
        assert!(
            ids.iter().all(|e| e.starts_with("bpmn/")),
            "solo pack filter leaked other packs: {ids:?}"
        );
        s.select_shape_pack_chip(None);
        search(&mut s, "partition");
        let ids = entry_ids(&s);
        assert!(
            ids.iter().any(|e| e == "uml/partition-horizontal"),
            "{ids:?}"
        );
        assert!(ids.iter().any(|e| e == "uml/partition-vertical"), "{ids:?}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn click_insert_uses_view_centre_cascades_recents_and_is_one_undo_step() {
        let (mut s, root) = isolated("insert");
        s.defaults.shape.hand = crate::scene::Hand::Sketch;
        open_panel(&mut s);
        search(&mut s, "gateway");
        let before_rev = s.store.revision;
        s.choose_shape_tile("bpmn", "gateway-exclusive", None);
        assert_eq!(
            s.armed_stencil.as_ref().map(|a| (a.pack.as_str(), a.id.as_str())),
            Some(("bpmn", "gateway-exclusive")),
            "clicking a tile arms it for click-to-place"
        );
        assert_eq!(s.store.revision, before_rev, "arming does not mutate the drawing");
        s.insert_stencil_at_view_centre("bpmn", "gateway-exclusive");
        assert_eq!(s.store.revision, before_rev + 1, "one undo step");
        let first = s
            .store
            .document
            .elements
            .iter()
            .find(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|st| st.pack == "bpmn" && st.id == "gateway-exclusive")
            })
            .expect("gateway inserted")
            .clone();
        assert_eq!(first.kind, "shape");
        assert!(first.shape.is_some());
        assert_eq!(first.ports.len(), 4, "BPMN gateway has n e s w ports");
        assert_eq!(first.author, Some(Author::User));
        assert_eq!(first.hand, Some(crate::scene::Hand::Sketch));
        assert_eq!(s.selected, vec![first.id.clone()]);
        assert_eq!(
            s.shapes_registry
                .borrow()
                .as_ref()
                .unwrap()
                .recents()
                .first()
                .map(String::as_str),
            Some("bpmn/gateway-exclusive")
        );
        assert!(
            s.shapes_panel
                .expanded
                .contains(&("bpmn".into(), "gateways".into()))
        );
        s.insert_stencil_at_view_centre("bpmn", "gateway-exclusive");
        let gateways: Vec<&Element> = s
            .store
            .document
            .elements
            .iter()
            .filter(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|st| st.id == "gateway-exclusive")
            })
            .collect();
        assert_eq!(gateways.len(), 2);
        assert!((gateways[1].x - gateways[0].x - 36.0).abs() < 0.01);
        assert!((gateways[1].y - gateways[0].y - 36.0).abs() < 0.01);
        assert!(s.store.undo());
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .filter(|e| e.stencil.is_some())
                .count(),
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn favourites_toggle_and_rank_a_shape_first() {
        let (mut s, root) = isolated("favourite");
        open_panel(&mut s);
        search(&mut s, "gateway");
        let before = entry_ids(&s);
        assert!(before.iter().any(|e| e == "bpmn/gateway-exclusive"));
        s.toggle_shape_favourite("flowchart", "process");
        assert!(
            s.shapes_registry
                .borrow()
                .as_ref()
                .unwrap()
                .is_favourite("flowchart/process")
        );
        s.toggle_shape_favourite("flowchart", "process");
        assert!(
            !s.shapes_registry
                .borrow()
                .as_ref()
                .unwrap()
                .is_favourite("flowchart/process")
        );
        s.toggle_shape_favourite("bpmn", "gateway-event");
        search(&mut s, "event gateway");
        assert_eq!(
            entry_ids(&s).first().map(String::as_str),
            Some("bpmn/gateway-event"),
            "a favourite ranks first above other matches"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn activity_partition_tiles_insert_lanes() {
        let (mut s, root) = isolated("partition");
        open_panel(&mut s);
        search(&mut s, "partition");
        s.choose_shape_tile(
            "uml",
            "partition-vertical",
            Some(SyntheticTile::PartitionVertical),
        );
        let lane = s
            .store
            .document
            .elements
            .last()
            .expect("partition inserted");
        assert_eq!(lane.kind, "lane");
        assert_eq!(
            lane.lane.as_ref().map(|l| l.orientation),
            Some(LaneOrientation::Vertical)
        );
        assert_eq!(lane.label.as_deref(), Some("Partition"));
        assert_eq!(s.selected, vec![lane.id.clone()]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn system_boundary_and_package_insert_as_frames_that_adopt_children() {
        let (mut s, root) = isolated("frames");
        let mut child = Element::new("rect", 300.0, 250.0);
        child.id = "inside".into();
        (child.x, child.y, child.w, child.h) = (270.0, 230.0, 60.0, 40.0);
        s.store.document.elements.push(child);
        open_panel(&mut s);
        s.insert_stencil_at("uml", "system-boundary", [300.0, 250.0]);
        let frame = s
            .store
            .document
            .elements
            .iter()
            .find(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|st| st.pack == "uml" && st.id == "system-boundary")
            })
            .expect("system boundary inserted")
            .clone();
        assert_eq!(frame.kind, "frame");
        assert!(frame.shape.is_some());
        assert!(!frame.ports.is_empty());
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == "inside")
                .and_then(|e| e.parent.as_deref()),
            Some(frame.id.as_str()),
            "the new frame adopts enclosed children"
        );
        assert!(crate::shape::expand(&frame).is_ok());
        assert_eq!(
            crate::geometry::hit(&s.store.document, frame.x, frame.y + frame.h * 0.5).as_deref(),
            Some(frame.id.as_str()),
            "the unfilled shaped frame is picked on its border"
        );
        assert_eq!(
            crate::geometry::hit(&s.store.document, 210.0, 195.0),
            None,
            "the unfilled shaped frame lets interior clicks pass through"
        );
        s.insert_stencil_at("uml", "package", [700.0, 300.0]);
        let package = s
            .store
            .document
            .elements
            .iter()
            .find(|e| {
                e.stencil
                    .as_ref()
                    .is_some_and(|st| st.pack == "uml" && st.id == "package")
            })
            .expect("package inserted");
        assert_eq!(package.kind, "frame");
        assert!(package.shape.is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn change_shape_replaces_in_place_keeping_label_ports_bindings_and_undo() {
        let (mut s, root) = isolated("change-shape");
        s.open_shapes_panel();
        search(&mut s, "process");
        s.insert_stencil_at_view_centre("flowchart", "process");
        let old_id = s.selected[0].clone();
        {
            let e = s
                .store
                .document
                .elements
                .iter_mut()
                .find(|e| e.id == old_id)
                .unwrap();
            e.label = Some("Step".into());
            e.style.fill = "#ff0000".into();
        }
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow".into();
        arrow.w = 50.0;
        arrow.h = 0.0;
        arrow.points = vec![[0.0, 0.0], [50.0, 0.0]];
        arrow.bindings = Some(crate::scene::Bindings {
            start_id: Some(old_id.clone()),
            start_port: Some("e".into()),
            start_anchor: Some(crate::scene::Anchor::At([1.0, 0.5])),
            ..Default::default()
        });
        s.store.document.elements.push(arrow);
        s.selected = vec![old_id.clone()];
        s.open_change_shape_panel();
        assert!(s.shapes_panel.replace_mode);
        search(&mut s, "gateway");
        let rev = s.store.revision;
        s.choose_shape_tile("bpmn", "gateway-parallel", None);
        assert_eq!(s.store.revision, rev + 1, "one undo step");
        assert_eq!(s.popover, None);
        let e = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == old_id)
            .expect("same id kept");
        assert_eq!(e.stencil.as_ref().unwrap().id, "gateway-parallel");
        assert_eq!(e.label.as_deref(), Some("Step"));
        assert_eq!(e.style.fill, "#ff0000", "style override kept");
        assert!(e.ports.iter().any(|p| p.name == "e"));
        let arrow = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "arrow")
            .unwrap();
        assert_eq!(
            arrow.bindings.as_ref().unwrap().start_port.as_deref(),
            Some("e")
        );
        assert!(s.store.undo());
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == old_id)
                .unwrap()
                .stencil
                .as_ref()
                .unwrap()
                .id,
            "process"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pack_manager_toggles_enables_installs_and_removes_user_packs() {
        let (mut s, root) = isolated("manager");
        s.open_shapes_panel();
        let total = s.shapes_registry.borrow().as_ref().unwrap().packs().len();
        s.set_pack_enabled("test", false);
        assert!(!s.shapes_registry.borrow().as_ref().unwrap().enabled("test"));
        assert!(s.settings.packs_disabled.iter().any(|id| id == "test"));
        search(&mut s, "exclusive");
        assert!(
            !entry_ids(&s).iter().any(|e| e.starts_with("test/")),
            "disabled pack appears in search"
        );
        s.set_pack_enabled("test", true);
        assert!(s.shapes_registry.borrow().as_ref().unwrap().enabled("test"));
        let file = root.join("user-pack.json");
        std::fs::create_dir_all(root.join("packs")).unwrap();
        std::fs::write(
            &file,
            serde_json::to_vec(&serde_json::json!({
                "format": "crtalo-pack/1",
                "id": "user",
                "name": "User pack",
                "version": "1.0.0",
                "license": { "name": "MIT", "attribution": "Test" },
                "description": "A tiny user pack.",
                "categories": [{ "id": "all", "name": "All" }],
                "shapes": [{
                    "id": "box",
                    "name": "Box",
                    "category": "all",
                    "keywords": ["box"],
                    "type": "path",
                    "size": [60, 40],
                    "parts": [{ "d": "M0 0 L1 0 L1 1 L0 1 Z", "paint": "outline" }],
                    "ports": "box"
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        s.install_pack_file(file);
        assert_eq!(
            s.shapes_registry.borrow().as_ref().unwrap().packs().len(),
            total + 1,
            "{}",
            s.error.clone().unwrap_or_default()
        );
        assert!(s.error.is_none(), "{:?}", s.error);
        search(&mut s, "box");
        assert!(entry_ids(&s).iter().any(|e| e == "user/box"));
        s.remove_pack("user");
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(
            s.shapes_registry.borrow().as_ref().unwrap().packs().len(),
            total
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn palette_lists_shapes_and_dynamic_stencil_actions() {
        let (mut s, root) = isolated("palette");
        let actions = crate::app::action_registry::all_actions(&s);
        let shapes_action = actions
            .iter()
            .find(|a| a.id == "insert.shapes")
            .expect("Shapes… command");
        assert_eq!(shapes_action.title, "Shapes…");
        let stencil = actions
            .iter()
            .find(|a| a.id == "shape.bpmn.gateway-exclusive")
            .expect("dynamic shape entry");
        assert_eq!(stencil.category, "Shapes");
        assert!(matches!(
            stencil.kind,
            crate::app::action_registry::ActionKind::Stencil { .. }
        ));
        assert!(
            crate::app::action_registry::availability(&s, stencil).is_ok(),
            "{:?}",
            crate::app::action_registry::availability(&s, stencil)
        );
        let before = s.store.document.elements.len();
        crate::app::action_registry::execute(&mut s, stencil, &mut Tx::default());
        assert_eq!(s.store.document.elements.len(), before + 1);
        assert!(
            s.store
                .document
                .elements
                .last()
                .and_then(|e| e.stencil.as_ref())
                .is_some_and(|st| st.pack == "bpmn" && st.id == "gateway-exclusive")
        );
        s.set_pack_enabled("bpmn", false);
        let disabled = crate::app::action_registry::all_actions(&s)
            .into_iter()
            .find(|a| a.id == "shape.bpmn.gateway-exclusive");
        assert!(disabled.is_none());
        let actions = crate::app::action_registry::all_actions(&s);
        let shapes_action = actions.iter().find(|a| a.id == "insert.shapes").unwrap();
        crate::app::action_registry::execute(&mut s, shapes_action, &mut Tx::default());
        assert_eq!(s.popover, Some(Popover::Shapes));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn clicking_a_pack_chip_solos_it_and_clicking_again_returns_to_all() {
        let (mut s, root) = isolated("solo-chip");
        open_panel(&mut s);
        s.select_shape_pack_chip(Some("flowchart"));
        assert_eq!(
            s.shapes_panel.selected_packs,
            Some(HashSet::from(["flowchart".to_owned()]))
        );
        // Switching to another pack replaces the selection instead of multi-selecting.
        s.select_shape_pack_chip(Some("bpmn"));
        assert_eq!(
            s.shapes_panel.selected_packs,
            Some(HashSet::from(["bpmn".to_owned()]))
        );
        // Clicking the active solo chip returns to All.
        s.select_shape_pack_chip(Some("bpmn"));
        assert_eq!(s.shapes_panel.selected_packs, None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn elements_drawer_exposes_native_uml_and_data_synthetic_tiles_without_ui_clutter() {
        let (mut s, root) = isolated("synthetic-elements");
        s.open_shapes_panel_pack("data");
        assert_eq!(s.popover, Some(Popover::Shapes));
        let data_ids = entry_ids(&s);
        assert!(data_ids.iter().any(|e| e == "data/erd-table"), "{data_ids:?}");
        assert!(
            data_ids.iter().any(|e| e == "data/database-cylinder"),
            "{data_ids:?}"
        );
        assert!(data_ids.iter().any(|e| e == "data/table"), "{data_ids:?}");

        s.open_shapes_panel_pack("uml");
        let uml_ids = entry_ids(&s);
        assert!(uml_ids.iter().any(|e| e == "uml/native-class"), "{uml_ids:?}");
        assert!(
            uml_ids.iter().any(|e| e == "uml/native-sequence"),
            "{uml_ids:?}"
        );

        s.choose_shape_tile("uml", "native-sequence", Some(SyntheticTile::UmlSequence));
        let seq = s.store.document.elements.last().expect("sequence inserted");
        assert_eq!(seq.kind, "diagram");
        assert_eq!(
            seq.diagram.as_ref().map(|d| d.lang),
            Some(crate::scene::DiagramLang::Mermaid)
        );
        assert!(
            seq.diagram
                .as_ref()
                .is_some_and(|d| d.text.starts_with("sequenceDiagram"))
        );

        s.select_shape_pack_chip(None);
        search(&mut s, "modal");
        assert!(
            !entry_ids(&s).iter().any(|e| e.starts_with("ui/")),
            "redundant UI wireframe tiles are removed from Elements drawer"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn placed_pack_shapes_accept_label_text_and_background_and_stroke_colour_edits() {
        let (mut s, root) = isolated("shape-edit-style");
        open_panel(&mut s);
        s.insert_stencil_at_view_centre("network", "server");
        s.close_shapes_panel();
        let id = s.selected[0].clone();

        // Enter starts inline label editing on the selected shape and saves without error.
        let mut tx = Tx::default();
        assert!(on_key(
            &mut s,
            &KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            },
            &mut tx
        ));
        assert_eq!(s.modal, Modal::Text);
        assert_eq!(s.edit_id.as_deref(), Some(id.as_str()));
        s.edit = TextEdit::new("Auth API");
        s.finish_text(false);
        assert_eq!(s.modal, Modal::None);
        assert!(s.error.is_none(), "{:?}", s.error);

        // Background fill, stroke and label colour all apply cleanly.
        s.set_fill("#1971c2");
        s.set_stroke("#f08c00");
        s.set_text_color("#ffffff");
        let placed = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("placed shape");
        assert_eq!(placed.label.as_deref(), Some("Auth API"));
        assert_eq!(placed.style.fill, "#1971c2");
        assert_eq!(placed.style.stroke, "#f08c00");
        assert_eq!(placed.style.text_color.as_deref(), Some("#ffffff"));
        let _ = std::fs::remove_dir_all(root);
    }
}
