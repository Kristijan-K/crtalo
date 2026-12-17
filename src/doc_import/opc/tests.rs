//! Hostile archive and OPC contract tests for F06.

use super::*;
use crate::doc_import::budget::{Limits, Resource};
use crate::doc_import::types::{BlobId, Fault, Format};
use std::collections::BTreeMap;

struct ZipSpec {
    entries: Vec<(String, Vec<u8>, u16, u16, u32)>, // name, bytes, method, flags, external attrs
    declared_uncomp: BTreeMap<String, u32>,
}

impl Default for ZipSpec {
    fn default() -> Self {
        ZipSpec {
            entries: Vec::new(),
            declared_uncomp: BTreeMap::new(),
        }
    }
}

impl ZipSpec {
    fn stored(mut self, name: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.entries.push((name.into(), bytes.into(), 0, 0, 0));
        self
    }

    fn deflated(mut self, name: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.entries.push((name.into(), bytes.into(), 8, 0, 0));
        self
    }

    fn raw(mut self, name: &str, bytes: Vec<u8>, method: u16, flags: u16, attrs: u32) -> Self {
        self.entries
            .push((name.into(), bytes, method, flags, attrs));
        self
    }

    fn build(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, bytes, method, flags, attrs) in &self.entries {
            let local_offset = out.len() as u32;
            let payload = if *method == 8 {
                miniz_oxide::deflate::compress_to_vec(bytes, 6)
            } else {
                bytes.clone()
            };
            let crc = zip::crc32(bytes);
            let uncomp = self
                .declared_uncomp
                .get(name)
                .copied()
                .unwrap_or(bytes.len() as u32);
            let comp = payload.len() as u32;
            // Local header
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp.to_le_bytes());
            out.extend_from_slice(&uncomp.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&payload);
            // Central entry
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&flags.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&comp.to_le_bytes());
            central.extend_from_slice(&uncomp.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&attrs.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let central_offset = out.len() as u32;
        let central_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&central_size.to_le_bytes());
        out.extend_from_slice(&central_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
 <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
 <Default Extension="xml" ContentType="application/xml"/>
 <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
</Types>"#;

const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
 <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.invalid/x" TargetMode="External"/>
</Relationships>"#;

const PRESENTATION: &str = r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldSz cx="12192000" cy="6858000"/></p:presentation>"#;

fn pptx_zip() -> ZipSpec {
    ZipSpec::default()
        .stored("[Content_Types].xml", CONTENT_TYPES)
        .stored("_rels/.rels", ROOT_RELS)
        .deflated("ppt/presentation.xml", PRESENTATION)
        .stored(
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="s1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="../ppt/slides/slide1.xml"/></Relationships>"#,
        )
        .stored("ppt/slides/slide1.xml", "<p:sld/>")
}

fn open_source(bytes: Vec<u8>) -> (PartSource<'static>, Arc<Budget>) {
    // Leak the bytes into a &'static blob store for the test's short life.
    struct Bytes(Vec<u8>);
    impl BlobStore for Bytes {
        fn len(&self, _: BlobId) -> Result<u64, Fault> {
            Ok(self.0.len() as u64)
        }
        fn read_at(&self, _: BlobId, offset: u64, buf: &mut [u8]) -> Result<usize, Fault> {
            let offset = offset as usize;
            if offset >= self.0.len() {
                return Ok(0);
            }
            let n = buf.len().min(self.0.len() - offset);
            buf[..n].copy_from_slice(&self.0[offset..offset + n]);
            Ok(n)
        }
    }
    let blob: &'static Bytes = Box::leak(Box::new(Bytes(bytes)));
    let budget = Arc::new(Budget::default());
    let source = PartSource::open(blob, BlobId(1), Arc::clone(&budget), &CancelFlag::new())
        .expect("valid package");
    (source, budget)
}

#[test]
fn a_well_formed_package_reads_parts_xml_relationships_and_validates_opc() {
    let (source, budget) = open_source(pptx_zip().build());
    assert!(source.contains("ppt/presentation.xml"));
    assert_eq!(
        source.read_part("ppt/presentation.xml").unwrap().unwrap(),
        PRESENTATION.as_bytes()
    );
    assert_eq!(source.part("missing.xml").unwrap(), None);
    let xml = source
        .with_xml("ppt/presentation.xml", |doc| {
            Ok(doc.root_element().tag_name().name().to_owned())
        })
        .unwrap()
        .unwrap();
    assert_eq!(xml, "presentation");
    let rels = source.relationships("ppt/presentation.xml").unwrap();
    assert_eq!(rels.len(), 1);
    assert_eq!(
        rels[0].resolved.as_deref(),
        Some("ppt/slides/slide1.xml"),
        "OPC relative .. resolves from the part directory"
    );
    let info = source.validate_opc(Format::Pptx).unwrap();
    assert_eq!(info.main_part, "ppt/presentation.xml");
    assert_eq!(info.issues.len(), 1, "the external relationship warns once");
    assert_eq!(info.issues[0].severity, Severity::Warn);
    assert!(budget.used(Resource::Members) > 0);
    assert!(budget.used(Resource::Inflated) > 0);
}

#[test]
fn zip_hostile_members_and_archives_are_refused() {
    for (label, spec) in [
        (
            "path escape",
            ZipSpec::default().stored("../evil.xml", "<x/>"),
        ),
        (
            "absolute path",
            ZipSpec::default().stored("/evil.xml", "<x/>"),
        ),
        (
            "backslash",
            ZipSpec::default().stored("ppt\\evil.xml", "<x/>"),
        ),
        (
            "duplicate normalized names",
            ZipSpec::default()
                .stored("ppt/a.xml", "<x/>")
                .stored("ppt/./a.xml", "<x/>"),
        ),
        (
            "duplicate exact names",
            ZipSpec::default()
                .stored("ppt/a.xml", "<x/>")
                .stored("ppt/a.xml", "<x/>"),
        ),
    ] {
        let blob = spec.build();
        let store = TestBlob(blob);
        let budget = Arc::new(Budget::default());
        let result = PartSource::open(&store, BlobId(1), budget, &CancelFlag::new());
        assert!(
            matches!(result, Err(Fault::Malformed(_))),
            "{label}: expected malformed, got {:?}",
            result.err()
        );
    }

    // Symlink entry: Unix mode S_IFLNK << 16.
    let link = ZipSpec::default().raw("ppt/link", b"target".to_vec(), 0, 0, 0o120777 << 16);
    let store = TestBlob(link.build());
    assert!(matches!(
        PartSource::open(
            &store,
            BlobId(1),
            Arc::new(Budget::default()),
            &CancelFlag::new()
        ),
        Err(Fault::Refused(_))
    ));

    // Encrypted flag.
    let encrypted = ZipSpec::default().raw("a.xml", b"<x/>".to_vec(), 0, 0x0001, 0);
    let store = TestBlob(encrypted.build());
    assert!(matches!(
        PartSource::open(
            &store,
            BlobId(1),
            Arc::new(Budget::default()),
            &CancelFlag::new()
        ),
        Err(Fault::Refused(_))
    ));

    // Unsupported compression method.
    let method = ZipSpec::default().raw("a.xml", b"<x/>".to_vec(), 12, 0, 0);
    let store = TestBlob(method.build());
    assert!(matches!(
        PartSource::open(
            &store,
            BlobId(1),
            Arc::new(Budget::default()),
            &CancelFlag::new()
        ),
        Err(Fault::Unsupported(_))
    ));
}

struct TestBlob(Vec<u8>);
impl BlobStore for TestBlob {
    fn len(&self, _: BlobId) -> Result<u64, Fault> {
        Ok(self.0.len() as u64)
    }
    fn read_at(&self, _: BlobId, offset: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let offset = offset as usize;
        if offset >= self.0.len() {
            return Ok(0);
        }
        let n = buf.len().min(self.0.len() - offset);
        buf[..n].copy_from_slice(&self.0[offset..offset + n]);
        Ok(n)
    }
}

#[test]
fn a_deflate_bomb_stops_at_the_xml_and_package_budgets_while_streaming() {
    let big = vec![b'a'; 200_000];
    let zip = ZipSpec::default()
        .stored("[Content_Types].xml", CONTENT_TYPES)
        .stored("_rels/.rels", ROOT_RELS)
        .deflated("ppt/presentation.xml", big);
    let bytes = zip.build();
    let store = TestBlob(bytes);

    let xml_budget = Arc::new(Budget::new(Limits {
        xml_part: 64 * 1024,
        ..Limits::default()
    }));
    let source = PartSource::open(
        &store,
        BlobId(1),
        Arc::clone(&xml_budget),
        &CancelFlag::new(),
    )
    .unwrap();
    let err = source.read_part("ppt/presentation.xml").unwrap_err();
    assert!(
        matches!(err, Fault::Budget(ref text) if text.contains("XML part")),
        "{err}"
    );

    let package_budget = Arc::new(Budget::new(Limits {
        package_inflated: 32 * 1024,
        ..Limits::default()
    }));
    let source = PartSource::open(
        &store,
        BlobId(1),
        Arc::clone(&package_budget),
        &CancelFlag::new(),
    )
    .unwrap();
    let err = source.read_part("ppt/presentation.xml").unwrap_err();
    assert!(
        matches!(err, Fault::Budget(ref text) if text.contains("inflated package bytes")),
        "{err}"
    );
}

#[test]
fn declared_sizes_are_not_trusted_and_crc_mismatch_is_malformed() {
    // Claim a tiny uncompressed size for a deflated member whose real bytes are larger.
    let mut spec = ZipSpec::default().deflated("a.xml", vec![b'x'; 100]);
    spec.declared_uncomp.insert("a.xml".into(), 5);
    let (source, _) = open_source(spec.build());
    assert!(matches!(
        source.read_part("a.xml"),
        Err(Fault::Malformed(_))
    ));

    // Corrupt the stored payload while keeping the CRC of the original bytes.
    let mut bytes = ZipSpec::default().stored("a.xml", "<x/>").build();
    let pos = bytes.windows(4).position(|w| w == b"<x/>").unwrap();
    bytes[pos] = b'<';
    bytes[pos + 1] = b'y';
    let store = TestBlob(bytes);
    let source = PartSource::open(
        &store,
        BlobId(1),
        Arc::new(Budget::default()),
        &CancelFlag::new(),
    )
    .unwrap();
    assert!(matches!(
        source.read_part("a.xml"),
        Err(Fault::Malformed(_))
    ));
}

#[test]
fn member_budget_refuses_before_reading_a_large_directory() {
    let spec = ZipSpec::default()
        .stored("a.xml", "<a/>")
        .stored("b.xml", "<b/>")
        .stored("c.xml", "<c/>");
    let store = TestBlob(spec.build());
    let budget = Arc::new(Budget::new(Limits {
        package_members: 2,
        ..Limits::default()
    }));
    let err = PartSource::open(&store, BlobId(1), budget, &CancelFlag::new())
        .err()
        .unwrap();
    assert!(
        matches!(err, Fault::Budget(ref text) if text.contains("package members")),
        "{err}"
    );
}

#[test]
fn xml_relationships_and_content_types_reject_hostile_parts() {
    let dtd = ZipSpec::default()
        .stored("[Content_Types].xml", CONTENT_TYPES)
        .stored("_rels/.rels", ROOT_RELS)
        .deflated(
            "ppt/presentation.xml",
            "<!DOCTYPE x [<!ENTITY e SYSTEM 'file:///etc/passwd'>]><x/>",
        );
    let (source, _) = open_source(dtd.build());
    assert!(matches!(
        source
            .read_part("ppt/presentation.xml")
            .map(|_| ())
            .and_then(|()| {
                source
                    .with_xml("ppt/presentation.xml", |_| Ok(()))
                    .map(|_| ())
            }),
        Err(Fault::Malformed(_))
    ));

    let escape = ZipSpec::default()
        .stored("[Content_Types].xml", CONTENT_TYPES)
        .stored(
            "_rels/.rels",
            r#"<Relationships><Relationship Id="r1" Type="http://x/officeDocument" Target="../../escape.xml"/></Relationships>"#,
        );
    let (source, _) = open_source(escape.build());
    assert!(matches!(
        source.root_relationships(),
        Err(Fault::Malformed(_))
    ));

    let duplicate_rel = ZipSpec::default()
        .stored("[Content_Types].xml", CONTENT_TYPES)
        .stored(
            "_rels/.rels",
            r#"<Relationships><Relationship Id="r1" Type="a" Target="ppt/presentation.xml"/><Relationship Id="r1" Type="b" Target="ppt/presentation.xml"/></Relationships>"#,
        );
    let (source, _) = open_source(duplicate_rel.build());
    assert!(matches!(
        source.root_relationships(),
        Err(Fault::Malformed(_))
    ));

    // Macro-enabled content type is refused.
    let macro_types = CONTENT_TYPES.replace(
        "presentationml.presentation.main+xml",
        "presentationml.presentation.macroEnabled.main+xml",
    );
    let macro_zip = ZipSpec::default()
        .stored("[Content_Types].xml", macro_types)
        .stored("_rels/.rels", ROOT_RELS)
        .stored("ppt/presentation.xml", PRESENTATION);
    let (source, _) = open_source(macro_zip.build());
    assert!(matches!(
        source.validate_opc(Format::Pptx),
        Err(Fault::Refused(_))
    ));

    // A plain ZIP without OPC identity is not accepted as a package.
    let arbitrary = ZipSpec::default().stored("hello.txt", "hi");
    let (source, _) = open_source(arbitrary.build());
    assert!(matches!(
        source.validate_opc(Format::Pptx),
        Err(Fault::Malformed(_))
    ));

    // Wrong main content type for the extension is malformed.
    let (source, _) = open_source(pptx_zip().build());
    assert!(matches!(
        source.validate_opc(Format::Xlsx),
        Err(Fault::Malformed(_))
    ));
}

#[test]
fn external_relationships_are_listed_but_never_fetched() {
    let (source, _) = open_source(pptx_zip().build());
    let root = source.root_relationships().unwrap();
    let external = root.iter().find(|r| r.id == "rId2").unwrap();
    assert!(external.external);
    assert_eq!(external.resolved, None);
    assert_eq!(external.target, "https://example.invalid/x");
}
