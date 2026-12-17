//! Slide → layout → master → theme resolution and master text-style defaults (P10).
//!
//! Each resolved context is immutable and keyed by part name, so a master shared by many
//! slides is parsed once through `PartCache`. Colour maps follow the master, with a
//! per-slide `a:overrideClrMapping` applied on top. Visible master decoration is gated by
//! `showMasterSp` on the layout and on the slide.

use std::collections::HashMap;

use super::color::{self, Rgba, Scheme};
use super::error::PptxError;
use super::part::{PartCache, PartSource};
use super::rels;
use super::theme::{self, Theme};
use super::xml::{self, NS_A, NS_P};

/// Paragraph bullet source for one list level.
#[derive(Debug, Clone, PartialEq)]
pub enum Bullet {
    /// `a:buChar/@char`, already a visible glyph.
    Char(String),
    /// `a:buAutoNum/@type`; `None` means no bullet was specified.
    AutoNum(String),
    /// Explicit `a:buNone` suppressing an inherited bullet.
    None,
}

/// Default run properties for one list level, from `p:txStyles` or a placeholder's `lstStyle`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LevelDefaults {
    /// Hundredths of a point in the file, converted to points here.
    pub size_pt: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub color: Option<Rgba>,
    /// Literal family or resolved `+mj-lt` / `+mn-lt` reference name.
    pub latin: Option<String>,
    pub align: Option<String>,
    pub bullet: Option<Bullet>,
}

/// Master text styles: title, body and other, each with nine levels (index 0 = level 1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextStyles {
    pub title: Vec<LevelDefaults>,
    pub body: Vec<LevelDefaults>,
    pub other: Vec<LevelDefaults>,
}

/// Everything a slide inherits from its layout, master and theme.
#[derive(Debug, Clone)]
pub struct SlideContext {
    pub layout_part: Option<String>,
    pub master_part: String,
    pub theme: Theme,
    pub scheme: Scheme,
    pub text_styles: TextStyles,
    /// Master decoration is drawn unless the layout (`showMasterSp="0"`) or slide hides it.
    pub show_master_shapes: bool,
    /// Layout decoration is drawn unless the slide hides it.
    pub show_layout_shapes: bool,
}

/// Resolves the inheritance chain for `slide_part`.
pub fn resolve<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    slide_part: &str,
) -> Result<SlideContext, PptxError> {
    let slide_rels = rels::load(cache, Some(slide_part))?;
    let root_flags = slide_root_flags(cache, slide_part)?;
    let layout_part = slide_rels.first_target_of_kind("slideLayout").map(str::to_string);
    let Some(layout) = layout_part.clone() else {
        return Err(PptxError::new("dependency_missing", format!("layout for {slide_part}")));
    };

    let layout_rels = rels::load(cache, Some(&layout))?;
    let layout_show_master = layout_shows_master(cache, &layout)?;
    let master_part = layout_rels
        .first_target_of_kind("slideMaster")
        .map(str::to_string)
        .ok_or_else(|| PptxError::new("dependency_missing", format!("master for {layout}")))?;

    let master_rels = rels::load(cache, Some(&master_part))?;
    let theme = match master_rels.first_target_of_kind("theme").map(str::to_string) {
        Some(p) if cache.load(&p)? => theme::parse(cache.text(&p).unwrap_or_default())?,
        _ => {
            cache.warn("dependency_missing", "theme");
            Theme::default()
        }
    };

    // Colour map: master first, then a slide-level override replaces it entirely.
    let mut scheme = theme.scheme();
    scheme.clr_map = master_clr_map(cache, &master_part)?;
    if let Some(over) = root_flags.override_map {
        scheme.clr_map = over;
    }
    // Text styles are resolved against the final scheme so schemeClr colours map correctly.
    let text_styles = master_text_styles(cache, &master_part, &scheme)?;

    Ok(SlideContext {
        layout_part,
        master_part,
        theme,
        scheme,
        text_styles,
        show_master_shapes: layout_show_master && root_flags.show_master_sp,
        show_layout_shapes: root_flags.show_master_sp,
    })
}

struct SlideRootFlags {
    show_master_sp: bool,
    override_map: Option<HashMap<String, String>>,
}

fn slide_root_flags<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    slide_part: &str,
) -> Result<SlideRootFlags, PptxError> {
    let text = cache.require(slide_part)?;
    let doc = xml::parse(text)?;
    let root = doc.root_element();
    let show_master_sp = !matches!(root.attribute("showMasterSp"), Some("0" | "false"));
    let override_map = xml::child(root, NS_P, "clrMapOvr")
        .and_then(|o| xml::child(o, NS_A, "overrideClrMapping"))
        .map(clr_map_attrs);
    Ok(SlideRootFlags { show_master_sp, override_map })
}

fn layout_shows_master<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    layout_part: &str,
) -> Result<bool, PptxError> {
    let text = cache.require(layout_part)?;
    let doc = xml::parse(text)?;
    Ok(!matches!(doc.root_element().attribute("showMasterSp"), Some("0" | "false")))
}

fn master_clr_map<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    master_part: &str,
) -> Result<HashMap<String, String>, PptxError> {
    let text = cache.require(master_part)?;
    let doc = xml::parse(text)?;
    Ok(xml::child(doc.root_element(), NS_P, "clrMap").map(clr_map_attrs).unwrap_or_default())
}

fn master_text_styles<S: PartSource>(
    cache: &mut PartCache<'_, S>,
    master_part: &str,
    scheme: &Scheme,
) -> Result<TextStyles, PptxError> {
    let text = cache.require(master_part)?;
    let doc = xml::parse(text)?;
    let Some(ts) = xml::child(doc.root_element(), NS_P, "txStyles") else {
        return Ok(TextStyles::default());
    };
    Ok(TextStyles {
        title: levels(xml::child(ts, NS_P, "titleStyle"), scheme),
        body: levels(xml::child(ts, NS_P, "bodyStyle"), scheme),
        other: levels(xml::child(ts, NS_P, "otherStyle"), scheme),
    })
}

/// Reads colour-map attributes (`bg1="lt1"`, `tx1="dk1"`, ...) into a name → slot map.
fn clr_map_attrs(node: roxmltree::Node<'_, '_>) -> HashMap<String, String> {
    node.attributes()
        .filter(|a| a.namespace().is_none())
        .map(|a| (a.name().to_string(), a.value().to_string()))
        .collect()
}

/// Nine levels of defaults from one `p:txStyles` entry.
pub fn levels(style: Option<roxmltree::Node<'_, '_>>, scheme: &Scheme) -> Vec<LevelDefaults> {
    const LEVELS: [&str; 9] =
        ["lvl1pPr", "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr", "lvl7pPr", "lvl8pPr", "lvl9pPr"];
    let mut out = vec![LevelDefaults::default(); 9];
    let Some(style) = style else { return out };
    for (slot, name) in out.iter_mut().zip(LEVELS) {
        if let Some(ppr) = xml::child(style, NS_A, name) {
            *slot = level_from_ppr(ppr, scheme);
        }
    }
    out
}

/// Reads one `a:lvlNpPr` into defaults: alignment plus `a:defRPr` run properties.
pub fn level_from_ppr(ppr: roxmltree::Node<'_, '_>, scheme: &Scheme) -> LevelDefaults {
    let mut d = LevelDefaults {
        align: ppr.attribute("algn").map(str::to_string),
        bullet: bullet_of(ppr),
        ..Default::default()
    };
    if let Some(def) = xml::child(ppr, NS_A, "defRPr") {
        let rpr = rpr_defaults(def, scheme);
        d = LevelDefaults {
            size_pt: rpr.size_pt,
            bold: rpr.bold,
            italic: rpr.italic,
            color: rpr.color,
            latin: rpr.latin,
            align: d.align,
            bullet: d.bullet,
        };
    }
    d
}

/// Reads a paragraph's own bullet element (`a:buChar`, `a:buAutoNum`, `a:buNone`).
pub fn bullet_of(ppr: roxmltree::Node<'_, '_>) -> Option<Bullet> {
    if xml::child(ppr, NS_A, "buNone").is_some() {
        return Some(Bullet::None);
    }
    if let Some(ch) = xml::child(ppr, NS_A, "buChar") {
        return Some(Bullet::Char(ch.attribute("char")?.to_string()));
    }
    let auto = xml::child(ppr, NS_A, "buAutoNum")?;
    Some(Bullet::AutoNum(auto.attribute("type").unwrap_or("arabicPeriod").to_string()))
}

/// Run properties from an `a:rPr` or `a:defRPr` element: size, emphasis, colour and Latin font.
/// Theme references (`+mj-lt`, `+mn-lt`) are kept as written and resolved by the caller.
pub fn rpr_defaults(rpr: roxmltree::Node<'_, '_>, scheme: &Scheme) -> LevelDefaults {
    LevelDefaults {
        size_pt: rpr
            .attribute("sz")
            .and_then(|v| v.parse::<f64>().ok())
            .map(|hundredths| hundredths / 100.0),
        bold: rpr.attribute("b").map(|v| v == "1" || v == "true"),
        italic: rpr.attribute("i").map(|v| v == "1" || v == "true"),
        latin: xml::child(rpr, NS_A, "latin")
            .and_then(|l| l.attribute("typeface"))
            .filter(|t| !t.is_empty())
            .map(str::to_string),
        color: xml::child(rpr, NS_A, "solidFill")
            .and_then(|f| f.children().find(roxmltree::Node::is_element))
            .and_then(|c| color::resolve(c, scheme)),
        align: None,
        bullet: None,
    }
}
