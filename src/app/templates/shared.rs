use super::AppState;
use crate::assets::{Assets, referenced};
use crate::scene::{Document, Element};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Project-shared templates: editable starter drawings kept in the project itself,
/// beside the drawings an MCP chat works in, instead of in Crtalo's app data folder.
///
/// A shared template is the same small drawing file as a stamp or a saved user
/// template (one JSON document plus a sibling assets folder), kept at
/// "project/.crtalo/templates/SLUG.rune-canvas.json" with its pictures in
/// "project/.crtalo/templates/SLUG.assets". It is plain project data, not code:
/// nothing in it is executed, links inside it are kept as text, and only a bounded,
/// validated document is ever read.
///
/// The project of a drawing is the folder above the ".crtalo/drawings" folder the
/// drawing lives in; a person (or a demo, through CRTALO_TEMPLATE_PROJECT) can also
/// choose a project explicitly. Either way the label shown in the palette is
/// "Shared · FOLDERNAME", never a full path.
///
/// Saving and loading refuse to lose references. A selection whose parents,
/// connectors or chart tables point outside the saved set is refused with the
/// missing links named. Saving also makes the template self-contained, as a stamp
/// is: component links, named-style references and connector ports are stripped
/// from the copies (their resolved look, geometry, groups and anchors stay), so a
/// saved template never points at masters or styles it does not carry. A file that
/// still carries such links, or fields this build does not understand, is listed
/// greyed and refused on insert, rather than inserted with that data stripped.
/// Re-saving the artwork from a drawing makes a usable copy; a tag from a newer
/// build still means updating Crtalo.
const SUFFIX: &str = ".rune-canvas.json";
/// Larger shared template files are not read.
pub const MAX_SHARED_BYTES: u64 = 16 * 1024 * 1024;
/// At most this many shared templates are listed for one project.
pub const MAX_SHARED_TEMPLATES: usize = 512;
const MAX_NAME: usize = 80;

/// Fields a document object may hold in this build. A file with others is refused,
/// not quietly shortened by the parser.
const DOCUMENT_KEYS: &[&str] = &[
    "version",
    "meta",
    "viewport",
    "elements",
    "embed_assets",
    "embedded_assets",
    "requires",
];
/// Fields an element object may hold in this build.
const ELEMENT_KEYS: &[&str] = &[
    "id", "kind", "x", "y", "w", "h", "label", "style", "points", "bindings", "rotation", "group",
    "parent", "pin", "locked", "hidden", "author", "stage", "scene", "brush", "hand", "closed",
    "d", "pressure", "time_ms", "tilt", "image", "code", "table", "markdown", "lane", "source",
    "timeline", "chart", "palette",
];

/// A shared template as listed in the palette. Its document is read again on insert.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedTemplate {
    pub slug: String,
    pub name: String,
    pub elements: usize,
    /// The project folder the template lives in.
    pub project: PathBuf,
    /// The templates folder inside the project.
    pub dir: PathBuf,
    /// Who owns the library, as shown to the person: a folder name, never a path.
    pub owner_label: String,
    /// Why this template cannot be inserted right now, when that is already known
    /// from listing it (a newer feature, a missing link). None means it inserts.
    pub blocked: Option<String>,
}

/// The shared library of one project, as listed.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedLibrary {
    pub project: PathBuf,
    pub dir: PathBuf,
    pub templates: Vec<SharedTemplate>,
    /// Template-looking files that could not be read and are not listed.
    pub skipped: usize,
}

/// A shared template loaded for inserting or copying.
#[derive(Clone, Debug)]
pub struct LoadedShared {
    pub slug: String,
    pub name: String,
    pub document: Document,
    pub assets_dir: PathBuf,
}

/// Where a project keeps its shared templates.
pub fn templates_dir(project: &Path) -> PathBuf {
    project.join(".crtalo").join("templates")
}

/// The name shown for a project's library: folder name only, bounded and cleaned.
pub fn owner_label(project: &Path) -> String {
    let name: String = project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    let name = name.trim().trim_matches('.');
    if name.is_empty() {
        "Shared · project".to_owned()
    } else {
        format!("Shared · {name}")
    }
}

/// The project a drawing file belongs to: the folder above its ".crtalo/drawings"
/// folder, or none when the drawing is not kept that way.
pub fn project_for_file(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        let is_drawings = d.file_name().map(|n| n == "drawings").unwrap_or(false);
        let in_crtalo = d
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n == ".crtalo")
            .unwrap_or(false);
        if is_drawings && in_crtalo {
            return d.parent().and_then(|p| p.parent()).map(Path::to_path_buf);
        }
        dir = d.parent();
    }
    None
}

/// A folder a person chose as the project, checked the way a project folder is
/// checked elsewhere: absolute, existing, not the root and not inside Crtalo's
/// private data folders.
fn validated_project(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("Choose an absolute project folder for shared templates".into());
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|_| "That project folder does not exist".to_string())?;
    if !canonical.is_dir() {
        return Err("That is not a folder".into());
    }
    if canonical.parent().is_none() {
        return Err("The filesystem root cannot be a project".into());
    }
    if let Ok(dirs) = crate::paths::try_current() {
        let data = std::fs::canonicalize(&dirs.data).unwrap_or_else(|_| dirs.data.clone());
        if canonical.starts_with(&data) {
            return Err(
                "That is one of Crtalo's private folders; shared templates belong in a project folder"
                    .into(),
            );
        }
    }
    Ok(canonical)
}

/// The project whose shared templates apply now: an explicit choice first, then
/// CRTALO_TEMPLATE_PROJECT, then the project of the current drawing file.
/// Err explains an explicit choice that does not check out.
pub fn resolve_project(
    explicit: Option<&Path>,
    file: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        return validated_project(path).map(Some);
    }
    if let Some(env) = std::env::var_os("CRTALO_TEMPLATE_PROJECT").filter(|v| !v.is_empty()) {
        return validated_project(&PathBuf::from(env)).map(Some);
    }
    Ok(file
        .and_then(project_for_file)
        .map(|root| std::fs::canonicalize(&root).unwrap_or(root)))
}

/// A real folder, not a symlink or a file. A missing path is reported as missing.
fn require_plain_dir(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(()),
        Ok(_) => Err(format!(
            "{} is not a plain folder; nothing was read or written",
            path.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("{} is missing", path.display()))
        }
        Err(e) => Err(format!("Cannot check {}: {e}", path.display())),
    }
}

/// The templates folder for reading, or Ok(None) when the project has none yet.
/// A symlinked ".crtalo" or templates folder is refused, never followed.
fn read_dir(project: &Path) -> Result<Option<PathBuf>, String> {
    let crtalo = project.join(".crtalo");
    match std::fs::symlink_metadata(&crtalo) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "{} is not a plain folder; shared templates were not read",
                crtalo.display()
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot check {}: {e}", crtalo.display())),
    }
    let dir = templates_dir(project);
    match std::fs::symlink_metadata(&dir) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(Some(dir)),
        Ok(_) => Err(format!(
            "{} is not a plain folder; shared templates were not read",
            dir.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot check {}: {e}", dir.display())),
    }
}

/// Makes ".crtalo" and ".crtalo/templates" one level at a time, each checked plain
/// before the next is created, so a symlink is never followed while writing.
fn ensure_templates_dir(project: &Path) -> Result<PathBuf, String> {
    let root = validated_project(project)?;
    for relative in [".crtalo", ".crtalo/templates"] {
        let path = root.join(relative);
        match std::fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Cannot create {}: {e}", path.display())),
        }
        require_plain_dir(&path)?;
    }
    Ok(templates_dir(&root))
}

fn checked_slug(slug: &str) -> Result<&str, String> {
    let ok = !slug.is_empty()
        && slug.len() <= 80
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(slug)
    } else {
        Err("That is not a shared template name".into())
    }
}

fn file_of(dir: &Path, slug: &str) -> PathBuf {
    dir.join(format!("{slug}{SUFFIX}"))
}

fn assets_folder(dir: &Path, slug: &str) -> PathBuf {
    dir.join(format!("{slug}.assets"))
}

fn clean_title(name: &str) -> String {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        "Shared template".to_owned()
    } else {
        name
    }
}

/// Whether a shared template (or its pictures) already sits under slug in dir.
/// Any entry at all counts, including a symlink, so saving never replaces one
/// that a person or another tool put there by accident.
pub fn template_exists_in(dir: &Path, slug: &str) -> bool {
    std::fs::symlink_metadata(file_of(dir, slug)).is_ok()
        || std::fs::symlink_metadata(assets_folder(dir, slug)).is_ok()
}

/// Whether a shared template already sits under slug in a project.
pub fn template_exists(project: &Path, slug: &str) -> bool {
    template_exists_in(&templates_dir(project), slug)
}

/// Why a raw template file must not be inserted as-is, or None when this build
/// understands every field in it. A link a template cannot carry is named, because
/// silently dropping it is exactly the failure this guards against.
fn blocked_reason(bytes: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    if let Some(key) = link_key(&value) {
        return Some(link_reason(&key));
    }
    for key in object.keys() {
        if !DOCUMENT_KEYS.contains(&key.as_str()) {
            return Some(format!(
                "Has a “{key}” field this build does not understand; update Crtalo to use it — inserting it here would drop that data"
            ));
        }
    }
    if let Some(requires) = object.get("requires").and_then(|v| v.as_array()) {
        for tag in requires.iter().filter_map(|v| v.as_str()) {
            if !crate::scene::KNOWN_FEATURES.contains(&tag) {
                return Some(format!(
                    "Made with a newer Crtalo (needs: {tag}); update Crtalo to use it"
                ));
            }
        }
    }
    if let Some(elements) = object.get("elements").and_then(|v| v.as_array()) {
        for (index, element) in elements.iter().enumerate() {
            let Some(fields) = element.as_object() else {
                continue;
            };
            for key in fields.keys() {
                if !ELEMENT_KEYS.contains(&key.as_str()) {
                    let who = fields
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(|id| format!("“{id}”"))
                        .unwrap_or_else(|| format!("element {}", index + 1));
                    return Some(format!(
                        "{who} has a “{key}” field this build does not understand; update Crtalo to use it — inserting it here would drop that data"
                    ));
                }
            }
        }
    }
    None
}

/// The reason for a file that carries links. Those files come from the older saves that
/// kept them, or from another build; a re-save from a drawing in this version is usable,
/// so the text never asks for an update.
fn link_reason(key: &str) -> String {
    format!(
        "Carries component or style links (“{key}”) that templates cannot hold, so it cannot be used as it is. Re-saving the same artwork from a drawing in this version makes a usable copy"
    )
}

/// The first key holding a link a template cannot carry: a component key at any depth,
/// the document's own tokens or named styles, a named-style reference on an element, or a
/// connector port. Empty lists count as absent.
fn link_key(value: &serde_json::Value) -> Option<String> {
    if let Some(key) = component_key(value, 0) {
        return Some(key);
    }
    let object = value.as_object()?;
    let present = |v: Option<&serde_json::Value>| {
        v.is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
    };
    for key in ["tokens", "named_styles"] {
        if present(object.get(key)) {
            return Some(key.to_owned());
        }
    }
    let elements = object.get("elements").and_then(|v| v.as_array());
    for fields in elements.into_iter().flatten().filter_map(|e| e.as_object()) {
        if present(fields.get("style_ref")) {
            return Some("style_ref".to_owned());
        }
        if let Some(bindings) = fields.get("bindings").and_then(|v| v.as_object()) {
            for key in ["start_port", "end_port"] {
                if present(bindings.get(key)) {
                    return Some(key.to_owned());
                }
            }
        }
    }
    None
}

fn component_key(value: &serde_json::Value, depth: usize) -> Option<String> {
    if depth > 64 {
        return None;
    }
    match value {
        serde_json::Value::Object(fields) => {
            for (key, child) in fields {
                if key.to_lowercase().contains("component") {
                    return Some(key.clone());
                }
                if let Some(found) = component_key(child, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        serde_json::Value::Array(items) => {
            items.iter().find_map(|item| component_key(item, depth + 1))
        }
        _ => None,
    }
}

/// References some elements make to elements that are not in the set: a parent,
/// a connector binding, or a chart taking its data from a table. Each is named,
/// because saving or inserting with the link quietly dropped is not acceptable
/// for a file other people will reuse.
pub fn unresolved_references(elements: &[Element]) -> Vec<String> {
    let ids: HashSet<&str> = elements.iter().map(|e| e.id.as_str()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut push = |message: String| {
        if !out.contains(&message) {
            out.push(message);
        }
    };
    for element in elements {
        if let Some(parent) = &element.parent
            && !ids.contains(parent.as_str())
        {
            push(format!(
                "element “{}” belongs to “{parent}”, which is not included",
                element.id
            ));
        }
        if let Some(bindings) = &element.bindings {
            for target in [&bindings.start_id, &bindings.end_id].into_iter().flatten() {
                if !ids.contains(target.as_str()) || target == &element.id {
                    push(format!(
                        "a connector on “{}” points at “{target}”, which is not included",
                        element.id
                    ));
                }
            }
        }
        if let Some(table) = crate::chart_source::linked_table(element)
            && !ids.contains(table.as_str())
        {
            push(format!(
                "the chart on “{}” takes its data from table “{table}”, which is not included",
                element.id
            ));
        }
    }
    out
}

fn unresolved_message(prefix: &str, missing: &[String]) -> String {
    let shown: Vec<&String> = missing.iter().take(3).collect();
    let mut text = format!(
        "{prefix}: {}",
        shown
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    );
    if missing.len() > shown.len() {
        text.push_str(&format!("; and {} more", missing.len() - shown.len()));
    }
    text
}

/// The picture folder of a template, when it is a plain folder. A symlinked
/// folder is refused rather than followed out of the project.
fn plain_assets_dir(dir: &Path, slug: &str) -> Result<Option<PathBuf>, String> {
    plain_assets_path(&assets_folder(dir, slug), slug)
}

fn plain_assets_path(folder: &Path, slug: &str) -> Result<Option<PathBuf>, String> {
    let folder = folder.to_path_buf();
    match std::fs::symlink_metadata(&folder) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(Some(folder)),
        Ok(_) => Err(format!(
            "The pictures folder for “{slug}” is not a plain folder; it was not read"
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot check {}: {e}", folder.display())),
    }
}

/// Reads and checks one shared template file. Oversize, symlinked, malformed,
/// newer-feature and unresolved-reference files are all refused with the reason.
pub fn load_shared(project: &Path, slug: &str) -> Result<LoadedShared, String> {
    let slug = checked_slug(slug)?;
    let project = validated_project(project).unwrap_or_else(|_| project.to_path_buf());
    let Some(dir) = read_dir(&project)? else {
        return Err("This project has no shared templates folder".into());
    };
    let path = file_of(&dir, slug);
    let bytes = crate::persistence::read_regular_bounded(&path, MAX_SHARED_BYTES)?
        .ok_or_else(|| format!("No shared template named “{slug}”"))?;
    if let Some(reason) = blocked_reason(&bytes) {
        return Err(format!("Shared template “{slug}” cannot be used: {reason}"));
    }
    let document = crate::persistence::read_document(&bytes)
        .map_err(|e| format!("Shared template “{slug}” is not a readable drawing: {e}"))?;
    document.validate()?;
    if let Some(reason) = crate::scene::read_only_refusal(&document) {
        return Err(format!("Shared template “{slug}” cannot be used: {reason}"));
    }
    let missing = unresolved_references(&document.elements);
    if !missing.is_empty() {
        return Err(unresolved_message(
            &format!("Shared template “{slug}” refers to things it does not include"),
            &missing,
        ));
    }
    let _ = plain_assets_dir(&dir, slug)?;
    Ok(LoadedShared {
        slug: slug.to_owned(),
        name: clean_title(&document.meta.title),
        document,
        assets_dir: assets_folder(&dir, slug),
    })
}

/// Every readable shared template in a project, by name. Files that protect
/// against being read at all (too large, malformed, a symlink) are skipped and
/// counted; files this build understands only partly are listed greyed with why.
pub fn library(project: &Path) -> Result<SharedLibrary, String> {
    let project = validated_project(project).unwrap_or_else(|_| project.to_path_buf());
    let label = owner_label(&project);
    let Some(dir) = read_dir(&project)? else {
        let dir = templates_dir(&project);
        return Ok(SharedLibrary {
            project,
            dir,
            templates: Vec::new(),
            skipped: 0,
        });
    };
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) => return Err(format!("Cannot list {}: {e}", dir.display())),
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().ends_with(SUFFIX) {
            candidates.push(entry.path());
        }
    }
    candidates.sort();
    let mut templates = Vec::new();
    let mut skipped = 0usize;
    for path in candidates {
        if templates.len() + skipped >= MAX_SHARED_TEMPLATES {
            skipped += 1;
            continue;
        }
        let Some(slug) = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .and_then(|n| n.strip_suffix(SUFFIX).map(str::to_owned))
        else {
            skipped += 1;
            continue;
        };
        if checked_slug(&slug).is_err() {
            skipped += 1;
            continue;
        }
        let Ok(bytes) = crate::persistence::read_regular_bounded(&path, MAX_SHARED_BYTES) else {
            skipped += 1;
            continue;
        };
        let Some(bytes) = bytes else {
            skipped += 1;
            continue;
        };
        let Ok(document) = crate::persistence::read_document(&bytes) else {
            skipped += 1;
            continue;
        };
        if document.validate().is_err() {
            skipped += 1;
            continue;
        }
        let mut blocked = blocked_reason(&bytes);
        if blocked.is_none() {
            if let Some(reason) = crate::scene::read_only_refusal(&document) {
                blocked = Some(reason);
            } else {
                let missing = unresolved_references(&document.elements);
                if !missing.is_empty() {
                    blocked = Some(unresolved_message(
                        "Refers to things it does not include",
                        &missing,
                    ));
                }
            }
        }
        templates.push(SharedTemplate {
            slug,
            name: clean_title(&document.meta.title),
            elements: document.elements.len(),
            project: project.clone(),
            dir: dir.clone(),
            owner_label: label.clone(),
            blocked,
        });
    }
    templates.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.slug.cmp(&b.slug))
    });
    Ok(SharedLibrary {
        project,
        dir,
        templates,
        skipped,
    })
}

/// Copies the pictures a document refers to into `into`, from `assets_dir` or from
/// pictures embedded in `document`. Any picture that cannot be read refuses the whole
/// insert or copy, so a broken picture is never placed on the canvas as though it were whole.
pub fn materialise_document_assets(
    document: &Document,
    assets_dir: Option<&Path>,
    into: &Assets,
) -> Result<(), String> {
    let folder = match assets_dir {
        Some(path) => plain_assets_path(path, "template")?.map(Assets::at),
        None => None,
    };
    for name in referenced(document) {
        if let Some(text) = document.embedded_assets.get(name) {
            let bytes = STANDARD
                .decode(text)
                .map_err(|e| format!("The picture {name} in this template cannot be used: {e}"))?;
            if bytes.len() as u64 > crate::assets::MAX_BYTES
                || !crate::assets::matches_name(name, &bytes)
            {
                return Err(format!(
                    "The picture {name} in this template cannot be used"
                ));
            }
            let added = into.add_bytes(&bytes)?;
            if added.name != name {
                return Err(format!(
                    "The picture {name} in this template cannot be used"
                ));
            }
            continue;
        }
        let Some(folder) = &folder else {
            return Err(format!(
                "A picture in this template ({name}) is missing; the template was not inserted"
            ));
        };
        let bytes = folder
            .load(name)
            .map_err(|e| format!("A picture in this template ({name}) cannot be used: {e}"))?;
        let added = into.add_bytes(&bytes)?;
        if added.name != name {
            return Err(format!(
                "The picture {name} in this template cannot be used"
            ));
        }
    }
    Ok(())
}

/// Copies the pictures a loaded template refers to into `into`, from its sibling
/// folder or from pictures embedded in its file. Any picture that cannot be read
/// refuses the whole insert or copy, so a broken picture is never placed on the
/// canvas as though it were whole.
fn materialise_assets(loaded: &LoadedShared, into: &Assets) -> Result<(), String> {
    materialise_document_assets(&loaded.document, Some(&loaded.assets_dir), into)
}

enum SaveFailure {
    /// Slug is taken in dir; the caller decides whether a deliberate overwrite follows.
    Exists,
    Message(String),
}

impl From<String> for SaveFailure {
    fn from(message: String) -> Self {
        SaveFailure::Message(message)
    }
}

fn remove_plain_dir(path: &Path) {
    if std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_dir())
        .unwrap_or(false)
    {
        let _ = std::fs::remove_dir_all(path);
    }
}

/// Writes elements as template slug in an existing plain folder, with fresh ids,
/// links remapped inside the set, features this build needs recorded, and the
/// pictures they use copied beside it. Refuses when slug is taken unless
/// overwrite is set, which the caller only passes after a person says so twice.
fn save_to_dir(
    dir: &Path,
    slug: &str,
    title: &str,
    mut elements: Vec<Element>,
    source: &Assets,
    overwrite: bool,
) -> Result<String, SaveFailure> {
    crate::migrate::write_allowed().map_err(SaveFailure::from)?;
    if elements.is_empty() {
        return Err(SaveFailure::Message(
            "Select something to save as a template".into(),
        ));
    }
    // A template is self-contained, as a stamp is: no master link, named-style reference or
    // connector port goes into the file, and the elements keep their resolved look. The
    // caller's elements are copies, so the source drawing is never changed.
    crate::stamps::make_independent(&mut elements);
    let missing = unresolved_references(&elements);
    if !missing.is_empty() {
        return Err(SaveFailure::Message(unresolved_message(
            "This cannot be saved as a template because some of it refers outside the saved set; include those elements, or save the whole drawing",
            &missing,
        )));
    }
    let title = clean_title(title);
    let mut document = Document::default();
    document.meta.title = title.clone();
    document.elements = elements;
    // Fresh ids, with every internal link following. Groups keep their names:
    // inserting a template remaps them, so copies never join this drawing's groups.
    let ids: HashMap<String, String> = document
        .elements
        .iter()
        .map(|e| (e.id.clone(), format!("el_{}", Uuid::new_v4().simple())))
        .collect();
    for element in &mut document.elements {
        let fresh = ids[&element.id].clone();
        if let Some(table) = crate::chart_source::linked_table(element)
            && let (Some(new_table), Some(chart)) = (ids.get(&table), element.chart.as_mut())
        {
            let new_table = new_table.clone();
            chart.text = crate::chart_source::relink(&chart.text, &new_table);
        }
        element.id = fresh;
        element.parent = element.parent.as_ref().and_then(|p| ids.get(p).cloned());
        if let Some(bindings) = &mut element.bindings {
            bindings.start_id = bindings
                .start_id
                .as_ref()
                .and_then(|id| ids.get(id).cloned());
            bindings.end_id = bindings.end_id.as_ref().and_then(|id| ids.get(id).cloned());
        }
    }
    document.requires = crate::scene::required_features(&document);
    document.validate().map_err(SaveFailure::from)?;
    // Every picture must be readable before anything is written.
    let mut unreadable: Vec<String> = Vec::new();
    for name in referenced(&document) {
        if source.load(name).is_err() {
            unreadable.push(format!("picture {name} cannot be read"));
        }
    }
    if !unreadable.is_empty() {
        return Err(SaveFailure::Message(unresolved_message(
            "This cannot be saved as a template because a picture it uses is unavailable",
            &unreadable,
        )));
    }
    let file_path = file_of(dir, slug);
    let assets_path = assets_folder(dir, slug);
    let file_taken = std::fs::symlink_metadata(&file_path).is_ok();
    let assets_taken = std::fs::symlink_metadata(&assets_path).is_ok();
    if (file_taken || assets_taken) && !overwrite {
        return Err(SaveFailure::Exists);
    }
    if file_taken
        && !std::fs::symlink_metadata(&file_path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
    {
        return Err(SaveFailure::Message(format!(
            "“{title}” already exists there but is not a plain template file; it was not replaced"
        )));
    }
    if assets_taken
        && !std::fs::symlink_metadata(&assets_path)
            .map(|m| m.file_type().is_dir())
            .unwrap_or(false)
    {
        return Err(SaveFailure::Message(format!(
            "The pictures for “{title}” already exist there but are not a plain folder; they were not replaced"
        )));
    }
    let bytes = crate::persistence::document_bytes(&document).map_err(SaveFailure::from)?;
    let staging = dir.join(format!("{slug}.assets.tmp-{}", Uuid::new_v4().simple()));
    std::fs::create_dir(&staging)
        .map_err(|e| format!("Cannot make a folder for the template pictures: {e}"))?;
    let cleanup = |staging: &Path| remove_plain_dir(staging);
    if let Err(e) = source.copy_to(&staging, &document, std::iter::empty()) {
        cleanup(&staging);
        return Err(SaveFailure::Message(e));
    }
    if overwrite {
        overwrite_template(dir, slug, &staging, &file_path, &assets_path, &bytes).inspect_err(
            |_| {
                cleanup(&staging);
            },
        )?;
    } else {
        // Pictures first, then claim the file name with a hard link, so a race
        // with another writer loses cleanly instead of overwriting their file.
        if let Err(e) = std::fs::rename(&staging, &assets_path) {
            cleanup(&staging);
            if assets_path.exists() {
                return Err(SaveFailure::Exists);
            }
            return Err(SaveFailure::Message(format!(
                "Cannot save the template pictures: {e}"
            )));
        }
        match claim_file(dir, &file_path, &bytes) {
            Ok(()) => {}
            Err(SaveFailure::Exists) => {
                remove_plain_dir(&assets_path);
                return Err(SaveFailure::Exists);
            }
            Err(e) => {
                remove_plain_dir(&assets_path);
                return Err(e);
            }
        }
    }
    let _ = title;
    Ok(slug.to_owned())
}

/// Claims file_path for bytes without replacing anything: a temporary sibling is
/// hard-linked into place, and an existing destination is Exists.
fn claim_file(dir: &Path, file_path: &Path, bytes: &[u8]) -> Result<(), SaveFailure> {
    let temp = dir.join(format!(".crtalo-{}.tmp", Uuid::new_v4().simple()));
    let written = (|| -> Result<(), SaveFailure> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temp)
            .map_err(|e| format!("Cannot save the template: {e}"))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("Cannot save the template: {e}"))?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    let result = match std::fs::hard_link(&temp, file_path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(SaveFailure::Exists),
        Err(e) => Err(SaveFailure::Message(format!(
            "Cannot save the template: {e}"
        ))),
    };
    let _ = std::fs::remove_file(&temp);
    result
}

/// The deliberate-overwrite path: old pictures are set aside, new pictures and the
/// new file go in, and any failure before the file lands puts the old ones back.
fn overwrite_template(
    dir: &Path,
    slug: &str,
    staging: &Path,
    file_path: &Path,
    assets_path: &Path,
    bytes: &[u8],
) -> Result<(), SaveFailure> {
    let backup = dir.join(format!("{slug}.assets.old-{}", Uuid::new_v4().simple()));
    let had_assets = std::fs::symlink_metadata(assets_path).is_ok();
    if had_assets {
        std::fs::rename(assets_path, &backup)
            .map_err(|e| format!("Cannot replace the old template pictures: {e}"))?;
    }
    let restore = |backup: &Path, had_assets: bool| {
        remove_plain_dir(assets_path);
        if had_assets {
            let _ = std::fs::rename(backup, assets_path);
        }
    };
    if let Err(e) = std::fs::rename(staging, assets_path) {
        restore(&backup, had_assets);
        return Err(SaveFailure::Message(format!(
            "Cannot save the template pictures: {e}"
        )));
    }
    if let Err(e) = crate::persistence::atomic_write(file_path, bytes) {
        restore(&backup, had_assets);
        return Err(SaveFailure::Message(e));
    }
    if had_assets {
        remove_plain_dir(&backup);
    }
    Ok(())
}

fn save_error_text(title: &str, label: &str, failure: SaveFailure) -> String {
    match failure {
        SaveFailure::Exists => format!(
            "A shared template “{}” already exists in {label}; save again to replace it",
            clean_title(title)
        ),
        SaveFailure::Message(message) => message,
    }
}

/// Saves elements as a shared template in a project. Refuses to replace an
/// existing template of the same name unless overwrite is set by a person who
/// has been told it already exists.
pub fn save_shared(
    project: &Path,
    name: &str,
    elements: Vec<Element>,
    source: &Assets,
    overwrite: bool,
) -> Result<String, String> {
    let dir = ensure_templates_dir(project)?;
    let root = validated_project(project).unwrap_or_else(|_| project.to_path_buf());
    let label = owner_label(&root);
    let slug = crate::stamps::slug_of(name);
    save_to_dir(&dir, &slug, name, elements, source, overwrite)
        .map_err(|e| save_error_text(name, &label, e))
}

/// Creates a blank shared template board in a project. Returns `(slug, path)`.
pub fn create_shared_board(
    project: &Path,
    name: &str,
    overwrite: bool,
) -> Result<(String, PathBuf), String> {
    crate::migrate::write_allowed()?;
    let dir = ensure_templates_dir(project)?;
    let root = validated_project(project).unwrap_or_else(|_| project.to_path_buf());
    let label = owner_label(&root);
    let slug = crate::stamps::slug_of(name);
    let path = file_of(&dir, &slug);
    let assets_path = assets_folder(&dir, &slug);
    let file_taken = std::fs::symlink_metadata(&path).is_ok();
    let assets_taken = std::fs::symlink_metadata(&assets_path).is_ok();
    if (file_taken || assets_taken) && !overwrite {
        return Err(save_error_text(name, &label, SaveFailure::Exists));
    }
    if file_taken
        && !std::fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
    {
        return Err(format!(
            "“{}” already exists there but is not a plain template file; it was not replaced",
            clean_title(name)
        ));
    }
    let mut doc = Document::default();
    doc.meta.title = clean_title(name);
    doc.embed_assets = true;
    let bytes = crate::persistence::document_bytes(&doc)?;
    if overwrite {
        remove_plain_dir(&assets_path);
        crate::persistence::atomic_write(&path, &bytes)?;
    } else {
        claim_file(&dir, &path, &bytes).map_err(|e| save_error_text(name, &label, e))?;
    }
    Ok((slug, path))
}

/// Path to an existing shared template board in `project`.
pub fn shared_board_path(project: &Path, slug: &str) -> Result<PathBuf, String> {
    let slug = checked_slug(slug)?;
    let project = validated_project(project).unwrap_or_else(|_| project.to_path_buf());
    let Some(dir) = read_dir(&project)? else {
        return Err("This project has no shared templates folder".into());
    };
    let path = file_of(&dir, slug);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_file() => Ok(path),
        Ok(_) => Err(format!("Shared template “{slug}” is not a plain file")),
        Err(_) => Err(format!("No shared template named “{slug}”")),
    }
}

/// If `path` is `<project>/.crtalo/templates/<slug>.rune-canvas.json`, returns `(project, slug)`.
pub fn slug_of_shared_board(path: &Path) -> Option<(PathBuf, String)> {
    let name = path.file_name()?.to_str()?;
    let slug = name.strip_suffix(SUFFIX)?;
    checked_slug(slug).ok()?;
    let templates = path.parent()?;
    if templates.file_name()?.to_str()? != "templates" {
        return None;
    }
    let crtalo = templates.parent()?;
    if crtalo.file_name()?.to_str()? != ".crtalo" {
        return None;
    }
    let project = crtalo.parent()?.to_path_buf();
    Some((project, slug.to_owned()))
}

/// Checks that a shared template document is self-contained before saving.
pub fn validate_shared_document(doc: &Document) -> Result<(), String> {
    if !doc.components.is_empty() || !doc.tokens.is_empty() || !doc.named_styles.is_empty() {
        return Err(
            "Project templates cannot carry component masters, tokens, or named styles — detach or flatten them first"
                .into(),
        );
    }
    for e in &doc.elements {
        if e.component.is_some() || e.style_ref.is_some() {
            return Err(
                "Project templates cannot carry linked component or style references — detach them first"
                    .into(),
            );
        }
        if let Some(b) = &e.bindings
            && (b.start_port.is_some() || b.end_port.is_some())
        {
            return Err(
                "Project templates cannot carry named connector ports — use plain bindings instead"
                    .into(),
            );
        }
    }
    let missing = unresolved_references(&doc.elements);
    if !missing.is_empty() {
        return Err(unresolved_message(
            "This cannot be saved as a project template because some elements refer outside the drawing",
            &missing,
        ));
    }
    Ok(())
}

/// Copies one of the person's saved templates into the project library. Its
/// pictures come along; an existing project template of the same name is only
/// replaced when overwrite is set after being seen.
pub fn copy_user_to_shared(
    project: &Path,
    user_dir: &Path,
    user_slug: &str,
    overwrite: bool,
) -> Result<String, String> {
    let stamp = crate::stamps::load(user_dir, user_slug)?;
    let missing = unresolved_references(&stamp.document.elements);
    if !missing.is_empty() {
        return Err(unresolved_message(
            "That template refers to things it does not include, so it cannot be copied to the project",
            &missing,
        ));
    }
    let source_file = user_dir.join(format!("{user_slug}{SUFFIX}"));
    if let Ok(Some(bytes)) =
        crate::persistence::read_regular_bounded(&source_file, MAX_SHARED_BYTES)
        && let Some(reason) = blocked_reason(&bytes)
    {
        return Err(format!("That template cannot be copied: {reason}"));
    }
    save_shared(
        project,
        &stamp.name,
        stamp.document.elements,
        &stamp.assets,
        overwrite,
    )
}

/// Copies a shared template into the person's own templates. Like saving a user
/// template, it never replaces one: a taken name gets the next free suffix.
pub fn copy_shared_to_user(project: &Path, user_dir: &Path, slug: &str) -> Result<String, String> {
    let loaded = load_shared(project, slug)?;
    std::fs::create_dir_all(user_dir)
        .map_err(|e| format!("Cannot make the templates folder: {e}"))?;
    let collected = Assets::untitled();
    materialise_assets(&loaded, &collected)?;
    let base = loaded.slug.clone();
    let mut candidate = base.clone();
    let mut n = 2u32;
    loop {
        match save_to_dir(
            user_dir,
            &candidate,
            &loaded.name,
            loaded.document.elements.clone(),
            &collected,
            false,
        ) {
            Ok(saved) => return Ok(saved),
            Err(SaveFailure::Exists) => {
                if n > 10_000 {
                    return Err("Too many copies of that template name".into());
                }
                candidate = format!("{base}-{n}");
                n += 1;
            }
            Err(SaveFailure::Message(message)) => return Err(message),
        }
    }
}

impl AppState {
    /// The project whose shared templates apply to this window, when there is one.
    pub fn shared_project(&self) -> Option<PathBuf> {
        resolve_project(
            self.command_palette.shared_project.as_deref(),
            self.file.as_deref(),
        )
        .ok()
        .flatten()
    }

    /// Chooses (or clears) the project for shared templates, instead of the
    /// current drawing's project. The choice is window state, never saved.
    /// The project picker that will call this is a later wave's hook.
    #[allow(dead_code)]
    pub fn set_shared_template_project(&mut self, project: Option<PathBuf>) -> Result<(), String> {
        match &project {
            Some(path) => {
                self.command_palette.shared_project = Some(validated_project(path)?);
            }
            None => {
                self.command_palette.shared_project = None;
            }
        }
        self.command_palette.shared_overwrite_slug = None;
        self.command_palette.copy_overwrite_slug = None;
        self.refresh_shared_templates();
        Ok(())
    }

    /// Re-reads the project's shared templates. Called when the palette opens
    /// and after a save or copy, so the list is never stale by more than that.
    pub fn refresh_shared_templates(&mut self) {
        let palette = &mut self.command_palette;
        palette.shared_templates = Vec::new();
        palette.shared_project_label = None;
        palette.shared_error = None;
        palette.shared_project_resolved = None;
        match resolve_project(palette.shared_project.as_deref(), self.file.as_deref()) {
            Ok(Some(project)) => {
                palette.shared_project_resolved = Some(project.clone());
                palette.shared_project_label = Some(owner_label(&project));
                match library(&project) {
                    Ok(found) => {
                        let label = owner_label(&project);
                        let known: std::collections::HashSet<String> =
                            found.templates.iter().map(|t| t.slug.clone()).collect();
                        palette.shared_templates = found.templates;
                        if found.skipped > 0 {
                            palette.shared_error = Some(format!(
                                "{} shared template file(s) in {label} could not be read and are not listed",
                                found.skipped
                            ));
                        }
                        // A recent shared template of this project whose file is
                        // gone is forgotten; other projects' entries stay for
                        // when their project is current again. Blocked-but-listed
                        // templates count as known: they may insert after an update.
                        let context = project.clone();
                        self.prune_recent_templates(move |entry| {
                            entry.kind != "shared"
                                || entry.project.as_deref() != Some(context.as_path())
                                || known.contains(&entry.key)
                        });
                    }
                    Err(e) => {
                        palette.shared_error = Some(e);
                    }
                }
            }
            Ok(None) => {}
            Err(e) => {
                palette.shared_error = Some(e);
            }
        }
    }

    fn shared_elements(&self) -> Vec<Element> {
        if self.selected.is_empty() {
            self.store.document.elements.clone()
        } else {
            self.store
                .document
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id))
                .cloned()
                .collect()
        }
    }

    fn shared_project_for_save(&self) -> Result<PathBuf, String> {
        match resolve_project(
            self.command_palette.shared_project.as_deref(),
            self.file.as_deref(),
        ) {
            Ok(Some(project)) => Ok(project),
            Ok(None) => Err(
                "No project for shared templates: open a drawing kept in a project’s .crtalo/drawings folder, or choose a project first"
                    .into(),
            ),
            Err(e) => Err(e),
        }
    }

    /// Saves the selection (or the whole drawing) as a shared template in the
    /// current project. Returns its slug; refuses an existing name unless
    /// overwrite is set after the palette has warned about it.
    pub fn save_as_shared_template(
        &mut self,
        name: &str,
        overwrite: bool,
    ) -> Result<String, String> {
        let project = self.shared_project_for_save()?;
        let elements = self.shared_elements();
        let slug = save_shared(&project, name, elements, &self.assets, overwrite)?;
        self.refresh_shared_templates();
        Ok(slug)
    }

    /// Inserts a shared template by slug, bringing its pictures along and
    /// leaving the file exactly as it is. Anything this build cannot insert
    /// whole is refused with the reason, and nothing is placed.
    pub fn insert_shared_template(&mut self, slug: &str) {
        if let Some(reason) = crate::scene::read_only_refusal(&self.store.document) {
            self.error = Some(reason);
            return;
        }
        let project = match self.shared_project_for_save() {
            Ok(project) => project,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let loaded = match load_shared(&project, slug) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.prune_recent_template("shared", slug, Some(&project));
                self.error = Some(e);
                return;
            }
        };
        if let Err(e) = materialise_assets(&loaded, &self.assets) {
            self.prune_recent_template("shared", slug, Some(&project));
            self.error = Some(e);
            return;
        }
        let label = owner_label(&project);
        if self.insert_template_elements(loaded.document.elements) {
            self.record_recent_template(super::super::command_palette::RecentTemplate::shared(
                slug,
                &loaded.name,
                &project,
                &label,
            ));
        }
    }

    /// Copies a shared template into My templates, with a fresh suffix if its
    /// name is taken there. Returns the slug it landed under.
    pub fn copy_shared_template_to_mine(&mut self, slug: &str) -> Result<String, String> {
        let project = self.shared_project_for_save()?;
        let dir = self.template_folder();
        let Some(dir) = dir else {
            return Err("No folder to keep templates in".into());
        };
        let saved = copy_shared_to_user(&project, &dir, slug)?;
        self.refresh_user_templates();
        Ok(saved)
    }

    /// Copies one of My templates into the project library, refusing an existing
    /// project template of the same name unless overwrite was armed by seeing it.
    pub fn copy_user_template_to_shared(
        &mut self,
        slug: &str,
        overwrite: bool,
    ) -> Result<String, String> {
        let project = self.shared_project_for_save()?;
        let Some(dir) = self.template_folder() else {
            return Err("No folder to keep templates in".into());
        };
        let saved = copy_user_to_shared(&project, &dir, slug, overwrite)?;
        self.refresh_shared_templates();
        Ok(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{ComponentLink, ComponentMaster, DesignToken, NamedStyle, TokenKind};
    use crate::scene::{Bindings, ChartData, ImageData, TableData};

    fn project(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("crtalo-shared-{name}-{}", Uuid::new_v4().simple()));
        let project = root.join("proj");
        std::fs::create_dir_all(project.join(".crtalo").join("drawings")).expect("project made");
        project
    }

    fn cleanup(project: &Path) {
        if let Some(root) = project.parent() {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    fn boxed(id: &str, x: f32, y: f32, label: &str) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.label = Some(label.into());
        e
    }

    fn linked(id: &str, from: &str, to: &str) -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = id.into();
        e.points = vec![[0.0, 0.0], [100.0, 0.0]];
        e.bindings = Some(Bindings {
            start_id: Some(from.into()),
            end_id: Some(to.into()),
            ..Bindings::default()
        });
        e
    }

    fn team_elements() -> Vec<Element> {
        let mut table = Element::new("table", 0.0, 0.0);
        table.id = "tbl".into();
        table.table = Some(TableData {
            rows: vec![vec!["Name".into()], vec!["Fox".into()]],
            header: true,
            row_ids: Vec::new(),
        });
        let mut chart = Element::new("chart", 300.0, 0.0);
        chart.id = "chart1".into();
        chart.chart = Some(ChartData {
            text: "chart bar\ndata_from tbl\n".into(),
            reveal: None,
        });
        let mut child = boxed("two", 0.0, 200.0, "Child");
        child.parent = Some("one".into());
        vec![
            table,
            chart,
            boxed("one", 0.0, 0.0, "Parent"),
            child,
            linked("link", "one", "two"),
        ]
    }

    #[test]
    fn only_a_drawings_folder_beside_crtalo_names_a_project() {
        assert_eq!(
            project_for_file(Path::new(
                "/work/proj/.crtalo/drawings/demo.rune-canvas.json"
            )),
            Some(PathBuf::from("/work/proj"))
        );
        assert_eq!(
            project_for_file(Path::new("/work/proj/.crtalo/drawings/export/demo.png")),
            Some(PathBuf::from("/work/proj")),
            "exports belong to the same project"
        );
        assert_eq!(
            project_for_file(Path::new("/work/proj/Drawings/demo.rune-canvas.json")),
            None
        );
        assert_eq!(
            project_for_file(Path::new(
                "/work/proj/.crtalo/templates/team.rune-canvas.json"
            )),
            None,
            "a template file does not itself name a project"
        );
        assert_eq!(project_for_file(Path::new("demo.rune-canvas.json")), None);
    }

    #[test]
    fn a_saved_shared_template_round_trips_with_fresh_ids_and_links() {
        let project = project("roundtrip");
        let source = Assets::untitled();
        let slug =
            save_shared(&project, "Team starter", team_elements(), &source, false).expect("saves");
        assert_eq!(slug, "team-starter");
        let file = templates_dir(&project).join("team-starter.rune-canvas.json");
        assert!(file.is_file(), "kept in the project: {}", file.display());

        let found = library(&project).expect("lists");
        assert_eq!(found.templates.len(), 1);
        let listed = &found.templates[0];
        assert_eq!(listed.owner_label, "Shared · proj");
        assert_eq!(listed.name, "Team starter");
        assert_eq!(listed.elements, 5);
        assert_eq!(listed.blocked, None);

        let loaded = load_shared(&project, &slug).expect("loads");
        assert_eq!(loaded.document.elements.len(), 5);
        let by_label = |label: &str| {
            loaded
                .document
                .elements
                .iter()
                .find(|e| e.label.as_deref() == Some(label))
                .expect("element present")
                .clone()
        };
        let parent = by_label("Parent");
        let child = by_label("Child");
        assert_ne!(parent.id, "one");
        assert_eq!(child.parent.as_deref(), Some(parent.id.as_str()));
        let link = loaded
            .document
            .elements
            .iter()
            .find(|e| e.bindings.is_some())
            .expect("connector present");
        let bindings = link.bindings.as_ref().unwrap();
        assert_eq!(bindings.start_id.as_deref(), Some(parent.id.as_str()));
        assert_eq!(bindings.end_id.as_deref(), Some(child.id.as_str()));
        let table = loaded
            .document
            .elements
            .iter()
            .find(|e| e.kind == "table")
            .unwrap();
        let chart = loaded
            .document
            .elements
            .iter()
            .find(|e| e.kind == "chart")
            .unwrap();
        assert!(
            chart
                .chart
                .as_ref()
                .unwrap()
                .text
                .contains(&format!("data_from {}", table.id)),
            "the chart link follows the fresh table id"
        );
        loaded
            .document
            .validate()
            .expect("the saved template is a valid drawing");
        cleanup(&project);
    }

    #[test]
    fn saving_refuses_a_taken_name_until_overwrite_is_said_twice() {
        let project = project("overwrite");
        let source = Assets::untitled();
        let slug = save_shared(
            &project,
            "Team starter",
            vec![boxed("a", 0.0, 0.0, "First")],
            &source,
            false,
        )
        .expect("first save");
        let file = templates_dir(&project).join(format!("{slug}.rune-canvas.json"));
        let before = std::fs::read(&file).unwrap();

        let refused = save_shared(
            &project,
            "Team starter",
            vec![boxed("b", 0.0, 0.0, "Second")],
            &source,
            false,
        )
        .unwrap_err();
        assert!(refused.contains("already exists"), "{refused}");
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the existing file is untouched"
        );

        let again = save_shared(
            &project,
            "Team starter",
            vec![boxed("b", 0.0, 0.0, "Second")],
            &source,
            true,
        )
        .expect("a deliberate overwrite");
        assert_eq!(again, slug);
        let loaded = load_shared(&project, &slug).expect("loads");
        assert_eq!(loaded.document.elements[0].label.as_deref(), Some("Second"));
        cleanup(&project);
    }

    #[test]
    fn saving_refuses_references_outside_the_saved_set() {
        let project = project("unresolved");
        let source = Assets::untitled();

        let mut orphan = boxed("child", 0.0, 0.0, "Child");
        orphan.parent = Some("ghost-parent".into());
        let err = save_shared(&project, "Orphan", vec![orphan], &source, false).unwrap_err();
        assert!(err.contains("ghost-parent"), "{err}");

        let err = save_shared(
            &project,
            "Loose connector",
            vec![boxed("a", 0.0, 0.0, "A"), linked("link", "a", "ghost-end")],
            &source,
            false,
        )
        .unwrap_err();
        assert!(err.contains("ghost-end"), "{err}");

        let mut chart = Element::new("chart", 0.0, 0.0);
        chart.id = "chart1".into();
        chart.chart = Some(ChartData {
            text: "chart bar\ndata_from ghost-table\n".into(),
            reveal: None,
        });
        let err = save_shared(&project, "Loose chart", vec![chart], &source, false).unwrap_err();
        assert!(err.contains("ghost-table"), "{err}");

        assert!(
            library(&project).unwrap().templates.is_empty(),
            "nothing was written for any of them"
        );
        cleanup(&project);
    }

    #[test]
    fn component_and_unknown_fields_are_listed_blocked_and_refused() {
        let project = project("components");
        let source = Assets::untitled();
        for name in ["Component one", "Future field", "Newer feature"] {
            save_shared(
                &project,
                name,
                vec![boxed("a", 0.0, 0.0, "Box")],
                &source,
                false,
            )
            .expect("seed template");
        }
        let dir = templates_dir(&project);
        let inject = |slug: &str, edit: &dyn Fn(&mut serde_json::Value)| {
            let path = dir.join(format!("{slug}.rune-canvas.json"));
            let mut value: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            edit(&mut value);
            std::fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        };
        inject("component-one", &|value| {
            value["elements"][0]["component_ref"] = serde_json::json!("comp_1");
        });
        inject("future-field", &|value| {
            value["elements"][0]["future_widget"] = serde_json::json!(true);
        });
        inject("newer-feature", &|value| {
            value["requires"] = serde_json::json!(["future-components"]);
        });

        let found = library(&project).expect("lists");
        assert_eq!(found.templates.len(), 3, "all three templates are listed");
        let blocked = |slug: &str| {
            found
                .templates
                .iter()
                .find(|t| t.slug == slug)
                .expect("listed")
                .blocked
                .clone()
                .expect("blocked with a reason")
        };
        assert!(
            blocked("component-one").contains("component_ref"),
            "{}",
            blocked("component-one")
        );
        assert!(blocked("future-field").contains("future_widget"));
        assert!(blocked("newer-feature").contains("future-components"));

        for (slug, needle) in [
            ("future-field", "future_widget"),
            ("newer-feature", "future-components"),
        ] {
            let err = load_shared(&project, slug).unwrap_err();
            assert!(err.contains(needle), "{slug}: {err}");
            assert!(
                err.contains("would drop") || err.contains("newer Crtalo"),
                "{slug}: refusal explains the fallback: {err}"
            );
        }
        cleanup(&project);
    }

    /// Saves a plain template and rewrites its file with `edit`, as an older build left it.
    fn legacy_template(project: &Path, slug: &str, edit: &dyn Fn(&mut serde_json::Value)) {
        let source = Assets::untitled();
        let mut child = boxed("b", 0.0, 200.0, "Child");
        child.parent = Some("a".into());
        save_shared(
            project,
            slug,
            vec![boxed("a", 0.0, 0.0, "Box"), child],
            &source,
            false,
        )
        .expect("seed template");
        let path = file_of(&templates_dir(project), slug);
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        edit(&mut value);
        std::fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    }

    #[test]
    fn a_legacy_file_with_links_is_refused_with_an_honest_reason() {
        let project = project("legacy-links");
        // Each file carries one kind of link an older save kept: a component link, a
        // named-style reference, a connector port, document tokens, or the requires tag.
        legacy_template(&project, "component-link", &|v| {
            v["elements"][0]["component"] =
                serde_json::json!({"master_id": "m1", "template_id": "t1", "root": true});
            v["requires"] = serde_json::json!(["components"]);
        });
        legacy_template(&project, "style-link", &|v| {
            v["elements"][0]["style_ref"] = serde_json::json!("style-1");
            v["requires"] = serde_json::json!(["components"]);
        });
        legacy_template(&project, "port-link", &|v| {
            v["elements"][1]["kind"] = serde_json::json!("arrow");
            v["elements"][1]["points"] = serde_json::json!([[0.0, 0.0], [100.0, 0.0]]);
            // Saved ids are fresh, so the connector points at the first element's saved id.
            let start = v["elements"][0]["id"].clone();
            v["elements"][1]["bindings"] =
                serde_json::json!({"start_id": start, "start_port": "out"});
        });
        legacy_template(&project, "token-link", &|v| {
            v["tokens"] =
                serde_json::json!([{"name": "Brand", "kind": "color", "value": "#123456"}]);
        });
        // A requires tag alone names a feature this build knows, so the file is usable.
        legacy_template(&project, "tag-only", &|v| {
            v["requires"] = serde_json::json!(["components"]);
        });

        let found = library(&project).expect("lists");
        let listed = |slug: &str| {
            found
                .templates
                .iter()
                .find(|t| t.slug == slug)
                .expect("listed")
                .blocked
                .clone()
        };
        assert_eq!(listed("tag-only"), None, "a known tag blocks nothing");
        for (slug, needle) in [
            ("component-link", "component"),
            ("style-link", "style_ref"),
            ("port-link", "start_port"),
            ("token-link", "tokens"),
        ] {
            let reason = listed(slug).unwrap_or_else(|| panic!("{slug} is blocked"));
            assert!(reason.contains(needle), "{slug}: {reason}");
            assert!(reason.contains("cannot hold"), "{slug}: {reason}");
            assert!(
                reason.contains("from a drawing in this version"),
                "{slug}: {reason}"
            );
            assert!(
                !reason.contains("update Crtalo") && !reason.contains("does not understand"),
                "{slug} is not a build this one fails to understand: {reason}"
            );
            let err = load_shared(&project, slug).unwrap_err();
            assert!(err.contains("cannot hold"), "{slug}: {err}");
            assert!(!err.contains("update Crtalo"), "{slug}: {err}");
        }
        cleanup(&project);
    }

    #[test]
    fn a_selection_with_components_and_styles_saves_as_a_usable_template() {
        let project = project("linked-save");
        let mut s = crate::app::tests::state();
        s.file = Some(
            project
                .join(".crtalo")
                .join("drawings")
                .join("demo.rune-canvas.json"),
        );
        let user_dir = project.parent().unwrap().join("mine");
        s.template_dir = Some(user_dir.clone());

        let link = |master: &str, template: &str, root: bool| ComponentLink {
            master_id: master.into(),
            template_id: template.into(),
            root,
            params: Default::default(),
            last_derived: None,
            overrides: None,
        };
        let mut instance = boxed("inst", 100.0, 200.0, "Instance");
        instance.style.stroke = "#123456".into();
        instance.style.fill = "#abcdef".into();
        instance.style_ref = Some("style-1".into());
        instance.component = Some(link("master-1", "tpl-a", true));
        instance.group = Some("pair".into());
        let mut partner = boxed("partner", 300.0, 200.0, "Partner");
        partner.style.stroke = "#123456".into();
        partner.style.fill = "#abcdef".into();
        partner.style_ref = Some("style-1".into());
        partner.component = Some(link("master-1", "tpl-b", false));
        partner.group = Some("pair".into());
        partner.parent = Some("inst".into());
        let mut wire = linked("wire", "inst", "partner");
        if let Some(bindings) = wire.bindings.as_mut() {
            bindings.start_port = Some("out".into());
            bindings.end_port = Some("in".into());
        }
        let resolved = partner.style.clone();

        s.store.document.components = vec![ComponentMaster {
            id: "master-1".into(),
            name: "Pair".into(),
            description: String::new(),
            revision: 1,
            root_template_id: "tpl-a".into(),
            size: [140.0, 50.0],
            elements: vec![
                boxed("tpl-a", 0.0, 0.0, "A"),
                boxed("tpl-b", 100.0, 0.0, "B"),
            ],
            ports: vec![
                crate::components::ConnectionPort {
                    name: "out".into(),
                    template_id: "tpl-a".into(),
                    at: [1.0, 0.5],
                },
                crate::components::ConnectionPort {
                    name: "in".into(),
                    template_id: "tpl-b".into(),
                    at: [0.0, 0.5],
                },
            ],
            parameters: Vec::new(),
        }];
        s.store.document.tokens = vec![DesignToken {
            name: "Brand".into(),
            kind: TokenKind::Color,
            value: "#123456".into(),
        }];
        s.store.document.named_styles = vec![NamedStyle {
            id: "style-1".into(),
            name: "Pair style".into(),
            stroke: Some("$Brand".into()),
            fill: Some("#abcdef".into()),
            text_color: None,
            stroke_width: None,
            corner_radius: None,
            opacity: None,
            font_size: None,
            dash: None,
            fill_style: None,
            font: None,
            align: None,
        }];
        s.store.document.elements = vec![instance, partner, wire];
        s.selected = vec!["inst".into(), "partner".into(), "wire".into()];
        let before = s.store.document.clone();

        let slug = s
            .save_as_shared_template("Linked starter", false)
            .expect("saves the selection with its links");
        assert_eq!(
            s.store.document, before,
            "the source drawing is not changed"
        );

        // The file carries no link, no definition and no component tag.
        let file = templates_dir(&project).join(format!("{slug}.rune-canvas.json"));
        let text = std::fs::read_to_string(&file).unwrap();
        for needle in [
            "master-1",
            "style_ref",
            "start_port",
            "end_port",
            "\"component\"",
        ] {
            assert!(!text.contains(needle), "{needle} is not saved: {text}");
        }
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(
            value
                .get("requires")
                .is_none_or(|r| !r.to_string().contains("components")),
            "no components tag: {text}"
        );

        let listed = library(&project).expect("lists");
        assert_eq!(listed.templates[0].blocked, None, "lists as usable");
        assert_eq!(listed.templates[0].elements, 3);
        let loaded = load_shared(&project, &slug).expect("loads");
        assert!(loaded.document.components.is_empty());
        assert!(loaded.document.tokens.is_empty());
        assert!(loaded.document.named_styles.is_empty());
        for element in &loaded.document.elements {
            assert!(element.component.is_none(), "{}", element.id);
            assert!(element.style_ref.is_none(), "{}", element.id);
        }
        let inserted_partner = loaded
            .document
            .elements
            .iter()
            .find(|e| e.label.as_deref() == Some("Partner"))
            .expect("partner saved");
        assert_eq!(
            inserted_partner.style, resolved,
            "the resolved look is kept"
        );

        // It copies to My templates and comes back usable.
        let mine_slug = s
            .copy_shared_template_to_mine(&slug)
            .expect("copies to My templates");
        let mine = crate::app::templates::list_user(&user_dir);
        let copied = mine
            .iter()
            .find(|t| t.slug == mine_slug)
            .expect("listed in mine");
        assert_eq!(copied.elements, 3, "My template keeps its elements");
        crate::stamps::load(&user_dir, &mine_slug).expect("My template loads");

        // Inserting it places plain elements with the resolved look, and remembers it.
        s.selected.clear();
        s.store.document.elements.clear();
        s.store.document.components.clear();
        s.store.document.tokens.clear();
        s.store.document.named_styles.clear();
        s.insert_shared_template(&slug);
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.store.document.elements.len(), 3, "all three placed");
        for element in &s.store.document.elements {
            assert!(element.component.is_none(), "plain element {}", element.id);
            assert!(element.style_ref.is_none(), "plain element {}", element.id);
        }
        let placed_instance = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.label.as_deref() == Some("Instance"))
            .expect("instance placed");
        assert_eq!(placed_instance.style.stroke, "#123456");
        assert_eq!(placed_instance.style.fill, "#abcdef");
        cleanup(&project);
    }

    fn png(side: u32) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(side, side)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn pictures_are_copied_and_a_missing_picture_refuses_the_save() {
        let project = project("pictures");
        let src_dir = project.parent().unwrap().join("src-assets");
        let source = Assets::at(src_dir);
        let added = source.add_bytes(&png(4)).expect("image stored");
        let mut picture = boxed("pic", 0.0, 0.0, "");
        picture.kind = "image".into();
        picture.label = None;
        picture.image = Some(ImageData {
            asset: added.name.clone(),
            natural: added.natural,
            ..ImageData::default()
        });
        let slug =
            save_shared(&project, "With picture", vec![picture], &source, false).expect("saves");
        assert!(
            templates_dir(&project)
                .join(format!("{slug}.assets"))
                .join(&added.name)
                .is_file(),
            "the picture is copied into the project library"
        );

        let mut missing = boxed("gone", 0.0, 0.0, "");
        missing.kind = "image".into();
        missing.label = None;
        missing.image = Some(ImageData {
            asset: format!("sha256-{}.png", "a".repeat(64)),
            natural: [10.0, 10.0],
            ..ImageData::default()
        });
        let err =
            save_shared(&project, "Missing picture", vec![missing], &source, false).unwrap_err();
        assert!(err.contains("unavailable"), "{err}");
        assert!(
            !template_exists(&project, "missing-picture"),
            "nothing was written"
        );
        cleanup(&project);
    }

    #[test]
    fn copies_between_libraries_never_replace_a_mine_template() {
        let project = project("copies");
        let user_dir = project.parent().unwrap().join("mine");
        let source = Assets::untitled();
        let user_slug = crate::stamps::save(
            &user_dir,
            "My starter",
            vec![boxed("a", 0.0, 0.0, "Mine")],
            &source.folders(),
            None,
        )
        .expect("my template saved");

        let shared_slug = copy_user_to_shared(&project, &user_dir, &user_slug, false)
            .expect("copies to the project");
        assert_eq!(shared_slug, "my-starter");
        let refused = copy_user_to_shared(&project, &user_dir, &user_slug, false).unwrap_err();
        assert!(refused.contains("already exists"), "{refused}");

        let first = copy_shared_to_user(&project, &user_dir, &shared_slug).expect("copies back");
        assert_eq!(first, "my-starter-2", "the original mine template stays");
        let second =
            copy_shared_to_user(&project, &user_dir, &shared_slug).expect("copies back again");
        assert_eq!(second, "my-starter-3");
        let mine = crate::app::templates::list_user(&user_dir);
        assert_eq!(mine.len(), 3);
        assert!(
            mine.iter()
                .any(|t| t.slug == "my-starter" && t.name == "My starter")
        );
        cleanup(&project);
    }

    #[test]
    fn oversized_and_unreadable_files_are_skipped_within_bounds() {
        let project = project("bounded");
        let dir = templates_dir(&project);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("huge.rune-canvas.json"),
            vec![b' '; (MAX_SHARED_BYTES + 1) as usize],
        )
        .unwrap();
        std::fs::write(dir.join("junk.rune-canvas.json"), "{not a drawing").unwrap();

        let found = library(&project).expect("lists");
        assert!(found.templates.is_empty());
        assert_eq!(found.skipped, 2);
        let err = load_shared(&project, "huge").unwrap_err();
        assert!(err.contains("exceeds") || err.contains("size"), "{err}");
        cleanup(&project);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_templates_folder_or_file_is_never_followed() {
        let source = Assets::untitled();
        {
            let outside = project("symlink-outside");
            let project = project("symlink-dir");
            save_shared(
                &outside,
                "Outside",
                vec![boxed("a", 0.0, 0.0, "Outside")],
                &source,
                false,
            )
            .unwrap();
            let outside_templates = templates_dir(&outside);
            std::fs::create_dir_all(project.join(".crtalo")).unwrap();
            std::os::unix::fs::symlink(&outside_templates, templates_dir(&project)).unwrap();

            let err = library(&project).unwrap_err();
            assert!(err.contains("not a plain folder"), "{err}");
            assert!(load_shared(&project, "outside").is_err());
            cleanup(&project);
            cleanup(&outside);
        }

        // A symlinked file inside a plain folder is skipped, not read through.
        let project = project("symlink-file");
        save_shared(
            &project,
            "Real",
            vec![boxed("a", 0.0, 0.0, "Real")],
            &source,
            false,
        )
        .unwrap();
        let outside_file = project.parent().unwrap().join("elsewhere.rune-canvas.json");
        std::fs::copy(
            templates_dir(&project).join("real.rune-canvas.json"),
            &outside_file,
        )
        .unwrap();
        std::os::unix::fs::symlink(
            &outside_file,
            templates_dir(&project).join("ghost.rune-canvas.json"),
        )
        .unwrap();
        let found = library(&project).expect("lists");
        assert_eq!(found.templates.len(), 1);
        assert_eq!(found.templates[0].slug, "real");
        assert_eq!(found.skipped, 1);
        assert!(load_shared(&project, "ghost").is_err());
        cleanup(&project);
    }

    #[test]
    fn the_editor_saves_the_selection_and_inserts_fresh_copies() {
        let project = project("editor");
        let mut s = crate::app::tests::state();
        s.file = Some(
            project
                .join(".crtalo")
                .join("drawings")
                .join("demo.rune-canvas.json"),
        );
        let mut child = boxed("b", 200.0, 0.0, "Child");
        child.parent = Some("a".into());
        s.store.document.elements = vec![boxed("a", 0.0, 0.0, "Parent"), child];
        s.selected = vec!["a".into()];

        let slug = s
            .save_as_shared_template("Team starter", false)
            .expect("saves the selection");
        assert_eq!(slug, "team-starter");
        assert_eq!(s.command_palette.shared_templates.len(), 1);
        assert_eq!(
            s.command_palette.shared_project_label.as_deref(),
            Some("Shared · proj")
        );
        let loaded = load_shared(&project, &slug).expect("loads");
        assert_eq!(
            loaded.document.elements.len(),
            1,
            "only the selection, not the whole drawing"
        );

        s.selected = Vec::new();
        s.insert_shared_template(&slug);
        assert_eq!(
            s.store.document.elements.len(),
            3,
            "a fresh copy was placed"
        );
        assert_eq!(s.selected.len(), 1);
        assert_ne!(s.selected[0], "a", "the copy has a fresh id");
        assert!(s.error.is_none(), "{:?}", s.error);
        let recent = &s.command_palette.recent_templates[0];
        assert_eq!(recent.kind, "shared");
        assert_eq!(recent.key, slug, "a successful insert is remembered");
        assert_eq!(recent.name, "Team starter");

        // The whole drawing saves too, parents and all, when nothing is selected
        // but then refuses an overwrite of the taken name.
        let err = s
            .save_as_shared_template("Team starter", false)
            .unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        cleanup(&project);
    }

    #[test]
    fn an_explicit_project_is_checked_and_a_private_folder_refused() {
        let project = project("explicit");
        let mut s = crate::app::tests::state();
        s.set_shared_template_project(Some(project.clone()))
            .expect("a plain project folder");
        assert_eq!(s.shared_project(), Some(project.clone()));
        assert_eq!(
            s.command_palette.shared_project_label.as_deref(),
            Some("Shared · proj")
        );
        s.set_shared_template_project(None).expect("clears");
        assert_eq!(s.shared_project(), None);

        if let Ok(dirs) = crate::paths::try_current() {
            let err = s
                .set_shared_template_project(Some(dirs.data.clone()))
                .unwrap_err();
            assert!(err.contains("private"), "{err}");
        }
        cleanup(&project);
    }

    #[test]
    fn refreshing_forgets_stale_shared_recents_of_this_project_only() {
        use crate::app::command_palette::RecentTemplate;
        let project = project("recentprune");
        let canonical = std::fs::canonicalize(&project).unwrap();
        let source = Assets::untitled();
        save_shared(
            &project,
            "Real",
            vec![boxed("a", 0.0, 0.0, "Real")],
            &source,
            false,
        )
        .expect("real template seeded");
        let mut s = crate::app::tests::state();
        s.file = Some(
            project
                .join(".crtalo")
                .join("drawings")
                .join("demo.rune-canvas.json"),
        );
        s.command_palette.recent_templates = vec![
            RecentTemplate::shared("gone", "Gone", &canonical, "Shared · proj"),
            RecentTemplate::shared("real", "Real", &canonical, "Shared · proj"),
            RecentTemplate::shared(
                "gone",
                "Elsewhere",
                &PathBuf::from("/work/elsewhere"),
                "Shared · elsewhere",
            ),
            RecentTemplate::user("mine", "Mine"),
        ];
        s.refresh_shared_templates();
        let kept: Vec<(&str, &str)> = s
            .command_palette
            .recent_templates
            .iter()
            .map(|e| (e.kind.as_str(), e.key.as_str()))
            .collect();
        assert_eq!(
            kept,
            vec![("shared", "real"), ("shared", "gone"), ("user", "mine")],
            "this project's deleted template is forgotten; another project's is kept"
        );
        assert_eq!(
            s.command_palette.shared_project_resolved.as_deref(),
            Some(canonical.as_path()),
            "the resolved project is cached for the quick starts"
        );
        cleanup(&project);
    }
}
