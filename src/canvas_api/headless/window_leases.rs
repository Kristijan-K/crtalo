//! Workspace leases as an open window sees them (docs/next/script-workspaces.md section 3.2, "visible in an open
//! window"). The window and the service are separate processes that share only files, so the lease records are the
//! link: a drawing's job folder keeps its workspaces' leases in `workspaces/`, and the window reads them there.
//!
//! - `folders_of`: the job folders whose editable file is the window's file. Usually one: a drawing the service made
//!   keeps its file in its own folder. A drawing kept in a project has its file elsewhere, so every folder is checked.
//! - `held_in`: the leases that hold an area of the drawing now (they lock, the person has not released them, and
//!   they have not expired). The window shows these and refuses edits in them.
//! - `release_in`: the person's Release. It sets `released` on the lease under the drawing file's lock, the lock the
//!   service takes for every write of a lease, so the two writes never interleave. The workspace's next call and its
//!   commit are then refused (workspace.rs `released_message`), and its area is free again.
//!
//! The window reads the default job folder (`paths::jobs_dir`), which is where the service keeps drawings unless it
//! was started with `--data-dir`; a service started that way is not seen from a window.
use super::persistence::document_path;
use super::workspace::{LEASE_LIMIT, lease_path, list_leases, now, read_lease, write_json};
use crate::claims::Area;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The lease a window shows: who holds the area, and until when.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowLease {
    /// The workspace's full id, as `crtalo.workspace.begin` answered it.
    pub workspace: String,
    /// The area, as the claims model describes it (a region, a scene, selected elements or the whole drawing).
    pub area: Area,
    /// What the area is, in words (`region 0,0 800x600`), as refusals describe it.
    pub describe: String,
    /// Unix seconds when the lease expires unless the workspace is used again.
    pub expires_at: u64,
}

impl WindowLease {
    /// The workspace's short name in the window: the first eight hex digits of its own id.
    pub fn short_id(&self) -> String {
        short_id(&self.workspace)
    }

    /// The claim's label in the window: the holder and what it covers.
    pub fn label(&self) -> String {
        format!("workspace {} ({})", self.short_id(), self.describe)
    }
}

/// The short name of a workspace id, `<drawing>-<12 hex>`: the first eight of the last twelve hex digits.
pub fn short_id(workspace: &str) -> String {
    let tail = workspace.rsplit('-').next().unwrap_or(workspace);
    tail.chars().take(8).collect()
}

/// Unix seconds now (the same clock the service uses for lease expiry).
pub fn unix_now() -> u64 {
    now()
}

/// The job folders in `root` whose editable file is `document`. Each folder is named by a drawing id. A drawing
/// the service keeps in its own folder is found without a scan; a drawing kept in a project has its file elsewhere,
/// so every folder is then checked. The window asks again only now and then, on the UI thread.
pub fn folders_of(root: &Path, document: &Path) -> Vec<PathBuf> {
    let target = std::fs::canonicalize(document).unwrap_or_else(|_| document.to_path_buf());
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let is_for_target = |folder: &Path| {
        let file = document_path(folder);
        std::fs::canonicalize(&file).unwrap_or(file) == target
    };
    let own = target
        .parent()
        .map(Path::to_path_buf)
        .filter(|folder| folder.parent() == Some(root.as_path()) && is_drawing_folder(folder));
    if let Some(folder) = own
        && is_for_target(&folder)
    {
        return vec![folder];
    }
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|folder| is_drawing_folder(folder) && is_for_target(folder))
        .collect()
}

/// Whether a path is a drawing's job folder: a folder named by a 32-digit hex drawing id.
fn is_drawing_folder(folder: &Path) -> bool {
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()) && folder.is_dir()
}

/// The leases that hold an area of the drawing in `folders` at `now`, oldest first.
pub fn held_in(folders: &[PathBuf], now: u64) -> Vec<WindowLease> {
    let mut held: Vec<WindowLease> = folders
        .iter()
        .flat_map(|folder| list_leases(folder))
        .filter(|lease| lease.holds() && lease.expires_at > now)
        .map(|lease| WindowLease {
            describe: lease.area.describe(),
            area: lease.area.area(),
            expires_at: lease.expires_at,
            workspace: lease.workspace,
        })
        .collect();
    held.sort_by(|a, b| a.workspace.cmp(&b.workspace));
    held
}

/// What `crtalo.open_in_editor` says about a drawing's workspace leases: the leases a window will show and honour,
/// and a warning that names them. None when no lease holds the drawing now.
pub fn editor_notice(root: &Path, document: &Path) -> Option<Value> {
    let held = held_in(&folders_of(root, document), unix_now());
    if held.is_empty() {
        return None;
    }
    let names: Vec<String> = held.iter().map(WindowLease::label).collect();
    Some(json!({
        "workspaces": held
            .iter()
            .map(|l| json!({"workspace": l.workspace, "scope": l.describe, "expires_at": l.expires_at}))
            .collect::<Vec<_>>(),
        "warnings": [{
            "code": "workspace_leases",
            "say": format!(
                "The drawing has {} active workspace lease(s): {}. The window shows them and refuses edits in those areas until the workspace commits, is discarded or expires, or the person releases the lease in the window.",
                names.len(),
                names.join("; ")
            ),
        }],
    }))
}

/// The person's Release of one workspace's lease, in `folders`. Refused when no such lease is open, or it has
/// expired. Releasing an already released lease changes nothing.
pub fn release_in(folders: &[PathBuf], workspace: &str, now: u64) -> Result<(), String> {
    for folder in folders {
        // The same lock the service takes around every write of a drawing's leases.
        let _file = crate::persistence::lock_document(&document_path(folder))?;
        let Ok(mut lease) = read_lease(folder, workspace) else {
            continue;
        };
        if lease.expires_at <= now {
            return Err(format!(
                "Workspace {workspace} expired before it was released, so it holds nothing."
            ));
        }
        if lease.released {
            return Ok(());
        }
        lease.released = true;
        write_json(&lease_path(folder, workspace), &lease, LEASE_LIMIT)?;
        return Ok(());
    }
    Err(format!(
        "No open workspace {workspace} on this drawing: it expired, was committed or was discarded."
    ))
}
