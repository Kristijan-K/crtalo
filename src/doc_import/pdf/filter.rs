//! Stream filters. Decoding is bounded: every output is capped before it is allocated.
//!
//! Image codecs (DCT, JPX, JBIG2, CCITT) are not decoded here. When one is the final filter the
//! encoded bytes are returned as `Decoded::Image` so the caller can pass them to a helper or keep
//! them as an opaque picture.

use super::error::{Fault, Res};
use super::lexer::{Dict, dict_get};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Raw,
    Jpeg,
    Jpx,
    Jbig2,
    Ccitt,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decoded {
    Bytes(Vec<u8>),
    Image { codec: Codec, data: Vec<u8> },
}

/// `DecodeParms` values this reader uses. Missing keys take the PDF defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parms {
    pub predictor: i64,
    pub colors: usize,
    pub bpc: usize,
    pub columns: usize,
    pub early_change: i64,
}

impl Default for Parms {
    fn default() -> Self {
        Self { predictor: 1, colors: 1, bpc: 8, columns: 1, early_change: 1 }
    }
}

impl Parms {
    pub fn from_dict(d: Option<&Dict>) -> Self {
        let mut p = Self::default();
        let Some(d) = d else { return p };
        let int = |k: &str| dict_get(d, k).and_then(|o| o.as_i64());
        if let Some(v) = int("Predictor") {
            p.predictor = v;
        }
        if let Some(v) = int("Colors").filter(|v| (1..=32).contains(v)) {
            p.colors = v as usize;
        }
        if let Some(v) = int("BitsPerComponent").filter(|v| matches!(v, 1 | 2 | 4 | 8 | 16)) {
            p.bpc = v as usize;
        }
        if let Some(v) = int("Columns").filter(|v| (1..=1_000_000).contains(v)) {
            p.columns = v as usize;
        }
        if let Some(v) = int("EarlyChange") {
            p.early_change = v;
        }
        p
    }
}

/// Runs `filters` (name, parameters) over `raw` in order.
pub fn decode(filters: &[(Vec<u8>, Parms)], raw: &[u8], max_out: usize) -> Res<Decoded> {
    let mut data: Vec<u8> = raw.to_vec();
    for (name, parms) in filters {
        let codec = match name.as_slice() {
            b"FlateDecode" | b"Fl" => {
                data = predict(inflate(&data, max_out)?, parms)?;
                continue;
            }
            b"LZWDecode" | b"LZW" => {
                data = predict(lzw(&data, parms.early_change, max_out)?, parms)?;
                continue;
            }
            b"ASCIIHexDecode" | b"AHx" => {
                data = ascii_hex(&data);
                continue;
            }
            b"ASCII85Decode" | b"A85" => {
                data = ascii85(&data, max_out)?;
                continue;
            }
            b"RunLengthDecode" | b"RL" => {
                data = run_length(&data, max_out)?;
                continue;
            }
            b"Crypt" => continue,
            b"DCTDecode" | b"DCT" => Codec::Jpeg,
            b"JPXDecode" => Codec::Jpx,
            b"JBIG2Decode" => Codec::Jbig2,
            b"CCITTFaxDecode" | b"CCF" => Codec::Ccitt,
            _ => return Err(Fault::Unsupported("stream filter")),
        };
        // An image codec ends the chain. Whatever precedes it has already been decoded above.
        return Ok(Decoded::Image { codec, data });
    }
    if data.len() > max_out {
        return Err(Fault::Budget("decoded stream size"));
    }
    Ok(Decoded::Bytes(data))
}

fn inflate(data: &[u8], max_out: usize) -> Res<Vec<u8>> {
    use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};
    match decompress_to_vec_zlib_with_limit(data, max_out) {
        Ok(v) => Ok(v),
        Err(e) if e.status == TINFLStatus::HasMoreOutput => Err(Fault::Budget("decoded stream size")),
        Err(e) => {
            // Some writers omit the zlib wrapper; others truncate. Keep a truncated prefix but
            // never pretend a corrupt stream is complete.
            match decompress_to_vec_with_limit(data, max_out) {
                Ok(v) => Ok(v),
                Err(raw) if raw.status == TINFLStatus::HasMoreOutput => {
                    Err(Fault::Budget("decoded stream size"))
                }
                Err(raw) if !raw.output.is_empty() => Ok(raw.output),
                Err(_) if !e.output.is_empty() => Ok(e.output),
                Err(_) => Err(Fault::Malformed("corrupt Flate stream")),
            }
        }
    }
}

fn predict(data: Vec<u8>, p: &Parms) -> Res<Vec<u8>> {
    if p.predictor <= 1 {
        return Ok(data);
    }
    if p.predictor == 2 {
        if p.bpc != 8 {
            return Err(Fault::Unsupported("TIFF predictor with bpc other than 8"));
        }
        let mut out = data;
        let row = p.colors * p.columns;
        if row == 0 {
            return Ok(out);
        }
        for r in out.chunks_mut(row) {
            for i in p.colors..r.len() {
                r[i] = r[i].wrapping_add(r[i - p.colors]);
            }
        }
        return Ok(out);
    }
    // PNG predictors (10..=15): each row starts with a filter-type byte.
    let bits = p.colors * p.bpc;
    let rowlen = (bits * p.columns).div_ceil(8);
    let bpp = (bits / 8).max(1);
    if rowlen == 0 {
        return Ok(Vec::new());
    }
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; rowlen];
    for chunk in data.chunks(rowlen + 1) {
        if chunk.len() < rowlen + 1 {
            break; // truncated final row: drop it rather than invent bytes
        }
        let tag = chunk[0];
        let src = &chunk[1..];
        let mut cur = vec![0u8; rowlen];
        for i in 0..rowlen {
            let left = if i >= bpp { cur[i - bpp] } else { 0 };
            let up = prev[i];
            let upleft = if i >= bpp { prev[i - bpp] } else { 0 };
            let pred = match tag {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((left as u16 + up as u16) / 2) as u8,
                4 => paeth(left, up, upleft),
                _ => return Err(Fault::Malformed("PNG predictor tag")),
            };
            cur[i] = src[i].wrapping_add(pred);
        }
        out.extend_from_slice(&cur);
        prev = cur;
    }
    Ok(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ai, bi, ci) = (a as i16, b as i16, c as i16);
    let pa = (bi - ci).abs();
    let pb = (ai - ci).abs();
    let pc = (ai + bi - 2 * ci).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn lzw(data: &[u8], early: i64, max_out: usize) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    let mut table: Vec<Vec<u8>> = (0..256u16).map(|i| vec![i as u8]).collect();
    table.push(Vec::new()); // 256: clear
    table.push(Vec::new()); // 257: end of data
    let mut width: u32 = 9;
    let mut bitbuf: u32 = 0;
    let mut bits: u32 = 0;
    let mut pos = 0usize;
    let mut prev: Option<Vec<u8>> = None;
    loop {
        while bits < width {
            let Some(&b) = data.get(pos) else { return Ok(out) };
            pos += 1;
            bitbuf = (bitbuf << 8) | b as u32;
            bits += 8;
        }
        bits -= width;
        let code = ((bitbuf >> bits) & ((1 << width) - 1)) as usize;
        if code == 256 {
            table.truncate(258);
            width = 9;
            prev = None;
            continue;
        }
        if code == 257 {
            break;
        }
        let entry = if code < table.len() {
            table[code].clone()
        } else if code == table.len() {
            match &prev {
                Some(p) => {
                    let mut e = p.clone();
                    e.push(p[0]);
                    e
                }
                None => return Err(Fault::Malformed("LZW code without predecessor")),
            }
        } else {
            return Err(Fault::Malformed("LZW code out of range"));
        };
        out.extend_from_slice(&entry);
        if out.len() > max_out {
            return Err(Fault::Budget("decoded stream size"));
        }
        if let Some(p) = prev.take() {
            if table.len() < 4096 {
                let mut e = p;
                e.push(entry[0]);
                table.push(e);
            }
        }
        prev = Some(entry);
        if (table.len() as i64 + early) >= (1i64 << width) && width < 12 {
            width += 1;
        }
    }
    Ok(out)
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut hi: Option<u8> = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => continue,
        };
        match hi.take() {
            Some(h) => out.push(h * 16 + v),
            None => hi = Some(v),
        }
    }
    if let Some(h) = hi {
        out.push(h * 16);
    }
    out
}

fn ascii85(data: &[u8], max_out: usize) -> Res<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() * 4 / 5);
    let mut group = [0u8; 5];
    let mut n = 0usize;
    for &b in data {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'~' {
            break;
        }
        if b == b'z' && n == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&b) {
            return Err(Fault::Malformed("ASCII85 digit"));
        }
        group[n] = b - b'!';
        n += 1;
        if n == 5 {
            let v = group.iter().fold(0u64, |acc, &d| acc * 85 + d as u64);
            if v > u32::MAX as u64 {
                return Err(Fault::Malformed("ASCII85 group overflow"));
            }
            out.extend_from_slice(&(v as u32).to_be_bytes());
            n = 0;
        }
        if out.len() > max_out {
            return Err(Fault::Budget("decoded stream size"));
        }
    }
    if n > 1 {
        for slot in group.iter_mut().skip(n) {
            *slot = 84;
        }
        let v = group.iter().fold(0u64, |acc, &d| acc * 85 + d as u64);
        let bytes = (v as u32).to_be_bytes();
        out.extend_from_slice(&bytes[..n - 1]);
    }
    Ok(out)
}

fn run_length(data: &[u8], max_out: usize) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < data.len() {
        let len = data[i];
        i += 1;
        match len {
            128 => break,
            0..=127 => {
                let n = len as usize + 1;
                let end = (i + n).min(data.len());
                out.extend_from_slice(&data[i..end]);
                i = end;
            }
            _ => {
                let Some(&b) = data.get(i) else { break };
                i += 1;
                out.extend(std::iter::repeat_n(b, 257 - len as usize));
            }
        }
        if out.len() > max_out {
            return Err(Fault::Budget("decoded stream size"));
        }
    }
    Ok(out)
}
