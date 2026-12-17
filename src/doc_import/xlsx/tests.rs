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
        vec![(2, "hidden_sheet"), (4, "chartsheet_excluded")]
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
