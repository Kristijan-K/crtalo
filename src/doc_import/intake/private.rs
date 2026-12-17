//! A private directory an import owns: created owner-only, never shared, removed on drop. Only
//! names this module creates are ever touched, and a link at the directory's place is refused.

use super::super::types::Fault;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Largest name a private file may have. Names are chosen by the import, never by a source.
const MAX_NAME: usize = 64;

pub struct PrivateDir {
    path: PathBuf,
}

impl PrivateDir {
    /// Creates `<base>/<label>-<random>` as an owner-only directory. `base` must be a real directory.
    pub fn create_under(base: &Path, label: &str) -> Result<PrivateDir, Fault> {
        let meta = fs::symlink_metadata(base)
            .map_err(|e| Fault::Io(format!("stage folder unavailable: {e}")))?;
        if !meta.is_dir() {
            return Err(Fault::Refused(
                "the stage folder is not a plain folder".into(),
            ));
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || label.is_empty() {
            return Err(Fault::Internal("private directory label".into()));
        }
        let path = base.join(format!("{label}-{}", uuid::Uuid::new_v4().simple()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&path)
            .map_err(|e| Fault::Io(format!("cannot create a private folder: {e}")))?;
        Ok(PrivateDir { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Creates a new private file. Fails rather than overwriting, whatever is already there.
    pub fn create_file(&self, name: &str) -> Result<File, Fault> {
        let path = self.child(name)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc_nofollow());
        }
        options
            .open(&path)
            .map_err(|e| Fault::Io(format!("cannot write a private file: {e}")))
    }

    /// Opens a private file read-only, refusing links.
    pub fn open_file(&self, name: &str) -> Result<File, Fault> {
        let path = self.child(name)?;
        let meta = fs::symlink_metadata(&path).map_err(|e| Fault::Io(e.to_string()))?;
        if !meta.is_file() {
            return Err(Fault::Refused(
                "a private entry is not a regular file".into(),
            ));
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc_nofollow());
        }
        options.open(&path).map_err(|e| Fault::Io(e.to_string()))
    }

    /// Removes a private file this directory created, if it is still there.
    pub(crate) fn remove_file(&self, name: &str) -> Result<(), Fault> {
        let path = self.child(name)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Fault::Io(e.to_string())),
        }
    }

    /// Reads a whole private file, at most `max` bytes. Used for small staged records only.
    pub fn read_bounded(&self, name: &str, max: u64) -> Result<Vec<u8>, Fault> {
        let mut file = self.open_file(name)?;
        let len = file
            .seek(SeekFrom::End(0))
            .map_err(|e| Fault::Io(e.to_string()))?;
        if len > max {
            return Err(Fault::Budget(format!("private record exceeds {max} bytes")));
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|e| Fault::Io(e.to_string()))?;
        let mut bytes = Vec::with_capacity(len as usize);
        file.take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| Fault::Io(e.to_string()))?;
        Ok(bytes)
    }

    fn child(&self, name: &str) -> Result<PathBuf, Fault> {
        let plain = !name.is_empty()
            && name.len() <= MAX_NAME
            && name != "."
            && name != ".."
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !plain {
            return Err(Fault::Internal("private file name".into()));
        }
        Ok(self.path.join(name))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        // Only a real directory is removed; a link at this place is left alone.
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
        {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(unix)]
fn libc_nofollow() -> i32 {
    libc::O_NOFOLLOW
}

#[cfg(not(unix))]
fn libc_nofollow() -> i32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(name: &str) -> PathBuf {
        let root = crate::test_folders::visible_root(&format!("doc-import-{name}"));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn private_files_are_created_once_and_removed_with_the_directory() {
        let dir = PrivateDir::create_under(&base("private"), "job").unwrap();
        let path = dir.path().to_path_buf();
        {
            let mut file = dir.create_file("source.bin").unwrap();
            use std::io::Write;
            file.write_all(b"abc").unwrap();
        }
        assert!(dir.create_file("source.bin").is_err(), "must not overwrite");
        assert_eq!(dir.read_bounded("source.bin", 10).unwrap(), b"abc");
        assert!(dir.read_bounded("source.bin", 2).is_err(), "bounded read");
        drop(dir);
        assert!(!path.exists(), "the private folder is removed on drop");
    }

    #[test]
    fn names_outside_the_import_are_refused() {
        let dir = PrivateDir::create_under(&base("names"), "job").unwrap();
        for bad in ["../escape", "a/b", "", "..", "x y", &"n".repeat(65)] {
            assert!(dir.create_file(bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_at_the_stage_folder_is_refused() {
        let root = base("linked-stage");
        let real = root.join("real");
        fs::create_dir_all(&real).unwrap();
        let link = root.join("link");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(PrivateDir::create_under(&link, "job").is_err());
    }
}
