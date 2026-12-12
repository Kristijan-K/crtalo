//! Mixing #rrggbb colours for timeline drawing: thread glows, name leaders and the
//! brightness comparison that picks a name colour. Moved mechanically from
//! timeline.rs (the two halves sat apart in the old file); rgb stays private here.

/// Mixes two #rrggbb colours: `share` of the first, the rest of the second.
pub(super) fn mix(a: &str, b: &str, share: f32) -> String {
    let (x, y) = (rgb(a), rgb(b));
    let [r, g, bl] = [0, 1, 2].map(|k| (x[k] * share + y[k] * (1.0 - share)).round() as u8);
    format!("#{r:02x}{g:02x}{bl:02x}")
}

/// A colour moved toward white by `share`.
pub(super) fn lighten(colour: &str, share: f32) -> String {
    mix("#ffffff", colour, share)
}

/// The red, green and blue of a #rrggbb colour, each from 0 to 255. A malformed colour reads as 0.
fn rgb(colour: &str) -> [f32; 3] {
    [1, 3, 5].map(|i| {
        colour
            .get(i..i + 2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .unwrap_or(0) as f32
    })
}

/// How bright a #rrggbb colour looks, as the eye weighs its channels.
pub(super) fn luma(colour: &str) -> f32 {
    let [r, g, b] = rgb(colour);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
