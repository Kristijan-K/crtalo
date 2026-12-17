//! Bounded ZIP reader for `.pptx` package bytes (Smart Import §4.2/§5.1).
//!
//! Minimal ZIP support with no new dependencies: central-directory lookup, stored and
//! deflated entries through `miniz_oxide` (already a direct dependency), and hard limits
//! before any allocation or inflation. Duplicate, unsafe, encrypted, ZIP64 and oversized
//! archives are refused with stable error codes. Every entry is CRC-checked and its
//! inflated length must equal the central-directory declaration.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::error::PptxError;
use super::part::{normalize, PartSource, MAX_PARTS, MAX_PART_BYTES, MAX_TOTAL_BYTES};

const EOCD_SIG: [u8; 4] = *b"PK\x05\x06";
const CENTRAL_SIG: [u8; 4] = *b"PK\x01\x02";
const LOCAL_SIG: [u8; 4] = *b"PK\x03\x04";
const MAX_COMMENT: usize = 65_535;

#[derive(Debug, Clone, Copy)]
struct Entry {
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_offset: u64,
}

/// Read-only view over in-memory ZIP bytes. Part names are normalized package paths.
pub struct ZipSource<'a> {
    data: &'a [u8],
    entries: HashMap<String, Entry>,
    cache: RefCell<HashMap<String, Vec<u8>>>,
    inflated: Cell<usize>,
}

impl<'a> ZipSource<'a> {
    /// Indexes the central directory. Does not inflate any entry.
    pub fn new(data: &'a [u8]) -> Result<Self, PptxError> {
        let eocd = find_eocd(data)?;
        let disk = le16(data, eocd + 4)?;
        let cd_disk = le16(data, eocd + 6)?;
        let on_disk = le16(data, eocd + 8)?;
        let total = le16(data, eocd + 10)?;
        let cd_size = le32(data, eocd + 12)? as u64;
        let cd_offset = le32(data, eocd + 16)? as u64;
        if disk != 0 || cd_disk != 0 {
            return Err(PptxError::new("malformed_zip", "multi-disk archive"));
        }
        if on_disk != total {
            return Err(PptxError::new("malformed_zip", "central directory count mismatch"));
        }
        if total == u16::MAX || cd_size == u64::from(u32::MAX) || cd_offset == u64::from(u32::MAX) {
            return Err(PptxError::new("unsupported_zip64", "ZIP64 archive"));
        }
        let count = usize::from(total);
        if count > MAX_PARTS {
            return Err(PptxError::new("budget_exceeded", "archive entry count"));
        }
        let end = cd_offset
            .checked_add(cd_size)
            .ok_or_else(|| PptxError::new("malformed_zip", "central directory overflow"))?;
        if end > data.len() as u64 || end > eocd as u64 {
            return Err(PptxError::new("malformed_zip", "central directory outside archive"));
        }
        let mut pos = usize::try_from(cd_offset).map_err(|_| PptxError::new("malformed_zip", "offset"))?;
        let cd_end = usize::try_from(end).map_err(|_| PptxError::new("malformed_zip", "offset"))?;
        let mut entries = HashMap::new();
        let mut declared_total: u64 = 0;
        for _ in 0..count {
            if pos.checked_add(46).is_none_or(|p| p > cd_end) {
                return Err(PptxError::new("malformed_zip", "truncated central directory"));
            }
            if data[pos..pos + 4] != CENTRAL_SIG {
                return Err(PptxError::new("malformed_zip", "central directory signature"));
            }
            let flags = le16(data, pos + 8)?;
            let method = le16(data, pos + 10)?;
            let crc32 = le32(data, pos + 16)?;
            let compressed_size = le32(data, pos + 20)? as u64;
            let uncompressed_size = le32(data, pos + 24)? as u64;
            let name_len = usize::from(le16(data, pos + 28)?);
            let extra_len = usize::from(le16(data, pos + 30)?);
            let comment_len = usize::from(le16(data, pos + 32)?);
            let local_offset = le32(data, pos + 42)? as u64;
            let name_start = pos + 46;
            let name_end = name_start
                .checked_add(name_len)
                .ok_or_else(|| PptxError::new("malformed_zip", "name overflow"))?;
            let entry_end = name_end
                .checked_add(extra_len)
                .and_then(|v| v.checked_add(comment_len))
                .ok_or_else(|| PptxError::new("malformed_zip", "entry overflow"))?;
            if entry_end > cd_end {
                return Err(PptxError::new("malformed_zip", "truncated central entry"));
            }
            if compressed_size == u64::from(u32::MAX) || uncompressed_size == u64::from(u32::MAX) || local_offset == u64::from(u32::MAX) {
                return Err(PptxError::new("unsupported_zip64", "ZIP64 entry"));
            }
            let raw_name = std::str::from_utf8(&data[name_start..name_end])
                .map_err(|_| PptxError::new("malformed_zip", "part name is not UTF-8"))?;
            pos = entry_end;
            if raw_name.ends_with('/') {
                continue; // directory entry
            }
            if flags & 0x0001 != 0 {
                return Err(PptxError::new("encrypted_part", raw_name));
            }
            if method != 0 && method != 8 {
                return Err(PptxError::new("unsupported_compression", format!("method {method} for {raw_name}")));
            }
            let normalized = normalize(raw_name)?;
            if entries.contains_key(&normalized) {
                return Err(PptxError::new("duplicate_part", normalized));
            }
            if uncompressed_size > MAX_PART_BYTES as u64 {
                return Err(PptxError::new("budget_exceeded", format!("part {normalized} declared too large")));
            }
            declared_total = declared_total
                .checked_add(uncompressed_size)
                .ok_or_else(|| PptxError::new("budget_exceeded", "archive size"))?;
            // Checked above via declared_total on each entry. A forged smaller declaration is
            // caught by the inflation limit and exact-length check below.
            if declared_total > MAX_TOTAL_BYTES as u64 {
                return Err(PptxError::new("budget_exceeded", "archive inflated size"));
            }
            entries.insert(
                normalized,
                Entry {
                    method,
                    crc32,
                    compressed_size,
                    uncompressed_size,
                    local_offset,
                },
            );
        }
        Ok(Self {
            data,
            entries,
            cache: RefCell::new(HashMap::new()),
            inflated: Cell::new(0),
        })
    }

    /// Reads one part's raw bytes. Missing parts return `Ok(None)`.
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>, PptxError> {
        let normalized = normalize(name)?;
        if let Some(hit) = self.cache.borrow().get(&normalized) {
            return Ok(Some(hit.clone()));
        }
        let Some(entry) = self.entries.get(&normalized).copied() else {
            return Ok(None);
        };
        let local = usize::try_from(entry.local_offset)
            .map_err(|_| PptxError::new("malformed_zip", "local header offset"))?;
        if local.checked_add(30).is_none_or(|p| p > self.data.len()) {
            return Err(PptxError::new("malformed_zip", "truncated local header"));
        }
        if self.data[local..local + 4] != LOCAL_SIG {
            return Err(PptxError::new("malformed_zip", "local header signature"));
        }
        let name_len = usize::from(le16(self.data, local + 26)?);
        let extra_len = usize::from(le16(self.data, local + 28)?);
        let data_start = local
            .checked_add(30)
            .and_then(|v| v.checked_add(name_len))
            .and_then(|v| v.checked_add(extra_len))
            .ok_or_else(|| PptxError::new("malformed_zip", "local data offset"))?;
        let compressed_size = usize::try_from(entry.compressed_size)
            .map_err(|_| PptxError::new("malformed_zip", "compressed size"))?;
        let data_end = data_start
            .checked_add(compressed_size)
            .ok_or_else(|| PptxError::new("malformed_zip", "compressed data overflow"))?;
        if data_end > self.data.len() {
            return Err(PptxError::new("malformed_zip", "truncated compressed data"));
        }
        let compressed = &self.data[data_start..data_end];
        let expected = usize::try_from(entry.uncompressed_size)
            .map_err(|_| PptxError::new("budget_exceeded", "part size"))?;
        let next_total = self
            .inflated
            .get()
            .checked_add(expected)
            .ok_or_else(|| PptxError::new("budget_exceeded", "archive inflated size"))?;
        if next_total > MAX_TOTAL_BYTES {
            return Err(PptxError::new("budget_exceeded", "archive inflated size"));
        }
        let bytes = match entry.method {
            0 => {
                if compressed.len() != expected {
                    return Err(PptxError::new("size_mismatch", normalized));
                }
                compressed.to_vec()
            }
            8 => {
                // Limit to one byte beyond the declaration so forged sizes cannot inflate
                // unbounded; an exact output is checked immediately after.
                let limit = expected.saturating_add(1);
                let out = miniz_oxide::inflate::decompress_to_vec_with_limit(compressed, limit)
                    .map_err(|_| PptxError::new("corrupt_part", normalized.clone()))?;
                if out.len() != expected {
                    return Err(PptxError::new(
                        if out.len() > expected { "budget_exceeded" } else { "size_mismatch" },
                        normalized,
                    ));
                }
                out
            }
            _ => unreachable!("method checked at open"),
        };
        if crc32(&bytes) != entry.crc32 {
            return Err(PptxError::new("crc_mismatch", normalized));
        }
        self.inflated.set(next_total);
        self.cache.borrow_mut().insert(normalized, bytes.clone());
        Ok(Some(bytes))
    }
}

impl PartSource for ZipSource<'_> {
    fn read_part(&self, name: &str) -> Result<Option<Vec<u8>>, PptxError> {
        self.read(name)
    }
}

fn find_eocd(data: &[u8]) -> Result<usize, PptxError> {
    if data.len() < 22 {
        return Err(PptxError::new("malformed_zip", "too short"));
    }
    let min = data.len().saturating_sub(22 + MAX_COMMENT);
    let mut pos = data.len() - 22;
    loop {
        if data[pos..pos + 4] == EOCD_SIG {
            let comment_len = usize::from(le16(data, pos + 20)?);
            if pos + 22 + comment_len == data.len() {
                return Ok(pos);
            }
        }
        if pos == min {
            return Err(PptxError::new("malformed_zip", "end of central directory"));
        }
        pos -= 1;
    }
}

fn le16(data: &[u8], at: usize) -> Result<u16, PptxError> {
    let bytes = data
        .get(at..at + 2)
        .ok_or_else(|| PptxError::new("malformed_zip", "truncated field"))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn le32(data: &[u8], at: usize) -> Result<u32, PptxError> {
    let bytes = data
        .get(at..at + 4)
        .ok_or_else(|| PptxError::new("malformed_zip", "truncated field"))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}
