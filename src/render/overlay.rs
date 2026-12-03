//! A labelled coordinate grid for models that read the picture.
use crate::scene::Viewport;
use rune::tok::TextStyle;
use rune::{Color, El, LineCap, Shape, canvas, el, text};

/// The smallest step of 1, 2 or 5 times a power of ten that is at least `least` wide.
pub fn step(least: f32) -> f32 {
    let base = 10.0_f32.powf(least.max(1e-9).log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|k| k * base)
        .find(|s| *s >= least * 0.999)
        .unwrap_or(base * 10.0)
}

fn number(v: f32, step: f32) -> String {
    if step >= 1.0 {
        format!("{:.0}", v.round() + 0.0)
    } else {
        let digits = (-step.log10()).ceil().clamp(0.0, 9.0) as usize;
        format!("{:.digits$}", v + 0.0)
    }
}

pub fn grid(viewport: &Viewport, [w, h]: [f32; 2]) -> El {
    let zoom = viewport.zoom.max(1e-9);
    let spacing = step(90.0 / zoom);
    let line = rune::color::hex("#d0006f").expect("a constant colour");
    let mut shape = Shape::new();
    let mut labels = Vec::new();
    let style = TextStyle::new(11.0, 600.0);
    let chip = |x: f32, y: f32, content: String, right: bool| {
        let width = rune::text::advance(&content, style) + 8.0;
        let x = if right { x - width } else { x };
        let x = x.clamp(0.0, (w - width).max(0.0));
        el().absolute(x, y.clamp(0.0, (h - 18.0).max(0.0)))
            .px(3.0)
            .py(1.0)
            .radius(3.0)
            .fill(Color::WHITE.alpha(0.92))
            .border(1.0, line)
            .child(text(content).font(style).color(line))
    };
    for axis in 0..2 {
        let (pan, size, across) = if axis == 0 {
            (viewport.pan_x, w, h)
        } else {
            (viewport.pan_y, h, w)
        };
        let mut n = (-pan / zoom / spacing).ceil();
        let last = (size - pan) / zoom / spacing;
        let mut drawn = 0;
        while n <= last && drawn < 400 {
            let value = n * spacing;
            let at = value * zoom + pan;
            let (a, b) = if axis == 0 {
                ([at, 0.0], [at, across])
            } else {
                ([0.0, at], [across, at])
            };
            // A pale casing keeps the line visible on dark drawings.
            shape = shape
                .line(a, b, 3.0, LineCap::Butt, Color::WHITE.alpha(0.35))
                .line(a, b, 1.0, LineCap::Butt, line.alpha(0.75));
            let content = number(value, spacing);
            // Both ends, clear of the corner where the axes meet.
            if axis == 0 && at > 44.0 && at < w - 44.0 {
                labels.push(chip(at + 2.0, 2.0, format!("x {content}"), false));
                labels.push(chip(at + 2.0, h - 20.0, format!("x {content}"), false));
            } else if axis == 1 && at > 22.0 && at < h - 40.0 {
                labels.push(chip(2.0, at + 2.0, format!("y {content}"), false));
                labels.push(chip(w - 2.0, at + 2.0, format!("y {content}"), true));
            }
            n += 1.0;
            drawn += 1;
        }
    }
    el().key("grid-overlay")
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(canvas(shape).size(w, h).absolute(0.0, 0.0))
        .children(labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_readable_and_wide_enough() {
        for (least, wanted) in [
            (90.0, 100.0),
            (101.0, 200.0),
            (22.5, 50.0),
            (0.4, 0.5),
            (900.0, 1000.0),
        ] {
            assert!(
                (step(least) - wanted).abs() < wanted * 1e-3,
                "{least}: {}",
                step(least)
            );
        }
        assert_eq!(number(-0.0, 100.0), "0");
        assert_eq!(number(0.005, 0.005), "0.005");
        assert_eq!(number(-0.0, 0.001), "0.000");
        assert!((step(0.00009) - 0.0001).abs() < 1e-8);
    }
}
