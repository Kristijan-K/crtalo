//! SVG path data. Hand written rather than kurbo's parser, which is documented as unsuitable for
//! untrusted input: it ignores trailing garbage and its arc conversion can be made to run away.
use super::fit::P;
use kurbo::{Arc, Point, SvgArc, Vec2};

/// Longest accepted path data, as in the document format.
pub const MAX_DATA: usize = 200_000;
const MAX_CURVES: usize = 20_000;
const MAX_SUBPATHS: usize = 2_000;
const MAX_FLAT: usize = 200_000;
/// Largest accepted coordinate, as in the document format with room for relative commands.
const LIMIT: f64 = 1e7;

/// One flattened subpath.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subpath {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
}

/// A cubic by its control points, starting where the previous one ended.
pub type Cubic = [P; 4];

#[derive(Clone, Debug, Default)]
pub struct Curves {
    pub cubics: Vec<Cubic>,
    pub start: P,
    pub closed: bool,
}

/// Flattens SVG path data to polylines that stay within `tolerance` of the curves.
pub fn flatten(d: &str, tolerance: f32) -> Result<Vec<Subpath>, String> {
    let tolerance = if tolerance.is_finite() {
        f64::from(tolerance).max(0.005)
    } else {
        0.1
    };
    let subpaths = subpaths(d)?;
    let total: usize = subpaths.iter().map(|s| s.cubics.len()).sum();
    let most = (MAX_FLAT / total.max(1)).max(1);
    Ok(subpaths
        .iter()
        .map(|s| {
            let mut points = vec![out(s.start)];
            for c in &s.cubics {
                let n = divisions(c, tolerance).min(most);
                points.extend((1..=n).map(|i| out(point(c, i as f64 / n as f64))));
            }
            if s.closed && points.len() > 2 && points.first() == points.last() {
                points.pop();
            }
            Subpath {
                points,
                closed: s.closed,
            }
        })
        .collect())
}

fn out(p: P) -> [f32; 2] {
    [p[0] as f32, p[1] as f32]
}

pub fn point(c: &Cubic, t: f64) -> P {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    [
        w[0] * c[0][0] + w[1] * c[1][0] + w[2] * c[2][0] + w[3] * c[3][0],
        w[0] * c[0][1] + w[1] * c[1][1] + w[2] * c[2][1] + w[3] * c[3][1],
    ]
}

/// Straight pieces needed to stay within `tolerance` (Wang's bound).
pub fn divisions(c: &Cubic, tolerance: f64) -> usize {
    let bend = |a: P, b: P, c: P| (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1]);
    let m = bend(c[0], c[1], c[2]).max(bend(c[1], c[2], c[3]));
    ((0.75 * m / tolerance).sqrt().ceil() as usize).clamp(1, 512)
}

/// Parses path data into cubics, one entry per subpath that draws something.
pub fn subpaths(d: &str) -> Result<Vec<Curves>, String> {
    if d.len() > MAX_DATA {
        return Err(format!("path data is longer than {MAX_DATA} bytes"));
    }
    let mut parser = Parser {
        data: d.as_bytes(),
        at: 0,
    };
    let mut done: Vec<Curves> = Vec::new();
    let mut current: Option<Curves> = None;
    let (mut pen, mut start): (P, P) = ([0.0; 2], [0.0; 2]);
    // The previous control point, for S and T.
    let mut cubic_control: Option<P> = None;
    let mut quad_control: Option<P> = None;
    let mut command = 0u8;
    let mut curves = 0usize;
    let mut first = true;
    loop {
        parser.space();
        let Some(byte) = parser.peek() else { break };
        if byte.is_ascii_alphabetic() {
            command = byte;
            parser.at += 1;
        } else if command == 0 || matches!(command, b'z' | b'Z') {
            return Err(format!("expected a path command at byte {}", parser.at));
        } else if command == b'M' {
            command = b'L';
        } else if command == b'm' {
            command = b'l';
        }
        if first && !matches!(command, b'm' | b'M') {
            return Err("path data must start with M".into());
        }
        first = false;
        let relative = command.is_ascii_lowercase();
        let base = if relative { pen } else { [0.0; 2] };
        let kind = command.to_ascii_uppercase();
        if !matches!(kind, b'M' | b'Z') && current.is_none() {
            current = Some(Curves {
                start: pen,
                ..Curves::default()
            });
            start = pen;
        }
        let mut add = |cubic: Cubic| -> Result<(), String> {
            curves += 1;
            if curves > MAX_CURVES {
                return Err(format!("path data has more than {MAX_CURVES} segments"));
            }
            if let Some(c) = current.as_mut() {
                c.cubics.push(cubic);
            }
            Ok(())
        };
        let (mut next_cubic, mut next_quad) = (None, None);
        match kind {
            b'M' => {
                let p = parser.pair(base)?;
                if let Some(c) = current.take() {
                    done.push(c);
                }
                if done.len() >= MAX_SUBPATHS {
                    return Err(format!("path data has more than {MAX_SUBPATHS} subpaths"));
                }
                current = Some(Curves {
                    start: p,
                    ..Curves::default()
                });
                (pen, start) = (p, p);
            }
            b'L' | b'H' | b'V' => {
                let p = match kind {
                    b'L' => parser.pair(base)?,
                    b'H' => [parser.number(base[0])?, pen[1]],
                    _ => [pen[0], parser.number(base[1])?],
                };
                add(line(pen, p))?;
                pen = p;
            }
            b'C' | b'S' => {
                let a = if kind == b'C' {
                    parser.pair(base)?
                } else {
                    cubic_control.map_or(pen, |c| mirror(c, pen))
                };
                let b = parser.pair(base)?;
                let p = parser.pair(base)?;
                add([pen, a, b, p])?;
                next_cubic = Some(b);
                pen = p;
            }
            b'Q' | b'T' => {
                let q = if kind == b'Q' {
                    parser.pair(base)?
                } else {
                    quad_control.map_or(pen, |c| mirror(c, pen))
                };
                let p = parser.pair(base)?;
                add([pen, mix(pen, q, 2.0 / 3.0), mix(p, q, 2.0 / 3.0), p])?;
                next_quad = Some(q);
                pen = p;
            }
            b'A' => {
                let radii = [parser.number(0.0)?.abs(), parser.number(0.0)?.abs()];
                let rotation = parser.number(0.0)?;
                let large = parser.flag()?;
                let sweep = parser.flag()?;
                let p = parser.pair(base)?;
                for cubic in arc(pen, p, radii, rotation, large, sweep) {
                    add(cubic)?;
                }
                pen = p;
            }
            b'Z' => {
                if let Some(mut c) = current.take() {
                    if pen != start {
                        c.cubics.push(line(pen, start));
                    }
                    c.closed = !c.cubics.is_empty();
                    done.push(c);
                }
                pen = start;
            }
            other => {
                return Err(format!(
                    "unknown path command '{}' at byte {}",
                    char::from(other).escape_default(),
                    parser.at - 1
                ));
            }
        }
        (cubic_control, quad_control) = (next_cubic, next_quad);
    }
    if let Some(c) = current {
        done.push(c);
    }
    if done.iter().any(|c| !c.cubics.is_empty()) {
        // A lone move draws nothing.
        done.retain(|c| !c.cubics.is_empty());
    }
    if done.is_empty() {
        return Err("path data is empty".into());
    }
    Ok(done)
}

fn line(a: P, b: P) -> Cubic {
    [a, mix(a, b, 1.0 / 3.0), mix(a, b, 2.0 / 3.0), b]
}

fn mix(a: P, b: P, k: f64) -> P {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
}

fn mirror(c: P, around: P) -> P {
    [2.0 * around[0] - c[0], 2.0 * around[1] - c[1]]
}

fn arc(from: P, to: P, radii: P, rotation: f64, large: bool, sweep: bool) -> Vec<Cubic> {
    let gap = (to[0] - from[0]).hypot(to[1] - from[1]);
    if gap < 1e-6 {
        return Vec::new();
    }
    if radii[0] < 1e-4 || radii[1] < 1e-4 {
        return vec![line(from, to)];
    }
    let arc = Arc::from_svg_arc(&SvgArc {
        from: Point::new(from[0], from[1]),
        to: Point::new(to[0], to[1]),
        radii: Vec2::new(radii[0], radii[1]),
        x_rotation: rotation.to_radians(),
        large_arc: large,
        sweep,
    });
    let Some(arc) = arc else {
        return vec![line(from, to)];
    };
    let mut cubics = Vec::new();
    let mut pen = from;
    // Coordinates are bounded, so this is at most a few dozen pieces.
    arc.to_cubic_beziers(0.02, |a, b, p| {
        cubics.push([pen, [a.x, a.y], [b.x, b.y], [p.x, p.y]]);
        pen = [p.x, p.y];
    });
    if let Some(last) = cubics.last_mut() {
        last[3] = to;
    }
    if cubics.iter().flatten().flatten().all(|n| n.is_finite()) {
        cubics
    } else {
        vec![line(from, to)]
    }
}

struct Parser<'a> {
    data: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.data.get(self.at).copied()
    }

    /// Skips white space and at most one comma.
    fn space(&mut self) {
        let mut comma = false;
        while let Some(b) = self.peek() {
            if b == b',' && !comma {
                comma = true;
            } else if !b.is_ascii_whitespace() {
                break;
            }
            self.at += 1;
        }
    }

    fn pair(&mut self, base: P) -> Result<P, String> {
        Ok([self.number(base[0])?, self.number(base[1])?])
    }

    fn number(&mut self, base: f64) -> Result<f64, String> {
        self.space();
        let from = self.at;
        if matches!(self.peek(), Some(b'-' | b'+')) {
            self.at += 1;
        }
        let (mut dot, mut digits) = (false, false);
        while let Some(b) = self.peek() {
            match b {
                b'0'..=b'9' => digits = true,
                b'.' if !dot => dot = true,
                _ => break,
            }
            self.at += 1;
        }
        if digits && matches!(self.peek(), Some(b'e' | b'E')) {
            let mark = self.at;
            self.at += 1;
            if matches!(self.peek(), Some(b'-' | b'+')) {
                self.at += 1;
            }
            let exponent = self.at;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.at += 1;
            }
            if self.at == exponent {
                self.at = mark;
            }
        }
        let value = std::str::from_utf8(&self.data[from..self.at])
            .ok()
            .filter(|_| digits)
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or_else(|| format!("expected a number at byte {from}"))?
            + base;
        if value.is_finite() && value.abs() <= LIMIT {
            Ok(value)
        } else {
            Err(format!("number out of range at byte {from}"))
        }
    }

    fn flag(&mut self) -> Result<bool, String> {
        self.space();
        let flag = match self.peek() {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return Err(format!("expected 0 or 1 at byte {}", self.at)),
        };
        self.at += 1;
        Ok(flag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_parses() {
        let paths = flatten(
            "M0 0 l10 0 h5 v5 H0 V10 c0 5 5 5 5 0 s5 -5 5 0 q5 5 10 0 t10 0 a5 5 0 0110 0 A5 5 30 1 0 0 0 z m5 5 10 10",
            0.1,
        )
        .unwrap();
        assert_eq!(paths.len(), 2);
        assert!(paths[0].closed && !paths[1].closed);
        assert_eq!(paths[1].points, [[5.0, 5.0], [15.0, 15.0]]);
    }

    #[test]
    fn a_circle_of_arcs_stays_on_the_circle() {
        let path = flatten("M100 50A50 50 0 1 1 0 50A50 50 0 1 1 100 50Z", 0.05).unwrap();
        assert!(path[0].closed);
        assert!(path[0].points.len() < 400);
        for p in &path[0].points {
            let r = (p[0] - 50.0).hypot(p[1] - 50.0);
            assert!((r - 50.0).abs() < 0.1, "{r}");
        }
    }

    #[test]
    fn bad_data_is_an_error_and_never_a_panic() {
        for d in [
            "",
            "L1 1",
            "M",
            "M1",
            "M1 2 L",
            "M1 2 3",
            "M1 2 X",
            "M1 2 é",
            "M 1e999 0",
            "M0 0 A1 1 0 2 0 5 5",
            "M1 1 z 5",
            "M--1 2",
            "M1e 2",
            "M0 0 L1e7 0 l1e7 0",
        ] {
            assert!(flatten(d, 0.1).is_err(), "{d}");
        }
        let arcs = flatten(
            "M0 0 A1e7 1e7 12 0 1 1e6 1e-7 A 1e-9 5 0 0 0 5 5 a0 0 0 0 0 1e-9 0",
            0.1,
        );
        assert!(arcs.unwrap().iter().all(|s| s.points.len() < 20_000));
        let huge = format!("M0 0{}", "l1 1".repeat(30_000));
        assert!(flatten(&huge, 0.1).is_err());
        let curly = format!("M0 0{}", "c900000 0 0 900000 0 0".repeat(5_000));
        let points: usize = flatten(&curly, 0.0)
            .unwrap()
            .iter()
            .map(|s| s.points.len())
            .sum();
        assert!(points <= MAX_FLAT + 1);
        assert!(flatten(&"M0 0 ".repeat(5_000), 0.1).is_err());
        assert!(flatten(&"z".repeat(MAX_DATA + 1), 0.1).is_err());
    }
}
