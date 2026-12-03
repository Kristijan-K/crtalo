//! Deterministic, ordered vector replay. The final frame is the original document.
use crate::geometry::{self, Index};
use crate::scene::{Document, Element};

fn path(index: &Index, e: &Element) -> Vec<[f32; 2]> {
    if geometry::is_path(e) {
        return geometry::paths(index, e).concat();
    }
    let p = |x: f32, y: f32| geometry::rotate([e.x + x, e.y + y], geometry::centre(e), e.rotation);
    match e.kind.as_str() {
        "ellipse" => (0..=48)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 48.0;
                p(e.w * (0.5 + 0.5 * a.cos()), e.h * (0.5 + 0.5 * a.sin()))
            })
            .collect(),
        "diamond" => vec![
            p(e.w / 2.0, 0.0),
            p(e.w, e.h / 2.0),
            p(e.w / 2.0, e.h),
            p(0.0, e.h / 2.0),
            p(e.w / 2.0, 0.0),
        ],
        "text" => vec![p(0.0, e.h), p(e.w, e.h)],
        _ => vec![
            p(0.0, 0.0),
            p(e.w, 0.0),
            p(e.w, e.h),
            p(0.0, e.h),
            p(0.0, 0.0),
        ],
    }
}

fn length(p: &[[f32; 2]]) -> f32 {
    p.windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum()
}

fn partial(p: &[[f32; 2]], progress: f32) -> Vec<[f32; 2]> {
    if p.len() < 2 {
        return p.to_vec();
    }
    let mut remaining = length(p) * progress.clamp(0.0, 1.0);
    let mut out = vec![p[0]];
    for pair in p.windows(2) {
        let d = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
        if d <= remaining {
            out.push(pair[1]);
            remaining -= d;
        } else {
            let t = if d > 0.0 { remaining / d } else { 0.0 };
            out.push([
                pair[0][0] + (pair[1][0] - pair[0][0]) * t,
                pair[0][1] + (pair[1][1] - pair[0][1]) * t,
            ]);
            break;
        }
    }
    out
}

pub fn frame(doc: &Document, progress: f32, show_tip: bool) -> Document {
    if progress >= 1.0 {
        return doc.clone();
    }
    let index = Index::new(doc);
    let paths: Vec<_> = doc.elements.iter().map(|e| path(&index, e)).collect();
    // The short pen-up interval creates an actual pause between strokes. Weight drawing
    // time by length, with a minimum so small details remain visible.
    let weights: Vec<f32> = paths.iter().map(|p| length(p).max(80.0)).collect();
    let total: f32 = weights.iter().map(|w| w + 35.0).sum();
    let mut cursor = total * progress.clamp(0.0, 1.0);
    let mut out = doc.clone();
    out.elements.clear();
    let mut tip = None;
    for (i, element) in doc.elements.iter().enumerate() {
        let weight = weights[i];
        if cursor >= weight + 35.0 {
            out.elements.push(element.clone());
            cursor -= weight + 35.0;
            continue;
        }
        if cursor >= weight {
            out.elements.push(element.clone());
            let a = *paths[i].last().unwrap_or(&[element.x, element.y]);
            let b = paths
                .get(i + 1)
                .and_then(|p| p.first())
                .copied()
                .unwrap_or(a);
            let t = ((cursor - weight) / 35.0).clamp(0.0, 1.0);
            tip = Some([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        } else {
            // Smooth acceleration with a slight deterministic speed variation.
            let t = (cursor / weight).clamp(0.0, 1.0);
            let t = (t + (t * std::f32::consts::TAU).sin() * 0.06).clamp(0.0, 1.0);
            let points = partial(&paths[i], t);
            tip = points.last().copied();
            if points.len() >= 2 && element.kind != "text" && !element.hidden {
                let mut stroke = element.clone();
                stroke.kind = "freehand".into();
                stroke.bindings = None;
                stroke.label = None;
                // The resolved points already hold these, and a partial outline has no inside.
                stroke.d = None;
                stroke.closed = false;
                stroke.rotation = 0.0;
                stroke.pressure.clear();
                stroke.time_ms.clear();
                stroke.style.fill = "transparent".into();
                stroke.x = 0.0;
                stroke.y = 0.0;
                stroke.w = 1_000_000.0;
                stroke.h = 1_000_000.0;
                stroke.points = points;
                out.elements.push(stroke);
            }
        }
        break;
    }
    if show_tip && let Some([x, y]) = tip {
        let mut pen = Element::new("ellipse", x, y);
        pen.id = "opendraw-replay-tip".into();
        pen.x = x - 4.0;
        pen.y = y - 4.0;
        pen.w = 8.0;
        pen.h = 8.0;
        pen.style.fill = "#282839".into();
        pen.style.stroke = "#ffffff".into();
        pen.style.stroke_width = 1.0;
        out.elements.push(pen);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stroke_is_progressive_and_final_is_original() {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]];
        doc.elements.push(e);
        let a = frame(&doc, 0.2, false);
        let b = frame(&doc, 0.7, false);
        assert!(length(&a.elements[0].points) < length(&b.elements[0].points));
        assert_eq!(frame(&doc, 1.0, true), doc);
    }
}
