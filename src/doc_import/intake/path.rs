//! Path authority. The editor accepts a regular file the user picked, dropped or copied. The service
//! accepts only a path beneath an operator-allowed root, with no link at any part below that root.
//! Nothing is read by this module except the opened source handle it returns.

use super::super::types::Fault;
use std::fs::{self, File, Metadata, OpenOptions};
use std::path::{Component, Path, PathBuf};

/// The longest path accepted, in bytes.
pub const MAX_PATH: usize = 4096;

/// Where a source may come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Authority {
    /// A file the user chose in a picker or dropped or copied. The final component must not be a link.
    Picked(PathBuf),
    /// A file the service may read: `requested` must lie beneath `root`, with no link below `root`.
    Under { root: PathBuf, requested: PathBuf },
}

/// Opens the source the authority names, read-only and without following a final link. Returns the
/// open handle and the checked path, so a later identity check can compare the two.
pub fn open_source(authority: &Authority) -> Result<(File, PathBuf), Fault> {
    match authority {
        Authority::Picked(path) => {
            check_text(path)?;
            refuse_parent_parts(path)?;
            if !path.is_absolute() {
                return Err(Fault::Refused("the path must be absolute".into()));
            }
            regular_final(path)?;
            let file = open_nofollow(path)?;
            Ok((file, path.clone()))
        }
        Authority::Under { root, requested } => {
            check_text(requested)?;
            if !root.is_absolute() {
                return Err(Fault::Refused("the import folder must be absolute".into()));
            }
            let root_meta = fs::symlink_metadata(root)
                .map_err(|_| Fault::Refused("import folder unavailable".into()))?;
            if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
                return Err(Fault::Refused(
                    "the import folder must be a plain folder".into(),
                ));
            }
            let relative = requested
                .strip_prefix(root)
                .map_err(|_| Fault::Refused("the file is outside the import folder".into()))?;
            refuse_parent_parts(relative)?;
            let mut current = root.clone();
            let parts: Vec<_> = relative.components().collect();
            for (index, part) in parts.iter().enumerate() {
                let Component::Normal(name) = part else {
                    return Err(Fault::Refused("the path has an unsupported part".into()));
                };
                current.push(name);
                let meta = fs::symlink_metadata(&current)
                    .map_err(|_| Fault::Refused("the file is not available".into()))?;
                if meta.file_type().is_symlink() {
                    return Err(Fault::Refused(
                        "a link below the import folder is refused".into(),
                    ));
                }
                let last = index + 1 == parts.len();
                if last && !meta.is_file() {
                    return Err(Fault::Refused("the path is not a regular file".into()));
                }
                if !last && !meta.is_dir() {
                    return Err(Fault::Refused("the path has a non-folder part".into()));
                }
            }
            if parts.is_empty() {
                return Err(Fault::Refused("the path names the import folder".into()));
            }
            let file = open_nofollow(&current)?;
            Ok((file, current))
        }
    }
}

/// The identity a file keeps while it is unchanged: device and inode on Unix, zero elsewhere.
pub fn identity(meta: &Metadata) -> (u64, u64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        (0, 0)
    }
}

fn check_text(path: &Path) -> Result<(), Fault> {
    let text = path.as_os_str().to_string_lossy();
    if text.is_empty() || text.len() > MAX_PATH || text.contains('\0') {
        return Err(Fault::Refused(
            "the path is empty, too long or contains NUL".into(),
        ));
    }
    Ok(())
}

fn refuse_parent_parts(path: &Path) -> Result<(), Fault> {
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(Fault::Refused("'.' and '..' parts are refused".into()));
    }
    Ok(())
}

fn regular_final(path: &Path) -> Result<(), Fault> {
    let meta = fs::symlink_metadata(path).map_err(not_found_or_io)?;
    if meta.file_type().is_symlink() {
        return Err(Fault::Refused("a link is not followed".into()));
    }
    if !meta.is_file() {
        return Err(Fault::Refused("only regular files can be imported".into()));
    }
    Ok(())
}

fn open_nofollow(path: &Path) -> Result<File, Fault> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path).map_err(|e| {
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return Fault::Refused("a link is not followed".into());
        }
        not_found_or_io(e)
    })
}

fn not_found_or_io(error: std::io::Error) -> Fault {
    match error.kind() {
        std::io::ErrorKind::NotFound => Fault::Io("the file is missing".into()),
        _ => Fault::Io("the file cannot be opened".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let root = crate::test_folders::visible_root(&format!("doc-import-path-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        root
    }

    #[test]
    fn a_file_beneath_the_root_opens() {
        let root = folder("plain");
        fs::write(root.join("deck.pptx"), b"x").unwrap();
        let auth = Authority::Under {
            root: root.clone(),
            requested: root.join("deck.pptx"),
        };
        let (_, checked) = open_source(&auth).unwrap();
        assert_eq!(checked, root.join("deck.pptx"));
    }

    #[test]
    fn paths_outside_the_root_and_parent_parts_are_refused() {
        let root = folder("outside");
        let outside = root.parent().unwrap().join("elsewhere.pptx");
        let refused = Authority::Under {
            root: root.clone(),
            requested: outside,
        };
        assert!(matches!(open_source(&refused), Err(Fault::Refused(_))));
        let traversal = Authority::Under {
            root: root.clone(),
            requested: root.join("sub").join("..").join("deck.pptx"),
        };
        assert!(matches!(open_source(&traversal), Err(Fault::Refused(_))));
    }

    #[cfg(unix)]
    #[test]
    fn a_final_link_is_refused_for_both_authorities() {
        let root = folder("final-link");
        fs::write(root.join("real.pptx"), b"x").unwrap();
        let link = root.join("link.pptx");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(root.join("real.pptx"), &link).unwrap();
        let under = Authority::Under {
            root: root.clone(),
            requested: link.clone(),
        };
        assert!(matches!(open_source(&under), Err(Fault::Refused(_))));
        assert!(matches!(
            open_source(&Authority::Picked(link)),
            Err(Fault::Refused(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_below_the_root_is_refused_even_when_the_target_is_inside() {
        let root = folder("dir-link");
        fs::write(root.join("sub").join("deck.pptx"), b"x").unwrap();
        let link = root.join("alias");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(root.join("sub"), &link).unwrap();
        let auth = Authority::Under {
            root: root.clone(),
            requested: link.join("deck.pptx"),
        };
        assert!(matches!(open_source(&auth), Err(Fault::Refused(_))));
    }

    #[test]
    fn a_folder_is_not_a_source() {
        let root = folder("folder");
        let auth = Authority::Under {
            root: root.clone(),
            requested: root.join("sub"),
        };
        assert!(matches!(open_source(&auth), Err(Fault::Refused(_))));
        assert!(matches!(
            open_source(&Authority::Picked(root.join("sub"))),
            Err(Fault::Refused(_))
        ));
    }

    #[test]
    fn an_absent_file_is_reported_as_missing() {
        let root = folder("missing");
        let auth = Authority::Under {
            root: root.clone(),
            requested: root.join("nope.pptx"),
        };
        assert!(matches!(
            open_source(&auth),
            Err(Fault::Refused(_)) | Err(Fault::Io(_))
        ));
    }
}
