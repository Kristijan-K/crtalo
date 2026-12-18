//! Charts from pasted or dropped data: CSV and TSV rows become a chart element, with the type guessed
//! from the shape of the data unless one is asked for, and Mermaid `pie` and `xychart-beta` diagrams
//! become chart elements too. The element keeps its source text, so it stays editable.
use super::build::Canvas;
use super::table;
use crate::chart::{Chart, Kind, Labels, Series, SeriesStyle, Stack};
use crate::scene::{ChartData, Element, Hand};

/// Most rows a pie guess takes.
const PIE_MAX_ROWS: usize = 8;

/// The rows of a delimited paste. A tab in the first row makes it TSV; anything else is CSV.
fn rows(text: &str) -> Result<Vec<Vec<String>>, String> {
    let delim = if text.lines().next().is_some_and(|l| l.contains('\t')) {
        '\t'
    } else {
        ','
    };
    let rows = table::delimited_all(text, delim)?;
    Ok(rows
        .into_iter()
        .filter(|row| !(row.len() == 1 && row[0].trim().is_empty()))
        .collect())
}

/// A cell as a number a chart can plot.
fn number(cell: &str) -> Option<f64> {
    cell.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Whether some column after the first holds numbers in every filled data cell, with at least one.
/// The first row is the header.
pub fn has_numeric_column<S: AsRef<str>>(rows: &[Vec<S>]) -> bool {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    rows.len() >= 2
        && (1..width).any(|c| {
            let cells: Vec<&str> = rows[1..]
                .iter()
                .filter_map(|r| r.get(c).map(|v| v.as_ref().trim()))
                .filter(|v| !v.is_empty())
                .collect();
            !cells.is_empty() && cells.iter().all(|v| number(v).is_some())
        })
}

/// Whether a paste offers chart readings: a delimited table with a numeric column.
pub fn offered(text: &str) -> bool {
    rows(text).is_ok_and(|rows| has_numeric_column(&rows))
}

/// The chart type the shape of a table suggests: a first column of dates or ordered numbers is a
/// line; two columns of text and positive numbers with few rows a pie; two numeric columns a
/// scatter; anything else bars.
pub fn guess(rows: &[Vec<String>]) -> Kind {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let data = &rows[1.min(rows.len())..];
    let first: Vec<&str> = data
        .iter()
        .map(|r| r.first().map_or("", String::as_str).trim())
        .collect();
    let positive = |c: usize| {
        data.iter()
            .filter_map(|r| r.get(c))
            .filter(|v| !v.trim().is_empty())
            .all(|v| number(v).is_some_and(|n| n >= 0.0))
    };
    let ordered = first.len() >= 2
        && first.iter().all(|v| number(v).is_some())
        && first.windows(2).all(|w| number(w[0]) < number(w[1]));
    let dates = !first.is_empty() && first.iter().all(|v| looks_like_date(v));
    if ordered || dates {
        return Kind::Line;
    }
    let numeric_first = first.iter().all(|v| number(v).is_some());
    if width == 2 && data.len() <= PIE_MAX_ROWS && !numeric_first && positive(1) {
        return Kind::Pie;
    }
    if width == 2 && numeric_first && positive(1) {
        return Kind::Scatter;
    }
    Kind::Bar
}

/// A date as it is usually written: a four-digit year, then a dash or a slash, such as 2026-03.
fn looks_like_date(text: &str) -> bool {
    let digits = text.chars().take_while(|c| c.is_ascii_digit()).count();
    digits == 4 && text[4..].starts_with(['-', '/'])
}

/// Whether a header says the columns are shares of a whole, and each row adds up to about 100.
fn share_of_whole(rows: &[Vec<String>]) -> bool {
    let Some(head) = rows.first() else {
        return false;
    };
    let names = head.join(" ").to_lowercase();
    if !(names.contains('%') || names.contains("share")) {
        return false;
    }
    rows[1..].iter().all(|row| {
        let total: f64 = row.iter().skip(1).filter_map(|v| number(v)).sum();
        (total - 100.0).abs() <= 1.0
    })
}

/// The chart a set of rows makes, as the chart model reads it.
fn chart_from_rows(kind: Kind, rows: &[Vec<String>]) -> Result<Chart, String> {
    let mut chart = Chart::new(kind);
    chart.set_data(&crate::chart::csv_rows(rows))?;
    if kind != Kind::Pie && share_of_whole(rows) {
        chart.stack = Stack::Percent;
    }
    Ok(chart)
}

/// A chart element holding the chart's source, or the reason that source does not read.
fn element(chart: &Chart, hand: Hand) -> Result<Canvas, String> {
    let text = chart.to_source();
    crate::chart::check(&text)?;
    let mut canvas = Canvas::new(hand);
    let mut e = Element::new("chart", 0.0, 0.0);
    e.chart = Some(ChartData { text, reveal: None });
    canvas.elements.push(e);
    Ok(canvas)
}

/// One chart element read from delimited rows. `kind` is the reading the paste chooser picked;
/// None guesses it from the rows.
pub fn import(text: &str, kind: Option<Kind>, hand: Hand) -> Result<Canvas, String> {
    if kind.is_none()
        && let Ok(chart) = crate::chart::parse(text)
    {
        return element(&chart, hand);
    }
    let rows = rows(text)?;
    if rows.len() < 2 {
        return Err("A chart needs a header row and at least one data row".into());
    }
    let kind = kind.unwrap_or_else(|| guess(&rows));
    element(&chart_from_rows(kind, &rows)?, hand)
}

/// A Mermaid `pie` or `xychart-beta` diagram as a chart. None for any other diagram.
pub fn from_mermaid(text: &str, hand: Hand) -> Option<Result<Canvas, String>> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("%%"))
        .collect();
    let header = *lines.first()?;
    let chart = match header.split_whitespace().next()? {
        "pie" => pie(header, &lines[1..]),
        "xychart-beta" | "xychart" => xy(header, &lines[1..]),
        _ => return None,
    };
    Some(chart.and_then(|c| element(&c, hand)))
}

/// Strips one pair of double quotes, if the text has them.
fn unquote(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text)
}

/// The title a Mermaid body gives in a `title` line, if any.
fn mermaid_title(lines: &[&str]) -> Option<String> {
    lines
        .iter()
        .find_map(|l| l.strip_prefix("title "))
        .map(|t| unquote(t).to_owned())
        .filter(|t| !t.is_empty())
}

/// A Mermaid pie: `"label" : value` lines, read as one series of slices. The title may sit on the
/// header line (`pie title Pets`) or on its own line.
fn pie(header: &str, lines: &[&str]) -> Result<Chart, String> {
    let mut chart = Chart::new(Kind::Pie);
    let head = header.strip_prefix("pie").unwrap_or("").trim();
    let head = head.strip_prefix("showData").unwrap_or(head).trim();
    chart.title = head
        .strip_prefix("title ")
        .map(|t| unquote(t).to_owned())
        .or_else(|| mermaid_title(lines));
    chart.labels = Labels::Percent;
    chart.first_name = "Slice".into();
    let mut values = Vec::new();
    for line in lines {
        if line.starts_with("title ") || line.starts_with("showData") {
            continue;
        }
        let Some((label, value)) = line.rsplit_once(':') else {
            return Err(format!("this pie line is not a slice: {line}"));
        };
        let value = number(value).ok_or_else(|| format!("{} is not a number", value.trim()))?;
        chart.categories.push(unquote(label).to_owned());
        values.push(Some(value));
    }
    if values.is_empty() {
        return Err("This Mermaid pie has no slices".into());
    }
    chart.series.push(Series {
        name: "Value".into(),
        values,
    });
    chart.has_data = true;
    Ok(chart)
}

/// The numbers in a Mermaid list such as `[1, 2, 3]`. An empty item is a gap.
fn list(text: &str) -> Result<Vec<Option<f64>>, String> {
    let inner = text
        .trim()
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .ok_or_else(|| format!("{text} should be a list in square brackets"))?;
    inner
        .split(',')
        .map(|v| {
            let v = v.trim();
            if v.is_empty() {
                Ok(None)
            } else {
                number(v)
                    .map(Some)
                    .ok_or_else(|| format!("{v} is not a number"))
            }
        })
        .collect()
}

/// One series read from a Mermaid xychart, with whether it is drawn as a line.
struct Run {
    name: String,
    values: Vec<Option<f64>>,
    line: bool,
}

/// A Mermaid xychart: `x-axis [...]`, `y-axis "title" min --> max` and `bar [...]` or
/// `line [...]` series. Bars make a bar chart, and a line in it is drawn as a line.
fn xy(header: &str, lines: &[&str]) -> Result<Chart, String> {
    let mut runs: Vec<Run> = Vec::new();
    let mut categories: Vec<String> = Vec::new();
    let mut x_title = None;
    let mut y_title = None;
    let (mut y_min, mut y_max) = (None, None);
    for line in lines {
        if let Some(rest) = line.strip_prefix("x-axis") {
            let rest = rest.trim();
            let (title, items) = match rest.find('[') {
                Some(at) => (rest[..at].trim(), &rest[at..]),
                None => (rest, "[]"),
            };
            if !title.is_empty() {
                x_title = Some(unquote(title).to_owned());
            }
            categories = items
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|c| unquote(c).to_owned())
                .filter(|c| !c.is_empty())
                .collect();
        } else if let Some(rest) = line.strip_prefix("y-axis") {
            let (title, range) = axis_parts(rest.trim());
            if !title.is_empty() {
                y_title = Some(title.to_owned());
            }
            if let Some((lo, hi)) = range.split_once("-->") {
                y_min = number(lo);
                y_max = number(hi);
            }
        } else if let Some(rest) = line.strip_prefix("bar ") {
            let name = format!("Bar {}", runs.iter().filter(|r| !r.line).count() + 1);
            runs.push(Run {
                name,
                values: list(rest)?,
                line: false,
            });
        } else if let Some(rest) = line.strip_prefix("line ") {
            let name = format!("Line {}", runs.iter().filter(|r| r.line).count() + 1);
            runs.push(Run {
                name,
                values: list(rest)?,
                line: true,
            });
        }
    }
    if runs.is_empty() {
        return Err("This Mermaid xychart has no bar or line data".into());
    }
    let has_bars = runs.iter().any(|r| !r.line);
    let mut chart = Chart::new(if has_bars { Kind::Bar } else { Kind::Line });
    chart.horizontal = header.split_whitespace().any(|w| w == "horizontal");
    chart.title = mermaid_title(lines);
    chart.x.title = x_title;
    chart.y.title = y_title;
    chart.y.min = y_min;
    chart.y.max = y_max;
    if categories.is_empty() {
        let longest = runs.iter().map(|r| r.values.len()).max().unwrap_or(0);
        categories = (1..=longest).map(|i| i.to_string()).collect();
    }
    for run in runs {
        let mut values = run.values;
        values.resize(categories.len(), None);
        if run.line && has_bars {
            chart.styles.push(SeriesStyle {
                name: run.name.clone(),
                trace: Some("line".into()),
                ..SeriesStyle::default()
            });
        }
        chart.series.push(Series {
            name: run.name,
            values,
        });
    }
    chart.categories = categories;
    chart.has_data = true;
    Ok(chart)
}

/// An axis line's title and range: a quoted title may hold spaces; a range is the words after it.
fn axis_parts(rest: &str) -> (&str, &str) {
    let (title, range) = match rest.strip_prefix('"') {
        Some(quoted) => match quoted.split_once('"') {
            Some((title, range)) => (title, range.trim()),
            None => (quoted, ""),
        },
        None => rest.split_once(' ').unwrap_or((rest, "")),
    };
    if number(title).is_some() {
        ("", rest)
    } else {
        (title, range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(text: &str) -> Vec<Vec<String>> {
        rows(text).unwrap()
    }

    #[test]
    fn the_guess_follows_the_shape_of_the_data() {
        assert_eq!(
            guess(&csv(
                "Source,Visits\nSearch,4200\nDirect,2100\nSocial,900\n"
            )),
            Kind::Pie
        );
        assert_eq!(
            guess(&csv("Day,Sales\n2026-01,10\n2026-02,12\n2026-03,9\n")),
            Kind::Line
        );
        assert_eq!(guess(&csv("x,y\n3,9\n1,2\n5,25\n")), Kind::Scatter);
        assert_eq!(
            guess(&csv("Quarter,A,B,C\nQ1,1,2,3\nQ2,2,2,2\n")),
            Kind::Bar
        );
    }

    #[test]
    fn a_percentage_header_with_whole_rows_stacks_to_100() {
        let chart = chart_from_rows(
            Kind::Bar,
            &csv("Region,Share % A,Share % B\nNorth,60,40\nSouth,30,70\n"),
        )
        .unwrap();
        assert_eq!(chart.stack, Stack::Percent);
    }

    #[test]
    fn csv_imports_as_a_chart_element_with_its_source() {
        let canvas = import("Month,Sales\nJan,10\nFeb,14\n", None, Hand::Clean).unwrap();
        let e = &canvas.elements[0];
        assert_eq!(e.kind, "chart");
        let text = &e.chart.as_ref().unwrap().text;
        assert!(text.starts_with("chart "), "{text}");
        assert_eq!(
            crate::chart::parse(text).unwrap().categories,
            vec!["Jan", "Feb"]
        );
    }

    #[test]
    fn a_chosen_reading_overrides_the_guess_and_a_bad_one_is_refused() {
        let canvas = import(
            "Month,Sales\nJan,10\nFeb,14\n",
            Some(Kind::Line),
            Hand::Clean,
        )
        .unwrap();
        let text = &canvas.elements[0].chart.as_ref().unwrap().text;
        assert!(text.starts_with("chart line"), "{text}");
        assert!(import("Month,Name\nJan,Ana\n", Some(Kind::Bar), Hand::Clean).is_err());
        assert!(!offered("Name,Note\nAna,hello\n"));
        assert!(offered("Name,Score\nAna,4\n"));
    }

    #[test]
    fn a_tsv_paste_reads_its_columns() {
        let canvas = import(
            "Month\tSales\nJan\t10\nFeb\t14\n",
            Some(Kind::Bar),
            Hand::Clean,
        )
        .unwrap();
        let text = &canvas.elements[0].chart.as_ref().unwrap().text;
        assert_eq!(crate::chart::parse(text).unwrap().series[0].values.len(), 2);
    }

    #[test]
    fn a_mermaid_pie_becomes_a_pie_chart() {
        let source = "pie title Pets\n    \"Dogs\" : 386\n    \"Cats\" : 85.9\n";
        let canvas = from_mermaid(source, Hand::Clean).unwrap().unwrap();
        let chart = crate::chart::parse(&canvas.elements[0].chart.as_ref().unwrap().text).unwrap();
        assert_eq!(chart.kind, Kind::Pie);
        assert_eq!(chart.title.as_deref(), Some("Pets"));
        assert_eq!(chart.categories, vec!["Dogs", "Cats"]);
    }

    #[test]
    fn a_mermaid_xychart_becomes_bars_with_a_line() {
        let source = "xychart-beta\n    title \"Revenue\"\n    x-axis [jan, feb, mar]\n    y-axis \"Revenue (in $)\" 4000 --> 11000\n    bar [5000, 6000, 7500]\n    line [5200, 6100, 7000]\n";
        let canvas = from_mermaid(source, Hand::Clean).unwrap().unwrap();
        let chart = crate::chart::parse(&canvas.elements[0].chart.as_ref().unwrap().text).unwrap();
        assert_eq!(chart.kind, Kind::Bar);
        assert_eq!(chart.categories, vec!["jan", "feb", "mar"]);
        assert_eq!(chart.series.len(), 2);
        assert_eq!(chart.y.min, Some(4000.0));
        assert_eq!(chart.y.title.as_deref(), Some("Revenue (in $)"));
        assert_eq!(
            chart.style("Line 1").unwrap().trace.as_deref(),
            Some("line")
        );
    }

    #[test]
    fn other_mermaid_diagrams_are_not_charts() {
        assert!(from_mermaid("flowchart LR\n A --> B", Hand::Clean).is_none());
    }

    #[test]
    fn chart_dsl_imports_directly_when_kind_is_none() {
        let dsl = "chart line\ntitle Latency\ndata\n  Endpoint, p95\n  /a, 12\n  /b, 18\n";
        let canvas = import(dsl, None, Hand::Clean).unwrap();
        let chart = crate::chart::parse(&canvas.elements[0].chart.as_ref().unwrap().text).unwrap();
        assert_eq!(chart.kind, Kind::Line);
        assert_eq!(chart.title.as_deref(), Some("Latency"));
        assert_eq!(chart.categories, vec!["/a", "/b"]);
        assert_eq!(chart.series[0].values, vec![Some(12.0), Some(18.0)]);
    }
}
