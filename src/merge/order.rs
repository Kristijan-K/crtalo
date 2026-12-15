//! The z-order of a merge: a three-way merge of the element id lists (diff3 for lines). Ours keeps its
//! order; theirs' additions go just after the element they followed in theirs; a move theirs made
//! applies unless ours moved the same element too, in which case ours stands.
use std::collections::HashSet;

/// The merged order of the ids that are present. Ids present in ours keep ours' order.
pub fn merge_order(
    ours: &[String],
    theirs: &[String],
    base: Option<&[String]>,
    present: &HashSet<String>,
) -> Vec<String> {
    let mut work: Vec<String> = ours
        .iter()
        .filter(|id| present.contains(*id))
        .cloned()
        .collect();
    let ours_set: HashSet<&str> = ours.iter().map(String::as_str).collect();
    let theirs_present: Vec<&String> = theirs.iter().filter(|id| present.contains(*id)).collect();
    let pred_in = |list: &[String], id: &str| -> Option<String> {
        let at = list.iter().position(|x| x == id)?;
        at.checked_sub(1).map(|p| list[p].clone())
    };
    for (i, id) in theirs_present.iter().enumerate() {
        let pred_t = i.checked_sub(1).map(|p| theirs_present[p].clone());
        let is_new = !ours_set.contains(id.as_str());
        let (theirs_moved, ours_moved) = match base {
            Some(b) => (
                pred_t != pred_in(b, id),
                pred_in(ours, id) != pred_in(b, id),
            ),
            None => (false, false),
        };
        if is_new || (theirs_moved && !ours_moved) {
            work.retain(|x| x != *id);
            let at = pred_t
                .as_ref()
                .and_then(|p| work.iter().position(|w| w == p))
                .map_or(0, |p| p + 1);
            work.insert(at, (*id).clone());
        }
    }
    work
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn all(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_new_element_goes_after_its_predecessor_in_theirs() {
        let base = ids(&["a", "b"]);
        let ours = ids(&["a", "b", "c"]);
        let theirs = ids(&["a", "n", "b"]);
        let merged = merge_order(&ours, &theirs, Some(&base), &all(&["a", "b", "c", "n"]));
        assert_eq!(merged, ids(&["a", "n", "b", "c"]));
    }

    #[test]
    fn where_both_moved_the_same_element_ours_wins() {
        // Base a b c. Ours moves c to the front and a after it. Theirs moves b to the front and a
        // after c. Theirs' move of b applies; a was moved on both sides, so it stays where ours put it.
        let base = ids(&["a", "b", "c"]);
        let ours = ids(&["c", "a", "b"]);
        let theirs = ids(&["b", "c", "a"]);
        let merged = merge_order(&ours, &theirs, Some(&base), &all(&["a", "b", "c"]));
        assert_eq!(merged, ids(&["b", "c", "a"]));
    }

    #[test]
    fn two_way_keeps_ours_order_and_places_only_new_ids() {
        let ours = ids(&["a", "b", "c"]);
        let theirs = ids(&["c", "b", "a", "n"]);
        let merged = merge_order(&ours, &theirs, None, &all(&["a", "b", "c", "n"]));
        assert_eq!(merged, ids(&["a", "n", "b", "c"]));
    }
}
