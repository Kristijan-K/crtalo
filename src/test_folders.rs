//! Where the tests put the folders they hand to the service. `crtalo.open` and `canvas_open` refuse a folder with
//! any name part that starts with '.', so a base under a hidden path would refuse every test folder. The merge
//! queue runs the tests in a temporary worktree under ~/dev/.mq-tmp, which is hidden, so the manifest dir can be
//! hidden too. Every test folder is built from the helpers here, and nowhere else.

use std::path::{Component, Path, PathBuf};

/// The first base for test folders that has no hidden name part: `CARGO_TARGET_DIR` (when absolute), the crate's
/// own `target/`, then the temporary folder. Panics, naming the hidden part, when none is visible: a test that
/// cannot make a visible folder fails, it does not skip.
pub(crate) fn visible_base() -> PathBuf {
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
    {
        candidates.push(dir);
    }
    candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
    candidates.push(std::env::temp_dir());
    first_visible(&candidates).unwrap_or_else(|refusal| panic!("{refusal}"))
}

/// `visible_base()` joined with `sub`, for a folder one test family works in.
pub(crate) fn visible_root(sub: &str) -> PathBuf {
    visible_base().join(sub)
}

/// The first candidate with no hidden name part, or why every one was refused.
fn first_visible(candidates: &[PathBuf]) -> Result<PathBuf, String> {
    let mut refused = Vec::new();
    for base in candidates {
        match hidden_part(base) {
            None => return Ok(base.clone()),
            Some(part) => refused.push(format!(
                "{} has the hidden name part '{part}'",
                base.display()
            )),
        }
    }
    Err(format!(
        "no visible folder for test folders: {}. The service refuses folders with a name starting with '.'; \
         set CARGO_TARGET_DIR or TMPDIR to a path without one.",
        refused.join("; ")
    ))
}

/// The first name part of `path` that starts with '.', if any.
fn hidden_part(path: &Path) -> Option<String> {
    path.components().find_map(|c| match c {
        Component::Normal(name) if name.to_string_lossy().starts_with('.') => {
            Some(name.to_string_lossy().into_owned())
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_visible_candidate_wins_over_hidden_ones() {
        let candidates = [
            PathBuf::from("/work/.mq-tmp/mq-1/target"),
            PathBuf::from("/work/visible/target"),
            PathBuf::from("/tmp"),
        ];
        assert_eq!(
            first_visible(&candidates).unwrap(),
            PathBuf::from("/work/visible/target")
        );
    }

    #[test]
    fn all_hidden_candidates_fail_naming_each_hidden_part() {
        let candidates = [
            PathBuf::from("/work/.mq-tmp/a"),
            PathBuf::from("/home/u/.cache/b"),
        ];
        let refusal = first_visible(&candidates).unwrap_err();
        assert!(refusal.contains("'.mq-tmp'"), "{refusal}");
        assert!(refusal.contains("'.cache'"), "{refusal}");
    }

    #[test]
    fn the_visible_base_is_visible() {
        assert!(hidden_part(&visible_base()).is_none());
    }
}
