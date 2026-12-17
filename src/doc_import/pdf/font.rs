//! Font dictionaries: code splitting, Unicode mapping (ToUnicode first, then named encodings with
//! Differences), widths and style hints.
//!
//! Policy: a code without a trustworthy Unicode value is returned as unmapped. The reader never
//! guesses glyph values from a font program, from a symbolic encoding or from glyph shapes.

use std::collections::HashMap;

use super::document::Doc;
use super::filter::Decoded;
use super::lexer::{Dict, Lexer, Obj, Tok, dict_get};

/// Coarse font family used when lowering to editor elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Family {
    #[default]
    Sans,
    Serif,
    Mono,
    Hand,
}

#[derive(Debug, Clone)]
pub struct Font {
    pub base_name: String,
    pub family: Family,
    /// Codespace ranges as (byte length, lowest code, highest code).
    pub codespace: Vec<(usize, u32, u32)>,
    pub vertical: bool,
    to_unicode: HashMap<u32, String>,
    simple: Option<Vec<Option<String>>>,
    widths: HashMap<u32, f64>,
    default_width: f64,
    pub bold: bool,
    pub italic: bool,
    /// Ascent and descent in 1/1000 em (descent negative).
    pub ascent: f64,
    pub descent: f64,
    /// Set for fonts whose glyphs cannot be read here (Type 3 procedures, unsupported CMaps).
    pub unsupported: Option<&'static str>,
    /// Issue codes found while loading; the page reports them once.
    pub notes: Vec<&'static str>,
}

impl Font {
    /// Font used when a resource name does not resolve. Its text is unmapped by construction.
    pub fn missing() -> Font {
        Font {
            base_name: String::new(),
            family: Family::Sans,
            codespace: vec![(1, 0, 255)],
            vertical: false,
            to_unicode: HashMap::new(),
            simple: None,
            widths: HashMap::new(),
            default_width: 0.0,
            bold: false,
            italic: false,
            ascent: 800.0,
            descent: -200.0,
            unsupported: Some("font resource missing"),
            notes: vec!["font_missing"],
        }
    }

    /// Splits the next character code from `bytes` at `pos`. Returns (code, byte length).
    pub fn next_code(&self, bytes: &[u8], pos: usize) -> (u32, usize) {
        let mut lengths: Vec<usize> = self.codespace.iter().map(|r| r.0).collect();
        lengths.sort_unstable();
        lengths.dedup();
        for n in lengths {
            if pos + n > bytes.len() {
                continue;
            }
            let code = bytes[pos..pos + n].iter().fold(0u32, |a, &b| (a << 8) | b as u32);
            if self.codespace.iter().any(|&(len, lo, hi)| len == n && (lo..=hi).contains(&code)) {
                return (code, n);
            }
        }
        // No codespace match: take the shortest available length rather than stopping.
        let n = self.codespace.iter().map(|r| r.0).min().unwrap_or(1);
        let n = n.min(bytes.len() - pos).max(1);
        let code = bytes[pos..pos + n].iter().fold(0u32, |a, &b| (a << 8) | b as u32);
        (code, n)
    }

    /// Unicode text for one code, or `None` when the mapping is not trustworthy.
    pub fn text_for(&self, code: u32) -> Option<&str> {
        if let Some(t) = self.to_unicode.get(&code) {
            return Some(t.as_str());
        }
        let simple = self.simple.as_ref()?;
        simple.get(code as usize)?.as_deref()
    }

    /// Advance width in 1/1000 text-space units.
    pub fn width(&self, code: u32) -> f64 {
        self.widths.get(&code).copied().unwrap_or(self.default_width)
    }

    pub fn load(doc: &Doc<'_>, d: &Dict) -> Font {
        let mut notes = Vec::new();
        let subtype = dict_get(d, "Subtype").and_then(Obj::as_name).unwrap_or(b"");
        let base_name = dict_get(d, "BaseFont")
            .and_then(Obj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .unwrap_or_default();
        let desc = descriptor(doc, d);
        // Standard-14 aliases (Arial, TimesNewRoman, CourierNew) share metrics closely enough.
        let lower_name = base_name.rsplit('+').next().unwrap_or("").to_ascii_lowercase();
        let family = if lower_name.contains("courier") || lower_name.contains("mono") {
            Family::Mono
        } else if lower_name.contains("times") || lower_name.contains("serif") || lower_name.contains("georgia") || lower_name.contains("garamond") {
            Family::Serif
        } else {
            Family::Sans
        };
        let mut font = Font {
            base_name: base_name.clone(),
            family,
            codespace: vec![(1, 0, 255)],
            vertical: false,
            to_unicode: HashMap::new(),
            simple: None,
            widths: HashMap::new(),
            default_width: 0.0,
            bold: false,
            italic: false,
            ascent: 800.0,
            descent: -200.0,
            unsupported: None,
            notes: Vec::new(),
        };
        let flags = desc.as_ref().and_then(|x| dict_get(x, "Flags")).and_then(Obj::as_i64).unwrap_or(0);
        let symbolic = flags & 4 != 0;
        let name_lc = base_name.to_ascii_lowercase();
        font.bold = name_lc.contains("bold") || flags & 262_144 != 0
            || desc.as_ref().and_then(|x| dict_get(x, "FontWeight")).and_then(Obj::as_f64).is_some_and(|w| w >= 600.0);
        font.italic = name_lc.contains("italic") || name_lc.contains("oblique") || flags & 64 != 0;
        if let Some(x) = desc.as_ref() {
            if let Some(a) = dict_get(x, "Ascent").and_then(Obj::as_f64) {
                font.ascent = a;
            }
            if let Some(dsc) = dict_get(x, "Descent").and_then(Obj::as_f64) {
                font.descent = dsc;
            }
        }

        // ToUnicode applies to every font type and wins over encodings.
        let to_unicode = load_cmap(doc, d, "ToUnicode");
        if let Some(cm) = &to_unicode {
            font.to_unicode = cm.map.clone();
            if !cm.codespace.is_empty() {
                font.codespace = cm.codespace.clone();
            }
        }

        match subtype {
            b"Type0" => {
                font.load_type0(doc, d, &mut notes);
            }
            b"Type3" => {
                font.unsupported = Some("type3 font");
                notes.push("type3_font");
            }
            _ => {
                font.load_simple(doc, d, symbolic, desc.as_ref(), &mut notes);
            }
        }
        font.notes = notes;
        font
    }

    fn load_type0(&mut self, doc: &Doc<'_>, d: &Dict, notes: &mut Vec<&'static str>) {
        let enc = dict_get(d, "Encoding").and_then(Obj::as_name).unwrap_or(b"");
        self.vertical = enc.ends_with(b"-V");
        match enc {
            b"Identity-H" | b"Identity-V" => {
                if self.to_unicode.is_empty() {
                    self.codespace = vec![(2, 0, 0xFFFF)];
                } else if self.codespace.is_empty() || self.codespace == vec![(1, 0, 255)] {
                    self.codespace = vec![(2, 0, 0xFFFF)];
                }
            }
            b"" => {
                // Embedded CMap stream: take its codespace; its CID mapping is not interpreted.
                if let Some(cm) = load_cmap(doc, d, "Encoding") {
                    self.vertical = dict_get(d, "Encoding")
                        .and_then(|o| doc.resolve(o).ok())
                        .and_then(|o| o.as_dict().and_then(|x| dict_get(x, "WMode").and_then(Obj::as_i64)))
                        == Some(1);
                    if self.to_unicode.is_empty() {
                        self.codespace = cm.codespace;
                    }
                } else {
                    notes.push("cmap_unsupported");
                }
            }
            _ => {
                // Predefined CMap by name: its codespace is not shipped with the reader.
                notes.push("cmap_unsupported");
                if self.to_unicode.is_empty() {
                    self.codespace = vec![(2, 0, 0xFFFF)];
                }
            }
        }
        let Some(desc_list) = doc.entry(d, "DescendantFonts").ok().flatten() else {
            notes.push("font_descendant_missing");
            return;
        };
        let Some(cid) = desc_list.as_array().and_then(|a| a.first()).and_then(|o| doc.resolve(o).ok()) else {
            notes.push("font_descendant_missing");
            return;
        };
        let Some(cid) = cid.as_dict() else { return };
        self.default_width = dict_get(cid, "DW").and_then(Obj::as_f64).unwrap_or(1000.0);
        if let Some(w) = doc.entry(cid, "W").ok().flatten() {
            if let Some(items) = w.as_array() {
                parse_cid_widths(items, &mut self.widths);
            }
        }
        if let Some(desc) = descriptor(doc, cid) {
            if let Some(a) = dict_get(&desc, "Ascent").and_then(Obj::as_f64) {
                self.ascent = a;
            }
            if let Some(dsc) = dict_get(&desc, "Descent").and_then(Obj::as_f64) {
                self.descent = dsc;
            }
        }
    }

    /// Fills widths from built-in Standard-14 metrics when a font omits `/Widths` (common for
    /// the standard Type 1 fonts). Returns whether metrics were found.
    fn standard14_widths(&mut self, base_name: &str) -> bool {
        let lower = base_name.rsplit('+').next().unwrap_or("").to_ascii_lowercase();
        let (table, default): (Option<&[u16; 95]>, f64) = if lower.contains("courier") {
            (None, 600.0)
        } else if lower.contains("helvetica") || lower.contains("arial") {
            if lower.contains("bold") {
                (Some(&HELVETICA_BOLD), 500.0)
            } else {
                (Some(&HELVETICA), 500.0)
            }
        } else if lower.contains("times") {
            if lower.contains("bold") {
                (Some(&TIMES_BOLD), 500.0)
            } else {
                (Some(&TIMES_ROMAN), 500.0)
            }
        } else {
            return false;
        };
        self.default_width = default;
        if let Some(table) = table {
            for (i, &w) in table.iter().enumerate() {
                let code = 32u32 + i as u32;
                self.widths.insert(code, w as f64);
            }
            // Latin-1 letters with accents use their base letter's advance. The WinAnsi high
            // range is close enough for layout; exact shaping still needs the PDF's own widths.
            for code in 0xA1u32..=0xFF {
                if let Some(base) = char::from_u32(code).and_then(fold_latin) {
                    if let Some(&w) = table.get((base as usize).wrapping_sub(32)) {
                        self.widths.insert(code, w as f64);
                    }
                }
            }
        }
        true
    }

    fn load_simple(
        &mut self,
        doc: &Doc<'_>,
        d: &Dict,
        symbolic: bool,
        desc: Option<&Dict>,
        notes: &mut Vec<&'static str>,
    ) {
        if let Some(widths) = doc.entry(d, "Widths").ok().flatten() {
            let first = dict_get(d, "FirstChar").and_then(Obj::as_i64).unwrap_or(0).max(0) as u32;
            if let Some(arr) = widths.as_array() {
                for (i, w) in arr.iter().enumerate() {
                    if let Some(w) = doc.resolve(w).ok().and_then(|o| o.as_f64()) {
                        self.widths.insert(first + i as u32, w);
                    }
                }
            }
        } else {
            let base = self.base_name.clone();
            if !self.standard14_widths(&base) {
                notes.push("width_missing");
            }
        }
        self.default_width = desc
            .and_then(|x| dict_get(x, "MissingWidth"))
            .and_then(Obj::as_f64)
            .filter(|w| *w > 0.0)
            .unwrap_or(self.default_width);
        if self.default_width <= 0.0 {
            self.default_width = 500.0;
        }

        let enc_obj = doc.entry(d, "Encoding").ok().flatten();
        let (base, diffs): (Option<&[u8]>, Option<Vec<Obj>>) = match enc_obj.as_deref() {
            Some(Obj::Name(n)) => (Some(n.as_slice()), None),
            Some(Obj::Dict(ed)) => {
                let base = dict_get(ed, "BaseEncoding").and_then(Obj::as_name);
                let diffs = doc
                    .entry(ed, "Differences")
                    .ok()
                    .flatten()
                    .and_then(|o| o.as_array().map(|a| a.to_vec()));
                (base, diffs)
            }
            _ => (None, None),
        };
        // Symbolic fonts without a named encoding have no trustworthy mapping. Non-symbolic
        // fonts use StandardEncoding, the PDF default for Type 1 text.
        let base_name: &[u8] = match base {
            Some(b) => b,
            None if symbolic => b"",
            None => b"StandardEncoding",
        };
        let mut table: Option<Vec<Option<String>>> = base_table(base_name);
        if let Some(items) = diffs {
            // Differences on a symbolic font with no base encoding name only the glyphs it lists.
            let t = table.get_or_insert_with(|| vec![None; 256]);
            apply_differences(t, &items);
        }
        if table.is_none() && self.to_unicode.is_empty() {
            notes.push("encoding_unmapped");
        }
        self.simple = table;
    }
}

/// Descriptor dictionary (resolved) when present.
fn descriptor(doc: &Doc<'_>, d: &Dict) -> Option<Dict> {
    let v = doc.entry(d, "FontDescriptor").ok().flatten()?;
    v.as_dict().cloned()
}

fn load_cmap(doc: &Doc<'_>, d: &Dict, key: &str) -> Option<CMap> {
    let v = doc.entry(d, key).ok().flatten()?;
    let s = v.as_stream()?;
    match doc.stream_bytes(s).ok()? {
        Decoded::Bytes(b) => Some(parse_cmap(&b)),
        Decoded::Image { .. } => None,
    }
}

fn parse_cid_widths(items: &[Obj], out: &mut HashMap<u32, f64>) {
    let mut i = 0usize;
    while i < items.len() {
        let Some(first) = items[i].as_i64().filter(|v| (0..=0xFFFF_FFFF).contains(v)) else {
            i += 1;
            continue;
        };
        match items.get(i + 1) {
            Some(Obj::Array(ws)) => {
                for (k, w) in ws.iter().enumerate() {
                    if let Some(w) = w.as_f64() {
                        out.insert(first as u32 + k as u32, w);
                    }
                }
                i += 2;
            }
            Some(last) => {
                let (Some(last), Some(w)) = (last.as_i64(), items.get(i + 2).and_then(Obj::as_f64)) else {
                    break;
                };
                if last >= first && last - first <= 65_536 {
                    for c in first..=last {
                        out.insert(c as u32, w);
                    }
                }
                i += 3;
            }
            None => break,
        }
    }
}

/// Parsed ToUnicode (or embedded) CMap: codespace ranges and code → text.
#[derive(Debug, Clone, Default)]
pub struct CMap {
    pub codespace: Vec<(usize, u32, u32)>,
    pub map: HashMap<u32, String>,
}

const MAX_CMAP_ENTRIES: usize = 200_000;

pub fn parse_cmap(data: &[u8]) -> CMap {
    let mut cm = CMap::default();
    let mut lx = Lexer::new(data, 0);
    while let Ok(tok) = lx.next_tok() {
        match tok {
            Tok::Eof => break,
            Tok::Key(b"begincodespacerange") => loop {
                match lx.next_tok() {
                    Ok(Tok::Scalar(Obj::Str(lo))) => {
                        let Ok(Tok::Scalar(Obj::Str(hi))) = lx.next_tok() else { break };
                        if lo.is_empty() || lo.len() > 4 || lo.len() != hi.len() {
                            continue;
                        }
                        cm.codespace.push((lo.len(), be(&lo), be(&hi)));
                    }
                    Ok(Tok::Key(b"endcodespacerange")) | Ok(Tok::Eof) | Err(_) => break,
                    Ok(_) => {}
                }
            },
            Tok::Key(b"beginbfchar") => loop {
                match lx.next_tok() {
                    Ok(Tok::Scalar(Obj::Str(src))) => {
                        let dst = match lx.next_tok() {
                            Ok(Tok::Scalar(Obj::Str(d))) => utf16(&d),
                            Ok(Tok::Scalar(Obj::Name(n))) => glyph_name_text(&n),
                            _ => None,
                        };
                        if let Some(t) = dst {
                            if cm.map.len() < MAX_CMAP_ENTRIES {
                                cm.map.insert(be(&src), t);
                            }
                        }
                    }
                    Ok(Tok::Key(b"endbfchar")) | Ok(Tok::Eof) | Err(_) => break,
                    Ok(_) => {}
                }
            },
            Tok::Key(b"beginbfrange") => loop {
                let lo = match lx.next_tok() {
                    Ok(Tok::Scalar(Obj::Str(s))) => s,
                    Ok(Tok::Key(b"endbfrange")) | Ok(Tok::Eof) | Err(_) => break,
                    Ok(_) => continue,
                };
                let Ok(Tok::Scalar(Obj::Str(hi))) = lx.next_tok() else { break };
                let (lo_v, hi_v) = (be(&lo), be(&hi));
                if hi_v < lo_v || hi_v - lo_v > 65_536 {
                    continue;
                }
                match lx.next_tok() {
                    Ok(Tok::Scalar(Obj::Str(dst))) => {
                        if let Some(base) = utf16(&dst) {
                            for (k, c) in (lo_v..=hi_v).enumerate() {
                                if cm.map.len() >= MAX_CMAP_ENTRIES {
                                    break;
                                }
                                if let Some(t) = offset_text(&base, k as u32) {
                                    cm.map.insert(c, t);
                                }
                            }
                        }
                    }
                    Ok(Tok::ArrOpen) => {
                        let mut c = lo_v;
                        loop {
                            match lx.next_tok() {
                                Ok(Tok::Scalar(Obj::Str(dst))) => {
                                    if let Some(t) = utf16(&dst) {
                                        if cm.map.len() < MAX_CMAP_ENTRIES && c <= hi_v {
                                            cm.map.insert(c, t);
                                        }
                                    }
                                    c += 1;
                                }
                                Ok(Tok::ArrClose) | Ok(Tok::Eof) | Err(_) => break,
                                Ok(_) => {}
                            }
                        }
                    }
                    _ => break,
                }
            },
            _ => {}
        }
    }
    cm
}

fn be(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |a, &b| (a << 8) | b as u32)
}

/// UTF-16BE bytes to text. Malformed surrogates make the whole entry unmapped.
fn utf16(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    let mut s = String::new();
    for r in char::decode_utf16(units) {
        s.push(r.ok()?);
    }
    Some(s)
}

/// Adds `k` to the last UTF-16 unit of a bfrange base string.
fn offset_text(base: &str, k: u32) -> Option<String> {
    let mut units: Vec<u16> = base.encode_utf16().collect();
    let last = units.last_mut()?;
    *last = last.checked_add(u16::try_from(k).ok()?)?;
    String::from_utf16(&units).ok()
}

/// Standard, WinAnsi or MacRoman base table for the ranges this reader maps with certainty.
fn base_table(name: &[u8]) -> Option<Vec<Option<String>>> {
    let mut t: Vec<Option<String>> = vec![None; 256];
    match name {
        b"WinAnsiEncoding" => {
            for c in 0x20u32..=0x7E {
                t[c as usize] = Some((c as u8 as char).to_string());
            }
            for c in 0xA0u32..=0xFF {
                t[c as usize] = char::from_u32(c).map(|ch| ch.to_string());
            }
            for (code, ch) in CP1252_HIGH.iter().enumerate() {
                if let Some(ch) = ch {
                    t[0x80 + code] = Some(ch.to_string());
                }
            }
        }
        b"MacRomanEncoding" | b"MacExpertEncoding" => {
            for c in 0x20u32..=0x7E {
                t[c as usize] = Some((c as u8 as char).to_string());
            }
        }
        b"StandardEncoding" | b"" => {
            for c in 0x20u32..=0x7E {
                t[c as usize] = Some((c as u8 as char).to_string());
            }
            // StandardEncoding uses typographic quotes at the ASCII quote positions.
            t[0x27] = Some("\u{2019}".into());
            t[0x60] = Some("\u{2018}".into());
            if name.is_empty() {
                return None;
            }
        }
        _ => return None,
    }
    Some(t)
}

/// CP1252 0x80–0x9F. `None` marks the five undefined code points.
const CP1252_HIGH: [Option<char>; 32] = [
    Some('\u{20AC}'), None, Some('\u{201A}'), Some('\u{0192}'), Some('\u{201E}'), Some('\u{2026}'),
    Some('\u{2020}'), Some('\u{2021}'), Some('\u{02C6}'), Some('\u{2030}'), Some('\u{0160}'),
    Some('\u{2039}'), Some('\u{0152}'), None, Some('\u{017D}'), None, None, Some('\u{2018}'),
    Some('\u{2019}'), Some('\u{201C}'), Some('\u{201D}'), Some('\u{2022}'), Some('\u{2013}'),
    Some('\u{2014}'), Some('\u{02DC}'), Some('\u{2122}'), Some('\u{0161}'), Some('\u{203A}'),
    Some('\u{0153}'), None, Some('\u{017E}'), Some('\u{0178}'),
];

fn apply_differences(t: &mut [Option<String>], items: &[Obj]) {
    let mut code = 0usize;
    for item in items {
        match item {
            Obj::Int(c) if *c >= 0 => code = *c as usize,
            Obj::Name(n) => {
                if code < t.len() {
                    t[code] = glyph_name_text(n);
                }
                code += 1;
            }
            _ => {}
        }
    }
}

/// Text for a glyph name from a bounded list of common names and `uniXXXX` forms.
pub fn glyph_name_text(name: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(name).ok()?;
    if let Some(hex) = s.strip_prefix("uni").or_else(|| s.strip_prefix('u')) {
        if (4..=6).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            let v = u32::from_str_radix(hex, 16).ok()?;
            return char::from_u32(v).map(|c| c.to_string());
        }
    }
    if s.len() == 1 && s.chars().all(|c| c.is_ascii_alphabetic()) {
        return Some(s.to_string());
    }
    let text = match s {
        "space" => " ",
        "exclam" => "!",
        "quotedbl" => "\"",
        "numbersign" => "#",
        "dollar" => "$",
        "percent" => "%",
        "ampersand" => "&",
        "quotesingle" => "'",
        "parenleft" => "(",
        "parenright" => ")",
        "asterisk" => "*",
        "plus" => "+",
        "comma" => ",",
        "hyphen" | "minus" => "-",
        "period" => ".",
        "slash" => "/",
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "colon" => ":",
        "semicolon" => ";",
        "less" => "<",
        "equal" => "=",
        "greater" => ">",
        "question" => "?",
        "at" => "@",
        "bracketleft" => "[",
        "backslash" => "\\",
        "bracketright" => "]",
        "asciicircum" => "^",
        "underscore" => "_",
        "grave" => "`",
        "braceleft" => "{",
        "bar" => "|",
        "braceright" => "}",
        "asciitilde" => "~",
        "bullet" => "\u{2022}",
        "ellipsis" => "\u{2026}",
        "endash" => "\u{2013}",
        "emdash" => "\u{2014}",
        "quoteleft" => "\u{2018}",
        "quoteright" => "\u{2019}",
        "quotedblleft" => "\u{201C}",
        "quotedblright" => "\u{201D}",
        "fi" => "fi",
        "fl" => "fl",
        "ff" => "ff",
        "ffi" => "ffi",
        "ffl" => "ffl",
        "copyright" => "\u{00A9}",
        "registered" => "\u{00AE}",
        "trademark" => "\u{2122}",
        "degree" => "\u{00B0}",
        "euro" => "\u{20AC}",
        "sterling" => "\u{00A3}",
        "yen" => "\u{00A5}",
        "cent" => "\u{00A2}",
        "section" => "\u{00A7}",
        "paragraph" => "\u{00B6}",
        "dagger" => "\u{2020}",
        "daggerdbl" => "\u{2021}",
        "periodcentered" => "\u{00B7}",
        "guillemotleft" => "\u{00AB}",
        "guillemotright" => "\u{00BB}",
        "exclamdown" => "\u{00A1}",
        "questiondown" => "\u{00BF}",
        "nbspace" | "nonbreakingspace" => "\u{00A0}",
        _ => return None,
    };
    Some(text.to_string())
}


fn fold_latin(c: char) -> Option<char> {
    let low = c.to_ascii_lowercase();
    let base = match low {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'æ' => 'a',
        'œ' => 'o',
        'ß' => 's',
        ' ' | '\u{a0}' => ' ',
        '¡' => '!',
        '¿' => '?',
        '«' | '»' => '"',
        '-' | '\u{ad}' => '-',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{2013}' | '\u{2014}' => '-',
        _ => return None,
    };
    Some(if base == ' ' { ' ' } else { base })
}

// Adobe Standard-14 ASCII advances (32..=126), units of 1/1000 em.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611,
    975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556,
    333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611,
    611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

const TIMES_ROMAN: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278,
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444,
    921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722,
    556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500,
    333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500,
    500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];

const TIMES_BOLD: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278,
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500,
    930, 722, 667, 722, 722, 667, 611, 778, 778, 389, 500, 778, 667, 944, 722, 778,
    611, 778, 722, 556, 667, 722, 722, 1000, 722, 722, 667, 333, 278, 333, 581, 500,
    333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 500, 278, 833, 556, 500,
    556, 500, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
];
