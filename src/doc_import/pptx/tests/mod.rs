//! Fixture-driven tests for the standalone PPTX package layer (P10).
//! Parts come from an in-memory map; no ZIP, no core types, no network.

use std::cell::Cell;
use std::collections::HashMap;

use super::error::PptxError;
use super::package;
use super::part::{self, PartCache, PartSource, MAX_PART_BYTES};
use super::rels;
use super::xml;

mod charts_tables;
mod color_theme;
mod deck;
mod fixture;
mod master;
mod shapes;
mod transform;
mod zip;

#[derive(Default)]
pub struct MapSource {
    parts: HashMap<String, Vec<u8>>,
    pub reads: Cell<usize>,
}

impl MapSource {
    pub fn with(mut self, name: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.parts.insert(name.to_string(), bytes.into());
        self
    }
}

impl PartSource for MapSource {
    fn read_part(&self, name: &str) -> Result<Option<Vec<u8>>, PptxError> {
        self.reads.set(self.reads.get() + 1);
        Ok(self.parts.get(name).cloned())
    }
}

/// Synthetic deck: slide order is rId4 (slide9.xml), rId3 (slide1.xml), rId5 (hidden slide2.xml);
/// rId6 has no relationship and must be skipped with a warning.
pub fn fixture_deck() -> MapSource {
    MapSource::default()
        .with("_rels/.rels", include_str!("fixtures/root.rels"))
        .with("ppt/presentation.xml", include_str!("fixtures/presentation.xml"))
        .with("ppt/_rels/presentation.xml.rels", include_str!("fixtures/presentation.xml.rels"))
        .with("ppt/slides/slide1.xml", include_str!("fixtures/slide1.xml"))
        .with("ppt/slides/slide2.xml", include_str!("fixtures/slide2.xml"))
        .with("ppt/slides/slide9.xml", include_str!("fixtures/slide9.xml"))
}

// ---- part names and targets -------------------------------------------------

#[test]
fn normalize_accepts_dot_segments_and_collapses_empties() {
    assert_eq!(part::normalize("./ppt//slides/../slides/slide1.xml").unwrap(), "ppt/slides/slide1.xml");
}

#[test]
fn normalize_rejects_escape_backslash_scheme_and_empty() {
    assert_eq!(part::normalize("../secret.xml").unwrap_err().code, "part_escapes_root");
    assert_eq!(part::normalize("ppt/../../x").unwrap_err().code, "part_escapes_root");
    assert_eq!(part::normalize("ppt\\slide1.xml").unwrap_err().code, "unsafe_part_name");
    assert_eq!(part::normalize("file:///etc/passwd").unwrap_err().code, "unsafe_part_name");
    assert_eq!(part::normalize("/").unwrap_err().code, "unsafe_part_name");
}

#[test]
fn resolve_target_is_relative_to_source_directory_and_absolute_from_root() {
    assert_eq!(
        part::resolve_target("ppt/slides/slide1.xml", "../media/image1.png").unwrap().as_deref(),
        Some("ppt/media/image1.png")
    );
    assert_eq!(
        part::resolve_target("ppt/slides/slide1.xml", "/ppt/theme/theme1.xml").unwrap().as_deref(),
        Some("ppt/theme/theme1.xml")
    );
    assert_eq!(part::resolve_target("ppt/presentation.xml", "https://example.invalid/x").unwrap(), None);
    assert!(part::resolve_target("ppt/slides/slide1.xml", "../../../../etc/x").is_err());
}

#[test]
fn rels_part_names_follow_opc_convention() {
    assert_eq!(rels::rels_part_for(None), "_rels/.rels");
    assert_eq!(rels::rels_part_for(Some("ppt/slides/slide1.xml")), "ppt/slides/_rels/slide1.xml.rels");
    assert_eq!(rels::rels_part_for(Some("presentation.xml")), "_rels/presentation.xml.rels");
}

// ---- deck open, order, hidden, size -----------------------------------------

#[test]
fn deck_follows_sld_id_list_not_part_names() {
    let src = fixture_deck();
    let mut cache = PartCache::new(&src);
    let deck = package::open(&mut cache).unwrap();
    assert_eq!(deck.presentation_part, "ppt/presentation.xml");
    assert_eq!(deck.size_emu, [12_192_000, 6_858_000]);
    let parts: Vec<&str> = deck.slides.iter().map(|s| s.part.as_str()).collect();
    assert_eq!(parts, ["ppt/slides/slide9.xml", "ppt/slides/slide1.xml", "ppt/slides/slide2.xml"]);
}

#[test]
fn ordinals_are_list_positions_and_keep_hidden_slides_numbered() {
    let src = fixture_deck();
    let mut cache = PartCache::new(&src);
    let deck = package::open(&mut cache).unwrap();
    let ords: Vec<u32> = deck.slides.iter().map(|s| s.ordinal).collect();
    // ordinal 4 (rId6) was skipped, but ordinal 3 (hidden) is kept as-is.
    assert_eq!(ords, [1, 2, 3]);
    assert_eq!(deck.slides.iter().map(|s| s.hidden).collect::<Vec<_>>(), [false, false, true]);
}

#[test]
fn missing_slide_relationship_is_a_warning_not_a_failure() {
    let src = fixture_deck();
    let mut cache = PartCache::new(&src);
    let deck = package::open(&mut cache).unwrap();
    assert!(deck.diags.iter().any(|d| d.code == "slide_relationship_missing"));
}

#[test]
fn external_relationship_targets_are_never_resolved() {
    let src = fixture_deck();
    let mut cache = PartCache::new(&src);
    let pres_rels = rels::load(&mut cache, Some("ppt/presentation.xml")).unwrap();
    assert_eq!(pres_rels.get("rId7").unwrap().target, None);
    assert!(
        cache.take_diags().iter().any(|d| d.code == "external_relationship_ignored"),
        "skipped external targets must be reported"
    );
    assert_eq!(pres_rels.target_of("rId5", "slide"), Some("ppt/slides/slide2.xml"));
}

#[test]
fn zero_or_oversized_slide_extent_is_rejected() {
    let bad = include_str!("fixtures/presentation.xml").replace("cx=\"12192000\"", "cx=\"0\"");
    let src = fixture_deck().with("ppt/presentation.xml", bad);
    let mut cache = PartCache::new(&src);
    assert_eq!(package::open(&mut cache).unwrap_err().code, "malformed_slide_size");

    let huge = include_str!("fixtures/presentation.xml").replace("cx=\"12192000\"", "cx=\"99999999\"");
    let src = fixture_deck().with("ppt/presentation.xml", huge);
    let mut cache = PartCache::new(&src);
    assert_eq!(package::open(&mut cache).unwrap_err().code, "malformed_slide_size");
}

#[test]
fn missing_office_document_relationship_is_dependency_missing() {
    let src = MapSource::default().with("_rels/.rels", "<Relationships xmlns=\"x\"/>");
    let mut cache = PartCache::new(&src);
    assert_eq!(package::open(&mut cache).unwrap_err().code, "dependency_missing");
}

// ---- XML and budget boundaries ----------------------------------------------

#[test]
fn doctype_is_rejected_so_entities_are_never_expanded() {
    let xxe = "<?xml version=\"1.0\"?><!DOCTYPE r [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><r>&x;</r>";
    assert_eq!(xml::parse(xxe).unwrap_err().code, "malformed_xml");
}

#[test]
fn non_utf8_part_is_malformed_not_lossy() {
    let src = MapSource::default().with("ppt/x.xml", vec![0xff, 0xfe, 0x00]);
    let mut cache = PartCache::new(&src);
    assert_eq!(cache.load("ppt/x.xml").unwrap_err().code, "malformed_part");
}

#[test]
fn oversized_part_is_refused_before_parsing() {
    let big = vec![b' '; MAX_PART_BYTES + 1];
    let src = MapSource::default().with("ppt/big.xml", big);
    let mut cache = PartCache::new(&src);
    assert_eq!(cache.load("ppt/big.xml").unwrap_err().code, "budget_exceeded");
}

#[test]
fn cache_reads_each_part_once() {
    let src = fixture_deck();
    let mut cache = PartCache::new(&src);
    let _ = package::open(&mut cache).unwrap();
    let after_open = src.reads.get();
    assert!(cache.load("ppt/slides/slide1.xml").unwrap());
    assert!(cache.load("ppt/slides/slide1.xml").unwrap());
    assert_eq!(src.reads.get(), after_open, "already-loaded parts must not be read again");
}

#[test]
fn missing_part_reports_absent_and_require_fails_by_name() {
    let src = fixture_deck();
    let mut cache = PartCache::new(&src);
    assert!(!cache.load("ppt/nope.xml").unwrap());
    assert_eq!(cache.require("ppt/nope.xml").unwrap_err().code, "part_missing");
}
