//! Native chart parts: cached categories and series values only (P12).
//!
//! Values come from `c:numCache` / `c:strCache`. A point absent from the cache is `None`,
//! never zero. Formula text (`c:f`) is kept as a string for provenance and never evaluated.
//! Embedded workbooks are not opened here. Combination charts and unknown plot types are
//! reported as unsupported so the caller can fall back to an isolated visual.

use roxmltree::Node;

use super::error::PptxError;
use super::xml::{self, NS_A, NS_C};

/// Largest number of points read from one cache, guarding memory before allocation.
pub const MAX_POINTS: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    Bar,
    Line,
    Pie,
    Doughnut,
    Area,
    Scatter,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: Option<String>,
    /// One entry per cached point index, `None` where the cache has no value.
    pub values: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartSpec {
    pub kind: Option<ChartKind>,
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
    /// Formula references as written, kept for provenance only.
    pub source_refs: Vec<String>,
    /// Set when the chart cannot be represented natively; the caller uses an isolated visual.
    pub unsupported: Option<&'static str>,
}

/// Parses a chart part (`c:chartSpace`).
pub fn parse(text: &str) -> Result<ChartSpec, PptxError> {
    let doc = xml::parse(text)?;
    let root = doc.root_element();
    let chart = match xml::child(root, NS_C, "chart") {
        Some(c) => c,
        None => return Err(PptxError::new("malformed_part", "chartSpace without chart")),
    };
    let title = xml::child(chart, NS_C, "title").map(rich_text).filter(|s| !s.is_empty());
    let plot = xml::child(chart, NS_C, "plotArea");
    let mut spec = ChartSpec {
        kind: None,
        title,
        categories: Vec::new(),
        series: Vec::new(),
        source_refs: Vec::new(),
        unsupported: None,
    };
    let Some(plot) = plot else {
        spec.unsupported = Some("no_plot_area");
        return Ok(spec);
    };

    let plot_types: Vec<Node<'_, '_>> = plot
        .children()
        .filter(|n| n.is_element() && n.tag_name().namespace().and_then(xml::canonical_ns) == Some(NS_C))
        .filter(|n| n.tag_name().name().ends_with("Chart"))
        .collect();
    match plot_types.as_slice() {
        [] => spec.unsupported = Some("no_plot_area"),
        [one] => {
            let (kind, supported) = kind_of(one.tag_name().name());
            spec.kind = kind;
            if supported {
                read_series(*one, &mut spec)?;
            } else {
                // Unknown plot types expose no native series: the caller falls back to a visual.
                spec.unsupported = Some("unsupported_chart_type");
            }
        }
        _ => spec.unsupported = Some("combo_chart"),
    }
    Ok(spec)
}

fn kind_of(local: &str) -> (Option<ChartKind>, bool) {
    match local {
        "barChart" => (Some(ChartKind::Bar), true),
        "lineChart" => (Some(ChartKind::Line), true),
        "pieChart" => (Some(ChartKind::Pie), true),
        "doughnutChart" => (Some(ChartKind::Doughnut), true),
        "areaChart" => (Some(ChartKind::Area), true),
        "scatterChart" => (Some(ChartKind::Scatter), true),
        _ => (None, false),
    }
}

fn read_series(plot: Node<'_, '_>, spec: &mut ChartSpec) -> Result<(), PptxError> {
    for ser in xml::children(plot, NS_C, "ser") {
        let name = xml::child(ser, NS_C, "tx").and_then(|tx| cache_text(tx));
        if let Some(cat) = xml::child(ser, NS_C, "cat") {
            if spec.categories.is_empty() {
                spec.categories = cache_points(cat)?
                    .into_iter()
                    .map(|v| v.unwrap_or_default())
                    .collect();
            }
            collect_refs(cat, &mut spec.source_refs);
        }
        // Bar, line, pie and area use `c:val`; scatter uses `c:yVal`.
        let values_node = xml::child(ser, NS_C, "val").or_else(|| xml::child(ser, NS_C, "yVal"));
        let values = match values_node {
            Some(v) => {
                collect_refs(v, &mut spec.source_refs);
                num_points(v)?
            }
            None => Vec::new(),
        };
        spec.series.push(Series { name, values });
    }
    Ok(())
}

/// Text of a series name: `c:strCache` point or direct `c:v`.
fn cache_text(tx: Node<'_, '_>) -> Option<String> {
    let text = tx.descendants().find(|n| xml::is(*n, NS_C, "v") || xml::is(*n, NS_C, "pt"))?;
    let v = if xml::is(text, NS_C, "pt") {
        xml::child(text, NS_C, "v")?
    } else {
        text
    };
    v.text().map(str::to_string)
}

/// String cache points (categories) with the cached index respected. Gaps are `None`.
fn cache_points(node: Node<'_, '_>) -> Result<Vec<Option<String>>, PptxError> {
    let cache = node
        .descendants()
        .find(|n| xml::is(*n, NS_C, "strCache") || xml::is(*n, NS_C, "numCache"));
    let Some(cache) = cache else { return Ok(Vec::new()) };
    let count = point_count(cache)?;
    let mut out = vec![None; count];
    for pt in xml::children(cache, NS_C, "pt") {
        let idx = index_of(pt, count)?;
        out[idx] = xml::child(pt, NS_C, "v").and_then(|v| v.text()).map(str::to_string);
    }
    Ok(out)
}

/// Numeric cache points. Gaps are `None`; an unparseable number is also `None`, never `0`.
fn num_points(node: Node<'_, '_>) -> Result<Vec<Option<f64>>, PptxError> {
    let Some(cache) = node.descendants().find(|n| xml::is(*n, NS_C, "numCache")) else {
        return Ok(Vec::new());
    };
    let count = point_count(cache)?;
    let mut out = vec![None; count];
    for pt in xml::children(cache, NS_C, "pt") {
        let idx = index_of(pt, count)?;
        out[idx] = xml::child(pt, NS_C, "v")
            .and_then(|v| v.text())
            .and_then(|t| t.trim().parse::<f64>().ok())
            .filter(|f| f.is_finite());
    }
    Ok(out)
}

fn point_count(cache: Node<'_, '_>) -> Result<usize, PptxError> {
    let n = match xml::child(cache, NS_C, "ptCount") {
        None => 0,
        Some(c) => xml::int_attr(c, "val")?.unwrap_or(0),
    };
    let n = usize::try_from(n).map_err(|_| PptxError::new("malformed_attribute", "ptCount"))?;
    if n > MAX_POINTS {
        return Err(PptxError::new("budget_exceeded", "chart points"));
    }
    Ok(n)
}

fn index_of(pt: Node<'_, '_>, count: usize) -> Result<usize, PptxError> {
    let idx = xml::int_attr(pt, "idx")?.unwrap_or(-1);
    usize::try_from(idx)
        .ok()
        .filter(|i| *i < count)
        .ok_or_else(|| PptxError::new("malformed_attribute", "point index out of range"))
}

fn collect_refs(node: Node<'_, '_>, out: &mut Vec<String>) {
    for f in node.descendants().filter(|n| xml::is(*n, NS_C, "f")) {
        if let Some(t) = f.text() {
            out.push(t.to_string());
        }
    }
}

/// Concatenated `a:t` text under a `c:title` rich-text body.
fn rich_text(title: Node<'_, '_>) -> String {
    title
        .descendants()
        .filter(|n| xml::is(*n, NS_A, "t"))
        .filter_map(|t| t.text())
        .collect::<String>()
}
