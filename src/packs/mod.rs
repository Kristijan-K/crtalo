//! Shape packs: the pack registry, search, install/remove and the `crtalo pack` CLI
//! (`docs/next/shape-packs.md` §2, §3; work package SP1).
//!
//! Bundled packs are compiled in; user packs live under `<data>/packs/<id>/pack.json`.
//! Nothing here uses the network.
#![allow(dead_code)] // Registry search/settings helpers are consumed by the Shapes panel, API and icons packages.

pub mod build;
pub mod format;

use crate::ai::Settings;
use crate::paths;
use build::{BuildOptions, CategoriesFrom, build_icon_pack};
use format::{MAX_PACK_BYTES, PACK_FORMAT, Pack, PackCategory, PackError, PackLicense, PackShape};
#[allow(unused_imports)]
pub use format::{parse, parse_and_validate, validate};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// The bundled packs compiled into the binary, as `(id, JSON text)`. Add a pack here when
/// its `assets/packs/<id>.crtalo-pack.json` file is added. Parsed on first use, not at startup.
pub const BUNDLED: &[(&str, &str)] = &[
    #[cfg(test)]
    (
        "test",
        include_str!("../../assets/packs/test.crtalo-pack.json"),
    ),
    (
        "uml",
        include_str!("../../assets/packs/uml.crtalo-pack.json"),
    ),
    (
        "flowchart",
        include_str!("../../assets/packs/flowchart.crtalo-pack.json"),
    ),
    (
        "bpmn",
        include_str!("../../assets/packs/bpmn.crtalo-pack.json"),
    ),
    ("c4", include_str!("../../assets/packs/c4.crtalo-pack.json")),
    (
        "network",
        include_str!("../../assets/packs/network.crtalo-pack.json"),
    ),
    (
        "cloud",
        include_str!("../../assets/packs/cloud.crtalo-pack.json"),
    ),
    (
        "kubernetes",
        include_str!("../../assets/packs/kubernetes.crtalo-pack.json"),
    ),
    (
        "aws",
        include_str!("../../assets/packs/aws.crtalo-pack.json"),
    ),
    (
        "azure",
        include_str!("../../assets/packs/azure.crtalo-pack.json"),
    ),
    (
        "gcp",
        include_str!("../../assets/packs/gcp.crtalo-pack.json"),
    ),
];

/// The default UML relationship declared by a bundled shape, used when a connector is started
/// on a placed shape (`docs/next/uml.md` §5). Built once from the bundled packs on first use.
pub fn default_relation(pack: &str, id: &str) -> Option<crate::scene::Relation> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static RELATIONS: OnceLock<HashMap<(String, String), crate::scene::Relation>> = OnceLock::new();
    let map = RELATIONS.get_or_init(|| {
        let mut map = HashMap::new();
        for (_, text) in BUNDLED {
            let Ok(pack) = format::parse(text.as_bytes()) else {
                continue;
            };
            for shape in pack.shapes {
                let Some(raw) = shape.default_relation.as_deref() else {
                    continue;
                };
                if let Some(relation) = crate::scene::Relation::parse(&raw.trim().to_lowercase()) {
                    map.insert((pack.id.clone(), shape.id.clone()), relation);
                }
            }
        }
        map
    });
    map.get(&(pack.to_owned(), id.to_owned())).copied()
}

/// Metadata kept alongside a loaded pack's shapes.
#[derive(Clone, Debug, PartialEq)]
pub struct PackMeta {
    pub id: String,
    pub name: String,
    pub version: String,
    pub license: PackLicense,
    pub description: String,
    pub categories: Vec<PackCategory>,
    pub tokens: std::collections::BTreeMap<String, String>,
}

impl PackMeta {
    fn from_pack(pack: &Pack) -> Self {
        Self {
            id: pack.id.clone(),
            name: pack.name.clone(),
            version: pack.version.clone(),
            license: pack.license.clone(),
            description: pack.description.clone(),
            categories: pack.categories.clone(),
            tokens: pack.tokens.clone(),
        }
    }
}

/// Where a loaded pack came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackSource {
    Bundled,
    /// The user's `pack.json` file under the data folder.
    User(PathBuf),
}

/// One loaded, validated pack.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedPack {
    pub meta: PackMeta,
    pub source: PackSource,
    pub enabled: bool,
    pub shapes: Vec<PackShape>,
}

/// A user pack that failed to load, kept so the CLI and pack manager can list it as broken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokenPack {
    pub id: String,
    pub path: PathBuf,
    pub error: String,
}

/// Which packs/shapes a search includes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub pack: Option<String>,
    pub category: Option<String>,
    pub kind: Option<format::ShapeType>,
}

impl Filter {
    pub fn all() -> Self {
        Self::default()
    }
    pub fn pack(id: impl Into<String>) -> Self {
        Self {
            pack: Some(id.into()),
            ..Self::default()
        }
    }
    pub fn category(id: impl Into<String>) -> Self {
        Self {
            category: Some(id.into()),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug)]
struct SearchEntry {
    pack: usize,
    shape: usize,
    name: String,
    keywords: String,
    category: String,
    pack_name: String,
}

/// Lowercased search fields, built once per registry load.
#[derive(Clone, Debug, Default)]
pub struct SearchIndex {
    entries: Vec<SearchEntry>,
}

impl SearchIndex {
    fn build(packs: &[LoadedPack]) -> Self {
        let mut entries = Vec::new();
        for (pack_index, pack) in packs.iter().enumerate() {
            for (shape_index, shape) in pack.shapes.iter().enumerate() {
                let category = shape
                    .category
                    .as_deref()
                    .map(|id| {
                        pack.meta
                            .categories
                            .iter()
                            .find(|c| c.id == id)
                            .map(|c| format!("{} {id}", c.name))
                            .unwrap_or_else(|| id.to_string())
                    })
                    .unwrap_or_default();
                entries.push(SearchEntry {
                    pack: pack_index,
                    shape: shape_index,
                    name: shape.name.to_lowercase(),
                    keywords: shape
                        .keywords
                        .iter()
                        .map(|k| k.to_lowercase())
                        .collect::<Vec<_>>()
                        .join(" "),
                    category: category.to_lowercase(),
                    pack_name: pack.meta.name.to_lowercase(),
                });
            }
        }
        Self { entries }
    }
}

/// The pack registry: bundled packs plus validated user packs, with search and state.
pub struct Registry {
    packs: Vec<LoadedPack>,
    broken: Vec<BrokenPack>,
    index: SearchIndex,
    disabled: BTreeSet<String>,
    favourites: Vec<String>,
    recents: Vec<String>,
    data_dir: PathBuf,
    persist: bool,
}

impl Registry {
    /// Loads bundled packs and the user's packs under `<data>/packs`, applying the saved
    /// settings (disabled packs, favourites, recents). This is the first parse of bundled
    /// packs; nothing is loaded at startup.
    pub fn load() -> Registry {
        let data_dir = paths::data_dir();
        let settings = Settings::load();
        Registry::load_impl(&data_dir, &settings, true)
    }

    /// Loads packs from an explicit data folder and settings snapshot. Used by tests and by
    /// callers that manage their own settings; it never writes settings.
    pub fn load_in(data_dir: &Path, settings: &Settings) -> Registry {
        Registry::load_impl(data_dir, settings, false)
    }

    fn load_impl(data_dir: &Path, settings: &Settings, persist: bool) -> Registry {
        let disabled: BTreeSet<String> = settings.packs_disabled.iter().cloned().collect();
        let mut packs = Vec::new();
        let mut broken = Vec::new();

        for (expected_id, text) in BUNDLED {
            match parse_and_validate(text.as_bytes()) {
                Ok((pack, _warnings)) => {
                    if &pack.id != expected_id {
                        broken.push(BrokenPack {
                            id: (*expected_id).to_string(),
                            path: PathBuf::from(format!("bundled:{expected_id}")),
                            error: format!(
                                "bundled pack file id {:?} does not match its listed id {:?}",
                                pack.id, expected_id
                            ),
                        });
                        continue;
                    }
                    let enabled = !disabled.contains(&pack.id);
                    packs.push(LoadedPack {
                        meta: PackMeta::from_pack(&pack),
                        source: PackSource::Bundled,
                        enabled,
                        shapes: pack.shapes,
                    });
                }
                Err(error) => broken.push(BrokenPack {
                    id: (*expected_id).to_string(),
                    path: PathBuf::from(format!("bundled:{expected_id}")),
                    error: error.to_string(),
                }),
            }
        }

        let root = data_dir.join("packs");
        match fs::symlink_metadata(&root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => broken.push(BrokenPack {
                id: "(packs)".into(),
                path: root.clone(),
                error: format!("cannot read the packs folder: {error}"),
            }),
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                broken.push(BrokenPack {
                    id: "(packs)".into(),
                    path: root.clone(),
                    error: "the packs folder is not a plain folder".into(),
                });
            }
            Ok(_) => {
                let mut folders: Vec<PathBuf> = match fs::read_dir(&root) {
                    Ok(entries) => entries
                        .filter_map(|entry| entry.ok().map(|e| e.path()))
                        .collect(),
                    Err(error) => {
                        broken.push(BrokenPack {
                            id: "(packs)".into(),
                            path: root.clone(),
                            error: format!("cannot list the packs folder: {error}"),
                        });
                        Vec::new()
                    }
                };
                folders.sort();
                for folder in folders {
                    let id = folder
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "(pack)".into());
                    let meta = match fs::symlink_metadata(&folder) {
                        Ok(meta) => meta,
                        Err(error) => {
                            broken.push(BrokenPack {
                                id,
                                path: folder,
                                error: format!("cannot read pack folder: {error}"),
                            });
                            continue;
                        }
                    };
                    if meta.file_type().is_symlink() {
                        broken.push(BrokenPack {
                            id,
                            path: folder,
                            error: "pack folder is a symbolic link".into(),
                        });
                        continue;
                    }
                    if !meta.is_dir() {
                        continue;
                    }
                    let file = folder.join("pack.json");
                    let bytes = match read_plain_file(&file, MAX_PACK_BYTES) {
                        Ok(Some(bytes)) => bytes,
                        Ok(None) => {
                            broken.push(BrokenPack {
                                id,
                                path: file,
                                error: "pack.json is missing".into(),
                            });
                            continue;
                        }
                        Err(error) => {
                            broken.push(BrokenPack {
                                id,
                                path: file,
                                error,
                            });
                            continue;
                        }
                    };
                    match parse_and_validate(&bytes) {
                        Ok((pack, _warnings)) => {
                            if pack.id != id {
                                broken.push(BrokenPack {
                                    id: id.clone(),
                                    path: file,
                                    error: format!(
                                        "folder name {id:?} does not match pack id {:?}",
                                        pack.id
                                    ),
                                });
                                continue;
                            }
                            if BUNDLED.iter().any(|(bundled, _)| *bundled == pack.id) {
                                broken.push(BrokenPack {
                                    id: id.clone(),
                                    path: file,
                                    error: "uses the id of a bundled pack; rename the pack id"
                                        .into(),
                                });
                                continue;
                            }
                            let enabled = !disabled.contains(&pack.id);
                            packs.push(LoadedPack {
                                meta: PackMeta::from_pack(&pack),
                                source: PackSource::User(file),
                                enabled,
                                shapes: pack.shapes,
                            });
                        }
                        Err(error) => broken.push(BrokenPack {
                            id,
                            path: file,
                            error: error.to_string(),
                        }),
                    }
                }
            }
        }

        let index = SearchIndex::build(&packs);
        let mut recents = settings.shape_recents.clone();
        recents.truncate(RECENTS_MAX);
        Registry {
            packs,
            broken,
            index,
            disabled,
            favourites: settings.shape_favourites.clone(),
            recents,
            data_dir: data_dir.to_path_buf(),
            persist,
        }
    }

    /// Every loaded pack, packaged and user.
    pub fn packs(&self) -> &[LoadedPack] {
        &self.packs
    }

    /// User packs (and folders) that failed validation, with reasons.
    pub fn broken(&self) -> &[BrokenPack] {
        &self.broken
    }

    /// Finds a shape in an enabled pack.
    pub fn shape(&self, pack: &str, id: &str) -> Option<(&LoadedPack, &PackShape)> {
        let loaded = self.packs.iter().find(|p| p.enabled && p.meta.id == pack)?;
        let shape = loaded.shapes.iter().find(|s| s.id == id)?;
        Some((loaded, shape))
    }

    /// Searches enabled packs. Scores name over keywords over category over pack name, plus
    /// favourites and recents; an empty query returns all eligible shapes in that order.
    pub fn search(
        &self,
        query: &str,
        filter: &Filter,
        limit: usize,
    ) -> Vec<(&LoadedPack, &PackShape, i32)> {
        if limit == 0 {
            return Vec::new();
        }
        let query_lower = query.trim().to_lowercase();
        let mut hits: Vec<(usize, i32)> = Vec::new();
        for (index, entry) in self.index.entries.iter().enumerate() {
            let pack = &self.packs[entry.pack];
            if !pack.enabled {
                continue;
            }
            if let Some(wanted) = &filter.pack
                && &pack.meta.id != wanted
            {
                continue;
            }
            let shape = &pack.shapes[entry.shape];
            if let Some(wanted) = &filter.category
                && shape.category.as_deref() != Some(wanted.as_str())
            {
                continue;
            }
            if let Some(kind) = filter.kind
                && shape.kind != kind
            {
                continue;
            }
            let fields = [
                (entry.name.as_str(), 100),
                (entry.keywords.as_str(), 40),
                (entry.category.as_str(), 20),
                (entry.pack_name.as_str(), 10),
            ];
            let Some(mut score) = score_lower(&query_lower, &fields) else {
                continue;
            };
            let key = format!("{}/{}", pack.meta.id, shape.id);
            if self.favourites.iter().any(|f| f == &key) {
                score += 50;
            }
            if self.recents.iter().any(|r| r == &key) {
                score += 30;
            }
            hits.push((index, score));
        }
        hits.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        hits.truncate(limit);
        hits.into_iter()
            .map(|(index, score)| {
                let entry = &self.index.entries[index];
                (
                    &self.packs[entry.pack],
                    &self.packs[entry.pack].shapes[entry.shape],
                    score,
                )
            })
            .collect()
    }

    /// Validates and installs a pack file into `<data>/packs/<id>/pack.json`, replacing an
    /// existing user pack with the same id. Bundled ids are refused.
    pub fn install(&mut self, file: &Path) -> Result<PackMeta, PackError> {
        let bytes = read_plain_file(file, MAX_PACK_BYTES)
            .map_err(PackError::one)?
            .ok_or_else(|| PackError::one(format!("no such file: {}", file.display())))?;
        let (pack, _warnings) = parse_and_validate(&bytes)?;
        if BUNDLED.iter().any(|(id, _)| *id == pack.id) {
            return Err(PackError::one(format!(
                "pack id {:?} is bundled; rename the pack id before installing",
                pack.id
            )));
        }
        let root = self.packs_root();
        ensure_plain_dir(&root).map_err(PackError::one)?;
        let folder = root.join(&pack.id);
        ensure_plain_dir(&folder).map_err(PackError::one)?;
        let target = folder.join("pack.json");
        crate::canvas_api::render::replace_private(&target, &bytes).map_err(PackError::one)?;
        let meta = PackMeta::from_pack(&pack);
        let enabled = !self.disabled.contains(&pack.id);
        if let Some(existing) = self
            .packs
            .iter_mut()
            .find(|p| p.meta.id == pack.id && matches!(p.source, PackSource::User(_)))
        {
            existing.meta = meta.clone();
            existing.source = PackSource::User(target);
            existing.enabled = enabled;
            existing.shapes = pack.shapes;
        } else {
            self.packs.push(LoadedPack {
                meta: meta.clone(),
                source: PackSource::User(target),
                enabled,
                shapes: pack.shapes,
            });
        }
        self.broken.retain(|b| b.id != pack.id);
        self.index = SearchIndex::build(&self.packs);
        Ok(meta)
    }

    /// Removes a user pack folder. Bundled packs and the bundled ids are refused.
    pub fn remove(&mut self, id: &str) -> Result<(), PackError> {
        if BUNDLED.iter().any(|(bundled, _)| *bundled == id) {
            return Err(PackError::one(format!(
                "pack {id:?} is bundled and cannot be removed"
            )));
        }
        if !format::valid_slug(id, 40) {
            return Err(PackError::one(format!(
                "pack id {id:?} must match [a-z0-9-]{{1,40}}"
            )));
        }
        let known_user = self
            .packs
            .iter()
            .any(|p| p.meta.id == id && matches!(p.source, PackSource::User(_)));
        let known_broken = self.broken.iter().any(|b| b.id == id);
        if !known_user && !known_broken {
            return Err(PackError::one(format!("no user pack named {id:?}")));
        }
        let folder = self.packs_root().join(id);
        match fs::symlink_metadata(&folder) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(PackError::one(format!(
                    "pack folder {} is not a plain folder",
                    folder.display()
                )));
            }
            Ok(_) => {
                fs::remove_dir_all(&folder).map_err(|e| {
                    PackError::one(format!("cannot remove {}: {e}", folder.display()))
                })?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(PackError::one(format!(
                    "cannot remove {}: {error}",
                    folder.display()
                )));
            }
        }
        self.packs
            .retain(|p| !(p.meta.id == id && matches!(p.source, PackSource::User(_))));
        self.broken.retain(|b| b.id != id);
        self.disabled.remove(id);
        self.favourites
            .retain(|f| !f.starts_with(&format!("{id}/")));
        self.recents.retain(|r| !r.starts_with(&format!("{id}/")));
        self.index = SearchIndex::build(&self.packs);
        self.persist_settings();
        Ok(())
    }

    /// Enables or disables a loaded pack and saves `ai::Settings.packs_disabled`.
    pub fn set_enabled(&mut self, id: &str, on: bool) {
        let Some(pack) = self.packs.iter_mut().find(|p| p.meta.id == id) else {
            return;
        };
        pack.enabled = on;
        if on {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_string());
        }
        self.persist_settings();
    }

    /// Whether a loaded pack is enabled.
    pub fn enabled(&self, id: &str) -> bool {
        self.packs
            .iter()
            .find(|p| p.meta.id == id)
            .is_some_and(|p| p.enabled)
    }

    /// Toggles a `"pack/id"` favourite and saves it; returns whether it is now a favourite.
    pub fn toggle_favourite(&mut self, stencil: &str) -> bool {
        if let Some(index) = self.favourites.iter().position(|f| f == stencil) {
            self.favourites.remove(index);
            self.persist_settings();
            false
        } else {
            self.favourites.push(stencil.to_string());
            self.persist_settings();
            true
        }
    }

    pub fn is_favourite(&self, stencil: &str) -> bool {
        self.favourites.iter().any(|f| f == stencil)
    }

    /// Records a recent `"pack/id"` (newest first, at most 24) and saves it.
    pub fn record_recent(&mut self, stencil: &str) {
        self.recents.retain(|r| r != stencil);
        self.recents.insert(0, stencil.to_string());
        self.recents.truncate(RECENTS_MAX);
        self.persist_settings();
    }

    pub fn recents(&self) -> &[String] {
        &self.recents
    }

    pub fn favourites(&self) -> &[String] {
        &self.favourites
    }

    /// The folder holding user packs (`<data>/packs`).
    pub fn packs_root(&self) -> PathBuf {
        self.data_dir.join("packs")
    }

    fn persist_settings(&self) {
        if !self.persist {
            return;
        }
        let mut settings = Settings::load();
        settings.packs_disabled = self.disabled.iter().cloned().collect();
        settings.shape_favourites = self.favourites.clone();
        settings.shape_recents = self.recents.clone();
        let _ = settings.save();
    }
}

/// How many recent stencils are kept.
pub const RECENTS_MAX: usize = 24;

fn ensure_plain_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            Err(format!("{} is not a plain folder", path.display()))
        }
        Ok(_) => {
            if path.parent().is_some() {
                crate::canvas_api::render::private_directory(path).map_err(|e| e.to_string())
            } else {
                Ok(())
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            crate::canvas_api::render::private_directory(path).map_err(|e| e.to_string())
        }
        Err(error) => Err(format!("cannot create {}: {error}", path.display())),
    }
}

fn read_plain_file(path: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    // `read_regular_bounded` opens the parent directory: give a bare file name a real parent.
    let owned;
    let path = if path.parent().is_some_and(|p| p.as_os_str().is_empty()) {
        owned = std::env::current_dir()
            .map_err(|e| format!("Cannot find the current folder: {e}"))?
            .join(path);
        &owned
    } else {
        path
    };
    crate::persistence::read_regular_bounded(path, max)
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------
// Shared text scoring
// ---------------------------------------------------------------------------

/// Scores text fields for a query, or None when some query word matches nothing. Empty query
/// scores 0 for everything. Each field has a weight; a full word/substring match beats a
/// scattered subsequence, and every query word must match somewhere. This is the matching
/// core shared by the palette (`action_registry::score`) and pack search.
pub fn score_text(query: &str, fields: &[(&str, i32)]) -> Option<i32> {
    let query = query.trim().to_lowercase();
    let lowered: Vec<(String, i32)> = fields
        .iter()
        .map(|(field, weight)| (field.to_lowercase(), *weight))
        .collect();
    let refs: Vec<(&str, i32)> = lowered
        .iter()
        .map(|(field, weight)| (field.as_str(), *weight))
        .collect();
    score_lower(&query, &refs)
}

fn score_lower(query_lower: &str, fields: &[(&str, i32)]) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    let mut total = 0;
    for word in query_lower.split_whitespace() {
        let best = fields
            .iter()
            .map(|(field, base)| word_score(field, word, *base))
            .max()
            .unwrap_or(0);
        if best == 0 {
            return None;
        }
        total += best;
    }
    Some(total)
}

/// One query word against one field: substring wins, word-boundary substring wins more, a
/// subsequence (the letters in order) still counts for short, typed-ahead queries.
fn word_score(field: &str, word: &str, base: i32) -> i32 {
    if let Some(at) = field.find(word) {
        let boundary = at == 0
            || field[..at]
                .chars()
                .last()
                .is_some_and(|c| !c.is_alphanumeric());
        return if boundary { base + 20 } else { base };
    }
    if is_subsequence(word, field) {
        base / 4
    } else {
        0
    }
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut chars = haystack.chars();
    needle.chars().all(|want| chars.by_ref().any(|c| c == want))
}

// ---------------------------------------------------------------------------
// CLI: crtalo pack validate|install|remove|list|build
// ---------------------------------------------------------------------------

const USAGE: &str = "usage: crtalo pack <command> [options]\n\
  validate FILE                         validate a pack file\n\
  install FILE                          validate and install a user pack\n\
  remove ID                             remove an installed user pack\n\
  list [--json]                         list packs (and broken user packs)\n\
  build --svg-dir DIR --id ID --name NAME \\\n\
        [--license NAME --license-url URL --attribution TEXT] \\\n\
        [--categories-from dirs|prefix] [--keywords-from filename] -o OUT\n\
Pack files are local; nothing is downloaded.";

/// The `crtalo pack` subcommand entry point. Returns None for other commands.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("pack") {
        return None;
    }
    Some(match cli_text(&args[1..]) {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(error) => Err(error),
    })
}

/// Runs one `pack` command and returns the text it prints.
pub fn cli_text(args: &[String]) -> Result<String, String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err(USAGE.into());
    };
    match command {
        "validate" => validate_cli(&args[1..]),
        "build" => build_cli(&args[1..]),
        "install" | "remove" | "list" => {
            let mut registry = Registry::load();
            registry_cli(args, &mut registry)
        }
        _ => Err(USAGE.into()),
    }
}

fn registry_cli(args: &[String], registry: &mut Registry) -> Result<String, String> {
    let command = args.first().map(String::as_str).unwrap_or("");
    match command {
        "install" => {
            let file = args.get(1).ok_or("install needs a pack file")?;
            let meta = registry
                .install(Path::new(file))
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "installed {} {} ({})\n",
                meta.id, meta.version, meta.name
            ))
        }
        "remove" => {
            let id = args.get(1).ok_or("remove needs a pack id")?;
            registry.remove(id).map_err(|e| e.to_string())?;
            Ok(format!("removed {id}\n"))
        }
        "list" => {
            let json = args.iter().skip(1).any(|a| a == "--json");
            if json {
                let packs: Vec<serde_json::Value> = registry
                    .packs()
                    .iter()
                    .map(|pack| {
                        serde_json::json!({
                            "id": pack.meta.id,
                            "name": pack.meta.name,
                            "version": pack.meta.version,
                            "description": pack.meta.description,
                            "license": pack.meta.license,
                            "enabled": pack.enabled,
                            "source": match &pack.source {
                                PackSource::Bundled => "bundled".to_string(),
                                PackSource::User(path) => path.display().to_string(),
                            },
                            "shapes": pack.shapes.len(),
                        })
                    })
                    .collect();
                let broken: Vec<serde_json::Value> = registry
                    .broken()
                    .iter()
                    .map(|pack| {
                        serde_json::json!({
                            "id": pack.id,
                            "path": pack.path.display().to_string(),
                            "error": pack.error,
                        })
                    })
                    .collect();
                return Ok(format!(
                    "{}\n",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "packs": packs, "broken": broken })
                    )
                    .unwrap_or_default()
                ));
            }
            let mut out = String::new();
            for pack in registry.packs() {
                let source = match &pack.source {
                    PackSource::Bundled => "bundled".to_string(),
                    PackSource::User(path) => path.display().to_string(),
                };
                let _ = writeln!(
                    out,
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    pack.meta.id,
                    pack.meta.name,
                    pack.meta.version,
                    source,
                    if pack.enabled { "enabled" } else { "disabled" },
                    pack.shapes.len()
                );
            }
            for broken in registry.broken() {
                let _ = writeln!(
                    out,
                    "! {}\t{}\t{}",
                    broken.id,
                    broken.path.display(),
                    broken.error
                );
            }
            Ok(out)
        }
        _ => Err(USAGE.into()),
    }
}

fn validate_cli(args: &[String]) -> Result<String, String> {
    let file = args.first().ok_or("validate needs a pack file")?;
    let path = Path::new(file);
    let bytes =
        read_plain_file(path, MAX_PACK_BYTES)?.ok_or_else(|| format!("no such file: {file}"))?;
    let (pack, warnings) = parse_and_validate(&bytes).map_err(|e| format!("{file}: {e}"))?;
    let mut out = format!(
        "ok {} {}: {} ({} shapes, format {})\n",
        pack.id,
        pack.version,
        pack.name,
        pack.shapes.len(),
        PACK_FORMAT
    );
    for warning in warnings {
        let _ = writeln!(out, "warning: {warning}");
    }
    Ok(out)
}

struct BuildArgs {
    options: BuildOptions,
    out: PathBuf,
}

fn parse_build_args(args: &[String]) -> Result<BuildArgs, String> {
    let mut svg_dir: Option<String> = None;
    let mut id: Option<String> = None;
    let mut name: Option<String> = None;
    let mut out: Option<String> = None;
    let mut license_name: Option<String> = None;
    let mut license_url: Option<String> = None;
    let mut attribution: Option<String> = None;
    let mut categories_from = CategoriesFrom::Dirs;
    let mut keywords_from: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].as_str();
        let value = |index: usize| -> Result<String, String> {
            args.get(index + 1)
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg {
            "--svg-dir" => {
                svg_dir = Some(value(index)?);
                index += 2;
            }
            "--id" => {
                id = Some(value(index)?);
                index += 2;
            }
            "--name" => {
                name = Some(value(index)?);
                index += 2;
            }
            "-o" | "--out" => {
                out = Some(value(index)?);
                index += 2;
            }
            "--license" => {
                license_name = Some(value(index)?);
                index += 2;
            }
            "--license-url" => {
                license_url = Some(value(index)?);
                index += 2;
            }
            "--attribution" => {
                attribution = Some(value(index)?);
                index += 2;
            }
            "--categories-from" => {
                let raw = value(index)?;
                categories_from = CategoriesFrom::parse(&raw).ok_or_else(|| {
                    format!("--categories-from must be dirs or prefix, got {raw:?}")
                })?;
                index += 2;
            }
            "--keywords-from" => {
                keywords_from = Some(value(index)?);
                index += 2;
            }
            other if other.starts_with('-') => return Err(format!("unknown option {other:?}")),
            other => return Err(format!("unexpected argument {other:?}")),
        }
    }
    if let Some(source) = &keywords_from
        && !source.eq_ignore_ascii_case("filename")
    {
        return Err(format!(
            "--keywords-from only supports filename, got {source:?}"
        ));
    }
    let svg_dir = svg_dir.ok_or("build needs --svg-dir DIR")?;
    let id = id.ok_or("build needs --id ID")?;
    let name = name.ok_or("build needs --name NAME")?;
    let out = out.ok_or("build needs -o OUT")?;
    let mut options = BuildOptions::new(svg_dir, id, name);
    options.license_name = license_name;
    options.license_url = license_url;
    options.attribution = attribution;
    options.categories_from = categories_from;
    Ok(BuildArgs {
        options,
        out: PathBuf::from(out),
    })
}

fn build_cli(args: &[String]) -> Result<String, String> {
    let parsed = parse_build_args(args)?;
    let outcome = build_icon_pack(&parsed.options).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(&outcome.pack)
        .map_err(|e| format!("cannot write the pack: {e}"))?;
    fs::write(&parsed.out, format!("{text}\n"))
        .map_err(|e| format!("cannot write {}: {e}", parsed.out.display()))?;
    let mut out = format!(
        "built {} with {} icon(s) -> {}\n",
        outcome.pack.id,
        outcome.pack.shapes.len(),
        parsed.out.display()
    );
    for warning in &outcome.warnings {
        let _ = writeln!(out, "warning: {warning}");
    }
    for skipped in &outcome.skipped {
        let _ = writeln!(out, "skipped {skipped}");
    }
    Ok(out)
}
