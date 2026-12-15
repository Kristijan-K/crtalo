//! Three-way merge of keyed JSON values: the fields of an element, the keys of the meta. Each key is
//! decided on its own; a key both sides changed differently is a conflict on that key.
use serde_json::{Map, Value};

/// Merges two maps against a base. Returns the merged map (ours wins on a conflicting key) and the
/// conflicting keys. Without a base, a key present on one side is an addition.
pub fn merge_map(
    base: Option<&Map<String, Value>>,
    ours: &Map<String, Value>,
    theirs: &Map<String, Value>,
) -> (Map<String, Value>, Vec<String>) {
    let mut keys: Vec<String> = ours.keys().cloned().collect();
    for k in theirs.keys() {
        if !ours.contains_key(k) {
            keys.push(k.clone());
        }
    }
    let mut out = Map::new();
    let mut conflicts = Vec::new();
    for k in keys {
        let (o, t) = (ours.get(&k), theirs.get(&k));
        let chosen = if o == t {
            o.cloned()
        } else {
            match base {
                Some(b) => {
                    let bv = b.get(&k);
                    if bv == o {
                        t.cloned()
                    } else if bv == t {
                        o.cloned()
                    } else {
                        conflicts.push(k.clone());
                        o.cloned()
                    }
                }
                None => match (o, t) {
                    (None, _) => t.cloned(),
                    (_, None) => o.cloned(),
                    _ => {
                        conflicts.push(k.clone());
                        o.cloned()
                    }
                },
            }
        };
        if let Some(v) = chosen {
            out.insert(k, v);
        }
    }
    (out, conflicts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn different_keys_combine_and_the_same_key_conflicts() {
        let base = map(json!({"x": 1, "fill": "a", "stroke": "a"}));
        let ours = map(json!({"x": 5, "fill": "b", "stroke": "a"}));
        let theirs = map(json!({"x": 1, "fill": "a", "stroke": "c"}));
        let (merged, conflicts) = merge_map(Some(&base), &ours, &theirs);
        assert!(conflicts.is_empty());
        assert_eq!(merged, map(json!({"x": 5, "fill": "b", "stroke": "c"})));

        let theirs = map(json!({"x": 9, "fill": "a", "stroke": "a"}));
        let (merged, conflicts) = merge_map(Some(&base), &ours, &theirs);
        assert_eq!(conflicts, vec!["x".to_string()]);
        assert_eq!(merged["x"], json!(5), "ours is kept on a conflict");
    }

    #[test]
    fn without_a_base_one_sided_keys_are_additions() {
        let ours = map(json!({"a": 1}));
        let theirs = map(json!({"b": 2}));
        let (merged, conflicts) = merge_map(None, &ours, &theirs);
        assert!(conflicts.is_empty());
        assert_eq!(merged, map(json!({"a": 1, "b": 2})));
    }
}
