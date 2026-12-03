//! Colour names, and whether a drawing uses the colours a request asked for.

const NAMED: &[(&str, &str)] = &[
    ("black", "#000000"),
    ("white", "#ffffff"),
    ("red", "#e03131"),
    ("crimson", "#dc143c"),
    ("maroon", "#800000"),
    ("orange", "#f08c00"),
    ("darkorange", "#ff8c00"),
    ("coral", "#ff7f50"),
    ("gold", "#ffd700"),
    ("yellow", "#ffd43b"),
    ("khaki", "#f0e68c"),
    ("cream", "#fff5dc"),
    ("beige", "#f5f5dc"),
    ("tan", "#d2b48c"),
    ("brown", "#8b5a2b"),
    ("darkbrown", "#4a2c17"),
    ("chocolate", "#d2691e"),
    ("sienna", "#a0522d"),
    ("olive", "#808000"),
    ("lime", "#82c91e"),
    ("green", "#2f9e44"),
    ("darkgreen", "#1b5e20"),
    ("lightgreen", "#8ce99a"),
    ("forestgreen", "#228b22"),
    ("teal", "#0c8599"),
    ("turquoise", "#40e0d0"),
    ("cyan", "#22b8cf"),
    ("aqua", "#22b8cf"),
    ("skyblue", "#74c0fc"),
    ("lightblue", "#a5d8ff"),
    ("blue", "#1971c2"),
    ("darkblue", "#0b2f6b"),
    ("navy", "#1a237e"),
    ("indigo", "#4b0082"),
    ("purple", "#9c36b5"),
    ("violet", "#7048e8"),
    ("magenta", "#e64980"),
    ("pink", "#f783ac"),
    ("salmon", "#fa8072"),
    ("lavender", "#d0bfff"),
    ("gray", "#868e96"),
    ("grey", "#868e96"),
    ("lightgray", "#ced4da"),
    ("lightgrey", "#ced4da"),
    ("darkgray", "#495057"),
    ("darkgrey", "#495057"),
    ("silver", "#c0c0c0"),
];

/// Normalises a colour a model might write. None when it is not a colour.
pub fn parse(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    match text.as_str() {
        "auto" | "currentcolor" => return Some("auto".into()),
        "transparent" | "none" => return Some("transparent".into()),
        _ => {}
    }
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return match hex.len() {
            3 | 4 => Some(format!(
                "#{}",
                hex.chars().flat_map(|c| [c, c]).collect::<String>()
            )),
            6 | 8 => Some(text),
            _ => None,
        };
    }
    if let Some(inner) = text
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<u8> = inner
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
        return (parts.len() == 3 && inner.split(',').count() == 3)
            .then(|| format!("#{:02x}{:02x}{:02x}", parts[0], parts[1], parts[2]));
    }
    let name: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .collect();
    NAMED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, hex)| (*hex).to_owned())
}

/// Hue in degrees, saturation and lightness from 0 to 1.
fn hsl(colour: &str) -> Option<[f32; 3]> {
    let hex = colour.strip_prefix('#')?;
    if hex.len() < 6 || !hex.is_ascii() {
        return None;
    }
    let part = |i: usize| {
        u8::from_str_radix(&hex[i..i + 2], 16)
            .ok()
            .map(|v| f32::from(v) / 255.0)
    };
    let (r, g, b) = (part(0)?, part(2)?, part(4)?);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d < 0.004 {
        return Some([0.0, 0.0, l]);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(0.001);
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    Some([h, s.min(1.0), l])
}

/// The words for a colour family and whether a colour belongs to it.
type Family = (&'static str, &'static [&'static str], fn([f32; 3]) -> bool);
const FAMILIES: &[Family] = &[
    (
        "red",
        &["red", "crimson", "scarlet", "maroon"],
        |[h, s, l]| (h < 18.0 || h > 338.0) && s > 0.3 && l < 0.75,
    ),
    ("orange", &["orange", "ginger", "amber"], |[h, s, l]| {
        (12.0..45.0).contains(&h) && s > 0.45 && l > 0.38
    }),
    ("yellow", &["yellow", "gold", "golden"], |[h, s, _]| {
        (38.0..70.0).contains(&h) && s > 0.4
    }),
    ("green", &["green", "olive", "lime"], |[h, s, _]| {
        (65.0..170.0).contains(&h) && s > 0.15
    }),
    (
        "teal",
        &["teal", "turquoise", "cyan", "aqua"],
        |[h, s, _]| (160.0..205.0).contains(&h) && s > 0.2,
    ),
    ("blue", &["blue", "navy", "azure"], |[h, s, _]| {
        (190.0..262.0).contains(&h) && s > 0.2
    }),
    (
        "purple",
        &["purple", "violet", "lilac", "lavender", "indigo"],
        |[h, s, _]| (245.0..320.0).contains(&h) && s > 0.15,
    ),
    ("pink", &["pink", "magenta", "rose"], |[h, s, l]| {
        (h > 295.0 || h < 15.0) && s > 0.3 && l > 0.5
    }),
    (
        "brown",
        &["brown", "chestnut", "chocolate", "tan", "beige"],
        |[h, s, l]| h < 50.0 && s > 0.1 && l < 0.55,
    ),
    ("black", &["black"], |[_, s, l]| {
        l < 0.2 || (l < 0.28 && s < 0.25)
    }),
    ("white", &["white", "cream"], |[_, _, l]| l > 0.85),
    ("grey", &["grey", "gray", "silver"], |[_, s, l]| {
        s < 0.2 && (0.15..0.92).contains(&l)
    }),
];

/// Colour families named in a request, in reading order.
pub fn asked(brief: &str) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    for word in brief.to_lowercase().split(|c: char| !c.is_alphabetic()) {
        // "reddish", "greens" and "orangey" still name the colour.
        let hit = FAMILIES.iter().find(|(_, words, _)| {
            words.iter().any(|w| {
                word == *w
                    || word
                        .strip_prefix(w)
                        .is_some_and(|rest| matches!(rest, "s" | "ish" | "y"))
                    || (*w == "red" && word == "reddish")
            })
        });
        if let Some((name, _, _)) = hit
            && !found.contains(name)
        {
            found.push(name);
        }
    }
    found
}

pub fn belongs(colour: &str, family: &str) -> bool {
    let Some(hsl) = hsl(colour) else {
        // Theme-dependent default ink is not an explicitly requested colour.
        return false;
    };
    FAMILIES
        .iter()
        .any(|(name, _, test)| *name == family && test(hsl))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_normalised_or_refused() {
        assert_eq!(parse("#F80").unwrap(), "#ff8800");
        assert_eq!(parse("Dark-Brown").unwrap(), "#4a2c17");
        assert_eq!(parse("rgb(255, 0, 16)").unwrap(), "#ff0010");
        assert_eq!(parse("none").unwrap(), "transparent");
        for bad in [
            "",
            "#12",
            "#gggggg",
            "rgb(1,2)",
            "rgb(1,2,900)",
            "orangutan",
            "url(x)",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        for (_, hex) in NAMED {
            assert!(crate::scene::valid_color(hex));
        }
    }

    #[test]
    fn requests_name_colours_and_drawings_are_checked_against_them() {
        assert_eq!(
            asked("a reddish fox with orange fur and dark brown socks"),
            ["red", "orange", "brown"]
        );
        assert!(asked("a greenhouse on a whiteboard").is_empty());
        assert!(belongs("#e8833a", "orange") && !belongs("#e8833a", "blue"));
        assert!(belongs("#4a2c17", "brown") && !belongs("#4a2c17", "orange"));
        assert!(!belongs("#5541bf", "orange") && belongs("#5541bf", "purple"));
        assert!(belongs("#000000", "black") && belongs("#ffffff", "white"));
        assert!(!belongs("transparent", "white") && !belongs("#é12345", "red"));
    }
}
