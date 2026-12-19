//! Canonical content hashes for lineage. The same content always hashes the same way: object keys
//! sorted, floats rounded to three decimals with -0 written as 0. A hash is the first eight bytes of
//! SHA-256 as sixteen hex characters. Only the hash uses this form; the saved file keeps its layout.
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::scene::{Document, Element, Meta};

/// The canonical text of a JSON value.
pub fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key.as_str()], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            let rounded = (f * 1000.0).round() / 1000.0;
            let rounded = if rounded == 0.0 { 0.0 } else { rounded };
            out.push_str(&rounded.to_string());
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The first eight bytes of SHA-256 of the text, as sixteen hex characters.
pub fn digest(text: &str) -> String {
    let sum = Sha256::digest(text.as_bytes());
    sum[..8].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn value(v: &Value) -> String {
    digest(&canonical(v))
}

/// The hash of any serialisable item, in canonical form.
pub fn of<T: Serialize>(item: &T) -> String {
    value(&serde_json::to_value(item).unwrap_or(Value::Null))
}

/// The element as a drawing holds it once read back from a file: the load-time migration is applied, so an
/// element hashes the same in memory and after a save and read back.
fn as_loaded(e: &Element) -> Element {
    let mut loaded = e.clone();
    crate::scene::retire_default_fill(&mut loaded);
    loaded
}

pub fn element(e: &Element) -> String {
    of(&as_loaded(e))
}

/// The meta as JSON, without its lineage (lineage changes on every fork and merge, so it is not content).
pub fn meta_value(meta: &Meta) -> Value {
    let mut m = meta.clone();
    m.lineage = None;
    serde_json::to_value(&m).unwrap_or(Value::Null)
}

pub fn meta(meta: &Meta) -> String {
    value(&meta_value(meta))
}

/// The whole drawing's content: elements in z-order, meta, components, tokens and named styles. The
/// viewport and lineage are left out.
pub fn document(doc: &Document) -> String {
    value(&serde_json::json!({
        "elements": doc.elements.iter().map(as_loaded).collect::<Vec<Element>>(),
        "meta": meta_value(&doc.meta),
        "components": doc.components,
        "tokens": doc.tokens,
        "named_styles": doc.named_styles,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_sorted_and_floats_rounded() {
        let a = value(&json!({"b": 1.0, "a": {"y": -0.0, "x": 1.00049}}));
        let b = value(&json!({"a": {"x": 1.0, "y": 0.0}, "b": 1}));
        assert_eq!(
            a, b,
            "key order, -0 and sub-millesimal digits do not change the hash"
        );
        assert_ne!(a, value(&json!({"a": {"x": 1.002, "y": 0.0}, "b": 1})));
    }

    #[test]
    fn element_hash_is_pinned() {
        // Pinned: a serde change that alters how an element is written changes every lineage hash. The element
        // has the default fill, which a load retires, so it is pinned in the form it hashes as once read back.
        let e = Element {
            id: "rect-12".into(),
            kind: "rect".into(),
            x: 10.0,
            y: 20.5,
            w: 160.0,
            h: 100.0,
            label: Some("Gateway".into()),
            ..Default::default()
        };
        assert_eq!(element(&e), "616b4a686d439439");
    }

    #[test]
    fn meta_hash_ignores_lineage() {
        let mut m = Meta {
            title: "Plan".into(),
            grid_size: 16.0,
            paper: None,
            palette: Vec::new(),
            slides: None,
            narration: None,
            stamp: None,
            lineage: None,
        };
        let before = meta(&m);
        m.lineage = Some(crate::merge::lineage::Lineage {
            drawing_id: "d_000000000000".into(),
            ..Default::default()
        });
        assert_eq!(meta(&m), before);
    }
}
