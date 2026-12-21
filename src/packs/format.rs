//! Shape-pack file format and strict validation (`docs/next/shape-packs.md` §2).
//!
//! A pack is one JSON file: path outlines in a unit box, inline SVG icons, categories,
//! keywords, named ports and an optional inline component library. Validation is strict and
//! reports every problem it finds; a pack that fails is never partially loaded.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The only file format tag this build reads or writes.
pub const PACK_FORMAT: &str = "crtalo-pack/1";
/// The largest pack file read from disk, in bytes.
pub const MAX_PACK_BYTES: u64 = 32 * 1024 * 1024;
/// The most shapes one pack may hold.
pub const MAX_SHAPES: usize = 5000;
/// The most parts one path shape may hold.
pub const MAX_PARTS: usize = 64;
/// The most path characters (across all parts) one shape may hold.
pub const MAX_PATH_CHARS: usize = 200_000;
/// The largest SVG one icon shape may inline, in bytes.
pub const MAX_SVG_BYTES: usize = 512 * 1024;
/// The most ports one shape may declare.
pub const MAX_PORTS: usize = 64;
/// The longest name, keyword, category name or port name, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// The longest pack, shape or category id, in characters.
pub const MAX_ID_CHARS: usize = 64;

/// A shape-pack file.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub format: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub license: PackLicense,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub categories: Vec<PackCategory>,
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
    #[serde(default)]
    pub shapes: Vec<PackShape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub components: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackLicense {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackCategory {
    pub id: String,
    pub name: String,
}

/// One entry in a pack: a path outline, an inline SVG icon, or a component-library shape.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackShape {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(rename = "type")]
    pub kind: ShapeType,
    pub size: [f32; 2],
    #[serde(default)]
    pub keep_aspect: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<PackPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    #[serde(default)]
    pub label: PackLabel,
    #[serde(default)]
    pub ports: PackPorts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<PackStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_relation: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ShapeType {
    Path,
    Icon,
    Component,
}

impl ShapeType {
    pub fn slug(self) -> &'static str {
        match self {
            ShapeType::Path => "path",
            ShapeType::Icon => "icon",
            ShapeType::Component => "component",
        }
    }
}

/// One stroked or filled path of a path shape, in unit-box coordinates.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackPart {
    pub d: String,
    #[serde(default, skip_serializing_if = "Paint::is_default")]
    pub paint: Paint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<Dash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "FillRule::is_default")]
    pub fill_rule: FillRule,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Paint {
    #[default]
    Outline,
    Stroke,
    Ink,
    Fill,
}

impl Paint {
    pub fn is_default(&self) -> bool {
        *self == Paint::Outline
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Dash {
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

impl FillRule {
    pub fn is_default(&self) -> bool {
        *self == FillRule::NonZero
    }
}

/// Default placement of a shape's label.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LabelAt {
    #[default]
    Inside,
    Below,
    Above,
    Right,
    None,
}

impl LabelAt {
    pub fn is_default(&self) -> bool {
        *self == LabelAt::Inside
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackLabel {
    #[serde(default)]
    pub at: LabelAt,
    /// `[x, y, w, h]` fractions of the box, for an `inside` label.
    #[serde(default, rename = "box", skip_serializing_if = "Option::is_none")]
    pub label_box: Option<[f32; 4]>,
}

impl Default for PackLabel {
    fn default() -> Self {
        Self {
            at: LabelAt::Inside,
            label_box: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackPort {
    pub name: String,
    /// Fractions of the element's box: `[0, 0]` top-left to `[1, 1]` bottom-right.
    pub at: [f32; 2],
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PortsPreset {
    Box,
    None,
}

/// A shape's ports: a preset (`"box"` or `"none"`) or an explicit list.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum PackPorts {
    Preset(PortsPreset),
    List(Vec<PackPort>),
}

impl Default for PackPorts {
    fn default() -> Self {
        PackPorts::Preset(PortsPreset::None)
    }
}

impl PackPorts {
    /// The ports this declaration expands to.
    pub fn list(&self) -> Vec<PackPort> {
        match self {
            PackPorts::Preset(PortsPreset::None) => Vec::new(),
            PackPorts::Preset(PortsPreset::Box) => vec![
                PackPort {
                    name: "n".into(),
                    at: [0.5, 0.0],
                },
                PackPort {
                    name: "e".into(),
                    at: [1.0, 0.5],
                },
                PackPort {
                    name: "s".into(),
                    at: [0.5, 1.0],
                },
                PackPort {
                    name: "w".into(),
                    at: [0.0, 0.5],
                },
            ],
            PackPorts::List(list) => list.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackStyle {
    #[serde(default = "default_fill")]
    pub fill: String,
    #[serde(default = "default_stroke")]
    pub stroke: String,
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f32,
}

fn default_fill() -> String {
    "transparent".into()
}
fn default_stroke() -> String {
    "ink".into()
}
fn default_stroke_width() -> f32 {
    2.0
}

impl Default for PackStyle {
    fn default() -> Self {
        Self {
            fill: default_fill(),
            stroke: default_stroke(),
            stroke_width: default_stroke_width(),
        }
    }
}

/// One or more validation problems. A pack with any problem is refused whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackError {
    pub problems: Vec<String>,
}

impl PackError {
    pub fn one(problem: impl Into<String>) -> Self {
        Self {
            problems: vec![problem.into()],
        }
    }
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.problems.join("; "))
    }
}

impl std::error::Error for PackError {}

/// Parses pack JSON and checks its size, without semantic validation.
pub fn parse(bytes: &[u8]) -> Result<Pack, PackError> {
    if bytes.len() as u64 > MAX_PACK_BYTES {
        return Err(PackError::one(format!(
            "the pack is larger than {} MiB",
            MAX_PACK_BYTES / (1024 * 1024)
        )));
    }
    serde_json::from_slice::<Pack>(bytes)
        .map_err(|e| PackError::one(format!("not a valid crtalo-pack/1 file: {e}")))
}

/// Parses and validates a pack.
pub fn parse_and_validate(bytes: &[u8]) -> Result<(Pack, Vec<String>), PackError> {
    let pack = parse(bytes)?;
    let warnings = validate(&pack)?;
    Ok((pack, warnings))
}

/// Checks a pack strictly. Returns non-fatal warnings on success, or every problem found.
pub fn validate(pack: &Pack) -> Result<Vec<String>, PackError> {
    let mut problems: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut fail = |msg: String| problems.push(msg);

    if pack.format != PACK_FORMAT {
        fail(format!(
            "format is {:?}; expected {:?}",
            pack.format, PACK_FORMAT
        ));
    }
    if !valid_pack_id(&pack.id) {
        fail(format!(
            "pack id {:?} must match [a-z0-9-]{{1,40}}",
            pack.id
        ));
    }
    check_name("pack name", &pack.name, &mut fail);
    if pack.version.trim().is_empty() || pack.version.chars().count() > 40 {
        fail("version must be 1 to 40 characters".into());
    } else if !pack
        .version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'))
    {
        fail(format!(
            "version {:?} has unsupported characters",
            pack.version
        ));
    }
    if pack.description.chars().count() > 4000 {
        fail("description is longer than 4000 characters".into());
    }
    if pack.description.trim().is_empty() {
        warnings.push(format!("pack {:?} has no description", pack.id));
    }
    check_name("license name", &pack.license.name, &mut fail);
    if let Some(url) = &pack.license.url {
        let url = url.trim();
        if url.is_empty()
            || url.chars().count() > 400
            || !(url.starts_with("https://") || url.starts_with("http://"))
        {
            fail(format!("license url {:?} must be an http(s) URL", url));
        }
    }
    if let Some(attribution) = &pack.license.attribution
        && attribution.chars().count() > 400
    {
        fail("license attribution is longer than 400 characters".into());
    }

    // Categories: unique valid ids and names.
    if pack.categories.len() > 400 {
        fail("more than 400 categories".into());
    }
    let mut category_ids: BTreeSet<&str> = BTreeSet::new();
    for (index, category) in pack.categories.iter().enumerate() {
        if !valid_slug(&category.id, 40) {
            fail(format!(
                "category #{} id {:?} must match [a-z0-9-]{{1,40}}",
                index + 1,
                category.id
            ));
        } else if !category_ids.insert(category.id.as_str()) {
            fail(format!("duplicate category id {:?}", category.id));
        }
        check_name(
            &format!("category {:?} name", category.id),
            &category.name,
            &mut fail,
        );
    }

    // Tokens: literal #rrggbb colours or aliases to another token in the same map.
    for (name, value) in &pack.tokens {
        if !valid_token_name(name) {
            fail(format!(
                "token name {name:?} must match [A-Za-z0-9_-]{{1,40}}"
            ));
        }
        if !valid_token_value(value, &pack.tokens, name) {
            fail(format!(
                "token {name:?} value {value:?} must be #rrggbb or a $token alias without a loop"
            ));
        }
    }
    let mut referenced_tokens: BTreeSet<&str> = BTreeSet::new();

    if pack.shapes.len() > MAX_SHAPES {
        fail(format!(
            "pack has {} shapes; the limit is {MAX_SHAPES}",
            pack.shapes.len()
        ));
    }
    if pack.shapes.is_empty() {
        fail("pack has no shapes".into());
    }
    if let Some(components) = &pack.components {
        validate_components(components, &mut fail);
    }

    let mut shape_ids: BTreeSet<&str> = BTreeSet::new();
    let mut used_categories: BTreeSet<&str> = BTreeSet::new();
    for (index, shape) in pack.shapes.iter().enumerate() {
        let label = if shape.id.is_empty() {
            format!("shape #{}", index + 1)
        } else {
            format!("shape {:?}", shape.id)
        };
        if !valid_slug(&shape.id, MAX_ID_CHARS) {
            fail(format!(
                "{label} id {:?} must match [a-z0-9-]{{1,{MAX_ID_CHARS}}}",
                shape.id
            ));
        } else if !shape_ids.insert(shape.id.as_str()) {
            fail(format!("duplicate shape id {:?}", shape.id));
        }
        check_name(&format!("{label} name"), &shape.name, &mut fail);
        if let Some(category) = &shape.category {
            if !category_ids.contains(category.as_str()) {
                fail(format!(
                    "{label} uses unknown category {category:?} (list it in categories)"
                ));
            } else {
                used_categories.insert(category.as_str());
            }
        }
        for keyword in &shape.keywords {
            let keyword = keyword.trim();
            if keyword.is_empty() || keyword.chars().count() > MAX_NAME_CHARS {
                fail(format!(
                    "{label} keyword {keyword:?} must be 1 to {MAX_NAME_CHARS} characters"
                ));
            }
        }
        if !shape
            .size
            .iter()
            .all(|n| n.is_finite() && *n > 0.0 && *n <= 100_000.0)
        {
            fail(format!(
                "{label} size {:?} must be two positive finite numbers",
                shape.size
            ));
        }
        match shape.kind {
            ShapeType::Path => {
                if shape.svg.is_some() {
                    fail(format!("{label} is a path shape and must not have an svg"));
                }
                if shape.parts.is_empty() {
                    fail(format!("{label} is a path shape with no parts"));
                }
                if shape.parts.len() > MAX_PARTS {
                    fail(format!(
                        "{label} has {} parts; the limit is {MAX_PARTS}",
                        shape.parts.len()
                    ));
                }
                let mut outlines = 0usize;
                let mut outline_at = None;
                let mut path_chars = 0usize;
                for (part_index, part) in shape.parts.iter().enumerate() {
                    let part_label = format!("{label} part {}", part_index + 1);
                    if part.d.is_empty() {
                        fail(format!("{part_label} has an empty path"));
                    } else {
                        path_chars += part.d.chars().count();
                        if let Err(reason) = validate_path(&part.d) {
                            fail(format!("{part_label}: {reason}"));
                        }
                    }
                    if part.paint == Paint::Outline {
                        outlines += 1;
                        outline_at = Some(part_index);
                    }
                    if let Some(width) = part.width
                        && !(width.is_finite() && width > 0.0 && width <= 100.0)
                    {
                        fail(format!(
                            "{part_label} width {width} must be greater than 0 and at most 100"
                        ));
                    }
                }
                if outlines > 1 {
                    fail(format!(
                        "{label} has {outlines} outline parts; at most one is allowed"
                    ));
                }
                if let Some(at) = outline_at
                    && at != 0
                {
                    fail(format!(
                        "{label} outline part must be the first part (it is part {})",
                        at + 1
                    ));
                }
                if path_chars > MAX_PATH_CHARS {
                    fail(format!(
                        "{label} has {path_chars} path characters; the limit is {MAX_PATH_CHARS}"
                    ));
                }
            }
            ShapeType::Icon => {
                if !shape.parts.is_empty() {
                    fail(format!("{label} is an icon and must not have path parts"));
                }
                match &shape.svg {
                    None => fail(format!("{label} is an icon with no svg")),
                    Some(svg) => {
                        if svg.len() > MAX_SVG_BYTES {
                            fail(format!(
                                "{label} svg is {} bytes; the limit is {MAX_SVG_BYTES}",
                                svg.len()
                            ));
                        } else {
                            match crate::assets::sniff(svg.as_bytes()) {
                                Ok(("svg", _)) => {}
                                Ok((other, _)) => {
                                    fail(format!("{label} svg is not SVG data ({other})"))
                                }
                                Err(reason) => fail(format!("{label} svg: {reason}")),
                            }
                        }
                    }
                }
            }
            ShapeType::Component => {
                if pack.components.is_none() {
                    fail(format!(
                        "{label} is a component shape but the pack has no components library"
                    ));
                }
            }
        }
        if let Some(relation) = &shape.default_relation {
            if relation.trim().is_empty() || relation.chars().count() > MAX_NAME_CHARS {
                fail(format!(
                    "{label} default_relation must be 1 to {MAX_NAME_CHARS} characters"
                ));
            }
            if pack.id != "uml" {
                warnings.push(format!(
                    "{label} sets default_relation outside the UML pack"
                ));
            }
        }

        // Ports: at most 64, unique names, fractions inside the box.
        let ports = shape.ports.list();
        if ports.len() > MAX_PORTS {
            fail(format!(
                "{label} has {} ports; the limit is {MAX_PORTS}",
                ports.len()
            ));
        }
        let mut port_names: BTreeSet<&str> = BTreeSet::new();
        for port in &ports {
            if port.name.trim().is_empty() || port.name.chars().count() > MAX_NAME_CHARS {
                fail(format!(
                    "{label} port name {:?} must be 1 to {MAX_NAME_CHARS} characters",
                    port.name
                ));
            } else if !port_names.insert(port.name.as_str()) {
                fail(format!("{label} has duplicate port {:?}", port.name));
            }
            if !port
                .at
                .iter()
                .all(|n| n.is_finite() && (0.0..=1.0).contains(n))
            {
                fail(format!(
                    "{label} port {:?} position {:?} must be inside the box",
                    port.name, port.at
                ));
            }
        }

        // Label placement.
        if let Some(label_box) = shape.label.label_box {
            if shape.label.at != LabelAt::Inside {
                fail(format!(
                    "{label} label box is only valid for an inside label"
                ));
            }
            let [x, y, w, h] = label_box;
            let ok = [x, y, w, h].iter().all(|n| n.is_finite())
                && x >= 0.0
                && y >= 0.0
                && w > 0.0
                && h > 0.0
                && x + w <= 1.0005
                && y + h <= 1.0005;
            if !ok {
                fail(format!(
                    "{label} label box {label_box:?} must be [x, y, w, h] fractions inside 0..1"
                ));
            }
        }

        // Default style colours and width.
        if let Some(style) = &shape.style {
            for (field, value) in [("fill", &style.fill), ("stroke", &style.stroke)] {
                if let Some(token) = pack_color_token(value) {
                    if !pack.tokens.contains_key(token) {
                        fail(format!(
                            "{label} style {field} refers to unknown token ${token}"
                        ));
                    } else {
                        let mut current = token;
                        for _ in 0..8 {
                            if !referenced_tokens.insert(current) {
                                break;
                            }
                            let Some(next) = pack
                                .tokens
                                .get(current)
                                .and_then(|value| value.strip_prefix('$'))
                            else {
                                break;
                            };
                            current = next;
                        }
                    }
                } else if !valid_color_literal(value) {
                    fail(format!(
                        "{label} style {field} {value:?} must be #rrggbb, paper, ink, auto or $token"
                    ));
                }
            }
            if !(style.stroke_width.is_finite()
                && style.stroke_width > 0.0
                && style.stroke_width <= 100.0)
            {
                fail(format!(
                    "{label} style stroke_width {} must be greater than 0 and at most 100",
                    style.stroke_width
                ));
            }
        }
    }

    for category in &pack.categories {
        if !used_categories.contains(category.id.as_str()) {
            warnings.push(format!("category {:?} has no shapes", category.id));
        }
    }
    for token in pack.tokens.keys() {
        if !referenced_tokens.contains(token.as_str()) {
            warnings.push(format!("token ${token} is not used by any shape style"));
        }
    }

    if problems.is_empty() {
        Ok(warnings)
    } else {
        Err(PackError { problems })
    }
}

fn validate_components(components: &Value, fail: &mut impl FnMut(String)) {
    let Some(object) = components.as_object() else {
        fail("components must be a crtalo-components library object".into());
        return;
    };
    match object.get("format").and_then(Value::as_str) {
        Some("crtalo-components") => {}
        other => fail(format!(
            "components.format is {other:?}; expected \"crtalo-components\""
        )),
    }
    match object.get("version").and_then(Value::as_u64) {
        Some(1) => {}
        other => fail(format!("components.version is {other:?}; expected 1")),
    }
}

fn check_name(what: &str, value: &str, fail: &mut impl FnMut(String)) {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_NAME_CHARS {
        fail(format!("{what} must be 1 to {MAX_NAME_CHARS} characters"));
    }
}

pub(crate) fn valid_pack_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn valid_slug(id: &str, max: usize) -> bool {
    !id.is_empty()
        && id.len() <= max
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_token_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn pack_color_token(value: &str) -> Option<&str> {
    value.strip_prefix('$').filter(|name| !name.is_empty())
}

fn valid_color_literal(value: &str) -> bool {
    if matches!(value, "paper" | "ink" | "auto" | "transparent") {
        return true;
    }
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_token_value(value: &str, tokens: &BTreeMap<String, String>, start: &str) -> bool {
    if valid_color_literal(value) {
        return true;
    }
    let Some(mut current) = value.strip_prefix('$') else {
        return false;
    };
    for _ in 0..8 {
        if current == start {
            return false;
        }
        let Some(next) = tokens.get(current) else {
            return false;
        };
        if valid_color_literal(next) {
            return true;
        }
        let Some(alias) = next.strip_prefix('$') else {
            return false;
        };
        current = alias;
    }
    false
}

#[derive(Clone, Copy, Debug)]
enum PathToken {
    Cmd(char),
    Num(f32),
}

fn tokenize_path(d: &str) -> Result<Vec<PathToken>, String> {
    let bytes = d.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            let c = b as char;
            if !matches!(
                c,
                'M' | 'm' | 'L' | 'l' | 'H' | 'h' | 'V' | 'v' | 'C' | 'c' | 'Q' | 'q' | 'Z' | 'z'
            ) {
                return Err(format!(
                    "unsupported path command '{c}' (use M L H V C Q Z)"
                ));
            }
            tokens.push(PathToken::Cmd(c));
            i += 1;
            continue;
        }
        if b == b'+' || b == b'-' || b == b'.' || b.is_ascii_digit() {
            let start = i;
            if matches!(b, b'+' | b'-') {
                i += 1;
            }
            let mut digits = 0usize;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                digits += 1;
            }
            if i < bytes.len() && bytes[i] == b'.' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                    digits += 1;
                }
            }
            if digits == 0 {
                return Err(format!("malformed number at byte {start}"));
            }
            if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                i += 1;
                if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                    i += 1;
                }
                let exp_start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i == exp_start {
                    return Err(format!("malformed exponent at byte {start}"));
                }
            }
            let text = &d[start..i];
            let number: f32 = text
                .parse()
                .map_err(|_| format!("malformed number {text:?}"))?;
            if !number.is_finite() {
                return Err(format!("number {text:?} is not finite"));
            }
            tokens.push(PathToken::Num(number));
            continue;
        }
        let ch = d[i..].chars().next().unwrap_or('?');
        return Err(format!("unexpected character {ch:?} in path"));
    }
    Ok(tokens)
}

fn check_coord(value: f32, cmd: char) -> Result<(), String> {
    if !(-0.1005..=1.1005).contains(&value) {
        return Err(format!(
            "command {cmd} coordinate {value:.4} is outside the unit box (-0.1..1.1)"
        ));
    }
    Ok(())
}

/// Checks the path subset: only M L H V C Q Z, numbers inside the unit box.
fn validate_path(d: &str) -> Result<(), String> {
    if d.trim().is_empty() {
        return Err("empty path data".into());
    }
    let tokens = tokenize_path(d)?;
    let mut index = 0usize;
    let mut current = (0.0f32, 0.0f32);
    let mut subpath_start = (0.0f32, 0.0f32);
    let mut first = true;
    let mut drew = false;
    while index < tokens.len() {
        let cmd = match tokens[index] {
            PathToken::Cmd(c) => {
                index += 1;
                c
            }
            PathToken::Num(_) => return Err("a command letter must precede path numbers".into()),
        };
        if first && !matches!(cmd, 'M' | 'm') {
            return Err("the first path command must be M or m".into());
        }
        first = false;
        if matches!(cmd, 'Z' | 'z') {
            current = subpath_start;
            drew = true;
            continue;
        }
        let arity = match cmd {
            'M' | 'm' | 'L' | 'l' => 2usize,
            'H' | 'h' | 'V' | 'v' => 1,
            'C' | 'c' => 6,
            'Q' | 'q' => 4,
            _ => unreachable!(),
        };
        let relative = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        let mut groups = 0usize;
        while index < tokens.len() && matches!(tokens[index], PathToken::Num(_)) {
            let mut numbers = [0.0f32; 6];
            for slot in numbers.iter_mut().take(arity) {
                match tokens.get(index) {
                    Some(PathToken::Num(number)) => {
                        *slot = *number;
                        index += 1;
                    }
                    _ => {
                        return Err(format!("command {cmd} needs {arity} numbers per group"));
                    }
                }
            }
            groups += 1;
            drew = true;
            let point = |dx: f32, dy: f32, cur: (f32, f32)| {
                if relative {
                    (cur.0 + dx, cur.1 + dy)
                } else {
                    (dx, dy)
                }
            };
            match upper {
                'M' => {
                    let p = point(numbers[0], numbers[1], current);
                    check_coord(p.0, cmd)?;
                    check_coord(p.1, cmd)?;
                    current = p;
                    if groups == 1 {
                        subpath_start = p;
                    }
                }
                'L' => {
                    let p = point(numbers[0], numbers[1], current);
                    check_coord(p.0, cmd)?;
                    check_coord(p.1, cmd)?;
                    current = p;
                }
                'H' => {
                    let x = if relative {
                        current.0 + numbers[0]
                    } else {
                        numbers[0]
                    };
                    check_coord(x, cmd)?;
                    check_coord(current.1, cmd)?;
                    current.0 = x;
                }
                'V' => {
                    let y = if relative {
                        current.1 + numbers[0]
                    } else {
                        numbers[0]
                    };
                    check_coord(current.0, cmd)?;
                    check_coord(y, cmd)?;
                    current.1 = y;
                }
                'C' => {
                    for pair in [(0, 1), (2, 3), (4, 5)] {
                        let p = point(numbers[pair.0], numbers[pair.1], current);
                        check_coord(p.0, cmd)?;
                        check_coord(p.1, cmd)?;
                    }
                    current = point(numbers[4], numbers[5], current);
                }
                'Q' => {
                    for pair in [(0, 1), (2, 3)] {
                        let p = point(numbers[pair.0], numbers[pair.1], current);
                        check_coord(p.0, cmd)?;
                        check_coord(p.1, cmd)?;
                    }
                    current = point(numbers[2], numbers[3], current);
                }
                _ => unreachable!(),
            }
        }
        if groups == 0 {
            return Err(format!("command {cmd} has no numbers"));
        }
    }
    if !drew {
        return Err("path has no drawing commands".into());
    }
    Ok(())
}
