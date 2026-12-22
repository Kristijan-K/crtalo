//! Shapes and arrowheads as the strokes a person would make.
use super::fit::{self, P, add, dist, scale, sub, unit};
use crate::scene::Arrowhead;

const MAX_POINTS: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape<'a> {
    Rect,
    Ellipse,
    Diamond,
    Triangle,
    /// A closed outline through these points.
    Polygon(&'a [[f32; 2]]),
    /// An open line through these points.
    Polyline(&'a [[f32; 2]]),
}

/// The strokes of a shape filling `w` by `h` from the origin. `radius` rounds a rectangle's corners.
///
/// Straight-sided shapes are one stroke per side, meeting exactly at the corners: a sketching hand
/// overshoots them into the small crossings people draw, a clean one does not.
pub fn outline(shape: Shape, w: f32, h: f32, radius: f32) -> Vec<Vec<[f32; 2]>> {
    let sane = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1e7)
        } else {
            0.0
        }
    };
    let (w, h, radius) = (sane(w), sane(h), sane(radius));
    match shape {
        Shape::Rect => {
            let r = radius.min(w * 0.5).min(h * 0.5);
            if r < 0.5 {
                sides(&[[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]])
            } else {
                rounded(w, h, r)
            }
        }
        Shape::Diamond => sides(&[[w * 0.5, 0.0], [w, h * 0.5], [w * 0.5, h], [0.0, h * 0.5]]),
        Shape::Triangle => sides(&[[w * 0.5, 0.0], [w, h], [0.0, h]]),
        Shape::Ellipse => vec![ellipse(w, h)],
        Shape::Polygon(points) => broken(points, true),
        Shape::Polyline(points) => broken(points, false),
    }
}

/// Each side drawn the way a right-handed person does: left to right, top to bottom.
fn sides(corners: &[[f32; 2]]) -> Vec<Vec<[f32; 2]>> {
    let n = corners.len();
    (0..n)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % n]);
            let forward = (b[0] - a[0]) + (b[1] - a[1]) * 0.9 >= 0.0;
            if forward { vec![a, b] } else { vec![b, a] }
        })
        .collect()
}

/// Two strokes: round the left and bottom, then round the top and right.
fn rounded(w: f32, h: f32, r: f32) -> Vec<Vec<[f32; 2]>> {
    let corner = |cx: f32, cy: f32, from: f32, to: f32| -> Vec<[f32; 2]> {
        (0..=6)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 6.0).to_radians();
                [cx + r * a.cos(), cy + r * a.sin()]
            })
            .collect()
    };
    let run = |from: [f32; 2], to: [f32; 2]| -> Vec<[f32; 2]> {
        // Points along a straight side stop the curve leaning into it.
        let l = (to[0] - from[0]).hypot(to[1] - from[1]);
        if l < r * 0.6 {
            return Vec::new();
        }
        let k = (r * 0.3 / l).min(0.3);
        [k, 0.5, 1.0 - k]
            .iter()
            .map(|f| {
                [
                    from[0] + (to[0] - from[0]) * f,
                    from[1] + (to[1] - from[1]) * f,
                ]
            })
            .collect()
    };
    let mut first = corner(r, r, 250.0, 180.0);
    first.extend(run([0.0, r], [0.0, h - r]));
    first.extend(corner(r, h - r, 180.0, 90.0));
    first.extend(run([r, h], [w - r, h]));
    first.extend(corner(w - r, h - r, 90.0, 50.0));
    let mut second = corner(r, r, 220.0, 270.0);
    second.extend(run([r, 0.0], [w - r, 0.0]));
    second.extend(corner(w - r, r, 270.0, 360.0));
    second.extend(run([w, r], [w, h - r]));
    second.extend(corner(w - r, h - r, 0.0, 70.0));
    vec![first, second]
}

/// Anticlockwise from the upper left, and a little past the start.
fn ellipse(w: f32, h: f32) -> Vec<[f32; 2]> {
    let n = ((w + h) / 9.0).clamp(24.0, 96.0) as usize;
    let past = n / 14 + 1;
    (0..=n + past)
        .map(|i| {
            let a = -2.2 - i as f32 / n as f32 * std::f32::consts::TAU;
            [w * 0.5 + w * 0.5 * a.cos(), h * 0.5 + h * 0.5 * a.sin()]
        })
        .collect()
}

/// Breaks a line at its corners.
fn broken(points: &[[f32; 2]], closed: bool) -> Vec<Vec<[f32; 2]>> {
    let mut p: Vec<[f32; 2]> = points
        .iter()
        .filter(|q| q[0].is_finite() && q[1].is_finite())
        .take(MAX_POINTS)
        .copied()
        .collect();
    p.dedup();
    let closed = closed && p.len() > 2;
    if closed && p.first() == p.last() {
        p.pop();
    }
    let n = p.len();
    if n < 3 {
        return if n == 0 { Vec::new() } else { vec![p] };
    }
    let at = |i: usize| {
        let q = p[i % n];
        [f64::from(q[0]), f64::from(q[1])]
    };
    let corner = |i: usize| {
        let bend = fit::turn(sub(at(i), at(i + n - 1)), sub(at(i + 1), at(i)));
        bend.abs().to_degrees() > 50.0
    };
    if !closed {
        let mut out = vec![vec![p[0]]];
        for (i, q) in p.iter().enumerate().skip(1) {
            if let Some(last) = out.last_mut() {
                last.push(*q);
            }
            if i + 1 < n && corner(i) {
                out.push(vec![*q]);
            }
        }
        return out;
    }
    let Some(first) = (0..n).find(|&i| corner(i)) else {
        // A smooth ring is one stroke that comes back to its start.
        let mut ring = p.clone();
        ring.push(p[0]);
        return vec![ring];
    };
    let mut out: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut line = vec![p[first]];
    for k in 1..=n {
        let i = (first + k) % n;
        line.push(p[i]);
        if corner(i) {
            out.push(std::mem::replace(&mut line, vec![p[i]]));
        }
    }
    out
}

/// An arrowhead: strokes to draw, and an area to fill in the line colour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub strokes: Vec<Vec<[f32; 2]>>,
    pub fill: Option<Vec<[f32; 2]>>,
    /// How far before the tip the shaft should stop so it does not show through the head.
    pub inset: f32,
}

/// The head at `tip` of a line arriving from `from`. `size` is its length.
pub fn arrowhead(tip: [f32; 2], from: [f32; 2], style: Arrowhead, size: f32) -> Head {
    let finite = |q: [f32; 2]| q[0].is_finite() && q[1].is_finite();
    if style == Arrowhead::None || !finite(tip) || !finite(from) || !size.is_finite() || size <= 0.0
    {
        return Head::default();
    }
    let wide = |q: [f32; 2]| [f64::from(q[0]), f64::from(q[1])];
    let t = wide(tip);
    let size = f64::from(size.min(1e6));
    let back = unit(sub(wide(from), t));
    let across = [-back[1], back[0]];
    // A point `a` behind the tip and `b` to one side, in head sizes.
    let at = |a: f64, b: f64| add(t, add(scale(back, a * size), scale(across, b * size)));
    let out = |p: P| [p[0] as f32, p[1] as f32];
    let line = |points: &[(f64, f64)]| -> Vec<[f32; 2]> {
        points.iter().map(|&(a, b)| out(at(a, b))).collect()
    };
    let part = |k: f64| (k * size) as f32;
    match style {
        Arrowhead::None => Head::default(),
        // Two barbs flicked in towards the tip, bowing slightly outwards.
        Arrowhead::Arrow => Head {
            strokes: vec![
                line(&[(0.94, 0.5), (0.46, 0.27), (0.0, 0.0)]),
                line(&[(0.0, 0.0), (0.46, -0.27), (0.94, -0.5)]),
            ],
            ..Head::default()
        },
        Arrowhead::Triangle => Head {
            strokes: vec![
                line(&[(0.0, 0.0), (0.95, 0.48)]),
                line(&[(0.95, 0.48), (0.95, -0.48)]),
                line(&[(0.95, -0.48), (0.0, 0.0)]),
            ],
            fill: Some(line(&[(0.0, 0.0), (0.95, 0.48), (0.95, -0.48)])),
            inset: part(0.9),
        },
        Arrowhead::TriangleOpen => Head {
            strokes: vec![
                line(&[(0.0, 0.0), (0.95, 0.48)]),
                line(&[(0.95, 0.48), (0.95, -0.48)]),
                line(&[(0.95, -0.48), (0.0, 0.0)]),
            ],
            fill: None,
            inset: part(0.9),
        },
        Arrowhead::Dot => {
            let ring = |past: usize| -> Vec<(f64, f64)> {
                (0..=12 + past)
                    .map(|i| {
                        let a = i as f64 / 12.0 * std::f64::consts::TAU;
                        (0.36 - 0.36 * a.cos(), 0.36 * a.sin())
                    })
                    .collect()
            };
            Head {
                strokes: vec![line(&ring(1))],
                fill: Some(line(&ring(0)[..12])),
                inset: part(0.7),
            }
        }
        Arrowhead::Bar => Head {
            strokes: vec![line(&[(0.0, 0.5), (0.0, -0.5)])],
            ..Head::default()
        },
        Arrowhead::Diamond | Arrowhead::DiamondOpen => {
            let corners = [(0.0, 0.0), (0.6, 0.36), (1.2, 0.0), (0.6, -0.36)];
            Head {
                strokes: (0..4)
                    .map(|i| line(&[corners[i], corners[(i + 1) % 4]]))
                    .collect(),
                fill: (style == Arrowhead::Diamond).then(|| line(&corners)),
                inset: part(1.18),
            }
        }
        // Entity relationship ends: exactly one, and many.
        Arrowhead::One => Head {
            strokes: vec![
                line(&[(0.5, 0.45), (0.5, -0.45)]),
                line(&[(0.8, 0.45), (0.8, -0.45)]),
            ],
            ..Head::default()
        },
        Arrowhead::Many => Head {
            strokes: vec![
                line(&[(1.0, 0.0), (0.5, 0.24), (0.0, 0.5)]),
                line(&[(1.0, 0.0), (0.0, 0.0)]),
                line(&[(1.0, 0.0), (0.5, -0.24), (0.0, -0.5)]),
            ],
            ..Head::default()
        },
        // Reuse the clean cardinality geometry, including the hollow-circle shaft inset.
        Arrowhead::ZeroOrOne
        | Arrowhead::ExactlyOne
        | Arrowhead::ZeroOrMany
        | Arrowhead::OneOrMany => {
            let h = crate::geometry::head_sized(style, &[from, tip], size as f32);
            Head {
                strokes: h.strokes,
                fill: None,
                inset: h.trim,
            }
        }
    }
}

/// Where a line should stop so its head's `inset` is left clear.
pub fn shorten(tip: [f32; 2], from: [f32; 2], inset: f32) -> [f32; 2] {
    let (t, f) = (
        [f64::from(tip[0]), f64::from(tip[1])],
        [f64::from(from[0]), f64::from(from[1])],
    );
    let length = dist(t, f);
    if !length.is_finite() || length <= f64::from(inset) || inset <= 0.0 {
        return tip;
    }
    let p = add(t, scale(unit(sub(f, t)), f64::from(inset)));
    [p[0] as f32, p[1] as f32]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_are_the_strokes_a_person_makes() {
        assert_eq!(outline(Shape::Rect, 100.0, 60.0, 0.0).len(), 4);
        assert_eq!(outline(Shape::Rect, 100.0, 60.0, 12.0).len(), 2);
        assert_eq!(outline(Shape::Diamond, 100.0, 60.0, 0.0).len(), 4);
        assert_eq!(outline(Shape::Ellipse, 100.0, 60.0, 0.0).len(), 1);
        for (shape, radius) in [
            (Shape::Rect, 0.0),
            (Shape::Rect, 14.0),
            (Shape::Diamond, 0.0),
            (Shape::Ellipse, 0.0),
        ] {
            let points: Vec<[f32; 2]> = outline(shape, 100.0, 60.0, radius).concat();
            let x = points.iter().map(|p| p[0]);
            let y = points.iter().map(|p| p[1]);
            assert!(x.clone().fold(f32::MAX, f32::min).abs() < 0.6);
            assert!((x.fold(f32::MIN, f32::max) - 100.0).abs() < 0.6);
            assert!(y.clone().fold(f32::MAX, f32::min).abs() < 0.6);
            assert!((y.fold(f32::MIN, f32::max) - 60.0).abs() < 0.6);
        }
        let zigzag = [
            [0.0, 0.0],
            [10.0, 20.0],
            [20.0, 0.0],
            [30.0, 1.0],
            [40.0, 4.0],
        ];
        let parts = outline(Shape::Polyline(&zigzag), 0.0, 0.0, 0.0);
        assert_eq!(parts.len(), 3);
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let parts = outline(Shape::Polygon(&square), 0.0, 0.0, 0.0);
        assert_eq!(parts.len(), 4);
        assert!(parts.iter().all(|p| p.len() == 2));
        for shape in [Shape::Polygon(&[]), Shape::Polyline(&[[f32::NAN, 1.0]])] {
            assert!(outline(shape, f32::NAN, -5.0, f32::INFINITY).is_empty());
        }
    }

    #[test]
    fn every_arrowhead_points_at_its_tip() {
        for &style in Arrowhead::ALL {
            let head = arrowhead([100.0, 50.0], [0.0, 50.0], style, 14.0);
            if style == Arrowhead::None {
                assert_eq!(head, Head::default());
                continue;
            }
            assert!(!head.strokes.is_empty());
            let points: Vec<[f32; 2]> = head.strokes.concat();
            assert!(points.iter().all(|p| p[0] <= 100.01 && p[0] >= 80.0));
            // Symmetric about the line.
            let y: f32 = points.iter().map(|p| p[1] - 50.0).sum();
            assert!(y.abs() < 4.0, "{style:?} {y}");
        }
        let same = arrowhead([1.0, 1.0], [1.0, 1.0], Arrowhead::Arrow, 10.0);
        assert!(
            same.strokes
                .iter()
                .flatten()
                .flatten()
                .all(|v| v.is_finite())
        );
        assert_eq!(
            arrowhead([f32::NAN, 0.0], [0.0, 0.0], Arrowhead::Dot, 10.0),
            Head::default()
        );
        assert_eq!(shorten([10.0, 0.0], [0.0, 0.0], 4.0), [6.0, 0.0]);
        assert_eq!(shorten([10.0, 0.0], [0.0, 0.0], 40.0), [10.0, 0.0]);
    }
}
