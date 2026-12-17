//! Theme part: colour scheme slots and major/minor Latin font families.

use std::collections::HashMap;

use super::color::{self, Scheme};
use super::error::PptxError;
use super::xml::{self, NS_A};

/// Theme colour slots and font families, read from `a:theme`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Theme {
    pub colors: HashMap<String, [u8; 3]>,
    pub major_latin: Option<String>,
    pub minor_latin: Option<String>,
}

impl Theme {
    /// A `Scheme` with this theme's colours and an empty colour map, ready for a master to extend.
    pub fn scheme(&self) -> Scheme {
        Scheme { theme: self.colors.clone(), clr_map: HashMap::new() }
    }
}

/// Parses a theme part. Missing sections yield empty fields, not errors: many real themes
/// omit optional font or colour entries and inheritance falls through to defaults.
pub fn parse(text: &str) -> Result<Theme, PptxError> {
    let doc = xml::parse(text)?;
    let root = doc.root_element();
    if root.tag_name().name() != "theme" {
        return Err(PptxError::new("malformed_part", "theme root"));
    }
    let mut theme = Theme::default();
    let Some(elements) = xml::child(root, NS_A, "themeElements") else {
        return Ok(theme);
    };
    if let Some(scheme) = xml::child(elements, NS_A, "clrScheme") {
        for slot in scheme.children().filter(roxmltree::Node::is_element) {
            let name = slot.tag_name().name().to_string();
            // Each slot holds one colour element: srgbClr or sysClr.
            let colour = slot.children().find(roxmltree::Node::is_element);
            if let Some(rgb) = colour.and_then(|c| color::resolve(c, &Scheme::default())) {
                theme.colors.insert(name, rgb.rgb);
            }
        }
    }
    if let Some(fonts) = xml::child(elements, NS_A, "fontScheme") {
        theme.major_latin = latin_of(fonts, "majorFont");
        theme.minor_latin = latin_of(fonts, "minorFont");
    }
    Ok(theme)
}

fn latin_of(fonts: roxmltree::Node<'_, '_>, group: &'static str) -> Option<String> {
    let g = xml::child(fonts, NS_A, group)?;
    let face = xml::child(g, NS_A, "latin")?.attribute("typeface")?;
    // Theme font names beginning with '+' are references, not families; keep only literals.
    (!face.is_empty() && !face.starts_with('+')).then(|| face.to_string())
}
