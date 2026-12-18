//! Fixture tests: small synthetic packages built in memory. No client files and no Office install.

use super::*;

const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

const STYLES: &str = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="1"><numFmt numFmtId="164" formatCode="&quot;€&quot;#,##0.00"/></numFmts>
  <cellXfs count="4">
    <xf numFmtId="0"/>
    <xf numFmtId="9"/>
    <xf numFmtId="14"/>
    <xf numFmtId="164"/>
  </cellXfs>
</styleSheet>"#;

/// Index 0 is a rich-text title with a phonetic guide, which must not appear in the text.
const SHARED: &str = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <si><r><t xml:space="preserve">Quarterly </t></r><r><rPr><b/></rPr><t>sales</t></r><rPh sb="0" eb="1"><t>KWA</t></rPh></si>
  <si><t>Region</t></si>
  <si><t>North</t></si>
  <si><t>South</t></si>
  <si><t>Line_x0020_one</t></si>
  <si><t>East</t></si>
</sst>"#;

const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn workbook_xml(date1904: bool, sheets: &str, names: &str) -> String {
    format!(
        r#"<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}">
  <workbookPr date1904="{}"/>
  <sheets>{sheets}</sheets>
  <definedNames>{names}</definedNames>
</workbook>"#,
        if date1904 { 1 } else { 0 }
    )
}

const WB_RELS_FULL: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet3.xml"/>
  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chartsheet" Target="chartsheets/sheet1.xml"/>
  <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
  <Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

const SUMMARY_SHEET: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <dimension ref="A1:XFD1048576"/>
  <sheetFormatPr defaultRowHeight="15"/>
  <cols><col min="2" max="3" width="20" customWidth="1"/></cols>
  <sheetData>
    <row r="1"><c r="A1" t="s"><v>0</v></c></row>
    <row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2" t="inlineStr"><is><t>Q1</t></is></c><c r="C2" t="inlineStr"><is><t>Q2</t></is></c></row>
    <row r="3"><c r="A3" t="s"><v>2</v></c><c r="B3"><v>10</v></c><c r="C3"><v>12.5</v></c></row>
    <row r="4"><c r="A4" t="s"><v>3</v></c><c r="B4"><v>1.5E1</v></c><c r="C4"><f>B4*2</f><v>30</v></c></row>
    <row r="5"><c r="A5" t="s"><v>5</v></c><c r="B5" s="1"/><c r="C5"><f>SUM(B3:B4)</f></c></row>
    <row r="7"><c r="A7" s="1"><v>0.25</v></c></row>
    <row r="8"><c r="A8" s="2"><v>45292</v></c></row>
    <row r="9" hidden="1"><c r="A9"><v>99</v></c></row>
    <row r="10"><c r="E10" s="3"><v>1234.5</v></c></row>
    <row r="1048576"><c r="XFD1048576"><v>1</v></c></row>
  </sheetData>
  <mergeCells count="1"><mergeCell ref="A1:C1"/></mergeCells>
  <drawing r:id="rId1"/>
  <tableParts count="1"><tablePart r:id="rId2"/></tableParts>
</worksheet>"#;

const SUMMARY_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
</Relationships>"#;

const TABLE: &str = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Sales" displayName="Sales" ref="A2:C5">
  <tableColumns count="3"><tableColumn id="1" name="Region"/><tableColumn id="2" name="Q1"/><tableColumn id="3" name="Q2"/></tableColumns>
</table>"#;

const DRAWING: &str = r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <xdr:twoCellAnchor>
    <xdr:from><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>11</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
    <xdr:to><xdr:col>9</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>26</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
    <xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="2" name="Sales chart"/></xdr:nvGraphicFramePr>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
        <c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId1"/>
      </a:graphicData></a:graphic>
    </xdr:graphicFrame>
  </xdr:twoCellAnchor>
</xdr:wsDr>"#;

const DRAWING_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
</Relationships>"#;

const CHART: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <c:chart>
    <c:plotArea><c:barChart><c:barDir val="col"/>
      <c:ser><c:idx val="0"/>
        <c:tx><c:strRef><c:f>Summary!$B$2</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Q1</c:v></c:pt></c:strCache></c:strRef></c:tx>
        <c:cat><c:strRef><c:f>Summary!$A$3:$A$5</c:f><c:strCache><c:ptCount val="3"/>
          <c:pt idx="0"><c:v>North</c:v></c:pt><c:pt idx="1"><c:v>South</c:v></c:pt><c:pt idx="2"><c:v>East</c:v></c:pt>
        </c:strCache></c:strRef></c:cat>
        <c:val><c:numRef><c:f>Summary!$B$3:$B$5</c:f><c:numCache><c:ptCount val="3"/>
          <c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>15</c:v></c:pt>
        </c:numCache></c:numRef></c:val>
      </c:ser>
    </c:barChart></c:plotArea>
  </c:chart>
</c:chartSpace>"#;

fn full_package() -> MemoryParts {
    let sheets = r#"<sheet name="Summary" sheetId="1" r:id="rId1"/>
        <sheet name="Hidden" sheetId="2" state="hidden" r:id="rId2"/>
        <sheet name="Empty" sheetId="3" r:id="rId3"/>
        <sheet name="Charts" sheetId="4" r:id="rId4"/>"#;
    let names =
        r#"<definedName name="_xlnm.Print_Area" localSheetId="0">Summary!$A$1:$E$12</definedName>"#;
    MemoryParts::default()
        .with("_rels/.rels", ROOT_RELS)
        .with("xl/workbook.xml", workbook_xml(false, sheets, names))
        .with("xl/_rels/workbook.xml.rels", WB_RELS_FULL)
        .with("xl/sharedStrings.xml", SHARED)
        .with("xl/styles.xml", STYLES)
        .with("xl/worksheets/sheet1.xml", SUMMARY_SHEET)
        .with("xl/worksheets/_rels/sheet1.xml.rels", SUMMARY_RELS)
        .with("xl/tables/table1.xml", TABLE)
        .with("xl/drawings/drawing1.xml", DRAWING)
        .with("xl/drawings/_rels/drawing1.xml.rels", DRAWING_RELS)
        .with("xl/charts/chart1.xml", CHART)
        .with(
            "xl/worksheets/sheet2.xml",
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>5</v></c></row></sheetData></worksheet>"#,
        )
        .with(
            "xl/worksheets/sheet3.xml",
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>"#,
        )
}

fn sum_populated(section: &Section) -> u64 {
    section.blocks.iter().map(|b| b.populated).sum()
}

#[test]
fn workbook_structure_states_names_and_exclusions() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let names: Vec<&str> = book.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Summary", "Hidden", "Empty", "Charts"]);
    assert_eq!(book.sheets[1].state, SheetState::Hidden);
    assert_eq!(book.sheets[3].kind, SheetKind::Chartsheet);
    assert_eq!(book.date_system, DateSystem::Date1900);
    assert_eq!(book.defined_names[0].scope, Some(1));
    assert_eq!(book.defined_names[0].refers_to, "Summary!$A$1:$E$12");
    assert_eq!(default_sheets(&book), vec![1, 3]);
    assert_eq!(
        excluded_sheets(&book),
        vec![(2, "hidden_sheet_excluded"), (4, "chartsheet_excluded")]
    );
}

#[test]
fn summary_cells_types_formulas_and_display() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let read = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap();
    let cells = &read.sheet.cells;

    // Rich text joins its runs and drops the phonetic guide.
    assert_eq!(cells[&(1, 1)].value, Value::Text("Quarterly sales".into()));
    // Inline strings and shared strings with `_x0020_` escapes.
    assert_eq!(cells[&(2, 2)].value, Value::Text("Q1".into()));
    assert_eq!(cells[&(5, 1)].value, Value::Text("East".into()));
    // Numbers in exponent form.
    assert_eq!(cells[&(4, 2)].value, Value::Number(15.0));
    assert_eq!(cells[&(4, 2)].display, "15");
    // Cached formula result is used as stored and marked as cached.
    assert_eq!(cells[&(4, 3)].value, Value::Number(30.0));
    assert_eq!(cells[&(4, 3)].cache, Cache::Cached);
    // A formula without a cache is missing, never zero.
    assert_eq!(cells[&(5, 3)].value, Value::Missing);
    assert_eq!(cells[&(5, 3)].cache, Cache::Missing);
    assert_eq!(cells[&(5, 3)].display, "");
    // Formats: percent, built-in date, custom currency.
    assert_eq!(cells[&(7, 1)].display, "25%");
    assert_eq!(cells[&(8, 1)].display, "2024-01-01");
    assert_eq!(cells[&(10, 5)].display, "€1,234.50");
    // Styled-but-empty B5 is not stored, and the sparse far cell does not densify the sheet.
    assert!(!cells.contains_key(&(5, 2)));
    assert_eq!(cells.len(), 17);

    assert_eq!(read.issues.count("formula_cache_missing"), 1);
    assert_eq!(read.issues.count("formula_cached"), 1);
    assert_eq!(read.sheet.merges, vec![Rect::new(1, 1, 1, 3).unwrap()]);
}

#[test]
fn summary_sections_cover_every_visible_cell_exactly_once() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let read = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap();
    let section = &read.section;

    // Visible populated cells are 16: 17 stored, minus the hidden row 9.
    assert_eq!(section.stats.visible_cells, 16);
    assert_eq!(section.stats.hidden_cells, 1);
    assert_eq!(read.sheet.hidden_rows, vec![9]);

    // Table first (rows 2-5), with the title above it as its label. Then the narrow percent and date
    // column, then the two single cells far away.
    let rects: Vec<Rect> = section.blocks.iter().map(|b| b.rect).collect();
    assert_eq!(
        rects,
        vec![
            Rect::new(2, 1, 5, 3).unwrap(),
            Rect::new(7, 1, 8, 1).unwrap(),
            Rect::new(10, 5, 10, 5).unwrap(),
            Rect::new(
                ranges::MAX_ROW,
                ranges::MAX_COL,
                ranges::MAX_ROW,
                ranges::MAX_COL
            )
            .unwrap(),
        ]
    );
    assert_eq!(section.blocks[0].origin, Origin::Table("Sales".into()));
    assert_eq!(
        section.blocks[0].label,
        Some(Label {
            at: CellRef { row: 1, col: 1 },
            text: "Quarterly sales".into()
        })
    );
    // Coverage: populated + labels == visible cells. Geometry: no two blocks overlap.
    let labels = section.blocks.iter().filter(|b| b.label.is_some()).count() as u64;
    assert_eq!(sum_populated(section) + labels, section.stats.visible_cells);
    for (i, a) in section.blocks.iter().enumerate() {
        for b in &section.blocks[i + 1..] {
            assert!(!a.rect.intersects(&b.rect));
        }
    }
    assert_eq!(section.issues.count("merge_crosses_block"), 0);
}

#[test]
fn summary_chart_links_to_the_table_block() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let read = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap();
    assert_eq!(read.drawings.len(), 1);
    assert_eq!(read.drawings[0].kind, ObjKind::Chart);
    // Anchor at E12. Columns B:C are 20 chars (140 px each), so E starts at (4 * 61 + 2 * 79) px =
    // 402 px = 301.5 pt. Row 12 starts after eleven 15 pt rows, one of them hidden: 150 pt.
    let [x, y, _, _] = read.drawings[0].rect_pt;
    assert!((x - 301.5).abs() < 1e-9, "x = {x}");
    assert!((y - 150.0).abs() < 1e-9, "y = {y}");
    assert_eq!(read.charts.len(), 1);
    let chart = &read.charts[0];
    assert_eq!(chart.name, "Sales chart");
    assert_eq!(chart.spec.kinds, vec![ChartKind::Bar]);
    assert_eq!(
        chart.spec.series[0].values,
        vec![Some(10.0), Some(15.0), None]
    );
    assert_eq!(
        chart.spec.series[0].categories,
        vec![
            Some("North".into()),
            Some("South".into()),
            Some("East".into())
        ]
    );
    assert_eq!(
        chart.decision,
        ChartDecision::Linked {
            rect: Rect::new(2, 1, 5, 2).unwrap()
        }
    );
}

#[test]
fn empty_sheet_keeps_its_heading_and_chartsheets_are_refused() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let empty = read_sheet(&src, &book, 3, &Selection::default(), &Limits::default()).unwrap();
    assert!(empty.section.empty);
    assert_eq!(empty.section.heading, "Empty");
    assert!(empty.section.blocks.is_empty());

    let err = read_sheet(&src, &book, 4, &Selection::default(), &Limits::default()).unwrap_err();
    assert_eq!(err.code, "sheet_not_worksheet");
}

#[test]
fn hidden_sheet_reads_only_when_selected_and_hidden_rows_stay_out() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let hidden = read_sheet(&src, &book, 2, &Selection::default(), &Limits::default()).unwrap();
    assert_eq!(sum_populated(&hidden.section), 1);

    let sel = Selection {
        include_hidden: true,
        ..Selection::default()
    };
    let summary = read_sheet(&src, &book, 1, &sel, &Limits::default()).unwrap();
    // A9 comes back when hidden content is opted in.
    assert_eq!(summary.section.stats.visible_cells, 17);
}

#[test]
fn user_range_takes_priority_over_the_table() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let mut ranges = BTreeMap::new();
    ranges.insert(1, vec![Rect::new(2, 1, 3, 3).unwrap()]);
    let sel = Selection {
        ranges,
        ..Selection::default()
    };
    let read = read_sheet(&src, &book, 1, &sel, &Limits::default()).unwrap();
    // The selection clips everything else: the table rows below the rectangle, and the other cells,
    // are outside scope. So the only block is the user rectangle.
    assert_eq!(read.section.blocks.len(), 1);
    let only = &read.section.blocks[0];
    assert_eq!(only.origin, Origin::UserRange);
    assert_eq!(only.rect, Rect::new(2, 1, 3, 3).unwrap());
    assert_eq!(only.populated, 6);
    assert!(read.section.stats.outside_selection > 0);
    // The chart is no longer contained in one block, so it becomes standalone data.
    assert!(matches!(
        read.charts[0].decision,
        ChartDecision::Standalone {
            reason: ChartReason::PartialTable,
            ..
        }
    ));
}

#[test]
fn ranges_are_validated_and_reversed_ranges_refused() {
    assert!(parse_range("A5:A1").is_err());
    assert!(parse_range("A0:B2").is_err());
    assert!(parse_range("XFE1").is_err());
    assert_eq!(parse_range("$B$2").unwrap(), Rect::new(2, 2, 2, 2).unwrap());
}

fn single_sheet(date1904: bool, sheet_xml: &str) -> MemoryParts {
    let sheets = r#"<sheet name="S" sheetId="1" r:id="rId1"/>"#;
    MemoryParts::default()
        .with("_rels/.rels", ROOT_RELS)
        .with("xl/workbook.xml", workbook_xml(date1904, sheets, ""))
        .with(
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
              <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
              <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
              <Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
            </Relationships>"#,
        )
        .with("xl/sharedStrings.xml", SHARED)
        .with("xl/styles.xml", STYLES)
        .with("xl/worksheets/sheet1.xml", sheet_xml)
}

#[test]
fn date_system_1904_and_1900_epoch_edges() {
    let body = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
        <row r="1"><c r="A1" s="2"><v>0</v></c></row>
        <row r="2"><c r="A2" s="2"><v>60</v></c></row>
        <row r="3"><c r="A3" s="2"><v>0</v></c></row>
      </sheetData></worksheet>"#;

    let src = single_sheet(true, body);
    let book = open(&src, &Limits::default()).unwrap();
    let read = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap();
    assert_eq!(read.sheet.cells[&(1, 1)].display, "1904-01-01");

    // In the 1900 system serial 0 names no day: show the stored number and warn. Both A1 and A3 hold 0.
    let src = single_sheet(false, body);
    let book = open(&src, &Limits::default()).unwrap();
    let read = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap();
    assert_eq!(read.sheet.cells[&(3, 1)].display, "0");
    assert_eq!(read.sheet.cells[&(2, 1)].display, "1900-02-29");
    assert_eq!(read.issues.count("date_out_of_range"), 2);
}

#[test]
fn doctype_in_a_sheet_is_refused_before_entities_resolve() {
    let body = r#"<?xml version="1.0"?><!DOCTYPE worksheet [<!ENTITY x SYSTEM "file:///etc/passwd">]>
      <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
      <row r="1"><c r="A1" t="inlineStr"><is><t>&x;</t></is></c></row></sheetData></worksheet>"#;
    let src = single_sheet(false, body);
    let book = open(&src, &Limits::default()).unwrap();
    let err = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap_err();
    assert_eq!(err.code, "dtd_rejected");
}

#[test]
fn populated_cell_budget_is_enforced_with_a_range_hint() {
    let src = full_package();
    let book = open(&src, &Limits::default()).unwrap();
    let limits = Limits {
        max_populated_cells: 3,
        ..Limits::default()
    };
    let err = read_sheet(&src, &book, 1, &Selection::default(), &limits).unwrap_err();
    assert_eq!(err.code, "budget_exceeded");
    assert!(err.detail.contains("choose a range"));
}

#[test]
fn duplicate_cells_and_bad_references_are_malformed() {
    let dup = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
      <row r="1"><c r="A1"><v>1</v></c><c r="A1"><v>2</v></c></row></sheetData></worksheet>"#;
    let src = single_sheet(false, dup);
    let book = open(&src, &Limits::default()).unwrap();
    let err = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap_err();
    assert_eq!(err.code, "duplicate_cell");

    let outside = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
      <row r="1"><c r="A2"><v>1</v></c></row></sheetData></worksheet>"#;
    let src = single_sheet(false, outside);
    let book = open(&src, &Limits::default()).unwrap();
    let err = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap_err();
    assert_eq!(err.code, "malformed_part");
}

#[test]
fn invalid_numbers_are_not_guessed() {
    let body = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
      <row r="1"><c r="A1"><v>inf</v></c><c r="B1"><v>NaN</v></c><c r="C1" t="b"><v>1</v></c></row>
      </sheetData></worksheet>"#;
    let src = single_sheet(false, body);
    let book = open(&src, &Limits::default()).unwrap();
    let read = read_sheet(&src, &book, 1, &Selection::default(), &Limits::default()).unwrap();
    assert!(!read.sheet.cells.contains_key(&(1, 1)));
    assert!(!read.sheet.cells.contains_key(&(1, 2)));
    assert_eq!(read.sheet.cells[&(1, 3)].display, "TRUE");
    assert_eq!(read.issues.count("invalid_cell_value"), 2);
}

// ---------------------------------------------------------------- real fixture files

fn fixture(name: &str) -> Vec<u8> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let candidates = vec![root.join("tests/fixtures/smart_import").join(name)];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(&path) {
            return bytes;
        }
    }
    panic!("smart_import fixture {name} not found");
}

fn table_elements(section: &NativeSection) -> Vec<(&TileRecord, &crate::scene::TableData)> {
    section
        .tiles
        .iter()
        .filter_map(|tile| {
            let element = section.elements.iter().find(|e| e.id == tile.element_id)?;
            Some((tile, element.table.as_ref()?))
        })
        .collect()
}

#[test]
fn fixture_probe_lists_real_workbook_sheets_and_visibility() {
    let bytes = fixture("workbook-basic.xlsx");
    let info = probe(&bytes).unwrap();
    assert_eq!(
        info.sheets
            .iter()
            .map(|s| (s.ordinal, s.name.as_str(), s.visible, s.hidden))
            .collect::<Vec<_>>(),
        vec![
            (1, "Summary", true, false),
            (2, "Empty", true, false),
            (3, "Tables", true, false),
            (4, "Hidden Log", false, true),
        ]
    );
    assert_eq!(info.sheets[3].state, SheetState::Hidden);
    assert_eq!(info.sheets[0].kind, SheetKind::Worksheet);
    assert_eq!(info.sheets[0].sheet_id, "1");
    assert_eq!(info.sheets[0].rid, "rId1");
    assert_eq!(info.default_ordinals, vec![1, 2, 3]);
    assert_eq!(info.date_system, DateSystem::Date1900);
    assert_eq!(info.defined_names[0].refers_to, "Summary!$B$15");
    assert_eq!(info.defined_names[0].scope, Some(1));

    let bytes = fixture("workbook-1904.xlsx");
    let info = probe(&bytes).unwrap();
    assert_eq!(info.date_system, DateSystem::Date1904);
    assert_eq!(info.sheets.len(), 1);
    assert_eq!(info.sheets[0].name, "Epoch");
    assert_eq!(info.default_ordinals, vec![1]);
}

#[test]
fn fixture_workbook_basic_converts_to_named_sections_tables_and_standalone_chart() {
    let bytes = fixture("workbook-basic.xlsx");
    let out = convert(&bytes, &Selection::default()).unwrap();
    assert_eq!(out.selected, vec![1, 2, 3]);
    assert_eq!(
        out.sheets
            .iter()
            .map(|s| s.heading.as_str())
            .collect::<Vec<_>>(),
        vec!["Summary", "Empty", "Tables"]
    );
    // Hidden Log is excluded with a visible finding.
    assert!(
        out.skipped
            .iter()
            .any(|s| s.ordinal == 4 && s.reason == "hidden_sheet_excluded")
    );
    assert_eq!(out.issues.count("hidden_sheet_excluded"), 1);

    let summary = &out.sheets[0];
    assert!(!summary.empty);
    // The section has its heading first (no opaque white backdrop), and membership covers all elements.
    assert_eq!(summary.elements[0].kind, "text");
    assert_eq!(summary.elements[0].label.as_deref(), Some("Summary"));
    assert!(!summary.elements.iter().any(|e| e.kind == "rect" && e.locked));
    assert_eq!(summary.members.len(), summary.elements.len());
    assert!(
        summary
            .members
            .iter()
            .all(|id| summary.elements.iter().any(|e| &e.id == id))
    );
    assert_eq!(summary.stats.hidden_row_cells, 4);
    assert_eq!(summary.issues.count("hidden_rows_excluded"), 4);
    assert_eq!(summary.issues.count("formula_cache_missing"), 1);
    assert_eq!(summary.issues.count("formula_cached"), 3);

    // Every visible table cell keeps its display text and typed result markers, and block labels
    // become ordinary text elements.
    let mut texts: Vec<String> = table_elements(summary)
        .iter()
        .flat_map(|(_, table)| table.rows.iter().flatten().cloned())
        .collect();
    texts.extend(
        summary
            .elements
            .iter()
            .filter(|e| e.kind == "text")
            .filter_map(|e| e.label.clone()),
    );
    let text: String = texts.join("\n");
    for expected in [
        "Quarterly Summary",
        "25%",
        "€12,000.00",
        "2023-03-15",
        "1900-02-29",
        "00123",
        "[no cached value B11]",
        "TRUE",
        "North",
        "Islands",
        "End marker",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text:?}");
    }
    assert!(
        !text.contains("East"),
        "hidden row 6 must not be in a table"
    );

    // The chart cache references a hidden row: it becomes standalone data with that point omitted.
    assert_eq!(summary.charts.len(), 1);
    let chart_record = &summary.charts[0];
    assert_eq!(chart_record.name, "Revenue by region");
    assert_eq!(chart_record.mode, ChartMode::Standalone);
    assert_eq!(chart_record.hidden_points, 1);
    assert_eq!(summary.issues.count("chart_hidden_row_not_plotted"), 1);
    let chart_el = summary
        .elements
        .iter()
        .find(|e| e.id == chart_record.element_id)
        .unwrap();
    let source = &chart_el.chart.as_ref().unwrap().text;
    assert!(source.starts_with("chart bar\n"));
    assert!(source.contains("title Revenue by region\n"));
    assert!(source.contains("data\n"));
    assert!(!source.contains("East"));
    assert!(!source.contains("data_from"));
    assert!(source.contains("North,12000"));
    assert!(source.contains("South,8500"));
    assert!(source.contains("West,9900"));
    assert!(source.contains("Islands,4300"));
    assert!(
        !source.contains("15250"),
        "hidden East value must not be plotted"
    );
    assert!(crate::chart::check(source).is_ok());

    // Empty sheet: heading only, still a named section.
    let empty = &out.sheets[1];
    assert!(empty.empty);
    assert_eq!(empty.elements.len(), 1);
    assert!(empty.tiles.is_empty());
    assert!(empty.charts.is_empty());
    assert_eq!(empty.elements[0].label.as_deref(), Some("Empty"));

    // Tables: hidden column C is omitted with its count; structured table header is repeated; the
    // narrow column is data.
    let tables = &out.sheets[2];
    assert!(!tables.empty);
    assert_eq!(tables.issues.count("hidden_columns_excluded"), 5);
    assert_eq!(tables.stats.hidden_col_cells, 5);
    assert!(
        tables
            .elements
            .iter()
            .any(|e| e.kind == "text" && e.label.as_deref() == Some("Inventory"))
    );
    let pairs = table_elements(tables);
    assert_eq!(pairs.len(), 2);
    let inventory = pairs
        .iter()
        .map(|(_, t)| t)
        .find(|t| t.rows.iter().any(|r| r.contains(&"SKU".to_owned())))
        .unwrap();
    assert!(inventory.header);
    assert_eq!(
        inventory.rows,
        vec![
            vec!["SKU".to_owned(), "Name".to_owned()],
            vec!["00123".to_owned(), "Bolt".to_owned()],
            vec!["00456".to_owned(), "Nut".to_owned()],
            vec!["00789".to_owned(), "Washer".to_owned()],
            vec!["01011".to_owned(), "Spring".to_owned()],
        ]
    );
    let notes = pairs
        .iter()
        .map(|(_, t)| t)
        .find(|t| t.rows.iter().any(|r| r.contains(&"Notes".to_owned())))
        .unwrap();
    assert_eq!(
        notes.rows,
        vec![
            vec!["Notes".to_owned()],
            vec!["a".to_owned()],
            vec!["b".to_owned()],
            vec!["c".to_owned()],
        ]
    );

    // Selecting the hidden sheet explicitly is opt-in.
    let sel = Selection {
        sheets: vec![4],
        include_hidden: true,
        ..Selection::default()
    };
    let hidden = convert(&bytes, &sel).unwrap();
    assert_eq!(hidden.selected, vec![4]);
    assert_eq!(hidden.sheets[0].heading, "Hidden Log");
    let hidden_text: String = table_elements(&hidden.sheets[0])
        .iter()
        .flat_map(|(_, t)| t.rows.iter().flatten())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(hidden_text.contains("Internal log"));
    assert!(hidden_text.contains("Do not send to AI implicitly"));
    let blind = Selection {
        sheets: vec![4],
        include_hidden: false,
        ..Selection::default()
    };
    let blind = convert(&bytes, &blind).unwrap();
    assert!(blind.sheets.is_empty());
    assert_eq!(blind.issues.count("hidden_sheet_excluded"), 1);
}

#[test]
fn fixture_workbook_1904_dates_display_with_the_1904_epoch() {
    let bytes = fixture("workbook-1904.xlsx");
    let out = convert(&bytes, &Selection::default()).unwrap();
    assert_eq!(out.sheets.len(), 1);
    let text: Vec<String> = table_elements(&out.sheets[0])
        .iter()
        .flat_map(|(_, t)| t.rows.iter().flatten().cloned())
        .collect();
    assert!(text.contains(&"1904-01-01".to_owned()), "{text:?}");
    assert!(text.contains(&"1904-01-02".to_owned()), "{text:?}");
    assert!(text.contains(&"1908-01-01".to_owned()), "{text:?}");
    assert_eq!(out.sheets[0].stats.visible_cells, 5);
}

fn primary_cells(section: &NativeSection) -> Vec<((u32, u32), String)> {
    let pairs = table_elements(section);
    let mut out = Vec::new();
    for (tile, table) in pairs {
        let offset = usize::from(tile.header_row.is_some());
        if let Some(header) = tile.header_row {
            if tile.header_primary {
                assert_eq!(table.rows.len(), tile.data_rows.len() + 1);
                for (ci, &col) in tile.cols.iter().enumerate() {
                    out.push((
                        (header, col),
                        table.rows[0].get(ci).cloned().unwrap_or_default(),
                    ));
                }
            }
        } else {
            assert_eq!(table.rows.len(), tile.data_rows.len());
        }
        for (ri, &row) in tile.data_rows.iter().enumerate() {
            for (ci, &col) in tile.cols.iter().enumerate() {
                out.push((
                    (row, col),
                    table.rows[ri + offset].get(ci).cloned().unwrap_or_default(),
                ));
            }
        }
    }
    out
}

#[test]
fn fixture_tables_boundary_cells_tiles_and_byte_ceiling() {
    let bytes = fixture("tables-boundary.xlsx");
    let probe = probe(&bytes).unwrap();
    assert_eq!(probe.sheets.len(), 9);
    assert!(probe.sheets.iter().all(|s| s.visible && !s.hidden));
    assert_eq!(probe.default_ordinals, (1..=9).collect::<Vec<_>>());

    let out = convert(&bytes, &Selection::default()).unwrap();
    assert_eq!(out.selected, (1..=9).collect::<Vec<_>>());
    assert_eq!(out.sheets.len(), 9);
    assert_eq!(out.issues.items().len(), 0, "{:?}", out.issues);
    assert_eq!(
        out.sheets
            .iter()
            .map(|s| s.stats.visible_cells)
            .collect::<Vec<_>>(),
        vec![1999, 2000, 2001, 80, 82, 200, 201, 5020, 5000]
    );

    // 1,999 / 2,000 / 2,001 cells: exact cell coverage and table dimensions.
    let (c1999, c2000, c2001) = (&out.sheets[0], &out.sheets[1], &out.sheets[2]);
    for (section, populated) in [(c1999, 1999usize), (c2000, 2000), (c2001, 2001)] {
        let cells = primary_cells(section);
        let unique: BTreeSet<(u32, u32)> = cells.iter().map(|(at, _)| *at).collect();
        assert_eq!(
            unique.len(),
            cells.len(),
            "duplicate tile cell in {}",
            section.heading
        );
        assert_eq!(
            cells.iter().filter(|(_, text)| !text.is_empty()).count(),
            populated,
            "{}",
            section.heading
        );
        for (tile, table) in table_elements(section) {
            assert_eq!(table.header, tile.header_row.is_some());
            assert!(table.rows.len() <= 200);
            assert!(table.rows.iter().all(|r| r.len() <= 40));
            assert!(table.rows.iter().flatten().map(String::len).sum::<usize>() <= 500_000);
            assert!(tile.cols.len() <= 40);
            assert_eq!(
                tile.data_rows.len() + usize::from(tile.header_row.is_some()),
                table.rows.len()
            );
        }
    }
    assert_eq!(table_elements(c1999).len(), 1);
    assert_eq!(table_elements(c2000).len(), 1);
    assert_eq!(table_elements(c1999)[0].1.rows.len(), 50);
    assert_eq!(table_elements(c1999)[0].1.rows[49][39], "");
    assert_eq!(table_elements(c2000)[0].1.rows[49][39], "4940");
    // 41 columns: two slices, first 40 columns, second the last column.
    let slices: Vec<usize> = table_elements(c2001)
        .iter()
        .map(|(t, _)| t.cols.len())
        .collect();
    assert_eq!(slices, vec![40, 1]);
    let unique2001: BTreeMap<(u32, u32), String> = primary_cells(c2001).into_iter().collect();
    assert_eq!(unique2001.get(&(49, 33)).map(String::as_str), Some("33"));
    assert_eq!(unique2001.get(&(49, 41)).map(String::as_str), Some(""));
    assert_eq!(unique2001.len() / 41, 49);

    // 40 and 41 columns.
    let cols40 = &out.sheets[3];
    let cols41 = &out.sheets[4];
    assert_eq!(table_elements(cols40).len(), 1);
    assert_eq!(table_elements(cols41).len(), 2);
    assert_eq!(
        table_elements(cols41)
            .iter()
            .map(|(t, _)| t.cols.len())
            .collect::<Vec<_>>(),
        vec![40, 1]
    );
    assert_eq!(primary_cells(cols40).len(), 80);
    assert_eq!(primary_cells(cols41).len(), 82);
    assert!(
        primary_cells(cols40)
            .iter()
            .all(|(_, text)| !text.is_empty())
    );
    assert!(
        primary_cells(cols41)
            .iter()
            .all(|(_, text)| !text.is_empty())
    );

    // 200 and 201 rows.
    let rows200 = &out.sheets[5];
    let rows201 = &out.sheets[6];
    assert_eq!(table_elements(rows200).len(), 1);
    let rows201_tiles: Vec<usize> = table_elements(rows201)
        .iter()
        .map(|(t, _)| t.data_rows.len())
        .collect();
    assert_eq!(rows201_tiles, vec![199, 1]);
    assert_eq!(primary_cells(rows200).len(), 200);
    assert_eq!(primary_cells(rows201).len(), 201);

    // 250 data rows + header × 20 columns: 3 tiles with 99/99/52 data rows and exact coverage.
    let grid = &out.sheets[7];
    let grid_pairs = table_elements(grid);
    let grid_sizes: Vec<usize> = grid_pairs.iter().map(|(t, _)| t.data_rows.len()).collect();
    assert_eq!(grid_sizes, vec![99, 99, 52]);
    assert_eq!(
        grid_pairs
            .iter()
            .map(|(t, _)| (t.header_row, t.header_primary))
            .collect::<Vec<_>>(),
        vec![(Some(1), true), (Some(1), false), (Some(1), false)]
    );
    for (tile, table) in &grid_pairs {
        assert_eq!(tile.cols.len(), 20);
        assert!(table.header);
        assert_eq!(table.rows.len(), tile.data_rows.len() + 1);
        assert_eq!(table.rows[0][..20], grid_pairs[0].1.rows[0][..20]);
        let bytes: usize = table.rows.iter().flatten().map(String::len).sum();
        assert!(bytes <= 500_000);
    }
    let grid_cells = primary_cells(grid);
    assert_eq!(grid_cells.len(), 251 * 20);
    let grid_map: BTreeMap<(u32, u32), String> = grid_cells.into_iter().collect();
    assert_eq!(grid_map.get(&(1, 1)).map(String::as_str), Some("C01"));
    assert_eq!(
        grid_map.get(&(251, 20)).map(String::as_str),
        Some("R250C20")
    );
    assert_eq!(grid_map.values().filter(|t| !t.is_empty()).count(), 5020);

    // 500,000 UTF-8 bytes at the table ceiling: every tile fits the byte budget, and the unique
    // primary cells hold exactly 500,000 bytes.
    let big = &out.sheets[8];
    let big_pairs = table_elements(big);
    assert_eq!(big_pairs.len(), 3);
    for (_, table) in &big_pairs {
        let bytes: usize = table.rows.iter().flatten().map(String::len).sum();
        assert!(bytes <= 500_000, "tile bytes = {bytes}");
        assert!(table.rows.iter().flatten().all(|c| c.len() == 100));
    }
    let big_cells = primary_cells(big);
    assert_eq!(big_cells.len(), 5000);
    let big_bytes: usize = big_cells.iter().map(|(_, c)| c.len()).sum();
    assert_eq!(big_bytes, 500_000);
}

fn assert_output_validates_document(out: &WorkbookOutput) {
    let mut doc = crate::scene::Document::default();
    for section in &out.sheets {
        doc.elements.extend(section.elements.clone());
    }
    doc.validate()
        .unwrap_or_else(|err| panic!("converted elements fail document validation: {err}"));
}

fn tiny_png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

fn media_package() -> MemoryParts {
    let sheets = r#"<sheet name="Pics" sheetId="1" r:id="rId1"/>"#;
    let workbook = format!(
        r#"<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets>{sheets}</sheets></workbook>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
    </Relationships>"#;
    let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
      <sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Hello</t></is></c></row></sheetData>
      <drawing r:id="rId1"/></worksheet>"#;
    let sheet_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
    </Relationships>"#;
    let drawing = r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
      <xdr:oneCellAnchor>
        <xdr:from><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
        <xdr:ext cx="190500" cy="190500"/>
        <xdr:pic><xdr:nvPicPr><xdr:cNvPr id="2" name="Logo"/></xdr:nvPicPr>
          <xdr:blipFill><a:blip r:embed="rId1"/><a:srcRect l="25000" t="0" r="25000" b="0"/></xdr:blipFill></xdr:pic>
      </xdr:oneCellAnchor>
      <xdr:twoCellAnchor>
        <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>3</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
        <xdr:to><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
        <xdr:sp><xdr:nvSpPr><xdr:cNvPr id="3" name="Box"/></xdr:nvSpPr></xdr:sp>
      </xdr:twoCellAnchor>
    </xdr:wsDr>"#;
    let drawing_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image1.png"/>
    </Relationships>"#;
    MemoryParts::default()
        .with("_rels/.rels", ROOT_RELS)
        .with("xl/workbook.xml", workbook)
        .with("xl/_rels/workbook.xml.rels", rels)
        .with("xl/worksheets/sheet1.xml", sheet)
        .with("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels)
        .with("xl/drawings/drawing1.xml", drawing)
        .with("xl/drawings/_rels/drawing1.xml.rels", drawing_rels)
        .with("xl/media/image1.png", tiny_png())
}

#[test]
fn drawing_picture_becomes_native_image_asset_and_shapes_warn() {
    let src = media_package();
    let book = open(&src, &Limits::default()).unwrap();
    let out = convert_from_book(&src, &book, &Selection::default(), &Limits::default()).unwrap();
    assert_eq!(out.sheets.len(), 1);
    assert_eq!(out.assets.len(), 1);
    let asset = &out.assets[0];
    assert!(asset.name.starts_with("sha256-"));
    assert!(asset.name.ends_with(".png"));
    assert_eq!(asset.natural, [2.0, 2.0]);
    assert_eq!(asset.bytes, tiny_png());
    let section = &out.sheets[0];
    let image = section
        .elements
        .iter()
        .find(|e| e.kind == "image")
        .expect("image element");
    let data = image.image.as_ref().unwrap();
    assert_eq!(data.asset, asset.name);
    assert_eq!(data.natural, [2.0, 2.0]);
    assert_eq!(data.crop, Some([0.25, 0.0, 0.5, 1.0]));
    assert_eq!(data.alt.as_deref(), Some("Logo"));
    assert_eq!(section.assets.len(), 1);
    assert_eq!(section.issues.count("drawing_object_unsupported"), 1);
    assert_eq!(section.issues.count("image_unreadable"), 0);
    assert_eq!(section.issues.count("image_missing"), 0);
    // Cells and the image are ordinary native elements in one section.
    let table_text: Vec<String> = table_elements(section)
        .iter()
        .flat_map(|(_, t)| t.rows.iter().flatten().cloned())
        .collect();
    assert!(table_text.contains(&"Hello".to_owned()));
    assert_output_validates_document(&out);
}

fn linked_chart_package() -> MemoryParts {
    let sheets = r#"<sheet name="Data" sheetId="1" r:id="rId1"/>"#;
    let workbook = format!(
        r#"<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets>{sheets}</sheets></workbook>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
    </Relationships>"#;
    let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
      <sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Sales</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>North</t></is></c><c r="B2"><v>10</v></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>South</t></is></c><c r="B3"><v>20</v></c></row>
      </sheetData>
      <drawing r:id="rId1"/></worksheet>"#;
    let sheet_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
    </Relationships>"#;
    let drawing = r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
      <xdr:twoCellAnchor>
        <xdr:from><xdr:col>3</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
        <xdr:to><xdr:col>9</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>12</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
        <xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="2" name="Sales chart"/></xdr:nvGraphicFramePr>
          <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId1"/>
          </a:graphicData></a:graphic>
        </xdr:graphicFrame>
      </xdr:twoCellAnchor>
    </xdr:wsDr>"#;
    let drawing_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
    </Relationships>"#;
    let chart = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
      <c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Sales report</a:t></a:r></a:p></c:rich></c:tx></c:title>
        <c:plotArea><c:barChart><c:barDir val="col"/>
          <c:ser><c:idx val="0"/>
            <c:tx><c:strRef><c:f>Data!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Sales</c:v></c:pt></c:strCache></c:strRef></c:tx>
            <c:cat><c:strRef><c:f>Data!$A$2:$A$3</c:f><c:strCache><c:ptCount val="2"/>
              <c:pt idx="0"><c:v>North</c:v></c:pt><c:pt idx="1"><c:v>South</c:v></c:pt></c:strCache></c:strRef></c:cat>
            <c:val><c:numRef><c:f>Data!$B$2:$B$3</c:f><c:numCache><c:ptCount val="2"/>
              <c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>20</c:v></c:pt></c:numCache></c:numRef></c:val>
          </c:ser>
        </c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
    MemoryParts::default()
        .with("_rels/.rels", ROOT_RELS)
        .with("xl/workbook.xml", workbook)
        .with("xl/_rels/workbook.xml.rels", rels)
        .with("xl/worksheets/sheet1.xml", sheet)
        .with("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels)
        .with("xl/drawings/drawing1.xml", drawing)
        .with("xl/drawings/_rels/drawing1.xml.rels", drawing_rels)
        .with("xl/charts/chart1.xml", chart)
}

#[test]
fn linked_chart_points_at_its_native_table_and_follows_edits() {
    let src = linked_chart_package();
    let book = open(&src, &Limits::default()).unwrap();
    let out = convert_from_book(&src, &book, &Selection::default(), &Limits::default()).unwrap();
    let section = &out.sheets[0];
    assert_eq!(section.charts.len(), 1);
    let record = &section.charts[0];
    assert_eq!(
        record.mode,
        ChartMode::Linked {
            table: section.tiles[0].element_id.clone()
        }
    );
    assert_eq!(record.hidden_points, 0);
    let table_id = section.tiles[0].element_id.clone();
    let chart_el = section
        .elements
        .iter()
        .find(|e| e.id == record.element_id)
        .unwrap();
    let source = &chart_el.chart.as_ref().unwrap().text;
    assert!(source.contains("data_from "));
    assert!(source.contains(&table_id));
    assert!(source.contains("title Sales report"));
    assert!(!source.contains("\ndata\n"));
    assert!(crate::chart::check(source).is_ok());

    // Resolve the link against a copy of the section, then edit the native table and prove the
    // linked chart reads the edited rows.
    let find = |id: &str| section.elements.iter().find(|e| e.id == id);
    let resolved = crate::chart::linked(chart_el, &find).unwrap().unwrap();
    let parsed = crate::chart::parse(&resolved.chart.as_ref().unwrap().text).unwrap();
    assert_eq!(parsed.categories, vec!["North", "South"]);
    assert_eq!(parsed.series[0].values, vec![Some(10.0), Some(20.0)]);

    let mut edited_elements = section.elements.clone();
    let table = edited_elements
        .iter_mut()
        .find(|e| e.id == table_id)
        .unwrap();
    table.table.as_mut().unwrap().rows[2][1] = "25".to_owned();
    let find_edited = |id: &str| edited_elements.iter().find(|e| e.id == id);
    let resolved = crate::chart::linked(chart_el, &find_edited)
        .unwrap()
        .unwrap();
    let parsed = crate::chart::parse(&resolved.chart.as_ref().unwrap().text).unwrap();
    assert_eq!(parsed.series[0].values, vec![Some(10.0), Some(25.0)]);
    assert_output_validates_document(&out);

    // Renumbering maps update the chart's data_from reference with its table.
    let mut section = section.clone();
    let mut remap = BTreeMap::new();
    remap.insert(table_id.clone(), "final-table".to_owned());
    remap.insert(record.element_id.clone(), "final-chart".to_owned());
    remap_ids(&mut section, &remap);
    assert_eq!(section.tiles[0].element_id, "final-table");
    assert_eq!(section.charts[0].element_id, "final-chart");
    assert!(matches!(
        &section.charts[0].mode,
        ChartMode::Linked { table } if table == "final-table"
    ));
    let remapped_chart = section
        .elements
        .iter()
        .find(|e| e.id == "final-chart")
        .unwrap();
    let source = &remapped_chart.chart.as_ref().unwrap().text;
    assert!(source.contains("data_from final-table\n"), "{source}");
    let find_final = |id: &str| section.elements.iter().find(|e| e.id == id);
    let resolved = crate::chart::linked(remapped_chart, &find_final)
        .unwrap()
        .unwrap();
    assert!(resolved.chart.is_some());
}

#[test]
fn fixture_outputs_validate_as_native_documents() {
    for name in [
        "workbook-basic.xlsx",
        "workbook-1904.xlsx",
        "tables-boundary.xlsx",
    ] {
        let bytes = fixture(name);
        let out = convert(&bytes, &Selection::default()).unwrap();
        assert_output_validates_document(&out);
        // Assets name the exact bytes, so the content-addressed asset store can install them.
        for asset in &out.assets {
            assert_eq!(asset.name, crate::assets::name_for(&asset.bytes, "png"));
        }
    }
}

#[test]
fn convert_refuses_non_xlsx_bytes_and_macro_packages() {
    let err = probe(b"not an xlsx").unwrap_err();
    assert_eq!(err.code, "malformed_archive");
    let err = convert(b"PK\x03\x04", &Selection::default()).unwrap_err();
    assert_eq!(err.code, "malformed_archive");
    // An OPC package with content types but no workbook declaration is refused.
    let src = MemoryParts::default().with(
        "[Content_Types].xml",
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
    );
    assert_eq!(
        validate_xlsx_package(&src).unwrap_err().code,
        "not_xlsx_package"
    );
    let macro_src = MemoryParts::default().with(
        "[Content_Types].xml",
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.ms-excel.sheet.macroEnabled.main+xml"/></Types>"#,
    );
    assert_eq!(
        validate_xlsx_package(&macro_src).unwrap_err().code,
        "unsupported_active_content"
    );
}

#[test]
fn xlsx_import_uses_theme_native_elements_and_is_legible_on_dark_theme() {
    let bytes = fixture("workbook-basic.xlsx");
    let out = convert(&bytes, &Selection::default()).unwrap();
    let summary = &out.sheets[0];

    // No opaque white sheet backdrop rect.
    assert!(!summary.elements.iter().any(|e| e.kind == "rect" && e.locked));
    for e in &summary.elements {
        match e.kind.as_str() {
            "text" => {
                assert_eq!(e.style.stroke, "auto");
                assert_eq!(e.style.text_color, None);
            }
            "table" => {
                assert_eq!(e.style.stroke, "auto");
                assert_eq!(e.style.fill, "auto");
                assert_eq!(e.style.text_color, None);
            }
            "chart" => {
                assert_eq!(e.style.stroke, "auto");
                assert_eq!(e.style.fill, "transparent");
            }
            _ => {}
        }
    }

    let dark = crate::render::Theme::on_paper(None, true);
    let mut adapted = summary.elements.clone();
    crate::contrast::adapt_imported_elements(&mut adapted, &dark);
    for t in adapted.iter().filter(|e| e.kind == "table") {
        let header = dark.table_header(t);
        let body_ink = dark.table_cell_text(t, false, header);
        let head_ink = dark.table_cell_text(t, true, header);
        assert!(crate::render::Theme::contrast_ratio(body_ink, dark.panel) >= 4.5);
        assert!(
            crate::render::Theme::contrast_ratio(
                head_ink,
                crate::render::Theme::composite_over(header, dark.panel)
            ) >= 4.5
        );
        assert_eq!(dark.table_rule(t), dark.border);
    }
}
