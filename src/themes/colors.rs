//! Omarchy's `colors.toml` and the colours every theme is made from.
//!
//! The file is flat `key = "value"` lines. A theme needs `background` and `foreground`; every
//! other key may be missing or invalid and is then derived from those two, so a hand-written
//! palette still works.

use std::collections::HashMap;

/// An sRGB colour, one byte a channel. Bytes keep a built-in palette exact: it converts back to
/// the hex it was written with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Srgb(pub u8, pub u8, pub u8);

impl Srgb {
    pub const BLACK: Srgb = Srgb(0, 0, 0);
    pub const WHITE: Srgb = Srgb(255, 255, 255);

    /// `#rgb` or `#rrggbb`. Anything else is None.
    pub fn parse(text: &str) -> Option<Srgb> {
        let digits = text.trim().strip_prefix('#')?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let nibble = |i: usize| u8::from_str_radix(&digits[i..i + 1], 16).ok();
        match digits.len() {
            3 => Some(Srgb(nibble(0)? * 17, nibble(1)? * 17, nibble(2)? * 17)),
            6 => {
                let n = u32::from_str_radix(digits, 16).ok()?;
                Some(Srgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
            }
            _ => None,
        }
    }

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    /// The colour as a `rune` colour (which stores linear light).
    pub fn color(self) -> rune::Color {
        rune::color::hex(&self.hex()).unwrap_or(rune::Color::BLACK)
    }

    /// `t` of the way from `self` to `other`, in sRGB.
    pub fn mix(self, other: Srgb, t: f32) -> Srgb {
        let m = |a: u8, b: u8| {
            (a as f32 + (b as f32 - a as f32) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Srgb(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }

    /// Rec. 709 luma of the sRGB values, from 0 (black) to 1 (white). Used to tell dark from light.
    pub fn brightness(self) -> f32 {
        (0.2126 * self.0 as f32 + 0.7152 * self.1 as f32 + 0.0722 * self.2 as f32) / 255.0
    }

    /// WCAG relative luminance.
    fn relative_luminance(self) -> f32 {
        let lin = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }

    /// WCAG contrast ratio between two colours, from 1 to 21.
    pub fn contrast(self, other: Srgb) -> f32 {
        let (a, b) = (self.relative_luminance(), other.relative_luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

/// The colour keys Omarchy writes. Any other key in a file is ignored.
const KEYS: &[&str] = &[
    "accent",
    "selection",
    "muted",
    "background",
    "dark_background",
    "darker_background",
    "lighter_background",
    "foreground",
    "dark_foreground",
    "light_foreground",
    "bright_foreground",
    "red",
    "yellow",
    "orange",
    "green",
    "cyan",
    "blue",
    "magenta",
    "brown",
    "bright_red",
    "bright_yellow",
    "bright_green",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
];

/// Every colour a theme carries. Omarchy writes most of them; the rest are derived. All are kept
/// so the parser's coverage is tested, although the window reads only a few.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)]
pub struct ThemeColors {
    pub dark: bool,
    pub background: Srgb,
    pub foreground: Srgb,
    pub accent: Srgb,
    pub selection: Srgb,
    pub muted: Srgb,
    pub dark_background: Srgb,
    pub darker_background: Srgb,
    pub lighter_background: Srgb,
    pub dark_foreground: Srgb,
    pub light_foreground: Srgb,
    pub bright_foreground: Srgb,
    pub red: Srgb,
    pub yellow: Srgb,
    pub orange: Srgb,
    pub green: Srgb,
    pub cyan: Srgb,
    pub blue: Srgb,
    pub magenta: Srgb,
    pub brown: Srgb,
    pub bright_red: Srgb,
    pub bright_yellow: Srgb,
    pub bright_green: Srgb,
    pub bright_blue: Srgb,
    pub bright_magenta: Srgb,
    pub bright_cyan: Srgb,
}

impl ThemeColors {
    /// Parses an Omarchy `colors.toml`. None when `background` or `foreground` is missing or invalid.
    pub fn parse(text: &str) -> Option<ThemeColors> {
        let mut mode = None;
        let mut raw: HashMap<&'static str, Srgb> = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value_text(value);
            if key.trim() == "mode" {
                mode = match value.as_str() {
                    "dark" => Some(true),
                    "light" => Some(false),
                    _ => None,
                };
            } else if let Some(&known) = KEYS.iter().find(|k| **k == key.trim())
                && let Some(color) = Srgb::parse(&value)
            {
                raw.insert(known, color);
            }
        }
        let background = *raw.get("background")?;
        let foreground = *raw.get("foreground")?;
        Some(Self::derive(mode, background, foreground, &raw))
    }

    /// The built-in OpenDraw palette for light or dark, as a theme.
    pub fn opendraw(dark: bool) -> ThemeColors {
        let (paper, ink, accent, muted) = if dark {
            (
                Srgb(0x18, 0x16, 0x1f),
                Srgb(0xf0, 0xee, 0xf8),
                Srgb(0xbd, 0xa9, 0xff),
                Srgb(0xb8, 0xb2, 0xca),
            )
        } else {
            (
                Srgb(0xf9, 0xf8, 0xfd),
                Srgb(0x28, 0x28, 0x39),
                Srgb(0x55, 0x41, 0xbf),
                Srgb(0x65, 0x63, 0x78),
            )
        };
        let raw = HashMap::from([("accent", accent), ("muted", muted)]);
        Self::derive(Some(dark), paper, ink, &raw)
    }

    /// Fills every colour: the ones in `raw` as given, the others from `background` and `foreground`.
    fn derive(
        mode: Option<bool>,
        background: Srgb,
        foreground: Srgb,
        raw: &HashMap<&'static str, Srgb>,
    ) -> ThemeColors {
        let dark = mode.unwrap_or(background.brightness() < 0.5);
        let or = |key: &str, fallback: Srgb| raw.get(key).copied().unwrap_or(fallback);
        let (white, black) = (Srgb::WHITE, Srgb::BLACK);
        let red = or("red", Srgb(0xe0, 0x6c, 0x75));
        let yellow = or("yellow", Srgb(0xe5, 0xc0, 0x7b));
        let green = or("green", Srgb(0x98, 0xc3, 0x79));
        let cyan = or("cyan", Srgb(0x56, 0xb6, 0xc2));
        let blue = or("blue", Srgb(0x61, 0xaf, 0xef));
        let magenta = or("magenta", Srgb(0xc6, 0x78, 0xdd));
        let accent = or("accent", blue);
        ThemeColors {
            dark,
            background,
            foreground,
            accent,
            selection: or("selection", accent.mix(background, 0.6)),
            muted: or("muted", foreground.mix(background, 0.5)),
            dark_background: or("dark_background", background.mix(black, 0.25)),
            darker_background: or("darker_background", background.mix(black, 0.45)),
            lighter_background: or("lighter_background", background.mix(foreground, 0.1)),
            dark_foreground: or("dark_foreground", foreground.mix(background, 0.4)),
            light_foreground: or("light_foreground", foreground.mix(white, 0.25)),
            bright_foreground: or("bright_foreground", foreground),
            red,
            yellow,
            orange: or("orange", red.mix(yellow, 0.5)),
            green,
            cyan,
            blue,
            magenta,
            brown: or("brown", yellow.mix(black, 0.35)),
            bright_red: or("bright_red", red.mix(white, 0.25)),
            bright_yellow: or("bright_yellow", yellow.mix(white, 0.25)),
            bright_green: or("bright_green", green.mix(white, 0.25)),
            bright_blue: or("bright_blue", blue.mix(white, 0.25)),
            bright_magenta: or("bright_magenta", magenta.mix(white, 0.25)),
            bright_cyan: or("bright_cyan", cyan.mix(white, 0.25)),
        }
    }
}

/// The value of a `key = value` line: the text between the quotes, or the first word without them.
fn value_text(text: &str) -> String {
    let text = text.trim();
    match text.strip_prefix('"') {
        Some(quoted) => quoted
            .split('"')
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned(),
        None => text
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned(),
    }
}
