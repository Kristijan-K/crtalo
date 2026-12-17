//! Chart and table edge cases: combo and scatter plots, point budgets, merge and cell budgets.

use super::super::charts::{self, ChartKind};
use super::super::tables;
use super::super::xml;
use super::super::color::Scheme;

const C: &str = "xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";

fn chart_with(plot: &str) -> String {
    format!("<c:chartSpace {C}><c:chart><c:plotArea>{plot}</c:plotArea></c:chart></c:chartSpace>")
}

#[test]
fn combo_chart_is_unsupported_not_guessed() {
    let text = chart_with("<c:barChart><c:ser/></c:barChart><c:lineChart><c:ser/></c:lineChart>");
    let spec = charts::parse(&text).unwrap();
    assert_eq!(spec.unsupported, Some("combo_chart"));
    assert_eq!(spec.kind, None);
}

#[test]
fn unknown_plot_type_is_reported_with_no_series_guessed() {
    let text = chart_with("<c:bar3DChart><c:ser/></c:bar3DChart>");
    let spec = charts::parse(&text).unwrap();
    assert_eq!(spec.unsupported, Some("unsupported_chart_type"));
    assert!(spec.series.is_empty());
}

#[test]
fn scatter_uses_y_values_and_keeps_gaps() {
    let text = chart_with(
        "<c:scatterChart><c:ser><c:yVal><c:numRef><c:f>S!$C$2:$C$4</c:f><c:numCache><c:ptCount val=\"3\"/>\
         <c:pt idx=\"1\"><c:v>2.25</c:v></c:pt><c:pt idx=\"2\"><c:v>not-a-number</c:v></c:pt></c:numCache></c:numRef></c:yVal></c:ser></c:scatterChart>",
    );
    let spec = charts::parse(&text).unwrap();
    assert_eq!(spec.kind, Some(ChartKind::Scatter));
    assert_eq!(spec.series[0].values, [None, Some(2.25), None], "missing and unparseable are None, never 0");
}

#[test]
fn point_index_outside_count_is_malformed_not_silently_dropped() {
    let text = chart_with(
        "<c:lineChart><c:ser><c:val><c:numRef><c:numCache><c:ptCount val=\"2\"/><c:pt idx=\"5\"><c:v>1</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:lineChart>",
    );
    assert_eq!(charts::parse(&text).unwrap_err().code, "malformed_attribute");
}

#[test]
fn point_count_over_budget_is_refused_before_allocation() {
    let text = chart_with(
        "<c:lineChart><c:ser><c:val><c:numRef><c:numCache><c:ptCount val=\"100001\"/></c:numCache></c:numRef></c:val></c:ser></c:lineChart>",
    );
    assert_eq!(charts::parse(&text).unwrap_err().code, "budget_exceeded");
}

fn table(rows: usize, cols: usize) -> String {
    let cell = "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc>";
    let row = format!("<a:tr h=\"12700\">{}</a:tr>", cell.repeat(cols));
    let grid = "<a:gridCol w=\"12700\"/>".repeat(cols);
    format!(
        "<a:tbl {C}><a:tblGrid>{grid}</a:tblGrid>{}</a:tbl>",
        row.repeat(rows)
    )
}

#[test]
fn table_within_budget_parses_every_cell() {
    let text = table(2, 3);
    let doc = xml::parse(&text).unwrap();
    let grid = tables::parse(doc.root_element(), &Scheme::default()).unwrap();
    assert_eq!(grid.rows.len(), 2);
    assert!(grid.rows.iter().all(|r| r.cells.len() == 3));
    assert_eq!(grid.col_widths_pt.len(), 3);
}

#[test]
fn bad_span_values_are_refused() {
    let text = format!(
        "<a:tbl {C}><a:tblGrid><a:gridCol w=\"12700\"/></a:tblGrid><a:tr h=\"12700\"><a:tc gridSpan=\"0\"><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl>"
    );
    let doc = xml::parse(&text).unwrap();
    assert_eq!(tables::parse(doc.root_element(), &Scheme::default()).unwrap_err().code, "malformed_attribute");
}
