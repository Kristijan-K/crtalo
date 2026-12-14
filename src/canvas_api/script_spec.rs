//! The checklist and the checks (docs/next/script-workspaces.md section 5): `canvas.expect` runs a
//! list of declarative checks now, `canvas.spec.set` saves one with the drawing, `finish` refuses
//! while it fails. The checks read the draft only and change nothing.

use super::Draft;
use super::geometry::Rect;
use super::inspect::{self, InspectOptions, Severity};
use super::script_checks::{DETAIL_CHARS, MAX_CHECKS, MAX_SPEC_BYTES, clip, draft_options};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

// --- checks --------------------------------------------------------------------------------------

/// One parsed check of a checklist, with the name the author gave it, if any.
#[derive(Clone, Debug)]
pub(super) struct Named {
    name: Option<String>,
    check: Check,
}

/// The checks `canvas.expect` and the checklist understand. Anything else is an error.
#[derive(Clone, Debug)]
pub(super) enum Check {
    /// Every id names an element.
    IdsExist { ids: Vec<String> },
    /// An arrow is bound from element `from` to element `to`.
    Arrow { from: String, to: String },
    /// No finding with these codes (at or above `min_severity`, when given).
    NoCodes {
        codes: Vec<String>,
        min_severity: Option<Severity>,
    },
    /// Every element's box lies inside the region [x, y, w, h].
    Inside { ids: Vec<String>, region: Rect },
    /// Each colour (a `#rrggbb` string, case ignored) is used by some element.
    ColoursUsed { colours: Vec<String> },
    /// The element's label, or its text, contains the words (case ignored).
    LabelContains { id: String, text: String },
}

/// `canvas.expect(spec)`: runs the checks now and says which passed.
pub(super) fn expect_value(draft: &Draft, spec: &Value) -> Result<Value, String> {
    let checks = parse_spec(spec)?;
    Ok(result_of(draft, &checks))
}

/// A checklist as the program gives it: `{checks: [...]}`, or a plain list of checks.
pub(super) fn parse_spec(spec: &Value) -> Result<Vec<Named>, String> {
    const FORM: &str = "a checklist is {checks: [...]}, or a plain list of checks";
    let list = match spec {
        Value::Array(list) => list,
        Value::Object(map) => match map.get("checks") {
            Some(Value::Array(list)) => list,
            _ => return Err(FORM.into()),
        },
        _ => return Err(FORM.into()),
    };
    if list.len() > MAX_CHECKS {
        return Err(format!("a checklist may hold at most {MAX_CHECKS} checks"));
    }
    list.iter()
        .enumerate()
        .map(|(index, item)| parse_check(item).map_err(|e| format!("check {}: {e}", index + 1)))
        .collect()
}

fn parse_check(item: &Value) -> Result<Named, String> {
    let map = item
        .as_object()
        .ok_or("each check is an object such as {check: \"ids_exist\", ids: [...]}")?;
    let kind = text_field(map, "check")?;
    let name = map.get("name").and_then(Value::as_str).map(str::to_owned);
    let check = match kind.as_str() {
        "ids_exist" => Check::IdsExist {
            ids: list_field(map, "ids")?,
        },
        "arrow" => Check::Arrow {
            from: text_field(map, "from")?,
            to: text_field(map, "to")?,
        },
        "no_codes" => Check::NoCodes {
            codes: list_field(map, "codes")?,
            min_severity: match map.get("min_severity").and_then(Value::as_str) {
                None => None,
                Some(text) => Some(Severity::parse(text).ok_or_else(|| {
                    format!("min_severity must be info, warning or blocking, not {text:?}")
                })?),
            },
        },
        "inside" => Check::Inside {
            ids: list_field(map, "ids")?,
            region: map
                .get("region")
                .and_then(rect_value)
                .ok_or("region must be [x, y, w, h]")?,
        },
        "colours_used" => Check::ColoursUsed {
            colours: list_field(map, "colours")
                .or_else(|_| list_field(map, "colors"))?
                .into_iter()
                .map(|c| c.to_ascii_lowercase())
                .collect(),
        },
        "label_contains" => Check::LabelContains {
            id: text_field(map, "id")?,
            text: text_field(map, "text")?,
        },
        other => {
            return Err(format!(
                "unknown check {other:?}; the checks are ids_exist, arrow, no_codes, inside, colours_used and label_contains"
            ));
        }
    };
    Ok(Named { name, check })
}

fn text_field(map: &Map<String, Value>, key: &str) -> Result<String, String> {
    map.get(key)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("{key} must be text"))
}

fn list_field(map: &Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    let list = map
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{key} must be a list"))?;
    list.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{key} must hold only text"))
        })
        .collect()
}

/// A rectangle [x, y, w, h] of finite numbers, not negative in size.
pub(super) fn rect_value(value: &Value) -> Option<Rect> {
    let list = value.as_array()?;
    let [x, y, w, h] = list.as_slice() else {
        return None;
    };
    let rect = [x, y, w, h].map(|n| n.as_f64().filter(|f| f.is_finite()).map(|f| f as f32));
    match rect {
        [Some(x), Some(y), Some(w), Some(h)] if w >= 0.0 && h >= 0.0 => Some([x, y, w, h]),
        _ => None,
    }
}

fn kind_of(check: &Check) -> &'static str {
    match check {
        Check::IdsExist { .. } => "ids_exist",
        Check::Arrow { .. } => "arrow",
        Check::NoCodes { .. } => "no_codes",
        Check::Inside { .. } => "inside",
        Check::ColoursUsed { .. } => "colours_used",
        Check::LabelContains { .. } => "label_contains",
    }
}

/// The answer for a set of checks: `{passed, checks: [{check, ok, detail, name?}]}`.
fn result_of(draft: &Draft, checks: &[Named]) -> Value {
    let mut passed = true;
    let mut out = Vec::with_capacity(checks.len());
    for named in checks {
        let (ok, detail) = evaluate(draft, &named.check);
        passed &= ok;
        let mut entry = json!({"check": kind_of(&named.check), "ok": ok, "detail": detail});
        if let Some(name) = &named.name {
            entry["name"] = json!(name);
        }
        out.push(entry);
    }
    json!({"passed": passed, "checks": out})
}

fn evaluate(draft: &Draft, check: &Check) -> (bool, String) {
    match check {
        Check::IdsExist { ids } => {
            let missing: Vec<&str> = ids
                .iter()
                .filter(|id| draft.element(id).is_none())
                .map(String::as_str)
                .collect();
            if missing.is_empty() {
                (true, format!("all {} ids exist", ids.len()))
            } else {
                (false, format!("missing: {}", missing.join(", ")))
            }
        }
        Check::Arrow { from, to } => {
            let bound = draft.document.elements.iter().any(|e| {
                e.kind == "arrow"
                    && e.bindings.as_ref().is_some_and(|b| {
                        b.start_id.as_deref() == Some(from.as_str())
                            && b.end_id.as_deref() == Some(to.as_str())
                    })
            });
            if bound {
                (true, format!("an arrow is bound from {from} to {to}"))
            } else {
                (false, format!("no arrow is bound from {from} to {to}"))
            }
        }
        Check::NoCodes {
            codes,
            min_severity,
        } => {
            let options = InspectOptions {
                codes: Some(codes.clone()),
                min_severity: *min_severity,
                ..draft_options(draft)
            };
            let report = inspect::inspect_draft(draft, &options);
            if report.findings.is_empty() {
                (true, format!("no findings with {}", codes.join(", ")))
            } else {
                let counts: Vec<String> = report
                    .by_code()
                    .into_iter()
                    .map(|(code, n)| format!("{code} x{n}"))
                    .collect();
                (false, format!("found {}", counts.join(", ")))
            }
        }
        Check::Inside { ids, region } => {
            let index = crate::geometry::Index::new(&draft.document);
            let mut outside = Vec::new();
            for id in ids {
                match draft.element(id) {
                    None => outside.push(format!("{id} (missing)")),
                    Some(e) => {
                        let bounds = draft.bounds_with(&index, e);
                        if !super::geometry::inside(bounds, *region, 0.5) {
                            outside.push(id.clone());
                        }
                    }
                }
            }
            if outside.is_empty() {
                (true, format!("all {} ids lie inside the region", ids.len()))
            } else {
                (false, format!("outside the region: {}", outside.join(", ")))
            }
        }
        Check::ColoursUsed { colours } => {
            let used = colours_in(draft);
            let missing: Vec<&str> = colours
                .iter()
                .filter(|c| !used.contains(c.as_str()))
                .map(String::as_str)
                .collect();
            if missing.is_empty() {
                (true, format!("all {} colours are used", colours.len()))
            } else {
                (false, format!("not used: {}", missing.join(", ")))
            }
        }
        Check::LabelContains { id, text } => match draft.element(id) {
            None => (false, format!("no element {id}")),
            Some(e) => {
                let found = element_text(e).unwrap_or_default();
                let wanted = text.to_lowercase();
                if found.to_lowercase().contains(&wanted) {
                    (true, format!("{id} reads {:?}", clip(&found, DETAIL_CHARS)))
                } else {
                    (
                        false,
                        format!("{id} reads {:?}, not {text:?}", clip(&found, DETAIL_CHARS)),
                    )
                }
            }
        },
    }
}

/// Every colour an element of the draft names, lower case.
fn colours_in(draft: &Draft) -> HashSet<String> {
    let mut used = HashSet::new();
    for e in &draft.document.elements {
        for colour in [
            Some(e.style.stroke.as_str()),
            Some(e.style.fill.as_str()),
            e.style.text_color.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if !colour.is_empty() {
                used.insert(colour.to_ascii_lowercase());
            }
        }
    }
    used
}

/// An element's text: its label, else its Markdown or code text.
pub(super) fn element_text(e: &crate::scene::Element) -> Option<String> {
    if let Some(label) = e.label.as_deref().filter(|t| !t.trim().is_empty()) {
        return Some(label.to_owned());
    }
    if let Some(markdown) = e.markdown.as_ref().filter(|m| !m.text.trim().is_empty()) {
        return Some(markdown.text.clone());
    }
    e.code
        .as_ref()
        .filter(|c| !c.text.trim().is_empty())
        .map(|c| c.text.clone())
}

// --- the checklist -------------------------------------------------------------------------------

/// `canvas.spec.set(spec)`: saves the checklist with the drawing; null clears it. The checklist is
/// parsed now, so a bad one is refused here, not at finish.
pub(super) fn spec_set(draft: &mut Draft, args: &Value) -> Result<Value, String> {
    let spec = args.get("spec").cloned().unwrap_or(Value::Null);
    if spec.is_null() {
        draft.spec = None;
        return Ok(json!({"saved": false, "cleared": true, "revision": draft.revision}));
    }
    let checks = parse_spec(&spec)?;
    let list = match &spec {
        Value::Array(list) => list.clone(),
        Value::Object(map) => map
            .get("checks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let stored = json!({"checks": list});
    let size = serde_json::to_vec(&stored).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_SPEC_BYTES {
        return Err(format!(
            "the checklist is {size} bytes; the limit is {MAX_SPEC_BYTES}"
        ));
    }
    let count = checks.len();
    draft.spec = Some(stored);
    Ok(json!({"saved": true, "checks": count, "revision": draft.revision}))
}

/// `canvas.spec.check()`: runs the saved checklist now.
pub(super) fn spec_check(draft: &Draft) -> Result<Value, String> {
    match &draft.spec {
        None => Ok(json!({"passed": true, "checks": [], "saved": false})),
        Some(spec) => {
            let checks = parse_spec(spec)?;
            let mut value = result_of(draft, &checks);
            value["saved"] = json!(true);
            Ok(value)
        }
    }
}

/// The blocking warning `finish` adds while the saved checklist fails (code `spec_failed`). finish
/// treats it like any blocking warning: fixed, or named in `accept`.
pub(super) fn finish_warnings(draft: &Draft) -> Vec<Value> {
    let Some(spec) = &draft.spec else {
        return Vec::new();
    };
    let checks = match parse_spec(spec) {
        Ok(checks) => checks,
        Err(error) => {
            return vec![json!({
                "code": "spec_failed",
                "severity": "blocking",
                "ids": [],
                "say": format!("The saved checklist cannot be read: {error}. Save it again with canvas.spec.set, or name spec_failed in accept."),
            })];
        }
    };
    let result = result_of(draft, &checks);
    if result["passed"] == true {
        return Vec::new();
    }
    let failed: Vec<Value> = result["checks"]
        .as_array()
        .map(|list| list.iter().filter(|c| c["ok"] == false).cloned().collect())
        .unwrap_or_default();
    let named: Vec<String> = failed
        .iter()
        .map(|c| {
            format!(
                "{}: {}",
                c["name"]
                    .as_str()
                    .or(c["check"].as_str())
                    .unwrap_or("check"),
                c["detail"].as_str().unwrap_or("")
            )
        })
        .collect();
    vec![json!({
        "code": "spec_failed",
        "severity": "blocking",
        "ids": [],
        "say": format!("The saved checklist does not pass ({}). Fix these, check again with canvas.spec.check(), or name spec_failed in accept.", named.join("; ")),
        "checks": failed,
    })]
}
