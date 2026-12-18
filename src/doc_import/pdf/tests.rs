//! Tests for the PDF reader. Fixtures are built in memory with correct cross-reference offsets,
//! so no client file or external generator is needed. Helper-dependent tests skip when the
//! helper is not installed; they never report success for a missing helper.

use super::*;
use super::lexer::Obj;

/// Minimal PDF writer: numbered objects, classic xref table, trailer and startxref.
struct Pdf {
    objs: Vec<(u32, Vec<u8>)>,
}

impl Pdf {
    fn new() -> Self {
        Self { objs: Vec::new() }
    }

    fn obj(&mut self, num: u32, body: &str) -> &mut Self {
        self.objs.push((num, body.as_bytes().to_vec()));
        self
    }

    fn stream(&mut self, num: u32, extra: &str, data: &[u8]) -> &mut Self {
        let mut body = format!("<< /Length {} {extra} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.objs.push((num, body));
        self
    }

    /// Standard one-page document: catalog 1, pages 2, page 3, font 4, content 5.
    fn one_page(content: &[u8], resources: &str, mediabox: &str) -> Vec<u8> {
        let mut p = Pdf::new();
        p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
            .obj(2, &format!("<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox {mediabox} >>"))
            .obj(3, &format!("<< /Type /Page /Parent 2 0 R /Resources {resources} /Contents 5 0 R >>"))
            .obj(4, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
            .stream(5, "", content);
        p.finish("/Root 1 0 R")
    }

    fn finish(&self, trailer_extra: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = std::collections::BTreeMap::new();
        for (num, body) in &self.objs {
            offsets.insert(*num, out.len());
            out.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let size = offsets.keys().max().copied().unwrap_or(0) + 1;
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
        for n in 1..size {
            match offsets.get(&n) {
                Some(off) => out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes()),
                None => out.extend_from_slice(b"0000000000 65535 f \n"),
            }
        }
        out.extend_from_slice(format!("trailer\n<< /Size {size} {trailer_extra} >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        out
    }
}

const HELV: &str = "<< /Font << /F1 4 0 R >> >>";

fn page(bytes: &[u8]) -> PageIr {
    PdfReader::open(bytes, Limits::default())
        .and_then(|r| r.extract_page(1, &ExtractOptions::default(), Deadline::none()))
        .expect("page extracts")
}

fn all_text(ir: &PageIr) -> String {
    ir.blocks.iter().map(|b| b.text.clone()).collect::<Vec<_>>().join(" | ")
}

fn has_issue(ir: &PageIr, code: &str) -> bool {
    ir.issues.iter().any(|i| i.code == code)
}

// ---- geometry -------------------------------------------------------------------------------

#[test]
fn rotation_corners_follow_the_d20_rule() {
    let base = PageNode {
        ordinal: 1,
        dict: std::rc::Rc::new(Obj::Null),
        resources: None,
        media: [0.0, 0.0, 200.0, 100.0],
        crop: [0.0, 0.0, 200.0, 100.0],
        rotate: 0,
        user_unit: 1.0,
    };
    // Bottom-left user corner lands where a clockwise rotation puts it.
    let expect = [
        (0, [0.0, 100.0], [200.0, 100.0]),
        (90, [0.0, 0.0], [100.0, 200.0]),
        (180, [200.0, 0.0], [200.0, 100.0]),
        (270, [100.0, 200.0], [100.0, 200.0]),
    ];
    for (rot, bottom_left, size) in expect {
        let mut p = base.clone();
        p.rotate = rot;
        let g = PageGeom::new(&p);
        assert_eq!(g.display_size(), size, "display size at {rot}");
        let bl = g.map(0.0, 0.0);
        assert_eq!(bl, bottom_left, "bottom-left corner at {rot}");
        // All four corners stay inside the display rectangle.
        for (x, y) in [(0.0, 0.0), (200.0, 0.0), (200.0, 100.0), (0.0, 100.0)] {
            let m = g.map(x, y);
            assert!(m[0] >= -1e-9 && m[0] <= size[0] + 1e-9 && m[1] >= -1e-9 && m[1] <= size[1] + 1e-9, "corner in bounds at {rot}");
        }
    }
}

#[test]
fn crop_box_offset_and_user_unit_are_applied() {
    let mut p = PageNode {
        ordinal: 1,
        dict: std::rc::Rc::new(Obj::Null),
        resources: None,
        media: [0.0, 0.0, 612.0, 792.0],
        crop: [100.0, 50.0, 400.0, 350.0],
        rotate: 0,
        user_unit: 2.0,
    };
    let g = PageGeom::new(&p);
    assert_eq!(g.display_size(), [600.0, 600.0]);
    assert_eq!(g.map(100.0, 350.0), [0.0, 0.0]);
    p.rotate = 90;
    assert_eq!(PageGeom::new(&p).display_size(), [600.0, 600.0]);
    // The affine form agrees with point mapping.
    let a = PageGeom::new(&p).affine();
    let m = PageGeom::new(&p).map(150.0, 80.0);
    let mapped = display::apply(&a, 150.0, 80.0);
    assert!((mapped[0] - m[0]).abs() < 1e-9 && (mapped[1] - m[1]).abs() < 1e-9);
}

// ---- parsing ---------------------------------------------------------------------------------

#[test]
fn lexer_reads_numbers_strings_names_and_references() {
    let src = b"[1 -2.5 .5 (a\\(b\\)\\101) <48656C> /A#20B 7 0 R true null]";
    let mut lx = lexer::Lexer::new(src, 0);
    let obj = lexer::parse_obj(&mut lx, 0).expect("parses");
    let items = obj.as_array().expect("array");
    assert_eq!(items[0], Obj::Int(1));
    assert_eq!(items[1], Obj::Real(-2.5));
    assert_eq!(items[2], Obj::Real(0.5));
    assert_eq!(items[3], Obj::Str(b"a(b)A".to_vec()));
    assert_eq!(items[4], Obj::Str(b"Hel".to_vec()));
    assert_eq!(items[5], Obj::Name(b"A B".to_vec()));
    assert_eq!(items[6], Obj::Ref(7, 0));
    assert_eq!(items[7], Obj::Bool(true));
    assert_eq!(items[8], Obj::Null);
}

#[test]
fn flate_ascii_hex_ascii85_lzw_and_run_length_decode() {
    use filter::{Decoded, Parms, decode};
    let plain = b"hello hello hello hello".to_vec();
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&plain, 6);
    let out = decode(&[(b"FlateDecode".to_vec(), Parms::default())], &z, 1 << 20).unwrap();
    assert_eq!(out, Decoded::Bytes(plain.clone()));

    let hex = decode(&[(b"ASCIIHexDecode".to_vec(), Parms::default())], b"48 65 6c6c6f>", 100).unwrap();
    assert_eq!(hex, Decoded::Bytes(b"Hello".to_vec()));

    let a85 = decode(&[(b"ASCII85Decode".to_vec(), Parms::default())], b"9jqo^BlbD-BleB1DJ+*+F(f,q~>", 100).unwrap();
    assert_eq!(a85, Decoded::Bytes(b"Man is distinguished".to_vec()));

    // Known LZW vector from the PDF specification.
    let lzw = decode(&[(b"LZWDecode".to_vec(), Parms::default())], &[0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01], 100).unwrap();
    assert_eq!(lzw, Decoded::Bytes(b"-----A---B".to_vec()));

    let rl = decode(&[(b"RunLengthDecode".to_vec(), Parms::default())], &[2, b'a', b'b', b'c', 254, b'd', 128], 100).unwrap();
    assert_eq!(rl, Decoded::Bytes(b"abcddd".to_vec()));
}

#[test]
fn png_up_predictor_is_undone_and_budget_is_enforced() {
    use filter::{Decoded, Parms, decode};
    let p = Parms { predictor: 12, colors: 1, bpc: 8, columns: 3, early_change: 1 };
    let raw = [2, 1, 2, 3, 2, 1, 1, 1];
    let out = decode(&[(b"FlateDecode".to_vec(), p)], &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6), 100).unwrap();
    assert_eq!(out, Decoded::Bytes(vec![1, 2, 3, 2, 3, 4]));
    let big = miniz_oxide::deflate::compress_to_vec_zlib(&vec![0u8; 10_000], 6);
    assert!(matches!(decode(&[(b"FlateDecode".to_vec(), Parms::default())], &big, 100), Err(Fault::Budget(_))));
}

#[test]
fn cmap_bfchar_and_bfrange_map_codes_to_text() {
    let cm = font::parse_cmap(
        b"1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
          1 beginbfchar <0003> <0020> endbfchar\n\
          1 beginbfrange <0010> <0012> <0041> endbfrange\n\
          1 beginbfrange <0020> <0021> [<00660069> <0066>] endbfrange",
    );
    assert_eq!(cm.codespace, vec![(2, 0, 0xFFFF)]);
    assert_eq!(cm.map.get(&0x0003).map(String::as_str), Some(" "));
    assert_eq!(cm.map.get(&0x0012).map(String::as_str), Some("C"));
    assert_eq!(cm.map.get(&0x0020).map(String::as_str), Some("fi"));
    assert_eq!(cm.map.get(&0x0021).map(String::as_str), Some("f"));
}

// ---- document structure ----------------------------------------------------------------------

#[test]
fn encrypted_documents_are_refused() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>")
        .obj(4, "<< /Filter /Standard >>");
    let bytes = p.finish("/Root 1 0 R /Encrypt 4 0 R");
    assert_eq!(PdfReader::open(&bytes, Limits::default()).err(), Some(Fault::Encrypted));
}

#[test]
fn damaged_xref_is_reconstructed_by_scanning() {
    let mut bytes = Pdf::one_page(b"BT /F1 12 Tf 72 700 Td (Recovered) Tj ET", HELV, "[0 0 612 792]");
    // Point startxref at garbage so the cross-reference table cannot be used.
    let pos = bytes.windows(9).rposition(|w| w == b"startxref").unwrap();
    bytes.truncate(pos);
    bytes.extend_from_slice(b"startxref\n999999999\n%%EOF\n");
    let reader = PdfReader::open(&bytes, Limits::default()).expect("reconstructs");
    assert!(reader.doc.reconstructed);
    assert_eq!(reader.page_count(), 1);
    let ir = reader.extract_page(1, &ExtractOptions::default(), Deadline::none()).unwrap();
    assert!(all_text(&ir).contains("Recovered"));
    assert!(reader.open_issues.items().iter().any(|i| i.code == "xref_reconstructed"));
}

#[test]
fn page_tree_inherits_media_box_and_rotate() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 300 500] /Rotate 90 >>")
        .obj(3, "<< /Type /Pages /Parent 2 0 R /Kids [4 0 R] /Count 1 >>")
        .obj(4, "<< /Type /Page /Parent 3 0 R /Contents 5 0 R >>")
        .stream(5, "", b"");
    let bytes = p.finish("/Root 1 0 R");
    let reader = PdfReader::open(&bytes, Limits::default()).unwrap();
    let m = reader.manifest(&Tools::default());
    assert_eq!(m.pages[0].size_pt, [500.0, 300.0]);
    assert_eq!(m.pages[0].rotate, 90);
}

// ---- text ------------------------------------------------------------------------------------

#[test]
fn simple_text_becomes_one_block_at_the_right_place() {
    let bytes = Pdf::one_page(b"BT /F1 12 Tf 72 720 Td (Hello world) Tj ET", HELV, "[0 0 612 792]");
    let ir = page(&bytes);
    assert_eq!(all_text(&ir), "Hello world");
    let b = &ir.blocks[0];
    // Baseline at display y = 792 - 720 = 72; the box reaches 0.8 em above it.
    assert!((b.bbox[1] - (72.0 - 9.6)).abs() < 0.5, "top {}", b.bbox[1]);
    assert!((b.bbox[0] - 72.0).abs() < 0.5);
    assert_eq!(b.size_pt, 12.0);
    assert_eq!(ir.stats.glyphs_text, 11);
}

#[test]
fn invisible_and_clipped_away_text_is_not_extracted() {
    let content = b"BT 3 Tr /F1 12 Tf 72 700 Td (Hidden) Tj ET \
                    0 0 10 10 re W n BT 0 Tr /F1 12 Tf 300 300 Td (Clipped) Tj ET";
    let ir = page(&Pdf::one_page(content, HELV, "[0 0 612 792]"));
    assert!(ir.blocks.is_empty(), "got {:?}", all_text(&ir));
    assert!(ir.stats.glyphs_suppressed_clip > 0);
}

#[test]
fn text_fully_covered_by_a_later_opaque_rect_is_removed_not_exposed() {
    let content = b"BT /F1 12 Tf 72 700 Td (SECRET) Tj ET 1 1 1 rg 60 680 200 40 re f";
    let ir = page(&Pdf::one_page(content, HELV, "[0 0 612 792]"));
    assert!(!all_text(&ir).contains("SECRET"));
    assert!(ir.blocks.is_empty());
    assert!(has_issue(&ir, "occluded_text_region_flattened"));
}

#[test]
fn partly_covered_text_becomes_an_unreadable_region() {
    // Rectangle covers the right half of the word; the visible half must not become text.
    let content = b"BT /F1 12 Tf 72 700 Td (PARTIAL) Tj ET 1 1 1 rg 100 690 200 30 re f";
    let ir = page(&Pdf::one_page(content, HELV, "[0 0 612 792]"));
    assert!(!all_text(&ir).contains("PARTIAL"));
    assert!(!ir.unreadable.is_empty());
}

#[test]
fn text_without_trustworthy_unicode_is_a_region_not_guessed() {
    // Symbolic font with no encoding and no ToUnicode: codes must not be guessed.
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>")
        .obj(4, "<< /Type /Font /Subtype /TrueType /BaseFont /Mystery /FontDescriptor 6 0 R >>")
        .obj(6, "<< /Type /FontDescriptor /FontName /Mystery /Flags 4 /Ascent 800 /Descent -200 >>")
        .stream(5, "", b"BT /F1 12 Tf 72 700 Td (ABC) Tj ET");
    let ir = page(&p.finish("/Root 1 0 R"));
    assert!(ir.blocks.is_empty());
    assert_eq!(ir.stats.glyphs_unreadable, 3);
    assert!(has_issue(&ir, "unreadable_text"));
}

#[test]
fn two_columns_read_column_by_column_and_a_full_width_title_is_a_barrier() {
    let content = b"BT /F1 18 Tf 72 740 Td (A title that runs across the entire page width of this test sheet) Tj ET \
        BT /F1 10 Tf 72 700 Td (Left one) Tj 0 -14 Td (Left two) Tj 0 -14 Td (Left three) Tj ET \
        BT /F1 10 Tf 330 700 Td (Right one) Tj 0 -14 Td (Right two) Tj ET";
    let ir = page(&Pdf::one_page(content, HELV, "[0 0 612 792]"));
    let texts: Vec<&str> = ir.blocks.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(texts[0].starts_with("A title"));
    assert_eq!(texts[1], "Left one\nLeft two\nLeft three");
    assert_eq!(texts[2], "Right one\nRight two");
    assert_eq!(ir.blocks[1].column, 0);
    assert_eq!(ir.blocks[2].column, 1);
}

#[test]
fn unmapped_codes_in_a_mapped_font_still_leave_the_rest_readable() {
    // WinAnsi maps 0x41 ("A"); code 0x7F is undefined in WinAnsi and must be a region.
    let ir = page(&Pdf::one_page(b"BT /F1 12 Tf 72 700 Td (A\x7FB) Tj ET", HELV, "[0 0 612 792]"));
    let text = all_text(&ir);
    assert!(text.contains('A'));
    assert!(text.contains('B'), "readable glyph after an unmapped one stays readable: {text:?}");
    assert_eq!(ir.stats.glyphs_unreadable, 1);
}

// ---- tables and rules -------------------------------------------------------------------------

#[test]
fn a_complete_grid_becomes_a_table_with_cell_text() {
    let mut content = String::new();
    for y in [600, 630, 660] {
        content += &format!("72 {y} m 372 {y} l S ");
    }
    for x in [72, 172, 272, 372] {
        content += &format!("{x} 600 m {x} 660 l S ");
    }
    for (row, y) in [(0, 642), (1, 612)] {
        for (col, x) in [(0, 80), (1, 180), (2, 280)] {
            content += &format!("BT /F1 10 Tf {x} {y} Td ({}{}) Tj ET ", ["A", "B", "C"][col], row + 1);
        }
    }
    let ir = page(&Pdf::one_page(content.as_bytes(), HELV, "[0 0 612 792]"));
    assert_eq!(ir.tables.len(), 1, "issues {:?}", ir.issues);
    let t = &ir.tables[0];
    assert_eq!(t.cells[0], vec!["A1", "B1", "C1"]);
    assert_eq!(t.cells[1], vec!["A2", "B2", "C2"]);
    assert!(ir.blocks.is_empty(), "table text must not repeat as blocks");
}

#[test]
fn text_crossing_a_grid_line_keeps_the_table_ambiguous() {
    let mut content = String::new();
    for y in [600, 630, 660] {
        content += &format!("72 {y} m 372 {y} l S ");
    }
    for x in [72, 172, 272, 372] {
        content += &format!("{x} 600 m {x} 660 l S ");
    }
    // A long run that straddles the 172 line.
    content += "BT /F1 10 Tf 150 612 Td (crossing the line) Tj ET";
    let ir = page(&Pdf::one_page(content.as_bytes(), HELV, "[0 0 612 792]"));
    assert!(ir.tables.is_empty());
    assert_eq!(ir.tables_rejected, 1);
    assert!(!ir.rules.is_empty());
}

// ---- images, forms, annotations ----------------------------------------------------------------

#[test]
fn a_flate_rgb_image_is_extracted_as_png() {
    let pixels: Vec<u8> = (0..2 * 2 * 3).map(|i| (i * 20) as u8).collect();
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&pixels, 6);
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im1 4 0 R >> >> /Contents 5 0 R >>")
        .stream(4, "/Type /XObject /Subtype /Image /Width 2 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Filter /FlateDecode", &z)
        .stream(5, "", b"q 100 0 0 100 10 10 cm /Im1 Do Q");
    let ir = page(&p.finish("/Root 1 0 R"));
    assert_eq!(ir.images.len(), 1, "refs {:?}", ir.image_refs);
    let img = &ir.images[0];
    assert_eq!((img.width, img.height), (2, 2));
    match &img.data {
        Encoded::Png(b) => assert_eq!(&b[..4], &[0x89, b'P', b'N', b'G']),
        other => panic!("expected PNG, got {other:?}"),
    }
    // Unit square maps to the placed rectangle: top-left pixel is at the top of the placement.
    let tl = display::image_pixel_to_display(img, 0.0, 0.0);
    assert!((tl[0] - 10.0).abs() < 1e-6 && (tl[1] - (200.0 - 110.0)).abs() < 1e-6, "top-left {tl:?}");
}

#[test]
fn an_image_with_a_soft_mask_is_preserved_not_extracted() {
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&[0u8; 12], 6);
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im1 4 0 R >> >> /Contents 5 0 R >>")
        .stream(4, "/Type /XObject /Subtype /Image /Width 2 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceRGB /SMask 6 0 R /Filter /FlateDecode", &z)
        .stream(6, "/Type /XObject /Subtype /Image /Width 2 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceGray", &[0u8; 4])
        .stream(5, "", b"q 100 0 0 100 10 10 cm /Im1 Do Q");
    let ir = page(&p.finish("/Root 1 0 R"));
    assert!(ir.images.is_empty());
    assert_eq!(ir.image_refs[0].reason, "image with soft or color-key mask");
}

#[test]
fn an_image_covered_by_a_later_opaque_rect_is_not_exposed() {
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&[9u8; 3], 6);
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im1 4 0 R >> >> /Contents 5 0 R >>")
        .stream(4, "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Filter /FlateDecode", &z)
        .stream(5, "", b"q 100 0 0 100 10 10 cm /Im1 Do Q 1 g 0 0 200 200 re f");
    let ir = page(&p.finish("/Root 1 0 R"));
    assert!(ir.images.is_empty());
    assert!(ir.image_refs.is_empty(), "covered images are hidden, not referenced");
}

#[test]
fn form_xobjects_are_followed_and_self_reference_is_bounded() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
        .obj(3, &format!("<< /Type /Page /Parent 2 0 R /Resources << /Font {HELV_FONT} /XObject << /Fm 6 0 R >> >> /Contents 5 0 R >>"))
        .obj(4, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
        .stream(5, "", b"/Fm Do")
        .stream(6, "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> /XObject << /Fm 6 0 R >> >>", b"BT /F1 12 Tf 72 700 Td (InForm) Tj ET /Fm Do");
    let ir = page(&p.finish("/Root 1 0 R"));
    assert!(all_text(&ir).contains("InForm"));
    assert!(has_issue(&ir, "form_depth"));
}

const HELV_FONT: &str = "<< /F1 4 0 R >>";

#[test]
fn redaction_annotations_refuse_the_page() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
        .obj(3, &format!("<< /Type /Page /Parent 2 0 R /Resources {HELV} /Contents 5 0 R /Annots [6 0 R] >>"))
        .obj(4, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
        .obj(6, "<< /Type /Annot /Subtype /Redact /Rect [0 0 100 100] >>")
        .stream(5, "", b"BT /F1 12 Tf 72 700 Td (Sensitive) Tj ET");
    let ir = page(&p.finish("/Root 1 0 R"));
    assert_eq!(ir.refused, Some("redaction annotation"));
    assert!(ir.blocks.is_empty() && ir.images.is_empty());
    assert_eq!(ir.unreadable, vec![[0.0, 0.0, 612.0, 792.0]]);
}

#[test]
fn javascript_actions_and_embedded_files_are_ignored() {
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R /OpenAction 7 0 R /Names << /EmbeddedFiles 8 0 R >> >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
        .obj(3, &format!("<< /Type /Page /Parent 2 0 R /Resources {HELV} /Contents 5 0 R >>"))
        .obj(4, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
        .obj(7, "<< /S /JavaScript /JS (app.alert(1)) >>")
        .obj(8, "<< /Names [(x) 9 0 R] >>")
        .obj(9, "<< /Type /Filespec /F (evil.exe) /EF << /F 10 0 R >> >>")
        .stream(10, "", b"MZ")
        .stream(5, "", b"BT /F1 12 Tf 72 700 Td (Safe) Tj ET");
    let ir = page(&p.finish("/Root 1 0 R"));
    assert!(all_text(&ir).contains("Safe"));
    assert!(!ir.images.iter().any(|_| true));
}

// ---- OCR and helpers ------------------------------------------------------------------------

#[test]
fn tesseract_tsv_maps_words_through_the_placement_and_flags_low_confidence() {
    let img = ExtractedImage {
        bbox: [10.0, 10.0, 110.0, 60.0],
        dm: [100.0, 0.0, 0.0, -50.0, 10.0, 60.0],
        width: 200,
        height: 100,
        data: Encoded::Png(Vec::new()),
        order: 0,
    };
    let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
               1\t1\t0\t0\t0\t0\t0\t0\t200\t100\t-1\t\n\
               5\t1\t1\t1\t1\t1\t20\t10\t40\t20\t96.5\tHello\n\
               5\t1\t1\t1\t1\t2\t80\t10\t40\t20\t60.0\tw0rld\n";
    let words = ocr::parse_tsv(tsv, &img, ocr::DEFAULT_MIN_CONFIDENCE);
    assert_eq!(words.len(), 2);
    assert_eq!(words[0].text, "Hello");
    assert!(!words[0].uncertain);
    assert!(words[1].uncertain, "confidence 0.60 is below 0.85");
    // Pixel (20,10) → unit (0.1, 0.9) → display (10 + 0.1*100, 60 - 0.9*50... ) via dm.
    let x0 = 10.0 + 0.1 * 100.0;
    assert!((words[0].bbox[0] - x0).abs() < 1e-9);
}

#[test]
fn ocr_language_codes_cannot_inject_options() {
    assert!(ocr::valid_lang("eng+deu"));
    assert!(!ocr::valid_lang("eng -c x"));
    assert!(!ocr::valid_lang("../eng"));
    assert!(!ocr::valid_lang(""));
}

#[test]
fn helpers_refuse_relative_and_unsafe_paths() {
    assert!(helper::validate_program(std::path::Path::new("pdftoppm")).is_err());
    assert!(helper::locate("../pdftoppm").is_none());
    let dir = helper::PrivateDir::create(&std::env::temp_dir()).unwrap();
    assert!(dir.write("../escape", b"x").is_err());
}

#[test]
fn missing_helpers_are_reported_as_unavailable_not_as_blank_success() {
    let tools = Tools::default();
    let bytes = Pdf::one_page(b"BT /F1 12 Tf 72 700 Td (x) Tj ET", HELV, "[0 0 612 792]");
    let img = ExtractedImage { bbox: [0.0; 4], dm: display::IDENTITY, width: 1, height: 1, data: Encoded::Png(vec![]), order: 0 };
    assert!(matches!(render_page_png(&tools, &bytes, 1, 800, &std::env::temp_dir()), Err(Fault::Tool(_))));
    assert!(matches!(ocr_image(&tools, &img, &OcrOptions::default(), &std::env::temp_dir()), Err(Fault::Tool(_))));
    let m = probe(&bytes, &tools).unwrap();
    assert!(m.raster.is_none() && m.ocr.is_none());
}

#[test]
fn raster_fallback_renders_a_png_when_pdftoppm_is_installed() {
    let Some(r) = raster::probe(None) else {
        eprintln!("skipped: pdftoppm not installed");
        return;
    };
    let bytes = Pdf::one_page(b"BT /F1 24 Tf 72 700 Td (Render) Tj ET", HELV, "[0 0 612 792]");
    let png = raster::render_png(&r, &bytes, 1, 400, &std::env::temp_dir()).expect("renders");
    assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);
}

#[test]
fn deadline_in_the_past_cancels_the_page() {
    let bytes = Pdf::one_page(b"BT /F1 12 Tf 72 700 Td (x) Tj ET", HELV, "[0 0 612 792]");
    let reader = PdfReader::open(&bytes, Limits::default()).unwrap();
    let past = Deadline::at(std::time::Instant::now() - std::time::Duration::from_secs(1));
    // The check runs every 4096 operators, so a tiny page completes; a large one must cancel.
    let mut big = Vec::new();
    for _ in 0..20_000 {
        big.extend_from_slice(b"0 g ");
    }
    let big_bytes = Pdf::one_page(&big, HELV, "[0 0 612 792]");
    let big_reader = PdfReader::open(&big_bytes, Limits::default()).unwrap();
    assert_eq!(big_reader.extract_page(1, &ExtractOptions::default(), past).err(), Some(Fault::Cancelled));
    assert!(reader.extract_page(1, &ExtractOptions::default(), Deadline::none()).is_ok());
}

#[test]
fn budgets_fail_the_page_instead_of_truncating_it() {
    let mut content = Vec::new();
    for _ in 0..50 {
        content.extend_from_slice(b"BT /F1 12 Tf 72 700 Td (abc) Tj ET ");
    }
    let bytes = Pdf::one_page(&content, HELV, "[0 0 612 792]");
    let lim = Limits { max_glyphs: 10, ..Limits::default() };
    let reader = PdfReader::open(&bytes, lim).unwrap();
    assert_eq!(reader.extract_page(1, &ExtractOptions::default(), Deadline::none()).err(), Some(Fault::Budget("glyph count")));
}

#[test]
fn page_out_of_range_is_reported_by_number() {
    let bytes = Pdf::one_page(b"", HELV, "[0 0 612 792]");
    let reader = PdfReader::open(&bytes, Limits::default()).unwrap();
    assert_eq!(reader.extract_page(2, &ExtractOptions::default(), Deadline::none()).err(), Some(Fault::NoSuchPage(2)));
}

#[test]
fn zz_debug_dump() {
    let content = b"BT /F1 12 Tf 72 700 Td (SECRET) Tj ET 1 1 1 rg 60 680 200 40 re f";
    let bytes = Pdf::one_page(content, HELV, "[0 0 612 792]");
    let reader = PdfReader::open(&bytes, Limits::default()).unwrap();
    let node = &reader.pages[0];
    let scan = content::scan_page(&reader.doc, node, Deadline::none()).unwrap();
    for g in &scan.glyphs { eprintln!("GLYPH {:?} bbox {:?} order {} size {} adv {}", g.text, g.bbox(), g.order, g.size, g.advance); }
    for p in &scan.paths { eprintln!("PATH {:?}", p); }
    eprintln!("ops {}", scan.ops);
    let c = Pdf::one_page(b"0 0 10 10 re W n BT 0 Tr /F1 12 Tf 300 300 Td (Clipped) Tj ET", HELV, "[0 0 612 792]");
    let r2 = PdfReader::open(&c, Limits::default()).unwrap();
    let s2 = content::scan_page(&r2.doc, &r2.pages[0], Deadline::none()).unwrap();
    for g in &s2.glyphs { eprintln!("CLIPGLYPH {:?} bbox {:?} clip {}", g.text, g.bbox(), g.clip); }
    eprintln!("suppressed_by_clip {}", s2.suppressed_by_clip);
}

#[test]
fn native_vector_lowering_handles_rounded_rect_ellipse_diagonal_path_and_translucent_fill() {
    // Page 200x200:
    // 1. Rounded rect [20, 140, 120, 180] (w=100, h=40, r=10)
    // 2. Circle/ellipse centered at (160, 160), r=20
    // 3. Diagonal 2-point line from (10, 10) to (60, 50)
    // 4. Triangle path (80, 10) -> (120, 10) -> (100, 50) h f
    // 5. Translucent filled rect via /GS1 (/ca 0.5)
    let k = 0.5522847498;
    let r = 10.0;
    let rk = r * k;
    let rrect = format!(
        "0.2 0.4 0.8 rg \
         {} 140 m {} 140 l \
         {} 140 120 {} 120 {} c \
         120 {} l \
         120 {} {} 180 {} 180 c \
         {} 180 l \
         {} 180 20 {} 20 {} c \
         20 {} l \
         20 {} {} 140 {} 140 c h f ",
        20.0 + r, 120.0 - r,
        120.0 - r + rk, 140.0 + r - rk, 140.0 + r,
        180.0 - r,
        180.0 - r + rk, 120.0 - r + rk, 120.0 - r,
        20.0 + r,
        20.0 + r - rk, 180.0 - r + rk, 180.0 - r,
        140.0 + r,
        140.0 + r - rk, 20.0 + r - rk, 20.0 + r
    );
    let er = 20.0;
    let ek = er * k;
    let (cx, cy) = (160.0, 160.0);
    let ellipse = format!(
        "0.8 0.2 0.2 rg \
         {} {} m \
         {} {} {} {} {} {} c \
         {} {} {} {} {} {} c \
         {} {} {} {} {} {} c \
         {} {} {} {} {} {} c h f ",
        cx + er, cy,
        cx + er, cy + ek, cx + ek, cy + er, cx, cy + er,
        cx - ek, cy + er, cx - er, cy + ek, cx - er, cy,
        cx - er, cy - ek, cx - ek, cy - er, cx, cy - er,
        cx + ek, cy - er, cx + er, cy - ek, cx + er, cy
    );
    let diag = "0 0 0 RG 2 w 10 10 m 60 50 l S ";
    let tri = "0 0.6 0 rg 80 10 m 120 10 l 100 50 l h f ";
    let trans = "/GS1 gs 0.5 0.5 0.5 rg 130 10 50 40 re f ";
    let content = format!("{rrect}{ellipse}{diag}{tri}{trans}");

    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /Resources << /ExtGState << /GS1 4 0 R >> >> /Contents 5 0 R >>")
        .obj(4, "<< /Type /ExtGState /ca 0.5 >>")
        .stream(5, "", content.as_bytes());
    let bytes = p.finish("/Root 1 0 R");

    let reader = PdfReader::open(&bytes, Limits::default()).unwrap();
    let ir = reader.extract_page(1, &ExtractOptions::default(), Deadline::none()).unwrap();
    assert!(ir.preserved.is_empty(), "expected no preserved regions, got {:?}", ir.preserved);
    assert_eq!(ir.shapes.len(), 5, "expected 5 native shapes, got {:?}", ir.shapes);

    let lowered = lower_page(&ir, &LowerOptions { scale: 1.0, ..LowerOptions::default() });
    crate::scene::Document { elements: lowered.elements.clone(), ..crate::scene::Document::default() }
        .validate()
        .expect("valid scene");
    assert!(lowered.preserved.is_empty());

    let rrect_el = lowered
        .elements
        .iter()
        .find(|e| e.kind == "rect" && e.style.corner_radius > 1.0)
        .expect("rounded rect");
    assert!((rrect_el.style.corner_radius - 10.0).abs() < 0.5);
    assert_eq!(rrect_el.style.fill, "#3366cc");

    let ellipse_el = lowered.elements.iter().find(|e| e.kind == "ellipse").expect("ellipse");
    assert!((ellipse_el.w - 40.0).abs() < 0.5 && (ellipse_el.h - 40.0).abs() < 0.5);

    let line_el = lowered.elements.iter().find(|e| e.kind == "line").expect("diagonal line");
    assert_eq!(line_el.points.len(), 2);
    assert!((line_el.w - 50.0).abs() < 0.1 && (line_el.h - 40.0).abs() < 0.1);

    let freehand_el = lowered.elements.iter().find(|e| e.kind == "freehand").expect("triangle path");
    assert!(freehand_el.d.as_deref().is_some_and(|d| d.starts_with('M') && d.ends_with('Z')));
    assert!(freehand_el.closed);
    assert_eq!(freehand_el.hand, Some(crate::scene::Hand::Clean));

    let trans_el = lowered
        .elements
        .iter()
        .find(|e| e.kind == "rect" && (e.style.opacity - 0.5).abs() < 0.05)
        .expect("translucent rect");
    assert!((trans_el.style.opacity - 0.5).abs() < 0.05);
}

#[test]
fn overlapping_preserved_regions_merge_preserve_z_order_and_suppress_raster_covered_natives() {
    let regions = vec![
        PreservedRegion { bbox: [10.0, 10.0, 50.0, 50.0], reason: "uncertain_shape", order_min: 1, order_max: 2 },
        PreservedRegion { bbox: [52.0, 12.0, 90.0, 50.0], reason: "unsupported_shape", order_min: 3, order_max: 5 },
        PreservedRegion { bbox: [200.0, 200.0, 240.0, 240.0], reason: "uncertain_shape", order_min: 10, order_max: 10 },
    ];
    let merged = merge_preserved(&regions, 4.0);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].bbox, [10.0, 10.0, 90.0, 50.0]);
    assert_eq!(merged[0].order_min, 1);
    assert_eq!(merged[0].order_max, 5);

    // Z-order test in lower_page: preserved region at order_max=2 must appear BEFORE native rect at order=5.
    let mut p = Pdf::new();
    p.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>")
        .obj(3, "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
        .stream(5, "", b"1 0 0 rg 10 100 40 40 re f");
    let bytes = p.finish("/Root 1 0 R");
    let mut ir = PdfReader::open(&bytes, Limits::default())
        .unwrap()
        .extract_page(1, &ExtractOptions::default(), Deadline::none())
        .unwrap();
    ir.shapes[0].order = 5;
    ir.preserved.push(PreservedRegion {
        bbox: [10.0, 50.0, 60.0, 110.0],
        reason: "uncertain_shape",
        order_min: 1,
        order_max: 2,
    });
    let lowered = lower_page(&ir, &LowerOptions { scale: 1.0, ..LowerOptions::default() });
    assert_eq!(lowered.elements.len(), 2);
    // Preserved placeholder (order_max=2) comes before native rect (order=5).
    assert!(lowered.elements[0].locked, "preserved region should be ordered at order_max=2 before order=5");
    assert!(!lowered.elements[1].locked);

    // When pdftoppm is installed, a RasterCrop suppresses native elements wholly inside it with order <= order_max.
    if let Some(r) = raster::probe(None) {
        // Build a PDF with an opaque rect inside a soft-masked region (order 0 and 1), plus a rect after (order 2).
        let mut p2 = Pdf::new();
        p2.obj(1, "<< /Type /Catalog /Pages 2 0 R >>")
            .obj(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>")
            .obj(3, "<< /Type /Page /Parent 2 0 R /Resources << /ExtGState << /GS1 4 0 R >> >> /Contents 5 0 R >>")
            .obj(4, "<< /Type /ExtGState /SMask << /Type /Mask /S /Alpha >> >>")
            .stream(5, "", b"1 0 0 rg 30 130 20 20 re f q /GS1 gs 0 1 0 rg 20 120 60 60 re f Q 0 0 1 rg 35 135 10 10 re f");
        let bytes2 = p2.finish("/Root 1 0 R");
        let tools = Tools { raster: Some(r), ocr: None };
        let out = convert_page(&bytes2, 1, &LowerOptions { scale: 1.0, raster_long_edge: 300, ..LowerOptions::default() }, &tools, &std::env::temp_dir()).unwrap();
        assert_eq!(out.preserved.len(), 1);
        assert_eq!(out.preserved[0].handling, PreservedHandling::RasterCrop);
        // The earlier red rect (order 0) inside the crop is suppressed; only the RasterCrop and the later blue rect (order 2) remain.
        let rects: Vec<_> = out.elements.iter().filter(|e| e.kind == "rect").collect();
        assert_eq!(rects.len(), 1, "only later blue rect should remain, got {rects:?}");
        assert_eq!(rects[0].style.fill, "#0000ff");
    }
}

#[test]
fn per_page_fallback_density_threshold_collapses_many_regions() {
    let bytes = Pdf::one_page(b"1 0 0 rg 10 10 20 20 re f", HELV, "[0 0 612 792]");
    let mut ir = PdfReader::open(&bytes, Limits::default())
        .unwrap()
        .extract_page(1, &ExtractOptions::default(), Deadline::none())
        .unwrap();
    for i in 0..9 {
        let x = 10.0 + (i as f64) * 50.0;
        ir.preserved.push(PreservedRegion {
            bbox: [x, 100.0, x + 20.0, 120.0],
            reason: "uncertain_shape",
            order_min: i + 1,
            order_max: i + 1,
        });
    }
    let lowered = lower_page(&ir, &LowerOptions { scale: 1.0, ..LowerOptions::default() });
    assert_eq!(lowered.preserved.len(), 1);
    assert_eq!(lowered.preserved[0].reason, "page_flattened_complex");
    assert_eq!(lowered.preserved[0].bbox_pt, [0.0, 0.0, 612.0, 792.0]);
    assert_eq!(lowered.elements.len(), 1, "duplicate native elements must be suppressed");
    assert!(lowered.issues.iter().any(|i| i.code == "page_flattened_complex"));
}

#[test]
fn pdf_lowering_normalizes_unbacked_black_ink_and_tables_for_dark_theme() {
    let bytes = Pdf::one_page(
        b"0 0 0 rg BT /F1 12 Tf 72 700 Td (Unbacked) Tj ET \
          0 0 0 RG 72 680 m 200 680 l S \
          1 1 1 rg 100 400 200 100 re f \
          0 0 0 rg BT /F1 12 Tf 120 450 Td (OnWhite) Tj ET",
        HELV,
        "[0 0 612 792]",
    );
    let mut ir = PdfReader::open(&bytes, Limits::default())
        .unwrap()
        .extract_page(1, &ExtractOptions::default(), Deadline::none())
        .unwrap();
    ir.tables.push(super::Table {
        bbox: [72.0, 200.0, 300.0, 260.0],
        xs: Vec::new(),
        ys: Vec::new(),
        cells: vec![vec!["A".into(), "B".into()], vec!["1".into(), "2".into()]],
        run_ids: Vec::new(),
        order: 99,
    });
    ir.preserved.push(PreservedRegion {
        bbox: [72.0, 100.0, 200.0, 140.0],
        reason: "uncertain_shape",
        order_min: 100,
        order_max: 100,
    });

    let mut lowered = lower_page(&ir, &LowerOptions { scale: 1.0, ..LowerOptions::default() });
    let unbacked = lowered
        .elements
        .iter()
        .find(|e| e.kind == "text" && e.label.as_deref() == Some("Unbacked"))
        .expect("unbacked text");
    assert_eq!(unbacked.style.stroke, "auto");
    assert_eq!(unbacked.style.text_color, None);

    let on_white = lowered
        .elements
        .iter()
        .find(|e| e.kind == "text" && e.label.as_deref() == Some("OnWhite"))
        .expect("text on white rect");
    assert_eq!(on_white.style.stroke, "#000000");
    assert_eq!(on_white.style.text_color.as_deref(), Some("#000000"));

    let line = lowered.elements.iter().find(|e| e.kind == "line").expect("line");
    assert_eq!(line.style.stroke, "auto");

    let table = lowered.elements.iter().find(|e| e.kind == "table").expect("table");
    assert_eq!(table.style.stroke, "auto");
    assert_eq!(table.style.fill, "auto");
    assert_eq!(table.style.text_color, None);

    let placeholder = lowered
        .elements
        .iter()
        .find(|e| e.kind == "rect" && e.locked)
        .expect("placeholder");
    assert_eq!(placeholder.style.stroke, "auto");
    assert_eq!(placeholder.style.fill, "#8a93b21c");
    assert_eq!(placeholder.style.text_color, None);

    let dark = crate::render::Theme::on_paper(None, true);
    crate::contrast::adapt_imported_elements(&mut lowered.elements, &dark);
    let on_white_after = lowered
        .elements
        .iter()
        .find(|e| e.kind == "text" && e.label.as_deref() == Some("OnWhite"))
        .unwrap();
    assert_eq!(on_white_after.style.text_color.as_deref(), Some("#000000"));
}

#[path = "fixture_tests.rs"]
mod fixture_tests;
