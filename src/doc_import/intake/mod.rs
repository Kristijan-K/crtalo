//! Intake (F05): accepts one source file, copies it once into a private directory while hashing and
//! counting it, checks that it did not change, and identifies its format from its bytes. After
//! intake, nothing reads the original path again: every later stage uses the private copy through
//! [`SourceBlob`].

pub mod path;
pub mod private;
pub mod sniff;

use super::api::BlobStore;
use super::budget::{Budget, Resource};
use super::types::{BlobId, CancelFlag, Fault, Format, Snapshot, SourceId};
use path::{Authority, identity, open_source};
use private::PrivateDir;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::sync::Arc;

/// The name the private copy is stored under. Fixed, so the source's own name never reaches the disk.
const COPY_NAME: &str = "source.bin";
const CHUNK: usize = 64 * 1024;
/// How much of the copy is read to decide its kind.
const HEAD: usize = 4096;
const TAIL: usize = 1024;

/// The private copy of an accepted source. Owns its directory, so dropping the last handle removes
/// the copy and returns its queued bytes to the budget.
pub struct SourceBlob {
    id: BlobId,
    file: File,
    len: u64,
    budget: Arc<Budget>,
    _dir: Arc<PrivateDir>,
}

impl Drop for SourceBlob {
    fn drop(&mut self) {
        self.budget.release(Resource::Queued, self.len);
    }
}

impl BlobStore for SourceBlob {
    fn len(&self, blob: BlobId) -> Result<u64, Fault> {
        if blob != self.id {
            return Err(Fault::Refused("unknown blob".into()));
        }
        Ok(self.len)
    }

    fn read_at(&self, blob: BlobId, offset: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        if blob != self.id {
            return Err(Fault::Refused("unknown blob".into()));
        }
        read_at(&self.file, offset, buf).map_err(|e| Fault::Io(e.to_string()))
    }
}

#[cfg(unix)]
fn read_at(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(not(unix))]
fn read_at(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

/// The result of intake: the snapshot the rest of the pipeline works from, and its blob.
pub struct Acquired {
    pub snapshot: Snapshot,
    pub blob: Arc<SourceBlob>,
}

/// Accepts one source. See the module docs. `hook` is called after each copied chunk with the bytes
/// copied so far; production passes a no-op, tests use it to change the file mid-copy.
pub fn acquire(
    authority: &Authority,
    dir: &Arc<PrivateDir>,
    budget: &Arc<Budget>,
    id: BlobId,
    cancel: &CancelFlag,
) -> Result<Acquired, Fault> {
    acquire_with(authority, dir, budget, id, cancel, &mut |_| {})
}

pub(crate) fn acquire_with(
    authority: &Authority,
    dir: &Arc<PrivateDir>,
    budget: &Arc<Budget>,
    id: BlobId,
    cancel: &CancelFlag,
    hook: &mut dyn FnMut(u64),
) -> Result<Acquired, Fault> {
    if cancel.is_set() {
        return Err(Fault::Cancelled);
    }
    let (source, checked) = open_source(authority)?;
    let before = source.metadata().map_err(|e| Fault::Io(e.to_string()))?;
    if !before.is_file() {
        return Err(Fault::Refused("only regular files can be imported".into()));
    }
    let max = budget.limits().snapshot_file;
    if before.len() > max {
        return Err(Fault::Budget(format!(
            "the file is larger than the limit of {max} bytes"
        )));
    }
    let who = identity(&before);

    // Reserve the snapshot's queued bytes before copying anything: a full queue refuses before
    // reading more, and every failure releases the reservation and removes the private copy.
    let reserved = before.len();
    budget.charge(Resource::Queued, reserved)?;
    let outcome = (|| -> Result<([u8; 32], u64, String, Format), Fault> {
        let mut out = dir.create_file(COPY_NAME)?;
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let mut chunk = vec![0u8; CHUNK];
        let mut reader = &source;
        loop {
            if cancel.is_set() {
                return Err(Fault::Cancelled);
            }
            let read = reader
                .read(&mut chunk)
                .map_err(|e| Fault::Io(e.to_string()))?;
            if read == 0 {
                break;
            }
            total += read as u64;
            // Growth past the checked length is a changed source. Stop before charging or
            // writing bytes the snapshot would not have described.
            if total > before.len() {
                return Err(Fault::Stale(
                    "the source changed while it was being copied; select it again".into(),
                ));
            }
            if total > max {
                return Err(Fault::Budget(format!(
                    "the file grew past the limit of {max} bytes while it was copied"
                )));
            }
            hasher.update(&chunk[..read]);
            out.write_all(&chunk[..read])
                .map_err(|e| Fault::Io(e.to_string()))?;
            hook(total);
        }
        out.sync_all().map_err(|e| Fault::Io(e.to_string()))?;
        drop(out);

        // The bytes we hashed must be the bytes the path named when it was opened: the same
        // length, the same modification time, the same file, and the path still names it. A
        // grown or rewritten source is refused rather than copied as whatever it became.
        let after = source.metadata().map_err(|e| Fault::Io(e.to_string()))?;
        let relinked = std::fs::symlink_metadata(&checked)
            .map(|m| m.file_type().is_symlink() || identity(&m) != who)
            .unwrap_or(true);
        let rewritten = matches!(
            (before.modified(), after.modified()),
            (Ok(a), Ok(b)) if a != b
        );
        if total != before.len()
            || after.len() != before.len()
            || rewritten
            || identity(&after) != who
            || relinked
        {
            return Err(Fault::Stale(
                "the source changed while it was being copied; select it again".into(),
            ));
        }

        let copy = dir.open_file(COPY_NAME)?;
        let head = read_prefix(&copy, HEAD, 0)?;
        let tail_start = total.saturating_sub(TAIL as u64);
        let tail = read_prefix(&copy, TAIL, tail_start)?;
        let name = display_name(&checked);
        let extension = checked
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_owned();
        let kind = sniff::check_kind(&extension, sniff::magic(&head), &tail)?;
        let digest: [u8; 32] = hasher.finalize().into();
        Ok((digest, total, name, kind))
    })();
    let (digest, total, name, kind) = match outcome {
        Ok(done) => done,
        Err(fault) => {
            let _ = dir.remove_file(COPY_NAME);
            budget.release(Resource::Queued, reserved);
            return Err(fault);
        }
    };
    let copy = match dir.open_file(COPY_NAME) {
        Ok(copy) => copy,
        Err(fault) => {
            let _ = dir.remove_file(COPY_NAME);
            budget.release(Resource::Queued, reserved);
            return Err(fault);
        }
    };
    let snapshot = Snapshot {
        id: SourceId(digest),
        name,
        kind,
        size: total,
        blob: id,
    };
    Ok(Acquired {
        snapshot,
        blob: Arc::new(SourceBlob {
            id,
            file: copy,
            len: total,
            budget: Arc::clone(budget),
            _dir: Arc::clone(dir),
        }),
    })
}

fn read_prefix(file: &File, max: usize, offset: u64) -> Result<Vec<u8>, Fault> {
    let mut buf = vec![0u8; max];
    let mut filled = 0;
    while filled < max {
        let read = read_at(file, offset + filled as u64, &mut buf[filled..])
            .map_err(|e| Fault::Io(e.to_string()))?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    buf.truncate(filled);
    Ok(buf)
}

/// The file's display name: its last component, without control characters, at most 255 bytes.
fn display_name(path: &std::path::Path) -> String {
    let raw = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut name: String = raw.chars().filter(|c| !c.is_control()).collect();
    while name.len() > 255 {
        name.pop();
    }
    name
}

#[cfg(test)]
mod tests;
