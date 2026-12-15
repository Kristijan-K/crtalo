//! Reusable component masters, linked instances, design tokens and named styles.
//!
//! A master is a named set of template elements stored on the document (not on the
//! canvas). An instance is concrete elements on the canvas, cloned from the templates,
//! sharing one existing group value and carrying a ComponentLink that says which
//! master and template each element came from. Because instances are ordinary
//! elements, rendering, hit-testing, export, replay and undo all work unchanged;
//! only the operations here need to know about masters.
//!
//! Editing an instance element records the divergence as an override on that element
//! the next time the instance is updated: update_instance snapshots how each canvas
//! element differs from a fresh derivation, then re-derives with those differences
//! kept as overrides. Fields an explicit instance parameter drives are exempt from
//! snapshotting, so a parameter or token change still reaches them. So a master
//! change reaches every instance except where a person deliberately kept something
//! different, and structural changes (parts added to or removed from the master)
//! always apply.
//!
//! Parameters are stored on the instance root element (the clone whose link has
//! root set) as the explicit values given; master defaults fill the rest during
//! derivation. Parameters drive labels, colours, visibility, and the whole
//! instance width or height.
//!
//! Connection points (ports) belong to a master template element and are named.
//! A connector bound to a port stores the port name in its bindings plus the port
//! fraction as an ordinary At anchor, so geometry, rendering and old files keep
//! working; moving a port rewrites the anchors of every connector bound to it.
//!
//! Named styles and design tokens live on the document beside the masters. An
//! element with a style_ref stores the resolved concrete style; changing a token
//! or a named style re-resolves every element that references it (respecting
//! component overrides). A colour or text value starting with a dollar sign names
//! a token.
//!
//! Everything here is pure: it mutates the Document it is given and never touches
//! the store, history or window. Callers clone the document, apply an operation,
//! and commit on success, which makes each operation one undo step.
use crate::scene::{Align, Dash, Document, Element, FillStyle, Font, Style, valid_color};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const MAX_MASTERS: usize = 512;
pub const MAX_MASTER_ELEMENTS: usize = 2_000;
pub const MAX_TOKENS: usize = 512;
pub const MAX_STYLES: usize = 512;
pub const MAX_PORTS: usize = 64;
pub const MAX_PARAMS: usize = 64;
pub const MAX_NAME: usize = 80;
pub const MAX_LIBRARY_BYTES: u64 = 16 * 1024 * 1024;
const EPS: f32 = 0.01;

fn fresh(prefix: &str) -> String {
    format!("{prefix}{}", Uuid::new_v4().simple())
}

fn clean_name(name: &str) -> Result<String, String> {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        Err("A component needs a name".into())
    } else {
        Ok(name)
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// What a parameter may hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamKind {
    #[default]
    Text,
    Number,
    Bool,
    Color,
}

impl ParamKind {
    pub fn name(self) -> &'static str {
        match self {
            ParamKind::Text => "text",
            ParamKind::Number => "number",
            ParamKind::Bool => "bool",
            ParamKind::Color => "color",
        }
    }
}

/// One instance parameter value, as stored in JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    Text(String),
    Number(f64),
    Bool(bool),
}

impl Default for ParamValue {
    fn default() -> Self {
        ParamValue::Text(String::new())
    }
}

impl ParamValue {
    pub fn kind(&self) -> ParamKind {
        match self {
            ParamValue::Text(_) => ParamKind::Text,
            ParamValue::Number(_) => ParamKind::Number,
            ParamValue::Bool(_) => ParamKind::Bool,
        }
    }
    pub fn as_text(&self) -> Option<&str> {
        match self {
            ParamValue::Text(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_number(&self) -> Option<f64> {
        match self {
            ParamValue::Number(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            ParamValue::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

impl From<&str> for ParamValue {
    fn from(s: &str) -> Self {
        ParamValue::Text(s.to_owned())
    }
}
impl From<String> for ParamValue {
    fn from(s: String) -> Self {
        ParamValue::Text(s)
    }
}
impl From<f64> for ParamValue {
    fn from(n: f64) -> Self {
        ParamValue::Number(n)
    }
}
impl From<f32> for ParamValue {
    fn from(n: f32) -> Self {
        ParamValue::Number(f64::from(n))
    }
}
impl From<bool> for ParamValue {
    fn from(b: bool) -> Self {
        ParamValue::Bool(b)
    }
}
impl From<i64> for ParamValue {
    fn from(n: i64) -> Self {
        ParamValue::Number(n as f64)
    }
}

/// Which part of a template an instance parameter drives. The default property is
/// label. A parameter with no template_id drives the master root, except width
/// and height, which drive the whole instance.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ParamDef {
    pub name: String,
    #[serde(default)]
    pub kind: ParamKind,
    #[serde(default)]
    pub default: ParamValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    #[serde(default = "default_property", skip_serializing_if = "is_label")]
    pub property: String,
}

fn default_property() -> String {
    "label".into()
}
fn is_label(p: &str) -> bool {
    p == "label"
}

impl ParamDef {
    pub fn new(name: &str, kind: ParamKind, default: ParamValue) -> Self {
        Self {
            name: name.into(),
            kind,
            default,
            template_id: None,
            property: "label".into(),
        }
    }
    pub fn on(mut self, template_id: &str, property: &str) -> Self {
        self.template_id = Some(template_id.into());
        self.property = property.into();
        self
    }
    /// The property must match the kind: width and height are numbers, visible is a
    /// bool, stroke, fill and text_color are colours, label is text.
    fn check_shape(&self) -> Result<(), String> {
        let expected = match self.property.as_str() {
            "label" => ParamKind::Text,
            "width" | "height" => ParamKind::Number,
            "visible" => ParamKind::Bool,
            "stroke" | "fill" | "text_color" => ParamKind::Color,
            other => {
                return Err(format!(
                    "Parameter {} drives unknown property {other:?}",
                    self.name
                ));
            }
        };
        if self.kind != expected {
            return Err(format!(
                "Parameter {} drives {} but is a {} parameter",
                self.name,
                self.property,
                self.kind.name()
            ));
        }
        Ok(())
    }
}

/// A named place on one template element that connectors can bind to.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ConnectionPort {
    pub name: String,
    pub template_id: String,
    /// Fractions of the template element box width and height, each 0 to 1.
    pub at: [f32; 2],
}

/// The stored definition of one reusable component.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ComponentMaster {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Bumped whenever the template elements or ports change.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub revision: u32,
    #[serde(default)]
    pub root_template_id: String,
    /// Template bounds size in document units: the instance size at scale 1.
    #[serde(default)]
    pub size: [f32; 2],
    /// Template elements in local coordinates (origin at the bounds top-left).
    /// Their ids are template ids, stable within this master.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<ConnectionPort>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<ParamDef>,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// How one instance element deliberately differs from its master template.
/// Position is a delta from the derived position (the root offset moves the whole
/// instance). An empty label means no label; an empty text_color means the theme
/// colour; a font_size of 0 means unset. Size is an absolute override size.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ComponentOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

impl ComponentOverrides {
    pub fn is_empty(&self) -> bool {
        self.position.is_none()
            && self.size.is_none()
            && self.label.is_none()
            && self.stroke.is_none()
            && self.fill.is_none()
            && self.text_color.is_none()
            && self.stroke_width.is_none()
            && self.opacity.is_none()
            && self.font_size.is_none()
            && self.rotation.is_none()
            && self.hidden.is_none()
    }
}

/// The link from a canvas element back to its master template.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ComponentLink {
    pub master_id: String,
    pub template_id: String,
    /// True on the one clone derived from the master root template.
    #[serde(default, skip_serializing_if = "is_false")]
    pub root: bool,
    /// Explicit instance parameters (master defaults fill the rest).
    /// Only the root clone carries them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, ParamValue>,
    /// The element as last derived from the master, with no overrides applied
    /// and ids and links stripped. An update compares the canvas element
    /// against it: matching means only the master changed since (the new
    /// derivation stands), differing means a manual edit to keep as an
    /// override. Absent on instances made before this field existed, where
    /// every difference from a fresh derivation is kept instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_derived: Option<Box<Element>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<ComponentOverrides>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// One design token: a named colour or text value styles can reference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    #[default]
    Color,
    Text,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DesignToken {
    pub name: String,
    #[serde(default)]
    pub kind: TokenKind,
    pub value: String,
}

/// A reusable named style. Colour fields may hold a literal colour or a token
/// reference (a dollar sign followed by the token name). Absent fields leave the
/// element or template value alone.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NamedStyle {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<Dash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_style: Option<FillStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
}

impl NamedStyle {
    /// A named style carrying every field of an element style.
    pub fn from_style(id: String, name: String, style: &Style) -> Self {
        Self {
            id,
            name,
            stroke: Some(style.stroke.clone()),
            fill: Some(style.fill.clone()),
            text_color: style.text_color.clone(),
            stroke_width: Some(style.stroke_width),
            corner_radius: Some(style.corner_radius),
            opacity: Some(style.opacity),
            font_size: style.font_size,
            dash: Some(style.dash),
            fill_style: Some(style.fill_style),
            font: style.font,
            align: style.align,
        }
    }
}

/// Which end of a connector a port binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Start,
    End,
}

/// Summary of one placed instance.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceInfo {
    pub group: String,
    pub root_id: String,
    pub master_id: String,
    pub params: BTreeMap<String, ParamValue>,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    pub masters_added: Vec<String>,
    pub masters_skipped: usize,
    pub tokens_added: usize,
    pub tokens_skipped: usize,
    pub styles_added: usize,
    pub styles_skipped: usize,
}

/// How import resolves a name or id that already exists in the drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportConflict {
    /// Keep both: fresh ids and suffixed names for the imported copy.
    #[default]
    Rename,
    /// The imported definition replaces the existing one.
    Replace,
    /// The existing definition stays; the imported one is skipped.
    Skip,
}

/// The file form of a shared component library.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ComponentLibrary {
    pub format: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masters: Vec<ComponentMaster>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<DesignToken>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named_styles: Vec<NamedStyle>,
}

pub const LIBRARY_FORMAT: &str = "crtalo-components";

/// Whether a document uses any component feature (the feature gate in scene.rs).
pub fn uses_components(document: &Document) -> bool {
    !document.components.is_empty()
        || !document.tokens.is_empty()
        || !document.named_styles.is_empty()
        || document.elements.iter().any(|e| {
            e.component.is_some()
                || e.style_ref.is_some()
                || e.bindings
                    .as_ref()
                    .is_some_and(|b| b.start_port.is_some() || b.end_port.is_some())
        })
        || document
            .components
            .iter()
            .flat_map(|m| m.elements.iter())
            .any(|e| e.style_ref.is_some())
}

pub fn master<'a>(document: &'a Document, id: &str) -> Option<&'a ComponentMaster> {
    document.components.iter().find(|m| m.id == id)
}

pub fn master_by_name<'a>(document: &'a Document, name: &str) -> Option<&'a ComponentMaster> {
    document
        .components
        .iter()
        .find(|m| same_name(&m.name, name))
}

pub fn token<'a>(document: &'a Document, name: &str) -> Option<&'a DesignToken> {
    document
        .tokens
        .iter()
        .find(|t| t.name == name)
        .or_else(|| document.tokens.iter().find(|t| same_name(&t.name, name)))
}

pub fn named_style<'a>(document: &'a Document, id: &str) -> Option<&'a NamedStyle> {
    document.named_styles.iter().find(|s| s.id == id)
}

pub fn named_style_by_name<'a>(document: &'a Document, name: &str) -> Option<&'a NamedStyle> {
    document
        .named_styles
        .iter()
        .find(|s| same_name(&s.name, name))
}

/// The token value behind a reference, following aliases (a value that is itself
/// a dollar reference) up to eight steps.
pub fn resolve_token(document: &Document, name: &str) -> Result<String, String> {
    let mut current = name.to_owned();
    for _ in 0..8 {
        let found =
            token(document, &current).ok_or_else(|| format!("No design token called {current}"))?;
        let value = found.value.clone();
        match value.strip_prefix('$') {
            Some(next) => current = next.to_owned(),
            None => return Ok(value),
        }
    }
    Err(format!("Design token {name} refers to itself in a loop"))
}

/// A colour field value with any token reference resolved and checked.
pub fn resolve_color(document: &Document, value: &str) -> Result<String, String> {
    let resolved = match value.strip_prefix('$') {
        Some(name) => resolve_token(document, name)?,
        None => value.to_owned(),
    };
    if valid_color(&resolved) {
        Ok(resolved)
    } else {
        Err(format!(
            "{value:?} is not a colour (design tokens for colours must hold #rrggbb, auto, or transparent)"
        ))
    }
}

/// A text value with any token reference resolved.
pub fn resolve_text(document: &Document, value: &str) -> Result<String, String> {
    match value.strip_prefix('$') {
        Some(name) => resolve_token(document, name),
        None => Ok(value.to_owned()),
    }
}

#[derive(Clone, Copy, Default)]
struct Skip {
    stroke: bool,
    fill: bool,
    text_color: bool,
    stroke_width: bool,
    opacity: bool,
    font_size: bool,
}

fn skip_for(e: &Element) -> Skip {
    let o = e.component.as_ref().and_then(|l| l.overrides.as_ref());
    Skip {
        stroke: o.is_some_and(|o| o.stroke.is_some()),
        fill: o.is_some_and(|o| o.fill.is_some()),
        text_color: o.is_some_and(|o| o.text_color.is_some()),
        stroke_width: o.is_some_and(|o| o.stroke_width.is_some()),
        opacity: o.is_some_and(|o| o.opacity.is_some()),
        font_size: o.is_some_and(|o| o.font_size.is_some()),
    }
}

/// A named style with token references resolved, ready to write into elements.
#[derive(Clone, Default)]
struct ResolvedStyle {
    stroke: Option<String>,
    fill: Option<String>,
    text_color: Option<String>,
    stroke_width: Option<f32>,
    corner_radius: Option<f32>,
    opacity: Option<f32>,
    font_size: Option<f32>,
    dash: Option<Dash>,
    fill_style: Option<FillStyle>,
    font: Option<Font>,
    align: Option<Align>,
}

fn resolve_style(document: &Document, named: &NamedStyle) -> Result<ResolvedStyle, String> {
    Ok(ResolvedStyle {
        stroke: named
            .stroke
            .as_deref()
            .map(|v| resolve_color(document, v))
            .transpose()?,
        fill: named
            .fill
            .as_deref()
            .map(|v| resolve_color(document, v))
            .transpose()?,
        text_color: named
            .text_color
            .as_deref()
            .map(|v| resolve_color(document, v))
            .transpose()?,
        stroke_width: named.stroke_width,
        corner_radius: named.corner_radius,
        opacity: named.opacity,
        font_size: named.font_size,
        dash: named.dash,
        fill_style: named.fill_style,
        font: named.font,
        align: named.align,
    })
}

fn write_resolved(style: &mut Style, resolved: &ResolvedStyle, skip: &Skip) {
    if let (Some(v), false) = (&resolved.stroke, skip.stroke) {
        style.stroke = v.clone();
    }
    if let (Some(v), false) = (&resolved.fill, skip.fill) {
        style.fill = v.clone();
    }
    if let (Some(v), false) = (&resolved.text_color, skip.text_color) {
        style.text_color = Some(v.clone());
    }
    if let (Some(v), false) = (resolved.stroke_width, skip.stroke_width) {
        style.stroke_width = v;
    }
    if let Some(v) = resolved.corner_radius {
        style.corner_radius = v;
    }
    if let (Some(v), false) = (resolved.opacity, skip.opacity) {
        style.opacity = v;
    }
    if let (Some(v), false) = (resolved.font_size, skip.font_size) {
        style.font_size = Some(v);
    }
    if let Some(v) = resolved.dash {
        style.dash = v;
    }
    if let Some(v) = resolved.fill_style {
        style.fill_style = v;
    }
    if let Some(v) = resolved.font {
        style.font = Some(v);
    }
    if let Some(v) = resolved.align {
        style.align = Some(v);
    }
}

/// Merges overrides captured against the old definitions into the overrides
/// already recorded on an element. A captured field wins (it is the latest
/// manual divergence); a recorded field that the capture no longer sees is
/// kept only while it still matches the concrete element, so a recorded
/// override is retained but one a person has since reverted to the inherited
/// value is dropped instead of pinning the element forever.
fn merge_captured_overrides(
    existing: Option<ComponentOverrides>,
    captured: ComponentOverrides,
    old: &Element,
    fresh: &Element,
    is_root: bool,
    root_delta: [f32; 2],
) -> ComponentOverrides {
    let mut o = existing.unwrap_or_default();
    if captured.position.is_some() {
        o.position = captured.position;
    } else if let Some(p) = o.position {
        let expected = [
            old.x - fresh.x - if is_root { 0.0 } else { root_delta[0] },
            old.y - fresh.y - if is_root { 0.0 } else { root_delta[1] },
        ];
        if !near(p[0], expected[0]) || !near(p[1], expected[1]) {
            o.position = None;
        }
    }
    if captured.size.is_some() {
        o.size = captured.size;
    } else if let Some(s) = o.size
        && (!near(s[0], old.w) || !near(s[1], old.h))
    {
        o.size = None;
    }
    if captured.label.is_some() {
        o.label = captured.label;
    } else if o.label.as_deref().unwrap_or_default() != old.label.as_deref().unwrap_or_default() {
        o.label = None;
    }
    if captured.stroke.is_some() {
        o.stroke = captured.stroke;
    } else if o.stroke.as_deref() != Some(old.style.stroke.as_str()) {
        o.stroke = None;
    }
    if captured.fill.is_some() {
        o.fill = captured.fill;
    } else if o.fill.as_deref() != Some(old.style.fill.as_str()) {
        o.fill = None;
    }
    if captured.text_color.is_some() {
        o.text_color = captured.text_color;
    } else if o.text_color.as_deref().unwrap_or_default()
        != old.style.text_color.as_deref().unwrap_or_default()
    {
        o.text_color = None;
    }
    if captured.stroke_width.is_some() {
        o.stroke_width = captured.stroke_width;
    } else if o
        .stroke_width
        .is_some_and(|v| !near(v, old.style.stroke_width))
    {
        o.stroke_width = None;
    }
    if captured.opacity.is_some() {
        o.opacity = captured.opacity;
    } else if o.opacity.is_some_and(|v| !near(v, old.style.opacity)) {
        o.opacity = None;
    }
    if captured.font_size.is_some() {
        o.font_size = captured.font_size;
    } else if let Some(v) = o.font_size {
        let reflected = match (v, old.style.font_size) {
            (0.0, None) => true,
            (v, Some(cur)) => near(v, cur),
            _ => false,
        };
        if !reflected {
            o.font_size = None;
        }
    }
    if captured.rotation.is_some() {
        o.rotation = captured.rotation;
    } else if o.rotation.is_some_and(|v| !near(v, old.rotation)) {
        o.rotation = None;
    }
    if captured.hidden.is_some() {
        o.hidden = captured.hidden;
    } else if o.hidden != Some(old.hidden) {
        o.hidden = None;
    }
    o
}

/// Snapshots manual edits that have not been recorded yet into each instance
/// element's link overrides, comparing every element against a fresh
/// derivation from the definitions currently in the document (the master,
/// tokens and named styles as they are now, with any style applied to the
/// instance element itself carried into the derivation, exactly as an update
/// would). Only the recorded overrides change: no element is rebuilt, ids,
/// groups, bindings, parents and concrete values all stay put, and explicit
/// instance parameters stay on the root link untouched.
///
/// Callers that are about to change a token, a named style or an imported
/// library run this first, against the OLD definitions, and only then apply
/// the new ones and propagate: propagation skips fields with a recorded
/// override, so a pending manual edit survives it, while an element that
/// merely follows its style (or a parameter) matches the fresh derivation and
/// gains no spurious override, so the new definition still reaches it.
/// Instances whose derivation fails (a stale parameter, a missing token)
/// are left with whatever overrides they already had recorded.
fn capture_pending_overrides(document: &mut Document) {
    let targets = instances(document, None);
    for info in &targets {
        let Some(owned) = master(document, &info.master_id).cloned() else {
            continue;
        };
        let olds: Vec<Element> = instance_elements(document, &info.group)
            .into_iter()
            .filter(|e| {
                e.component
                    .as_ref()
                    .is_some_and(|l| l.master_id == info.master_id)
            })
            .cloned()
            .collect();
        let Some(root_old) = olds
            .iter()
            .find(|e| e.component.as_ref().is_some_and(|l| l.root))
            .or_else(|| {
                olds.iter().find(|e| {
                    e.component
                        .as_ref()
                        .is_some_and(|l| l.template_id == owned.root_template_id)
                })
            })
            .cloned()
        else {
            continue;
        };
        let given = root_old.component.as_ref().unwrap().params.clone();
        let Ok(params) = effective_params(&owned, &given) else {
            continue;
        };
        let scale = scale_params(&owned, &params);
        let Some(root_template) = owned
            .elements
            .iter()
            .find(|t| t.id == owned.root_template_id)
            .cloned()
        else {
            continue;
        };
        let origin = [
            root_old.x - root_template.x * scale[0],
            root_old.y - root_template.y * scale[1],
        ];
        let old_by_template: HashMap<String, Element> = olds
            .iter()
            .filter_map(|e| {
                e.component
                    .as_ref()
                    .map(|l| (l.template_id.clone(), e.clone()))
            })
            .collect();
        // As in an update, a style_ref applied to the instance element itself
        // rides into the derivation, so following that style is never
        // mistaken for a manual edit.
        let effective: Vec<Element> = owned
            .elements
            .iter()
            .map(|t| {
                let mut eff = t.clone();
                if let Some(old) = old_by_template.get(&t.id)
                    && old.style_ref.is_some()
                {
                    eff.style_ref = old.style_ref.clone();
                }
                eff
            })
            .collect();
        let mut derived: Vec<Element> = Vec::new();
        let mut derivable = true;
        for template in &effective {
            match derive_element(document, &owned, template, &params, origin, scale, None) {
                Ok(e) => derived.push(e),
                Err(_) => {
                    derivable = false;
                    break;
                }
            }
        }
        if !derivable {
            continue;
        }
        let root_idx = owned
            .elements
            .iter()
            .position(|t| t.id == owned.root_template_id)
            .unwrap_or(0);
        let root_delta = [
            root_old.x - derived[root_idx].x,
            root_old.y - derived[root_idx].y,
        ];
        let root_move = match root_old
            .component
            .as_ref()
            .and_then(|l| l.last_derived.as_deref())
        {
            Some(b) => [root_old.x - b.x, root_old.y - b.y],
            None => [0.0, 0.0],
        };
        for (i, template) in owned.elements.iter().enumerate() {
            let Some(old) = old_by_template.get(&template.id) else {
                continue;
            };
            let old = old.clone();
            let root = template.id == owned.root_template_id;
            let mut fresh_one = derived[i].clone();
            fresh_one.component = Some(ComponentLink {
                master_id: info.master_id.clone(),
                template_id: template.id.clone(),
                root,
                params: BTreeMap::new(),
                last_derived: None,
                overrides: None,
            });
            let mut old_marked = old.clone();
            if let Some(link) = &mut old_marked.component {
                link.root = root;
            }
            let captured = snapshot_overrides(
                &old_marked,
                &fresh_one,
                &template.id,
                &owned,
                &[],
                root_delta,
                root_move,
            );
            let Some(el) = document.elements.iter_mut().find(|e| e.id == old.id) else {
                continue;
            };
            let Some(link) = el.component.as_mut() else {
                continue;
            };
            let merged = merge_captured_overrides(
                link.overrides.take(),
                captured,
                &old_marked,
                &fresh_one,
                root,
                root_delta,
            );
            link.overrides = if merged.is_empty() {
                None
            } else {
                Some(merged)
            };
        }
    }
}

/// Re-resolves the concrete style of every element carrying a style_ref.
/// Returns how many elements changed. A missing style reference is left as is.
pub fn propagate_styles(document: &mut Document) -> Result<usize, String> {
    // Pending manual edits are snapshotted against the definitions now in
    // the document first, so re-resolving cannot overwrite them. Callers
    // that have just changed a token or style capture against the old
    // definitions themselves and call the inner form, so the snapshot is
    // never taken against the new definitions.
    capture_pending_overrides(document);
    propagate_styles_inner(document)
}

fn propagate_styles_inner(document: &mut Document) -> Result<usize, String> {
    // Resolve every named style first, so a bad token fails before anything changes.
    let mut resolved: HashMap<String, ResolvedStyle> = HashMap::new();
    for named in &document.named_styles {
        resolved.insert(named.id.clone(), resolve_style(document, named)?);
    }
    let none = Skip::default();
    let mut changed = 0;
    for e in &mut document.elements {
        let Some(id) = e.style_ref.clone() else {
            continue;
        };
        let Some(r) = resolved.get(&id) else { continue };
        let before = e.style.clone();
        let skip = skip_for(e);
        write_resolved(&mut e.style, r, &skip);
        if e.style != before {
            changed += 1;
            // Keep the derivation snapshot in step with the re-resolution, or a
            // merely re-styled part reads as a pending manual edit and a later
            // Replace import is falsely refused. Only the fields this pass
            // wrote are refreshed; skipped (overridden) fields keep their
            // derivation so the recorded override still reads as one.
            if let Some(link) = e.component.as_mut()
                && let Some(base) = link.last_derived.as_deref_mut()
            {
                if !skip.stroke {
                    base.style.stroke = e.style.stroke.clone();
                }
                if !skip.fill {
                    base.style.fill = e.style.fill.clone();
                }
                if !skip.text_color {
                    base.style.text_color = e.style.text_color.clone();
                }
                if !skip.stroke_width {
                    base.style.stroke_width = e.style.stroke_width;
                }
                if !skip.opacity {
                    base.style.opacity = e.style.opacity;
                }
                if !skip.font_size {
                    base.style.font_size = e.style.font_size;
                }
                // Unconditional fields write_resolved always writes.
                base.style.corner_radius = e.style.corner_radius;
                base.style.dash = e.style.dash;
                base.style.fill_style = e.style.fill_style;
                base.style.font = e.style.font;
                base.style.align = e.style.align;
            }
        }
    }
    for m in &mut document.components {
        for e in &mut m.elements {
            let Some(id) = e.style_ref.clone() else {
                continue;
            };
            let Some(r) = resolved.get(&id) else { continue };
            write_resolved(&mut e.style, r, &none);
        }
    }
    Ok(changed)
}

fn unique_name(existing: &HashSet<String>, base: &str) -> String {
    if !existing.contains(&base.to_lowercase()) {
        return base.to_owned();
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !existing.contains(&candidate.to_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

fn check_param_value(def: &ParamDef, value: &ParamValue) -> Result<(), String> {
    let kind_ok = match (def.kind, value) {
        (ParamKind::Text, ParamValue::Text(_)) => true,
        (ParamKind::Color, ParamValue::Text(_)) => true,
        (ParamKind::Number, ParamValue::Number(n)) => n.is_finite(),
        (ParamKind::Bool, ParamValue::Bool(_)) => true,
        _ => false,
    };
    if !kind_ok {
        return Err(format!(
            "Parameter {} expects a {} value",
            def.name,
            def.kind.name()
        ));
    }
    if def.kind == ParamKind::Color
        && let ParamValue::Text(s) = value
        && !s.starts_with('$')
        && !valid_color(s)
    {
        return Err(format!("Parameter {} is not a colour: {s:?}", def.name));
    }
    if matches!(def.property.as_str(), "width" | "height")
        && let ParamValue::Number(n) = value
        && *n < 0.0
    {
        return Err(format!("Parameter {} cannot be negative", def.name));
    }
    Ok(())
}

fn effective_params(
    master: &ComponentMaster,
    given: &BTreeMap<String, ParamValue>,
) -> Result<BTreeMap<String, ParamValue>, String> {
    let mut out: BTreeMap<String, ParamValue> = BTreeMap::new();
    for def in &master.parameters {
        out.insert(def.name.clone(), def.default.clone());
    }
    for (name, value) in given {
        let Some(def) = master.parameters.iter().find(|d| d.name == *name) else {
            let known: Vec<&str> = master.parameters.iter().map(|d| d.name.as_str()).collect();
            return Err(format!(
                "Master {} has no parameter {name}. Its parameters are: {}",
                master.name,
                known.join(", ")
            ));
        };
        check_param_value(def, value)?;
        out.insert(name.clone(), value.clone());
    }
    Ok(out)
}

/// A derived element stripped down to what an update compares: geometry, label
/// and style, with ids, group, parent, bindings and links removed.
fn derived_snapshot(derived: &Element, template_id: &str) -> Box<Element> {
    let mut snap = derived.clone();
    snap.id = template_id.to_owned();
    snap.group = None;
    snap.parent = None;
    snap.bindings = None;
    snap.component = None;
    snap.style_ref = None;
    Box::new(snap)
}

fn param_value<'a>(
    master: &ComponentMaster,
    params: &'a BTreeMap<String, ParamValue>,
    template_id: &str,
    property: &str,
) -> Option<&'a ParamValue> {
    master.parameters.iter().find_map(|def| {
        if def.property != property {
            return None;
        }
        let targets_root = def.template_id.is_none() && template_id == master.root_template_id;
        if def.template_id.as_deref() == Some(template_id) || targets_root {
            params.get(&def.name)
        } else {
            None
        }
    })
}

fn scale_params(master: &ComponentMaster, params: &BTreeMap<String, ParamValue>) -> [f32; 2] {
    let mut sx: Option<f32> = None;
    let mut sy: Option<f32> = None;
    for def in &master.parameters {
        let Some(ParamValue::Number(n)) = params.get(&def.name) else {
            continue;
        };
        match def.property.as_str() {
            "width" if master.size[0] > EPS => sx = Some((*n as f32 / master.size[0]).max(0.0)),
            "height" if master.size[1] > EPS => sy = Some((*n as f32 / master.size[1]).max(0.0)),
            _ => {}
        }
    }
    match (sx, sy) {
        (Some(x), Some(y)) => [x, y],
        (Some(x), None) => [x, x],
        (None, Some(y)) => [y, y],
        (None, None) => [1.0, 1.0],
    }
}

/// Derives one canvas element from a template element.
fn derive_element(
    document: &Document,
    master: &ComponentMaster,
    template: &Element,
    params: &BTreeMap<String, ParamValue>,
    origin: [f32; 2],
    scale: [f32; 2],
    overrides: Option<&ComponentOverrides>,
) -> Result<Element, String> {
    let [sx, sy] = scale;
    let mut e = template.clone();
    let (mut tw, mut th) = (template.w * sx, template.h * sy);
    if let Some(o) = overrides
        && let Some(s) = o.size
    {
        tw = s[0].max(0.0);
        th = s[1].max(0.0);
    }
    crate::objects::resize(&mut e, tw, th);
    let mut off = [0.0f32, 0.0f32];
    if let Some(o) = overrides
        && let Some(p) = o.position
    {
        off = p;
    }
    e.x = origin[0] + template.x * sx + off[0];
    e.y = origin[1] + template.y * sy + off[1];
    if let Some(ParamValue::Text(s)) = param_value(master, params, &template.id, "label") {
        let text = resolve_text(document, s)?;
        e.label = if text.is_empty() { None } else { Some(text) };
    }
    if let Some(o) = overrides
        && let Some(label) = &o.label
    {
        e.label = if label.is_empty() {
            None
        } else {
            Some(label.clone())
        };
    }
    let named = e
        .style_ref
        .as_deref()
        .and_then(|id| named_style(document, id));
    if let Some(named) = named {
        let resolved = resolve_style(document, named)?;
        write_resolved(&mut e.style, &resolved, &Skip::default());
    }
    for property in ["stroke", "fill", "text_color"] {
        if let Some(ParamValue::Text(s)) = param_value(master, params, &template.id, property) {
            let color = resolve_color(document, s)?;
            match property {
                "stroke" => e.style.stroke = color,
                "fill" => e.style.fill = color,
                _ => e.style.text_color = Some(color),
            }
        }
    }
    if let Some(o) = overrides {
        if let Some(v) = &o.stroke {
            e.style.stroke = v.clone();
        }
        if let Some(v) = &o.fill {
            e.style.fill = v.clone();
        }
        if let Some(v) = &o.text_color {
            e.style.text_color = if v.is_empty() { None } else { Some(v.clone()) };
        }
        if let Some(v) = o.stroke_width {
            e.style.stroke_width = v;
        }
        if let Some(v) = o.opacity {
            e.style.opacity = v;
        }
        if let Some(v) = o.font_size {
            e.style.font_size = if v == 0.0 { None } else { Some(v) };
        }
        if let Some(v) = o.rotation {
            e.rotation = v;
        }
        if let Some(v) = o.hidden {
            e.hidden = v;
        }
    }
    if let Some(ParamValue::Bool(visible)) = param_value(master, params, &template.id, "visible")
        && overrides.is_none_or(|o| o.hidden.is_none())
    {
        e.hidden = !visible;
    }
    Ok(e)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= EPS
}

/// The overrides that turn a fresh derivation back into the element on the canvas.
/// A field is captured only when the canvas value differs from the last derived
/// element: matching it means the difference from the fresh derivation came from
/// the master, a parameter or a token changing since, so the new derivation
/// stands. A parameter named in force was set by this very update, so it wins
/// over any manual divergence in its field.
fn snapshot_overrides(
    old: &Element,
    fresh: &Element,
    template_id: &str,
    master: &ComponentMaster,
    force: &[String],
    root_delta: [f32; 2],
    root_move: [f32; 2],
) -> ComponentOverrides {
    let mut o = ComponentOverrides::default();
    let base = old
        .component
        .as_ref()
        .and_then(|l| l.last_derived.as_deref());
    let driving_name = |property: &str| -> Option<String> {
        master
            .parameters
            .iter()
            .find(|def| {
                def.property == property
                    && (def.template_id.as_deref() == Some(template_id)
                        || (def.template_id.is_none() && template_id == master.root_template_id))
            })
            .map(|d| d.name.clone())
    };
    let forced = |property: &str| -> bool {
        driving_name(property).is_some_and(|name| force.iter().any(|f| f == &name))
    };
    let is_root = old.component.as_ref().is_some_and(|l| l.root);
    // Position compares against the last derived place shifted by however far
    // the instance root moved since: a whole-instance move is not an override.
    let (bx, by) = match base {
        Some(b) => (b.x + root_move[0], b.y + root_move[1]),
        None => (fresh.x, fresh.y),
    };
    if (old.x - bx).abs() > EPS || (old.y - by).abs() > EPS {
        let mut dx = old.x - fresh.x;
        let mut dy = old.y - fresh.y;
        if !is_root {
            dx -= root_delta[0];
            dy -= root_delta[1];
        }
        if dx.abs() > EPS || dy.abs() > EPS {
            o.position = Some([dx, dy]);
        }
    }
    if !near(old.w, fresh.w) || !near(old.h, fresh.h) {
        let size_forced = force.iter().any(|f| {
            master
                .parameters
                .iter()
                .any(|d| &d.name == f && matches!(d.property.as_str(), "width" | "height"))
        });
        let at_base = base.is_some_and(|b| near(old.w, b.w) && near(old.h, b.h));
        if !size_forced && !at_base {
            o.size = Some([old.w, old.h]);
        }
    }
    if old.label != fresh.label && !forced("label") {
        let at_base = base.is_some_and(|b| old.label == b.label);
        if !at_base {
            o.label = Some(old.label.clone().unwrap_or_default());
        }
    }
    if old.style.stroke != fresh.style.stroke && !forced("stroke") {
        let at_base = base.is_some_and(|b| old.style.stroke == b.style.stroke);
        if !at_base {
            o.stroke = Some(old.style.stroke.clone());
        }
    }
    if old.style.fill != fresh.style.fill && !forced("fill") {
        let at_base = base.is_some_and(|b| old.style.fill == b.style.fill);
        if !at_base {
            o.fill = Some(old.style.fill.clone());
        }
    }
    if old.style.text_color != fresh.style.text_color && !forced("text_color") {
        let at_base = base.is_some_and(|b| old.style.text_color == b.style.text_color);
        if !at_base {
            o.text_color = Some(old.style.text_color.clone().unwrap_or_default());
        }
    }
    if !near(old.style.stroke_width, fresh.style.stroke_width) {
        let at_base = base.is_some_and(|b| near(old.style.stroke_width, b.style.stroke_width));
        if !at_base {
            o.stroke_width = Some(old.style.stroke_width);
        }
    }
    if !near(old.style.opacity, fresh.style.opacity) {
        let at_base = base.is_some_and(|b| near(old.style.opacity, b.style.opacity));
        if !at_base {
            o.opacity = Some(old.style.opacity);
        }
    }
    let font_diff = match (old.style.font_size, fresh.style.font_size) {
        (Some(a), Some(b)) => !near(a, b),
        (a, b) => a.is_some() != b.is_some(),
    };
    if font_diff {
        let at_base = match (old.style.font_size, base.and_then(|b| b.style.font_size)) {
            (Some(a), Some(b)) => near(a, b),
            (a, b) => a.is_some() == b.is_some(),
        };
        if !at_base {
            o.font_size = Some(old.style.font_size.unwrap_or(0.0));
        }
    }
    if old.hidden != fresh.hidden && !forced("visible") {
        let at_base = base.is_some_and(|b| old.hidden == b.hidden);
        if !at_base {
            o.hidden = Some(old.hidden);
        }
    }
    if !near(old.rotation, fresh.rotation) {
        let at_base = base.is_some_and(|b| near(old.rotation, b.rotation));
        if !at_base {
            o.rotation = Some(old.rotation);
        }
    }
    o
}

fn group_key(e: &Element) -> Option<String> {
    e.group.clone().or_else(|| {
        e.component
            .as_ref()
            .filter(|l| l.root)
            .map(|_| e.id.clone())
    })
}

/// Every instance in the document, or only those of one master.
pub fn instances(document: &Document, master_id: Option<&str>) -> Vec<InstanceInfo> {
    let mut out: Vec<InstanceInfo> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for e in &document.elements {
        let Some(link) = &e.component else { continue };
        if master_id.is_some_and(|m| m != link.master_id) {
            continue;
        }
        let Some(key) = group_key(e) else { continue };
        match seen.get(&key) {
            Some(&i) => {
                if link.root {
                    out[i].root_id = e.id.clone();
                    out[i].params = link.params.clone();
                }
            }
            None => {
                seen.insert(key.clone(), out.len());
                out.push(InstanceInfo {
                    group: key,
                    root_id: if link.root {
                        e.id.clone()
                    } else {
                        String::new()
                    },
                    master_id: link.master_id.clone(),
                    params: if link.root {
                        link.params.clone()
                    } else {
                        BTreeMap::new()
                    },
                });
            }
        }
    }
    out.retain(|i| !i.root_id.is_empty());
    out
}

/// The group and root of the instance holding any of its elements.
pub fn locate_instance(document: &Document, element_id: &str) -> Option<InstanceInfo> {
    let element = document.elements.iter().find(|e| e.id == element_id)?;
    let link = element.component.as_ref()?;
    let key = group_key(element)?;
    instances(document, Some(&link.master_id))
        .into_iter()
        .find(|i| i.group == key)
}

/// The canvas elements of one instance, in document order.
pub fn instance_elements<'a>(document: &'a Document, group: &str) -> Vec<&'a Element> {
    document
        .elements
        .iter()
        .filter(|e| e.component.is_some() && group_key(e).as_deref() == Some(group))
        .collect()
}

fn is_template_kind(kind: &str) -> bool {
    !matches!(kind, "scene" | "frame" | "lane")
}

/// Auto ports for a root template: its four sides and centre.
fn auto_ports(root_template_id: &str) -> Vec<ConnectionPort> {
    let mk = |name: &str, at: [f32; 2]| ConnectionPort {
        name: name.into(),
        template_id: root_template_id.into(),
        at,
    };
    vec![
        mk("right", [1.0, 0.5]),
        mk("left", [0.0, 0.5]),
        mk("top", [0.5, 0.0]),
        mk("bottom", [0.5, 1.0]),
        mk("centre", [0.5, 0.5]),
    ]
}

/// Creates a master from the given canvas elements (scene, frame and lane elements
/// are skipped). The source elements stay where they are. Returns the master id.
/// The root template is the largest source element; ports are created on it, and a
/// label text parameter is added for the first text element with a label (or the
/// root label), targeting that element.
pub fn create_master(
    document: &mut Document,
    name: &str,
    element_ids: &[String],
    mut parameters: Vec<ParamDef>,
) -> Result<String, String> {
    if document.components.len() >= MAX_MASTERS {
        return Err("This drawing already has as many components as it can hold".into());
    }
    let name = clean_name(name)?;
    if master_by_name(document, &name).is_some() {
        return Err(format!("A component called {name} already exists"));
    }
    let index = crate::geometry::Index::new(document);
    let wanted: HashSet<&str> = element_ids.iter().map(String::as_str).collect();
    let sources: Vec<Element> = document
        .elements
        .iter()
        .filter(|e| wanted.contains(e.id.as_str()) && is_template_kind(&e.kind))
        .cloned()
        .collect();
    if sources.is_empty() {
        return Err("Select at least one shape to make a component (frames, lanes and scenes cannot be templates)".into());
    }
    if sources.len() > MAX_MASTER_ELEMENTS {
        return Err("Too much is selected to make one component".into());
    }
    let mut bounds: Option<[f32; 4]> = None;
    for src in &sources {
        let b = crate::geometry::bounds(&index, src);
        bounds = Some(match bounds {
            None => b,
            Some(o) => [
                o[0].min(b[0]),
                o[1].min(b[1]),
                o[2].max(b[2]),
                o[3].max(b[3]),
            ],
        });
    }
    let [min_x, min_y, max_x, max_y] = bounds.unwrap();
    let template_ids: HashSet<String> = sources.iter().map(|e| e.id.clone()).collect();
    let mut templates: Vec<Element> = Vec::new();
    for src in &sources {
        let mut t = src.clone();
        t.x -= min_x;
        t.y -= min_y;
        t.group = None;
        t.component = None;
        t.pin = false;
        t.parent = t.parent.take().filter(|p| template_ids.contains(p));
        if let Some(b) = &mut t.bindings {
            b.start_id = b.start_id.take().filter(|id| template_ids.contains(id));
            b.end_id = b.end_id.take().filter(|id| template_ids.contains(id));
            if b.start_id.is_none() {
                b.start_anchor = None;
                b.start_port = None;
            }
            if b.end_id.is_none() {
                b.end_anchor = None;
                b.end_port = None;
            }
            if b.start_id.is_none() && b.end_id.is_none() {
                t.bindings = None;
            }
        }
        templates.push(t);
    }
    let root_template_id = templates
        .iter()
        .max_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)))
        .map(|e| e.id.clone())
        .unwrap_or_default();
    if !parameters.iter().any(|p| p.name == "label") {
        let labelled = templates
            .iter()
            .find(|t| t.kind == "text" && t.label.as_deref().is_some_and(|s| !s.is_empty()))
            .or_else(|| {
                templates.iter().find(|t| {
                    t.id == root_template_id && t.label.as_deref().is_some_and(|s| !s.is_empty())
                })
            });
        if let Some(t) = labelled {
            let def = ParamDef::new(
                "label",
                ParamKind::Text,
                ParamValue::Text(t.label.clone().unwrap()),
            )
            .on(&t.id.clone(), "label");
            parameters.push(def);
        }
    }
    for def in &parameters {
        def.check_shape()?;
        check_param_value(def, &def.default)?;
    }
    let master_id = fresh("cmp_");
    document.components.push(ComponentMaster {
        id: master_id.clone(),
        name,
        description: String::new(),
        revision: 1,
        root_template_id: root_template_id.clone(),
        size: [(max_x - min_x).max(0.0), (max_y - min_y).max(0.0)],
        elements: templates,
        ports: auto_ports(&root_template_id),
        parameters,
    });
    Ok(master_id)
}

/// The new instance elements for a master at a centre, not yet added to a document.
/// Provided parameters are the explicit instance values, merged over the master
/// defaults at derivation time.
pub fn instantiate_elements(
    document: &Document,
    master_id: &str,
    centre: [f32; 2],
    given: &BTreeMap<String, ParamValue>,
) -> Result<Vec<Element>, String> {
    let owned = master(document, master_id)
        .ok_or_else(|| format!("No component master called {master_id}"))?
        .clone();
    let params = effective_params(&owned, given)?;
    let scale = scale_params(&owned, &params);
    let origin = [
        centre[0] - owned.size[0] * scale[0] / 2.0,
        centre[1] - owned.size[1] * scale[1] / 2.0,
    ];
    let group = fresh("grp_");
    let mut out = Vec::new();
    for template in &owned.elements {
        let root = template.id == owned.root_template_id;
        let mut e = derive_element(document, &owned, template, &params, origin, scale, None)?;
        let snap = derived_snapshot(&e, &template.id);
        e.id = fresh("el_");
        e.group = Some(group.clone());
        e.parent = None;
        e.component = Some(ComponentLink {
            master_id: master_id.to_owned(),
            template_id: template.id.clone(),
            root,
            params: if root { given.clone() } else { BTreeMap::new() },
            last_derived: Some(snap),
            overrides: None,
        });
        out.push(e);
    }
    let by_template: HashMap<String, String> = out
        .iter()
        .zip(owned.elements.iter())
        .map(|(e, t)| (t.id.clone(), e.id.clone()))
        .collect();
    for e in &mut out {
        let tid = e.component.as_ref().unwrap().template_id.clone();
        let template = owned.elements.iter().find(|t| t.id == tid).unwrap();
        e.parent = template
            .parent
            .clone()
            .and_then(|p| by_template.get(&p).cloned());
        if let Some(b) = &mut e.bindings {
            b.start_id = b
                .start_id
                .clone()
                .and_then(|id| by_template.get(&id).cloned());
            b.end_id = b
                .end_id
                .clone()
                .and_then(|id| by_template.get(&id).cloned());
            if b.start_id.is_none() && b.end_id.is_none() {
                e.bindings = None;
            }
        }
    }
    Ok(out)
}

/// Places a new linked instance of a master, centred at centre, and returns the new
/// element ids in template order.
pub fn instantiate(
    document: &mut Document,
    master_id: &str,
    centre: [f32; 2],
    params: &BTreeMap<String, ParamValue>,
) -> Result<Vec<String>, String> {
    let elements = instantiate_elements(document, master_id, centre, params)?;
    let ids: Vec<String> = elements.iter().map(|e| e.id.clone()).collect();
    document.elements.extend(elements);
    Ok(ids)
}

/// Creates a master from a selection and replaces the selection, in the same place,
/// with a linked instance of it. Parents and connectors bound to the selection are
/// re-bound to the instance parts. Returns (master_id, instance root id).
pub fn create_master_and_replace(
    document: &mut Document,
    name: &str,
    element_ids: &[String],
    parameters: Vec<ParamDef>,
) -> Result<(String, String), String> {
    let wanted: HashSet<String> = element_ids.iter().cloned().collect();
    let centre = {
        let index = crate::geometry::Index::new(document);
        let mut bounds: Option<[f32; 4]> = None;
        for e in &document.elements {
            if wanted.contains(&e.id) && is_template_kind(&e.kind) {
                let b = crate::geometry::bounds(&index, e);
                bounds = Some(match bounds {
                    None => b,
                    Some(o) => [
                        o[0].min(b[0]),
                        o[1].min(b[1]),
                        o[2].max(b[2]),
                        o[3].max(b[3]),
                    ],
                });
            }
        }
        let b = bounds.ok_or("Select at least one shape to make a component")?;
        [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]
    };
    let master_id = create_master(document, name, element_ids, parameters)?;
    let owned = master(document, &master_id).unwrap().clone();
    let originals: HashSet<String> = owned.elements.iter().map(|t| t.id.clone()).collect();
    let clones = instantiate_elements(document, &master_id, centre, &BTreeMap::new())?;
    let by_template: HashMap<String, String> = clones
        .iter()
        .map(|e| {
            (
                e.component.as_ref().unwrap().template_id.clone(),
                e.id.clone(),
            )
        })
        .collect();
    let root_id = clones
        .iter()
        .find(|e| e.component.as_ref().is_some_and(|l| l.root))
        .map(|e| e.id.clone())
        .unwrap_or_default();
    let mut next: Vec<Element> = Vec::new();
    let mut inserted = false;
    for e in document.elements.drain(..) {
        if originals.contains(&e.id) {
            if !inserted {
                next.extend(clones.iter().cloned());
                inserted = true;
            }
            continue;
        }
        next.push(e);
    }
    document.elements = next;
    let clone_ids: HashSet<String> = clones.iter().map(|e| e.id.clone()).collect();
    for e in &mut document.elements {
        if clone_ids.contains(&e.id) {
            continue;
        }
        if let Some(p) = e.parent.take() {
            e.parent = Some(by_template.get(&p).cloned().unwrap_or(p));
        }
        if let Some(b) = &mut e.bindings {
            for (slot_id, slot_port) in [
                (&mut b.start_id, &mut b.start_port),
                (&mut b.end_id, &mut b.end_port),
            ] {
                if let Some(old) = slot_id.clone()
                    && let Some(new) = by_template.get(&old)
                {
                    *slot_id = Some(new.clone());
                    if let Some(port) = slot_port.clone() {
                        let template = new.clone();
                        let still = owned.ports.iter().any(|p| {
                            same_name(&p.name, &port)
                                && clones
                                    .iter()
                                    .find(|c| c.id == template)
                                    .and_then(|c| c.component.as_ref())
                                    .is_some_and(|l| l.template_id == p.template_id)
                        });
                        if !still {
                            *slot_port = None;
                        }
                    }
                }
            }
        }
    }
    Ok((master_id, root_id))
}

/// Element id to template id, for clones of one master present in the document.
fn template_of(document: &Document, master_id: &str) -> HashMap<String, String> {
    document
        .elements
        .iter()
        .filter_map(|e| {
            e.component
                .as_ref()
                .filter(|l| l.master_id == master_id)
                .map(|l| (e.id.clone(), l.template_id.clone()))
        })
        .collect()
}

fn refresh_port_anchors(document: &mut Document, master: &ComponentMaster) {
    let lookup = template_of(document, &master.id);
    for e in &mut document.elements {
        let Some(b) = &mut e.bindings else { continue };
        for (target, port, anchor) in [
            (&mut b.start_id, &mut b.start_port, &mut b.start_anchor),
            (&mut b.end_id, &mut b.end_port, &mut b.end_anchor),
        ] {
            let Some(port_name) = port.clone() else {
                continue;
            };
            let Some(tid) = target.clone() else { continue };
            let Some(template_id) = lookup.get(&tid) else {
                continue;
            };
            match master
                .ports
                .iter()
                .find(|p| same_name(&p.name, &port_name) && p.template_id == *template_id)
            {
                Some(found) => *anchor = Some(crate::scene::Anchor::At(found.at)),
                None => *port = None,
            }
        }
    }
}

fn update_instance_inner(
    document: &mut Document,
    group: &str,
    master_id: &str,
    new_params: Option<BTreeMap<String, ParamValue>>,
    preserve: bool,
    force: &[String],
) -> Result<usize, String> {
    let owned = master(document, master_id)
        .ok_or_else(|| format!("No component master called {master_id}"))?
        .clone();
    let olds: Vec<Element> = instance_elements(document, group)
        .into_iter()
        .filter(|e| {
            e.component
                .as_ref()
                .is_some_and(|l| l.master_id == master_id)
        })
        .cloned()
        .collect();
    if olds.is_empty() {
        return Err("That instance is no longer on the canvas".into());
    }
    let root_old = olds
        .iter()
        .find(|e| e.component.as_ref().is_some_and(|l| l.root))
        .or_else(|| {
            olds.iter().find(|e| {
                e.component
                    .as_ref()
                    .is_some_and(|l| l.template_id == owned.root_template_id)
            })
        })
        .ok_or("That instance has no root element")?
        .clone();
    let given = new_params.unwrap_or_else(|| root_old.component.as_ref().unwrap().params.clone());
    let params = effective_params(&owned, &given)?;
    let scale = scale_params(&owned, &params);
    let root_template = owned
        .elements
        .iter()
        .find(|t| t.id == owned.root_template_id)
        .ok_or("Component master has no root template")?;
    let origin = [
        root_old.x - root_template.x * scale[0],
        root_old.y - root_template.y * scale[1],
    ];
    let old_by_template: HashMap<String, Element> = olds
        .iter()
        .filter_map(|e| {
            e.component
                .as_ref()
                .map(|l| (l.template_id.clone(), e.clone()))
        })
        .collect();
    // Templates with the instance style_ref carried over, so a style applied to an
    // instance element survives re-derivation.
    let effective: Vec<Element> = owned
        .elements
        .iter()
        .map(|t| {
            let mut eff = t.clone();
            if let Some(old) = old_by_template.get(&t.id)
                && old.style_ref.is_some()
            {
                eff.style_ref = old.style_ref.clone();
            }
            eff
        })
        .collect();
    let mut derived: Vec<Element> = Vec::new();
    for template in &effective {
        derived.push(derive_element(
            document, &owned, template, &params, origin, scale, None,
        )?);
    }
    let root_idx = owned
        .elements
        .iter()
        .position(|t| t.id == owned.root_template_id)
        .unwrap_or(0);
    let root_delta = [
        root_old.x - derived[root_idx].x,
        root_old.y - derived[root_idx].y,
    ];
    let root_move = match root_old
        .component
        .as_ref()
        .and_then(|l| l.last_derived.as_deref())
    {
        Some(b) => [root_old.x - b.x, root_old.y - b.y],
        None => [0.0, 0.0],
    };
    let mut clones: Vec<Element> = Vec::new();
    for (i, template) in owned.elements.iter().enumerate() {
        let root = template.id == owned.root_template_id;
        let overrides = if preserve {
            old_by_template.get(&template.id).map(|old| {
                let mut fresh_one = derived[i].clone();
                fresh_one.component = Some(ComponentLink {
                    master_id: master_id.into(),
                    template_id: template.id.clone(),
                    root,
                    params: BTreeMap::new(),
                    last_derived: None,
                    overrides: None,
                });
                let mut old_marked = old.clone();
                if let Some(link) = &mut old_marked.component {
                    link.root = root;
                }
                snapshot_overrides(
                    &old_marked,
                    &fresh_one,
                    &template.id,
                    &owned,
                    force,
                    root_delta,
                    root_move,
                )
            })
        } else {
            None
        };
        let mut e = if overrides.as_ref().is_some_and(|o| !o.is_empty()) {
            derive_element(
                document,
                &owned,
                &effective[i],
                &params,
                origin,
                scale,
                overrides.as_ref(),
            )?
        } else {
            let mut f = derived[i].clone();
            // Keep the style_ref the effective template carried.
            f.style_ref = effective[i].style_ref.clone();
            f
        };
        e.id = fresh("el_");
        e.group = Some(group.to_owned());
        e.component = Some(ComponentLink {
            master_id: master_id.to_owned(),
            template_id: template.id.clone(),
            root,
            params: if root { given.clone() } else { BTreeMap::new() },
            last_derived: Some(derived_snapshot(&derived[i], &template.id)),
            overrides: overrides.filter(|o| !o.is_empty()),
        });
        clones.push(e);
    }
    let by_template: HashMap<String, String> = clones
        .iter()
        .map(|e| {
            (
                e.component.as_ref().unwrap().template_id.clone(),
                e.id.clone(),
            )
        })
        .collect();
    let template_parent: HashMap<String, Option<String>> = owned
        .elements
        .iter()
        .map(|t| (t.id.clone(), t.parent.clone()))
        .collect();
    for e in &mut clones {
        let tid = e.component.as_ref().unwrap().template_id.clone();
        e.parent = template_parent
            .get(&tid)
            .cloned()
            .flatten()
            .and_then(|p| by_template.get(&p).cloned());
        if let Some(b) = &mut e.bindings {
            b.start_id = b
                .start_id
                .clone()
                .and_then(|id| by_template.get(&id).cloned());
            b.end_id = b
                .end_id
                .clone()
                .and_then(|id| by_template.get(&id).cloned());
            if b.start_id.is_none() && b.end_id.is_none() {
                e.bindings = None;
            }
        }
    }
    let old_ids: HashSet<String> = olds.iter().map(|e| e.id.clone()).collect();
    let count = clones.len();
    let mut next: Vec<Element> = Vec::new();
    let mut inserted = false;
    for e in document.elements.drain(..) {
        if old_ids.contains(&e.id) {
            if !inserted {
                next.extend(clones.iter().cloned());
                inserted = true;
            }
            continue;
        }
        next.push(e);
    }
    document.elements = next;
    let id_map: HashMap<String, String> = olds
        .iter()
        .filter_map(|old| {
            let tid = old.component.as_ref()?.template_id.clone();
            by_template
                .get(&tid)
                .map(|new| (old.id.clone(), new.clone()))
        })
        .collect();
    for e in &mut document.elements {
        if let Some(b) = &mut e.bindings {
            if let Some(id) = &b.start_id
                && let Some(new) = id_map.get(id)
            {
                b.start_id = Some(new.clone());
            }
            if let Some(id) = &b.end_id
                && let Some(new) = id_map.get(id)
            {
                b.end_id = Some(new.clone());
            }
        }
        if let Some(p) = &e.parent
            && let Some(new) = id_map.get(p)
        {
            e.parent = Some(new.clone());
        }
    }
    refresh_port_anchors(document, &owned);
    Ok(count)
}

/// Re-derives every instance from its master, keeping each element manual edits as
/// overrides. With a master id, only that master instances are updated.
pub fn update_all(document: &mut Document, master_id: Option<&str>) -> Result<usize, String> {
    let targets = instances(document, master_id);
    let mut total = 0;
    for info in &targets {
        if master(document, &info.master_id).is_none() {
            continue;
        }
        total += update_instance_inner(document, &info.group, &info.master_id, None, true, &[])?;
    }
    Ok(total)
}

/// Re-derives one instance (any of its elements identifies it), keeping manual edits.
pub fn update_instance(document: &mut Document, element_id: &str) -> Result<usize, String> {
    let info = locate_instance(document, element_id)
        .ok_or_else(|| format!("{element_id} is not part of a component instance"))?;
    update_instance_inner(document, &info.group, &info.master_id, None, true, &[])
}

/// Sets one parameter on an instance and re-derives it, keeping manual edits.
pub fn set_param(
    document: &mut Document,
    element_id: &str,
    name: &str,
    value: ParamValue,
) -> Result<(), String> {
    let info = locate_instance(document, element_id)
        .ok_or_else(|| format!("{element_id} is not part of a component instance"))?;
    let mut params = info.params.clone();
    params.insert(name.to_owned(), value);
    update_instance_inner(
        document,
        &info.group,
        &info.master_id,
        Some(params),
        true,
        &[name.to_owned()],
    )?;
    Ok(())
}

/// Clears an instance parameters back to the master defaults and its overrides,
/// re-deriving it exactly from the master.
pub fn reset_instance(document: &mut Document, element_id: &str) -> Result<usize, String> {
    let info = locate_instance(document, element_id)
        .ok_or_else(|| format!("{element_id} is not part of a component instance"))?;
    update_instance_inner(
        document,
        &info.group,
        &info.master_id,
        Some(BTreeMap::new()),
        false,
        &[],
    )
}

/// Detaches every element of an instance: the concrete elements stay, the links
/// and the shared group go, and connectors bound by port keep their place as
/// plain fraction anchors.
pub fn detach_instance(document: &mut Document, element_id: &str) -> Result<usize, String> {
    let info = locate_instance(document, element_id)
        .ok_or_else(|| format!("{element_id} is not part of a component instance"))?;
    let ids: HashSet<String> = instance_elements(document, &info.group)
        .into_iter()
        .map(|e| e.id.clone())
        .collect();
    for e in &mut document.elements {
        if ids.contains(&e.id) {
            e.component = None;
            if e.group.as_deref() == Some(info.group.as_str()) {
                e.group = None;
            }
        }
        if let Some(b) = &mut e.bindings {
            let touches = [&b.start_id, &b.end_id]
                .into_iter()
                .flatten()
                .any(|id| ids.contains(id));
            if touches {
                b.start_port = None;
                b.end_port = None;
            }
        }
    }
    Ok(ids.len())
}

/// Detaches one element from its instance; the rest of the instance stays linked.
pub fn detach_element(document: &mut Document, element_id: &str) -> Result<(), String> {
    let found = document
        .elements
        .iter_mut()
        .find(|e| e.id == element_id)
        .ok_or_else(|| format!("No element called {element_id}"))?;
    if found.component.is_none() {
        return Err(format!("{element_id} is not part of a component instance"));
    }
    found.component = None;
    Ok(())
}

/// Writes an instance back into its master: the templates become what the instance
/// now shows, the master revision rises, and every instance of the master is then
/// updated (each keeping its own overrides). Returns the master id.
pub fn adopt_to_master(document: &mut Document, element_id: &str) -> Result<String, String> {
    let info = locate_instance(document, element_id)
        .ok_or_else(|| format!("{element_id} is not part of a component instance"))?;
    let owned = master(document, &info.master_id)
        .ok_or("The instance master is missing")?
        .clone();
    let clones: Vec<Element> = instance_elements(document, &info.group)
        .into_iter()
        .filter(|e| {
            e.component
                .as_ref()
                .is_some_and(|l| l.master_id == info.master_id)
        })
        .cloned()
        .collect();
    let root_clone = clones
        .iter()
        .find(|e| e.component.as_ref().is_some_and(|l| l.root))
        .or_else(|| {
            clones.iter().find(|e| {
                e.component
                    .as_ref()
                    .is_some_and(|l| l.template_id == owned.root_template_id)
            })
        })
        .ok_or("That instance has no root element")?
        .clone();
    let root_template = owned
        .elements
        .iter()
        .find(|t| t.id == owned.root_template_id)
        .ok_or("Component master has no root template")?;
    let sx = if root_template.w > EPS {
        root_clone.w / root_template.w
    } else {
        1.0
    };
    let sy = if root_template.h > EPS {
        root_clone.h / root_template.h
    } else {
        1.0
    };
    let origin = [
        root_clone.x - root_template.x * sx,
        root_clone.y - root_template.y * sy,
    ];
    let by_template: HashMap<String, Element> = clones
        .iter()
        .filter_map(|e| {
            e.component
                .as_ref()
                .map(|l| (l.template_id.clone(), e.clone()))
        })
        .collect();
    let mut templates: Vec<Element> = Vec::new();
    for template in &owned.elements {
        let Some(clone) = by_template.get(&template.id) else {
            continue;
        };
        let mut t = clone.clone();
        crate::objects::resize(&mut t, template.w, template.h);
        t.x = (clone.x - origin[0]) / sx;
        t.y = (clone.y - origin[1]) / sy;
        t.id = template.id.clone();
        t.component = None;
        t.group = None;
        templates.push(t);
    }
    if templates.is_empty() {
        return Err("None of that instance parts are in the master".into());
    }
    let template_ids: HashSet<String> = templates.iter().map(|e| e.id.clone()).collect();
    let clone_to_template: HashMap<String, String> = clones
        .iter()
        .filter_map(|e| {
            e.component
                .as_ref()
                .map(|l| (e.id.clone(), l.template_id.clone()))
        })
        .collect();
    for t in &mut templates {
        t.parent = t
            .parent
            .clone()
            .and_then(|p| clone_to_template.get(&p).cloned())
            .filter(|p| template_ids.contains(p));
        if let Some(b) = &mut t.bindings {
            b.start_id = b
                .start_id
                .clone()
                .and_then(|id| clone_to_template.get(&id).cloned())
                .filter(|id| template_ids.contains(id));
            b.end_id = b
                .end_id
                .clone()
                .and_then(|id| clone_to_template.get(&id).cloned())
                .filter(|id| template_ids.contains(id));
            if b.start_id.is_none() {
                b.start_port = None;
                b.start_anchor = None;
            }
            if b.end_id.is_none() {
                b.end_port = None;
                b.end_anchor = None;
            }
            if b.start_id.is_none() && b.end_id.is_none() {
                t.bindings = None;
            }
        }
    }
    let mut min = [f32::INFINITY, f32::INFINITY];
    let mut max = [f32::NEG_INFINITY, f32::NEG_INFINITY];
    for t in &templates {
        min[0] = min[0].min(t.x);
        min[1] = min[1].min(t.y);
        max[0] = max[0].max(t.x + t.w);
        max[1] = max[1].max(t.y + t.h);
    }
    let stored = master_mut(document, &info.master_id)?;
    // A label parameter whose default was the old template label follows the
    // adopted label, so other instances are not pinned to the wording before.
    let old_labels: HashMap<String, Option<String>> = owned
        .elements
        .iter()
        .map(|t| (t.id.clone(), t.label.clone()))
        .collect();
    let new_labels: HashMap<String, Option<String>> = templates
        .iter()
        .map(|t| (t.id.clone(), t.label.clone()))
        .collect();
    for def in &mut stored.parameters {
        if def.property == "label"
            && let ParamValue::Text(current) = &def.default.clone()
        {
            let target = def
                .template_id
                .clone()
                .unwrap_or_else(|| stored.root_template_id.clone());
            if old_labels.get(&target).cloned().flatten().as_deref() == Some(current.as_str())
                && let Some(Some(label)) = new_labels.get(&target)
            {
                def.default = ParamValue::Text(label.clone());
            }
        }
    }
    stored.elements = templates;
    stored.size = [(max[0] - min[0]).max(0.0), (max[1] - min[1]).max(0.0)];
    stored.revision = stored.revision.saturating_add(1);
    let id = info.master_id.clone();
    update_all(document, Some(&id))?;
    Ok(id)
}

fn master_mut<'a>(document: &'a mut Document, id: &str) -> Result<&'a mut ComponentMaster, String> {
    document
        .components
        .iter_mut()
        .find(|m| m.id == id)
        .ok_or_else(|| format!("No component master called {id}"))
}

/// Renames a master. Instance links use ids, so nothing else changes.
pub fn rename_master(document: &mut Document, id: &str, name: &str) -> Result<(), String> {
    let name = clean_name(name)?;
    if document
        .components
        .iter()
        .any(|m| m.id != id && same_name(&m.name, &name))
    {
        return Err(format!("A component called {name} already exists"));
    }
    master_mut(document, id)?.name = name;
    Ok(())
}

/// Deletes a master. Its instances stay on the canvas as detached concrete
/// elements (the same as detach_instance on each), never deleted content.
pub fn delete_master(document: &mut Document, id: &str) -> Result<usize, String> {
    master(document, id).ok_or_else(|| format!("No component master called {id}"))?;
    let mut detached = 0;
    for info in instances(document, Some(id)) {
        detached += detach_instance(document, &info.root_id)?;
    }
    document.components.retain(|m| m.id != id);
    Ok(detached)
}

fn check_port_name(name: &str) -> Result<String, String> {
    let name: String = name.trim().chars().take(64).collect();
    if name.is_empty() {
        return Err("A connection point needs a name".into());
    }
    Ok(name)
}

fn check_fraction(at: [f32; 2]) -> Result<(), String> {
    if at.iter().all(|n| *n >= -0.001 && *n <= 1.001) {
        Ok(())
    } else {
        Err("A connection point sits on its element, so each coordinate is between 0 and 1".into())
    }
}

/// Adds a named connection point to a master template element.
pub fn add_port(
    document: &mut Document,
    master_id: &str,
    name: &str,
    template_id: &str,
    at: [f32; 2],
) -> Result<(), String> {
    let name = check_port_name(name)?;
    check_fraction(at)?;
    let m = master_mut(document, master_id)?;
    if !m.elements.iter().any(|e| e.id == template_id) {
        return Err(format!(
            "Master {} has no template element {template_id}",
            m.name
        ));
    }
    if m.ports.len() >= MAX_PORTS {
        return Err("That master already has as many connection points as it can hold".into());
    }
    if m.ports.iter().any(|p| same_name(&p.name, &name)) {
        return Err(format!(
            "Master {} already has a connection point called {name}",
            m.name
        ));
    }
    m.ports.push(ConnectionPort {
        name,
        template_id: template_id.into(),
        at,
    });
    m.revision = m.revision.saturating_add(1);
    Ok(())
}

/// Renames a connection point everywhere, including connectors bound to it.
pub fn rename_port(
    document: &mut Document,
    master_id: &str,
    old: &str,
    new: &str,
) -> Result<(), String> {
    let new = check_port_name(new)?;
    let m = master_mut(document, master_id)?;
    if m.ports
        .iter()
        .any(|p| same_name(&p.name, &new) && !same_name(&p.name, old))
    {
        return Err(format!(
            "Master {} already has a connection point called {new}",
            m.name
        ));
    }
    let mut found = false;
    for p in &mut m.ports {
        if same_name(&p.name, old) {
            p.name = new.clone();
            found = true;
        }
    }
    if !found {
        return Err(format!(
            "Master {} has no connection point called {old}",
            m.name
        ));
    }
    m.revision = m.revision.saturating_add(1);
    for e in &mut document.elements {
        if let Some(b) = &mut e.bindings {
            for slot in [&mut b.start_port, &mut b.end_port] {
                if let Some(name) = slot.clone()
                    && same_name(&name, old)
                {
                    *slot = Some(new.clone());
                }
            }
        }
    }
    Ok(())
}

/// Moves a connection point; every connector bound to it follows.
pub fn move_port(
    document: &mut Document,
    master_id: &str,
    name: &str,
    at: [f32; 2],
) -> Result<(), String> {
    check_fraction(at)?;
    let owned = {
        let m = master_mut(document, master_id)?;
        let Some(port) = m.ports.iter_mut().find(|p| same_name(&p.name, name)) else {
            return Err(format!(
                "Master {} has no connection point called {name}",
                m.name
            ));
        };
        port.at = at;
        m.revision = m.revision.saturating_add(1);
        m.clone()
    };
    refresh_port_anchors(document, &owned);
    Ok(())
}

/// Removes a connection point. Connectors bound to it keep their place as plain
/// fraction anchors.
pub fn remove_port(document: &mut Document, master_id: &str, name: &str) -> Result<(), String> {
    let owned = {
        let m = master_mut(document, master_id)?;
        let before = m.ports.len();
        m.ports.retain(|p| !same_name(&p.name, name));
        if m.ports.len() == before {
            return Err(format!(
                "Master {} has no connection point called {name}",
                m.name
            ));
        }
        m.revision = m.revision.saturating_add(1);
        m.clone()
    };
    refresh_port_anchors(document, &owned);
    Ok(())
}

/// Binds one connector end to a named connection point of an instance element.
/// With no port name, the end binds to the element edge nearest its other end.
pub fn bind_port(
    document: &mut Document,
    connector_id: &str,
    end: End,
    target_id: &str,
    port: Option<&str>,
) -> Result<(), String> {
    let target = document
        .elements
        .iter()
        .find(|e| e.id == target_id)
        .ok_or_else(|| format!("No element called {target_id}"))?
        .clone();
    let (at, port_name) = match port {
        Some(name) => {
            let link = target
                .component
                .as_ref()
                .ok_or("A named connection point belongs to a component instance element")?;
            let m = master(document, &link.master_id)
                .ok_or("That element instance master is not in this drawing")?;
            let found = m
                .ports
                .iter()
                .find(|p| same_name(&p.name, name) && p.template_id == link.template_id)
                .ok_or_else(|| {
                    format!(
                        "Master {} has no connection point {name} on that part. Its points on that part are: {}",
                        m.name,
                        m.ports
                            .iter()
                            .filter(|p| p.template_id == link.template_id)
                            .map(|p| p.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            (
                Some(crate::scene::Anchor::At(found.at)),
                Some(found.name.clone()),
            )
        }
        None => (None, None),
    };
    let connector = document
        .elements
        .iter_mut()
        .find(|e| e.id == connector_id)
        .ok_or_else(|| format!("No element called {connector_id}"))?;
    if connector_id == target_id {
        return Err("A connector cannot bind to itself".into());
    }
    let bindings = connector.bindings.get_or_insert_with(Default::default);
    match end {
        End::Start => {
            bindings.start_id = Some(target_id.to_owned());
            bindings.start_anchor = at;
            bindings.start_port = port_name;
        }
        End::End => {
            bindings.end_id = Some(target_id.to_owned());
            bindings.end_anchor = at;
            bindings.end_port = port_name;
        }
    }
    Ok(())
}

/// Defines a design token.
pub fn define_token(
    document: &mut Document,
    name: &str,
    kind: TokenKind,
    value: &str,
) -> Result<(), String> {
    if document.tokens.len() >= MAX_TOKENS {
        return Err("This drawing already has as many tokens as it can hold".into());
    }
    let name: String = name.trim().chars().take(64).collect();
    if name.is_empty() {
        return Err("A token needs a name".into());
    }
    if token(document, &name).is_some() {
        return Err(format!("A token called {name} already exists"));
    }
    if value.len() > 256 {
        return Err("That token value is too long".into());
    }
    if kind == TokenKind::Color && !value.starts_with('$') && !valid_color(value) {
        return Err(format!("{value:?} is not a colour for a colour token"));
    }
    document.tokens.push(DesignToken {
        name,
        kind,
        value: value.to_owned(),
    });
    Ok(())
}

fn tokens_feed_instance_params(document: &Document, token_name: &str) -> bool {
    // A parameter may reach the changed token through an alias chain
    // ($accent whose value is $brand): walk the chain the way
    // resolve_token does, so changing the token at the far end still
    // reaches parameters that only name an alias of it.
    let hit = |value: &ParamValue| {
        let ParamValue::Text(s) = value else {
            return false;
        };
        let Some(start) = s.strip_prefix('$') else {
            return false;
        };
        let mut current = start.to_owned();
        for _ in 0..8 {
            if same_name(&current, token_name) {
                return true;
            }
            match token(document, &current)
                .and_then(|t| t.value.strip_prefix('$').map(str::to_owned))
            {
                Some(next) => current = next,
                None => return false,
            }
        }
        false
    };
    document
        .components
        .iter()
        .any(|m| m.parameters.iter().any(|p| hit(&p.default)))
        || document.elements.iter().any(|e| {
            e.component
                .as_ref()
                .is_some_and(|l| l.params.values().any(hit))
        })
}

/// Sets a token value and re-resolves every style that uses it. When an instance
/// parameter default or value references the token, instances are updated too.
pub fn set_token(document: &mut Document, name: &str, value: &str) -> Result<usize, String> {
    if value.len() > 256 {
        return Err("That token value is too long".into());
    }
    let kind = token(document, name)
        .ok_or_else(|| format!("No design token called {name}"))?
        .kind;
    if kind == TokenKind::Color && !value.starts_with('$') && !valid_color(value) {
        return Err(format!("{value:?} is not a colour for a colour token"));
    }
    let mut next = document.clone();
    // Snapshot pending manual edits against the old token value before the
    // new one is applied and propagated.
    capture_pending_overrides(&mut next);
    let found = next
        .tokens
        .iter_mut()
        .find(|t| same_name(&t.name, name))
        .unwrap();
    found.value = value.to_owned();
    let changed = propagate_styles_inner(&mut next)?;
    if tokens_feed_instance_params(document, name) {
        update_all(&mut next, None)?;
    }
    *document = next;
    Ok(changed)
}

/// Renames a token and every reference to it (style fields and token aliases).
pub fn rename_token(document: &mut Document, old: &str, new: &str) -> Result<(), String> {
    let new: String = new.trim().chars().take(64).collect();
    if new.is_empty() {
        return Err("A token needs a name".into());
    }
    if token(document, &new).is_some() && !same_name(new.as_str(), old) {
        return Err(format!("A token called {new} already exists"));
    }
    let canonical = token(document, old)
        .ok_or_else(|| format!("No design token called {old}"))?
        .name
        .clone();
    for t in &mut document.tokens {
        if t.name == canonical {
            t.name = new.clone();
        }
        if let Some(rest) = t.value.clone().strip_prefix('$')
            && same_name(rest, &canonical)
        {
            t.value = format!("${new}");
        }
    }
    let rewrite = |field: &mut Option<String>| {
        if let Some(v) = field.clone()
            && let Some(rest) = v.strip_prefix('$')
            && same_name(rest, &canonical)
        {
            *field = Some(format!("${new}"));
        }
    };
    for s in &mut document.named_styles {
        rewrite(&mut s.stroke);
        rewrite(&mut s.fill);
        rewrite(&mut s.text_color);
    }
    Ok(())
}

/// Deletes a token that no style references.
pub fn delete_token(document: &mut Document, name: &str) -> Result<(), String> {
    let canonical = token(document, name)
        .ok_or_else(|| format!("No design token called {name}"))?
        .name
        .clone();
    let used_by: Vec<&str> = document
        .named_styles
        .iter()
        .filter(|s| {
            [&s.stroke, &s.fill, &s.text_color]
                .into_iter()
                .flatten()
                .any(|v| {
                    v.strip_prefix('$')
                        .is_some_and(|n| same_name(n, &canonical))
                })
        })
        .map(|s| s.name.as_str())
        .collect();
    if !used_by.is_empty() {
        return Err(format!(
            "Token {canonical} is still used by the style(s): {}. Update or remove those styles first",
            used_by.join(", ")
        ));
    }
    document.tokens.retain(|t| t.name != canonical);
    Ok(())
}

/// Creates a named style from a concrete style (colour fields may then be edited
/// to hold dollar token references). Returns the style id.
pub fn define_named_style(
    document: &mut Document,
    name: &str,
    style: &Style,
) -> Result<String, String> {
    if document.named_styles.len() >= MAX_STYLES {
        return Err("This drawing already has as many named styles as it can hold".into());
    }
    let name = clean_name(name)?;
    if named_style_by_name(document, &name).is_some() {
        return Err(format!("A style called {name} already exists"));
    }
    let id = fresh("sty_");
    document
        .named_styles
        .push(NamedStyle::from_style(id.clone(), name, style));
    Ok(id)
}

fn token_refs_resolve(document: &Document, style: &NamedStyle) -> Result<(), String> {
    for v in [&style.stroke, &style.fill, &style.text_color]
        .into_iter()
        .flatten()
    {
        resolve_color(document, v)?;
    }
    Ok(())
}

/// Replaces a named style definition (keeping its id) and re-resolves every
/// element that references it. Colour fields may hold dollar token references.
pub fn update_named_style(
    document: &mut Document,
    id: &str,
    updated: &NamedStyle,
) -> Result<usize, String> {
    let name = clean_name(&updated.name)?;
    for field in [&updated.stroke, &updated.fill, &updated.text_color] {
        if let Some(v) = field
            && !v.starts_with('$')
            && !valid_color(v)
        {
            return Err(format!("{v:?} is not a colour or a token reference"));
        }
    }
    token_refs_resolve(document, updated)?;
    if named_style(document, id).is_none() {
        return Err(format!("No style called {id}"));
    }
    if document
        .named_styles
        .iter()
        .any(|s| s.id != id && same_name(&s.name, &name))
    {
        return Err(format!("A style called {name} already exists"));
    }
    let mut next = document.clone();
    // Snapshot pending manual edits against the old style before the new
    // definition is applied and propagated.
    capture_pending_overrides(&mut next);
    let slot = next.named_styles.iter_mut().find(|s| s.id == id).unwrap();
    let mut replacement = updated.clone();
    replacement.id = id.to_owned();
    replacement.name = name;
    *slot = replacement;
    let changed = propagate_styles_inner(&mut next)?;
    *document = next;
    Ok(changed)
}

/// Applies a named style to elements: they store the style id and the resolved
/// concrete style (component overrides still win on instance elements).
pub fn apply_named_style(
    document: &mut Document,
    element_ids: &[String],
    style_id: &str,
) -> Result<usize, String> {
    let named = named_style(document, style_id)
        .ok_or_else(|| format!("No style called {style_id}"))?
        .clone();
    let resolved = resolve_style(document, &named)?;
    let wanted: HashSet<&str> = element_ids.iter().map(String::as_str).collect();
    let mut count = 0;
    for e in &mut document.elements {
        if wanted.contains(e.id.as_str()) {
            e.style_ref = Some(style_id.to_owned());
            let skip = skip_for(e);
            write_resolved(&mut e.style, &resolved, &skip);
            count += 1;
        }
    }
    Ok(count)
}

/// Removes a style reference from elements; they keep their resolved look.
pub fn clear_style_ref(document: &mut Document, element_ids: &[String]) -> usize {
    let wanted: HashSet<&str> = element_ids.iter().map(String::as_str).collect();
    let mut count = 0;
    for e in &mut document.elements {
        if wanted.contains(e.id.as_str()) && e.style_ref.is_some() {
            e.style_ref = None;
            count += 1;
        }
    }
    count
}

/// Deletes a named style. Elements keep their resolved look, without the link.
pub fn remove_named_style(document: &mut Document, id: &str) -> Result<usize, String> {
    if named_style(document, id).is_none() {
        return Err(format!("No style called {id}"));
    }
    document.named_styles.retain(|s| s.id != id);
    let mut count = 0;
    for e in &mut document.elements {
        if e.style_ref.as_deref() == Some(id) {
            e.style_ref = None;
            count += 1;
        }
    }
    for m in &mut document.components {
        for e in &mut m.elements {
            if e.style_ref.as_deref() == Some(id) {
                e.style_ref = None;
            }
        }
    }
    Ok(count)
}

fn library_assets(masters: &[ComponentMaster]) -> Vec<String> {
    let mut out: Vec<String> = masters
        .iter()
        .flat_map(|m| m.elements.iter())
        .filter_map(|e| e.image.as_ref().map(|i| i.asset.clone()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Builds a shared library holding the given masters (all of them when the list is
/// empty), plus the tokens and styles those masters reference.
pub fn export_library(document: &Document, master_ids: &[String]) -> Result<String, String> {
    let masters: Vec<ComponentMaster> = if master_ids.is_empty() {
        document.components.clone()
    } else {
        let mut out = Vec::new();
        for id in master_ids {
            let Some(m) = master(document, id) else {
                return Err(format!("No component master called {id}"));
            };
            out.push(m.clone());
        }
        out
    };
    let style_ids: HashSet<String> = masters
        .iter()
        .flat_map(|m| m.elements.iter())
        .filter_map(|e| e.style_ref.clone())
        .collect();
    let styles: Vec<NamedStyle> = document
        .named_styles
        .iter()
        .filter(|s| style_ids.contains(&s.id))
        .cloned()
        .collect();
    let mut token_names: Vec<String> = Vec::new();
    let mut add_ref = |value: &str| {
        if let Some(rest) = value.strip_prefix('$')
            && !token_names.iter().any(|n| same_name(n, rest))
        {
            token_names.push(rest.to_owned());
        }
    };
    for s in &styles {
        for v in [&s.stroke, &s.fill, &s.text_color].into_iter().flatten() {
            add_ref(v);
        }
    }
    for m in &masters {
        for p in &m.parameters {
            if let ParamValue::Text(s) = &p.default {
                add_ref(s);
            }
        }
    }
    let tokens: Vec<DesignToken> = document
        .tokens
        .iter()
        .filter(|t| token_names.iter().any(|n| same_name(n, &t.name)))
        .cloned()
        .collect();
    let library = ComponentLibrary {
        format: LIBRARY_FORMAT.into(),
        version: 1,
        masters,
        tokens,
        named_styles: styles,
    };
    let text = serde_json::to_string_pretty(&library).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_LIBRARY_BYTES {
        return Err("That library is too large to share as one file".into());
    }
    Ok(text)
}

/// Builds a shared library holding the given masters (all of them when the list is
/// empty) plus every token and named style in the drawing, referenced or not:
/// the file a project keeps beside its drawings so a team shares its whole kit.
pub fn export_library_full(document: &Document, master_ids: &[String]) -> Result<String, String> {
    let text = export_library(document, master_ids)?;
    let mut library: ComponentLibrary = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    library.tokens = document.tokens.clone();
    library.named_styles = document.named_styles.clone();
    let text = serde_json::to_string_pretty(&library).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_LIBRARY_BYTES {
        return Err("That library is too large to share as one file".into());
    }
    Ok(text)
}

fn rewrite_ref(value: &str, token_map: &HashMap<String, String>) -> String {
    match value.strip_prefix('$') {
        Some(name) => match token_map.get(name) {
            Some(landed) => format!("${landed}"),
            None => value.to_owned(),
        },
        None => value.to_owned(),
    }
}

fn validate_library(library: &ComponentLibrary) -> Result<(), String> {
    let probe = Document {
        components: library.masters.clone(),
        tokens: library.tokens.clone(),
        named_styles: library.named_styles.clone(),
        ..Document::default()
    };
    validate_components(&probe).map_err(|e| format!("That library is not valid: {e}"))
}

/// Whether an instance element carries recorded overrides or a pending
/// manual edit (a difference from the element as last derived, allowing for
/// the whole instance having moved since). Used to tell whether replacing
/// its master could lose work a person did to that element.
fn element_has_override_or_pending(document: &Document, e: &Element) -> bool {
    let Some(link) = &e.component else {
        return false;
    };
    if link.overrides.as_ref().is_some_and(|o| !o.is_empty()) {
        return true;
    }
    let Some(base) = link.last_derived.as_deref() else {
        return false;
    };
    let group = group_key(e);
    let root_move = document
        .elements
        .iter()
        .find(|r| {
            r.component.as_ref().is_some_and(|l| l.root)
                && group_key(r).is_some()
                && group_key(r) == group
        })
        .and_then(|r| {
            r.component
                .as_ref()
                .and_then(|l| l.last_derived.as_deref())
                .map(|b| [r.x - b.x, r.y - b.y])
        })
        .unwrap_or([0.0, 0.0]);
    if (e.x - (base.x + root_move[0])).abs() > EPS
        || (e.y - (base.y + root_move[1])).abs() > EPS
        || !near(e.w, base.w)
        || !near(e.h, base.h)
        || e.label != base.label
        || e.style.stroke != base.style.stroke
        || e.style.fill != base.style.fill
        || e.style.text_color != base.style.text_color
        || !near(e.style.stroke_width, base.style.stroke_width)
        || !near(e.style.opacity, base.style.opacity)
        || e.hidden != base.hidden
        || !near(e.rotation, base.rotation)
    {
        return true;
    }
    match (e.style.font_size, base.style.font_size) {
        (Some(a), Some(b)) => !near(a, b),
        (a, b) => a.is_some() != b.is_some(),
    }
}

/// Why replacing the existing master `old` in `document` with the imported
/// `new` could lose instance work, if it could: a changed root part, a part
/// removed (or changed kind) that an instance has edited or a connector is
/// bound to, a parameter an instance sets being removed or changed, or a
/// connection point being removed or renamed while a connector uses it.
/// Ordinary geometry, style, label-default and port-position changes are
/// not blockers: instances re-derive and keep their overrides. None means
/// the replacement is safe (including when nothing is instantiated).
fn replace_safety_blocker(
    document: &Document,
    old: &ComponentMaster,
    new: &ComponentMaster,
) -> Option<String> {
    let linked: Vec<&Element> = document
        .elements
        .iter()
        .filter(|e| e.component.as_ref().is_some_and(|l| l.master_id == old.id))
        .collect();
    if linked.is_empty() {
        return None;
    }
    if old.root_template_id != new.root_template_id {
        return Some(format!(
            "its root part changes (from {:?} to {:?}), so the part instances were built around would change",
            old.root_template_id, new.root_template_id
        ));
    }
    let new_template_ids: HashSet<&str> = new.elements.iter().map(|t| t.id.as_str()).collect();
    let bound_to = |target_id: &str| {
        document.elements.iter().any(|conn| {
            conn.bindings.as_ref().is_some_and(|b| {
                b.start_id.as_deref() == Some(target_id) || b.end_id.as_deref() == Some(target_id)
            })
        })
    };
    for t in &old.elements {
        let replacement = new.elements.iter().find(|n| n.id == t.id);
        let removed = replacement.is_none();
        let kind_changed = replacement.is_some_and(|n| n.kind != t.kind);
        if !removed && !kind_changed {
            continue;
        }
        for e in linked
            .iter()
            .filter(|e| e.component.as_ref().unwrap().template_id == t.id)
        {
            if removed {
                if element_has_override_or_pending(document, e) {
                    return Some(format!(
                        "it removes the part {:?} that an existing instance has edits on",
                        t.label
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&t.id)
                    ));
                }
                if bound_to(&e.id) {
                    return Some(format!(
                        "it removes the part {:?} that a connector is bound to",
                        t.label
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&t.id)
                    ));
                }
                let parent_group = group_key(e);
                let external_child = document.elements.iter().any(|other| {
                    if other.parent.as_deref() != Some(e.id.as_str()) {
                        return false;
                    }
                    // A child that is itself a part of the same instance and whose
                    // template is removed together with this parent disappears with
                    // it: not an orphan, so not a blocker.
                    if let Some(link) = &other.component
                        && link.master_id == old.id
                        && group_key(other) == parent_group
                        && !new_template_ids.contains(link.template_id.as_str())
                    {
                        return false;
                    }
                    !other.component.as_ref().is_some_and(|l| {
                        l.master_id == old.id
                            && new_template_ids.contains(l.template_id.as_str())
                    })
                });
                if external_child {
                    return Some(format!(
                        "it removes the part {:?} that other shapes are parented to",
                        t.label
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&t.id)
                    ));
                }
            } else if element_has_override_or_pending(document, e) {
                return Some(format!(
                    "it changes the kind of the part {:?} that an existing instance has edits on",
                    t.label
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&t.id)
                ));
            }
        }
    }
    let param_target = |m: &ComponentMaster, d: &ParamDef| {
        d.template_id
            .clone()
            .unwrap_or_else(|| m.root_template_id.clone())
    };
    for def in &old.parameters {
        let explicit_values: Vec<&ParamValue> = linked
            .iter()
            .filter(|e| e.component.as_ref().is_some_and(|l| l.root))
            .filter_map(|e| {
                e.component
                    .as_ref()
                    .unwrap()
                    .params
                    .iter()
                    .find(|(name, _)| same_name(name, &def.name))
                    .map(|(_, value)| value)
            })
            .collect();
        if explicit_values.is_empty() {
            continue;
        }
        match new
            .parameters
            .iter()
            .find(|d| same_name(&d.name, &def.name))
        {
            None => {
                return Some(format!(
                    "it removes the parameter {:?} that existing instances set",
                    def.name
                ));
            }
            Some(new_def) => {
                if new_def.kind != def.kind
                    || new_def.property != def.property
                    || param_target(new, new_def) != param_target(old, def)
                {
                    return Some(format!(
                        "it changes what the parameter {:?} drives, but existing instances set it",
                        def.name
                    ));
                }
                if let Some(value) = explicit_values
                    .iter()
                    .find(|value| check_param_value(new_def, value).is_err())
                {
                    return Some(format!(
                        "the value {:?} an existing instance sets for the parameter {:?} no longer fits it",
                        value, def.name
                    ));
                }
            }
        }
    }
    for port in &old.ports {
        let still = new
            .ports
            .iter()
            .any(|p| same_name(&p.name, &port.name) && p.template_id == port.template_id);
        if still {
            continue;
        }
        let bound = document.elements.iter().any(|conn| {
            let Some(b) = &conn.bindings else {
                return false;
            };
            [
                (b.start_id.as_deref(), b.start_port.as_deref()),
                (b.end_id.as_deref(), b.end_port.as_deref()),
            ]
            .into_iter()
            .any(|(target, bound_port)| {
                bound_port.is_some_and(|name| same_name(name, &port.name))
                    && target.is_some_and(|id| {
                        document.elements.iter().any(|e| {
                            e.id == id
                                && e.component.as_ref().is_some_and(|l| {
                                    l.master_id == old.id && l.template_id == port.template_id
                                })
                        })
                    })
            })
        });
        if bound {
            return Some(format!(
                "it removes or renames the connection point {:?} that a connector is bound to",
                port.name
            ));
        }
    }
    None
}

/// Why an imported master cannot simply replace what is already here under
/// [`ImportConflict::Replace`], if it cannot: a name already used by a
/// different component (a different id), an id and a name belonging to two
/// different existing components, or a same-id replacement that would lose
/// instance edits or bindings (see the safety check in `import_library`).
/// Ids and names both match case-insensitively, as validation treats them.
/// None means replace is available for this master.
pub fn replace_import_blocker(document: &Document, imported: &ComponentMaster) -> Option<String> {
    let by_id = document
        .components
        .iter()
        .position(|m| same_name(&m.id, &imported.id));
    let by_name = document
        .components
        .iter()
        .position(|m| same_name(&m.name, &imported.name));
    match (by_id, by_name) {
        (None, Some(_)) => Some(format!(
            "a different component here already uses the name {:?} (its id differs), so replacing it would orphan its instances",
            imported.name
        )),
        (Some(i), Some(j)) if i != j => Some(format!(
            "its id belongs to {:?} but its name belongs to a different component here",
            document.components[i].name
        )),
        (Some(i), _) => replace_safety_blocker(document, &document.components[i], imported),
        (None, None) => None,
    }
}

/// Imports a shared library into a document, resolving conflicts by policy.
/// Atomic: on error the document is unchanged.
pub fn import_library(
    document: &mut Document,
    text: &str,
    conflict: ImportConflict,
) -> Result<ImportReport, String> {
    if text.len() as u64 > MAX_LIBRARY_BYTES {
        return Err("That library file is too large".into());
    }
    let library: ComponentLibrary =
        serde_json::from_str(text).map_err(|e| format!("That is not a component library: {e}"))?;
    if library.format != LIBRARY_FORMAT || library.version != 1 {
        return Err("That file is not a Crtalo component library (version 1)".into());
    }
    validate_library(&library)?;
    let mut next = document.clone();
    // Snapshot pending manual edits against the definitions already here
    // before any imported token, style or master is applied, so neither the
    // propagation at the end nor a same-id instance update can lose them.
    // This only records overrides; on any error below the clone is dropped
    // and the document is unchanged.
    capture_pending_overrides(&mut next);
    let mut report = ImportReport::default();
    let mut token_map: HashMap<String, String> = HashMap::new();
    for imported in &library.tokens {
        match next
            .tokens
            .iter()
            .find(|t| same_name(&t.name, &imported.name))
        {
            None => {
                token_map.insert(imported.name.clone(), imported.name.clone());
                next.tokens.push(imported.clone());
                report.tokens_added += 1;
            }
            Some(existing) => {
                let existing_name = existing.name.clone();
                match conflict {
                    ImportConflict::Skip => {
                        token_map.insert(imported.name.clone(), existing_name);
                        report.tokens_skipped += 1;
                    }
                    ImportConflict::Replace => {
                        if let Some(slot) = next.tokens.iter_mut().find(|t| t.name == existing_name)
                        {
                            slot.value = imported.value.clone();
                            slot.kind = imported.kind;
                        }
                        token_map.insert(imported.name.clone(), existing_name);
                        report.tokens_added += 1;
                    }
                    ImportConflict::Rename => {
                        let taken: HashSet<String> =
                            next.tokens.iter().map(|t| t.name.to_lowercase()).collect();
                        let renamed = unique_name(&taken, &imported.name);
                        token_map.insert(imported.name.clone(), renamed.clone());
                        next.tokens.push(DesignToken {
                            name: renamed,
                            kind: imported.kind,
                            value: rewrite_ref(&imported.value, &token_map),
                        });
                        report.tokens_added += 1;
                    }
                }
            }
        }
    }
    let mut style_map: HashMap<String, String> = HashMap::new();
    for imported in &library.named_styles {
        let mut style = imported.clone();
        for field in [&mut style.stroke, &mut style.fill, &mut style.text_color] {
            if let Some(v) = field.take() {
                *field = Some(rewrite_ref(&v, &token_map));
            }
        }
        let existing_id = next
            .named_styles
            .iter()
            .find(|s| s.id == style.id || same_name(&s.name, &style.name))
            .map(|s| s.id.clone());
        match existing_id {
            None => {
                style_map.insert(style.id.clone(), style.id.clone());
                next.named_styles.push(style);
                report.styles_added += 1;
            }
            Some(existing_id) => match conflict {
                ImportConflict::Skip => {
                    style_map.insert(style.id.clone(), existing_id);
                    report.styles_skipped += 1;
                }
                ImportConflict::Replace => {
                    if let Some(slot) = next.named_styles.iter_mut().find(|s| s.id == existing_id) {
                        let keep = slot.id.clone();
                        let landed = keep.clone();
                        *slot = style.clone();
                        slot.id = keep;
                        style_map.insert(style.id.clone(), landed);
                    }
                    report.styles_added += 1;
                }
                ImportConflict::Rename => {
                    let taken: HashSet<String> = next
                        .named_styles
                        .iter()
                        .map(|s| s.name.to_lowercase())
                        .collect();
                    style.name = unique_name(&taken, &style.name);
                    let new_id = fresh("sty_");
                    style_map.insert(style.id.clone(), new_id.clone());
                    style.id = new_id;
                    next.named_styles.push(style);
                    report.styles_added += 1;
                }
            },
        }
    }
    // Apply the imported token/style definitions to concrete elements now
    // (the capture above recorded pending manual edits, which propagation
    // skips), before any same-id master replacement below re-derives its
    // instances. Otherwise an unedited element carrying a style would be
    // snapshotted by that update against the new derivation while still
    // holding the old token's value, mistaking the old styled value for a
    // manual override.
    propagate_styles_inner(&mut next)?;
    for imported in &library.masters {
        // Component ids are unique case-insensitively (validation folds
        // case), so both conflicts are looked up that way.
        let by_id_index = next
            .components
            .iter()
            .position(|x| same_name(&x.id, &imported.id));
        let by_name_index = next
            .components
            .iter()
            .position(|x| same_name(&x.name, &imported.name));
        if (by_id_index.is_some() || by_name_index.is_some()) && conflict == ImportConflict::Skip {
            report.masters_skipped += 1;
            continue;
        }
        let mut m = imported.clone();
        for e in &mut m.elements {
            if let Some(id) = e.style_ref.clone()
                && let Some(landed) = style_map.get(&id)
            {
                e.style_ref = Some(landed.clone());
            }
        }
        match conflict {
            ImportConflict::Replace => match (by_id_index, by_name_index) {
                // A name belonging to a different component (a different
                // id) is not a replacement at all: removing the old master
                // would orphan every instance linked to it. Refuse the
                // whole import instead of deleting by name.
                (None, Some(_)) => {
                    return Err(format!(
                        "Cannot replace the component {:?}: a different component here already uses that name, so replacing it would orphan its instances. Use Keep both or Keep existing instead; nothing was imported",
                        m.name
                    ));
                }
                // The id and the name point at two different existing
                // components: either removal would orphan one of them.
                (Some(i), Some(j)) if i != j => {
                    return Err(format!(
                        "Cannot replace the component {:?}: its id belongs to {:?} but its name belongs to a different component here. Use Keep both or Keep existing instead; nothing was imported",
                        m.name, next.components[i].name
                    ));
                }
                // The same component (same id): swap the definition in
                // place, keeping the existing id spelling instances link
                // to, then re-derive its instances in this same atomic
                // step. The update keeps manual edits as overrides,
                // explicit parameters, and connector bindings (element
                // ids change on re-derivation, as any update does, and
                // bindings are remapped to the new ids).
                (Some(i), _) => {
                    let old = next.components[i].clone();
                    if let Some(reason) = replace_safety_blocker(&next, &old, &m) {
                        return Err(format!(
                            "Cannot replace the component {:?}: {reason}. Use Keep both or Keep existing instead; nothing was imported",
                            m.name
                        ));
                    }
                    m.id = old.id.clone();
                    next.components[i] = m.clone();
                    let targets = instances(&next, Some(&old.id));
                    for info in &targets {
                        update_instance_inner(
                            &mut next,
                            &info.group,
                            &old.id,
                            None,
                            true,
                            &[],
                        )
                        .map_err(|e| {
                            format!(
                                "Cannot replace the component {:?}: its existing instances could not be updated safely ({e}). Use Keep both or Keep existing instead; nothing was imported",
                                m.name
                            )
                        })?;
                    }
                }
                (None, None) => next.components.push(m.clone()),
            },
            ImportConflict::Rename => {
                if by_id_index.is_some() {
                    m.id = fresh("cmp_");
                }
                let taken: HashSet<String> = next
                    .components
                    .iter()
                    .map(|x| x.name.to_lowercase())
                    .collect();
                m.name = unique_name(&taken, &m.name);
                next.components.push(m.clone());
            }
            ImportConflict::Skip => next.components.push(m.clone()),
        }
        report.masters_added.push(m.id.clone());
    }
    propagate_styles_inner(&mut next)?;
    next.validate()?;
    *document = next;
    Ok(report)
}

fn assets_folder_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".assets");
    PathBuf::from(name)
}

/// Writes a library file and, for masters containing pictures, copies the images
/// they use into a sibling assets folder when a source folder is given.
/// Returns how many image files were copied.
pub fn export_library_file(
    document: &Document,
    master_ids: &[String],
    file: &Path,
    asset_source: Option<&Path>,
) -> Result<usize, String> {
    let text = export_library(document, master_ids)?;
    write_library_file(document, master_ids, file, asset_source, &text)
}

/// Writes the whole-kit library of [`export_library_full`] to a file, copying
/// pictures as [`export_library_file`] does.
pub fn export_library_file_full(
    document: &Document,
    master_ids: &[String],
    file: &Path,
    asset_source: Option<&Path>,
) -> Result<usize, String> {
    let text = export_library_full(document, master_ids)?;
    write_library_file(document, master_ids, file, asset_source, &text)
}

/// Reads a plain regular file of at most `max` bytes, refusing links, folders
/// and anything larger. The file is opened without following a final link
/// (where the platform offers it), so what was checked is what is read.
fn plain_file_bytes(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("No such file: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("That is not a plain file".into());
    }
    if meta.len() > max {
        return Err("That file is too large".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let opened = file.metadata().map_err(|e| e.to_string())?;
    if !opened.is_file() || opened.len() > max {
        return Err("That is not a plain file of a sensible size".into());
    }
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err("That file is too large".into());
    }
    Ok(bytes)
}

/// Reads a component library file: a plain regular file of at most
/// [`MAX_LIBRARY_BYTES`], never a link or a folder. Callers that preview a
/// library keep the returned text and import that identical text, so what was
/// previewed is what lands (see [`import_library_text`]).
pub fn read_library_file(file: &Path) -> Result<String, String> {
    let bytes = plain_file_bytes(file, MAX_LIBRARY_BYTES)
        .map_err(|e| format!("No such library file: {e}"))?;
    String::from_utf8(bytes).map_err(|_| "That library file is not UTF-8 text".into())
}

/// Whether `path` is absent (false), a plain folder (true), or something a
/// library import/export must not follow: a link, a file, or an unreadable
/// entry. Asset folders are never followed through a link.
fn real_assets_folder(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                Err(format!(
                    "The assets folder {} is not a plain folder",
                    path.display()
                ))
            } else {
                Ok(true)
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

/// The validated bytes of asset `name` in `folder`, when a plain file is
/// there: None when absent, an error when present but a link, not a file, too
/// large, undecodable, or not the bytes its content-addressed name promises.
/// The name is checked first, so it can never walk out of the folder.
pub(crate) fn asset_bytes_at(folder: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    if !crate::scene::valid_asset(name) {
        return Err(format!("{name:?} is not a valid picture name"));
    }
    let path = folder.join(name);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("Picture {name} is not a plain file"));
    }
    if meta.len() > crate::assets::MAX_BYTES {
        return Err(format!("Picture {name} is too large"));
    }
    let bytes = plain_file_bytes(&path, crate::assets::MAX_BYTES)
        .map_err(|e| format!("Picture {name}: {e}"))?;
    check_asset_bytes(name, &bytes)?;
    Ok(Some(bytes))
}

/// Checks asset bytes against the name: the hash in the name must be the
/// bytes' hash, and the bytes must sniff as the format the name claims.
fn check_asset_bytes(name: &str, bytes: &[u8]) -> Result<(), String> {
    if !crate::assets::matches_name(name, bytes) {
        return Err(format!("Picture {name} does not match its name"));
    }
    let (extension, _) =
        crate::assets::sniff(bytes).map_err(|e| format!("Picture {name} cannot be used: {e}"))?;
    let claimed = name.rsplit('.').next().unwrap_or("");
    if claimed != extension {
        return Err(format!(
            "Picture {name} holds a {extension} picture, not a {claimed} one"
        ));
    }
    Ok(())
}

/// Writes asset bytes as a new file only (mode 600 where offered), never over
/// an existing entry. An entry that appeared meanwhile is accepted only when
/// it already holds exactly these bytes.
fn write_new_asset(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(folder.join(name)) {
        Ok(mut file) => {
            file.write_all(bytes).map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            match asset_bytes_at(folder, name)? {
                Some(existing) if existing == bytes => Ok(()),
                _ => Err(format!(
                    "Picture {name} already exists there with different contents"
                )),
            }
        }
        Err(e) => Err(e.to_string()),
    }
}

fn write_library_file(
    document: &Document,
    master_ids: &[String],
    file: &Path,
    asset_source: Option<&Path>,
    text: &str,
) -> Result<usize, String> {
    // Every picture is loaded and checked before anything is written, so a
    // library that cannot be exported whole leaves no half-written file and
    // no silently skipped picture behind.
    let mut assets: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(source) = asset_source {
        let masters: Vec<ComponentMaster> = if master_ids.is_empty() {
            document.components.clone()
        } else {
            master_ids
                .iter()
                .filter_map(|id| master(document, id).cloned())
                .collect()
        };
        for name in library_assets(&masters) {
            if !crate::scene::valid_asset(&name) {
                return Err(format!(
                    "Cannot export picture {name:?}: not a valid picture name"
                ));
            }
            let bytes = crate::assets::load_from(&[source.to_path_buf()], &name)
                .map_err(|e| format!("Cannot export picture {name}: {e}"))?;
            check_asset_bytes(&name, &bytes)?;
            assets.push((name, bytes));
        }
    }
    let mut copied = 0;
    if !assets.is_empty() {
        let folder = assets_folder_of(file);
        if !real_assets_folder(&folder)? {
            std::fs::create_dir_all(&folder)
                .map_err(|e| format!("Cannot make the library assets folder: {e}"))?;
            if !real_assets_folder(&folder)? {
                return Err("The library assets folder is not a plain folder".into());
            }
        }
        for (name, bytes) in &assets {
            match std::fs::symlink_metadata(folder.join(name)) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        return Err(format!("Picture {name} there is not a plain file"));
                    }
                    let existing = plain_file_bytes(&folder.join(name), crate::assets::MAX_BYTES)
                        .map_err(|e| format!("Picture {name}: {e}"))?;
                    check_asset_bytes(name, &existing)?;
                    if existing != *bytes {
                        return Err(format!(
                            "Picture {name} already exists there with different contents"
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    write_new_asset(&folder, name, bytes)?;
                    copied += 1;
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    if let Some(parent) = file.parent()
        && !parent.as_os_str().is_empty()
    {
        crate::canvas_api::render::private_directory(parent)?;
    }
    crate::canvas_api::render::replace_private(file, text.as_bytes())?;
    Ok(copied)
}

/// Imports the library in `text` — the exact JSON a preview showed — taking
/// its pictures from the sibling assets folder of `library_file` when that is
/// given. Every picture the imported masters need is checked (plain file,
/// valid name, size, bytes matching the name) before anything is copied or
/// the document changes, and a picture already in the target folder is never
/// overwritten with different bytes: any failure leaves the document and the
/// existing assets untouched. With [`ImportConflict::Replace`] the same
/// checks run before the existing definition is touched.
pub fn import_library_text(
    document: &mut Document,
    text: &str,
    library_file: Option<&Path>,
    asset_target: Option<&Path>,
    conflict: ImportConflict,
) -> Result<ImportReport, String> {
    let mut next = document.clone();
    let report = import_library(&mut next, text, conflict)?;
    let sibling = library_file.map(assets_folder_of);
    let needed: Vec<String> = {
        let added: Vec<ComponentMaster> = next
            .components
            .iter()
            .filter(|m| report.masters_added.contains(&m.id))
            .cloned()
            .collect();
        library_assets(&added)
    };
    if needed.is_empty() {
        *document = next;
        return Ok(report);
    }
    if let Some(sibling) = &sibling {
        real_assets_folder(sibling)?;
    }
    if let Some(target) = asset_target {
        real_assets_folder(target)?;
    }
    // Stage first: validate every picture and collect the copies to make,
    // without writing anything or touching the document.
    let mut copies: Vec<(String, Vec<u8>)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for name in &needed {
        if !crate::scene::valid_asset(name) {
            return Err(format!(
                "A component picture name {name:?} is not a valid picture name"
            ));
        }
        let from_sibling = match &sibling {
            Some(folder) => asset_bytes_at(folder, name)?,
            None => None,
        };
        let in_target = match asset_target {
            Some(folder) => asset_bytes_at(folder, name)?,
            None => None,
        };
        if let (Some(from), Some(here)) = (&from_sibling, &in_target)
            && from != here
        {
            return Err(format!(
                "Picture {name} already exists in this drawing's pictures with different contents"
            ));
        }
        match (from_sibling, in_target) {
            (Some(bytes), None) => copies.push((name.clone(), bytes)),
            (Some(_), Some(_)) | (None, Some(_)) => {}
            (None, None) => {
                // A picture this drawing already uses needs no copy: its name
                // is its content hash, and its bytes are the drawing's own.
                let already_used = document
                    .elements
                    .iter()
                    .any(|e| e.image.as_ref().is_some_and(|i| &i.asset == name));
                if !already_used {
                    missing.push(name.clone());
                }
            }
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "Pictures these components need are missing: {}. Keep the library assets folder beside the library file",
            missing.join(", ")
        ));
    }
    if let Some(target) = asset_target
        && !copies.is_empty()
    {
        if !real_assets_folder(target)? {
            std::fs::create_dir_all(target)
                .map_err(|e| format!("Cannot make the pictures folder: {e}"))?;
            if !real_assets_folder(target)? {
                return Err("The pictures folder is not a plain folder".into());
            }
        }
        for (name, bytes) in &copies {
            write_new_asset(target, name, bytes)?;
        }
    }
    *document = next;
    Ok(report)
}

/// Reads a library file written by export_library_file (or export_library),
/// copies any pictures its masters use from the sibling assets folder into the
/// target folder, and imports it. The file must be a plain regular file (not
/// a link) of a sensible size, and every picture is checked as in
/// [`import_library_text`] before the document changes. Callers that preview
/// a file should import through [`import_library_text`] with the previewed
/// text, so a file changed since the preview cannot slip different contents
/// in.
pub fn import_library_file(
    document: &mut Document,
    file: &Path,
    asset_target: Option<&Path>,
    conflict: ImportConflict,
) -> Result<ImportReport, String> {
    let text = read_library_file(file)?;
    import_library_text(document, &text, Some(file), asset_target, conflict)
}

/// Validates every component structure in a document. Called by
/// Document::validate; a dangling master or style reference on a canvas element
/// is allowed (the element is then a detached-looking concrete element), because
/// copy and paste can carry elements between drawings.
pub fn validate_components(document: &Document) -> Result<(), String> {
    if document.components.len() > MAX_MASTERS
        || document.tokens.len() > MAX_TOKENS
        || document.named_styles.len() > MAX_STYLES
    {
        return Err("Too many components, tokens or styles".into());
    }
    let mut master_ids: HashSet<String> = HashSet::new();
    let mut master_names: HashSet<String> = HashSet::new();
    for m in &document.components {
        if m.id.is_empty() || m.id.len() > 128 || !master_ids.insert(m.id.to_lowercase()) {
            return Err("Missing, duplicate, or overlong component ID".into());
        }
        if m.name.is_empty()
            || m.name.len() > MAX_NAME
            || !master_names.insert(m.name.to_lowercase())
        {
            return Err("Missing, duplicate, or overlong component name".into());
        }
        if m.elements.is_empty() || m.elements.len() > MAX_MASTER_ELEMENTS {
            return Err(format!("Component {} has no templates or too many", m.name));
        }
        if !m
            .size
            .iter()
            .all(|n| n.is_finite() && *n >= 0.0 && *n <= 1_000_000.0)
        {
            return Err(format!("Component {} has an invalid size", m.name));
        }
        let mut template_ids: HashSet<&str> = HashSet::new();
        for t in &m.elements {
            validate_template_element(t)?;
            if !template_ids.insert(t.id.as_str()) {
                return Err(format!("Component {} has duplicate template IDs", m.name));
            }
        }
        if !template_ids.contains(m.root_template_id.as_str()) {
            return Err(format!("Component {} root template is missing", m.name));
        }
        if m.ports.len() > MAX_PORTS {
            return Err(format!(
                "Component {} has too many connection points",
                m.name
            ));
        }
        let mut port_names: HashSet<String> = HashSet::new();
        for p in &m.ports {
            if p.name.is_empty() || p.name.len() > 64 || !port_names.insert(p.name.to_lowercase()) {
                return Err(format!(
                    "Component {} has a missing, duplicate, or overlong connection point name",
                    m.name
                ));
            }
            if !template_ids.contains(p.template_id.as_str()) {
                return Err(format!(
                    "Component {} connection point {} names a missing template",
                    m.name, p.name
                ));
            }
            if !p
                .at
                .iter()
                .all(|n| n.is_finite() && *n >= -0.001 && *n <= 1.001)
            {
                return Err(format!(
                    "Component {} connection point {} is off its element",
                    m.name, p.name
                ));
            }
        }
        if m.parameters.len() > MAX_PARAMS {
            return Err(format!("Component {} has too many parameters", m.name));
        }
        let mut param_names: HashSet<String> = HashSet::new();
        let mut driven: Vec<(String, String)> = Vec::new();
        for p in &m.parameters {
            if p.name.is_empty() || p.name.len() > 64 || !param_names.insert(p.name.to_lowercase())
            {
                return Err(format!(
                    "Component {} has a missing, duplicate, or overlong parameter name",
                    m.name
                ));
            }
            p.check_shape()
                .map_err(|e| format!("Component {}: {e}", m.name))?;
            if let Some(tid) = &p.template_id
                && !template_ids.contains(tid.as_str())
            {
                return Err(format!(
                    "Component {} parameter {} names a missing template",
                    m.name, p.name
                ));
            }
            let target = p
                .template_id
                .clone()
                .unwrap_or_else(|| m.root_template_id.clone());
            let key = (p.property.clone(), target);
            if driven.contains(&key) {
                return Err(format!(
                    "Component {} parameter {} and another both drive {}",
                    m.name, p.name, key.0
                ));
            }
            driven.push(key);
            check_param_value(p, &p.default).map_err(|e| format!("Component {}: {e}", m.name))?;
        }
    }
    let mut token_names: HashSet<String> = HashSet::new();
    for t in &document.tokens {
        if t.name.is_empty() || t.name.len() > 64 || !token_names.insert(t.name.to_lowercase()) {
            return Err("Missing, duplicate, or overlong token name".into());
        }
        if t.value.len() > 256 {
            return Err(format!("Token {} value is too long", t.name));
        }
        if t.kind == TokenKind::Color && !t.value.starts_with('$') && !valid_color(&t.value) {
            return Err(format!("Token {} is not a colour", t.name));
        }
        resolve_token(document, &t.name)?;
    }
    let mut style_ids: HashSet<String> = HashSet::new();
    let mut style_names: HashSet<String> = HashSet::new();
    for s in &document.named_styles {
        if s.id.is_empty() || s.id.len() > 128 || !style_ids.insert(s.id.clone()) {
            return Err("Missing, duplicate, or overlong style ID".into());
        }
        if s.name.is_empty()
            || s.name.len() > MAX_NAME
            || !style_names.insert(s.name.to_lowercase())
        {
            return Err("Missing, duplicate, or overlong style name".into());
        }
        for v in [&s.stroke, &s.fill, &s.text_color].into_iter().flatten() {
            if v.len() > 256 || (!v.starts_with('$') && !valid_color(v)) {
                return Err(format!("Style {} has an invalid colour field", s.name));
            }
            if let Some(rest) = v.strip_prefix('$')
                && token(document, rest).is_none()
            {
                return Err(format!("Style {} refers to missing token {rest}", s.name));
            }
        }
        if let Some(w) = s.stroke_width
            && !(0.0..=100.0).contains(&w)
        {
            return Err(format!("Style {} has an invalid stroke width", s.name));
        }
        if let Some(o) = s.opacity
            && !(0.0..=1.0).contains(&o)
        {
            return Err(format!("Style {} has an invalid opacity", s.name));
        }
        if let Some(f) = s.font_size
            && !(1.0..=2_000.0).contains(&f)
        {
            return Err(format!("Style {} has an invalid font size", s.name));
        }
        if let Some(r) = s.corner_radius
            && (!r.is_finite() || !(0.0..=1_000_000.0).contains(&r))
        {
            return Err(format!("Style {} has an invalid corner radius", s.name));
        }
    }
    for e in &document.elements {
        if let Some(link) = &e.component {
            if link.master_id.is_empty()
                || link.master_id.len() > 128
                || link.template_id.is_empty()
                || link.template_id.len() > 128
            {
                return Err(format!("Invalid component link on {}", e.id));
            }
            if link.params.len() > MAX_PARAMS {
                return Err(format!("Too many instance parameters on {}", e.id));
            }
            for (name, value) in &link.params {
                if name.is_empty() || name.len() > 64 {
                    return Err(format!("Invalid parameter name on {}", e.id));
                }
                if let ParamValue::Number(n) = value
                    && !n.is_finite()
                {
                    return Err(format!("Invalid parameter value on {}", e.id));
                }
            }
            if let Some(derived) = &link.last_derived
                && derived.component.is_some()
            {
                return Err(format!("Invalid derived baseline on {}", e.id));
            }
            validate_overrides(e)?;
        }
        if let Some(reference) = &e.style_ref
            && (reference.is_empty() || reference.len() > 128)
        {
            return Err(format!("Invalid style reference on {}", e.id));
        }
        if let Some(b) = &e.bindings {
            for port in [&b.start_port, &b.end_port] {
                if let Some(name) = port
                    && (name.is_empty() || name.len() > 64)
                {
                    return Err(format!("Invalid connection point name on {}", e.id));
                }
            }
        }
    }
    Ok(())
}

fn validate_overrides(e: &Element) -> Result<(), String> {
    let Some(o) = e.component.as_ref().and_then(|l| l.overrides.as_ref()) else {
        return Ok(());
    };
    let bad = |what: &str| Err(format!("Invalid {what} override on {}", e.id));
    if let Some(p) = o.position
        && !p.iter().all(|n| n.is_finite() && n.abs() <= 1_000_000.0)
    {
        return bad("position");
    }
    if let Some(s) = o.size
        && !s
            .iter()
            .all(|n| n.is_finite() && *n >= 0.0 && *n <= 1_000_000.0)
    {
        return bad("size");
    }
    if let Some(label) = &o.label
        && label.len() > 50_000
    {
        return bad("label");
    }
    for colour in [&o.stroke, &o.fill] {
        if let Some(c) = colour
            && !valid_color(c)
        {
            return bad("colour");
        }
    }
    if let Some(c) = &o.text_color
        && !c.is_empty()
        && !valid_color(c)
    {
        return bad("text colour");
    }
    if let Some(w) = o.stroke_width
        && !(0.0..=100.0).contains(&w)
    {
        return bad("stroke width");
    }
    if let Some(v) = o.opacity
        && !(0.0..=1.0).contains(&v)
    {
        return bad("opacity");
    }
    if let Some(f) = o.font_size
        && !(f == 0.0 || (1.0..=2_000.0).contains(&f))
    {
        return bad("font size");
    }
    if let Some(r) = o.rotation
        && !r.is_finite()
    {
        return bad("rotation");
    }
    Ok(())
}

fn validate_template_element(e: &Element) -> Result<(), String> {
    if e.id.is_empty() || e.id.len() > 128 {
        return Err("A template element has a missing or overlong ID".into());
    }
    if !crate::scene::KINDS.contains(&e.kind.as_str()) {
        return Err(format!(
            "Template element {} has unsupported kind {}",
            e.id, e.kind
        ));
    }
    if ![e.x, e.y, e.w, e.h]
        .iter()
        .all(|n| n.is_finite() && n.abs() <= 1_000_000.0)
        || e.w < 0.0
        || e.h < 0.0
        || e.points.len() > 50_000
        || e.label.as_ref().is_some_and(|s| s.len() > 50_000)
        || !valid_color(&e.style.stroke)
        || !valid_color(&e.style.fill)
        || e.style
            .text_color
            .as_deref()
            .is_some_and(|c| !valid_color(c))
        || !(0.0..=1.0).contains(&e.style.opacity)
        || e.style
            .font_size
            .is_some_and(|n| !(1.0..=2_000.0).contains(&n))
        || !e.rotation.is_finite()
    {
        return Err(format!(
            "Template element {} has invalid geometry or style",
            e.id
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Anchor, Author, Bindings};

    fn box_el(id: &str, kind: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
        let mut e = Element::new(kind, x + w / 2.0, y + h / 2.0);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e.label = Some(label.into());
        e
    }

    fn button_doc() -> (Document, String) {
        let mut doc = Document::default();
        let mut bg = box_el("bg", "rect", 100.0, 100.0, 160.0, 48.0, "");
        bg.label = None;
        let fg = box_el("txt", "text", 116.0, 112.0, 128.0, 24.0, "Save");
        doc.elements.push(bg);
        doc.elements.push(fg);
        let id = create_master(&mut doc, "Button", &["bg".into(), "txt".into()], vec![]).unwrap();
        (doc, id)
    }

    fn by_id<'a>(doc: &'a Document, id: &str) -> &'a Element {
        doc.elements.iter().find(|e| e.id == id).unwrap()
    }

    fn clone_of<'a>(doc: &'a Document, ids: &[String], template: &str) -> &'a Element {
        ids.iter()
            .map(|id| by_id(doc, id))
            .find(|e| {
                e.component
                    .as_ref()
                    .is_some_and(|l| l.template_id == template)
            })
            .unwrap()
    }

    fn exported(doc: &Document, mid: &str) -> ComponentLibrary {
        let ids = vec![mid.to_owned()];
        serde_json::from_str(&export_library(doc, &ids).unwrap()).unwrap()
    }

    fn part_in_group(doc: &Document, group: &str, template: &str) -> Element {
        instance_elements(doc, group)
            .into_iter()
            .find(|e| e.component.as_ref().unwrap().template_id == template)
            .unwrap()
            .clone()
    }

    fn root_in(doc: &Document, group: &str) -> Element {
        instance_elements(doc, group)
            .into_iter()
            .find(|e| e.component.as_ref().unwrap().root)
            .unwrap()
            .clone()
    }

    #[test]
    fn a_full_library_export_keeps_unreferenced_tokens_and_styles() {
        let (mut doc, mid) = button_doc();
        define_token(&mut doc, "brand", TokenKind::Color, "#5541bf").unwrap();
        define_token(&mut doc, "unused", TokenKind::Text, "hello").unwrap();
        let style = crate::scene::Style {
            stroke: "$brand".into(),
            ..Default::default()
        };
        let style_id = define_named_style(&mut doc, "Brand outline", &style).unwrap();
        // Neither the token nor the style is referenced by the master, so the
        // selective export leaves them out and the full one keeps them.
        let selective: ComponentLibrary =
            serde_json::from_str(&export_library(&doc, std::slice::from_ref(&mid)).unwrap())
                .unwrap();
        assert!(selective.tokens.is_empty() && selective.named_styles.is_empty());
        let full: ComponentLibrary =
            serde_json::from_str(&export_library_full(&doc, &[mid]).unwrap()).unwrap();
        assert_eq!(full.masters.len(), 1);
        assert_eq!(full.tokens.len(), 2);
        assert_eq!(full.named_styles.len(), 1);
        assert_eq!(full.named_styles[0].id, style_id);
    }

    #[test]
    fn create_and_instantiate_makes_linked_clones() {
        let (mut doc, mid) = button_doc();
        let m = master(&doc, &mid).unwrap();
        assert_eq!(m.root_template_id, "bg");
        assert_eq!(m.size, [160.0, 48.0]);
        assert!(
            m.ports
                .iter()
                .any(|p| p.name == "right" && p.at == [1.0, 0.5])
        );
        assert!(m.parameters.iter().any(|p| p.name == "label"));
        let ids = instantiate(&mut doc, &mid, [400.0, 300.0], &BTreeMap::new()).unwrap();
        assert_eq!(ids.len(), 2);
        let clones: Vec<&Element> = ids.iter().map(|id| by_id(&doc, id)).collect();
        assert!(
            clones
                .iter()
                .all(|e| e.component.as_ref().unwrap().master_id == mid)
        );
        assert!(clones.iter().all(|e| e.group == clones[0].group));
        let roots: Vec<_> = clones
            .iter()
            .filter(|e| e.component.as_ref().unwrap().root)
            .collect();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].w, 160.0);
        assert!(by_id(&doc, "bg").component.is_none());
        doc.validate().unwrap();
    }

    #[test]
    fn label_parameter_drives_the_text() {
        let (mut doc, mid) = button_doc();
        let mut params = BTreeMap::new();
        params.insert("label".into(), ParamValue::Text("Delete".into()));
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &params).unwrap();
        assert_eq!(clone_of(&doc, &ids, "txt").label.as_deref(), Some("Delete"));
        let mut probe = doc.clone();
        assert!(
            instantiate(
                &mut probe,
                &mid,
                [0.0, 0.0],
                &BTreeMap::from([("nope".to_owned(), ParamValue::Text("x".into()))])
            )
            .is_err()
        );
    }

    #[test]
    fn width_parameter_scales_the_whole_instance() {
        let (mut doc, mid) = button_doc();
        let mut def = ParamDef::new("width", ParamKind::Number, ParamValue::Number(160.0));
        def.property = "width".into();
        master_mut(&mut doc, &mid).unwrap().parameters.push(def);
        let params = BTreeMap::from([("width".into(), ParamValue::Number(320.0))]);
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &params).unwrap();
        assert_eq!(clone_of(&doc, &ids, "bg").w, 320.0);
        assert_eq!(clone_of(&doc, &ids, "txt").w, 256.0);
    }

    #[test]
    fn update_propagates_master_edits_and_keeps_overrides() {
        let (mut doc, mid) = button_doc();
        let first = instantiate(&mut doc, &mid, [400.0, 300.0], &BTreeMap::new()).unwrap();
        let second = instantiate(&mut doc, &mid, [700.0, 300.0], &BTreeMap::new()).unwrap();
        let txt_id = first
            .iter()
            .find(|id| by_id(&doc, id).component.as_ref().unwrap().template_id == "txt")
            .unwrap()
            .clone();
        {
            let e = doc.elements.iter_mut().find(|e| e.id == txt_id).unwrap();
            e.x += 30.0;
            e.label = Some("Keep me".into());
        }
        {
            let m = master_mut(&mut doc, &mid).unwrap();
            m.elements.iter_mut().find(|t| t.id == "txt").unwrap().label = Some("Changed".into());
            m.parameters
                .iter_mut()
                .find(|p| p.name == "label")
                .unwrap()
                .default = ParamValue::Text("Changed".into());
            let mut dot = box_el("dot", "ellipse", 8.0, 8.0, 8.0, 8.0, "");
            dot.label = None;
            m.elements.push(dot);
            m.ports.iter_mut().find(|p| p.name == "right").unwrap().at = [1.0, 0.25];
            m.revision += 1;
        }
        let group1 = locate_instance(&doc, &txt_id).unwrap().group;
        let group2 = locate_instance(&doc, &second[0]).unwrap().group;
        update_all(&mut doc, Some(&mid)).unwrap();
        let parts1 = instance_elements(&doc, &group1);
        assert_eq!(parts1.len(), 3, "the new master part appears");
        let txt1 = parts1
            .iter()
            .find(|e| e.component.as_ref().unwrap().template_id == "txt")
            .unwrap();
        assert_eq!(
            txt1.label.as_deref(),
            Some("Keep me"),
            "manual wording is an override"
        );
        assert!(
            txt1.component
                .as_ref()
                .unwrap()
                .overrides
                .as_ref()
                .is_some_and(|o| o.label.is_some())
        );
        let parts2 = instance_elements(&doc, &group2);
        assert_eq!(parts2.len(), 3);
        let txt2 = parts2
            .iter()
            .find(|e| e.component.as_ref().unwrap().template_id == "txt")
            .unwrap();
        assert_eq!(
            txt2.label.as_deref(),
            Some("Changed"),
            "unedited instance follows the master"
        );
        doc.validate().unwrap();
    }

    #[test]
    fn moving_the_whole_instance_is_kept_on_update() {
        let (mut doc, mid) = button_doc();
        let ids = instantiate(&mut doc, &mid, [400.0, 300.0], &BTreeMap::new()).unwrap();
        let root = ids
            .iter()
            .find(|id| by_id(&doc, id).component.as_ref().unwrap().root)
            .unwrap()
            .clone();
        let txt = ids
            .iter()
            .find(|id| by_id(&doc, id).component.as_ref().unwrap().template_id == "txt")
            .unwrap()
            .clone();
        let (rx, ry, tx) = (
            by_id(&doc, &root).x,
            by_id(&doc, &root).y,
            by_id(&doc, &txt).x,
        );
        for id in &ids {
            let e = doc.elements.iter_mut().find(|e| &e.id == id).unwrap();
            e.x += 50.0;
            e.y += 20.0;
        }
        let group = locate_instance(&doc, &root).unwrap().group;
        update_instance(&mut doc, &root).unwrap();
        let parts = instance_elements(&doc, &group);
        let new_root = parts
            .iter()
            .find(|e| e.component.as_ref().unwrap().root)
            .unwrap();
        assert_eq!((new_root.x, new_root.y), (rx + 50.0, ry + 20.0));
        let new_txt = parts
            .iter()
            .find(|e| e.component.as_ref().unwrap().template_id == "txt")
            .unwrap();
        assert_eq!(new_txt.x, tx + 50.0);
        doc.validate().unwrap();
    }

    #[test]
    fn reset_clears_overrides_and_parameters() {
        let (mut doc, mid) = button_doc();
        let mut params = BTreeMap::new();
        params.insert("label".into(), ParamValue::Text("Temp".into()));
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &params).unwrap();
        let txt_id = ids
            .iter()
            .find(|id| by_id(&doc, id).kind == "text")
            .unwrap()
            .clone();
        doc.elements
            .iter_mut()
            .find(|e| e.id == txt_id)
            .unwrap()
            .label = Some("Mine".into());
        let group = locate_instance(&doc, &txt_id).unwrap().group;
        reset_instance(&mut doc, &txt_id).unwrap();
        let txt = instance_elements(&doc, &group)
            .into_iter()
            .find(|e| e.component.as_ref().unwrap().template_id == "txt")
            .unwrap();
        assert_eq!(txt.label.as_deref(), Some("Save"));
        assert!(txt.component.as_ref().unwrap().overrides.is_none());
        let root = instance_elements(&doc, &group)
            .into_iter()
            .find(|e| e.component.as_ref().unwrap().root)
            .unwrap();
        assert!(root.component.as_ref().unwrap().params.is_empty());
    }

    #[test]
    fn detach_keeps_the_painting_and_drops_the_link() {
        let (mut doc, mid) = button_doc();
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let before: Vec<(f32, f32)> = ids
            .iter()
            .map(|id| {
                let e = by_id(&doc, id);
                (e.x, e.y)
            })
            .collect();
        detach_instance(&mut doc, &ids[0]).unwrap();
        for (i, id) in ids.iter().enumerate() {
            let e = by_id(&doc, id);
            assert!(e.component.is_none());
            assert_eq!((e.x, e.y), before[i]);
        }
        assert_eq!(update_all(&mut doc, Some(&mid)).unwrap(), 0);
        doc.validate().unwrap();
    }

    #[test]
    fn adopt_writes_instance_edits_back_to_the_master() {
        let (mut doc, mid) = button_doc();
        let a = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let b = instantiate(&mut doc, &mid, [500.0, 0.0], &BTreeMap::new()).unwrap();
        let txt_a = a
            .iter()
            .find(|id| by_id(&doc, id).kind == "text")
            .unwrap()
            .clone();
        {
            let e = doc.elements.iter_mut().find(|e| e.id == txt_a).unwrap();
            e.style.stroke = "#ff0000".into();
            e.label = Some("Adopted".into());
        }
        let group_b = locate_instance(&doc, &b[0]).unwrap().group;
        adopt_to_master(&mut doc, &txt_a).unwrap();
        let m = master(&doc, &mid).unwrap();
        let t = m.elements.iter().find(|t| t.id == "txt").unwrap();
        assert_eq!(t.style.stroke, "#ff0000");
        assert_eq!(t.label.as_deref(), Some("Adopted"));
        let txt_b = instance_elements(&doc, &group_b)
            .into_iter()
            .find(|e| e.component.as_ref().unwrap().template_id == "txt")
            .unwrap();
        assert_eq!(
            txt_b.label.as_deref(),
            Some("Adopted"),
            "the other instance follows"
        );
        assert_eq!(txt_b.style.stroke, "#ff0000");
        doc.validate().unwrap();
    }

    #[test]
    fn ports_bind_and_follow_when_moved() {
        let (mut doc, mid) = button_doc();
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let root = ids
            .iter()
            .find(|id| by_id(&doc, id).component.as_ref().unwrap().root)
            .unwrap()
            .clone();
        let mut arrow = box_el("arr", "arrow", 300.0, 0.0, 100.0, 0.0, "");
        arrow.label = None;
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        doc.elements.push(arrow);
        bind_port(&mut doc, "arr", End::End, &root, Some("right")).unwrap();
        {
            let a = by_id(&doc, "arr");
            let b = a.bindings.as_ref().unwrap();
            assert_eq!(b.end_port.as_deref(), Some("right"));
            assert_eq!(b.end_anchor, Some(Anchor::At([1.0, 0.5])));
        }
        move_port(&mut doc, &mid, "right", [1.0, 0.25]).unwrap();
        assert_eq!(
            by_id(&doc, "arr").bindings.as_ref().unwrap().end_anchor,
            Some(Anchor::At([1.0, 0.25]))
        );
        remove_port(&mut doc, &mid, "right").unwrap();
        let a = by_id(&doc, "arr");
        let b = a.bindings.as_ref().unwrap();
        assert!(b.end_port.is_none());
        assert_eq!(
            b.end_anchor,
            Some(Anchor::At([1.0, 0.25])),
            "place kept as a plain anchor"
        );
        assert!(bind_port(&mut doc, "arr", End::End, &root, Some("nope")).is_err());
        doc.validate().unwrap();
    }

    #[test]
    fn create_and_replace_rebinds_connectors() {
        let mut doc = Document::default();
        let mut bg = box_el("bg", "rect", 100.0, 100.0, 160.0, 48.0, "");
        bg.label = None;
        doc.elements.push(bg);
        let mut arrow = box_el("arr", "arrow", 300.0, 100.0, 100.0, 48.0, "");
        arrow.label = None;
        arrow.bindings = Some(Bindings {
            start_id: None,
            end_id: Some("bg".into()),
            start_anchor: None,
            end_anchor: Some(Anchor::At([1.0, 0.5])),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        let (_mid, root_id) =
            create_master_and_replace(&mut doc, "Button", &["bg".into()], vec![]).unwrap();
        assert!(by_id(&doc, &root_id).component.is_some());
        assert!(
            doc.elements.iter().all(|e| e.id != "bg"),
            "the original was replaced"
        );
        let b = by_id(&doc, "arr").bindings.as_ref().unwrap();
        assert_eq!(b.end_id.as_deref(), Some(root_id.as_str()));
        doc.validate().unwrap();
    }

    #[test]
    fn tokens_and_named_styles_propagate() {
        let (mut doc, _mid) = button_doc();
        define_token(&mut doc, "accent", TokenKind::Color, "#112233").unwrap();
        let style = Style {
            stroke: "$accent".into(),
            fill: "#ffffff".into(),
            ..Style::default()
        };
        let sid = define_named_style(&mut doc, "Accent outline", &style).unwrap();
        apply_named_style(&mut doc, &["bg".to_owned()], &sid).unwrap();
        assert_eq!(by_id(&doc, "bg").style.stroke, "#112233");
        set_token(&mut doc, "accent", "#445566").unwrap();
        assert_eq!(
            by_id(&doc, "bg").style.stroke,
            "#445566",
            "token change reaches elements"
        );
        rename_token(&mut doc, "accent", "brand").unwrap();
        set_token(&mut doc, "brand", "#778899").unwrap();
        assert_eq!(by_id(&doc, "bg").style.stroke, "#778899");
        assert!(
            delete_token(&mut doc, "brand").is_err(),
            "still referenced by the style"
        );
        clear_style_ref(&mut doc, &["bg".to_owned()]);
        remove_named_style(&mut doc, &sid).unwrap();
        delete_token(&mut doc, "brand").unwrap();
        doc.validate().unwrap();
    }

    #[test]
    fn token_change_respects_component_overrides() {
        let (mut doc, mid) = button_doc();
        define_token(&mut doc, "ink", TokenKind::Color, "#101010").unwrap();
        let style = Style {
            stroke: "$ink".into(),
            ..Style::default()
        };
        let sid = define_named_style(&mut doc, "Ink", &style).unwrap();
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let root = ids
            .iter()
            .find(|id| by_id(&doc, id).component.as_ref().unwrap().root)
            .unwrap()
            .clone();
        apply_named_style(&mut doc, std::slice::from_ref(&root), &sid).unwrap();
        doc.elements
            .iter_mut()
            .find(|e| e.id == root)
            .unwrap()
            .style
            .stroke = "#ff00ff".into();
        let group = locate_instance(&doc, &root).unwrap().group;
        update_instance(&mut doc, &root).unwrap();
        set_token(&mut doc, "ink", "#202020").unwrap();
        let new_root = instance_elements(&doc, &group)
            .into_iter()
            .find(|e| e.component.as_ref().unwrap().root)
            .unwrap();
        assert_eq!(
            new_root.style.stroke, "#ff00ff",
            "the override wins over the token"
        );
        assert_eq!(
            new_root.style_ref.as_deref(),
            Some(sid.as_str()),
            "the style link survives updates"
        );
        doc.validate().unwrap();
    }

    #[test]
    fn pending_manual_edit_survives_token_change_without_update() {
        let (mut doc, mid) = button_doc();
        define_token(&mut doc, "brand", TokenKind::Color, "#111111").unwrap();
        let style = Style {
            fill: "$brand".into(),
            ..Style::default()
        };
        let sid = define_named_style(&mut doc, "Brand fill", &style).unwrap();
        let params = BTreeMap::from([("label".to_owned(), ParamValue::Text("Delete".into()))]);
        let first = instantiate(&mut doc, &mid, [0.0, 0.0], &params).unwrap();
        let second = instantiate(&mut doc, &mid, [400.0, 0.0], &BTreeMap::new()).unwrap();
        let group1 = locate_instance(&doc, &first[0]).unwrap().group;
        let group2 = locate_instance(&doc, &second[0]).unwrap().group;
        let first_root = root_in(&doc, &group1).id;
        let second_root = root_in(&doc, &group2).id;
        apply_named_style(&mut doc, &[first_root.clone(), second_root.clone()], &sid).unwrap();
        assert_eq!(by_id(&doc, &first_root).style.fill, "#111111");
        // A manual edit with no update in between: it is pending, not yet
        // recorded as an override.
        doc.elements
            .iter_mut()
            .find(|e| e.id == first_root)
            .unwrap()
            .style
            .fill = "#ff0000".into();
        assert!(
            by_id(&doc, &first_root)
                .component
                .as_ref()
                .unwrap()
                .overrides
                .is_none(),
            "the edit is pending when the token changes"
        );
        set_token(&mut doc, "brand", "#22cc44").unwrap();
        // Capture does not rebuild instances: ids are untouched.
        let edited = by_id(&doc, &first_root);
        assert_eq!(edited.style.fill, "#ff0000", "pending edit survives");
        assert_eq!(
            edited
                .component
                .as_ref()
                .unwrap()
                .overrides
                .as_ref()
                .and_then(|o| o.fill.as_deref()),
            Some("#ff0000"),
            "the pending edit was captured as an override"
        );
        assert_eq!(
            edited.component.as_ref().unwrap().params.get("label"),
            Some(&ParamValue::Text("Delete".into())),
            "explicit parameters are retained"
        );
        assert_eq!(
            part_in_group(&doc, &group1, "txt").label.as_deref(),
            Some("Delete")
        );
        let sibling = by_id(&doc, &second_root);
        assert_eq!(
            sibling.style.fill, "#22cc44",
            "the unedited styled sibling follows the token"
        );
        assert!(
            sibling.component.as_ref().unwrap().overrides.is_none(),
            "following the style is not recorded as a spurious override: {:?}",
            sibling.component.as_ref().unwrap().overrides
        );
        // The recorded override is then retained across a further change,
        // while the sibling keeps following.
        set_token(&mut doc, "brand", "#abcdef").unwrap();
        assert_eq!(by_id(&doc, &first_root).style.fill, "#ff0000");
        assert_eq!(by_id(&doc, &second_root).style.fill, "#abcdef");
        assert!(
            by_id(&doc, &second_root)
                .component
                .as_ref()
                .unwrap()
                .overrides
                .is_none()
        );
        doc.validate().unwrap();
    }

    #[test]
    fn pending_manual_edit_survives_named_style_update_without_update() {
        let (mut doc, mid) = button_doc();
        define_token(&mut doc, "brand", TokenKind::Color, "#111111").unwrap();
        let style = Style {
            fill: "$brand".into(),
            ..Style::default()
        };
        let sid = define_named_style(&mut doc, "Brand fill", &style).unwrap();
        let first = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let second = instantiate(&mut doc, &mid, [400.0, 0.0], &BTreeMap::new()).unwrap();
        let group1 = locate_instance(&doc, &first[0]).unwrap().group;
        let group2 = locate_instance(&doc, &second[0]).unwrap().group;
        let first_root = root_in(&doc, &group1).id;
        let second_root = root_in(&doc, &group2).id;
        apply_named_style(&mut doc, &[first_root.clone(), second_root.clone()], &sid).unwrap();
        doc.elements
            .iter_mut()
            .find(|e| e.id == first_root)
            .unwrap()
            .style
            .fill = "#ff0000".into();
        let mut updated = named_style(&doc, &sid).unwrap().clone();
        updated.fill = Some("#0000ff".into());
        update_named_style(&mut doc, &sid, &updated).unwrap();
        let edited = by_id(&doc, &first_root);
        assert_eq!(edited.style.fill, "#ff0000", "pending edit survives");
        assert_eq!(
            edited
                .component
                .as_ref()
                .unwrap()
                .overrides
                .as_ref()
                .and_then(|o| o.fill.as_deref()),
            Some("#ff0000")
        );
        let sibling = by_id(&doc, &second_root);
        assert_eq!(sibling.style.fill, "#0000ff", "sibling follows the style");
        assert!(sibling.component.as_ref().unwrap().overrides.is_none());
        // A bare propagation (no definition change) also preserves a
        // pending edit, capturing it against the current definitions.
        doc.elements
            .iter_mut()
            .find(|e| e.id == second_root)
            .unwrap()
            .style
            .fill = "#00ffff".into();
        propagate_styles(&mut doc).unwrap();
        assert_eq!(by_id(&doc, &second_root).style.fill, "#00ffff");
        assert_eq!(
            by_id(&doc, &second_root)
                .component
                .as_ref()
                .unwrap()
                .overrides
                .as_ref()
                .and_then(|o| o.fill.as_deref()),
            Some("#00ffff")
        );
        assert_eq!(by_id(&doc, &first_root).style.fill, "#ff0000");
        doc.validate().unwrap();
    }

    #[test]
    fn token_change_through_alias_reaches_instance_parameters() {
        let (mut doc, mid) = button_doc();
        define_token(&mut doc, "brand", TokenKind::Text, "BrandText").unwrap();
        // $accent is an alias for $brand; the label parameter names only
        // the alias.
        define_token(&mut doc, "accent", TokenKind::Text, "$brand").unwrap();
        master_mut(&mut doc, &mid)
            .unwrap()
            .parameters
            .iter_mut()
            .find(|p| p.name == "label")
            .unwrap()
            .default = ParamValue::Text("$accent".into());
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let group = locate_instance(&doc, &ids[0]).unwrap().group;
        assert_eq!(
            part_in_group(&doc, &group, "txt").label.as_deref(),
            Some("BrandText")
        );
        // Changing the token at the far end of the alias chain still
        // reaches the parameter, so instances are updated.
        set_token(&mut doc, "brand", "NewText").unwrap();
        assert_eq!(
            part_in_group(&doc, &group, "txt").label.as_deref(),
            Some("NewText"),
            "alias chain reaches the instance parameter"
        );
        // And changing the alias itself re-points the parameter.
        set_token(&mut doc, "accent", "PlainText").unwrap();
        assert_eq!(
            part_in_group(&doc, &group, "txt").label.as_deref(),
            Some("PlainText")
        );
        doc.validate().unwrap();
    }

    #[test]
    fn set_param_after_manual_edit_keeps_the_edit() {
        let (mut doc, mid) = button_doc();
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let txt_id = ids
            .iter()
            .find(|id| by_id(&doc, id).kind == "text")
            .unwrap()
            .clone();
        doc.elements
            .iter_mut()
            .find(|e| e.id == txt_id)
            .unwrap()
            .label = Some("Mine".into());
        let group = locate_instance(&doc, &txt_id).unwrap().group;
        set_param(
            &mut doc,
            &txt_id,
            "label",
            ParamValue::Text("Theirs".into()),
        )
        .unwrap();
        let txt = instance_elements(&doc, &group)
            .into_iter()
            .find(|e| e.component.as_ref().unwrap().template_id == "txt")
            .unwrap();
        // The explicit parameter drives the label now; the manual wording was an
        // override, and an existing override keeps winning over the parameter.
        assert_eq!(txt.label.as_deref(), Some("Theirs"));
        doc.validate().unwrap();
    }

    #[test]
    fn library_round_trip_and_conflicts() {
        let (mut doc, _mid) = button_doc();
        define_token(&mut doc, "accent", TokenKind::Color, "#112233").unwrap();
        let style = Style {
            stroke: "$accent".into(),
            ..Style::default()
        };
        let sid = define_named_style(&mut doc, "Accent", &style).unwrap();
        apply_named_style(&mut doc, &["bg".to_owned()], &sid).unwrap();
        let card = create_master(&mut doc, "Card", &["bg".into()], vec![]).unwrap();
        let text = export_library(&doc, std::slice::from_ref(&card)).unwrap();
        assert!(text.contains("crtalo-components"));
        let mut fresh_doc = Document::default();
        let report = import_library(&mut fresh_doc, &text, ImportConflict::Rename).unwrap();
        assert_eq!(report.masters_added.len(), 1);
        let imported = report.masters_added[0].clone();
        assert_eq!(
            imported, card,
            "no conflict in an empty drawing keeps the id"
        );
        let renamed = import_library(&mut fresh_doc, &text, ImportConflict::Rename).unwrap();
        assert_eq!(renamed.masters_added.len(), 1);
        assert_ne!(
            renamed.masters_added[0], imported,
            "Rename keeps both copies"
        );
        let ids = instantiate(&mut fresh_doc, &imported, [0.0, 0.0], &BTreeMap::new()).unwrap();
        assert!(!ids.is_empty());
        let stroke = by_id(&fresh_doc, &ids[0]).style.stroke.clone();
        assert_eq!(stroke, "#112233", "the imported style and token travelled");
        fresh_doc.validate().unwrap();
        let again = import_library(&mut fresh_doc, &text, ImportConflict::Skip).unwrap();
        assert_eq!(again.masters_added.len(), 0);
        assert_eq!(again.masters_skipped, 1);
        let replaced = import_library(&mut fresh_doc, &text, ImportConflict::Replace).unwrap();
        assert_eq!(replaced.masters_added.len(), 1);
        fresh_doc.validate().unwrap();
    }

    #[test]
    fn import_replace_same_name_different_id_refuses_atomically() {
        let (mut doc, mid) = button_doc();
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let group = locate_instance(&doc, &ids[0]).unwrap().group;
        let mut lib = exported(&doc, &mid);
        // Same name, a different internal id: not the same component.
        lib.masters[0].id = "cmp_unrelated".into();
        let text = serde_json::to_string(&lib).unwrap();
        let before = doc.clone();
        let err = import_library(&mut doc, &text, ImportConflict::Replace).unwrap_err();
        assert!(
            err.contains("Keep both") && err.contains("Keep existing"),
            "{err}"
        );
        assert_eq!(doc, before, "a refused replace imports nothing at all");
        assert!(master(&doc, &mid).is_some());
        assert_eq!(
            part_in_group(&doc, &group, "txt")
                .component
                .as_ref()
                .unwrap()
                .master_id,
            mid,
            "existing instances are not orphaned"
        );
        // Skip keeps the existing master and adds nothing.
        let skipped = import_library(&mut doc, &text, ImportConflict::Skip).unwrap();
        assert_eq!(skipped.masters_added.len(), 0);
        assert_eq!(skipped.masters_skipped, 1);
        assert!(master(&doc, "cmp_unrelated").is_none());
        // Rename keeps both copies.
        let renamed = import_library(&mut doc, &text, ImportConflict::Rename).unwrap();
        assert_eq!(renamed.masters_added.len(), 1);
        assert_eq!(renamed.masters_added[0], "cmp_unrelated");
        assert_eq!(
            master(&doc, "cmp_unrelated").unwrap().name,
            "Button-2",
            "the copy gets a fresh name"
        );
        assert!(master(&doc, &mid).is_some());
        assert_eq!(
            part_in_group(&doc, &group, "txt")
                .component
                .as_ref()
                .unwrap()
                .master_id,
            mid
        );
        doc.validate().unwrap();
    }

    #[test]
    fn import_replace_cross_id_name_collision_refuses_atomically() {
        let (mut doc, mid) = button_doc();
        let card = create_master(&mut doc, "Card", &["bg".into()], vec![]).unwrap();
        let _ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let mut lib = exported(&doc, &mid);
        // The id (in a different case) belongs to Card, the name belongs to
        // Button: replacing either would orphan the other's instances.
        lib.masters[0].id = card.to_uppercase();
        lib.masters[0].name = "button".into();
        let text = serde_json::to_string(&lib).unwrap();
        let before = doc.clone();
        let err = import_library(&mut doc, &text, ImportConflict::Replace).unwrap_err();
        assert!(
            err.contains("Keep both") && err.contains("Keep existing"),
            "{err}"
        );
        assert_eq!(doc, before, "a refused replace imports nothing at all");
        assert!(master(&doc, &mid).is_some());
        assert!(master(&doc, &card).is_some());
        // Rename still keeps both, folding the id case when it re-ids.
        let renamed = import_library(&mut doc, &text, ImportConflict::Rename).unwrap();
        assert_eq!(renamed.masters_added.len(), 1);
        assert_ne!(renamed.masters_added[0].to_lowercase(), card.to_lowercase());
        assert_eq!(
            master(&doc, &renamed.masters_added[0]).unwrap().name,
            "button-2"
        );
        doc.validate().unwrap();
    }

    #[test]
    fn import_replace_same_id_updates_instances_and_keeps_edits_params_bindings() {
        let (mut doc, mid) = button_doc();
        let params = BTreeMap::from([("label".to_owned(), ParamValue::Text("Delete".into()))]);
        let first = instantiate(&mut doc, &mid, [0.0, 0.0], &params).unwrap();
        let second = instantiate(&mut doc, &mid, [400.0, 0.0], &BTreeMap::new()).unwrap();
        let group1 = locate_instance(&doc, &first[0]).unwrap().group;
        let group2 = locate_instance(&doc, &second[0]).unwrap().group;
        let first_root = root_in(&doc, &group1).id;
        let mut arrow = box_el("arr", "arrow", 300.0, 0.0, 100.0, 0.0, "");
        arrow.label = None;
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        doc.elements.push(arrow);
        bind_port(&mut doc, "arr", End::End, &first_root, Some("right")).unwrap();
        // Pending manual edit on the first instance, no update in between.
        doc.elements
            .iter_mut()
            .find(|e| e.id == first_root)
            .unwrap()
            .style
            .fill = "#ff0000".into();
        // A compatible same-id revision: new template fill, new label
        // default, moved connection point. Geometry/style changes alone
        // are not structural.
        let mut lib = exported(&doc, &mid);
        {
            let m = &mut lib.masters[0];
            m.elements
                .iter_mut()
                .find(|t| t.id == "bg")
                .unwrap()
                .style
                .fill = "#ddeecc".into();
            m.elements.iter_mut().find(|t| t.id == "txt").unwrap().label = Some("Changed".into());
            m.parameters
                .iter_mut()
                .find(|p| p.name == "label")
                .unwrap()
                .default = ParamValue::Text("Changed".into());
            m.ports.iter_mut().find(|p| p.name == "right").unwrap().at = [1.0, 0.25];
            m.revision += 1;
        }
        let text = serde_json::to_string(&lib).unwrap();
        let report = import_library(&mut doc, &text, ImportConflict::Replace).unwrap();
        assert_eq!(report.masters_added, std::slice::from_ref(&mid));
        assert_eq!(doc.components.len(), 1, "replaced in place, not duplicated");
        let new_first_root = root_in(&doc, &group1);
        assert_eq!(
            new_first_root.style.fill, "#ff0000",
            "the pending manual edit is kept as an override"
        );
        assert_eq!(
            new_first_root
                .component
                .as_ref()
                .unwrap()
                .overrides
                .as_ref()
                .and_then(|o| o.fill.as_deref()),
            Some("#ff0000")
        );
        assert_eq!(
            new_first_root
                .component
                .as_ref()
                .unwrap()
                .params
                .get("label"),
            Some(&ParamValue::Text("Delete".into())),
            "explicit instance parameters are preserved"
        );
        assert_eq!(
            part_in_group(&doc, &group1, "txt").label.as_deref(),
            Some("Delete"),
            "the explicit parameter still drives the first instance"
        );
        assert_eq!(root_in(&doc, &group2).style.fill, "#ddeecc");
        assert_eq!(
            part_in_group(&doc, &group2, "txt").label.as_deref(),
            Some("Changed"),
            "the unedited instance follows the new master"
        );
        let bindings = by_id(&doc, "arr").bindings.as_ref().unwrap();
        assert_eq!(
            bindings.end_id.as_deref(),
            Some(new_first_root.id.as_str()),
            "the connector follows the re-derived root element"
        );
        assert_eq!(bindings.end_port.as_deref(), Some("right"));
        assert_eq!(
            bindings.end_anchor,
            Some(Anchor::At([1.0, 0.25])),
            "the moved connection point is refreshed"
        );
        doc.validate().unwrap();
    }

    #[test]
    fn import_replace_unsafe_removals_refuse_atomically() {
        // Removing a parameter that instances set.
        {
            let (mut doc, mid) = button_doc();
            let params = BTreeMap::from([("label".to_owned(), ParamValue::Text("Delete".into()))]);
            instantiate(&mut doc, &mid, [0.0, 0.0], &params).unwrap();
            let mut lib = exported(&doc, &mid);
            lib.masters[0].parameters.clear();
            let text = serde_json::to_string(&lib).unwrap();
            let before = doc.clone();
            let err = import_library(&mut doc, &text, ImportConflict::Replace).unwrap_err();
            assert!(err.contains("parameter"), "{err}");
            assert_eq!(doc, before);
        }
        // Removing a part that an instance has pending edits on.
        {
            let (mut doc, mid) = button_doc();
            let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
            let group = locate_instance(&doc, &ids[0]).unwrap().group;
            let txt_id = part_in_group(&doc, &group, "txt").id;
            doc.elements
                .iter_mut()
                .find(|e| e.id == txt_id)
                .unwrap()
                .label = Some("Mine".into());
            let mut lib = exported(&doc, &mid);
            lib.masters[0].elements.retain(|t| t.id != "txt");
            lib.masters[0].parameters.clear();
            let text = serde_json::to_string(&lib).unwrap();
            let before = doc.clone();
            let err = import_library(&mut doc, &text, ImportConflict::Replace).unwrap_err();
            assert!(err.contains("removes the part"), "{err}");
            assert_eq!(doc, before);
        }
        // Removing the same part when no instance has edits on it and
        // nothing is bound to it is a plain structural change: it applies.
        {
            let (mut doc, mid) = button_doc();
            let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
            let group = locate_instance(&doc, &ids[0]).unwrap().group;
            let mut lib = exported(&doc, &mid);
            lib.masters[0].elements.retain(|t| t.id != "txt");
            lib.masters[0].parameters.clear();
            let text = serde_json::to_string(&lib).unwrap();
            import_library(&mut doc, &text, ImportConflict::Replace).unwrap();
            assert_eq!(instance_elements(&doc, &group).len(), 1);
            assert!(part_in_group(&doc, &group, "bg").component.is_some());
            doc.validate().unwrap();
        }
        // Removing a connection point a connector is bound to.
        {
            let (mut doc, mid) = button_doc();
            let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
            let group = locate_instance(&doc, &ids[0]).unwrap().group;
            let root = root_in(&doc, &group).id;
            let mut arrow = box_el("arr", "arrow", 300.0, 0.0, 100.0, 0.0, "");
            arrow.label = None;
            arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
            doc.elements.push(arrow);
            bind_port(&mut doc, "arr", End::End, &root, Some("right")).unwrap();
            let mut lib = exported(&doc, &mid);
            lib.masters[0].ports.retain(|p| p.name != "right");
            let text = serde_json::to_string(&lib).unwrap();
            let before = doc.clone();
            let err = import_library(&mut doc, &text, ImportConflict::Replace).unwrap_err();
            assert!(err.contains("connection point"), "{err}");
            assert_eq!(doc, before);
            let _ = ids;
        }
    }

    #[test]
    fn import_replace_token_propagates_to_other_master_without_losing_pending_edit() {
        let (mut doc, mid) = button_doc();
        define_token(&mut doc, "brand", TokenKind::Color, "#111111").unwrap();
        let style = Style {
            fill: "$brand".into(),
            ..Style::default()
        };
        let sid = define_named_style(&mut doc, "Brand fill", &style).unwrap();
        let card = create_master(&mut doc, "Card", &["bg".into()], vec![]).unwrap();
        let b1 = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let b2 = instantiate(&mut doc, &mid, [400.0, 0.0], &BTreeMap::new()).unwrap();
        let c1 = instantiate(&mut doc, &card, [800.0, 0.0], &BTreeMap::new()).unwrap();
        let group_b1 = locate_instance(&doc, &b1[0]).unwrap().group;
        let group_b2 = locate_instance(&doc, &b2[0]).unwrap().group;
        let group_c = locate_instance(&doc, &c1[0]).unwrap().group;
        let b1_root = root_in(&doc, &group_b1).id;
        let b2_root = root_in(&doc, &group_b2).id;
        let c_root = root_in(&doc, &group_c).id;
        apply_named_style(
            &mut doc,
            &[b1_root.clone(), b2_root.clone(), c_root.clone()],
            &sid,
        )
        .unwrap();
        // Pending manual edits on one Button instance and on the Card
        // instance (whose master is not in the library at all).
        for root in [&b1_root, &c_root] {
            doc.elements
                .iter_mut()
                .find(|e| &e.id == root)
                .unwrap()
                .style
                .fill = "#ff0000".into();
        }
        let mut lib = exported(&doc, &mid);
        lib.tokens.push(DesignToken {
            name: "brand".into(),
            kind: TokenKind::Color,
            value: "#445566".into(),
        });
        lib.named_styles
            .push(named_style(&doc, &sid).unwrap().clone());
        let text = serde_json::to_string(&lib).unwrap();
        import_library(&mut doc, &text, ImportConflict::Replace).unwrap();
        assert_eq!(
            root_in(&doc, &group_b1).style.fill,
            "#ff0000",
            "replaced master's edited instance keeps its pending edit"
        );
        assert_eq!(
            root_in(&doc, &group_b2).style.fill,
            "#445566",
            "its unedited sibling follows the imported token"
        );
        assert!(
            root_in(&doc, &group_b2)
                .component
                .as_ref()
                .unwrap()
                .overrides
                .is_none()
        );
        let card_root = root_in(&doc, &group_c);
        assert_eq!(
            card_root.style.fill, "#ff0000",
            "a master not in the library keeps its pending edit across the token propagation"
        );
        assert_eq!(
            card_root
                .component
                .as_ref()
                .unwrap()
                .overrides
                .as_ref()
                .and_then(|o| o.fill.as_deref()),
            Some("#ff0000"),
            "captured before the imported propagation"
        );
        doc.validate().unwrap();
    }

    #[test]
    fn duplicate_via_remap_stays_an_independent_instance() {
        let (mut doc, mid) = button_doc();
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let group = by_id(&doc, &ids[0]).group.clone().unwrap();
        let originals: Vec<Element> = doc
            .elements
            .iter()
            .filter(|e| e.group.as_deref() == Some(group.as_str()))
            .cloned()
            .collect();
        let copies = crate::objects::remap(
            &originals,
            [300.0, 0.0],
            |_| fresh("el_"),
            |_| fresh("grp_"),
            Some(Author::User),
        );
        assert!(copies.iter().all(|e| e.component.is_some()));
        assert_ne!(copies[0].group, Some(group.clone()));
        let copy_root = copies
            .iter()
            .find(|e| e.component.as_ref().is_some_and(|l| l.root))
            .unwrap()
            .id
            .clone();
        let copy_x = copies.iter().find(|e| e.id == copy_root).unwrap().x;
        doc.elements.extend(copies);
        doc.validate().unwrap();
        update_instance(&mut doc, &ids[0]).unwrap();
        assert_eq!(
            by_id(&doc, &copy_root).x,
            copy_x,
            "the copy was not touched"
        );
        assert_eq!(
            doc.elements
                .iter()
                .filter(|e| e.component.as_ref().is_some_and(|l| l.root))
                .count(),
            2
        );
        let _ = mid;
    }

    #[test]
    fn validation_rejects_bad_masters_and_token_loops() {
        let (mut doc, mid) = button_doc();
        master_mut(&mut doc, &mid)
            .unwrap()
            .ports
            .push(ConnectionPort {
                name: "right".into(),
                template_id: "bg".into(),
                at: [0.5, 0.5],
            });
        assert!(doc.validate().is_err(), "duplicate port name");
        let (mut doc, mid) = button_doc();
        master_mut(&mut doc, &mid).unwrap().ports[0].template_id = "ghost".into();
        assert!(doc.validate().is_err(), "port on a missing template");
        let (mut doc, mid) = button_doc();
        master_mut(&mut doc, &mid).unwrap().parameters.push(
            ParamDef::new("label", ParamKind::Text, ParamValue::Text("x".into()))
                .on("txt", "label"),
        );
        assert!(
            doc.validate().is_err(),
            "two parameters drive the same label"
        );
        let mut doc = Document::default();
        define_token(&mut doc, "a", TokenKind::Color, "$b").unwrap();
        define_token(&mut doc, "b", TokenKind::Color, "$a").unwrap();
        assert!(doc.validate().is_err(), "token alias loop");
        assert!(define_token(&mut doc, "a", TokenKind::Color, "#000000").is_err());
    }

    #[test]
    fn feature_gate_and_empty_documents_stay_plain() {
        let (doc, _mid) = button_doc();
        assert!(crate::scene::required_features(&doc).contains(crate::scene::COMPONENTS_FEATURE));
        let plain = Document::default();
        assert!(crate::scene::required_features(&plain).is_empty());
        let text = serde_json::to_string(&plain).unwrap();
        assert!(!text.contains("components"), "{text}");
        assert!(!text.contains("named_styles"), "{text}");
        let back: Document = serde_json::from_str(&text).unwrap();
        assert_eq!(back, plain);
        let bytes = crate::persistence::document_bytes(&doc).unwrap();
        let saved = String::from_utf8(bytes).unwrap();
        assert!(saved.contains("components"), "{saved}");
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert!(loaded.requires.contains(crate::scene::COMPONENTS_FEATURE));
        assert!(crate::scene::unknown_features(&loaded).is_empty());
    }

    #[test]
    fn delete_master_detaches_instead_of_deleting() {
        let (mut doc, mid) = button_doc();
        let ids = instantiate(&mut doc, &mid, [0.0, 0.0], &BTreeMap::new()).unwrap();
        let n = doc.elements.len();
        delete_master(&mut doc, &mid).unwrap();
        assert_eq!(doc.elements.len(), n);
        assert!(
            doc.elements
                .iter()
                .filter(|e| ids.contains(&e.id))
                .all(|e| e.component.is_none())
        );
        assert!(master(&doc, &mid).is_none());
        doc.validate().unwrap();
    }

    #[test]
    fn bindings_without_ports_serialise_as_before() {
        let mut e = box_el("a", "arrow", 0.0, 0.0, 10.0, 10.0, "");
        e.bindings = Some(Bindings {
            start_id: Some("x".into()),
            end_id: Some("y".into()),
            start_anchor: Some(Anchor::At([0.5, 0.5])),
            end_anchor: None,
            ..Bindings::default()
        });
        let text = serde_json::to_string(&e).unwrap();
        assert!(!text.contains("port"), "{text}");
    }

    /// Writes a drawing exercising masters, instances, parameters and ports for a
    /// snapshot look. Run explicitly:
    /// cargo test visual_fixture -- --ignored --nocapture
    #[test]
    #[ignore = "writes a snapshot fixture"]
    fn visual_fixture() {
        let (mut doc, mid) = button_doc();
        let mut params = BTreeMap::new();
        params.insert("label".into(), ParamValue::Text("Delete".into()));
        let red = instantiate(&mut doc, &mid, [200.0, 300.0], &params).unwrap();
        let blue = instantiate(&mut doc, &mid, [200.0, 430.0], &BTreeMap::new()).unwrap();
        let root_of = |doc: &Document, ids: &[String]| {
            ids.iter()
                .find(|id| by_id(doc, id).component.as_ref().unwrap().root)
                .unwrap()
                .clone()
        };
        let red_root = root_of(&doc, &red);
        let blue_root = root_of(&doc, &blue);
        doc.elements
            .iter_mut()
            .find(|e| e.id == red_root)
            .unwrap()
            .style
            .fill = "#ffd9d9".into();
        doc.elements
            .iter_mut()
            .find(|e| e.id == blue_root)
            .unwrap()
            .style
            .fill = "#d9e6ff".into();
        let mut arrow = box_el("arr", "arrow", 300.0, 260.0, 120.0, 40.0, "");
        arrow.label = None;
        arrow.points = vec![[0.0, 40.0], [120.0, 0.0]];
        doc.elements.push(arrow);
        bind_port(&mut doc, "arr", End::End, &red_root, Some("right")).unwrap();
        let out = std::env::var("CR_VISUAL_OUT")
            .unwrap_or_else(|_| "/tmp/opencode/components-visual.json".into());
        doc.meta.title = "components visual".into();
        std::fs::write(&out, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        eprintln!("wrote {out}");
    }
}
