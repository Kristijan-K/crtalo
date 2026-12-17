//! PDF object syntax: a bounds-checked tokenizer and an object parser.
//!
//! The same tokenizer reads indirect objects and content streams. It never panics on hostile
//! input: unknown bytes become keywords and the caller decides whether that is an error.

use super::error::{Fault, Res};

pub type Dict = Vec<(Vec<u8>, Obj)>;

#[derive(Debug, Clone, PartialEq)]
pub enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(Vec<u8>),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Stream(Box<Stream>),
    Ref(u32, u16),
}

/// A stream dictionary and its raw (still encoded) bytes, copied out of the file snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub dict: Dict,
    pub raw: Vec<u8>,
}

impl Obj {
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Obj::Int(i) => Some(i as f64),
            Obj::Real(r) if r.is_finite() => Some(r),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Obj::Int(i) => Some(i),
            Obj::Real(r) if r.is_finite() && r.fract() == 0.0 && r.abs() < 9.0e15 => Some(r as i64),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn as_str_bytes(&self) -> Option<&[u8]> {
        match self {
            Obj::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Obj]> {
        match self {
            Obj::Array(a) => Some(a),
            _ => None,
        }
    }

    /// The dictionary of a dict or of a stream.
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) => Some(d),
            Obj::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }

    pub fn as_stream(&self) -> Option<&Stream> {
        match self {
            Obj::Stream(s) => Some(s),
            _ => None,
        }
    }

    /// Numeric array to a fixed-length vector, when every element is a finite number.
    pub fn as_nums(&self, n: usize) -> Option<Vec<f64>> {
        let a = self.as_array()?;
        if a.len() < n {
            return None;
        }
        a.iter().take(n).map(Obj::as_f64).collect()
    }
}

/// Direct lookup in a dictionary by key. Indirect values are not resolved here.
pub fn dict_get<'a>(d: &'a Dict, key: &str) -> Option<&'a Obj> {
    d.iter()
        .find(|(k, _)| k.as_slice() == key.as_bytes())
        .map(|(_, v)| v)
}

pub fn is_whitespace(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

pub fn is_delimiter(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn is_regular(b: u8) -> bool {
    !is_whitespace(b) && !is_delimiter(b)
}

/// One lexical token. Keywords borrow from the input buffer.
#[derive(Debug, Clone, PartialEq)]
pub enum Tok<'a> {
    Scalar(Obj),
    Key(&'a [u8]),
    ArrOpen,
    ArrClose,
    DictOpen,
    DictClose,
    Eof,
}

pub struct Lexer<'a> {
    pub buf: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(buf: &'a [u8], pos: usize) -> Self {
        Self { buf, pos: pos.min(buf.len()) }
    }

    pub fn skip_ws(&mut self) {
        while self.pos < self.buf.len() {
            let b = self.buf[self.pos];
            if is_whitespace(b) {
                self.pos += 1;
            } else if b == b'%' {
                while self.pos < self.buf.len() && !matches!(self.buf[self.pos], b'\n' | b'\r') {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    pub fn next_tok(&mut self) -> Res<Tok<'a>> {
        self.skip_ws();
        let Some(&b) = self.buf.get(self.pos) else {
            return Ok(Tok::Eof);
        };
        match b {
            b'[' => {
                self.pos += 1;
                Ok(Tok::ArrOpen)
            }
            b']' => {
                self.pos += 1;
                Ok(Tok::ArrClose)
            }
            b'<' if self.buf.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Ok(Tok::DictOpen)
            }
            b'>' if self.buf.get(self.pos + 1) == Some(&b'>') => {
                self.pos += 2;
                Ok(Tok::DictClose)
            }
            b'<' => Ok(Tok::Scalar(Obj::Str(self.hex_string()))),
            b'(' => Ok(Tok::Scalar(Obj::Str(self.literal_string()))),
            b'/' => Ok(Tok::Scalar(Obj::Name(self.name()))),
            b')' | b'>' | b'{' | b'}' => {
                self.pos += 1;
                Ok(Tok::Key(&self.buf[self.pos - 1..self.pos]))
            }
            _ => {
                let start = self.pos;
                while self.pos < self.buf.len() && is_regular(self.buf[self.pos]) {
                    self.pos += 1;
                }
                if self.pos == start {
                    // Stray delimiter byte not handled above; consume it so callers always progress.
                    self.pos += 1;
                    return Ok(Tok::Key(&self.buf[start..start + 1]));
                }
                let word = &self.buf[start..self.pos];
                Ok(number_or_key(word))
            }
        }
    }

    fn name(&mut self) -> Vec<u8> {
        self.pos += 1; // '/'
        let mut out = Vec::new();
        while self.pos < self.buf.len() && is_regular(self.buf[self.pos]) {
            let b = self.buf[self.pos];
            if b == b'#' {
                if let (Some(h), Some(l)) = (
                    hex_val(self.buf.get(self.pos + 1).copied()),
                    hex_val(self.buf.get(self.pos + 2).copied()),
                ) {
                    out.push(h * 16 + l);
                    self.pos += 3;
                    continue;
                }
            }
            out.push(b);
            self.pos += 1;
        }
        out
    }

    fn hex_string(&mut self) -> Vec<u8> {
        self.pos += 1; // '<'
        let mut out = Vec::new();
        let mut hi: Option<u8> = None;
        while self.pos < self.buf.len() {
            let b = self.buf[self.pos];
            self.pos += 1;
            if b == b'>' {
                break;
            }
            if let Some(v) = hex_val(Some(b)) {
                match hi.take() {
                    Some(h) => out.push(h * 16 + v),
                    None => hi = Some(v),
                }
            }
        }
        if let Some(h) = hi {
            out.push(h * 16);
        }
        out
    }

    fn literal_string(&mut self) -> Vec<u8> {
        self.pos += 1; // '('
        let mut depth = 1usize;
        let mut out = Vec::new();
        while self.pos < self.buf.len() {
            let b = self.buf[self.pos];
            self.pos += 1;
            match b {
                b'(' => {
                    depth += 1;
                    out.push(b);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(b);
                }
                b'\\' => {
                    let Some(&e) = self.buf.get(self.pos) else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if self.buf.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.buf.get(self.pos) {
                                    Some(&d @ b'0'..=b'7') => {
                                        v = v * 8 + (d - b'0') as u32;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((v & 0xFF) as u8);
                        }
                        other => out.push(other),
                    }
                }
                _ => out.push(b),
            }
        }
        out
    }
}

fn hex_val(b: Option<u8>) -> Option<u8> {
    match b? {
        d @ b'0'..=b'9' => Some(d - b'0'),
        d @ b'a'..=b'f' => Some(d - b'a' + 10),
        d @ b'A'..=b'F' => Some(d - b'A' + 10),
        _ => None,
    }
}

fn number_or_key(word: &[u8]) -> Tok<'_> {
    let numeric = word
        .iter()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'));
    if numeric && word.iter().any(|b| b.is_ascii_digit()) {
        let text = std::str::from_utf8(word).unwrap_or("");
        if let Ok(i) = text.parse::<i64>() {
            return Tok::Scalar(Obj::Int(i));
        }
        // Forms like "-.5", "5." or "+3" are legal reals. Strings such as "1-2" fail and fall
        // through to a keyword, which the caller treats as malformed where it matters.
        let cleaned = text.trim_start_matches('+');
        if let Ok(r) = cleaned.parse::<f64>() {
            if r.is_finite() {
                return Tok::Scalar(Obj::Real(r));
            }
        }
    }
    match word {
        b"true" => Tok::Scalar(Obj::Bool(true)),
        b"false" => Tok::Scalar(Obj::Bool(false)),
        b"null" => Tok::Scalar(Obj::Null),
        _ => Tok::Key(word),
    }
}

/// Parses one object starting at the lexer position. Arrays, dictionaries and `n g R` references
/// are assembled here. A stream body is not read: the caller does that for indirect objects.
pub fn parse_obj(lx: &mut Lexer<'_>, depth: u32) -> Res<Obj> {
    if depth > 128 {
        return Err(Fault::Budget("object nesting"));
    }
    let tok = lx.next_tok()?;
    parse_from_tok(lx, tok, depth)
}

pub fn parse_from_tok(lx: &mut Lexer<'_>, tok: Tok<'_>, depth: u32) -> Res<Obj> {
    match tok {
        Tok::Scalar(Obj::Int(a)) => {
            // Possible reference "a g R": look ahead without consuming on failure.
            let save = lx.pos;
            if let Ok(Tok::Scalar(Obj::Int(g))) = lx.next_tok() {
                if let Ok(Tok::Key(b"R")) = lx.next_tok() {
                    if let (Ok(num), Ok(generation)) = (u32::try_from(a), u16::try_from(g)) {
                        return Ok(Obj::Ref(num, generation));
                    }
                }
            }
            lx.pos = save;
            Ok(Obj::Int(a))
        }
        Tok::Scalar(o) => Ok(o),
        Tok::ArrOpen => {
            let mut items = Vec::new();
            loop {
                let save = lx.pos;
                match lx.next_tok()? {
                    Tok::ArrClose => break,
                    Tok::Eof => return Err(Fault::Malformed("unterminated array")),
                    Tok::Key(k) if matches!(k, b"endobj" | b"stream" | b"endstream") => {
                        lx.pos = save;
                        break;
                    }
                    t => {
                        if items.len() >= 1_000_000 {
                            return Err(Fault::Budget("array length"));
                        }
                        items.push(parse_from_tok(lx, t, depth + 1)?);
                    }
                }
            }
            Ok(Obj::Array(items))
        }
        Tok::DictOpen => Ok(Obj::Dict(parse_dict_body(lx, depth)?)),
        Tok::Key(b"null") => Ok(Obj::Null),
        Tok::Key(_) | Tok::DictClose | Tok::ArrClose => Err(Fault::Malformed("unexpected token")),
        Tok::Eof => Err(Fault::Malformed("unexpected end of data")),
    }
}

/// Reads key/value pairs after `<<` up to `>>`. Pairs with a non-name key are skipped.
pub fn parse_dict_body(lx: &mut Lexer<'_>, depth: u32) -> Res<Dict> {
    let mut dict = Dict::new();
    loop {
        let save = lx.pos;
        match lx.next_tok()? {
            Tok::DictClose => break,
            Tok::Eof => return Err(Fault::Malformed("unterminated dictionary")),
            Tok::Key(k) if matches!(k, b"endobj" | b"stream") => {
                lx.pos = save;
                break;
            }
            Tok::Scalar(Obj::Name(key)) => {
                let save_val = lx.pos;
                let vtok = lx.next_tok()?;
                match vtok {
                    Tok::DictClose => {
                        dict.push((key, Obj::Null));
                        break;
                    }
                    Tok::Key(k) if matches!(k, b"endobj" | b"stream") => {
                        lx.pos = save_val;
                        break;
                    }
                    t => {
                        if dict.len() >= 100_000 {
                            return Err(Fault::Budget("dictionary size"));
                        }
                        let v = parse_from_tok(lx, t, depth + 1)?;
                        dict.push((key, v));
                    }
                }
            }
            _ => {} // tolerate junk between pairs
        }
    }
    Ok(dict)
}
