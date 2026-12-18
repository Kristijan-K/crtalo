//! Post-import WCAG contrast adaptation for pasted and imported elements.

use crate::render::{Theme, is_neutral, linear_to_srgb};
use crate::scene::{Element, FillStyle};
use rune::Color;

/// Formats a `rune::Color` back to `#rrggbb` (or `#rrggbbaa` when translucent).
pub fn color_to_hex(c: Color) -> String {
    let r = (linear_to_srgb(c.r) * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (linear_to_srgb(c.g) * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (linear_to_srgb(c.b) * 255.0).round().clamp(0.0, 255.0) as u8;
    let a = (c.a * 255.0).round().clamp(0.0, 255.0) as u8;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

fn effective_paper(theme: &Theme) -> Color {
    if theme.paper.a > 0.5 {
        theme.paper
    } else if theme.dark {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

fn element_bounds(e: &Element) -> [f32; 4] {
    if matches!(e.kind.as_str(), "line" | "arrow" | "freehand") && !e.points.is_empty() {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for p in &e.points {
            let px = e.x + p[0];
            let py = e.y + p[1];
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }
        [min_x, min_y, max_x, max_y]
    } else {
        [e.x, e.y, e.x + e.w, e.y + e.h]
    }
}

fn encloses(outer: [f32; 4], inner: [f32; 4]) -> bool {
    const EPS: f32 = 1.0;
    inner[0] >= outer[0] - EPS
        && inner[1] >= outer[1] - EPS
        && inner[2] <= outer[2] + EPS
        && inner[3] <= outer[3] + EPS
}

struct Backdrop {
    bounds: [f32; 4],
    fill: Color,
}

fn enclosing_background(backdrops: &[Backdrop], bounds: [f32; 4], paper: Color) -> Color {
    let mut bg = paper;
    for b in backdrops {
        if encloses(b.bounds, bounds) {
            bg = Theme::composite_over(b.fill, bg);
        }
    }
    bg
}

/// Resolves a neutral colour that failed contrast: prefers `"auto"` (or `None` for `text_color`)
/// when `theme.ink` itself satisfies `min_ratio` on `bg`; otherwise picks an explicit high-contrast
/// ink hex so elements on explicit contrasting backdrops (e.g. a white PPTX slide in dark mode)
/// stay readable.
fn adapt_neutral_text(
    fg: Color,
    bg: Color,
    theme: &Theme,
    min_ratio: f32,
) -> Option<String> {
    if Theme::contrast_ratio(theme.ink, bg) >= min_ratio {
        None
    } else {
        Some(color_to_hex(theme.on(bg).alpha(fg.a)))
    }
}

fn adapt_neutral_stroke(fg: Color, bg: Color, theme: &Theme, min_ratio: f32) -> String {
    if Theme::contrast_ratio(theme.ink, bg) >= min_ratio {
        "auto".into()
    } else {
        color_to_hex(theme.on(bg).alpha(fg.a))
    }
}

/// Adapts imported or pasted elements so text and strokes remain legible against the active `theme`
/// (while respecting explicit opaque/semi-opaque backdrop rects earlier in `elements`).
pub fn adapt_imported_elements(elements: &mut [Element], theme: &Theme) {
    let paper = effective_paper(theme);
    let mut backdrops: Vec<Backdrop> = Vec::new();

    for e in elements.iter_mut() {
        let bounds = element_bounds(e);
        let enclosing_bg = enclosing_background(&backdrops, bounds, paper);

        if e.kind == "table" {
            if e.style.stroke != "auto" && e.style.stroke != "transparent" {
                let stroke = theme.color(&e.style.stroke);
                if stroke.a > 0.0
                    && Theme::contrast_ratio(
                        Theme::composite_over(stroke, theme.panel),
                        theme.panel,
                    ) < 2.5
                {
                    e.style.stroke = "auto".into();
                }
            }
            if let Some(c) = e.style.text_color.as_deref()
                && c != "auto"
                && c != "transparent"
            {
                let fg = theme.color(c);
                if fg.a > 0.0
                    && Theme::contrast_ratio(
                        Theme::composite_over(fg, theme.panel),
                        theme.panel,
                    ) < 4.5
                {
                    e.style.text_color = None;
                }
            }
            continue;
        }

        if e.kind == "text" {
            let min_ratio = if e.style.font_size.unwrap_or(16.0) >= 24.0 {
                3.0
            } else {
                4.5
            };
            if let Some(c) = e.style.text_color.as_deref()
                && c != "auto"
                && c != "transparent"
            {
                let fg = theme.color(c);
                if fg.a > 0.0
                    && Theme::contrast_ratio(
                        Theme::composite_over(fg, enclosing_bg),
                        enclosing_bg,
                    ) < min_ratio
                {
                    if is_neutral(fg) {
                        e.style.text_color = adapt_neutral_text(fg, enclosing_bg, theme, min_ratio);
                        if e.style.text_color.is_none() {
                            e.style.stroke = "auto".into();
                        }
                    } else {
                        let nudged = theme.ensure_contrast(fg, enclosing_bg, min_ratio);
                        e.style.text_color = Some(color_to_hex(nudged));
                    }
                }
            } else if e.style.stroke != "auto" && e.style.stroke != "transparent" {
                let fg = theme.color(&e.style.stroke);
                if fg.a > 0.0
                    && Theme::contrast_ratio(
                        Theme::composite_over(fg, enclosing_bg),
                        enclosing_bg,
                    ) < min_ratio
                {
                    if is_neutral(fg) {
                        e.style.stroke = adapt_neutral_stroke(fg, enclosing_bg, theme, min_ratio);
                    } else {
                        let nudged = theme.ensure_contrast(fg, enclosing_bg, min_ratio);
                        e.style.stroke = color_to_hex(nudged);
                    }
                }
            }
            continue;
        }

        if e.label.is_some()
            && let Some(c) = e.style.text_color.as_deref()
            && c != "auto"
            && c != "transparent"
        {
            let bg = if e.style.fill_style == FillStyle::Solid && e.style.fill != "transparent" {
                let fill = theme.fill(e);
                if fill.a >= 0.1 {
                    Theme::composite_over(fill, enclosing_bg)
                } else {
                    enclosing_bg
                }
            } else {
                enclosing_bg
            };
            let min_ratio = if e.style.font_size.unwrap_or(14.0) >= 24.0 {
                3.0
            } else {
                4.5
            };
            let fg = theme.color(c);
            if fg.a > 0.0 && Theme::contrast_ratio(Theme::composite_over(fg, bg), bg) < min_ratio {
                if is_neutral(fg) {
                    e.style.text_color = adapt_neutral_text(fg, bg, theme, min_ratio);
                } else {
                    let nudged = theme.ensure_contrast(fg, bg, min_ratio);
                    e.style.text_color = Some(color_to_hex(nudged));
                }
            }
        }

        if e.style.stroke_width > 0.0
            && e.style.stroke != "transparent"
            && e.style.stroke != "auto"
        {
            let fg = theme.color(&e.style.stroke);
            if fg.a > 0.0
                && Theme::contrast_ratio(Theme::composite_over(fg, enclosing_bg), enclosing_bg) < 3.0
            {
                if is_neutral(fg) {
                    e.style.stroke = adapt_neutral_stroke(fg, enclosing_bg, theme, 3.0);
                } else {
                    let nudged = theme.ensure_contrast(fg, enclosing_bg, 3.0);
                    e.style.stroke = color_to_hex(nudged);
                }
            }
        }

        if e.kind == "rect"
            && e.style.fill_style == FillStyle::Solid
            && e.style.fill != "transparent"
            && e.style.fill != "auto"
        {
            let fill = theme.color(&e.style.fill);
            let alpha = fill.a * e.style.opacity;
            if alpha >= 0.25 {
                backdrops.push(Backdrop {
                    bounds,
                    fill: fill.alpha(alpha),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark_theme() -> Theme {
        Theme::on_paper(None, true)
    }

    fn light_theme() -> Theme {
        Theme::on_paper(None, false)
    }

    #[test]
    fn adapts_black_text_and_stroke_on_dark_theme() {
        let dark = dark_theme();
        let mut text = Element::new("text", 100.0, 100.0);
        text.label = Some("Hello".into());
        text.style.stroke = "#000000".into();

        let mut line = Element::new("line", 50.0, 50.0);
        line.points = vec![[0.0, 0.0], [100.0, 0.0]];
        line.style.stroke = "#1e1e1e".into();
        line.style.stroke_width = 2.0;

        let mut elements = vec![text, line];
        adapt_imported_elements(&mut elements, &dark);

        assert_eq!(elements[0].style.stroke, "auto");
        assert_eq!(elements[1].style.stroke, "auto");
    }

    #[test]
    fn nudges_chromatic_low_contrast_colors_preserving_hue() {
        let dark = dark_theme();
        let mut text = Element::new("text", 100.0, 100.0);
        text.label = Some("Navy".into());
        text.style.stroke = "#102060".into();

        let mut elements = vec![text];
        adapt_imported_elements(&mut elements, &dark);

        assert_ne!(elements[0].style.stroke, "auto");
        assert_ne!(elements[0].style.stroke, "#102060");
        let adapted = dark.color(&elements[0].style.stroke);
        assert!(
            Theme::contrast_ratio(adapted, dark.paper) >= 4.5,
            "adapted color {} should have >= 4.5:1 contrast",
            elements[0].style.stroke
        );
        // Hue preserved: blue channel remains strongest.
        assert!(adapted.b > adapted.r && adapted.b > adapted.g);
    }

    #[test]
    fn preserves_dark_text_on_explicit_white_backdrop_in_dark_mode() {
        let dark = dark_theme();
        let mut slide = Element::new("rect", 500.0, 300.0);
        slide.w = 960.0;
        slide.h = 540.0;
        slide.x = 0.0;
        slide.y = 0.0;
        slide.style.fill = "#ffffff".into();
        slide.style.fill_style = FillStyle::Solid;

        let mut title = Element::new("text", 100.0, 100.0);
        title.x = 40.0;
        title.y = 40.0;
        title.w = 300.0;
        title.h = 40.0;
        title.label = Some("Slide Title".into());
        title.style.stroke = "#20243a".into();

        let mut elements = vec![slide, title];
        adapt_imported_elements(&mut elements, &dark);

        assert_eq!(elements[1].style.stroke, "#20243a");
    }

    #[test]
    fn adapts_table_stroke_and_text_color_against_panel() {
        let dark = dark_theme();
        let mut table = Element::new("table", 100.0, 100.0);
        table.style.stroke = "#111111".into();
        table.style.text_color = Some("#20243a".into());

        let mut elements = vec![table];
        adapt_imported_elements(&mut elements, &dark);

        assert_eq!(elements[0].style.stroke, "auto");
        assert_eq!(elements[0].style.text_color, None);

        // On light theme, dark text_color is already legible and preserved.
        let light = light_theme();
        let mut light_table = Element::new("table", 100.0, 100.0);
        light_table.style.stroke = "#333333".into();
        light_table.style.text_color = Some("#20243a".into());
        let mut light_elements = vec![light_table];
        adapt_imported_elements(&mut light_elements, &light);
        assert_eq!(light_elements[0].style.stroke, "#333333");
        assert_eq!(light_elements[0].style.text_color.as_deref(), Some("#20243a"));
    }
}
