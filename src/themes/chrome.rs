//! The window's chrome colours for a theme, and the canvas colours that go with them.

use super::colors::{Srgb, ThemeColors};

/// The colours of the window's panels, text and canvas for one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    pub dark: bool,
    /// The canvas paper, when the document does not set one.
    pub paper: Srgb,
    pub ink: Srgb,
    pub muted: Srgb,
    pub accent: Srgb,
    pub border: Srgb,
    pub wash: Srgb,
    pub panel: Srgb,
    pub shadow: Srgb,
    pub shadow_alpha: f32,
}

/// Contrast the window needs for its text. Derived colours are nudged until they reach it.
pub const INK_CONTRAST: f32 = 7.0;
pub const MUTED_CONTRAST: f32 = 4.5;
pub const ACCENT_CONTRAST: f32 = 3.0;

impl Chrome {
    /// OpenDraw's own light and dark palettes, exactly as the window has always drawn them.
    pub fn opendraw(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                paper: Srgb(0x18, 0x16, 0x1f),
                ink: Srgb(0xf0, 0xee, 0xf8),
                muted: Srgb(0xb8, 0xb2, 0xca),
                accent: Srgb(0xbd, 0xa9, 0xff),
                border: Srgb(0x49, 0x43, 0x58),
                wash: Srgb(0x40, 0x34, 0x5d),
                panel: Srgb(0x28, 0x25, 0x30),
                shadow: Srgb::BLACK,
                shadow_alpha: 0.4,
            }
        } else {
            Self {
                dark,
                paper: Srgb(0xf9, 0xf8, 0xfd),
                ink: Srgb(0x28, 0x28, 0x39),
                muted: Srgb(0x65, 0x63, 0x78),
                accent: Srgb(0x55, 0x41, 0xbf),
                border: Srgb(0xe2, 0xdf, 0xef),
                wash: Srgb(0xee, 0xeb, 0xff),
                panel: Srgb(0xff, 0xff, 0xff),
                shadow: Srgb(0xc8, 0xc1, 0xdf),
                shadow_alpha: 0.25,
            }
        }
    }

    /// The chrome for an Omarchy-style theme. Panels are a shade off the paper on dark themes, so
    /// the text on them keeps its contrast. Text is nudged toward the ends of the scale until it
    /// reaches the contrast the window needs.
    pub fn derive(colors: &ThemeColors) -> Self {
        let (bg, fg, dark) = (colors.background, colors.foreground, colors.dark);
        let panel = if dark { bg.mix(fg, 0.05) } else { bg };
        let extreme = if dark { Srgb::WHITE } else { Srgb::BLACK };
        let ink = nudge(fg, panel, INK_CONTRAST, &[extreme]);
        let muted = nudge(fg.mix(bg, 0.35), panel, MUTED_CONTRAST, &[fg, extreme]);
        let wash = colors.accent.mix(bg, 0.78);
        let accent = nudge(colors.accent, wash, ACCENT_CONTRAST, &[fg, extreme]);
        let (shadow, shadow_alpha) = if dark {
            (Srgb::BLACK, 0.4)
        } else {
            (fg.mix(bg, 0.7), 0.25)
        };
        Self {
            dark,
            paper: bg,
            ink,
            muted,
            accent,
            border: fg.mix(bg, 0.82),
            wash,
            panel,
            shadow,
            shadow_alpha,
        }
    }
}

/// `text` moved toward each of `targets` in turn until it reaches `min` against `on`. Each target
/// gets ten steps, so a theme that cannot reach the contrast still gets its closest colour.
fn nudge(text: Srgb, on: Srgb, min: f32, targets: &[Srgb]) -> Srgb {
    let mut out = text;
    for target in targets {
        for _ in 0..10 {
            if out.contrast(on) >= min {
                return out;
            }
            out = out.mix(*target, 0.15);
        }
    }
    out
}
