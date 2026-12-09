//! Editing a chart's source. `apply` reads the text into a `Chart`, applies each op in order and writes
//! the result back as source. A step that fails refuses the whole edit, so the text is left as it was.
//! A chart linked to a table (`data_from`) takes its data from that table, so data ops refuse it.
use crate::chart::{
    self, Chart, Kind, Labels, Legend, MAX_CATEGORIES, MAX_CELLS, MAX_SERIES, Series, SeriesStyle,
    Stack,
};
use crate::scene::{Dash, Document, Element, FillStyle, valid_color};
use std::collections::HashSet;

/// Steps one edit may hold.
pub const MAX_OPS: usize = 100;

/// One step of an edit. Values are None where a cell should be empty.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    SetType(String),
    SetValue {
        series: String,
        category: String,
        value: Option<f64>,
    },
    AddCategory {
        category: String,
        values: Vec<Option<f64>>,
    },
    RemoveCategory {
        category: String,
    },
    AddSeries {
        name: String,
        values: Vec<Option<f64>>,
        colour: Option<String>,
    },
    SetSeries {
        name: String,
        colour: Option<String>,
        fill: Option<String>,
        trace: Option<String>,
        dash: Option<String>,
        axis_right: Option<bool>,
        hidden: Option<bool>,
    },
    RemoveSeries {
        name: String,
    },
    SetOption {
        key: String,
        value: String,
    },
    SetData {
        csv: String,
    },
    /// Renames a category. The name must be new, and a scatter's new name must still be a number.
    RenameCategory {
        from: String,
        to: String,
    },
    RenameSeries {
        from: String,
        to: String,
    },
    /// Ends a link to a table: the data block takes the CSV given, which holds the table's rows.
    Unlink {
        csv: String,
    },
}

/// Applies the ops to a chart's source and returns the new source. Any failing step names its
/// number and changes nothing.
pub fn apply(text: &str, ops: &[Op]) -> Result<String, String> {
    let mut chart = chart::parse(text)?;
    for (i, op) in ops.iter().enumerate() {
        step(&mut chart, op).map_err(|e| format!("step {}: {e}", i + 1))?;
    }
    let next = chart.to_source();
    chart::check(&next).map_err(|e| format!("the edited chart does not parse: {e}"))?;
    Ok(next)
}

/// Checks a whole source, as `chart_edit source` does before it replaces a chart's text.
pub fn check(text: &str) -> Result<(), String> {
    chart::check(text)
}

fn step(chart: &mut Chart, op: &Op) -> Result<(), String> {
    match op {
        Op::SetType(word) => set_type(chart, word),
        Op::SetValue {
            series,
            category,
            value,
        } => {
            no_link(chart)?;
            let s = series_index(chart, series)?;
            let row = row_index(chart, category)?;
            chart.series[s].values[row] = *value;
            Ok(())
        }
        Op::AddCategory { category, values } => add_category(chart, category, values),
        Op::RemoveCategory { category } => {
            no_link(chart)?;
            let row = row_index(chart, category)?;
            chart.categories.remove(row);
            if row < chart.xs.len() {
                chart.xs.remove(row);
            }
            for s in &mut chart.series {
                s.values.remove(row);
            }
            Ok(())
        }
        Op::AddSeries {
            name,
            values,
            colour,
        } => add_series(chart, name, values, colour.as_deref()),
        Op::SetSeries {
            name,
            colour,
            fill,
            trace,
            dash,
            axis_right,
            hidden,
        } => set_series(
            chart,
            name,
            colour.as_deref(),
            fill.as_deref(),
            trace.as_deref(),
            dash.as_deref(),
            *axis_right,
            *hidden,
        ),
        Op::RemoveSeries { name } => {
            no_link(chart)?;
            let s = series_index(chart, name)?;
            chart.series.remove(s);
            chart.styles.retain(|st| st.name != *name);
            Ok(())
        }
        Op::SetOption { key, value } => set_option(chart, key, value),
        Op::RenameCategory { from, to } => {
            no_link(chart)?;
            rename_category(chart, from, to)
        }
        Op::RenameSeries { from, to } => {
            no_link(chart)?;
            rename_series(chart, from, to)
        }
        Op::Unlink { csv } => {
            if chart.data_from.take().is_none() {
                return Err("the chart is not linked to a table".into());
            }
            chart.set_data(csv)
        }
        Op::SetData { csv } => {
            if chart.kind == Kind::Plot {
                return Err("a plot takes fn and point lines, not a data block".into());
            }
            if let Some(id) = &chart.data_from {
                return Err(format!(
                    "the chart is linked to table {id}; edit the table, or replace the chart's source to unlink it"
                ));
            }
            chart.set_data(csv)
        }
    }
}

fn set_type(chart: &mut Chart, word: &str) -> Result<(), String> {
    let kind = Kind::parse(word).ok_or_else(|| {
        format!("unknown chart type {word}; use bar, line, area, pie, donut, scatter or plot")
    })?;
    if (kind == Kind::Plot) != (chart.kind == Kind::Plot) {
        if kind == Kind::Plot && (chart.has_data || chart.data_from.is_some()) {
            return Err("a plot has no data; remove the data first".into());
        }
        if chart.kind == Kind::Plot && (!chart.functions.is_empty() || !chart.points.is_empty()) {
            return Err("remove the fn and point lines before leaving plot".into());
        }
    }
    // A scatter's x values are its categories, so they are read again whenever the kind changes.
    let xs = if kind == Kind::Scatter {
        chart
            .categories
            .iter()
            .map(|c| scatter_x(c).map(Some))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    chart.kind = kind;
    chart.xs = xs;
    if kind == Kind::Donut && chart.hole == 0.0 {
        chart.hole = 0.5;
    }
    Ok(())
}

/// A scatter chart's category, read as its x value. It must be a finite number.
fn scatter_x(category: &str) -> Result<f64, String> {
    category
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{category} is not a number; scatter categories are x values"))
}

fn no_link(chart: &Chart) -> Result<(), String> {
    match &chart.data_from {
        Some(id) => Err(format!(
            "the chart is linked to table {id}; edit the table, or replace the source with a data block"
        )),
        None => Ok(()),
    }
}

fn rename_category(chart: &mut Chart, from: &str, to: &str) -> Result<(), String> {
    let row = row_index(chart, from)?;
    let to = chart::one_line("category", to.trim())?.to_owned();
    if to.is_empty() {
        return Err("the category needs a name".into());
    }
    if chart
        .categories
        .iter()
        .enumerate()
        .any(|(i, c)| i != row && *c == to)
    {
        return Err(format!("the category {to} already exists"));
    }
    if chart.kind == Kind::Scatter {
        let x = scatter_x(&to)?;
        // Keep one x value per category, even if the chart's x list is shorter than its categories.
        chart.xs.resize(chart.categories.len(), None);
        chart.xs[row] = Some(x);
    }
    chart.categories[row] = to;
    Ok(())
}

fn rename_series(chart: &mut Chart, from: &str, to: &str) -> Result<(), String> {
    let s = series_index(chart, from)?;
    let to = chart::one_line("series name", to.trim())?.to_owned();
    if to.is_empty() {
        return Err("the series needs a name".into());
    }
    if chart
        .series
        .iter()
        .enumerate()
        .any(|(i, x)| i != s && x.name == to)
    {
        return Err(format!("a series named {to} already exists"));
    }
    chart.series[s].name = to.clone();
    if let Some(style) = chart.styles.iter_mut().find(|st| st.name == from) {
        style.name = to;
    }
    Ok(())
}

/// The source of a chart with its link to a table ended: its data block holds `rows`, the table's.
pub fn unlink_text(text: &str, rows: &[Vec<String>]) -> Result<String, String> {
    apply(
        text,
        &[Op::Unlink {
            csv: chart::csv_rows(rows),
        }],
    )
}

/// The id of the table a chart is linked to, if its source is linked (`data_from`).
pub fn linked_table(e: &Element) -> Option<String> {
    let text = &e.chart.as_ref()?.text;
    chart::parse(text).ok()?.data_from
}

/// A linked chart's source after its table's header changed from `before` to `after`. Its series
/// lines follow the columns they name: a renamed column renames its line, and a line whose column is
/// gone is dropped. A source without series lines, or one that does not parse, is returned unchanged.
pub fn follow_header(text: &str, before: &[String], after: &[String]) -> String {
    let Ok(mut chart) = chart::parse(text) else {
        return text.to_owned();
    };
    if chart.styles.is_empty() || before == after {
        return text.to_owned();
    }
    if before.len() == after.len() {
        for style in &mut chart.styles {
            if let Some(i) = before.iter().position(|name| *name == style.name) {
                style.name = after[i].clone();
            }
        }
    } else {
        chart.styles.retain(|s| after.contains(&s.name));
    }
    chart.to_source()
}

/// The source with its link pointed at another table, which a copy of the table has under a new id.
pub fn relink(text: &str, table: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if line.trim().starts_with("data_from") {
            out.push_str(&format!("data_from {table}"));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Ends the link of a chart whose table is being deleted, so the chart keeps the table's last rows.
/// `document` is the drawing before the delete; `deleted` holds the ids going away. A chart that
/// is not linked to one of them, or whose table is not in `document`, is left as it is. A chart
/// linked to one of them whose source cannot take the rows is an error, and the caller refuses the
/// delete (see `check_unlinks`, which runs the same check first).
pub fn unlink_deleted(
    document: &Document,
    chart: &mut Element,
    deleted: &HashSet<&str>,
) -> Result<(), String> {
    let Some(data) = chart.chart.as_ref() else {
        return Ok(());
    };
    let Some(id) = chart::parse(&data.text)
        .ok()
        .and_then(|c| c.data_from)
        .filter(|id| deleted.contains(id.as_str()))
    else {
        return Ok(());
    };
    let Some(table) = document
        .elements
        .iter()
        .find(|t| t.id == id)
        .and_then(|t| t.table.as_ref())
    else {
        return Ok(());
    };
    let text = unlink_text(&data.text, &table.rows)?;
    if let Some(data) = chart.chart.as_mut() {
        data.text = text;
    }
    Ok(())
}

/// The ids of the charts in `document` that are linked to `table` and read now.
pub fn reading_links(document: &Document, table: &str) -> Vec<String> {
    let find = |id: &str| document.elements.iter().find(|x| x.id == id);
    linked_charts(document, table)
        .filter(|e| chart::linked(e, &find).is_ok())
        .map(|e| e.id.clone())
        .collect()
}

/// Refuses an edit of `table` (already applied in `document`) that stops a chart linked to it from
/// reading. `before` lists the charts that read before the edit; one that did not read stays as it is,
/// so a repair of the table still goes through.
pub fn check_links(document: &Document, table: &str, before: &[String]) -> Result<(), String> {
    let find = |id: &str| document.elements.iter().find(|x| x.id == id);
    for e in linked_charts(document, table).filter(|e| before.contains(&e.id)) {
        if let Err(message) = chart::linked(e, &find) {
            return Err(format!("The chart {} would not read: {message}", e.id));
        }
    }
    Ok(())
}

/// Refuses a delete of the tables in `deleted` when a chart linked to one of them could not keep the
/// table's rows as its own data. A chart that is deleted too needs no rows.
pub fn check_unlinks(document: &Document, deleted: &HashSet<&str>) -> Result<(), String> {
    for chart in &document.elements {
        if deleted.contains(chart.id.as_str()) {
            continue;
        }
        let Some(data) = chart.chart.as_ref() else {
            continue;
        };
        let Some(id) = linked_table(chart).filter(|id| deleted.contains(id.as_str())) else {
            continue;
        };
        let Some(table) = document
            .elements
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.table.as_ref())
        else {
            continue;
        };
        unlink_text(&data.text, &table.rows).map_err(|error| {
            format!(
                "The chart {} cannot keep the rows of table {id}, so the table stays: {error}",
                chart.id
            )
        })?;
    }
    Ok(())
}

/// The charts of `document` whose source links them to `table`.
fn linked_charts<'a>(document: &'a Document, table: &'a str) -> impl Iterator<Item = &'a Element> {
    document
        .elements
        .iter()
        .filter(move |e| e.kind == "chart" && linked_table(e).as_deref() == Some(table))
}

fn series_index(chart: &Chart, name: &str) -> Result<usize, String> {
    chart
        .series
        .iter()
        .position(|s| s.name == name)
        .ok_or_else(|| format!("no series named {name}"))
}

fn row_index(chart: &Chart, category: &str) -> Result<usize, String> {
    chart
        .categories
        .iter()
        .position(|c| c == category.trim())
        .ok_or_else(|| format!("no category named {category}"))
}

fn add_category(chart: &mut Chart, category: &str, values: &[Option<f64>]) -> Result<(), String> {
    no_link(chart)?;
    if chart.kind == Kind::Plot {
        return Err("a plot has no categories".into());
    }
    let category = category.trim().to_owned();
    if category.is_empty() {
        return Err("the category needs a name".into());
    }
    if chart.categories.contains(&category) {
        return Err(format!("the category {category} already exists"));
    }
    if chart.categories.len() + 1 > MAX_CATEGORIES {
        return Err(format!("more than {MAX_CATEGORIES} categories"));
    }
    if values.len() > chart.series.len() {
        return Err(format!(
            "values has {} items, but the chart has {} series",
            values.len(),
            chart.series.len()
        ));
    }
    if (chart.categories.len() + 1) * (chart.series.len() + 1) > MAX_CELLS {
        return Err(format!("more than {MAX_CELLS} cells of data"));
    }
    if chart.kind == Kind::Scatter {
        chart.xs.push(Some(scatter_x(&category)?));
    }
    for (s, series) in chart.series.iter_mut().enumerate() {
        series.values.push(values.get(s).copied().flatten());
    }
    chart.categories.push(category);
    ensure_data(chart);
    Ok(())
}

/// A chart without a data block gets one when data is first added.
fn ensure_data(chart: &mut Chart) {
    chart.has_data = true;
}

fn add_series(
    chart: &mut Chart,
    name: &str,
    values: &[Option<f64>],
    colour: Option<&str>,
) -> Result<(), String> {
    no_link(chart)?;
    if chart.kind == Kind::Plot {
        return Err("a plot has no series; add fn or point lines".into());
    }
    let name = chart::one_line("series name", name.trim())?.to_owned();
    if name.is_empty() {
        return Err("the series needs a name".into());
    }
    if chart.series.iter().any(|s| s.name == name) {
        return Err(format!("a series named {name} already exists"));
    }
    if chart.series.len() + 1 > MAX_SERIES {
        return Err(format!("more than {MAX_SERIES} series"));
    }
    if values.len() > chart.categories.len() {
        return Err(format!(
            "values has {} items, but there are {} categories",
            values.len(),
            chart.categories.len()
        ));
    }
    let mut column: Vec<Option<f64>> = values.to_vec();
    column.resize(chart.categories.len(), None);
    if let Some(colour) = colour {
        if !valid_color(colour) {
            return Err(format!("{colour} is not a colour; use #rrggbb"));
        }
        chart.styles.push(SeriesStyle {
            name: name.clone(),
            colour: Some(colour.to_owned()),
            ..SeriesStyle::default()
        });
    }
    chart.series.push(Series {
        name,
        values: column,
    });
    ensure_data(chart);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn set_series(
    chart: &mut Chart,
    name: &str,
    colour: Option<&str>,
    fill: Option<&str>,
    trace: Option<&str>,
    dash: Option<&str>,
    axis_right: Option<bool>,
    hidden: Option<bool>,
) -> Result<(), String> {
    chart::one_line("series name", name)?;
    if chart.has_data && chart.series.iter().all(|s| s.name != name) {
        return Err(format!("no series named {name}"));
    }
    let style = match chart.styles.iter().position(|s| s.name == name) {
        Some(i) => &mut chart.styles[i],
        None => {
            chart.styles.push(SeriesStyle {
                name: name.to_owned(),
                ..SeriesStyle::default()
            });
            chart.styles.last_mut().expect("just pushed")
        }
    };
    if let Some(colour) = colour {
        if !valid_color(colour) {
            return Err(format!("{colour} is not a colour; use #rrggbb"));
        }
        style.colour = Some(colour.to_owned());
    }
    if let Some(fill) = fill {
        style.fill = Some(
            FillStyle::parse(fill)
                .ok_or_else(|| format!("fill takes solid, hatch or marker, not {fill}"))?,
        );
    }
    if let Some(trace) = trace {
        if !matches!(trace, "line" | "bar" | "area") {
            return Err(format!("trace takes line, bar or area, not {trace}"));
        }
        style.trace = Some(trace.to_owned());
    }
    if let Some(dash) = dash {
        style.dash = match dash {
            "solid" => None,
            "dashed" => Some(Dash::Dashed),
            "dotted" => Some(Dash::Dotted),
            other => return Err(format!("dash takes dashed, dotted or solid, not {other}")),
        };
    }
    if let Some(right) = axis_right {
        style.right = right;
    }
    if let Some(hidden) = hidden {
        style.hidden = hidden;
    }
    Ok(())
}

/// Sets one option by a key. Header words are set as their source line is; axis settings and
/// booleans have their own keys. An empty value clears a text option.
fn set_option(chart: &mut Chart, key: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    chart::one_line(key, value)?;
    let flag = |v: &str| -> Result<bool, String> {
        match v {
            "true" | "on" | "yes" | "1" | "" => Ok(true),
            "false" | "off" | "no" | "0" => Ok(false),
            other => Err(format!("{key} takes true or false, not {other}")),
        }
    };
    match key {
        "grid" => chart.grid = flag(value)?,
        "smooth" => chart.smooth = flag(value)?,
        "markers" => chart.markers = flag(value)?,
        "horizontal" => chart.horizontal = flag(value)?,
        "x_log" => chart.x.log = flag(value)?,
        "y_log" => chart.y.log = flag(value)?,
        "y2_log" => chart.y2.log = flag(value)?,
        "stack" if value == "off" => chart.stack = Stack::Off,
        "legend" if value == "auto" => chart.legend = Legend::Auto,
        "labels" if value.is_empty() => chart.labels = Labels::Off,
        "x_title" | "y_title" | "y2_title" => {
            let axis = match key {
                "x_title" => &mut chart.x,
                "y2_title" => &mut chart.y2,
                _ => &mut chart.y,
            };
            axis.title = (!value.is_empty()).then(|| value.to_owned());
        }
        "x_format" | "y_format" | "y2_format" => {
            let axis = match key {
                "x_format" => &mut chart.x,
                "y2_format" => &mut chart.y2,
                _ => &mut chart.y,
            };
            axis.format = (!value.is_empty()).then(|| value.to_owned());
        }
        "x_min" | "x_max" | "y_min" | "y_max" | "y2_min" | "y2_max" | "x_from" | "x_to"
        | "x_step" => {
            let number = if value.is_empty() {
                None
            } else {
                let number = value.parse::<f64>().ok().filter(|n| n.is_finite());
                Some(number.ok_or_else(|| format!("{key} takes a number, not {value}"))?)
            };
            if key == "x_step" && number.is_some_and(|n| n <= 0.0) {
                return Err("x_step must be more than 0".into());
            }
            let axis = if key.starts_with("y2") {
                &mut chart.y2
            } else if key.starts_with('x') {
                &mut chart.x
            } else {
                &mut chart.y
            };
            // Pairs are checked once the whole edit is parsed, so both bounds can move in one edit.
            match key {
                "x_from" => axis.from = number,
                "x_to" => axis.to = number,
                "x_step" => axis.step = number,
                _ if key.ends_with("min") => axis.min = number,
                _ => axis.max = number,
            }
        }
        "title" | "subtitle" | "stack" | "legend" | "labels" | "palette" | "donut" | "replay"
        | "look" => {
            let line = if value.is_empty() {
                key.to_owned()
            } else {
                format!("{key} {value}")
            };
            chart::header_line(chart, &line, 0)?;
        }
        "data_from" => return Err("link a chart to a table in its source, with data_from".into()),
        other => {
            return Err(format!(
                "unknown option {other}; use title, subtitle, x_title, y_title, y2_title, x_min, x_max, y_min, y_max, y2_min, y2_max, x_from, x_to, x_step, x_format, y_format, y2_format, x_log, y_log, y2_log, stack, horizontal, legend, labels, palette, grid, smooth, markers, donut, replay or look"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: &str = "chart bar\ntitle Sales\nstack\nseries Target #e03131 line dashed axis right\ndata\nQuarter,2025,2026,Target\nQ1,120,140,130\nQ2,135,,150\n";

    fn sample(text: &str) -> Chart {
        chart::parse(text).unwrap()
    }

    #[test]
    fn writing_back_reads_the_same_chart() {
        let chart = sample(BAR);
        let again = chart::parse(&chart.to_source()).unwrap();
        assert_eq!(again, chart);
        let plot = sample(
            "chart plot\nx x from -6.28 to 6.28 step pi/2\ngrid\nfn sin(x) #1971c2 sin\nfn 0.25*x^2 - 1 #e03131 dashed\npoint 0 0 Origin\n",
        );
        assert_eq!(chart::parse(&plot.to_source()).unwrap(), plot);
    }

    #[test]
    fn ops_change_values_and_ids_survive() {
        let text = apply(
            BAR,
            &[Op::SetValue {
                series: "2026".into(),
                category: "Q1".into(),
                value: Some(175.5),
            }],
        )
        .unwrap();
        let chart = sample(&text);
        assert_eq!(chart.series[1].values[0], Some(175.5));
        assert!(text.contains("series Target"));
    }

    #[test]
    fn y2_and_plot_range_options_round_trip_through_ops_and_json() {
        let json_bar = serde_json::json!({
            "type": "bar",
            "categories": ["Q1", "Q2"],
            "y": {"title": "Sales", "min": 0},
            "y2": {"title": "Margin", "min": 0, "max": 50, "format": "0.0"},
            "series": [
                {"name": "Sales", "values": [100, 120]},
                {"name": "Margin", "values": [20, 30], "trace": "line", "axis": "right"}
            ]
        });
        let source = chart::from_json(&json_bar).unwrap();
        let parsed = sample(&source);
        assert_eq!(parsed.y2.title.as_deref(), Some("Margin"));
        assert_eq!(parsed.y2.max, Some(50.0));
        let edited = apply(
            &source,
            &[
                Op::SetOption {
                    key: "y2_max".into(),
                    value: "80".into(),
                },
                Op::SetOption {
                    key: "y2_log".into(),
                    value: "false".into(),
                },
                Op::SetOption {
                    key: "y2_title".into(),
                    value: "Margin %".into(),
                },
            ],
        )
        .unwrap();
        let parsed = sample(&edited);
        assert_eq!(parsed.y2.title.as_deref(), Some("Margin %"));
        assert_eq!(parsed.y2.max, Some(80.0));

        let json_plot = serde_json::json!({
            "type": "plot",
            "x": {"title": "x", "from": -6.0, "to": 6.0, "step": 2.0},
            "functions": [{"expr": "sin(x)", "colour": "#1971c2"}]
        });
        let plot_src = chart::from_json(&json_plot).unwrap();
        let plot = sample(&plot_src);
        assert_eq!(
            (plot.x.from, plot.x.to, plot.x.step),
            (Some(-6.0), Some(6.0), Some(2.0))
        );
        let plot_edited = apply(
            &plot_src,
            &[
                Op::SetOption {
                    key: "x_from".into(),
                    value: "-10".into(),
                },
                Op::SetOption {
                    key: "x_to".into(),
                    value: "10".into(),
                },
                Op::SetOption {
                    key: "x_step".into(),
                    value: "2.5".into(),
                },
            ],
        )
        .unwrap();
        let plot = sample(&plot_edited);
        assert_eq!(
            (plot.x.from, plot.x.to, plot.x.step),
            (Some(-10.0), Some(10.0), Some(2.5))
        );
    }

    #[test]
    fn a_type_switch_keeps_the_series_styles() {
        let text = apply(BAR, &[Op::SetType("line".into())]).unwrap();
        let chart = sample(&text);
        assert_eq!(chart.kind, Kind::Line);
        assert_eq!(chart.style("Target").unwrap().dash, Some(Dash::Dashed));
    }

    #[test]
    fn a_failing_step_names_itself_and_changes_nothing() {
        let error = apply(
            BAR,
            &[
                Op::SetType("line".into()),
                Op::RemoveSeries {
                    name: "Nope".into(),
                },
            ],
        )
        .unwrap_err();
        assert!(error.starts_with("step 2:"), "{error}");
        assert!(apply(BAR, &[Op::SetType("ring".into())]).is_err());
        assert!(
            apply(
                BAR,
                &[Op::AddCategory {
                    category: "Q1".into(),
                    values: vec![]
                }]
            )
            .is_err()
        );
    }

    #[test]
    fn categories_and_series_come_and_go() {
        let text = apply(
            BAR,
            &[
                Op::AddCategory {
                    category: "Q3".into(),
                    values: vec![Some(1.0), Some(2.0), None],
                },
                Op::RemoveCategory {
                    category: "Q2".into(),
                },
                Op::AddSeries {
                    name: "Plan".into(),
                    values: vec![Some(9.0)],
                    colour: Some("#2f9e44".into()),
                },
                Op::RemoveSeries {
                    name: "2025".into(),
                },
            ],
        )
        .unwrap();
        let chart = sample(&text);
        assert_eq!(chart.categories, vec!["Q1", "Q3"]);
        assert_eq!(
            chart
                .series
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["2026", "Target", "Plan"]
        );
        assert_eq!(chart.series[2].values, vec![Some(9.0), None]);
        assert_eq!(chart.series_colour(2), "#2f9e44");
    }

    #[test]
    fn options_and_data_replace_in_place() {
        let text = apply(
            BAR,
            &[
                Op::SetOption {
                    key: "legend".into(),
                    value: "bottom".into(),
                },
                Op::SetOption {
                    key: "y_max".into(),
                    value: "300".into(),
                },
                Op::SetOption {
                    key: "title".into(),
                    value: String::new(),
                },
                Op::SetSeries {
                    name: "Target".into(),
                    colour: None,
                    fill: Some("hatch".into()),
                    trace: None,
                    dash: Some("solid".into()),
                    axis_right: None,
                    hidden: Some(true),
                },
                Op::SetData {
                    csv: "Month,A\nJan,1\n".into(),
                },
            ],
        )
        .unwrap();
        let chart = sample(&text);
        assert_eq!(chart.legend, Legend::Bottom);
        assert_eq!(chart.y.max, Some(300.0));
        assert_eq!(chart.title, None);
        assert_eq!(chart.categories, vec!["Jan"]);
        assert!(
            chart.style("Target").is_none(),
            "a replaced block drops styles for columns it lacks"
        );
    }

    #[test]
    fn a_bad_option_or_value_is_refused() {
        assert!(
            apply(
                BAR,
                &[Op::SetOption {
                    key: "colour".into(),
                    value: "red".into()
                }]
            )
            .is_err()
        );
        assert!(
            apply(
                BAR,
                &[Op::SetOption {
                    key: "grid".into(),
                    value: "maybe".into()
                }]
            )
            .is_err()
        );
        assert!(
            apply(
                BAR,
                &[Op::SetValue {
                    series: "2026".into(),
                    category: "Q9".into(),
                    value: Some(1.0)
                }]
            )
            .is_err()
        );
        assert!(
            apply(
                BAR,
                &[Op::SetSeries {
                    name: "2026".into(),
                    colour: Some("red".into()),
                    fill: None,
                    trace: None,
                    dash: None,
                    axis_right: None,
                    hidden: None
                }]
            )
            .is_err()
        );
    }

    #[test]
    fn a_bound_pair_moves_in_one_edit_but_an_inverted_pair_is_refused() {
        let text = "chart bar\ny max 100\ndata\nQuarter,Sales\nQ1,120\n";
        let set = |key: &str, value: &str| Op::SetOption {
            key: key.into(),
            value: value.into(),
        };
        let moved = apply(text, &[set("y_min", "150"), set("y_max", "300")]).unwrap();
        let chart = sample(&moved);
        assert_eq!((chart.y.min, chart.y.max), (Some(150.0), Some(300.0)));
        assert!(apply(&moved, &[set("y_min", "400"), set("y_max", "300")]).is_err());
        assert!(apply(&moved, &[set("y_min", "400")]).is_err());
    }

    #[test]
    fn a_linked_chart_refuses_data_edits_but_takes_settings() {
        let linked = "chart bar\ndata_from t3\n";
        assert!(
            apply(
                linked,
                &[Op::SetValue {
                    series: "a".into(),
                    category: "b".into(),
                    value: None
                }]
            )
            .is_err()
        );
        let text = apply(
            linked,
            &[Op::SetOption {
                key: "title".into(),
                value: "Linked".into(),
            }],
        )
        .unwrap();
        assert!(text.contains("data_from t3"));
    }

    #[test]
    fn a_scatter_switch_keeps_x_values_in_step_with_categories() {
        const NUMERIC: &str = "chart bar\ndata\nX,Y\n1,2\n2,3\n3,4\n";
        let text = apply(
            NUMERIC,
            &[
                Op::SetType("scatter".into()),
                Op::AddCategory {
                    category: "4".into(),
                    values: vec![Some(5.0)],
                },
                Op::RemoveCategory {
                    category: "2".into(),
                },
            ],
        )
        .unwrap();
        let chart = sample(&text);
        assert_eq!(chart.xs, vec![Some(1.0), Some(3.0), Some(4.0)]);
        let back = apply(&text, &[Op::SetType("bar".into())]).unwrap();
        assert!(sample(&back).xs.is_empty(), "a bar has no x values");
    }

    #[test]
    fn renaming_a_scatter_category_keeps_its_x_value_in_step_and_refuses_a_bad_name() {
        const NUMERIC: &str = "chart scatter\ndata\nX,Y\n1,2\n2,3\n";
        let text = apply(
            NUMERIC,
            &[Op::RenameCategory {
                from: "1".into(),
                to: "5".into(),
            }],
        )
        .unwrap();
        let chart = sample(&text);
        assert_eq!(chart.categories[0], "5");
        assert_eq!(chart.xs, vec![Some(5.0), Some(2.0)]);
        for to in ["far", "2"] {
            assert!(
                apply(
                    NUMERIC,
                    &[Op::RenameCategory {
                        from: "1".into(),
                        to: to.into(),
                    }],
                )
                .is_err(),
                "{to} must be refused"
            );
        }
    }

    #[test]
    fn renaming_a_scatter_category_with_no_x_values_fills_them_in() {
        let mut chart = sample("chart scatter\ndata\nX,Y\n1,2\n2,3\n");
        chart.xs.clear();
        rename_category(&mut chart, "2", "7").unwrap();
        assert_eq!(chart.categories[1], "7");
        assert_eq!(chart.xs, vec![None, Some(7.0)]);
    }

    #[test]
    fn renaming_a_bar_category_keeps_its_values() {
        let text = apply(
            BAR,
            &[Op::RenameCategory {
                from: "Q1".into(),
                to: "Jan".into(),
            }],
        )
        .unwrap();
        let chart = sample(&text);
        assert_eq!(chart.categories[0], "Jan");
        assert_eq!(chart.series[0].values[0], Some(120.0));
    }

    #[test]
    fn a_scatter_switch_refuses_text_categories_and_never_panics() {
        let error = apply(
            chart::EXAMPLE,
            &[
                Op::SetType("scatter".into()),
                Op::AddCategory {
                    category: "5".into(),
                    values: vec![],
                },
                Op::RemoveCategory {
                    category: "5".into(),
                },
            ],
        )
        .unwrap_err();
        assert!(error.starts_with("step 1:"), "{error}");
        assert!(error.contains("scatter categories are x values"), "{error}");
    }

    #[test]
    fn removing_a_category_keeps_scatter_x_values_aligned() {
        const NUMERIC: &str = "chart scatter\ndata\nX,Y\n1,2\n2,3\n";
        let text = apply(
            NUMERIC,
            &[Op::RemoveCategory {
                category: "1".into(),
            }],
        )
        .unwrap();
        let chart = sample(&text);
        assert_eq!(chart.xs, vec![Some(2.0)]);
        assert_eq!(chart.categories, vec!["2"]);
    }

    #[test]
    fn a_plot_refuses_a_data_block_and_a_bar_refuses_fn() {
        assert!(apply(BAR, &[Op::SetType("plot".into())]).is_err());
        let plot = "chart plot\nfn x\n";
        assert!(apply(plot, &[Op::SetType("bar".into())]).is_err());
        assert!(chart::parse("chart bar\nfn x").is_err());
    }
}
