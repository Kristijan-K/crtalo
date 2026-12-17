//! Bounded ZIP reader for OPC packages (§4.2, F06). Parses the central directory from the blob
//! without trusting declared sizes for allocation, validates member names and local headers,
//! rejects links, encryption and duplicate normalized names, and streams deflate output through
//! the job budget so an archive bomb stops with a named limit.

use super::super::api::BlobStore;
use super::super::budget::{Budget, Resource};
use super::super::types::{BlobId, CancelFlag, Fault};
use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};
use std::collections::{BTreeMap, HashSet};

const EOCD_SIG: &[u8; 4] = b"PK\x05\x06";
const CENTRAL_SIG: &[u8; 4] = b"PK\x01\x02";
const LOCAL_SIG: &[u8; 4] = b"PK\x03\x04";
const EOCD_MIN: usize = 22;
const CENTRAL_FIXED: usize = 46;
const LOCAL_FIXED: usize = 30;
const MAX_COMMENT: usize = 65_535;
/// Ceiling for the central directory bytes read into memory. The 20,000-member budget fits well
/// below this; it stops a malformed directory from asking for a huge allocation.
const MAX_CENTRAL_DIR: u64 = 64 * 1024 * 1024;
const INFLATE_CHUNK: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub name: String,
    raw_name: Vec<u8>,
    flags: u16,
    method: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    local_offset: u64,
}

pub(super) struct ZipReader<'a> {
    blobs: &'a dyn BlobStore,
    blob: BlobId,
    file_len: u64,
    central_offset: u64,
    pub entries: BTreeMap<String, Entry>,
}

impl<'a> ZipReader<'a> {
    pub(super) fn open(
        blobs: &'a dyn BlobStore,
        blob: BlobId,
        budget: &Budget,
        cancel: &CancelFlag,
    ) -> Result<ZipReader<'a>, Fault> {
        if cancel.is_set() {
            return Err(Fault::Cancelled);
        }
        let file_len = blobs.len(blob)?;
        if file_len > budget.limits().snapshot_file {
            return Err(Fault::Budget(format!(
                "the package is larger than the snapshot limit of {} bytes",
                budget.limits().snapshot_file
            )));
        }
        if file_len < EOCD_MIN as u64 {
            return Err(Fault::Malformed(
                "the file is too small to be a ZIP package".into(),
            ));
        }
        let tail_len = file_len.min((EOCD_MIN + MAX_COMMENT) as u64) as usize;
        let tail_offset = file_len - tail_len as u64;
        let tail = read_range(blobs, blob, tail_offset, tail_len, cancel)?;
        let eocd = find_eocd(&tail)
            .ok_or_else(|| Fault::Malformed("the ZIP end directory is missing".into()))?;
        let eocd_global = tail_offset + eocd as u64;
        let fields = &tail[eocd..];
        let disk = u16::from_le_bytes([fields[4], fields[5]]);
        let central_disk = u16::from_le_bytes([fields[6], fields[7]]);
        let entries_disk = u16::from_le_bytes([fields[8], fields[9]]);
        let entries_total = u16::from_le_bytes([fields[10], fields[11]]);
        let central_size =
            u32::from_le_bytes([fields[12], fields[13], fields[14], fields[15]]) as u64;
        let central_offset =
            u32::from_le_bytes([fields[16], fields[17], fields[18], fields[19]]) as u64;
        if disk != 0 || central_disk != 0 || entries_disk != entries_total {
            return Err(Fault::Malformed(
                "multi-disk ZIP packages are not supported".into(),
            ));
        }
        if entries_total == u16::MAX
            || central_size == u64::from(u32::MAX)
            || central_offset == u64::from(u32::MAX)
        {
            return Err(Fault::Unsupported(
                "ZIP64 packages are not supported".into(),
            ));
        }
        let members = u64::from(entries_total);
        if members > budget.limits().package_members {
            return Err(Fault::Budget(format!(
                "package members would exceed the limit of {}",
                budget.limits().package_members
            )));
        }
        if central_size > MAX_CENTRAL_DIR {
            return Err(Fault::Budget(format!(
                "the ZIP central directory exceeds the limit of {MAX_CENTRAL_DIR} bytes"
            )));
        }
        let central_end = central_offset
            .checked_add(central_size)
            .ok_or_else(|| Fault::Malformed("the ZIP central directory range overflows".into()))?;
        if central_end > eocd_global || central_end > file_len {
            return Err(Fault::Malformed(
                "the ZIP central directory lies outside the file".into(),
            ));
        }
        let central = read_range(
            blobs,
            blob,
            central_offset,
            usize::try_from(central_size)
                .map_err(|_| Fault::Malformed("the ZIP central directory is too large".into()))?,
            cancel,
        )?;
        let mut entries = BTreeMap::new();
        let mut names: HashSet<String> = HashSet::new();
        let mut local_offsets: HashSet<u64> = HashSet::new();
        let mut pos = 0usize;
        let mut charged: u64 = 0;
        for index in 0..usize::from(entries_total) {
            if cancel.is_set() {
                budget.release(Resource::Members, charged);
                return Err(Fault::Cancelled);
            }
            if pos + CENTRAL_FIXED > central.len() {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(format!(
                    "the ZIP central directory ended before member {}",
                    index + 1
                )));
            }
            let fixed = &central[pos..pos + CENTRAL_FIXED];
            if &fixed[0..4] != CENTRAL_SIG {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(
                    "a ZIP central directory entry has a bad signature".into(),
                ));
            }
            let flags = u16::from_le_bytes([fixed[8], fixed[9]]);
            let method = u16::from_le_bytes([fixed[10], fixed[11]]);
            let crc = u32::from_le_bytes([fixed[16], fixed[17], fixed[18], fixed[19]]);
            let comp_size = u32::from_le_bytes([fixed[20], fixed[21], fixed[22], fixed[23]]) as u64;
            let uncomp_size =
                u32::from_le_bytes([fixed[24], fixed[25], fixed[26], fixed[27]]) as u64;
            let name_len = usize::from(u16::from_le_bytes([fixed[28], fixed[29]]));
            let extra_len = usize::from(u16::from_le_bytes([fixed[30], fixed[31]]));
            let comment_len = usize::from(u16::from_le_bytes([fixed[32], fixed[33]]));
            let disk_start = u16::from_le_bytes([fixed[34], fixed[35]]);
            let external_attrs = u32::from_le_bytes([fixed[38], fixed[39], fixed[40], fixed[41]]);
            let local_offset =
                u32::from_le_bytes([fixed[42], fixed[43], fixed[44], fixed[45]]) as u64;
            let record_len = CENTRAL_FIXED + name_len + extra_len + comment_len;
            if pos + record_len > central.len() {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(
                    "a ZIP central directory entry is truncated".into(),
                ));
            }
            let raw_name = central[pos + CENTRAL_FIXED..pos + CENTRAL_FIXED + name_len].to_vec();
            let name_text = std::str::from_utf8(&raw_name)
                .map_err(|_| Fault::Malformed("a ZIP member name is not valid UTF-8".into()));
            let name_text = match name_text {
                Ok(name) => name,
                Err(fault) => {
                    budget.release(Resource::Members, charged);
                    return Err(fault);
                }
            };
            if flags & 0x0001 != 0 || flags & 0x0040 != 0 {
                budget.release(Resource::Members, charged);
                return Err(Fault::Refused(
                    "encrypted ZIP packages are refused; save an unencrypted copy".into(),
                ));
            }
            if disk_start != 0 {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(
                    "multi-disk ZIP packages are not supported".into(),
                ));
            }
            if comp_size == u64::from(u32::MAX)
                || uncomp_size == u64::from(u32::MAX)
                || local_offset == u64::from(u32::MAX)
            {
                budget.release(Resource::Members, charged);
                return Err(Fault::Unsupported("ZIP64 members are not supported".into()));
            }
            if !matches!(method, 0 | 8) {
                budget.release(Resource::Members, charged);
                return Err(Fault::Unsupported(format!(
                    "ZIP compression method {method} is not supported"
                )));
            }
            let (name, is_dir) = match normalize_member_name(name_text) {
                Ok(pair) => pair,
                Err(fault) => {
                    budget.release(Resource::Members, charged);
                    return Err(fault);
                }
            };
            // Unix symlink mode lives in the high 16 bits of external attributes.
            let unix_mode = (external_attrs >> 16) & 0xffff;
            if unix_mode & 0o170000 == 0o120000 {
                budget.release(Resource::Members, charged);
                return Err(Fault::Refused("ZIP link entries are refused".into()));
            }
            if is_dir && (comp_size != 0 || uncomp_size != 0) {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(
                    "a ZIP directory entry carries file data".into(),
                ));
            }
            let dedup_key = name.to_ascii_lowercase();
            if !names.insert(dedup_key) {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(format!(
                    "the package has a duplicate member name: {name}"
                )));
            }
            if local_offset >= central_offset || local_offset >= file_len {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(
                    "a ZIP member starts outside the member area".into(),
                ));
            }
            if comp_size > file_len || local_offset.checked_add(comp_size).is_none() {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(
                    "a ZIP member extends past the end of the file".into(),
                ));
            }
            if !local_offsets.insert(local_offset) {
                budget.release(Resource::Members, charged);
                return Err(Fault::Malformed(
                    "two ZIP members share one local header".into(),
                ));
            }
            if let Err(fault) = budget.charge(Resource::Members, 1) {
                budget.release(Resource::Members, charged);
                return Err(fault);
            }
            charged += 1;
            pos += record_len;
            if !is_dir {
                entries.insert(
                    name.clone(),
                    Entry {
                        name,
                        raw_name,
                        flags,
                        method,
                        crc32: crc,
                        comp_size,
                        uncomp_size,
                        local_offset,
                    },
                );
            }
        }
        if pos != central.len() {
            budget.release(Resource::Members, charged);
            return Err(Fault::Malformed(
                "the ZIP central directory has trailing bytes".into(),
            ));
        }
        Ok(ZipReader {
            blobs,
            blob,
            file_len,
            central_offset,
            entries,
        })
    }

    pub(super) fn read_entry(
        &self,
        name: &str,
        budget: &Budget,
        cancel: &CancelFlag,
    ) -> Result<Option<Vec<u8>>, Fault> {
        if cancel.is_set() {
            return Err(Fault::Cancelled);
        }
        let Some(entry) = self.entries.get(name) else {
            return Ok(None);
        };
        let limits = budget.limits();
        if entry.local_offset + LOCAL_FIXED as u64 > self.central_offset {
            return Err(Fault::Malformed(
                "a ZIP member local header overlaps the central directory".into(),
            ));
        }
        let fixed = read_range(
            self.blobs,
            self.blob,
            entry.local_offset,
            LOCAL_FIXED,
            cancel,
        )?;
        if &fixed[0..4] != LOCAL_SIG {
            return Err(Fault::Malformed(
                "a ZIP member has a bad local header".into(),
            ));
        }
        let flags = u16::from_le_bytes([fixed[6], fixed[7]]);
        let method = u16::from_le_bytes([fixed[8], fixed[9]]);
        let name_len = u64::from(u16::from_le_bytes([fixed[26], fixed[27]]));
        let extra_len = u64::from(u16::from_le_bytes([fixed[28], fixed[29]]));
        if flags & 0x0001 != 0 || flags & 0x0040 != 0 {
            return Err(Fault::Refused("encrypted ZIP packages are refused".into()));
        }
        if method != entry.method || flags & 0x0800 != entry.flags & 0x0800 {
            return Err(Fault::Malformed(
                "a ZIP member's local header disagrees with its directory entry".into(),
            ));
        }
        let local_name_len = usize::try_from(name_len)
            .map_err(|_| Fault::Malformed("a ZIP member name is too long".into()))?;
        if local_name_len != entry.raw_name.len() {
            return Err(Fault::Malformed(
                "a ZIP member's local name length disagrees with its directory entry".into(),
            ));
        }
        let local_name = read_range(
            self.blobs,
            self.blob,
            entry.local_offset + LOCAL_FIXED as u64,
            local_name_len,
            cancel,
        )?;
        if local_name != entry.raw_name {
            return Err(Fault::Malformed(
                "a ZIP member's local name disagrees with its directory entry".into(),
            ));
        }
        let data_offset = entry
            .local_offset
            .checked_add(LOCAL_FIXED as u64)
            .and_then(|v| v.checked_add(name_len))
            .and_then(|v| v.checked_add(extra_len))
            .ok_or_else(|| Fault::Malformed("a ZIP member offset overflows".into()))?;
        let data_end = data_offset
            .checked_add(entry.comp_size)
            .ok_or_else(|| Fault::Malformed("a ZIP member length overflows".into()))?;
        if data_end > self.central_offset || data_end > self.file_len {
            return Err(Fault::Malformed(
                "a ZIP member's data overlaps the central directory or file end".into(),
            ));
        }
        let comp_len = usize::try_from(entry.comp_size)
            .map_err(|_| Fault::Malformed("a ZIP member is too large".into()))?;
        let compressed = read_range(self.blobs, self.blob, data_offset, comp_len, cancel)?;
        let xml = is_xml_name(name);
        let bytes = match entry.method {
            0 => {
                if entry.comp_size != entry.uncomp_size {
                    return Err(Fault::Malformed(
                        "a stored ZIP member declares different sizes".into(),
                    ));
                }
                if xml && entry.comp_size > limits.xml_part {
                    return Err(Fault::Budget(format!(
                        "XML part {name} is larger than the limit of {} bytes",
                        limits.xml_part
                    )));
                }
                budget.charge(Resource::Inflated, entry.comp_size)?;
                compressed
            }
            8 => inflate_member(
                &compressed,
                name,
                xml,
                limits.xml_part,
                limits.unit_nodes,
                budget,
                cancel,
            )?,
            _ => {
                return Err(Fault::Unsupported(format!(
                    "ZIP compression method {} is not supported",
                    entry.method
                )));
            }
        };
        if bytes.len() as u64 != entry.uncomp_size {
            return Err(Fault::Malformed(format!(
                "member {name} inflated to {} bytes, not the declared {}",
                bytes.len(),
                entry.uncomp_size
            )));
        }
        if crc32(&bytes) != entry.crc32 {
            return Err(Fault::Malformed(format!(
                "member {name} failed its CRC check"
            )));
        }
        Ok(Some(bytes))
    }
}

fn is_xml_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".xml") || lower.ends_with(".rels")
}

fn normalize_member_name(name: &str) -> Result<(String, bool), Fault> {
    if name.is_empty()
        || name.len() > 4096
        || name.contains('\0')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(char::is_control)
    {
        return Err(Fault::Malformed(format!("unsafe ZIP member name {name:?}")));
    }
    let is_dir = name.ends_with('/');
    let body = if is_dir {
        name.strip_suffix('/').unwrap_or(name)
    } else {
        name
    };
    if body.starts_with('/') || body.is_empty() {
        return Err(Fault::Malformed(format!("unsafe ZIP member name {name:?}")));
    }
    for segment in body.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Fault::Malformed(format!("unsafe ZIP member name {name:?}")));
        }
        reject_percent_traversal(segment, name)?;
    }
    Ok((body.to_owned(), is_dir))
}

fn reject_percent_traversal(segment: &str, full: &str) -> Result<(), Fault> {
    let lower = segment.to_ascii_lowercase();
    if lower.contains("%2f") || lower.contains("%5c") {
        return Err(Fault::Malformed(format!("unsafe ZIP member name {full:?}")));
    }
    let decoded: String = {
        let bytes = segment.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%' && index + 2 < bytes.len() {
                let hi = (bytes[index + 1] as char).to_digit(16);
                let lo = (bytes[index + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push((hi * 16 + lo) as u8);
                    index += 3;
                    continue;
                }
            }
            out.push(bytes[index]);
            index += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    if decoded == "." || decoded == ".." || decoded.contains('/') || decoded.contains('\\') {
        return Err(Fault::Malformed(format!("unsafe ZIP member name {full:?}")));
    }
    Ok(())
}

fn find_eocd(tail: &[u8]) -> Option<usize> {
    if tail.len() < EOCD_MIN {
        return None;
    }
    for index in (0..=tail.len() - EOCD_MIN).rev() {
        if &tail[index..index + 4] == EOCD_SIG {
            let comment_len = usize::from(u16::from_le_bytes([tail[index + 20], tail[index + 21]]));
            if index + EOCD_MIN + comment_len == tail.len() {
                return Some(index);
            }
        }
    }
    None
}

fn read_range(
    blobs: &dyn BlobStore,
    blob: BlobId,
    offset: u64,
    len: usize,
    cancel: &CancelFlag,
) -> Result<Vec<u8>, Fault> {
    if cancel.is_set() {
        return Err(Fault::Cancelled);
    }
    let mut out = vec![0u8; len];
    let mut filled = 0usize;
    while filled < len {
        if cancel.is_set() {
            return Err(Fault::Cancelled);
        }
        let read = blobs.read_at(blob, offset + filled as u64, &mut out[filled..])?;
        if read == 0 {
            return Err(Fault::Malformed("the package is truncated".into()));
        }
        if read > len - filled {
            return Err(Fault::Internal(
                "a blob read returned more bytes than requested".into(),
            ));
        }
        filled += read;
    }
    Ok(out)
}

fn inflate_member(
    compressed: &[u8],
    name: &str,
    xml: bool,
    xml_part_limit: u64,
    _node_limit: u64,
    budget: &Budget,
    cancel: &CancelFlag,
) -> Result<Vec<u8>, Fault> {
    let mut state = InflateState::new_boxed(DataFormat::Raw);
    let mut output: Vec<u8> = Vec::new();
    let mut input = compressed;
    let mut chunk = vec![0u8; INFLATE_CHUNK];
    let mut produced: u64 = 0;
    loop {
        if cancel.is_set() {
            return Err(Fault::Cancelled);
        }
        if input.is_empty() {
            return Err(Fault::Malformed(format!(
                "member {name} has a truncated deflate stream"
            )));
        }
        let before_in = input.len();
        let result = inflate(&mut state, input, &mut chunk, MZFlush::None);
        let consumed = result.bytes_consumed;
        let written = result.bytes_written;
        if consumed > before_in || written > chunk.len() {
            return Err(Fault::Internal(
                "the inflater reported impossible progress".into(),
            ));
        }
        input = &input[consumed..];
        if written > 0 {
            let next = produced
                .checked_add(written as u64)
                .ok_or_else(|| Fault::Budget("inflated package bytes overflow".into()))?;
            if xml && next > xml_part_limit {
                return Err(Fault::Budget(format!(
                    "XML part {name} is larger than the limit of {xml_part_limit} bytes"
                )));
            }
            budget.charge(Resource::Inflated, written as u64)?;
            output.extend_from_slice(&chunk[..written]);
            produced = next;
        }
        match result.status {
            Ok(MZStatus::StreamEnd) => {
                if !input.is_empty() {
                    return Err(Fault::Malformed(format!(
                        "member {name} has trailing bytes after its deflate stream"
                    )));
                }
                return Ok(output);
            }
            Ok(MZStatus::Ok) => {
                if consumed == 0 && written == 0 {
                    return Err(Fault::Malformed(format!(
                        "member {name} has a stalled deflate stream"
                    )));
                }
            }
            Ok(MZStatus::NeedDict) => {
                return Err(Fault::Malformed(format!(
                    "member {name} needs a preset dictionary"
                )));
            }
            Err(MZError::Buf) => {
                return Err(Fault::Malformed(format!(
                    "member {name} has a truncated deflate stream"
                )));
            }
            Err(_) => {
                return Err(Fault::Malformed(format!(
                    "member {name} has an invalid deflate stream"
                )));
            }
        }
    }
}

/// CRC-32 (IEEE) used by ZIP members. Small table-driven implementation; no extra dependency.
pub(super) fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut i = 0usize;
        while i < 256 {
            let mut c = i as u32;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                bit += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    let mut c = 0xFFFF_FFFFu32;
    for &byte in bytes {
        c = TABLE[((c ^ u32::from(byte)) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}
