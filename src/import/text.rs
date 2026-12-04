//! Text measuring, wrapping and cleaning. Estimates only: the renderer owns the real fonts, so
//! widths here run slightly wide and boxes always fit.

/// The renderer's default label size.
pub const BODY: f32 = 14.0;
/// Edge labels and captions.
pub const SMALL: f32 = 12.0;
/// Height of a line, as a multiple of the font size.
pub const LEADING: f32 = 1.35;

fn em(c: char) -> f32 {
    match c {
        'i' | 'l' | 'j' | '|' | '!' | '\'' | '.' | ',' | ':' | ';' => 0.3,
        ' ' | 'f' | 'r' | 't' | 'I' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\x60' | '/'
        | '\\' | '-' => 0.4,
        'm' | 'w' | 'M' | 'W' | '@' | '%' | '&' => 0.92,
        '0'..='9' => 0.62,
        'A'..='Z' => 0.7,
        c if c.is_ascii() => 0.58,
        c if is_wide(c) => 1.1,
        c if c.is_control() => 0.0,
        _ => 0.64,
    }
}

fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x115f | 0x2e80..=0x9fff | 0xac00..=0xd7a3 | 0xf900..=0xfaff
        | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x1f000..=0x1faff | 0x20000..=0x3fffd)
}

/// The estimated width of one line.
pub fn width(text: &str, size: f32) -> f32 {
    text.chars().map(em).sum::<f32>() * size
}

/// The columns a line takes in a monospace font.
pub fn columns(line: &str) -> usize {
    let mut at = 0;
    for c in line.chars() {
        at += match c {
            '\t' => 4 - at % 4,
            c if is_wide(c) => 2,
            c if c.is_control() => 0,
            _ => 1,
        };
    }
    at
}

/// Splits into lines no wider than `max`, breaking inside a word only when it cannot fit.
pub fn wrap(text: &str, size: f32, max: f32) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut current = String::new();
        let mut used = 0.0;
        for word in line.split_whitespace() {
            let mut word = word;
            let mut w = width(word, size);
            let space = if current.is_empty() {
                0.0
            } else {
                width(" ", size)
            };
            if used + space + w > max && !current.is_empty() {
                out.push(std::mem::take(&mut current));
                used = 0.0;
            }
            while w > max {
                let mut take = 0;
                let mut taken_width = 0.0;
                let mut sum = 0.0;
                for (i, c) in word.char_indices() {
                    sum += em(c) * size;
                    if sum > max && i > 0 {
                        break;
                    }
                    take = i + c.len_utf8();
                    taken_width = sum;
                }
                out.push(word[..take].to_owned());
                word = &word[take..];
                // Subtract what was just taken instead of re-measuring the whole remaining
                // word: re-measuring is what made a single huge unbroken token quadratic.
                w -= taken_width;
                if word.is_empty() {
                    break;
                }
            }
            if word.is_empty() {
                continue;
            }
            if !current.is_empty() {
                current.push(' ');
                used += width(" ", size);
            }
            current.push_str(word);
            used += w;
        }
        out.push(current);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// The size of text wrapped at `max`.
pub fn block(text: &str, size: f32, max: f32) -> [f32; 2] {
    let lines = wrap(text, size, max);
    let w = lines.iter().map(|l| width(l, size)).fold(0.0, f32::max);
    [w, lines.len() as f32 * size * LEADING]
}

/// The wrap width that gives a label of this length a pleasant shape.
pub fn comfortable(text: &str, size: f32) -> f32 {
    let longest = text.lines().map(|l| width(l, size)).fold(0.0, f32::max);
    if longest <= 190.0 {
        190.0
    } else {
        // About four times as wide as tall once wrapped.
        (longest * size * LEADING * 5.0).sqrt().clamp(190.0, 320.0)
    }
}

/// Cuts text to a number of bytes on a character boundary, with an ellipsis when something was lost.
pub fn clip(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }
    let mut end = bytes.saturating_sub(3);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The longest prefix of at most `bytes` bytes.
pub fn head(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Turns label markup into plain text: `<br>` becomes a new line, other tags and Markdown
/// emphasis go, entities are decoded.
pub fn plain(text: &str) -> String {
    let text = text.trim();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some(end) = rest.find('>')
        {
            let tag = rest[1..end].trim_matches('/').trim_end();
            let name: String = tag
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            let name = name.to_ascii_lowercase();
            let known = matches!(
                name.as_str(),
                "br" | "b"
                    | "i"
                    | "u"
                    | "em"
                    | "strong"
                    | "span"
                    | "div"
                    | "p"
                    | "code"
                    | "small"
                    | "sub"
                    | "sup"
                    | "font"
                    | "center"
                    | "a"
                    | "s"
                    | "img"
                    | "hr"
                    | "big"
                    | "li"
                    | "ul"
            );
            if known {
                let breaks = matches!(name.as_str(), "br" | "hr")
                    || (rest[1..].starts_with('/') && matches!(name.as_str(), "p" | "div" | "li"));
                if breaks && !out.is_empty() {
                    out.push('\n');
                }
                rest = &rest[end + 1..];
                continue;
            }
        }
        if c == '&'
            && let Some((decoded, used)) = entity(rest)
        {
            out.push(decoded);
            rest = &rest[used..];
            continue;
        }
        if c == '#'
            && let Some((decoded, used)) = mermaid_entity(rest)
        {
            out.push(decoded);
            rest = &rest[used..];
            continue;
        }
        if c == '\\' && rest[1..].starts_with('n') {
            out.push('\n');
            rest = &rest[2..];
            continue;
        }
        if c == '\x60' {
            rest = &rest[1..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    let out = out.replace("**", "");
    let lines: Vec<String> = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    lines.join("\n").trim_matches('\n').to_owned()
}

/// One pair of quotes around the whole text is removed.
pub fn unquote(text: &str) -> &str {
    let t = text.trim();
    for q in ['"', '\'', '\x60'] {
        if t.len() >= 2 && t.starts_with(q) && t.ends_with(q) {
            return t[1..t.len() - 1].trim();
        }
    }
    t
}

pub fn entity(rest: &str) -> Option<(char, usize)> {
    let end = rest.bytes().take(12).position(|b| b == b';')?;
    let name = &rest[1..end];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "copy" => '©',
        "reg" => '®',
        "euro" => '€',
        "rarr" => '→',
        "larr" => '←',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        "deg" => '°',
        _ => {
            let digits = name.strip_prefix('#')?;
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            char::from_u32(code).filter(|c| !c.is_control() || *c == '\n')?
        }
    };
    Some((c, end + 1))
}

/// Mermaid writes entities as `#quot;` and `#35;`.
fn mermaid_entity(rest: &str) -> Option<(char, usize)> {
    let end = rest.bytes().take(8).position(|b| b == b';')?;
    let name = &rest[1..end];
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if name.bytes().all(|b| b.is_ascii_digit()) {
        let c = char::from_u32(name.parse().ok()?).filter(|c| !c.is_control())?;
        return Some((c, end + 1));
    }
    entity(&format!("&{name};")).map(|(c, _)| (c, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_lose_markup_but_keep_line_breaks() {
        assert_eq!(plain("One<br/>Two<br>three"), "One\nTwo\nthree");
        assert_eq!(plain("<b>Bold</b> &amp; #quot;x#quot;"), "Bold & \"x\"");
        assert_eq!(plain("a < b and c > d"), "a < b and c > d");
        assert_eq!(plain("List<String>"), "List<String>");
        assert_eq!(plain("**strong** \x60code\x60"), "strong code");
        assert_eq!(plain("\\"), "\\");
    }

    #[test]
    fn wrapping_fits_and_loses_nothing() {
        let text = "a rather long sentence with anextremelylongwordthatcannotfitononeline in it";
        let lines = wrap(text, 14.0, 120.0);
        assert!(lines.iter().all(|l| width(l, 14.0) <= 121.0), "{lines:?}");
        let joined: String = lines.concat().split_whitespace().collect();
        assert_eq!(joined, text.split_whitespace().collect::<String>());
        assert_eq!(wrap("", 14.0, 10.0), vec![String::new()]);
    }

    #[test]
    fn clipping_respects_characters() {
        assert_eq!(clip("日本語日本語", 10), "日本…");
        assert_eq!(head("日本語", 4), "日");
    }
}
