//! Document structure: cross-reference chains, object streams, bounded object resolution and
//! reconstruction of damaged files. Nothing here executes document content.

use std::cell::{Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::error::{Fault, IssueLog, Res, Severity};
use super::filter::{Decoded, Parms, decode};
use super::lexer::{Dict, Lexer, Obj, Stream, Tok, dict_get, parse_dict_body, parse_obj};
use super::limits::Limits;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XEntry {
    Offset(usize),
    InStream { stm: u32, idx: u32 },
    Free,
}

/// A decoded object stream: its (object number, offset) index and the decoded bytes.
struct ObjStm {
    data: Vec<u8>,
    index: Vec<(u32, usize)>,
    first: usize,
}

pub struct Doc<'a> {
    buf: &'a [u8],
    pub lim: Limits,
    xref: HashMap<u32, XEntry>,
    trailer: Dict,
    cache: RefCell<HashMap<u32, Rc<Obj>>>,
    scanned: RefCell<Option<HashMap<u32, usize>>>,
    objstm: RefCell<HashMap<u32, Rc<ObjStm>>>,
    issues: RefCell<IssueLog>,
    /// True when the cross-reference data was unusable and offsets came from scanning the file.
    pub reconstructed: bool,
}

impl<'a> Doc<'a> {
    /// Opens a document. Fails on encryption, on a missing header, and on budget overruns.
    pub fn open(buf: &'a [u8], lim: Limits) -> Res<Doc<'a>> {
        if buf.len() > lim.max_file_bytes {
            return Err(Fault::Budget("file size"));
        }
        let head = &buf[..buf.len().min(1024)];
        if find(head, b"%PDF-", 0).is_none() {
            return Err(Fault::Malformed("missing %PDF header"));
        }
        let mut doc = Doc {
            buf,
            lim,
            xref: HashMap::new(),
            trailer: Vec::new(),
            cache: RefCell::new(HashMap::new()),
            scanned: RefCell::new(None),
            objstm: RefCell::new(HashMap::new()),
            issues: RefCell::new(IssueLog::new()),
            reconstructed: false,
        };
        let chain_ok = doc.read_xref_chain().is_ok();
        let root_ok = chain_ok && doc.root_ref().is_some();
        if !root_ok {
            doc.reconstruct()?;
        }
        if dict_get(&doc.trailer, "Encrypt").is_some() {
            return Err(Fault::Encrypted);
        }
        if doc.root_ref().is_none() {
            return Err(Fault::Malformed("no document catalog"));
        }
        Ok(doc)
    }

    pub fn issues(&self) -> Ref<'_, IssueLog> {
        self.issues.borrow()
    }

    pub fn note(&self, code: &'static str, sev: Severity, page: Option<u32>, detail: &'static str) {
        self.issues.borrow_mut().add(code, sev, page, 1, detail);
    }

    pub fn take_issues(&self) -> IssueLog {
        std::mem::take(&mut *self.issues.borrow_mut())
    }

    fn root_ref(&self) -> Option<u32> {
        match dict_get(&self.trailer, "Root")? {
            Obj::Ref(n, _) => Some(*n),
            _ => None,
        }
    }

    /// The document catalog dictionary.
    pub fn catalog(&self) -> Res<Rc<Obj>> {
        let n = self.root_ref().ok_or(Fault::Malformed("no catalog"))?;
        let obj = self.get(n)?;
        if obj.as_dict().is_none() {
            return Err(Fault::Malformed("catalog is not a dictionary"));
        }
        Ok(obj)
    }

    /// Resolves an indirect object. A missing or free object is `Null`, as the PDF spec says.
    pub fn get(&self, num: u32) -> Res<Rc<Obj>> {
        if let Some(o) = self.cache.borrow().get(&num) {
            return Ok(o.clone());
        }
        if self.cache.borrow().len() >= self.lim.max_objects {
            return Err(Fault::Budget("object count"));
        }
        let obj = Rc::new(self.load(num).unwrap_or(Obj::Null));
        self.cache.borrow_mut().insert(num, obj.clone());
        Ok(obj)
    }

    fn load(&self, num: u32) -> Option<Obj> {
        match self.xref.get(&num).copied() {
            Some(XEntry::Offset(off)) => match self.read_indirect(off) {
                Ok((n, obj)) if n == num => Some(obj),
                _ => self.load_scanned(num),
            },
            Some(XEntry::InStream { stm, idx }) => self.load_from_objstm(num, stm, idx).ok().flatten(),
            Some(XEntry::Free) => None,
            None => self.load_scanned(num),
        }
    }

    fn load_scanned(&self, num: u32) -> Option<Obj> {
        let off = *self.scanned_offsets().get(&num)?;
        match self.read_indirect(off) {
            Ok((n, obj)) if n == num => Some(obj),
            _ => None,
        }
    }

    fn scanned_offsets(&self) -> Ref<'_, HashMap<u32, usize>> {
        if self.scanned.borrow().is_none() {
            let map = scan_objects(self.buf);
            *self.scanned.borrow_mut() = Some(map);
        }
        Ref::map(self.scanned.borrow(), |s| s.as_ref().expect("scan cache filled above"))
    }

    /// Resolves a value that may be a reference. Inline values are copied (they are small).
    pub fn resolve(&self, o: &Obj) -> Res<Rc<Obj>> {
        match o {
            Obj::Ref(n, _) => self.get(*n),
            other => Ok(Rc::new(other.clone())),
        }
    }

    /// Resolved value of a dictionary entry, if present.
    pub fn entry(&self, d: &Dict, key: &str) -> Res<Option<Rc<Obj>>> {
        match dict_get(d, key) {
            Some(v) => Ok(Some(self.resolve(v)?)),
            None => Ok(None),
        }
    }

    /// Decodes a stream's filter chain. Image codecs are returned as encoded bytes.
    pub fn stream_bytes(&self, s: &Stream) -> Res<Decoded> {
        let names: Vec<Vec<u8>> = match dict_get(&s.dict, "Filter") {
            None => Vec::new(),
            Some(Obj::Name(n)) => vec![n.clone()],
            Some(other) => {
                let arr = self.resolve(other)?;
                match arr.as_array() {
                    Some(items) => items
                        .iter()
                        .map(|i| match self.resolve(i)?.as_name() {
                            Some(n) => Ok(n.to_vec()),
                            None => Err(Fault::Malformed("filter is not a name")),
                        })
                        .collect::<Res<Vec<_>>>()?,
                    None => return Err(Fault::Malformed("filter is not a name or array")),
                }
            }
        };
        let parms_obj = match dict_get(&s.dict, "DecodeParms").or_else(|| dict_get(&s.dict, "DP")) {
            None => None,
            Some(p) => Some(self.resolve(p)?),
        };
        let mut list = Vec::with_capacity(names.len());
        for (i, name) in names.into_iter().enumerate() {
            let parms_dict: Option<Dict> = match parms_obj.as_deref() {
                Some(Obj::Dict(d)) if i == 0 => Some(d.clone()),
                Some(Obj::Array(a)) => match a.get(i) {
                    Some(p) => self.resolve(p)?.as_dict().cloned(),
                    None => None,
                },
                _ => None,
            };
            list.push((name, Parms::from_dict(parms_dict.as_ref())));
        }
        decode(&list, &s.raw, self.lim.max_decoded_bytes)
    }

    fn read_xref_chain(&mut self) -> Res<()> {
        let start = find_startxref(self.buf)?;
        let mut next = Some(start);
        let mut seen = HashSet::new();
        let mut sections = 0u32;
        let mut first_trailer: Option<Dict> = None;
        let mut root_trailer: Option<Dict> = None;
        while let Some(off) = next.take() {
            if !seen.insert(off) {
                break;
            }
            sections += 1;
            if sections > self.lim.max_xref_sections {
                return Err(Fault::Budget("cross-reference sections"));
            }
            let (entries, trailer) = self.read_section(off)?;
            for (num, e) in entries {
                self.xref.entry(num).or_insert(e);
            }
            if dict_get(&trailer, "Root").is_some() && root_trailer.is_none() {
                root_trailer = Some(trailer.clone());
            }
            next = match dict_get(&trailer, "Prev").and_then(Obj::as_i64) {
                Some(p) if p >= 0 => Some(p as usize),
                _ => None,
            };
            first_trailer.get_or_insert(trailer);
        }
        let mut trailer = first_trailer.ok_or(Fault::Malformed("no trailer"))?;
        if let Some(root) = root_trailer {
            for key in ["Root", "Encrypt"] {
                if dict_get(&trailer, key).is_none() {
                    if let Some(v) = dict_get(&root, key) {
                        trailer.push((key.as_bytes().to_vec(), v.clone()));
                    }
                }
            }
        }
        self.trailer = trailer;
        Ok(())
    }

    /// Reads one cross-reference section: a classic table or an XRef stream.
    fn read_section(&self, off: usize) -> Res<(Vec<(u32, XEntry)>, Dict)> {
        let mut lx = Lexer::new(self.buf, off);
        lx.skip_ws();
        if self.buf[lx.pos..].starts_with(b"xref") {
            return self.read_table(lx.pos + 4);
        }
        let (_, obj) = self.read_indirect(off)?;
        let Obj::Stream(s) = obj else {
            return Err(Fault::Malformed("cross-reference offset is not a stream"));
        };
        if dict_get(&s.dict, "Type").and_then(Obj::as_name) != Some(b"XRef") {
            return Err(Fault::Malformed("cross-reference stream has wrong type"));
        }
        let entries = self.read_xref_stream(&s)?;
        Ok((entries, s.dict.clone()))
    }

    fn read_table(&self, pos: usize) -> Res<(Vec<(u32, XEntry)>, Dict)> {
        let mut lx = Lexer::new(self.buf, pos);
        let mut out = Vec::new();
        loop {
            match lx.next_tok()? {
                Tok::Key(b"trailer") => break,
                Tok::Scalar(Obj::Int(start)) => {
                    let Tok::Scalar(Obj::Int(count)) = lx.next_tok()? else {
                        return Err(Fault::Malformed("xref subsection count"));
                    };
                    if out.len() + count.max(0) as usize > self.lim.max_objects {
                        return Err(Fault::Budget("cross-reference entries"));
                    }
                    for i in 0..count.max(0) {
                        let (Tok::Scalar(Obj::Int(off)), Tok::Scalar(Obj::Int(_gen)), Tok::Key(kind)) =
                            (lx.next_tok()?, lx.next_tok()?, lx.next_tok()?)
                        else {
                            return Err(Fault::Malformed("xref entry"));
                        };
                        let num = (start + i) as u32;
                        let entry = match kind {
                            b"n" if off > 0 => XEntry::Offset(off as usize),
                            b"f" => XEntry::Free,
                            _ => continue,
                        };
                        out.push((num, entry));
                    }
                }
                _ => return Err(Fault::Malformed("xref table syntax")),
            }
        }
        let Tok::DictOpen = lx.next_tok()? else {
            return Err(Fault::Malformed("trailer is not a dictionary"));
        };
        let trailer = parse_dict_body(&mut lx, 0)?;
        if let Some(Obj::Int(stm)) = dict_get(&trailer, "XRefStm") {
            if let Ok(stm_off) = usize::try_from(*stm) {
                if let Ok((extra, _)) = self.read_section(stm_off) {
                    out.extend(extra);
                }
            }
        }
        Ok((out, trailer))
    }

    fn read_xref_stream(&self, s: &Stream) -> Res<Vec<(u32, XEntry)>> {
        let w: Vec<usize> = dict_get(&s.dict, "W")
            .and_then(|o| o.as_nums(3))
            .ok_or(Fault::Malformed("xref stream W"))?
            .into_iter()
            .map(|v| v.max(0.0) as usize)
            .collect();
        if w.iter().any(|&x| x > 8) {
            return Err(Fault::Malformed("xref field width"));
        }
        let size = dict_get(&s.dict, "Size").and_then(Obj::as_i64).unwrap_or(0).max(0) as u32;
        let index: Vec<(u32, u32)> = match dict_get(&s.dict, "Index").and_then(Obj::as_nums_any) {
            Some(v) if v.len() % 2 == 0 => v.chunks(2).map(|c| (c[0] as u32, c[1] as u32)).collect(),
            _ => vec![(0, size)],
        };
        let data = match self.stream_bytes(s)? {
            Decoded::Bytes(b) => b,
            Decoded::Image { .. } => return Err(Fault::Malformed("xref stream is not data")),
        };
        let row = w[0] + w[1] + w[2];
        if row == 0 {
            return Err(Fault::Malformed("xref stream row width"));
        }
        let mut out = Vec::new();
        let mut p = 0usize;
        for (start, count) in index {
            if out.len() + count as usize > self.lim.max_objects {
                return Err(Fault::Budget("cross-reference entries"));
            }
            for i in 0..count {
                if p + row > data.len() {
                    return Ok(out);
                }
                let field = |k: usize| -> u64 {
                    let base = p + w[..k].iter().sum::<usize>();
                    data[base..base + w[k]].iter().fold(0u64, |a, &b| (a << 8) | b as u64)
                };
                let kind = if w[0] == 0 { 1 } else { field(0) };
                let num = start + i;
                let entry = match kind {
                    0 => XEntry::Free,
                    1 => XEntry::Offset(field(1) as usize),
                    2 => XEntry::InStream { stm: field(1) as u32, idx: field(2) as u32 },
                    _ => {
                        p += row;
                        continue;
                    }
                };
                out.push((num, entry));
                p += row;
            }
        }
        Ok(out)
    }

    /// Parses an indirect object at a byte offset, including its stream body when present.
    fn read_indirect(&self, off: usize) -> Res<(u32, Obj)> {
        let mut lx = Lexer::new(self.buf, off);
        let Tok::Scalar(Obj::Int(num)) = lx.next_tok()? else {
            return Err(Fault::Malformed("object number"));
        };
        let Tok::Scalar(Obj::Int(_gen)) = lx.next_tok()? else {
            return Err(Fault::Malformed("object generation"));
        };
        if lx.next_tok()? != Tok::Key(b"obj") {
            return Err(Fault::Malformed("missing obj keyword"));
        }
        let value = parse_obj(&mut lx, 0)?;
        let num = u32::try_from(num).map_err(|_| Fault::Malformed("object number range"))?;
        if lx.next_tok()? != Tok::Key(b"stream") {
            return Ok((num, value));
        }
        let Obj::Dict(dict) = value else {
            return Err(Fault::Malformed("stream without dictionary"));
        };
        let mut start = lx.pos;
        if self.buf.get(start) == Some(&b'\r') {
            start += 1;
        }
        if self.buf.get(start) == Some(&b'\n') {
            start += 1;
        }
        let len = self.stream_len(&dict, start)?;
        Ok((num, Obj::Stream(Box::new(Stream { dict, raw: self.buf[start..start + len].to_vec() }))))
    }

    /// Stream length from /Length, verified against `endstream`; otherwise found by search.
    fn stream_len(&self, dict: &Dict, start: usize) -> Res<usize> {
        let declared = match dict_get(dict, "Length") {
            Some(Obj::Int(n)) => Some(*n),
            Some(Obj::Ref(n, _)) => match self.get(*n) {
                Ok(o) => o.as_i64(),
                Err(e) => return Err(e),
            },
            _ => None,
        };
        if let Some(n) = declared.and_then(|n| usize::try_from(n).ok()) {
            let end = start.checked_add(n).filter(|&e| e <= self.buf.len());
            if let Some(end) = end {
                let mut p = end;
                while p < self.buf.len() && super::lexer::is_whitespace(self.buf[p]) {
                    p += 1;
                }
                if self.buf[p..].starts_with(b"endstream") {
                    return Ok(n);
                }
            }
        }
        let found = find(self.buf, b"endstream", start).ok_or(Fault::Malformed("missing endstream"))?;
        let mut end = found;
        if end > start && self.buf[end - 1] == b'\n' {
            end -= 1;
        }
        if end > start && self.buf[end - 1] == b'\r' {
            end -= 1;
        }
        Ok(end - start)
    }

    fn load_from_objstm(&self, num: u32, stm: u32, idx: u32) -> Res<Option<Obj>> {
        if stm == num {
            return Ok(None);
        }
        let os = self.objstm_data(stm)?;
        let Some(&(objnum, off)) = os.index.get(idx as usize) else {
            return Ok(None);
        };
        if objnum != num {
            return Ok(None);
        }
        let mut lx = Lexer::new(&os.data, os.first + off);
        Ok(Some(parse_obj(&mut lx, 0)?))
    }

    fn objstm_data(&self, stm: u32) -> Res<Rc<ObjStm>> {
        if let Some(o) = self.objstm.borrow().get(&stm) {
            return Ok(o.clone());
        }
        let obj = self.get(stm)?;
        let Obj::Stream(s) = &*obj else {
            return Err(Fault::Malformed("object stream is not a stream"));
        };
        if dict_get(&s.dict, "Type").and_then(Obj::as_name) != Some(b"ObjStm") {
            return Err(Fault::Malformed("object stream type"));
        }
        let n = dict_get(&s.dict, "N").and_then(Obj::as_i64).unwrap_or(0).clamp(0, 1_000_000) as usize;
        let first = dict_get(&s.dict, "First").and_then(Obj::as_i64).unwrap_or(0).max(0) as usize;
        let data = match self.stream_bytes(s)? {
            Decoded::Bytes(b) => b,
            Decoded::Image { .. } => return Err(Fault::Malformed("object stream is not data")),
        };
        let mut lx = Lexer::new(&data, 0);
        let mut index = Vec::with_capacity(n);
        for _ in 0..n {
            let (Tok::Scalar(Obj::Int(a)), Tok::Scalar(Obj::Int(b))) = (lx.next_tok()?, lx.next_tok()?) else {
                break;
            };
            if let (Ok(a), Ok(b)) = (u32::try_from(a), usize::try_from(b)) {
                index.push((a, b));
            }
        }
        let rc = Rc::new(ObjStm { data, index, first });
        self.objstm.borrow_mut().insert(stm, rc.clone());
        Ok(rc)
    }

    /// Rebuilds the object index by scanning the file, then finds a trailer or a catalog.
    fn reconstruct(&mut self) -> Res<()> {
        self.reconstructed = true;
        self.issues.borrow_mut().add("xref_reconstructed", Severity::Warn, None, 1, "cross-reference data unusable; objects found by scanning");
        let scanned = scan_objects(self.buf);
        self.xref.clear();
        for (&num, &off) in &scanned {
            self.xref.insert(num, XEntry::Offset(off));
        }
        *self.scanned.borrow_mut() = Some(scanned);
        self.cache.borrow_mut().clear();
        // Prefer the last trailer that names a Root.
        let mut found: Option<Dict> = None;
        let mut from = 0usize;
        while let Some(p) = find(self.buf, b"trailer", from) {
            from = p + 7;
            let mut lx = Lexer::new(self.buf, p + 7);
            if let Ok(Tok::DictOpen) = lx.next_tok() {
                if let Ok(d) = parse_dict_body(&mut lx, 0) {
                    if dict_get(&d, "Root").is_some() {
                        found = Some(d);
                    }
                }
            }
        }
        if let Some(d) = found {
            self.trailer = d;
        }
        if self.root_ref().is_none() {
            let catalog = self.find_catalog_by_scan();
            match catalog {
                Some(num) => {
                    self.trailer.retain(|(k, _)| k != b"Root");
                    self.trailer.push((b"Root".to_vec(), Obj::Ref(num, 0)));
                }
                None => return Err(Fault::Malformed("no catalog found")),
            }
        }
        Ok(())
    }

    fn find_catalog_by_scan(&self) -> Option<u32> {
        let nums: Vec<u32> = self.scanned_offsets().keys().copied().collect();
        let mut sorted = nums;
        sorted.sort_unstable();
        for num in sorted {
            if let Some(obj) = self.load_scanned(num) {
                if let Some(d) = obj.as_dict() {
                    if dict_get(d, "Type").and_then(Obj::as_name) == Some(b"Catalog") {
                        return Some(num);
                    }
                }
            }
        }
        None
    }

    /// Returns the cache usage for diagnostics and budget tests.
    pub fn resolved_count(&self) -> usize {
        self.cache.borrow().len()
    }
}

impl Obj {
    /// Numeric array of any length (for /Index, which may hold more than two values).
    pub fn as_nums_any(&self) -> Option<Vec<f64>> {
        let a = self.as_array()?;
        a.iter().map(Obj::as_f64).collect()
    }
}

/// Finds the byte offset named after the last `startxref` keyword.
fn find_startxref(buf: &[u8]) -> Res<usize> {
    let tail_start = buf.len().saturating_sub(4096);
    let mut found = None;
    let mut from = tail_start;
    while let Some(p) = find(buf, b"startxref", from) {
        found = Some(p);
        from = p + 9;
    }
    let p = found.ok_or(Fault::Malformed("no startxref"))?;
    let mut lx = Lexer::new(buf, p + 9);
    match lx.next_tok()? {
        Tok::Scalar(Obj::Int(n)) if n >= 0 => Ok(n as usize),
        _ => Err(Fault::Malformed("startxref offset")),
    }
}

/// Finds every `N G obj` in the file. Later definitions win, as in incremental updates.
fn scan_objects(buf: &[u8]) -> HashMap<u32, usize> {
    let mut map = HashMap::new();
    let mut from = 0usize;
    while let Some(p) = find(buf, b"obj", from) {
        from = p + 3;
        let after = buf.get(p + 3).copied();
        if after.is_some_and(|b| !(super::lexer::is_whitespace(b) || super::lexer::is_delimiter(b))) {
            continue;
        }
        // Walk back: whitespace, generation digits, whitespace, number digits.
        let mut q = p;
        let skip_ws_back = |mut q: usize| {
            while q > 0 && super::lexer::is_whitespace(buf[q - 1]) {
                q -= 1;
            }
            q
        };
        let digits_back = |mut q: usize| {
            while q > 0 && buf[q - 1].is_ascii_digit() {
                q -= 1;
            }
            q
        };
        q = skip_ws_back(q);
        let gen_end = q;
        q = digits_back(q);
        if q == gen_end {
            continue;
        }
        let gen_start = q;
        let before_gen = skip_ws_back(q);
        if before_gen == q {
            continue;
        }
        let num_end = before_gen;
        let num_start = digits_back(num_end);
        if num_start == num_end || (num_start > 0 && !super::lexer::is_whitespace(buf[num_start - 1]) && !super::lexer::is_delimiter(buf[num_start - 1])) {
            continue;
        }
        let _ = gen_start;
        if let Some(n) = std::str::from_utf8(&buf[num_start..num_end]).ok().and_then(|s| s.parse::<u32>().ok()) {
            map.insert(n, num_start);
        }
    }
    map
}

/// Byte position of `needle` at or after `from`.
pub fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() || needle.is_empty() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}
