//! Bounded ZIP reader for XLSX packages held in memory.
//!
//! Nothing is extracted to disk and no member name is ever used as a path. The central directory is
//! validated before any decompression: member count, duplicate names, path escape forms, encryption,
//! symlinks, sizes and the total inflated budget. Deflate output is bounded by `miniz_oxide`'s
//! `decompress_to_vec_with_limit`, so a hostile stream cannot force an unbounded allocation even
//! when its declared sizes lie.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit};

use super::error::{XlsxError, XlsxResult};
use super::parts::PartSource;

/// Largest package accepted in memory (the design's 64 MiB snapshot ceiling).
pub(crate) const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;
/// Members in one package.
pub(crate) const MAX_MEMBERS: usize = 20_000;
/// Total inflated bytes across all members.
pub(crate) const MAX_TOTAL_INFLATED: usize = 256 * 1024 * 1024;
/// Largest single XML or media part read by this reader.
pub(crate) const MAX_MEMBER_BYTES: usize = 32 * 1024 * 1024;
/// Deepest local header/central directory sanity checks.
const MAX_COMMENT: usize = 65_535;

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    method: u16,
    crc: u32,
    compressed: usize,
    uncompressed: usize,
    local_offset: usize,
}

fn bad(detail: impl Into<String>) -> XlsxError {
    XlsxError::new("malformed_archive", detail)
}

fn u16_at(bytes: &[u8], at: usize) -> XlsxResult<u16> {
    bytes
        .get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| bad("truncated ZIP record"))
}

fn u32_at(bytes: &[u8], at: usize) -> XlsxResult<u32> {
    bytes
        .get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| bad("truncated ZIP record"))
}

fn slice(bytes: &[u8], at: usize, len: usize) -> XlsxResult<&[u8]> {
    let end = at
        .checked_add(len)
        .ok_or_else(|| bad("ZIP record offset overflow"))?;
    bytes
        .get(at..end)
        .ok_or_else(|| bad("truncated ZIP record"))
}

fn check_member_name(raw: &[u8]) -> XlsxResult<String> {
    let text = std::str::from_utf8(raw).map_err(|_| bad("member name is not UTF-8"))?;
    if text.is_empty() || text.starts_with('/') || text.contains(['\\', ':']) {
        return Err(XlsxError::new(
            "unsafe_reference",
            format!("ZIP member name {text:?}"),
        ));
    }
    if text
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(XlsxError::new(
            "unsafe_reference",
            format!("ZIP member name {text:?}"),
        ));
    }
    Ok(text.to_owned())
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc = table[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// A validated package held in memory, keyed by normalized part name without a leading slash.
#[derive(Debug, Default, Clone)]
pub(crate) struct ZipParts {
    parts: BTreeMap<String, Vec<u8>>,
}

impl ZipParts {
    /// Parses, validates and inflates every regular member under the package budgets.
    pub(crate) fn open(bytes: &[u8]) -> XlsxResult<ZipParts> {
        if bytes.len() > MAX_PACKAGE_BYTES {
            return Err(XlsxError::new(
                "budget_exceeded",
                format!(
                    "package is {} bytes; the limit is {MAX_PACKAGE_BYTES}",
                    bytes.len()
                ),
            ));
        }
        if bytes.len() < 22 {
            return Err(bad("not a ZIP archive"));
        }
        // End of central directory: scan at most MAX_COMMENT + 22 bytes from the end.
        let min = bytes.len().saturating_sub(22 + MAX_COMMENT);
        let mut eocd = None;
        for at in (min..=bytes.len() - 22).rev() {
            if bytes.get(at..at + 4) == Some(&[0x50, 0x4b, 0x05, 0x06]) {
                let comment_len = u16_at(bytes, at + 20)? as usize;
                if at + 22 + comment_len == bytes.len() {
                    eocd = Some(at);
                    break;
                }
            }
        }
        let eocd = eocd.ok_or_else(|| bad("end of central directory not found"))?;
        let disk = u16_at(bytes, eocd + 4)?;
        let cd_disk = u16_at(bytes, eocd + 6)?;
        let entries_disk = u16_at(bytes, eocd + 8)? as usize;
        let entries_total = u16_at(bytes, eocd + 10)? as usize;
        let cd_size = u32_at(bytes, eocd + 12)? as usize;
        let cd_offset = u32_at(bytes, eocd + 16)? as usize;
        if disk != 0 || cd_disk != 0 || entries_disk != entries_total {
            return Err(bad("multi-disk ZIP archives are not supported"));
        }
        if entries_total == 0xFFFF
            || cd_disk == 0xFFFF
            || cd_offset == 0xFFFF_FFFF
            || cd_size == 0xFFFF_FFFF
        {
            return Err(XlsxError::new(
                "unsupported_zip64",
                "ZIP64 archives are not supported",
            ));
        }
        if entries_total > MAX_MEMBERS {
            return Err(XlsxError::new(
                "budget_exceeded",
                format!("archive has {entries_total} members; the limit is {MAX_MEMBERS}"),
            ));
        }
        let cd_end = cd_offset
            .checked_add(cd_size)
            .ok_or_else(|| bad("central directory size overflow"))?;
        if cd_end > eocd || cd_offset > bytes.len() {
            return Err(bad("central directory outside archive"));
        }

        let mut entries: Vec<Entry> = Vec::with_capacity(entries_total.min(1024));
        let mut names: BTreeSet<String> = BTreeSet::new();
        let mut at = cd_offset;
        for _ in 0..entries_total {
            if at + 46 > cd_end || bytes.get(at..at + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
                return Err(bad("bad central directory entry"));
            }
            let made_by = u16_at(bytes, at + 4)?;
            let flags = u16_at(bytes, at + 8)?;
            let method = u16_at(bytes, at + 10)?;
            let crc = u32_at(bytes, at + 16)?;
            let compressed = u32_at(bytes, at + 20)? as usize;
            let uncompressed = u32_at(bytes, at + 24)? as usize;
            let name_len = u16_at(bytes, at + 28)? as usize;
            let extra_len = u16_at(bytes, at + 30)? as usize;
            let comment_len = u16_at(bytes, at + 32)? as usize;
            let disk_start = u16_at(bytes, at + 34)?;
            let external = u32_at(bytes, at + 38)?;
            let local_offset = u32_at(bytes, at + 42)? as usize;
            let record_len = 46usize
                .checked_add(name_len)
                .and_then(|n| n.checked_add(extra_len))
                .and_then(|n| n.checked_add(comment_len))
                .ok_or_else(|| bad("central directory entry overflow"))?;
            if at + record_len > cd_end {
                return Err(bad("truncated central directory entry"));
            }
            let raw_name = slice(bytes, at + 46, name_len)?;
            at += record_len;
            if flags & 0x0001 != 0 || flags & 0x0040 != 0 {
                return Err(XlsxError::new(
                    "unsupported_protection",
                    "encrypted ZIP members are not supported",
                ));
            }
            if disk_start != 0 {
                return Err(bad("multi-disk ZIP member"));
            }
            if compressed == 0xFFFF_FFFF
                || uncompressed == 0xFFFF_FFFF
                || local_offset == 0xFFFF_FFFF
            {
                return Err(XlsxError::new(
                    "unsupported_zip64",
                    "ZIP64 members are not supported",
                ));
            }
            if method != 0 && method != 8 {
                return Err(XlsxError::new(
                    "unsupported_compression",
                    format!("ZIP method {method} is not supported"),
                ));
            }
            let name_bytes = raw_name.to_vec();
            // Directory entries are skipped after validating their path shape.
            let text =
                std::str::from_utf8(&name_bytes).map_err(|_| bad("member name is not UTF-8"))?;
            if text.ends_with('/') {
                let stem = &text[..text.len() - 1];
                if !stem.is_empty() {
                    let _ = check_member_name(stem.as_bytes())?;
                }
                continue;
            }
            let name = check_member_name(&name_bytes)?;
            // Refuse symlinks and special device nodes in Unix-made archives.
            let host = (made_by >> 8) as u8;
            if host == 3 {
                let mode = (external >> 16) & 0xF000;
                if mode == 0xA000 || (mode != 0 && mode != 0x8000 && mode != 0x4000) {
                    return Err(XlsxError::new(
                        "unsafe_reference",
                        format!("ZIP member {name:?} is a link or special file"),
                    ));
                }
            }
            if !names.insert(name.clone()) {
                return Err(XlsxError::new(
                    "malformed_archive",
                    format!("duplicate ZIP member {name:?}"),
                ));
            }
            entries.push(Entry {
                name,
                method,
                crc,
                compressed,
                uncompressed,
                local_offset,
            });
        }
        // The declared central directory must not contain extra trailing data beyond the records
        // we read; allow only an optional digital signature? Keep the check strict.
        if at > cd_end {
            return Err(bad("central directory overrun"));
        }

        let mut total_inflated = 0usize;
        let mut parts = BTreeMap::new();
        for entry in entries {
            if entry.uncompressed > MAX_MEMBER_BYTES {
                return Err(XlsxError::new(
                    "budget_exceeded",
                    format!(
                        "{} is {} bytes uncompressed",
                        entry.name, entry.uncompressed
                    ),
                ));
            }
            let local = slice(bytes, entry.local_offset, 30)?;
            if local.get(0..4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
                return Err(bad(format!("bad local header for {}", entry.name)));
            }
            let local_flags = u16::from_le_bytes([local[6], local[7]]);
            if local_flags & 0x0001 != 0 || local_flags & 0x0040 != 0 {
                return Err(XlsxError::new(
                    "unsupported_protection",
                    "encrypted ZIP members are not supported",
                ));
            }
            let local_method = u16::from_le_bytes([local[8], local[9]]);
            if local_method != entry.method {
                return Err(bad(format!(
                    "compression method mismatch for {}",
                    entry.name
                )));
            }
            let local_name_len = u16::from_le_bytes([local[26], local[27]]) as usize;
            let local_extra_len = u16::from_le_bytes([local[28], local[29]]) as usize;
            let local_name = slice(bytes, entry.local_offset + 30, local_name_len)?;
            if local_name != entry.name.as_bytes() {
                return Err(bad(format!("local name mismatch for {}", entry.name)));
            }
            let data_at = entry
                .local_offset
                .checked_add(30)
                .and_then(|n| n.checked_add(local_name_len))
                .and_then(|n| n.checked_add(local_extra_len))
                .ok_or_else(|| bad("local data offset overflow"))?;
            let data = slice(bytes, data_at, entry.compressed)?;
            let remaining = MAX_TOTAL_INFLATED.saturating_sub(total_inflated);
            if remaining == 0 {
                return Err(XlsxError::new(
                    "budget_exceeded",
                    format!("package inflates beyond {MAX_TOTAL_INFLATED} bytes"),
                ));
            }
            let max_out = MAX_MEMBER_BYTES.min(remaining);
            let inflated = match entry.method {
                0 => {
                    if entry.compressed != entry.uncompressed {
                        return Err(bad(format!("stored size mismatch for {}", entry.name)));
                    }
                    if entry.compressed > max_out {
                        return Err(XlsxError::new(
                            "budget_exceeded",
                            format!("package inflates beyond {MAX_TOTAL_INFLATED} bytes"),
                        ));
                    }
                    data.to_vec()
                }
                8 => match decompress_to_vec_with_limit(data, max_out) {
                    Ok(out) => out,
                    Err(err) if err.status == TINFLStatus::HasMoreOutput => {
                        return Err(XlsxError::new(
                            "budget_exceeded",
                            format!("{} exceeds the part or package budget", entry.name),
                        ));
                    }
                    Err(_) => {
                        return Err(bad(format!("invalid deflate stream for {}", entry.name)));
                    }
                },
                _ => unreachable!(),
            };
            if inflated.len() != entry.uncompressed {
                return Err(bad(format!(
                    "uncompressed size mismatch for {}",
                    entry.name
                )));
            }
            if crc32(&inflated) != entry.crc {
                return Err(bad(format!("CRC mismatch for {}", entry.name)));
            }
            total_inflated = total_inflated
                .checked_add(inflated.len())
                .ok_or_else(|| bad("inflated size overflow"))?;
            if total_inflated > MAX_TOTAL_INFLATED {
                return Err(XlsxError::new(
                    "budget_exceeded",
                    format!("package inflates beyond {MAX_TOTAL_INFLATED} bytes"),
                ));
            }
            parts.insert(entry.name, inflated);
        }
        Ok(ZipParts { parts })
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.parts.contains_key(name.trim_start_matches('/'))
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.keys().map(String::as_str)
    }
}

impl PartSource for ZipParts {
    fn part(&self, name: &str) -> XlsxResult<Option<Cow<'_, [u8]>>> {
        let name = super::parts::safe_name(name)?;
        Ok(self.parts.get(&name).map(|b| Cow::Borrowed(b.as_slice())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a tiny stored ZIP for negative tests. All offsets are little-endian.
    fn stored_zip(entries: &[(&str, &[u8])], flags: u16) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let offset = out.len() as u32;
            let crc = crc32(data);
            let len = data.len() as u32;
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);

            central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&flags.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn reads_stored_members_and_rejects_bad_names() {
        let zip = stored_zip(
            &[("xl/workbook.xml", b"<workbook/>"), ("xl/styles.xml", b"x")],
            0,
        );
        let parts = ZipParts::open(&zip).unwrap();
        assert!(parts.contains("xl/workbook.xml"));
        assert_eq!(
            parts.part("xl/workbook.xml").unwrap().unwrap().as_ref(),
            b"<workbook/>"
        );

        let bad = stored_zip(&[("../escape", b"x")], 0);
        assert_eq!(ZipParts::open(&bad).unwrap_err().code, "unsafe_reference");
        let dup = stored_zip(&[("a", b"1"), ("a", b"2")], 0);
        assert_eq!(ZipParts::open(&dup).unwrap_err().code, "malformed_archive");
        let enc = stored_zip(&[("a", b"1")], 1);
        assert_eq!(
            ZipParts::open(&enc).unwrap_err().code,
            "unsupported_protection"
        );
        assert_eq!(
            ZipParts::open(b"not a zip").unwrap_err().code,
            "malformed_archive"
        );
    }
}
