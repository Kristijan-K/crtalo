//! Bounded ZIP reader tests: stored/deflated reads and hostile archive shapes.

use std::path::PathBuf;

use super::super::part::{PartSource, MAX_PART_BYTES};
use super::super::zip::ZipSource;

struct Part<'a> {
    name: &'a str,
    data: &'a [u8],
    deflated: bool,
    flags: u16,
    method: Option<u16>,
    crc: Option<u32>,
    declared_size: Option<u32>,
}

impl<'a> Part<'a> {
    fn stored(name: &'a str, data: &'a [u8]) -> Self {
        Self {
            name,
            data,
            deflated: false,
            flags: 0,
            method: None,
            crc: None,
            declared_size: None,
        }
    }
    fn deflated(name: &'a str, data: &'a [u8]) -> Self {
        Self { deflated: true, ..Self::stored(name, data) }
    }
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

fn build_zip(parts: &[Part<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for part in parts {
        let payload = if part.deflated {
            miniz_oxide::deflate::compress_to_vec(part.data, 6)
        } else {
            part.data.to_vec()
        };
        let method = part.method.unwrap_or(if part.deflated { 8 } else { 0 });
        let crc = part.crc.unwrap_or_else(|| crc32(part.data));
        let declared = part.declared_size.unwrap_or(part.data.len() as u32);
        let offset = out.len() as u32;
        let name = part.name.as_bytes();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&part.flags.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&declared.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&payload);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&part.flags.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        central.extend_from_slice(&declared.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crtalo-si-fixtures/tests/fixtures/smart_import")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

#[test]
fn reads_stored_and_deflated_parts_and_reports_missing() {
    let zip = build_zip(&[
        Part::stored("_rels/.rels", b"stored bytes"),
        Part::deflated("ppt/presentation.xml", b"<presentation>hello</presentation>"),
    ]);
    let source = ZipSource::new(&zip).unwrap();
    assert_eq!(source.read_part("_rels/.rels").unwrap().unwrap(), b"stored bytes");
    assert_eq!(
        source.read_part("ppt/presentation.xml").unwrap().unwrap(),
        b"<presentation>hello</presentation>"
    );
    assert_eq!(source.read_part("ppt/missing.xml").unwrap(), None);
}

#[test]
fn duplicate_and_unsafe_names_are_refused() {
    let duplicate = build_zip(&[
        Part::stored("ppt/slide1.xml", b"one"),
        Part::stored("./ppt/slide1.xml", b"two"),
    ]);
    assert_eq!(ZipSource::new(&duplicate).err().unwrap().code, "duplicate_part");

    let escape = build_zip(&[Part::stored("../secret.xml", b"x")]);
    assert_eq!(ZipSource::new(&escape).err().unwrap().code, "part_escapes_root");

    let backslash = build_zip(&[Part::stored("ppt\\slide1.xml", b"x")]);
    assert_eq!(ZipSource::new(&backslash).err().unwrap().code, "unsafe_part_name");
}

#[test]
fn encrypted_unsupported_method_and_zip64_are_refused() {
    let mut encrypted = Part::stored("ppt/a.xml", b"x");
    encrypted.flags = 1;
    assert_eq!(ZipSource::new(&build_zip(&[encrypted])).err().unwrap().code, "encrypted_part");

    let mut method = Part::stored("ppt/a.xml", b"x");
    method.method = Some(12);
    assert_eq!(ZipSource::new(&build_zip(&[method])).err().unwrap().code, "unsupported_compression");

    let mut zip64 = build_zip(&[Part::stored("ppt/a.xml", b"x")]);
    let end = zip64.len() - 22;
    zip64[end + 10..end + 12].copy_from_slice(&u16::MAX.to_le_bytes());
    zip64[end + 8..end + 10].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(ZipSource::new(&zip64).err().unwrap().code, "unsupported_zip64");
}

#[test]
fn declared_size_and_crc_are_enforced() {
    let huge = Part {
        declared_size: Some((MAX_PART_BYTES + 1) as u32),
        ..Part::stored("ppt/big.xml", b"x")
    };
    assert_eq!(ZipSource::new(&build_zip(&[huge])).err().unwrap().code, "budget_exceeded");

    let wrong_size = Part {
        declared_size: Some(2),
        ..Part::stored("ppt/a.xml", b"abc")
    };
    let zip = build_zip(&[wrong_size]);
    let source = ZipSource::new(&zip).unwrap();
    assert_eq!(source.read("ppt/a.xml").unwrap_err().code, "size_mismatch");

    let wrong_crc = Part {
        crc: Some(0),
        ..Part::stored("ppt/a.xml", b"abc")
    };
    let zip = build_zip(&[wrong_crc]);
    let source = ZipSource::new(&zip).unwrap();
    assert_eq!(source.read("ppt/a.xml").unwrap_err().code, "crc_mismatch");

    // A forged smaller declaration for deflated data must not inflate unbounded.
    let big = vec![b'a'; 100_000];
    let bomb = Part {
        declared_size: Some(10),
        ..Part::deflated("ppt/bomb.xml", &big)
    };
    let zip = build_zip(&[bomb]);
    let source = ZipSource::new(&zip).unwrap();
    let code = source.read("ppt/bomb.xml").unwrap_err().code;
    assert!(matches!(code, "budget_exceeded" | "corrupt_part" | "size_mismatch"), "{code}");
}

#[test]
fn truncated_or_corrupt_archive_is_refused() {
    assert_eq!(ZipSource::new(b"not a zip").err().unwrap().code, "malformed_zip");
    let mut zip = build_zip(&[Part::stored("ppt/a.xml", b"x")]);
    zip.truncate(zip.len() / 2);
    assert_eq!(ZipSource::new(&zip).err().unwrap().code, "malformed_zip");

    let mut bad_local = build_zip(&[Part::stored("ppt/a.xml", b"x")]);
    bad_local[0] = b'X';
    let source = ZipSource::new(&bad_local).unwrap();
    assert_eq!(source.read("ppt/a.xml").unwrap_err().code, "malformed_zip");
}

#[test]
fn actual_pptx_fixture_zip_is_readable() {
    let bytes = fixture("deck-basic.pptx");
    let source = ZipSource::new(&bytes).unwrap();
    let presentation = source.read_part("ppt/presentation.xml").unwrap().unwrap();
    assert!(std::str::from_utf8(&presentation).unwrap().contains("sldIdLst"));
    assert!(source.read_part("ppt/media/image1.png").unwrap().unwrap().starts_with(b"\x89PNG"));
    assert_eq!(source.read_part("ppt/nope.xml").unwrap(), None);
}
