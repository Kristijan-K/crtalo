//! Strict reading of tool arguments. Every problem is collected with its path and reported in one
//! reply, so a model can fix a whole call at once instead of one field per attempt.
use crate::scene::{Align, Anchor, Arrowhead, Brush, FillStyle, Hand, Route, Stage};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::RangeInclusive;

/// Coordinates a tool accepts. The document allows more, so moved content still validates.
pub const MAX_COORDINATE: f32 = 100_000.0;
const MAX_REPORTED: usize = 30;

/// A field's documented name followed by the spellings we accept for it.
pub type Field = (&'static str, &'static [&'static str]);

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Problems {
    list: Vec<(String, String)>,
    total: usize,
}

impl Problems {
    pub fn add(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.total += 1;
        if self.list.len() < MAX_REPORTED {
            self.list.push((path.into(), message.into()));
        }
    }
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
    pub fn len(&self) -> usize {
        self.total
    }
    pub fn check(&self) -> Result<(), Problems> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(self.clone())
        }
    }
    pub fn one(path: impl Into<String>, message: impl Into<String>) -> Self {
        let mut problems = Self::default();
        problems.add(path, message);
        problems
    }
    pub fn to_json(&self) -> Value {
        let list: Vec<Value> = self
            .list
            .iter()
            .map(|(path, problem)| json!({"path":path,"problem":problem}))
            .collect();
        let mut value = json!({
            "error": format!("{} problem{}; nothing was changed. Fix all of them and send the call again.", self.total, if self.total == 1 { "" } else { "s" }),
            "problems": list
        });
        if self.total > self.list.len() {
            value["not_shown"] = json!(self.total - self.list.len());
        }
        value
    }
}

impl std::fmt::Display for Problems {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, (path, problem)) in self.list.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{path}: {problem}")?;
        }
        if self.total > self.list.len() {
            write!(f, "; and {} more", self.total - self.list.len())?;
        }
        Ok(())
    }
}

pub fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}

pub fn at(path: &str, index: usize) -> String {
    format!("{path}[{index}]")
}

/// Short, single-line quote of a value for an error message.
fn quote(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 40 {
        format!("{}…", text.chars().take(40).collect::<String>())
    } else {
        text
    }
}

/// The closest known name, if any is close enough to be what was meant.
pub fn closest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let wanted = name.to_lowercase().replace(['-', ' '], "_");
    known
        .into_iter()
        .map(|k| {
            (
                strsim::jaro_winkler(&wanted, k),
                strsim::damerau_levenshtein(&wanted, k),
                k,
            )
        })
        .filter(|(similar, edits, k)| *similar >= 0.82 || *edits <= 1 + k.len() / 5)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, _, k)| k)
}

/// Some models send nested arrays and objects as JSON text.
fn unwrap_text(value: &Value) -> Cow<'_, Value> {
    if let Value::String(text) = value
        && text.trim_start().starts_with(['[', '{'])
        && let Ok(parsed) = serde_json::from_str::<Value>(text)
    {
        return Cow::Owned(parsed);
    }
    Cow::Borrowed(value)
}

pub fn number(value: &Value) -> Option<f32> {
    let n = match value {
        Value::Number(n) => n.as_f64()?,
        Value::String(text) => {
            let text = text.trim();
            let text = text
                .strip_suffix("px")
                .or(text.strip_suffix("deg"))
                .unwrap_or(text);
            text.trim().parse::<f64>().ok()?
        }
        _ => return None,
    };
    (n.is_finite() && n.abs() <= f32::MAX as f64).then_some(n as f32)
}

pub fn point(value: &Value) -> Option<[f32; 2]> {
    let pair = match value {
        Value::Array(list) if list.len() == 2 => [number(&list[0])?, number(&list[1])?],
        Value::Object(map) => [number(map.get("x")?)?, number(map.get("y")?)?],
        Value::String(text) => {
            let mut parts = text.split([',', ' ']).filter(|p| !p.is_empty());
            let pair = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
            if parts.next().is_some() {
                return None;
            }
            pair
        }
        _ => return None,
    };
    pair.iter()
        .all(|n: &f32| n.is_finite() && n.abs() <= MAX_COORDINATE)
        .then_some(pair)
}

/// Points as [[x,y]], [{x,y}], a flat [x,y,x,y] list, or "x,y x,y" text.
pub fn points(value: &Value, path: &str, problems: &mut Problems) -> Vec<[f32; 2]> {
    let value = unwrap_text(value);
    let list = match value.as_ref() {
        Value::Array(list) => list.clone(),
        Value::String(text) => {
            let numbers: Vec<&str> = text
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|p| !p.is_empty())
                .collect();
            numbers
                .into_iter()
                .map(|n| Value::String(n.into()))
                .collect()
        }
        _ => {
            problems.add(path, "expected a list of [x,y] points");
            return Vec::new();
        }
    };
    if list.len() > 100_000 {
        problems.add(path, "too many points");
        return Vec::new();
    }
    if list.len() >= 2 && list.iter().all(|v| number(v).is_some()) {
        if !list.len().is_multiple_of(2) {
            problems.add(path, "a flat list needs an x and a y for every point");
            return Vec::new();
        }
        let flat: Vec<f32> = list.iter().filter_map(number).collect();
        if let Some(i) = flat.iter().position(|n| n.abs() > MAX_COORDINATE) {
            problems.add(at(path, i), format!("must be within ±{MAX_COORDINATE}"));
            return Vec::new();
        }
        return flat.as_chunks::<2>().0.to_vec();
    }
    let mut out = Vec::with_capacity(list.len());
    let mut bad = 0;
    for (i, item) in list.iter().enumerate() {
        if item.is_object() {
            Object::read(item, &at(path, i), &[("x", &[]), ("y", &[])], problems);
        }
        match point(item) {
            Some(p) => out.push(p),
            None => {
                bad += 1;
                if bad <= 3 {
                    problems.add(at(path, i), format!("expected [x,y], got {}", quote(item)));
                }
            }
        }
    }
    if bad > 3 {
        problems.add(path, format!("{} more points are not [x,y]", bad - 3));
    }
    out
}

/// One JSON object whose fields have been matched to the documented names.
pub struct Object<'a> {
    pub path: String,
    values: HashMap<&'static str, Cow<'a, Value>>,
}

impl<'a> Object<'a> {
    pub fn read(value: &'a Value, path: &str, known: &[Field], problems: &mut Problems) -> Self {
        let mut object = Self {
            path: path.to_owned(),
            values: HashMap::new(),
        };
        match unwrap_text(value) {
            Cow::Borrowed(Value::Object(map)) => {
                for (key, v) in map {
                    object.add(key, Cow::Borrowed(v), known, problems);
                }
            }
            Cow::Owned(Value::Object(map)) => {
                for (key, v) in map {
                    object.add(&key, Cow::Owned(v), known, problems);
                }
            }
            Cow::Borrowed(Value::Null) => {}
            other => problems.add(
                if path.is_empty() { "arguments" } else { path },
                format!("expected an object, got {}", quote(&other)),
            ),
        }
        object
    }

    /// Adds the fields of a nested object, such as a legacy "style", to this one.
    pub fn flatten(&mut self, name: &str, known: &[Field], problems: &mut Problems) {
        let Some(nested) = self.values.remove(name) else {
            return;
        };
        let path = join(&self.path, name);
        match nested.into_owned() {
            Value::Object(map) => {
                let outer = std::mem::replace(&mut self.path, path);
                for (key, v) in map {
                    self.add(&key, Cow::Owned(v), known, problems);
                }
                self.path = outer;
            }
            other => problems.add(path, format!("expected an object, got {}", quote(&other))),
        }
    }

    fn add(&mut self, key: &str, value: Cow<'a, Value>, known: &[Field], problems: &mut Problems) {
        let exact = known
            .iter()
            .find(|(name, aliases)| *name == key || aliases.contains(&key));
        let Some((name, _)) = exact else {
            let names = known.iter().flat_map(|(name, aliases)| {
                std::iter::once((*name, *name)).chain(aliases.iter().map(|a| (*a, *name)))
            });
            let pairs: Vec<(&str, &str)> = names.collect();
            let close = closest(key, pairs.iter().map(|(spelling, _)| *spelling))
                .and_then(|spelling| pairs.iter().find(|(s, _)| *s == spelling))
                .map(|(_, name)| *name);
            let message = match close {
                Some(name) => format!("unknown field; did you mean `{name}`?"),
                None => {
                    let names: Vec<&str> = known.iter().map(|(name, _)| *name).collect();
                    format!("unknown field; known fields: {}", names.join(", "))
                }
            };
            problems.add(join(&self.path, key), message);
            return;
        };
        if value.is_null() {
            return;
        }
        if self.values.get(name).is_some_and(|old| **old != *value) {
            problems.add(
                join(&self.path, key),
                format!("`{name}` was given twice with different values"),
            );
            return;
        }
        self.values.insert(name, value);
    }

    pub fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name).map(|v| v.as_ref())
    }
    pub fn path(&self, name: &str) -> String {
        join(&self.path, name)
    }

    pub fn number(
        &self,
        name: &str,
        range: RangeInclusive<f32>,
        problems: &mut Problems,
    ) -> Option<f32> {
        let value = self.get(name)?;
        match number(value) {
            Some(n) if range.contains(&n) => Some(n),
            Some(_) => {
                problems.add(
                    self.path(name),
                    format!("must be {}–{}", range.start(), range.end()),
                );
                None
            }
            None => {
                problems.add(
                    self.path(name),
                    format!("expected a number, got {}", quote(value)),
                );
                None
            }
        }
    }

    pub fn integer(
        &self,
        name: &str,
        range: RangeInclusive<u64>,
        problems: &mut Problems,
    ) -> Option<u64> {
        let value = self.get(name)?;
        let n = match value {
            Value::Number(n) => n.as_u64().or_else(|| {
                n.as_f64()
                    .filter(|f| f.fract() == 0.0 && *f >= 0.0)
                    .map(|f| f as u64)
            }),
            Value::String(text) => text.trim().parse().ok(),
            _ => None,
        };
        match n {
            Some(n) if range.contains(&n) => Some(n),
            _ => {
                problems.add(
                    self.path(name),
                    format!(
                        "expected a whole number {}–{}, got {}",
                        range.start(),
                        range.end(),
                        quote(value)
                    ),
                );
                None
            }
        }
    }

    pub fn flag(&self, name: &str, problems: &mut Problems) -> Option<bool> {
        let value = self.get(name)?;
        match value {
            Value::Bool(b) => Some(*b),
            Value::String(s) if matches!(s.as_str(), "true" | "yes") => Some(true),
            Value::String(s) if matches!(s.as_str(), "false" | "no") => Some(false),
            _ => {
                problems.add(
                    self.path(name),
                    format!("expected true or false, got {}", quote(value)),
                );
                None
            }
        }
    }

    pub fn text(&self, name: &str, max: usize, problems: &mut Problems) -> Option<String> {
        let value = self.get(name)?;
        match value {
            Value::String(s) if s.len() <= max => Some(s.clone()),
            Value::String(_) => {
                problems.add(self.path(name), format!("must be at most {max} bytes"));
                None
            }
            Value::Number(n) => Some(n.to_string()),
            _ => {
                problems.add(
                    self.path(name),
                    format!("expected text, got {}", quote(value)),
                );
                None
            }
        }
    }

    /// An identifier that is safe to store, print and compare.
    pub fn id(&self, name: &str, problems: &mut Problems) -> Option<String> {
        let text = self.text(name, 128, problems)?;
        let text = text.trim().to_owned();
        if text.is_empty() || text.chars().any(|c| c.is_control()) {
            problems.add(self.path(name), "must not be empty");
            return None;
        }
        Some(text)
    }

    pub fn one_of<T: Copy>(
        &self,
        name: &str,
        names: &[&'static str],
        parse: impl Fn(&str) -> Option<T>,
        aliases: &[(&str, &str)],
        problems: &mut Problems,
    ) -> Option<T> {
        let value = self.get(name)?;
        let Value::String(text) = value else {
            problems.add(
                self.path(name),
                format!("expected one of {}, got {}", names.join(", "), quote(value)),
            );
            return None;
        };
        let wanted = text.trim().to_lowercase();
        let wanted = aliases
            .iter()
            .find(|(alias, _)| *alias == wanted)
            .map_or(wanted.as_str(), |(_, name)| *name);
        if let Some(v) = parse(wanted) {
            return Some(v);
        }
        let hint = closest(wanted, names.iter().copied())
            .map_or(String::new(), |name| format!("; did you mean `{name}`?"));
        problems.add(
            self.path(name),
            format!("{} is not one of {}{hint}", quote(value), names.join(", ")),
        );
        None
    }

    pub fn stage(&self, problems: &mut Problems) -> Option<Stage> {
        self.one_of(
            "stage",
            Stage::NAMES,
            Stage::parse,
            &[
                ("construction", "construct"),
                ("outline", "contour"),
                ("details", "detail"),
                ("color", "colour"),
                ("coloring", "colour"),
                ("colouring", "colour"),
                ("shading", "shade"),
            ],
            problems,
        )
    }
    pub fn brush(&self, problems: &mut Problems) -> Option<Brush> {
        // The retired brush is not offered, but a model that still asks for it gets an ink stroke.
        let names: Vec<&'static str> = Brush::OFFERED.iter().map(|b| b.name()).collect();
        self.one_of(
            "brush",
            &names,
            Brush::parse,
            &[
                ("pen", "ink"),
                ("crayon", "pencil"),
                ("brush", "ink"),
                ("paintbrush", "ink"),
                ("paint", "ink"),
            ],
            problems,
        )
    }
    pub fn hand(&self, problems: &mut Problems) -> Option<Hand> {
        self.one_of(
            "hand",
            Hand::NAMES,
            Hand::parse,
            &[("sketchy", "sketch"), ("neat", "clean")],
            problems,
        )
    }
    pub fn fill_style(&self, name: &str, problems: &mut Problems) -> Option<FillStyle> {
        self.one_of(
            name,
            FillStyle::NAMES,
            FillStyle::parse,
            &[
                ("hachure", "hatch"),
                ("hatching", "hatch"),
                ("flat", "solid"),
            ],
            problems,
        )
    }
    pub fn route(&self, problems: &mut Problems) -> Option<Route> {
        self.one_of(
            "route",
            Route::NAMES,
            Route::parse,
            &[("orthogonal", "elbow"), ("curve", "curved")],
            problems,
        )
    }
    pub fn arrowhead(&self, name: &str, problems: &mut Problems) -> Option<Arrowhead> {
        self.one_of(
            name,
            Arrowhead::NAMES,
            Arrowhead::parse,
            &[
                ("zero_or_one", "0..1"),
                ("exactly_one", "1"),
                ("zero_or_many", "0..*"),
                ("one_or_many", "1..*"),
            ],
            problems,
        )
    }
    pub fn align(&self, problems: &mut Problems) -> Option<Align> {
        self.one_of(
            "align",
            Align::NAMES,
            Align::parse,
            &[("centre", "center")],
            problems,
        )
    }

    /// A colour, normalised to #rrggbb, #rrggbbaa, transparent or auto.
    pub fn colour(&self, name: &str, problems: &mut Problems) -> Option<String> {
        let text = self.text(name, 64, problems)?;
        match super::colour::parse(&text) {
            Some(colour) => Some(colour),
            None => {
                problems.add(
                    self.path(name),
                    format!("{text:?} is not a colour; use #rrggbb, transparent or auto"),
                );
                None
            }
        }
    }

    pub fn point(&self, name: &str, problems: &mut Problems) -> Option<[f32; 2]> {
        let value = unwrap_text(self.get(name)?);
        if value.is_object() {
            Object::read(
                &value,
                &self.path(name),
                &[("x", &[]), ("y", &[])],
                problems,
            );
        }
        match point(&value) {
            Some(p) => Some(p),
            None => {
                problems.add(
                    self.path(name),
                    format!("expected [x,y], got {}", quote(&value)),
                );
                None
            }
        }
    }

    /// A single number for both directions, or [x,y].
    pub fn pair(
        &self,
        name: &str,
        range: RangeInclusive<f32>,
        problems: &mut Problems,
    ) -> Option<[f32; 2]> {
        let value = unwrap_text(self.get(name)?);
        if value.is_object() {
            Object::read(
                &value,
                &self.path(name),
                &[
                    ("x", &[]),
                    ("y", &[]),
                    ("w", &["width"]),
                    ("h", &["height"]),
                ],
                problems,
            );
        }
        let pair = number(&value)
            .map(|n| [n, n])
            .or_else(|| match value.as_ref() {
                Value::Array(list) if list.len() == 1 => number(&list[0]).map(|n| [n, n]),
                Value::Object(map) if map.contains_key("w") => {
                    Some([number(map.get("w")?)?, number(map.get("h")?)?])
                }
                Value::Object(map) if map.contains_key("width") => {
                    Some([number(map.get("width")?)?, number(map.get("height")?)?])
                }
                Value::String(text) if text.contains('x') => {
                    let (a, b) = text.split_once('x')?;
                    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
                }
                other => point(other),
            });
        match pair {
            Some(p) if p.iter().all(|n| range.contains(n)) => Some(p),
            Some(_) => {
                problems.add(
                    self.path(name),
                    format!("both numbers must be {}–{}", range.start(), range.end()),
                );
                None
            }
            None => {
                problems.add(
                    self.path(name),
                    format!("expected two numbers, got {}", quote(&value)),
                );
                None
            }
        }
    }

    /// A world rectangle [x,y,w,h].
    pub fn rect(&self, name: &str, problems: &mut Problems) -> Option<[f32; 4]> {
        let value = unwrap_text(self.get(name)?);
        if value.is_object() {
            Object::read(
                &value,
                &self.path(name),
                &[
                    ("x", &[]),
                    ("y", &[]),
                    ("w", &["width"]),
                    ("h", &["height"]),
                ],
                problems,
            );
        }
        let rect = match value.as_ref() {
            Value::Array(list) if list.len() == 4 => {
                let n: Vec<f32> = list.iter().filter_map(number).collect();
                (n.len() == 4).then(|| [n[0], n[1], n[2], n[3]])
            }
            Value::Object(map) => (|| {
                Some([
                    number(map.get("x")?)?,
                    number(map.get("y")?)?,
                    number(map.get("w").or(map.get("width"))?)?,
                    number(map.get("h").or(map.get("height"))?)?,
                ])
            })(),
            _ => None,
        };
        match rect {
            Some(r) if r.iter().all(|n| n.abs() <= MAX_COORDINATE) && r[2] > 0.0 && r[3] > 0.0 => {
                Some(r)
            }
            _ => {
                problems.add(
                    self.path(name),
                    format!(
                        "expected [x,y,w,h] with a positive size, got {}",
                        quote(&value)
                    ),
                );
                None
            }
        }
    }

    /// A list, where one item may be given without the brackets.
    pub fn list(&self, name: &str, max: usize, problems: &mut Problems) -> Vec<Value> {
        let Some(value) = self.get(name) else {
            return Vec::new();
        };
        match unwrap_text(value).into_owned() {
            Value::Array(list) if list.len() <= max => list,
            Value::Array(list) => {
                problems.add(
                    self.path(name),
                    format!("has {} items; send at most {max} per call", list.len()),
                );
                Vec::new()
            }
            other => vec![other],
        }
    }

    pub fn strings(&self, name: &str, max: usize, problems: &mut Problems) -> Vec<String> {
        let list = self.list(name, max, problems);
        let mut out = Vec::with_capacity(list.len());
        for (i, item) in list.iter().enumerate() {
            match item {
                Value::String(s) if !s.is_empty() && s.len() <= 128 => out.push(s.clone()),
                Value::Number(n) => out.push(n.to_string()),
                other => problems.add(
                    at(&self.path(name), i),
                    format!("expected an id, got {}", quote(other)),
                ),
            }
        }
        out
    }

    pub fn require(&self, name: &str, what: &str, problems: &mut Problems) -> bool {
        if self.has(name) {
            return true;
        }
        problems.add(self.path(name), format!("required: {what}"));
        false
    }
}

/// Where a connector attaches: an element ID, a point, {id, line|row|at|mark}, or {id, port}.
pub enum End {
    Point([f32; 2]),
    Element(String, Option<Anchor>),
    Port(String, String),
}

pub fn end(value: &Value, path: &str, problems: &mut Problems) -> Option<End> {
    let value = unwrap_text(value);
    if let Some(p) = point(&value)
        && !matches!(value.as_ref(), Value::String(_))
    {
        if value.is_object() {
            Object::read(&value, path, &[("x", &[]), ("y", &[])], problems);
        }
        return Some(End::Point(p));
    }
    match value.as_ref() {
        Value::String(id) if !id.is_empty() && id.len() <= 128 => {
            Some(End::Element(id.clone(), None))
        }
        Value::Object(_) => {
            let object = Object::read(
                value.as_ref(),
                path,
                &[
                    ("id", &["element", "ref"]),
                    ("line", &[]),
                    ("row", &[]),
                    ("at", &["anchor"]),
                    ("mark", &[]),
                    ("port", &[]),
                ],
                problems,
            );
            object.require("id", "the element this end attaches to", problems);
            let id = object.id("id", problems)?;
            let anchor = object
                .integer("line", 1..=1_000_000, problems)
                .map(|n| Anchor::Line(n as u32))
                .or(object
                    .integer("row", 0..=1_000_000, problems)
                    .map(|n| Anchor::Row(n as u32)))
                .or(object.pair("at", 0.0..=1.0, problems).map(Anchor::At))
                .or(object.id("mark", problems).map(Anchor::Mark));
            let port = object.id("port", problems);
            if port.is_some() && anchor.is_some() {
                problems.add(
                    object.path("port"),
                    "port cannot be combined with line, row, at or mark",
                );
            }
            if let Some(port) = port {
                return Some(End::Port(id, port));
            }
            Some(End::Element(id, anchor))
        }
        other => {
            problems.add(
                path,
                format!(
                    "expected an element id, [x,y] or {{\"id\",\"line\"}}, got {}",
                    quote(other)
                ),
            );
            None
        }
    }
}

/// The arguments of a call as an object, accepting JSON text.
pub fn arguments(value: &Value) -> Value {
    match unwrap_text(value) {
        Cow::Owned(v) => v,
        Cow::Borrowed(Value::Null) => Value::Object(Map::new()),
        Cow::Borrowed(v) => v.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOWN: &[Field] = &[
        ("color", &["stroke", "colour"]),
        ("size", &["width"]),
        ("points", &[]),
    ];

    #[test]
    fn unknown_fields_suggest_the_documented_name() {
        for (key, expected) in [
            ("colr", "color"),
            ("strok", "color"),
            ("widht", "size"),
            ("point", "points"),
        ] {
            let mut problems = Problems::default();
            let value = json!({key: 1});
            Object::read(&value, "strokes[2]", KNOWN, &mut problems);
            let text = problems.to_string();
            assert!(
                text.contains(&format!("did you mean `{expected}`")),
                "{key}: {text}"
            );
            assert!(text.starts_with(&format!("strokes[2].{key}:")), "{text}");
        }
        let mut problems = Problems::default();
        let value = json!({"zzzzzz": 1});
        Object::read(&value, "", KNOWN, &mut problems);
        assert!(
            problems
                .to_string()
                .contains("known fields: color, size, points")
        );
    }

    #[test]
    fn unknown_point_fields_are_reported_with_paths() {
        let mut problems = Problems::default();
        let value = json!([{"x":1,"y":2,"z":3}, {"x":4,"y":5,"xx":6}]);
        points(&value, "strokes[0].points", &mut problems);
        assert_eq!(problems.len(), 2);
        assert!(problems.to_string().contains("strokes[0].points[0].z"));
        assert!(problems.to_string().contains("strokes[0].points[1].xx"));
    }

    #[test]
    fn aliases_map_to_one_name_and_conflicts_are_reported() {
        let mut problems = Problems::default();
        let value = json!({"stroke":"#f00","colour":"#f00","width":"3px"});
        let object = Object::read(&value, "", KNOWN, &mut problems);
        assert_eq!(object.colour("color", &mut problems).unwrap(), "#ff0000");
        assert_eq!(object.number("size", 0.0..=10.0, &mut problems), Some(3.0));
        assert!(problems.is_empty(), "{problems}");
        let value = json!({"stroke":"#f00","color":"#0f0"});
        Object::read(&value, "", KNOWN, &mut problems);
        assert!(problems.to_string().contains("given twice"));
    }

    #[test]
    fn every_point_spelling_reads_the_same() {
        let expected = vec![[1.0, 2.0], [3.5, -4.0]];
        for value in [
            json!([[1, 2], [3.5, -4]]),
            json!([["1", "2"], ["3.5", "-4"]]),
            json!([{"x":1,"y":2},{"x":"3.5","y":-4}]),
            json!([1, 2, 3.5, -4]),
            json!("1,2 3.5,-4"),
            json!("[[1,2],[3.5,-4]]"),
            json!(["1,2", "3.5,-4"]),
        ] {
            let mut problems = Problems::default();
            assert_eq!(points(&value, "p", &mut problems), expected, "{value}");
            assert!(problems.is_empty(), "{value}: {problems}");
        }
        for bad in [
            json!([1, 2, 3]),
            json!([[1, 2], [3]]),
            json!(7),
            json!([[1, 1e9], [0, 0]]),
            json!([[1, null], [0, 0]]),
        ] {
            let mut problems = Problems::default();
            points(&bad, "p", &mut problems);
            assert!(!problems.is_empty(), "{bad}");
        }
    }

    #[test]
    fn problem_lists_are_complete_and_bounded() {
        let mut problems = Problems::default();
        for i in 0..80 {
            problems.add(at("strokes", i), "bad");
        }
        let value = problems.to_json();
        assert_eq!(value["problems"].as_array().unwrap().len(), MAX_REPORTED);
        assert_eq!(value["not_shown"], 50);
        assert!(value["error"].as_str().unwrap().starts_with("80 problems"));
    }

    #[test]
    fn hostile_values_never_panic() {
        for value in [
            json!(null),
            json!([]),
            json!({}),
            json!("{"),
            json!([[[]]]),
            json!(1e308),
            json!("\u{0}"),
            json!([{"x":{}}]),
        ] {
            let mut problems = Problems::default();
            points(&value, "p", &mut problems);
            point(&value);
            number(&value);
            end(&value, "e", &mut problems);
            let object = Object::read(&value, "", KNOWN, &mut problems);
            object.rect("points", &mut problems);
            object.pair("points", 0.0..=1.0, &mut problems);
        }
    }
}
