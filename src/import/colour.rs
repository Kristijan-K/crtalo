//! Colours: CSS parsing and the palette imported shapes use.

/// Stroke and fill of one kind of node. Role fills are translucent tints so they composite to
/// soft pastels on light paper and rich dark tints on dark paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub stroke: &'static str,
    pub fill: &'static str,
}

/// Text on any swatch.
pub const INK: &str = "#20243a";
pub const BLUE: Swatch = Swatch {
    stroke: "#2f6fd6",
    fill: "#2f6fd628",
};
pub const ORANGE: Swatch = Swatch {
    stroke: "#cc7620",
    fill: "#cc762028",
};
pub const GREEN: Swatch = Swatch {
    stroke: "#2f9e57",
    fill: "#2f9e5728",
};
pub const PURPLE: Swatch = Swatch {
    stroke: "#6a4fd0",
    fill: "#6a4fd028",
};
pub const PINK: Swatch = Swatch {
    stroke: "#d6336c",
    fill: "#d6336c28",
};
pub const TEAL: Swatch = Swatch {
    stroke: "#0f8b8d",
    fill: "#0f8b8d28",
};
pub const YELLOW: Swatch = Swatch {
    stroke: "#b37f00",
    fill: "#b37f0028",
};
pub const GREY: Swatch = Swatch {
    stroke: "#6b7280",
    fill: "#6b728028",
};
pub const RED: Swatch = Swatch {
    stroke: "#d64545",
    fill: "#d6454528",
};
/// Sticky notes: opaque warm yellow so dark ink always reads on them.
pub const STICKY: Swatch = Swatch {
    stroke: "#b37f00",
    fill: "#ffe99a",
};
/// Subgraph boxes and frames: translucent, so they sit on either paper.
pub const CLUSTER: Swatch = Swatch {
    stroke: "#8a93b2",
    fill: "#8a93b21c",
};

/// A CSS colour as `#rrggbb` or `#rrggbbaa`, `transparent` for none. `None` when unknown.
pub fn css(text: &str) -> Option<String> {
    let [r, g, b, a] = rgba(text)?;
    if a == 0 {
        return Some("transparent".into());
    }
    Some(if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    })
}

/// Multiplies a colour's alpha.
pub fn fade(colour: &str, opacity: f32) -> String {
    if opacity >= 0.999 {
        return colour.to_owned();
    }
    let Some([r, g, b, a]) = rgba(colour) else {
        return colour.to_owned();
    };
    let a = (f32::from(a) * opacity.clamp(0.0, 1.0)).round() as u8;
    if a == 0 {
        "transparent".into()
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

pub fn rgba(text: &str) -> Option<[u8; 4]> {
    let t = text.trim().trim_end_matches(';').trim();
    let t = t.strip_suffix("!important").unwrap_or(t).trim();
    if let Some(hex) = t.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).map(|d| d * 17);
        let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16);
        return match hex.len() {
            3 => Some([digit(0).ok()?, digit(1).ok()?, digit(2).ok()?, 255]),
            4 => Some([
                digit(0).ok()?,
                digit(1).ok()?,
                digit(2).ok()?,
                digit(3).ok()?,
            ]),
            6 => Some([pair(0).ok()?, pair(2).ok()?, pair(4).ok()?, 255]),
            8 => Some([pair(0).ok()?, pair(2).ok()?, pair(4).ok()?, pair(6).ok()?]),
            _ => None,
        };
    }
    let lower = t.to_ascii_lowercase();
    if matches!(lower.as_str(), "none" | "transparent") {
        return Some([0, 0, 0, 0]);
    }
    if let Some(open) = lower.find('(') {
        let name = lower[..open].trim();
        let inner = lower[open + 1..].trim_end().strip_suffix(')')?;
        let parts: Vec<&str> = inner
            .split([',', '/', ' '])
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() < 3 {
            return None;
        }
        let number = |p: &str| {
            p.trim_end_matches("deg")
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
        };
        let alpha = match parts.get(3) {
            None => 1.0,
            Some(p) => match p.strip_suffix('%') {
                Some(p) => number(p)? / 100.0,
                None => number(p)?,
            },
        };
        let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
        let rgb = match name {
            "rgb" | "rgba" => {
                let channel = |p: &str| match p.strip_suffix('%') {
                    Some(p) => number(p).map(|v| v * 2.55),
                    None => number(p),
                };
                [channel(parts[0])?, channel(parts[1])?, channel(parts[2])?]
            }
            "hsl" | "hsla" => {
                let percent = |p: &str| p.strip_suffix('%').and_then(number).map(|v| v / 100.0);
                hsl(number(parts[0])?, percent(parts[1])?, percent(parts[2])?)
            }
            _ => return None,
        };
        return Some([
            byte(rgb[0]),
            byte(rgb[1]),
            byte(rgb[2]),
            byte(alpha * 255.0),
        ]);
    }
    let i = NAMED
        .binary_search_by(|(n, _)| (*n).cmp(lower.as_str()))
        .ok()?;
    let v = NAMED[i].1;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255])
}

fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let [r, g, b] = match h as u32 {
        0 => [c, x, 0.0],
        1 => [x, c, 0.0],
        2 => [0.0, c, x],
        3 => [0.0, x, c],
        4 => [x, 0.0, c],
        _ => [c, 0.0, x],
    };
    let m = l - c / 2.0;
    [(r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0]
}

/// Relative lightness, 0 to 1, of a colour over white.
pub fn lightness(colour: &str) -> Option<f32> {
    let [r, g, b, a] = rgba(colour)?;
    let a = f32::from(a) / 255.0;
    let over = |c: u8| (f32::from(c) * a + 255.0 * (1.0 - a)) / 255.0;
    Some(0.2126 * over(r) + 0.7152 * over(g) + 0.0722 * over(b))
}

/// Text that reads on a fill.
pub fn ink_on(fill: &str) -> &'static str {
    match (fill, lightness(fill)) {
        ("transparent" | "auto", _) | (_, None) => "auto",
        (_, Some(l)) if l > 0.5 => INK,
        _ => "#ffffff",
    }
}

/// Whether a colour is close enough to black that it was probably just "the ink".
pub fn is_ink(colour: &str) -> bool {
    rgba(colour).is_some_and(|[r, g, b, a]| a == 255 && r < 0x2a && g < 0x2a && b < 0x2a)
}

const NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("grey", 0x808080),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_colours_parse() {
        for (text, want) in [
            ("#abc", "#aabbcc"),
            ("#AABBCC80", "#aabbcc80"),
            ("rebeccapurple", "#663399"),
            ("rgb(255, 0,128)", "#ff0080"),
            ("rgba(0 0 0 / 50%)", "#00000080"),
            ("hsl(120, 100%, 50%)", "#00ff00"),
            ("none", "transparent"),
            ("white", "#ffffff"),
        ] {
            assert_eq!(css(text).as_deref(), Some(want), "{text}");
        }
        for bad in [
            "", "#", "#12", "#ggg", "rgb(", "rgb(1,2)", "nonsense", "url(#a)", "#日本",
        ] {
            assert_eq!(css(bad), None, "{bad}");
        }
    }

    #[test]
    fn names_are_sorted_for_binary_search() {
        assert!(NAMED.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn palette_text_contrasts() {
        for s in [BLUE, ORANGE, GREEN, PURPLE, PINK, TEAL, YELLOW, GREY, RED] {
            assert_eq!(ink_on(s.fill), INK);
            assert!(lightness(s.stroke).unwrap() < 0.62, "{}", s.stroke);
        }
        assert_eq!(ink_on("#101020"), "#ffffff");
        assert_eq!(ink_on("transparent"), "auto");
    }
}
