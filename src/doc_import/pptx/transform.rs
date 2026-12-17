//! Affine transforms for shapes and groups (spec §5.1 item 4).
//!
//! Matrices are `[a, b, c, d, e, f]` with `x' = a·x + c·y + e` and `y' = b·x + d·y + f`
//! (spec §3.1). Coordinates are points, +x right, +y down. Rotation is clockwise on
//! screen, in 1/60,000° units in the file.
//!
//! Composition for a shape inside groups, applied once per node:
//!   unit ← (parent space) · M_group · L_group · M_shape
//! where `M_shape` maps the shape's own box `(0,0)–(w,h)` to its parent space (flip, then
//! rotate about the box centre, then translate by `off`), and `L_group` maps the group's
//! child coordinate space (`chOff`/`chExt`) onto the group box before `M_group` places it.

use roxmltree::Node;

use super::error::PptxError;
use super::xml::{self, NS_A};

pub type Affine = [f64; 6];

pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// EMU per point.
pub const EMU_PER_PT: f64 = 12_700.0;

/// Parsed `a:xfrm`: box in parent space plus rotation and flips.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xfrm {
    /// Offset and extent in points.
    pub off: [f64; 2],
    pub ext: [f64; 2],
    /// Clockwise degrees.
    pub rot_deg: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

/// Group child coordinate space: `chOff` and `chExt`, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChildSpace {
    pub ch_off: [f64; 2],
    pub ch_ext: [f64; 2],
}

pub fn mul(p: Affine, q: Affine) -> Affine {
    [
        p[0] * q[0] + p[2] * q[1],
        p[1] * q[0] + p[3] * q[1],
        p[0] * q[2] + p[2] * q[3],
        p[1] * q[2] + p[3] * q[3],
        p[0] * q[4] + p[2] * q[5] + p[4],
        p[1] * q[4] + p[3] * q[5] + p[5],
    ]
}

pub fn apply(m: Affine, (x, y): (f64, f64)) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

pub fn translate(x: f64, y: f64) -> Affine {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

pub fn scale(sx: f64, sy: f64) -> Affine {
    [sx, 0.0, 0.0, sy, 0.0, 0.0]
}

/// Clockwise rotation on a y-down screen.
pub fn rotate_deg(deg: f64) -> Affine {
    let t = deg.to_radians();
    let (s, c) = t.sin_cos();
    [c, s, -s, c, 0.0, 0.0]
}

/// Maps a shape's own box `(0,0)–(w,h)` into its parent space.
pub fn box_to_parent(x: &Xfrm) -> Affine {
    let (w, h) = (x.ext[0], x.ext[1]);
    let flip = [
        if x.flip_h { -1.0 } else { 1.0 },
        0.0,
        0.0,
        if x.flip_v { -1.0 } else { 1.0 },
        if x.flip_h { w } else { 0.0 },
        if x.flip_v { h } else { 0.0 },
    ];
    let (cx, cy) = (w / 2.0, h / 2.0);
    let about_centre = mul(translate(cx, cy), mul(rotate_deg(x.rot_deg), translate(-cx, -cy)));
    mul(translate(x.off[0], x.off[1]), mul(about_centre, flip))
}

/// Maps a group's child coordinate space onto the group's box (before the group's own `M`).
/// A zero or negative `chExt` is a singular mapping and is rejected, never divided by.
pub fn child_to_group_box(group_ext: [f64; 2], space: &ChildSpace) -> Result<Affine, PptxError> {
    if space.ch_ext[0] <= 0.0 || space.ch_ext[1] <= 0.0 {
        return Err(PptxError::new("singular_group_mapping", "chExt must be positive"));
    }
    let sx = group_ext[0] / space.ch_ext[0];
    let sy = group_ext[1] / space.ch_ext[1];
    Ok(mul(scale(sx, sy), translate(-space.ch_off[0], -space.ch_off[1])))
}

/// Reads `off`, `ext`, `rot`, `flipH`, `flipV` from an `a:xfrm` element.
pub fn parse_xfrm(node: Node<'_, '_>) -> Result<Xfrm, PptxError> {
    let pair = |tag: &'static str, a: &str, b: &str| -> Result<[f64; 2], PptxError> {
        let Some(el) = xml::child(node, NS_A, tag) else {
            return Ok([0.0, 0.0]);
        };
        let x = xml::int_attr(el, a)?.unwrap_or(0);
        let y = xml::int_attr(el, b)?.unwrap_or(0);
        Ok([emu(x), emu(y)])
    };
    let off = pair("off", "x", "y")?;
    let ext = pair("ext", "cx", "cy")?;
    if ext[0] < 0.0 || ext[1] < 0.0 {
        return Err(PptxError::new("malformed_attribute", "negative extent"));
    }
    let rot = xml::int_attr(node, "rot")?.unwrap_or(0);
    Ok(Xfrm {
        off,
        ext,
        rot_deg: rot as f64 / 60_000.0,
        flip_h: flag(node, "flipH"),
        flip_v: flag(node, "flipV"),
    })
}

/// Reads `chOff` and `chExt` from a group's `a:xfrm`.
pub fn parse_child_space(node: Node<'_, '_>) -> Result<ChildSpace, PptxError> {
    let pair = |tag: &'static str| -> Result<[f64; 2], PptxError> {
        let el = xml::child(node, NS_A, tag)
            .ok_or_else(|| PptxError::new("malformed_part", format!("group missing {tag}")))?;
        let (a, b) = if tag == "chOff" { ("x", "y") } else { ("cx", "cy") };
        Ok([
            emu(xml::int_attr(el, a)?.unwrap_or(0)),
            emu(xml::int_attr(el, b)?.unwrap_or(0)),
        ])
    };
    Ok(ChildSpace { ch_off: pair("chOff")?, ch_ext: pair("chExt")? })
}

/// Converts EMU to points. Inputs come from parsed attributes; magnitudes are bounded by the
/// slide-size validation, so the conversion stays well inside f64's exact range.
#[allow(clippy::cast_precision_loss)]
fn emu(v: i64) -> f64 {
    v as f64 / EMU_PER_PT
}

fn flag(node: Node<'_, '_>, name: &str) -> bool {
    matches!(xml::attr(node, name), Some("1" | "true"))
}
