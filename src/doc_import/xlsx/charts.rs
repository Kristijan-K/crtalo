//! Chart parts: series, cached values, and the link / standalone / visual decision.
//!
//! Cached values are stored results. Missing points stay `None`, never zero. A series that refers to a
//! sheet that is not selected is not read into the output: the chart becomes a visual instead.

use std::collections::BTreeSet;

use super::error::{XlsxError, XlsxResult};
use super::parts::{PartSource, XmlNode, child, malformed, named, require, text_of, with_xml};
use super::ranges::{Axis, Rect, parse_range};

/// Points per cache, so a hostile `ptCount` cannot force a large allocation.
pub(crate) const MAX_POINTS: usize = 1_048_576;
const MAX_SERIES: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChartKind {
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    Scatter,
    /// A chart type outside the supported set, such as radar or bubble.
    Other(String),
}

/// A reference from a series formula.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RefSpec {
    Area {
        sheet: String,
        rect: Rect,
    },
    Multi(Vec<(String, Rect)>),
    /// A reference into another workbook. Its cache is not trusted and is never read.
    External,
    /// A formula this reader does not model, such as a defined name.
    Unparsed(String),
    /// Literal values, with no sheet behind them.
    Literal,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Series {
    pub(crate) name: Option<String>,
    pub(crate) name_ref: Option<RefSpec>,
    pub(crate) categories: Vec<Option<String>>,
    pub(crate) cat_ref: Option<RefSpec>,
    /// Cached values with `None` for missing points. Missing is never zero.
    pub(crate) values: Vec<Option<f64>>,
    pub(crate) val_ref: Option<RefSpec>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChartSpec {
    pub(crate) title: Option<String>,
    pub(crate) kinds: Vec<ChartKind>,
    pub(crate) three_d: bool,
    /// A bar chart whose bars run horizontally (`barDir` of `bar`).
    pub(crate) horizontal: bool,
    /// Excel's `plotVisOnly`, true by default: hidden rows and columns are not plotted.
    pub(crate) plot_visible_only: bool,
    pub(crate) series: Vec<Series>,
}

/// Why a chart cannot be bound to native data. Codes match the issue ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Filtered,
    MultiRange,
    CrossSheet,
    UnselectedSheet,
    External,
    PartialTable,
    UnsupportedType,
    Combo,
    ThreeD,
    Unparsed,
    Literal,
}

impl Reason {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Reason::Filtered => "chart_hidden_row_not_plotted",
            Reason::MultiRange => "chart_multi_range",
            Reason::CrossSheet => "chart_cross_sheet",
            Reason::UnselectedSheet => "dependency_missing",
            Reason::External => "chart_external_ref",
            Reason::PartialTable => "chart_partial_table",
            Reason::UnsupportedType => "chart_unsupported_type",
            Reason::Combo => "chart_combo",
            Reason::ThreeD => "chart_3d",
            Reason::Unparsed => "chart_unparsed_ref",
            Reason::Literal => "chart_literal_data",
        }
    }
}

/// How a chart is brought in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Decision {
    /// Bind to the native table block that holds every referenced cell (`chart_source`).
    Linked { rect: Rect },
    /// Copy the cached values as standalone chart data, with the reason as a warning.
    Standalone { reason: Reason, series: Vec<Series> },
    /// Render the chart as an isolated visual. No data is read.
    Visual { reason: Reason },
}

/// `ptCount` is a child element carrying `val`, as in `<c:ptCount val="3"/>`.
fn read_count(node: XmlNode<'_, '_>, part: &str) -> XlsxResult<usize> {
    let count: usize = match child(node, "ptCount") {
        Some(p) => p
            .attribute("val")
            .map(|v| v.parse::<usize>())
            .transpose()
            .map_err(|_| malformed(part, "ptCount is not numeric"))?
            .unwrap_or(0),
        None => 0,
    };
    if count > MAX_POINTS {
        return Err(XlsxError::new(
            "budget_exceeded",
            format!("{part} has {count} chart points"),
        ));
    }
    Ok(count)
}

/// A reference element (`strRef`, `numRef`, `multiLvlStrRef`, or a literal) to its formula and cache.
/// A series reference with its cached points, when the reference has a cache.
type RefAndCache = (Option<RefSpec>, Option<Vec<Option<String>>>);

fn read_ref_and_cache(node: XmlNode<'_, '_>, part: &str) -> XlsxResult<RefAndCache> {
    if let Some(lit) = child(node, "numLit").or_else(|| child(node, "strLit")) {
        let texts = read_points(lit, part)?;
        return Ok((Some(RefSpec::Literal), Some(texts)));
    }
    let reference = child(node, "strRef")
        .or_else(|| child(node, "numRef"))
        .or_else(|| child(node, "multiLvlStrRef"));
    let Some(reference) = reference else {
        return Ok((None, None));
    };
    let formula = child(reference, "f").map(text_of).unwrap_or_default();
    let spec = parse_ref(&formula);
    let cache = child(reference, "numCache")
        .or_else(|| child(reference, "strCache"))
        .or_else(|| child(reference, "multiLvlStrCache"));
    let points = match cache {
        Some(c) => Some(read_points(c, part)?),
        None => None,
    };
    Ok((Some(spec), points))
}

/// Points of a cache or literal. Points absent from `pt` elements stay `None`.
fn read_points(node: XmlNode<'_, '_>, part: &str) -> XlsxResult<Vec<Option<String>>> {
    let count = read_count(node, part)?;
    let mut out: Vec<Option<String>> = vec![None; count];
    for pt in named(node, "pt") {
        let idx: usize = pt
            .attribute("idx")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| malformed(part, "pt without idx"))?;
        if idx >= count {
            return Err(malformed(part, "pt index beyond ptCount"));
        }
        // The value sits in the `v` child: `<c:pt idx="0"><c:v>10</c:v></c:pt>`.
        out[idx] = Some(child(pt, "v").map(text_of).unwrap_or_default());
    }
    Ok(out)
}

/// Parses a series formula. Sheet names may be quoted with doubled apostrophes.
pub(crate) fn parse_ref(formula: &str) -> RefSpec {
    let f = formula.trim();
    if f.is_empty() {
        return RefSpec::Literal;
    }
    if f.contains('[') {
        return RefSpec::External;
    }
    let inner = f
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(f);
    let mut areas = Vec::new();
    for piece in split_top_level(inner) {
        match split_sheet(piece.trim()) {
            Some((sheet, range)) => match parse_range(range) {
                Ok(rect) => areas.push((sheet, rect)),
                Err(_) => return RefSpec::Unparsed(f.to_owned()),
            },
            None => return RefSpec::Unparsed(f.to_owned()),
        }
    }
    match areas.len() {
        0 => RefSpec::Unparsed(f.to_owned()),
        1 => {
            let (sheet, rect) = areas.remove(0);
            RefSpec::Area { sheet, rect }
        }
        _ => RefSpec::Multi(areas),
    }
}

/// Splits on commas that are outside quoted sheet names.
fn split_top_level(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            ',' if !quoted => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Splits `'Sheet name'!A1:B2` or `Sheet1!A1` into sheet and range text.
fn split_sheet(piece: &str) -> Option<(String, &str)> {
    if let Some(rest) = piece.strip_prefix('\'') {
        let mut name = String::new();
        let mut chars = rest.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if c == '\'' {
                if matches!(chars.peek(), Some((_, '\''))) {
                    name.push('\'');
                    chars.next();
                    continue;
                }
                let range = rest[i + 1..].strip_prefix('!')?;
                return Some((name, range));
            }
            name.push(c);
        }
        None
    } else {
        let (sheet, range) = piece.rsplit_once('!')?;
        Some((sheet.to_owned(), range))
    }
}

/// Chart type and whether it is three-dimensional.
fn kind_of(name: &str) -> (ChartKind, bool) {
    let is3d = name.contains("3D");
    let kind = match name {
        "barChart" | "bar3DChart" => ChartKind::Bar,
        "lineChart" | "line3DChart" => ChartKind::Line,
        "areaChart" | "area3DChart" => ChartKind::Area,
        "pieChart" | "pie3DChart" => ChartKind::Pie,
        "doughnutChart" => ChartKind::Doughnut,
        "scatterChart" => ChartKind::Scatter,
        other => ChartKind::Other(other.to_owned()),
    };
    (kind, is3d)
}

/// Reads a chart part into a `ChartSpec`. The embedded workbook, if any, is never opened.
pub(crate) fn parse_chart(src: &dyn PartSource, part: &str) -> XlsxResult<ChartSpec> {
    let bytes = require(src, part)?;
    with_xml(&bytes, part, |doc| {
        let root = doc.root_element();
        let chart = child(root, "chart").ok_or_else(|| malformed(part, "no chart element"))?;
        let title = child(chart, "title").map(|t| {
            t.descendants()
                .filter(|d| d.is_element() && d.tag_name().name() == "t")
                .map(text_of)
                .collect::<String>()
        });
        let plot_visible_only = child(chart, "plotVisOnly")
            .and_then(|p| p.attribute("val"))
            .is_none_or(|v| v == "1" || v == "true");
        let mut kinds = Vec::new();
        let mut three_d = false;
        let mut horizontal = false;
        let mut series = Vec::new();
        if let Some(plot) = child(chart, "plotArea") {
            for node in plot.children().filter(|n| n.is_element()) {
                let name = node.tag_name().name();
                if !name.ends_with("Chart") {
                    continue;
                }
                let (kind, is3d) = kind_of(name);
                three_d |= is3d;
                horizontal |= child(node, "barDir").and_then(|d| d.attribute("val")) == Some("bar");
                kinds.push(kind);
                for ser in named(node, "ser") {
                    if series.len() >= MAX_SERIES {
                        return Err(XlsxError::new("budget_exceeded", "too many chart series"));
                    }
                    series.push(read_series(ser, part)?);
                }
            }
        }
        Ok(ChartSpec {
            title: title.filter(|t| !t.is_empty()),
            kinds,
            three_d,
            horizontal,
            plot_visible_only,
            series,
        })
    })
}

fn read_series(ser: super::parts::XmlNode<'_, '_>, part: &str) -> XlsxResult<Series> {
    let (name_ref, name_cache) = match child(ser, "tx") {
        Some(tx) => read_ref_and_cache(tx, part)?,
        None => (None, None),
    };
    let name = name_cache
        .and_then(|c| c.into_iter().next().flatten())
        .or_else(|| child(ser, "tx").and_then(|tx| child(tx, "v")).map(text_of));
    // Scatter uses xVal and yVal. Other types use cat and val.
    let cat_node = child(ser, "cat").or_else(|| child(ser, "xVal"));
    let val_node = child(ser, "val").or_else(|| child(ser, "yVal"));
    let (cat_ref, categories) = match cat_node {
        Some(n) => {
            let (r, c) = read_ref_and_cache(n, part)?;
            (r, c.unwrap_or_default())
        }
        None => (None, Vec::new()),
    };
    let (val_ref, values) = match val_node {
        Some(n) => {
            let (r, c) = read_ref_and_cache(n, part)?;
            let values = c
                .unwrap_or_default()
                .into_iter()
                .map(|t| t.and_then(|s| super::cells::parse_number(s.trim())))
                .collect();
            (r, values)
        }
        None => (None, Vec::new()),
    };
    Ok(Series {
        name,
        name_ref,
        categories,
        cat_ref,
        values,
        val_ref,
    })
}

/// Decides how a chart is brought in.
///
/// `selected` says whether a sheet name is in the user's selection. `blocks` are the rectangles of
/// the chart's own sheet, and `axis` gives its hidden lines. Series that reference another selected
/// sheet are standalone copies. Anything touching an unselected sheet, or any external or unparsed
/// reference, becomes a visual without reading its cache.
pub(crate) fn decide(
    chart: &ChartSpec,
    sheet: &str,
    blocks: &[Rect],
    axis: &Axis,
    selected: &dyn Fn(&str) -> bool,
) -> Decision {
    let refs: Vec<&RefSpec> = chart
        .series
        .iter()
        .flat_map(|s| [s.name_ref.as_ref(), s.cat_ref.as_ref(), s.val_ref.as_ref()])
        .flatten()
        .collect();
    let standalone = |reason: Reason| Decision::Standalone {
        reason,
        series: chart.series.clone(),
    };
    if chart.three_d {
        return Decision::Visual {
            reason: Reason::ThreeD,
        };
    }
    if chart.kinds.len() > 1 {
        return Decision::Visual {
            reason: Reason::Combo,
        };
    }
    if chart.kinds.iter().any(|k| matches!(k, ChartKind::Other(_))) {
        return Decision::Visual {
            reason: Reason::UnsupportedType,
        };
    }
    if refs.iter().any(|r| matches!(r, RefSpec::External)) {
        return Decision::Visual {
            reason: Reason::External,
        };
    }
    if refs.iter().any(|r| matches!(r, RefSpec::Unparsed(_))) {
        return Decision::Visual {
            reason: Reason::Unparsed,
        };
    }
    let mut sheets: BTreeSet<String> = BTreeSet::new();
    let mut areas: Vec<(String, Rect)> = Vec::new();
    let mut multi = false;
    for r in &refs {
        match r {
            RefSpec::Area { sheet, rect } => {
                sheets.insert(sheet.to_ascii_lowercase());
                areas.push((sheet.clone(), *rect));
            }
            RefSpec::Multi(list) => {
                multi = true;
                for (s, rect) in list {
                    sheets.insert(s.to_ascii_lowercase());
                    areas.push((s.clone(), *rect));
                }
            }
            _ => {}
        }
    }
    if sheets.iter().any(|s| !selected(s)) {
        return Decision::Visual {
            reason: Reason::UnselectedSheet,
        };
    }
    if multi {
        return standalone(Reason::MultiRange);
    }
    let own = sheet.to_ascii_lowercase();
    if sheets.iter().any(|s| *s != own) {
        return standalone(Reason::CrossSheet);
    }
    if areas.is_empty() {
        return standalone(Reason::Literal);
    }
    let filtered = areas.iter().any(|(_, r)| {
        let hidden_row = axis.hidden_rows.iter().any(|&h| r.r1 <= h && h <= r.r2);
        let hidden_col = axis
            .hidden_cols
            .iter()
            .any(|&(s, e)| s <= r.c2 && r.c1 <= e);
        hidden_row || hidden_col
    });
    if filtered {
        return standalone(Reason::Filtered);
    }
    let union = areas.iter().fold(areas[0].1, |acc, (_, r)| Rect {
        r1: acc.r1.min(r.r1),
        c1: acc.c1.min(r.c1),
        r2: acc.r2.max(r.r2),
        c2: acc.c2.max(r.c2),
    });
    if blocks.iter().any(|b| b.contains_rect(&union)) {
        Decision::Linked { rect: union }
    } else {
        standalone(Reason::PartialTable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(a: u32, b: u32, c: u32, d: u32) -> Rect {
        Rect::new(a, b, c, d).unwrap()
    }

    #[test]
    fn refs_quoted_names_unions_and_external() {
        assert_eq!(
            parse_ref("Sheet1!$B$2:$B$5"),
            RefSpec::Area {
                sheet: "Sheet1".into(),
                rect: r(2, 2, 5, 2)
            }
        );
        assert_eq!(
            parse_ref("'Q1 ''data'''!$A$1:$C$1"),
            RefSpec::Area {
                sheet: "Q1 'data'".into(),
                rect: r(1, 1, 1, 3)
            }
        );
        assert!(
            matches!(parse_ref("(Sheet1!$A$1:$A$2,Sheet1!$A$4)"), RefSpec::Multi(v) if v.len() == 2)
        );
        assert_eq!(parse_ref("[1]Sheet1!$A$1"), RefSpec::External);
        assert!(matches!(parse_ref("myName"), RefSpec::Unparsed(_)));
    }

    #[test]
    fn caches_keep_missing_points_missing() {
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart><c:title><c:tx><c:rich><a:p xmlns:a="x"><a:r><a:t>Sales</a:t></a:r></a:p></c:rich></c:tx></c:title>
          <c:plotArea><c:barChart><c:barDir val="col"/>
            <c:ser><c:idx val="0"/>
              <c:tx><c:strRef><c:f>Data!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>North</c:v></c:pt></c:strCache></c:strRef></c:tx>
              <c:cat><c:strRef><c:f>Data!$A$2:$A$4</c:f><c:strCache><c:ptCount val="3"/>
                <c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt><c:pt idx="2"><c:v>Q3</c:v></c:pt></c:strCache></c:strRef></c:cat>
              <c:val><c:numRef><c:f>Data!$B$2:$B$4</c:f><c:numCache><c:ptCount val="3"/>
                <c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="2"><c:v>30</c:v></c:pt></c:numCache></c:numRef></c:val>
            </c:ser>
          </c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
        let src =
            super::super::parts::MemoryParts::default().with("xl/charts/chart1.xml", &xml[..]);
        let spec = parse_chart(&src, "xl/charts/chart1.xml").unwrap();
        assert_eq!(spec.title.as_deref(), Some("Sales"));
        assert_eq!(spec.kinds, vec![ChartKind::Bar]);
        let s = &spec.series[0];
        assert_eq!(s.name.as_deref(), Some("North"));
        assert_eq!(s.values, vec![Some(10.0), None, Some(30.0)]);
        assert_eq!(s.categories[1].as_deref(), Some("Q2"));
    }

    fn spec_with(refs: Vec<RefSpec>) -> ChartSpec {
        let mut it = refs.into_iter();
        ChartSpec {
            title: None,
            kinds: vec![ChartKind::Bar],
            three_d: false,
            horizontal: false,
            plot_visible_only: true,
            series: vec![Series {
                name: None,
                name_ref: None,
                categories: vec![],
                cat_ref: it.next(),
                values: vec![Some(1.0)],
                val_ref: it.next(),
            }],
        }
    }

    fn area(sheet: &str, rect: Rect) -> RefSpec {
        RefSpec::Area {
            sheet: sheet.into(),
            rect,
        }
    }

    #[test]
    fn decisions_follow_selection_and_block_containment() {
        let axis = Axis::default();
        let all = |_: &str| true;
        let none = |_: &str| false;
        let blocks = [r(1, 1, 10, 3)];

        // Contained in one block: linked.
        let linked = spec_with(vec![
            area("Data", r(2, 1, 5, 1)),
            area("Data", r(2, 2, 5, 2)),
        ]);
        assert!(matches!(
            decide(&linked, "Data", &blocks, &axis, &all),
            Decision::Linked { .. }
        ));

        // A hidden row inside the range: filtered, standalone.
        let hidden = Axis {
            hidden_rows: vec![3],
            hidden_cols: vec![],
        };
        assert!(matches!(
            decide(&linked, "Data", &blocks, &hidden, &all),
            Decision::Standalone {
                reason: Reason::Filtered,
                ..
            }
        ));

        // Multi-range: standalone with the cache.
        let multi = spec_with(vec![RefSpec::Multi(vec![
            ("Data".into(), r(2, 1, 3, 1)),
            ("Data".into(), r(6, 1, 6, 1)),
        ])]);
        assert!(matches!(
            decide(&multi, "Data", &blocks, &axis, &all),
            Decision::Standalone {
                reason: Reason::MultiRange,
                ..
            }
        ));

        // References an unselected sheet: visual only, cache not read.
        let cross = spec_with(vec![area("Secret", r(1, 1, 2, 1))]);
        assert_eq!(
            decide(&cross, "Data", &blocks, &axis, &none),
            Decision::Visual {
                reason: Reason::UnselectedSheet
            }
        );

        // Same chart, but the other sheet is selected: standalone copy with a warning.
        let cross_selected = spec_with(vec![area("Other", r(1, 1, 2, 1))]);
        assert!(matches!(
            decide(&cross_selected, "Data", &blocks, &axis, &all),
            Decision::Standalone {
                reason: Reason::CrossSheet,
                ..
            }
        ));

        // External and combo charts never read data.
        let ext = spec_with(vec![RefSpec::External]);
        assert_eq!(
            decide(&ext, "Data", &blocks, &axis, &all),
            Decision::Visual {
                reason: Reason::External
            }
        );
        let mut combo = spec_with(vec![area("Data", r(2, 1, 5, 1))]);
        combo.kinds.push(ChartKind::Line);
        assert_eq!(
            decide(&combo, "Data", &blocks, &axis, &all),
            Decision::Visual {
                reason: Reason::Combo
            }
        );

        // Spanning two blocks: standalone, partial table.
        let spanning = spec_with(vec![area("Data", r(9, 1, 12, 1))]);
        assert!(matches!(
            decide(&spanning, "Data", &blocks, &axis, &all),
            Decision::Standalone {
                reason: Reason::PartialTable,
                ..
            }
        ));
    }
}
