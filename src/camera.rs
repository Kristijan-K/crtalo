//! The camera shared by presentation, the replay and export. World rectangles are
//! `[left, top, right, bottom]`; a viewport maps world points to window points.
use crate::scene::Viewport;
use std::f32::consts::PI;

/// Empty space kept around a fitted slide, in window points. Presentation now uses its own
/// proportional margin, so this is kept for replay and export callers.
#[allow(dead_code)]
pub const MARGIN: f32 = 48.0;

/// The viewport that shows `rect` in the middle of a window of `size` with a margin.
#[allow(dead_code)]
pub fn fit(rect: [f32; 4], size: [f32; 2]) -> Viewport {
    let w = (rect[2] - rect[0]).max(1.0);
    let h = (rect[3] - rect[1]).max(1.0);
    let zoom = ((size[0] - 2.0 * MARGIN).max(1.0) / w)
        .min((size[1] - 2.0 * MARGIN).max(1.0) / h)
        .clamp(0.05, 16.0);
    Viewport {
        pan_x: size[0] / 2.0 - (rect[0] + w / 2.0) * zoom,
        pan_y: size[1] / 2.0 - (rect[1] + h / 2.0) * zoom,
        zoom,
    }
}

/// The viewport that shows exactly `rect` in a window of `size`, with no extra margin.
pub fn viewport_for(rect: [f32; 4], size: [f32; 2]) -> Viewport {
    let w = (rect[2] - rect[0]).max(1.0);
    let h = (rect[3] - rect[1]).max(1.0);
    let zoom = (size[0] / w).min(size[1] / h);
    let (cx, cy) = centre(rect);
    Viewport {
        pan_x: size[0] / 2.0 - cx * zoom,
        pan_y: size[1] / 2.0 - cy * zoom,
        zoom,
    }
}

/// Cubic ease in and out of `t`, from 0 to 1.
pub fn ease(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Linear interpolation between two viewports.
#[allow(dead_code)]
pub fn lerp(a: &Viewport, b: &Viewport, t: f32) -> Viewport {
    Viewport {
        pan_x: a.pan_x + (b.pan_x - a.pan_x) * t,
        pan_y: a.pan_y + (b.pan_y - a.pan_y) * t,
        zoom: a.zoom + (b.zoom - a.zoom) * t,
    }
}

/// The rectangle to show a scene in: `rect` grown by `margin` of its width and height on each side,
/// then widened or heightened to `aspect` (the output's width over height) around the same centre.
/// If the output would be magnified more than `max_zoom` times, the rectangle grows around its
/// centre until the magnification is `max_zoom`. Pass `f32::INFINITY` to lift the cap.
pub fn frame_rect(
    rect: [f32; 4],
    aspect: f32,
    margin: f32,
    max_zoom: f32,
    out_width: f32,
) -> [f32; 4] {
    let (cx, cy) = centre(rect);
    let (w0, h0) = size(rect);
    let mut w = w0 * (1.0 + 2.0 * margin);
    let mut h = h0 * (1.0 + 2.0 * margin);
    if aspect > 0.0 && aspect.is_finite() {
        if w / h < aspect {
            w = h * aspect;
        } else {
            h = w / aspect;
        }
    }
    if max_zoom > 0.0 && out_width / w > max_zoom {
        let scale = (out_width / max_zoom) / w;
        w *= scale;
        h *= scale;
    }
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

/// The camera part way through a move from `from` to `to` at `t` in 0..=1. The centre eases
/// across and the size changes on a log scale. A move much wider than the frames it crosses zooms
/// out at its middle, so the viewer sees where it is going. `t` at 0 is `from` and at 1 is `to`.
pub fn glide(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    let e = ease(t);
    let (x0, y0) = centre(from);
    let (x1, y1) = centre(to);
    let (w0, h0) = size(from);
    let (w1, h1) = size(to);
    let mut w = log_lerp(w0, w1, e);
    let mut h = log_lerp(h0, h1, e);
    let distance = (x1 - x0).hypot(y1 - y0);
    let max_width = w0.max(w1);
    if distance > 1.5 * max_width {
        let k = (distance / max_width / 1.5 - 0.5).min(2.0);
        let bump = 1.0 + k * (PI * t).sin();
        w *= bump;
        h *= bump;
    }
    let cx = x0 + (x1 - x0) * e;
    let cy = y0 + (y1 - y0) * e;
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0)
}

fn size(rect: [f32; 4]) -> (f32, f32) {
    ((rect[2] - rect[0]).max(1.0), (rect[3] - rect[1]).max(1.0))
}

fn log_lerp(a: f32, b: f32, t: f32) -> f32 {
    (a.ln() + (b.ln() - a.ln()) * t).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3 * b.abs().max(1.0)
    }

    #[test]
    fn fit_centres_the_rectangle_and_keeps_the_margin() {
        let v = fit([100.0, 100.0, 500.0, 300.0], [1000.0, 600.0]);
        let centre = (300.0 * v.zoom + v.pan_x, 200.0 * v.zoom + v.pan_y);
        assert!(close(centre.0, 500.0) && close(centre.1, 300.0));
        assert!(400.0 * v.zoom <= 1000.0 - 2.0 * MARGIN + 0.5);
    }

    #[test]
    fn viewport_for_shows_exactly_the_rectangle_with_no_margin() {
        let rect = [100.0, 50.0, 300.0, 150.0];
        let v = viewport_for(rect, [800.0, 500.0]);
        // Width is the limiting side: the rectangle's left and right edges sit on the window's.
        assert!(close(v.zoom, 4.0));
        assert!(close(rect[0] * v.zoom + v.pan_x, 0.0));
        assert!(close(rect[2] * v.zoom + v.pan_x, 800.0));
        // Its centre is the window's centre.
        assert!(close(200.0 * v.zoom + v.pan_x, 400.0));
        assert!(close(100.0 * v.zoom + v.pan_y, 250.0));
    }

    #[test]
    fn frame_rect_matches_the_aspect_and_keeps_the_centre() {
        let rect = [0.0, 0.0, 400.0, 100.0];
        let f = frame_rect(rect, 1.6, 0.06, f32::INFINITY, 1.0);
        assert!(close((f[2] - f[0]) / (f[3] - f[1]), 1.6));
        assert!(close((f[0] + f[2]) / 2.0, 200.0));
        assert!(close((f[1] + f[3]) / 2.0, 50.0));
        // Grown by the margin: wide enough for 400 plus 6% on each side.
        assert!(f[2] - f[0] >= 400.0 * 1.12 - 1e-3);
    }

    #[test]
    fn frame_rect_grows_a_tiny_scene_so_its_zoom_is_capped() {
        let rect = [0.0, 0.0, 10.0, 10.0];
        let f = frame_rect(rect, 1.6, 0.06, 2.0, 1280.0);
        // The output is at most twice as large as the world: 1280 / width is 2.
        assert!(close(1280.0 / (f[2] - f[0]), 2.0));
        assert!(close((f[2] - f[0]) / (f[3] - f[1]), 1.6));
        let uncapped = frame_rect(rect, 1.6, 0.06, f32::INFINITY, 1280.0);
        assert!(uncapped[2] - uncapped[0] < f[2] - f[0]);
    }

    #[test]
    fn glide_returns_its_endpoints_exactly() {
        let from = [0.0, 0.0, 300.0, 200.0];
        let to = [900.0, 400.0, 1500.0, 900.0];
        assert_eq!(glide(from, to, 0.0), from);
        assert_eq!(glide(from, to, 1.0), to);
    }

    #[test]
    fn glide_moves_the_centre_eased_and_the_width_on_a_log_scale() {
        let from = [0.0, 0.0, 100.0, 100.0];
        let to = [200.0, 0.0, 400.0, 200.0];
        let mid = glide(from, to, 0.5);
        // Halfway through an eased move the centre is halfway between the two centres, (50 + 300) / 2.
        assert!(close((mid[0] + mid[2]) / 2.0, 175.0));
        // The width is the geometric mean of 100 and 200 (no far-move bump here).
        assert!(close(mid[2] - mid[0], (100.0f32 * 200.0).sqrt()));
    }

    #[test]
    fn glide_zooms_out_only_on_a_far_move() {
        let frame = [0.0, 0.0, 300.0, 200.0];
        let near = [330.0, 0.0, 630.0, 200.0];
        let far = [3000.0, 0.0, 3300.0, 200.0];
        let mid_width = |to: [f32; 4]| {
            let m = glide(frame, to, 0.5);
            m[2] - m[0]
        };
        // Near: the centre moves 330 units, under 1.5 frame widths, so no bump: the width stays 300.
        assert!(close(mid_width(near), 300.0));
        // Far: the bump zooms out, so the mid-move frame is wider than the frames it joins.
        assert!(mid_width(far) > 300.0 * 1.5);
        // The zoom out is capped at three times the frame width.
        assert!(mid_width(far) <= 300.0 * 3.0 + 1e-3);
    }
}
