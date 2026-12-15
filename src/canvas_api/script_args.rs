//! The optional fields of the `script` tool, read once. A client that holds an older schema, or a model that
//! fills every optional field, sends a placeholder for a field it does not mean: an empty or blank string, an
//! empty list or object, `false`, `null`, or revision 0 with no drawing. Each placeholder is absent, so every
//! route (cancel, resume, apply_preview, a service-level run, a drawing run, a workspace run, a background job,
//! a recipe and a scoped run) sees the arguments the call would have had without it. A real value is never
//! changed: a non-empty token with a program is still refused, and so is a real unknown drawing.

use serde_json::{Map, Value};

/// How a placeholder reads for one optional field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blank {
    /// An empty or whitespace-only string.
    Text,
    /// An empty list.
    List,
    /// An empty object.
    Object,
    /// `false`.
    Off,
    /// Only `null`: for a number, 0 is a real value.
    Null,
}

/// The optional fields of `script` and the placeholder each reads as absent. `null` is absent in every field
/// (checked first). `code` and `answer` are not here: an empty program is a program, and an answer may be any
/// JSON value. `revision` 0 is handled after this table, once the drawing id is known.
const OPTIONAL: &[(&str, Blank)] = &[
    ("id", Blank::Text),
    ("revision", Blank::Text),
    ("apply_preview", Blank::Text),
    ("preview_token", Blank::Text),
    ("discard", Blank::Off),
    ("cancel", Blank::Text),
    ("resume", Blank::Text),
    ("workspace", Blank::Text),
    ("recipe", Blank::Text),
    ("params", Blank::Object),
    ("library", Blank::Text),
    ("clear", Blank::List),
    ("on_error", Blank::Text),
    ("preview", Blank::Off),
    ("reset", Blank::Off),
    ("background", Blank::Off),
    ("timeout_ms", Blank::Null),
    ("max_seconds", Blank::Null),
];

/// The arguments with every placeholder of an optional field removed; anything else is kept as sent. Arguments
/// that are not an object are returned as they are, for the caller's own refusal.
pub(crate) fn normalise(arguments: &Value) -> Value {
    let Some(fields) = arguments.as_object() else {
        return arguments.clone();
    };
    let mut map: Map<String, Value> = fields.clone();
    for &(name, blank) in OPTIONAL {
        if map.get(name).is_some_and(|value| is_blank(value, blank)) {
            map.remove(name);
        }
    }
    // A revision belongs to a drawing: a service-level run has none, so a 0 with no id is a placeholder.
    if !map.contains_key("id") && map.get("revision").is_some_and(is_zero) {
        map.remove("revision");
    }
    Value::Object(map)
}

fn is_blank(value: &Value, blank: Blank) -> bool {
    match (blank, value) {
        (_, Value::Null) => true,
        (Blank::Text, Value::String(text)) => text.trim().is_empty(),
        (Blank::List, Value::Array(items)) => items.is_empty(),
        (Blank::Object, Value::Object(fields)) => fields.is_empty(),
        (Blank::Off, Value::Bool(on)) => !on,
        _ => false,
    }
}

fn is_zero(value: &Value) -> bool {
    value.as_u64() == Some(0) || value.as_str().is_some_and(|text| text.trim() == "0")
}

#[cfg(test)]
mod tests {
    use super::normalise;
    use serde_json::json;

    #[test]
    fn every_placeholder_shape_is_absent_and_the_program_is_kept() {
        let placeholders = json!({
            "code": "return 1",
            "id": "",
            "revision": 0,
            "apply_preview": "  ",
            "preview_token": "",
            "discard": false,
            "cancel": "",
            "resume": "",
            "workspace": "",
            "recipe": "",
            "params": {},
            "library": "",
            "clear": [],
            "on_error": "",
            "preview": false,
            "reset": false,
            "background": false,
            "timeout_ms": null,
            "max_seconds": null
        });
        assert_eq!(normalise(&placeholders), json!({"code": "return 1"}));
    }

    #[test]
    fn real_values_and_an_empty_program_are_kept() {
        let real = json!({
            "id": "d1",
            "revision": 3,
            "code": "",
            "apply_preview": "tok",
            "clear": ["memory"],
            "params": {"a": 1},
            "library": "const x = 1",
            "on_error": "keep",
            "preview": true,
            "reset": true,
            "background": true,
            "timeout_ms": 500,
            "max_seconds": 60
        });
        assert_eq!(normalise(&real), real);
    }

    #[test]
    fn revision_zero_stays_with_a_drawing_id_and_goes_without_one() {
        assert_eq!(
            normalise(&json!({"id": "d1", "revision": 0})),
            json!({"id": "d1", "revision": 0})
        );
        assert_eq!(normalise(&json!({"revision": "0"})), json!({}));
        assert_eq!(normalise(&json!({"revision": 2})), json!({"revision": 2}));
    }

    #[test]
    fn a_whitespace_id_is_no_drawing_and_a_non_object_is_returned_as_sent() {
        assert_eq!(normalise(&json!({"id": " \t "})), json!({}));
        assert_eq!(normalise(&json!([1, 2])), json!([1, 2]));
    }
}
