//! Colour resolution: `srgbClr`, `schemeClr` (through the colour map), `sysClr`, and the
//! common modifiers `lumMod`, `lumOff`, `tint`, `shade` and `alpha`.
//!
//! Modifiers apply in document order. `lumMod`/`lumOff` work in HSL. `tint` and `shade`
//! mix toward white or black in linear light. That is an approximation; P13 measures it
//! against a reference render before it is claimed as fidelity. Unknown modifiers and
//! unknown colour kinds (for example `prstClr`) are not guessed: `resolve` returns `None`.

use std::collections::HashMap;

use roxmltree::Node;

use super::xml::{self, NS_A};

/// Resolved colour with straight (non-premultiplied) sRGB components.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub rgb: [u8; 3],
    /// 0.0 = transparent, 1.0 = opaque.
    pub alpha: f64,
}

/// Theme colour table plus the master's colour map (`bg1`, `tx1`, ...).
#[derive(Debug, Clone, Default)]
pub struct Scheme {
    /// Theme slots: `dk1`, `lt1`, `dk2`, `lt2`, `accent1`..`accent6`, `hlink`, `folHlink`.
    pub theme: HashMap<String, [u8; 3]>,
    /// Scheme name → theme slot, e.g. `bg1` → `lt1`. Names missing here are looked up directly.
    pub clr_map: HashMap<String, String>,
}

impl Scheme {
    /// Looks up a `schemeClr` value through the colour map, then the theme table.
    pub fn slot(&self, name: &str) -> Option<[u8; 3]> {
        let mapped = self.clr_map.get(name).map_or(name, String::as_str);
        self.theme.get(mapped).copied()
    }
}

/// Parses `RRGGBB` (no `#`). Anything else is not a colour.
pub fn parse_hex(v: &str) -> Option<[u8; 3]> {
    if v.len() != 6 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&v[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}

/// Resolves a colour element (`a:srgbClr`, `a:schemeClr`, `a:sysClr`) with its modifiers.
/// Returns `None` for unsupported or malformed colours, which callers treat as "inherit".
pub fn resolve(node: Node<'_, '_>, scheme: &Scheme) -> Option<Rgba> {
    let base = match node.tag_name().name() {
        "srgbClr" => parse_hex(node.attribute("val")?)?,
        "schemeClr" => scheme.slot(node.attribute("val")?)?,
        "sysClr" => parse_hex(node.attribute("lastClr")?)?,
        _ => return None,
    };
    let mut color = Rgba { rgb: base, alpha: 1.0 };
    let mut lin = base.map(srgb_to_linear);
    let mut lum = None::<(f64, f64)>; // (lumMod, lumOff), applied together in HSL
    for m in node.children().filter(roxmltree::Node::is_element) {
        if m.tag_name().namespace().and_then(xml::canonical_ns) != Some(NS_A) {
            continue;
        }
        let Some(v) = m.attribute("val").and_then(|v| v.parse::<f64>().ok()) else {
            continue;
        };
        let f = v / 100_000.0;
        let (mut lum_mod, mut lum_off) = lum.unwrap_or((1.0, 0.0));
        match m.tag_name().name() {
            "lumMod" => lum_mod = f,
            "lumOff" => lum_off = f,
            "tint" => lin = lin.map(|c| (c * f + (1.0 - f)).clamp(0.0, 1.0)),
            "shade" => lin = lin.map(|c| (c * f).clamp(0.0, 1.0)),
            "alpha" => color.alpha = f.clamp(0.0, 1.0),
            _ => {} // unknown modifier: ignored, never guessed
        }
        if matches!(m.tag_name().name(), "lumMod" | "lumOff") {
            lum = Some((lum_mod, lum_off));
        }
    }
    color.rgb = lin.map(linear_to_srgb);
    if let Some((m, o)) = lum {
        color.rgb = adjust_luminance(color.rgb, m, o);
    }
    Some(color)
}

fn srgb_to_linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(v: f64) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    to_u8(s)
}

/// `lumMod`/`lumOff` on HSL lightness, as in DrawingML.
fn adjust_luminance(rgb: [u8; 3], lum_mod: f64, lum_off: f64) -> [u8; 3] {
    let (h, s, l) = rgb_to_hsl(rgb);
    let l2 = (l * lum_mod + lum_off).clamp(0.0, 1.0);
    hsl_to_rgb(h, s, l2)
}

fn rgb_to_hsl(rgb: [u8; 3]) -> (f64, f64, f64) {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if (max - r).abs() < f64::EPSILON {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < f64::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [u8; 3] {
    if s == 0.0 {
        let v = to_u8(l);
        return [v, v, v];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |t: f64| {
        let t = (t + 1.0).rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [to_u8(f(h + 1.0 / 3.0)), to_u8(f(h)), to_u8(f(h - 1.0 / 3.0))]
}

/// Scales a unit-range value to a byte. Clamped first, so the cast cannot overflow.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_u8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}
