//! Drawings kept in the project a chat works in: `<folder>/.crtalo/drawings`, with exports in
//! `export/`. The service's own bookkeeping stays in the job folder; see `headless.rs`.
use crate::{styles, templates};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

/// Where a drawing's editable file and exports live, recorded as `location.json` in its job folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Location {
    pub folder: PathBuf,
    pub name: String,
    /// The slug of a style board (docs/next/styles.md). The folder is the style's folder, the editable file its
    /// board and the exports its `export` folder: the project folders do not apply. Older records have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// The slug of a template board. The folder is the template's folder, the editable file its board and the
    /// exports its `export` folder: the project folders do not apply. Older records have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

impl Location {
    /// `<folder>/.crtalo/drawings`; for a style or template board, its own folder that holds its board.
    pub fn drawings(&self) -> PathBuf {
        if self.style.is_some() || self.template.is_some() {
            self.folder.clone()
        } else {
            self.folder.join(".crtalo").join("drawings")
        }
    }

    /// Where every export of this drawing is written.
    pub fn exports(&self) -> PathBuf {
        if let Some(slug) = &self.style {
            styles::exports_of(slug)
        } else if let Some(slug) = &self.template {
            templates::exports_of(slug)
        } else {
            self.drawings().join("export")
        }
    }

    /// The editable file, `<drawings>/<name>.rune-canvas.json`; for a style or template, its board file.
    pub fn document(&self) -> PathBuf {
        if let Some(slug) = &self.style {
            styles::board_file(slug)
        } else if let Some(slug) = &self.template {
            templates::board_file(slug)
        } else {
            self.drawings()
                .join(format!("{}.rune-canvas.json", self.name))
        }
    }

    /// The path below the folder, joined with '/', or None when it is not inside the folder. A style or
    /// template board has no project-relative path.
    pub fn relative(&self, path: &Path) -> Option<String> {
        if self.style.is_some() || self.template.is_some() {
            return None;
        }
        let rest = path.strip_prefix(&self.folder).ok()?;
        let mut parts = Vec::new();
        for component in rest.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_str()?.to_owned()),
                _ => return None,
            }
        }
        (!parts.is_empty()).then(|| parts.join("/"))
    }
}

/// The file in a job folder that records its location.
pub const LOCATION_FILE: &str = "location.json";

const REFUSED_FOLDER: &str = "folder must be an absolute path to an existing folder";

/// Checks a folder an MCP chat named and returns its canonical path. Nothing is written here.
pub fn check_folder(folder: &str, private: &[PathBuf]) -> Result<PathBuf, String> {
    let path = Path::new(folder);
    if !path.is_absolute() {
        return Err(REFUSED_FOLDER.into());
    }
    let canonical = fs::canonicalize(path).map_err(|_| {
        if path.is_absolute() {
            format!(
                "folder {} does not exist or is not a folder: create it first (mkdir -p) or pass an existing folder",
                path.display()
            )
        } else {
            REFUSED_FOLDER.to_string()
        }
    })?;
    if !fs::metadata(&canonical).is_ok_and(|m| m.is_dir()) {
        return Err(format!(
            "folder {} is not a folder: pass an existing folder",
            path.display()
        ));
    }
    if canonical.parent().is_none() {
        return Err("folder cannot be the filesystem root".into());
    }
    if canonical
        .components()
        .any(|c| matches!(c, Component::Normal(name) if name.to_string_lossy().starts_with('.')))
    {
        return Err("folder cannot be inside a hidden folder (a name starting with '.')".into());
    }
    for private_folder in private {
        let private_folder =
            fs::canonicalize(private_folder).unwrap_or_else(|_| private_folder.clone());
        if canonical.starts_with(&private_folder) {
            return Err("folder cannot be inside Crtalo's own private folders".into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::metadata(&canonical).map_err(|e| e.to_string())?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err("folder must belong to the account that runs Crtalo".into());
        }
    }
    Ok(canonical)
}

/// A real directory, not a symlink. A missing path is reported as missing.
fn require_plain_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(()),
        Ok(_) => Err(format!(
            "{} is not a plain folder; nothing was written",
            path.display()
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Err(format!("{} is missing", path.display()))
        }
        Err(e) => Err(format!("Cannot check {}: {e}", path.display())),
    }
}

/// Makes `.crtalo`, `.crtalo/drawings` and `.crtalo/drawings/export` one level at a time. Each
/// step is checked before the next, so a symlink is never followed.
pub fn prepare(folder: &Path) -> Result<(), String> {
    for relative in [".crtalo", ".crtalo/drawings", ".crtalo/drawings/export"] {
        let path = folder.join(relative);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("Cannot create {}: {e}", path.display())),
        }
        require_plain_dir(&path)?;
    }
    Ok(())
}

/// Whether a drawing name is safe to use as a file name: [a-z0-9-], 1 to 64 characters.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Checks, on each use, that the project folders are still real directories and the name is safe.
pub fn verify(location: &Location) -> Result<(), String> {
    if let Some(slug) = &location.style {
        return verify_style(location, slug);
    }
    if let Some(slug) = &location.template {
        return verify_template(location, slug);
    }
    if !valid_name(&location.name) {
        return Err("The drawing's recorded name is not a valid file name".into());
    }
    require_plain_dir(&location.folder.join(".crtalo"))?;
    require_plain_dir(&location.drawings())?;
    match fs::symlink_metadata(location.exports()) {
        Ok(_) => require_plain_dir(&location.exports())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot check the export folder: {e}")),
    }
    Ok(())
}

/// A style board's location: its folder is the style's folder (the one the styles store makes and checks), and its
/// board and exports are read through the styles store, which refuses symlinks.
fn verify_style(location: &Location, slug: &str) -> Result<(), String> {
    if location.name != slug || location.folder != styles::folder_of(slug) {
        return Err("The style board's recorded place does not match its style".into());
    }
    styles::board_path(slug)?;
    match fs::symlink_metadata(location.exports()) {
        Ok(_) => require_plain_dir(&location.exports())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot check the export folder: {e}")),
    }
    Ok(())
}

/// A template board's location: its folder is the template's folder (the one the templates store makes and checks),
/// and its board and exports are read through the templates store, which refuses symlinks.
fn verify_template(location: &Location, slug: &str) -> Result<(), String> {
    if location.name != slug || location.folder != templates::folder_of(slug) {
        return Err("The template board's recorded place does not match its template".into());
    }
    templates::board_path(slug)?;
    match fs::symlink_metadata(location.exports()) {
        Ok(_) => require_plain_dir(&location.exports())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot check the export folder: {e}")),
    }
    Ok(())
}

/// A file name from a title: lowercase ASCII letters and digits, runs of anything else as '-'.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut dash = true;
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.truncate(48);
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "drawing".into()
    } else {
        trimmed.to_owned()
    }
}

fn is_taken(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// The first free name from the title: `fox`, `fox-2`, `fox-3`, and so on. A dangling symlink
/// counts as taken.
pub fn claim_name(drawings: &Path, title: &str) -> String {
    let base = slug(title);
    let mut n = 1u32;
    loop {
        let name = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        let document = drawings.join(format!("{name}.rune-canvas.json"));
        let assets = drawings.join(format!("{name}.assets"));
        if !is_taken(&document) && !is_taken(&assets) {
            return name;
        }
        n += 1;
    }
}

/// Reads the location of a job folder. None when it has none.
pub fn read(dir: &Path) -> Result<Option<Location>, String> {
    let Some(bytes) = crate::persistence::read_regular_bounded(&dir.join(LOCATION_FILE), 8192)?
    else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| format!("location.json is not valid: {e}"))
}

/// Writes the location of a job folder.
pub fn write(dir: &Path, location: &Location) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(location).map_err(|e| e.to_string())?;
    crate::persistence::atomic_write(&dir.join(LOCATION_FILE), &bytes)
}

/// The first unused `<name>-<label>-<nnn>.<extension>` in the exports folder. The label is cleaned
/// as export names always were: a-z, 0-9 kept, A-Z lowercased, '-', '_' and ' ' as '-', others
/// dropped, at most 32 characters.
pub fn export_file(exports: &Path, name: &str, label: &str, extension: &str) -> PathBuf {
    let mut clean: String = label
        .chars()
        .filter_map(|c| match c {
            'a'..='z' | '0'..='9' => Some(c),
            'A'..='Z' => Some(c.to_ascii_lowercase()),
            '-' | '_' | ' ' => Some('-'),
            _ => None,
        })
        .take(32)
        .collect();
    if clean.is_empty() {
        clean = "drawing".into();
    }
    let mut n = 1u32;
    loop {
        let path = exports.join(format!("{name}-{clean}-{n:03}.{extension}"));
        if !is_taken(&path) {
            return path;
        }
        n += 1;
    }
}

/// Whether a file in the exports folder is an export of the named drawing.
pub fn is_export_name(name: &str, file: &str) -> bool {
    if file.contains('/') || file.contains('\\') {
        return false;
    }
    let Some(rest) = file.strip_prefix(name).and_then(|r| r.strip_prefix('-')) else {
        return false;
    };
    let Some((rest, extension)) = rest.rsplit_once('.') else {
        return false;
    };
    if !matches!(extension, "png" | "svg" | "pdf" | "mp4" | "gif") {
        return false;
    }
    let Some((label, number)) = rest.rsplit_once('-') else {
        return false;
    };
    number.len() >= 3
        && number.bytes().all(|b| b.is_ascii_digit())
        && !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether a file name is a plain drawing file name, `<stem>.rune-canvas.json`.
pub fn valid_file(file: &str) -> bool {
    let Some(stem) = file.strip_suffix(".rune-canvas.json") else {
        return false;
    };
    !stem.is_empty()
        && !file.contains('/')
        && !file.contains('\\')
        && !file.contains("..")
        && !file.starts_with('.')
        && file.len() <= 255
}

/// Where test folders go: the first visible base (see test_folders). A project folder may not have a hidden
/// name part, so a hidden manifest dir or TMPDIR would refuse every test folder.
#[cfg(test)]
pub(crate) fn test_base() -> PathBuf {
    crate::test_folders::visible_base()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = test_base().join(format!(
            "crtalo-project-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn slug_keeps_ascii_letters_and_digits_and_dashes_the_rest() {
        assert_eq!(slug("Fox & Dog!"), "fox-dog");
        assert_eq!(slug("A-B_C  d"), "a-b-c-d");
        assert_eq!(slug("  --  "), "drawing");
        assert_eq!(slug(""), "drawing");
        assert_eq!(slug("Ünïcode"), "n-code");
        assert_eq!(slug(&"a".repeat(60)).len(), 48);
        let cut = slug(&format!("{}-b", "a".repeat(47)));
        assert_eq!(
            cut,
            "a".repeat(47),
            "a trailing dash after the cut is trimmed"
        );
    }

    #[test]
    fn claim_name_takes_the_first_free_name() {
        let dir = scratch("claim");
        assert_eq!(claim_name(&dir, "Fox"), "fox");
        fs::write(dir.join("fox.rune-canvas.json"), b"{}").unwrap();
        assert_eq!(claim_name(&dir, "Fox"), "fox-2");
        fs::create_dir(dir.join("fox-2.assets")).unwrap();
        assert_eq!(claim_name(&dir, "Fox"), "fox-3");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("missing"), dir.join("fox-3.rune-canvas.json"))
                .unwrap();
            assert_eq!(
                claim_name(&dir, "Fox"),
                "fox-4",
                "a dangling symlink is taken"
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_file_numbers_from_001_and_never_reuses_a_name() {
        let dir = scratch("exports");
        let first = export_file(&dir, "fox", "Drawing", "png");
        assert_eq!(first.file_name().unwrap(), "fox-drawing-001.png");
        fs::write(&first, b"one").unwrap();
        let second = export_file(&dir, "fox", "drawing", "png");
        assert_eq!(second.file_name().unwrap(), "fox-drawing-002.png");
        assert_eq!(
            export_file(&dir, "fox", "Page 1!", "pdf")
                .file_name()
                .unwrap(),
            "fox-page-1-001.pdf"
        );
        assert_eq!(
            export_file(&dir, "fox", "", "gif").file_name().unwrap(),
            "fox-drawing-001.gif"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn is_export_name_accepts_only_this_drawings_exports() {
        assert!(is_export_name("fox", "fox-drawing-001.png"));
        assert!(is_export_name("fox", "fox-scene-s1-1000.mp4"));
        assert!(is_export_name("fox", "fox-drawing-002.gif"));
        assert!(!is_export_name("fox", "fox-drawing-01.png"));
        assert!(!is_export_name("fox", "fox-drawing-001.exe"));
        assert!(!is_export_name("fox", "fox--001.png"));
        assert!(!is_export_name("fox", "fox-Drawing-001.png"));
        assert!(!is_export_name("fox", "fox-a/b-001.png"));
        assert!(!is_export_name("fox", "fox-a\\b-001.png"));
        assert!(!is_export_name("fox", "bar-drawing-001.png"));
        assert!(!is_export_name("fox", "fox-a.b-001.png"));
    }

    #[test]
    fn valid_file_is_a_plain_drawing_file_name() {
        assert!(valid_file("fox.rune-canvas.json"));
        assert!(valid_file("plan-2.rune-canvas.json"));
        assert!(!valid_file(".rune-canvas.json"));
        assert!(!valid_file(".fox.rune-canvas.json"));
        assert!(!valid_file("../fox.rune-canvas.json"));
        assert!(!valid_file("a/b.rune-canvas.json"));
        assert!(!valid_file("a\\b.rune-canvas.json"));
        assert!(!valid_file("a..b.rune-canvas.json"));
        assert!(!valid_file("fox.json"));
        assert!(!valid_file(&format!(
            "{}.rune-canvas.json",
            "a".repeat(250)
        )));
    }

    #[test]
    fn check_folder_refuses_bad_folders_and_accepts_a_plain_one() {
        let root = scratch("check");
        let project = root.join("project");
        fs::create_dir(&project).unwrap();
        assert!(check_folder(project.to_str().unwrap(), &[]).is_ok());
        assert!(check_folder("relative/folder", &[]).is_err());
        assert!(check_folder(root.join("missing").to_str().unwrap(), &[]).is_err());
        let file = root.join("plain.txt");
        fs::write(&file, b"x").unwrap();
        assert!(check_folder(file.to_str().unwrap(), &[]).is_err());
        let hidden = root.join(".hidden").join("proj");
        fs::create_dir_all(&hidden).unwrap();
        let refused = check_folder(hidden.to_str().unwrap(), &[]).unwrap_err();
        assert!(refused.contains("hidden"), "{refused}");
        let private = root.join("private");
        let inside = private.join("proj");
        fs::create_dir_all(&inside).unwrap();
        let refused =
            check_folder(inside.to_str().unwrap(), std::slice::from_ref(&private)).unwrap_err();
        assert!(refused.contains("private"), "{refused}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn prepare_creates_the_folders_and_refuses_a_symlinked_one_without_writing_through_it() {
        let root = scratch("prepare");
        let project = root.join("project");
        fs::create_dir(&project).unwrap();
        prepare(&project).unwrap();
        assert!(project.join(".crtalo/drawings/export").is_dir());
        #[cfg(unix)]
        {
            let target = root.join("target");
            fs::create_dir(&target).unwrap();
            let other = root.join("other");
            fs::create_dir(&other).unwrap();
            std::os::unix::fs::symlink(&target, other.join(".crtalo")).unwrap();
            assert!(prepare(&other).is_err());
            assert_eq!(
                fs::read_dir(&target).unwrap().count(),
                0,
                "nothing written through the link"
            );
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn verify_checks_names_and_the_folders_it_relies_on() {
        let root = scratch("verify");
        prepare(&root).unwrap();
        let good = Location {
            folder: root.clone(),
            name: "fox".into(),
            style: None,
            template: None,
        };
        assert!(verify(&good).is_ok());
        let bad_name = Location {
            folder: root.clone(),
            name: "Fox".into(),
            style: None,
            template: None,
        };
        assert!(verify(&bad_name).is_err());
        let empty = Location {
            folder: root.clone(),
            name: String::new(),
            style: None,
            template: None,
        };
        assert!(verify(&empty).is_err());
        fs::remove_dir_all(root.join(".crtalo/drawings/export")).unwrap();
        assert!(verify(&good).is_ok(), "exports are optional");
        fs::remove_dir_all(root.join(".crtalo")).unwrap();
        assert!(verify(&good).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_location_without_a_style_still_loads_and_a_style_board_round_trips() {
        let dir = scratch("old-location");
        // A location.json written before styles has no style field and loads as a project drawing.
        let old = format!(
            "{{\"folder\": {:?}, \"name\": \"fox\"}}",
            dir.join("proj").to_string_lossy()
        );
        fs::write(dir.join(LOCATION_FILE), old).unwrap();
        let loaded = read(&dir).unwrap().unwrap();
        assert_eq!(loaded.style, None);
        assert_eq!(
            loaded.document(),
            dir.join("proj/.crtalo/drawings/fox.rune-canvas.json")
        );
        let board = Location {
            folder: dir.join("styles/ink"),
            name: "ink".into(),
            style: Some("ink".into()),
            template: None,
        };
        write(&dir, &board).unwrap();
        let text = fs::read_to_string(dir.join(LOCATION_FILE)).unwrap();
        assert!(text.contains("\"style\": \"ink\""), "{text}");
        assert_eq!(read(&dir).unwrap(), Some(board.clone()));
        assert_eq!(board.relative(&board.exports().join("a.png")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn location_round_trips_and_a_bad_file_is_an_error() {
        let dir = scratch("location");
        assert_eq!(read(&dir).unwrap(), None);
        let location = Location {
            folder: dir.join("proj"),
            name: "fox".into(),
            style: None,
            template: None,
        };
        write(&dir, &location).unwrap();
        assert_eq!(read(&dir).unwrap(), Some(location.clone()));
        assert_eq!(
            location
                .relative(&location.exports().join("a.png"))
                .as_deref(),
            Some(".crtalo/drawings/export/a.png")
        );
        assert_eq!(location.relative(&dir.join("elsewhere")), None);
        fs::write(dir.join(LOCATION_FILE), b"not json").unwrap();
        assert!(read(&dir).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
