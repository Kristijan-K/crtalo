//! The per-entry rule table of a three-way merge (design section 5), decided from the content hashes
//! of the base (B), ours (O) and theirs (T) versions of one entry. None means absent.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Both sides agree (or both removed it): keep ours.
    Same,
    /// Only ours changed it: keep ours.
    Ours,
    /// Only theirs changed it: take theirs.
    Theirs,
    /// Both changed it differently: field merge when the base is at hand, else a conflict.
    ConflictBoth,
    /// Deleted here, changed there.
    DeletedHere,
    /// Changed here, deleted there.
    ChangedHere,
}

/// The rule for one entry. Without a base (two-way), an entry on one side only is an addition.
pub fn rule(base: Option<&str>, ours: Option<&str>, theirs: Option<&str>) -> Rule {
    if ours == theirs {
        return Rule::Same;
    }
    match base {
        Some(b) => {
            if ours == Some(b) {
                Rule::Theirs
            } else if theirs == Some(b) {
                Rule::Ours
            } else {
                match (ours, theirs) {
                    (None, Some(_)) => Rule::DeletedHere,
                    (Some(_), None) => Rule::ChangedHere,
                    _ => Rule::ConflictBoth,
                }
            }
        }
        None => match (ours, theirs) {
            (None, Some(_)) => Rule::Theirs,
            (Some(_), None) => Rule::Ours,
            _ => Rule::ConflictBoth,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_rows() {
        // B | O | T
        assert_eq!(rule(Some("x"), Some("x"), Some("x")), Rule::Same); // x | x | x
        assert_eq!(rule(Some("x"), Some("y"), Some("x")), Rule::Ours); // x | x' | x
        assert_eq!(rule(Some("x"), Some("x"), Some("y")), Rule::Theirs); // x | x | x'
        assert_eq!(rule(Some("x"), Some("y"), Some("y")), Rule::Same); // x | x' | x'
        assert_eq!(rule(Some("x"), Some("y"), Some("z")), Rule::ConflictBoth); // x | x' | x''
        assert_eq!(rule(Some("x"), None, Some("x")), Rule::Ours); // x | gone | x: deleted here
        assert_eq!(rule(Some("x"), Some("x"), None), Rule::Theirs); // x | x | gone: deleted there
        assert_eq!(rule(Some("x"), None, Some("y")), Rule::DeletedHere); // x | gone | x'
        assert_eq!(rule(Some("x"), Some("y"), None), Rule::ChangedHere); // x | x' | gone
        assert_eq!(rule(None, Some("n"), None), Rule::Ours); // — | new | —
        assert_eq!(rule(None, None, Some("n")), Rule::Theirs); // — | — | new
        assert_eq!(rule(None, Some("n"), Some("m")), Rule::ConflictBoth); // — | new | new, different
        assert_eq!(rule(None, Some("n"), Some("n")), Rule::Same); // — | new | new, same
    }
}
