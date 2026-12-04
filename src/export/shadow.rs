//! Vector approximation of Rune's blurred box shadows. Gaussian falloff is represented by
//! nested, translucent rounded rectangles, so both SVG and the dependency-free PDF writer can
//! reproduce it without rasterizing the drawing or relying on SVG filter support.
use crate::{geometry, scene::Element};
use std::fmt::Write as _;

/// Shadows are in element coordinates and follow the element's rotation and outer opacity.
pub(super) fn element(out: &mut String, e: &Element) {
    let layers: &[(f32, f32, f32)] = match e.kind.as_str() {
        // The two shadows used by render::cards::sticky.
        "sticky" => &[(2.0, 8.0, 0.16), (0.5, 1.5, 0.12)],
        // The code-card shadow; also give the explicit elevated UI cards the same treatment.
        "code" | "ui_card" | "ui_modal" => &[(2.0, 10.0, 0.12)],
        _ => return,
    };
    if e.w <= 0.0 || e.h <= 0.0 {
        return;
    }
    let transform = if e.rotation != 0.0 {
        let c = geometry::centre(e);
        format!(
            " transform='rotate({:.2} {:.2} {:.2})'",
            e.rotation, c[0], c[1]
        )
    } else {
        String::new()
    };
    let _ = writeln!(out, "<g data-shadow='{}'{transform}>", e.kind);
    let radius = e.style.corner_radius.min(e.w / 2.0).min(e.h / 2.0).max(0.0);
    for &(y, blur, opacity) in layers {
        gaussian(out, e, radius, y, blur / 2.0, opacity);
    }
    out.push_str("</g>\n");
}

/// A sampled normal CDF in the direction normal to the outline. Each successively smaller shape
/// adds only the opacity needed to reach that sample after alpha compositing. CSS/Rune blur is 2σ.
fn gaussian(out: &mut String, e: &Element, radius: f32, offset: f32, sigma: f32, opacity: f32) {
    const STEPS: usize = 25;
    let weights: Vec<f32> = (0..STEPS)
        .map(|i| {
            let z = -3.0 + 6.0 * i as f32 / (STEPS - 1) as f32;
            (-0.5 * z * z).exp()
        })
        .collect();
    let total: f32 = weights.iter().sum();
    let mut cumulative = 0.0;
    let mut previous = 0.0;
    for (i, weight) in weights.iter().enumerate() {
        cumulative += weight / total;
        let target = opacity * cumulative;
        let spread = sigma * (3.0 - 6.0 * i as f32 / (STEPS - 1) as f32);
        let (w, h) = (e.w + 2.0 * spread, e.h + 2.0 * spread);
        if w <= 0.0 || h <= 0.0 {
            break;
        }
        let alpha = (target - previous) / (1.0 - previous);
        let r = (radius + spread).max(0.0).min(w / 2.0).min(h / 2.0);
        let (x, y) = (e.x - spread, e.y + offset - spread);
        let _ = writeln!(
            out,
            "<rect x='{x:.3}' y='{y:.3}' width='{w:.3}' height='{h:.3}' rx='{r:.3}' fill='#000000' fill-opacity='{alpha:.5}'/>"
        );
        previous = target;
    }
}
