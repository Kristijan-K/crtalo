//! The bundled Inter faces for PDF text outside WinAnsi, subset to the glyphs a page uses. The
//! subset keeps every glyph under its own ID, so the PDF's CIDToGIDMap is the identity and nothing
//! is renumbered. It carries outlines, advances and a cmap for the characters drawn, and the PDF
//! gets a ToUnicode map, so the text can be copied and searched.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::OnceLock;

const REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");

/// The bundled face for index 0 (regular) or 1 (semibold), when its file parses.
pub fn bundled(index: usize) -> Option<&'static Font<'static>> {
    static FACES: OnceLock<[Option<Font<'static>>; 2]> = OnceLock::new();
    FACES
        .get_or_init(|| [Font::parse(REGULAR), Font::parse(SEMIBOLD)])
        .get(index)?
        .as_ref()
}

/// The PostScript name of a bundled face.
pub fn name(index: usize) -> &'static str {
    ["Inter-Regular", "Inter-SemiBold"][index.min(1)]
}

/// A TrueType font: enough of its tables to measure text, and to write a subset of it.
pub struct Font<'a> {
    data: &'a [u8],
    tables: BTreeMap<[u8; 4], (usize, usize)>,
    units: f32,
    glyphs: u16,
    long_loca: bool,
    /// The advance of every glyph, in font units.
    advances: Vec<u16>,
    /// The characters the font maps, and the glyph each one uses.
    cmap: BTreeMap<char, u16>,
    /// Ascent, descent, cap height and bounds, in 1/1000 em.
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub bbox: [f32; 4],
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

impl<'a> Font<'a> {
    /// The font in `data`, when it is a TrueType font with the tables a subset needs. CFF
    /// outlines are not read: those faces keep the standard fonts.
    pub fn parse(data: &'a [u8]) -> Option<Font<'a>> {
        let version = be32(data, 0)?;
        if version != 0x0001_0000 && version != u32::from_be_bytes(*b"true") {
            return None;
        }
        let count = be16(data, 4)? as usize;
        let mut tables = BTreeMap::new();
        for i in 0..count {
            let at = 12 + 16 * i;
            let tag = <[u8; 4]>::try_from(data.get(at..at + 4)?).ok()?;
            let offset = be32(data, at + 8)? as usize;
            let length = be32(data, at + 12)? as usize;
            data.get(offset..offset.checked_add(length)?)?;
            tables.insert(tag, (offset, length));
        }
        let mut font = Font {
            data,
            tables,
            units: 0.0,
            glyphs: 0,
            long_loca: false,
            advances: Vec::new(),
            cmap: BTreeMap::new(),
            ascent: 0.0,
            descent: 0.0,
            cap_height: 700.0,
            bbox: [0.0; 4],
        };
        let head = font.table(b"head")?;
        font.units = f32::from(be16(head, 18)?);
        if font.units <= 0.0 {
            return None;
        }
        font.long_loca = be16(head, 50)? == 1;
        let scale = 1000.0 / font.units;
        let bound = |at: usize| Some(f32::from(be16(head, at)? as i16) * scale);
        font.bbox = [bound(36)?, bound(38)?, bound(40)?, bound(42)?];
        font.glyphs = be16(font.table(b"maxp")?, 4)?;
        let hhea = font.table(b"hhea")?;
        font.ascent = f32::from(be16(hhea, 4)? as i16) * scale;
        font.descent = f32::from(be16(hhea, 6)? as i16) * scale;
        let metrics = be16(hhea, 34)? as usize;
        if metrics == 0 {
            return None;
        }
        let hmtx = font.table(b"hmtx")?;
        font.advances = (0..usize::from(font.glyphs))
            .map(|g| be16(hmtx, 4 * g.min(metrics - 1)))
            .collect::<Option<_>>()?;
        if let Some(os2) = font.table(b"OS/2")
            && be16(os2, 0)? >= 2
        {
            font.cap_height = f32::from(be16(os2, 88)? as i16) * scale;
        }
        font.cmap = parse_cmap(font.table(b"cmap")?, font.glyphs)?;
        Some(font)
    }

    fn table(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        let (offset, length) = *self.tables.get(tag)?;
        self.data.get(offset..offset + length)
    }

    /// The glyph that draws `c`, when the font has one.
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.cmap.get(&c).copied()
    }

    /// The advance of a glyph in 1/1000 em, to the tenth the PDF's widths are written to.
    pub fn advance(&self, glyph: u16) -> f32 {
        let units = f32::from(self.advances.get(usize::from(glyph)).copied().unwrap_or(0));
        (units * 10_000.0 / self.units).round() / 10.0
    }

    /// The whole font file, as it was read.
    pub fn file(&self) -> &'a [u8] {
        self.data
    }

    fn glyph_span(&self, glyph: u16) -> Option<(usize, usize)> {
        let loca = self.table(b"loca")?;
        let g = usize::from(glyph);
        if self.long_loca {
            Some((be32(loca, 4 * g)? as usize, be32(loca, 4 * g + 4)? as usize))
        } else {
            Some((
                2 * usize::from(be16(loca, 2 * g)?),
                2 * usize::from(be16(loca, 2 * g + 2)?),
            ))
        }
    }

    /// The glyphs a composite glyph is built from. A simple glyph has none.
    fn components(&self, glyph: u16) -> Option<Vec<u16>> {
        let (start, end) = self.glyph_span(glyph)?;
        let data = self.table(b"glyf")?.get(start..end)?;
        if data.is_empty() || (be16(data, 0)? as i16) >= 0 {
            return Some(Vec::new());
        }
        let mut out = Vec::new();
        let mut at = 10;
        loop {
            let flags = be16(data, at)?;
            out.push(be16(data, at + 2)?);
            at += 4;
            at += if flags & 0x0001 != 0 { 4 } else { 2 };
            at += if flags & 0x0080 != 0 {
                8
            } else if flags & 0x0040 != 0 {
                4
            } else if flags & 0x0008 != 0 {
                2
            } else {
                0
            };
            if flags & 0x0020 == 0 {
                return Some(out);
            }
        }
    }

    /// A TrueType file with the outlines of `used` (and of the glyphs they are built from) under
    /// their own IDs, every advance, and a cmap for the characters `used` draws.
    pub fn subset(&self, used: &BTreeSet<u16>) -> Option<Vec<u8>> {
        let mut keep = BTreeSet::from([0u16]);
        let mut pending: Vec<u16> = used.iter().copied().filter(|&g| g < self.glyphs).collect();
        while let Some(glyph) = pending.pop() {
            if keep.insert(glyph) {
                pending.extend(self.components(glyph)?);
            }
        }
        let glyf = self.table(b"glyf")?;
        let mut outlines = Vec::new();
        let mut loca = Vec::with_capacity(usize::from(self.glyphs) * 4 + 4);
        for glyph in 0..self.glyphs {
            loca.extend_from_slice(&(outlines.len() as u32).to_be_bytes());
            if keep.contains(&glyph) {
                let (start, end) = self.glyph_span(glyph)?;
                outlines.extend_from_slice(glyf.get(start..end)?);
                outlines.resize(outlines.len().next_multiple_of(4), 0);
            }
        }
        loca.extend_from_slice(&(outlines.len() as u32).to_be_bytes());
        let pairs: Vec<(u16, u16)> = self
            .cmap
            .iter()
            .filter(|(_, g)| used.contains(g))
            .filter_map(|(c, g)| Some((u16::try_from(u32::from(*c)).ok()?, *g)))
            .collect();
        let mut head = self.table(b"head")?.to_vec();
        head.get_mut(8..12)?.fill(0);
        head.get_mut(50..52)?.copy_from_slice(&1u16.to_be_bytes());
        let mut post = self.table(b"post").map(<[u8]>::to_vec);
        if let Some(post) = post.as_mut() {
            post.resize(32, 0);
            post.get_mut(0..4)?
                .copy_from_slice(&0x0003_0000u32.to_be_bytes());
            post.truncate(32);
        }
        let mut tables = vec![
            (*b"cmap", cmap_table(&pairs)),
            (*b"glyf", outlines),
            (*b"head", head),
            (*b"hhea", self.table(b"hhea")?.to_vec()),
            (*b"hmtx", self.table(b"hmtx")?.to_vec()),
            (*b"loca", loca),
            (*b"maxp", self.table(b"maxp")?.to_vec()),
        ];
        if let Some(post) = post {
            tables.push((*b"post", post));
        }
        Some(sfnt(&tables))
    }
}

/// The Unicode characters of a cmap, from every Unicode subtable (the first one to name a
/// character wins). Only glyphs inside the font are kept.
fn parse_cmap(cmap: &[u8], glyphs: u16) -> Option<BTreeMap<char, u16>> {
    let mut map = BTreeMap::new();
    for i in 0..usize::from(be16(cmap, 2)?) {
        let at = 4 + 8 * i;
        let (platform, encoding) = (be16(cmap, at)?, be16(cmap, at + 2)?);
        let unicode = platform == 0 || (platform == 3 && (encoding == 1 || encoding == 10));
        if !unicode {
            continue;
        }
        let sub = cmap.get(be32(cmap, at + 4)? as usize..)?;
        match be16(sub, 0)? {
            4 => format4(sub, glyphs, &mut map),
            12 => format12(sub, glyphs, &mut map),
            _ => {}
        }
    }
    (!map.is_empty()).then_some(map)
}

fn format4(sub: &[u8], glyphs: u16, map: &mut BTreeMap<char, u16>) {
    let Some(x2) = be16(sub, 6) else { return };
    let segments = usize::from(x2) / 2;
    let (ends, starts) = (14, 16 + 2 * segments);
    let (deltas, ranges) = (starts + 2 * segments, starts + 4 * segments);
    for s in 0..segments {
        let (Some(end), Some(start), Some(delta), Some(range)) = (
            be16(sub, ends + 2 * s),
            be16(sub, starts + 2 * s),
            be16(sub, deltas + 2 * s),
            be16(sub, ranges + 2 * s),
        ) else {
            return;
        };
        for c in start..=end {
            if c == 0xFFFF {
                break;
            }
            let glyph = if range == 0 {
                c.wrapping_add(delta)
            } else {
                let at = ranges + 2 * s + usize::from(range) + 2 * usize::from(c - start);
                match be16(sub, at) {
                    Some(0) | None => 0,
                    Some(g) => g.wrapping_add(delta),
                }
            };
            if glyph != 0
                && glyph < glyphs
                && let Some(ch) = char::from_u32(u32::from(c))
            {
                map.entry(ch).or_insert(glyph);
            }
        }
    }
}

fn format12(sub: &[u8], glyphs: u16, map: &mut BTreeMap<char, u16>) {
    let Some(groups) = be32(sub, 12) else { return };
    for g in 0..groups as usize {
        let at = 16 + 12 * g;
        let (Some(start), Some(end), Some(first)) =
            (be32(sub, at), be32(sub, at + 4), be32(sub, at + 8))
        else {
            return;
        };
        if end < start || end - start > 0x10_FFFF {
            continue;
        }
        for c in start..=end {
            let glyph = first.wrapping_add(c - start);
            if let Ok(glyph) = u16::try_from(glyph)
                && glyph != 0
                && glyph < glyphs
                && let Some(ch) = char::from_u32(c)
            {
                map.entry(ch).or_insert(glyph);
            }
        }
    }
}

/// A format 4 cmap for the Unicode BMP pairs (sorted by character), with one subtable.
fn cmap_table(pairs: &[(u16, u16)]) -> Vec<u8> {
    // Runs of consecutive characters with consecutive glyphs share a segment.
    let mut segments: Vec<(u16, u16, u16)> = Vec::new();
    for &(c, g) in pairs {
        match segments.last_mut() {
            Some(last) if last.1.checked_add(1) == Some(c) && c.wrapping_add(last.2) == g => {
                last.1 = c;
            }
            _ => segments.push((c, c, g.wrapping_sub(c))),
        }
    }
    // The table ends with the segment that maps 0xFFFF to glyph 0.
    segments.push((0xFFFF, 0xFFFF, 1));
    let count = segments.len() as u16;
    let entry_selector = count.ilog2() as u16;
    let search_range = 2 * (1u16 << entry_selector);
    let mut sub = Vec::new();
    sub.extend_from_slice(&4u16.to_be_bytes());
    sub.extend_from_slice(&(16 + 8 * count).to_be_bytes());
    sub.extend_from_slice(&0u16.to_be_bytes());
    sub.extend_from_slice(&(2 * count).to_be_bytes());
    sub.extend_from_slice(&search_range.to_be_bytes());
    sub.extend_from_slice(&entry_selector.to_be_bytes());
    sub.extend_from_slice(&(2 * count - search_range).to_be_bytes());
    for s in &segments {
        sub.extend_from_slice(&s.1.to_be_bytes());
    }
    sub.extend_from_slice(&0u16.to_be_bytes());
    for s in &segments {
        sub.extend_from_slice(&s.0.to_be_bytes());
    }
    for s in &segments {
        sub.extend_from_slice(&s.2.to_be_bytes());
    }
    for _ in &segments {
        sub.extend_from_slice(&0u16.to_be_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend(sub);
    out
}

/// The sum of a table's big-endian 32-bit words, zero-padded.
fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A TrueType file of these tables, which must be sorted by tag. Checksums are written, and the
/// head table's adjustment makes the whole file sum to the standard constant.
fn sfnt(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let count = tables.len() as u16;
    let entry_selector = count.ilog2() as u16;
    let search_range = 16 * (1u16 << entry_selector);
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&(count * 16 - search_range).to_be_bytes());
    let mut offset = 12 + 16 * tables.len();
    let mut body = Vec::new();
    let mut head_at = None;
    for (tag, data) in tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_at = Some(offset);
        }
        let padded = data.len().next_multiple_of(4);
        body.extend_from_slice(data);
        body.resize(body.len() + padded - data.len(), 0);
        offset += padded;
    }
    out.extend_from_slice(&body);
    if let Some(at) = head_at {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[at + 8..at + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}

/// A ToUnicode CMap: each glyph in `glyphs` to the character it draws, so readers can copy text.
pub fn to_unicode(glyphs: &BTreeMap<u16, char>) -> String {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &char)> = glyphs.iter().collect();
    for block in entries.chunks(100) {
        let _ = writeln!(out, "{} beginbfchar", block.len());
        for (glyph, c) in block {
            let mut units = [0u16; 2];
            let mut text = String::new();
            for unit in c.encode_utf16(&mut units) {
                let _ = write!(text, "{unit:04X}");
            }
            let _ = writeln!(out, "<{glyph:04X}> <{text}>");
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CROATIAN: &str = "Kosutić Šibenik Đakovo žir č ćšžđČĆŠŽĐ";

    #[test]
    fn the_bundled_faces_have_latin_extended_a_and_say_what_they_lack() {
        for face in [0, 1] {
            let font = bundled(face).unwrap();
            for c in CROATIAN.chars().filter(|c| !c.is_whitespace()) {
                assert!(font.glyph(c).is_some(), "{c} is missing in {}", name(face));
            }
            assert!(font.glyph('中').is_none() && font.glyph('😀').is_none());
            assert!(font.advance(font.glyph('a').unwrap()) > 0.0);
            assert!(
                (font.ascent - 968.8).abs() < 2.0 && font.descent < 0.0,
                "{}",
                font.ascent
            );
        }
        assert_eq!(name(1), "Inter-SemiBold");
    }

    #[test]
    fn a_subset_keeps_glyph_ids_advances_and_characters() {
        let font = bundled(0).unwrap();
        let used: BTreeSet<u16> = CROATIAN.chars().filter_map(|c| font.glyph(c)).collect();
        let bytes = font.subset(&used).unwrap();
        assert!(
            bytes.len() < font.file().len() / 3,
            "the subset is {} bytes",
            bytes.len()
        );
        let subset = Font::parse(&bytes).unwrap();
        for c in CROATIAN.chars().filter(|c| !c.is_whitespace()) {
            let g = font.glyph(c).unwrap();
            assert_eq!(subset.glyph(c), Some(g), "{c}");
            assert_eq!(subset.advance(g), font.advance(g), "{c}");
        }
        // A glyph the page does not use has no outline in the subset.
        let unused = font.glyph('W').unwrap();
        let (start, end) = subset.glyph_span(unused).unwrap();
        assert_eq!(start, end, "W is not used but has an outline");
    }

    #[test]
    fn a_subset_carries_the_parts_of_composite_glyphs() {
        let font = bundled(0).unwrap();
        let composites: Vec<u16> = (0..font.glyphs)
            .filter(|&g| !font.components(g).unwrap().is_empty())
            .take(40)
            .collect();
        assert!(!composites.is_empty(), "the test needs a composite glyph");
        let used: BTreeSet<u16> = composites.iter().copied().collect();
        let bytes = font.subset(&used).unwrap();
        let subset = Font::parse(&bytes).unwrap();
        for g in composites {
            for part in font.components(g).unwrap() {
                let (start, end) = subset.glyph_span(part).unwrap();
                assert!(end > start, "component {part} of {g} is empty");
            }
        }
    }

    #[test]
    fn a_subset_is_a_checksummed_truetype_file() {
        let font = bundled(1).unwrap();
        let used: BTreeSet<u16> = CROATIAN.chars().filter_map(|c| font.glyph(c)).collect();
        let bytes = font.subset(&used).unwrap();
        assert_eq!(bytes.len() % 4, 0);
        assert_eq!(
            checksum(&bytes),
            0xB1B0_AFBA,
            "the whole file must sum to the TrueType constant"
        );
    }

    #[test]
    fn to_unicode_maps_each_glyph_to_the_text_it_draws() {
        let mut glyphs = BTreeMap::new();
        glyphs.insert(0x0042u16, 'č');
        glyphs.insert(0x0100u16, '中');
        let cmap = to_unicode(&glyphs);
        assert!(cmap.contains("<0042> <010D>"), "{cmap}");
        assert!(cmap.contains("<0100> <4E2D>"), "{cmap}");
        assert!(cmap.contains("begincmap") && cmap.contains("endcmap"));
    }

    #[test]
    fn a_cmap_for_one_run_of_characters_is_one_segment() {
        let table = cmap_table(&[(0x41, 1), (0x42, 2), (0x43, 3), (0x160, 9)]);
        let mut map = BTreeMap::new();
        format4(&table[12..], 100, &mut map);
        assert_eq!(map.get(&'A'), Some(&1));
        assert_eq!(map.get(&'C'), Some(&3));
        assert_eq!(map.get(&'Š'), Some(&9));
        assert_eq!(map.len(), 4);
    }
}
