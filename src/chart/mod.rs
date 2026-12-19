//! Charts. A chart element keeps only its source text, as a timeline does. `parse` reads the text into
//! a `Chart`, `layout` works out where everything goes, and `expand` turns that into ordinary
//! elements (rects, lines, dots and text) that render, export and replay like any other.
//!
//! The source is a `chart <type>` line, header words (one per line), and at most one `data` block of
//! CSV: the first row names the columns, the first column holds the categories. Plots take `fn` and
//! `point` lines instead of data.
mod draw;
mod expr;
mod layout;
mod reveal;

pub use reveal::Stretch;

use crate::scene::{Dash, Element, FillStyle, Hand, valid_color};
use crate::source_element::{Ctx, Mark, SourceError, SourceKind};
use expr::Expr;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Characters of source one chart may hold.
pub const MAX_CHARS: usize = 100_000;
pub const MAX_SERIES: usize = 50;
pub const MAX_CATEGORIES: usize = 2_000;
pub const MAX_CELLS: usize = 20_000;
pub const MAX_FUNCTIONS: usize = 20;
pub const MAX_POINTS: usize = 200;
/// Points per function a plot samples across its width, at most.
pub const MAX_SAMPLES: usize = 512;

/// The colours series take in turn when none is named.
pub const PALETTE: [&str; 8] = [
    "#1971c2", "#e03131", "#2f9e44", "#f08c00", "#6741d9", "#0c8599", "#c2255c", "#495057",
];

/// The source a new chart starts with.
pub const EXAMPLE: &str = "chart bar
title Sales by quarter
y Sales min 0
labels values
data
Quarter,2025,2026
Q1,120,140
Q2,135,160
Q3,128,171
Q4,150,190
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Bar,
    Line,
    Area,
    Pie,
    Donut,
    Scatter,
    Plot,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Bar => "bar",
            Kind::Line => "line",
            Kind::Area => "area",
            Kind::Pie => "pie",
            Kind::Donut => "donut",
            Kind::Scatter => "scatter",
            Kind::Plot => "plot",
        }
    }

    pub fn parse(word: &str) -> Option<Kind> {
        [
            Kind::Bar,
            Kind::Line,
            Kind::Area,
            Kind::Pie,
            Kind::Donut,
            Kind::Scatter,
            Kind::Plot,
        ]
        .into_iter()
        .find(|k| k.name() == word)
    }

    pub fn is_pie(self) -> bool {
        matches!(self, Kind::Pie | Kind::Donut)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Legend {
    Top,
    Right,
    Bottom,
    /// No legend. Written `legend none`.
    Off,
    /// Chosen by the chart: a pie puts it on the right, a chart with several series at the bottom.
    #[default]
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Labels {
    #[default]
    Off,
    Values,
    Percent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stack {
    #[default]
    Off,
    Stacked,
    /// Each category's series add to 100 per cent. Written `stack 100`.
    Percent,
}

/// `clean` draws crisp shapes with solid fills; `hand` passes the element's own hand to every part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Clean,
    Hand,
}

/// One axis. Every field is optional; a plot's x axis may also say `from`, `to` and `step`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axis {
    pub title: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub log: bool,
    pub format: Option<String>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub step: Option<f64>,
}

/// A column of the data, by name, with its values (None where the cell is empty).
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<Option<f64>>,
}

/// How one series is drawn, from a `series` line. It may name a column that is not there yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesStyle {
    pub name: String,
    pub colour: Option<String>,
    pub fill: Option<FillStyle>,
    pub trace: Option<String>,
    pub dash: Option<Dash>,
    pub right: bool,
    pub hidden: bool,
    /// The source line that set it, for errors.
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub source: String,
    pub expr: Expr,
    pub colour: Option<String>,
    pub dash: Option<Dash>,
    pub label: Option<String>,
}

/// A point of a plot, in its own units.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
    pub colour: Option<String>,
    pub label: Option<String>,
}

/// A parsed chart.
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub kind: Kind,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub x: Axis,
    pub y: Axis,
    pub y2: Axis,
    pub stack: Stack,
    pub horizontal: bool,
    pub legend: Legend,
    pub labels: Labels,
    pub palette: Vec<String>,
    pub grid: bool,
    pub smooth: bool,
    pub markers: bool,
    /// The inner radius of a donut, as a share of the outer one. Zero for a full pie.
    pub hole: f32,
    pub replay: Option<String>,
    pub look: Option<Look>,
    /// The id of the table whose rows are the data, when there is no data block.
    pub data_from: Option<String>,
    /// The header of the first column.
    pub first_name: String,
    pub categories: Vec<String>,
    /// The first column as numbers, for scatter charts.
    pub xs: Vec<Option<f64>>,
    pub series: Vec<Series>,
    pub styles: Vec<SeriesStyle>,
    pub functions: Vec<Function>,
    pub points: Vec<Spot>,
    /// Whether a data block was read.
    pub has_data: bool,
}

impl Chart {
    pub(crate) fn new(kind: Kind) -> Self {
        Chart {
            kind,
            title: None,
            subtitle: None,
            x: Axis::default(),
            y: Axis::default(),
            y2: Axis::default(),
            stack: Stack::Off,
            horizontal: false,
            legend: Legend::Auto,
            labels: Labels::Off,
            palette: Vec::new(),
            grid: false,
            smooth: false,
            markers: false,
            hole: if kind == Kind::Donut { 0.5 } else { 0.0 },
            replay: None,
            look: None,
            data_from: None,
            first_name: "Category".into(),
            categories: Vec::new(),
            xs: Vec::new(),
            series: Vec::new(),
            styles: Vec::new(),
            functions: Vec::new(),
            points: Vec::new(),
            has_data: false,
        }
    }

    /// The style a series name has, if a `series` line gives one.
    pub fn style(&self, name: &str) -> Option<&SeriesStyle> {
        self.styles.iter().find(|s| s.name == name)
    }

    /// The indices of the series that are not hidden.
    pub fn visible(&self) -> Vec<usize> {
        (0..self.series.len())
            .filter(|&s| !self.style(&self.series[s].name).is_some_and(|st| st.hidden))
            .collect()
    }

    /// The colour of the i-th item: the palette's, in turn.
    pub fn colour(&self, i: usize) -> String {
        let palette: Vec<&str> = if self.palette.is_empty() {
            PALETTE.to_vec()
        } else {
            self.palette.iter().map(String::as_str).collect()
        };
        palette[i % palette.len()].to_owned()
    }

    /// The colour of a series: its own from a `series` line, or else the automatic colour for its place.
    pub fn series_colour(&self, s: usize) -> String {
        self.series_colours().swap_remove(s)
    }

    /// Every series' colour, in order. An automatic colour is the palette's colour for the series' place,
    /// moved on past any colour a series names itself and past any an earlier series took. So two series
    /// share a colour only when the palette has no other left.
    fn series_colours(&self) -> Vec<String> {
        let palette: Vec<&str> = if self.palette.is_empty() {
            PALETTE.to_vec()
        } else {
            self.palette.iter().map(String::as_str).collect()
        };
        let own: Vec<Option<String>> = self
            .series
            .iter()
            .map(|s| self.style(&s.name).and_then(|st| st.colour.clone()))
            .collect();
        let mut taken: Vec<String> = own
            .iter()
            .flatten()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let mut out = Vec::with_capacity(own.len());
        for (s, named) in own.into_iter().enumerate() {
            if let Some(named) = named {
                out.push(named);
                continue;
            }
            let start = s % palette.len();
            let pick = (0..palette.len())
                .map(|k| palette[(start + k) % palette.len()])
                .find(|c| !taken.contains(&c.to_ascii_lowercase()))
                .unwrap_or(palette[start]);
            taken.push(pick.to_ascii_lowercase());
            out.push(pick.to_owned());
        }
        out
    }

    pub fn series_fill(&self, s: usize) -> FillStyle {
        self.style(&self.series[s].name)
            .and_then(|st| st.fill)
            .unwrap_or(FillStyle::Solid)
    }

    pub fn series_dash(&self, s: usize) -> Dash {
        self.style(&self.series[s].name)
            .and_then(|st| st.dash)
            .unwrap_or(Dash::Solid)
    }

    /// The source that reads back as this chart. Data is written as its CSV block.
    pub fn to_source(&self) -> String {
        let mut out = format!("chart {}\n", self.kind.name());
        let mut line = |text: String| {
            out.push_str(&text);
            out.push('\n');
        };
        if let Some(title) = &self.title {
            line(format!("title {title}"));
        }
        if let Some(subtitle) = &self.subtitle {
            line(format!("subtitle {subtitle}"));
        }
        for (word, axis) in [("x", &self.x), ("y", &self.y), ("y2", &self.y2)] {
            if let Some(text) = axis_words(axis) {
                line(format!("{word} {text}"));
            }
        }
        match self.stack {
            Stack::Off => {}
            Stack::Stacked => line("stack".into()),
            Stack::Percent => line("stack 100".into()),
        }
        if self.horizontal {
            line("horizontal".into());
        }
        match self.legend {
            Legend::Auto => {}
            Legend::Off => line("legend none".into()),
            Legend::Top => line("legend top".into()),
            Legend::Right => line("legend right".into()),
            Legend::Bottom => line("legend bottom".into()),
        }
        match self.labels {
            Labels::Off => {}
            Labels::Values => line("labels values".into()),
            Labels::Percent => line("labels percent".into()),
        }
        if !self.palette.is_empty() {
            line(format!("palette {}", self.palette.join(" ")));
        }
        for (on, word) in [
            (self.grid, "grid"),
            (self.smooth, "smooth"),
            (self.markers, "markers"),
        ] {
            if on {
                line(word.into());
            }
        }
        if self.hole != 0.0 && !(self.kind == Kind::Donut && self.hole == 0.5) {
            line(format!("donut {}", self.hole));
        }
        if let Some(replay) = &self.replay {
            line(format!("replay {replay}"));
        }
        match self.look {
            None => {}
            Some(Look::Clean) => line("look clean".into()),
            Some(Look::Hand) => line("look hand".into()),
        }
        if let Some(id) = &self.data_from {
            line(format!("data_from {id}"));
        }
        for style in &self.styles {
            line(style_words(style));
        }
        for f in &self.functions {
            let mut text = format!("fn {}", f.source);
            push_look(&mut text, f.colour.as_deref(), f.dash, f.label.as_deref());
            line(text);
        }
        for spot in &self.points {
            let mut text = format!("point {} {}", spot.x, spot.y);
            push_look(
                &mut text,
                spot.colour.as_deref(),
                None,
                spot.label.as_deref(),
            );
            line(text);
        }
        if self.has_data && self.data_from.is_none() {
            line("data".into());
            out.push_str(&self.csv());
        }
        out
    }

    /// The data block's CSV: the header row, then one row per category.
    fn csv(&self) -> String {
        let mut rows = vec![
            std::iter::once(self.first_name.clone())
                .chain(self.series.iter().map(|s| s.name.clone()))
                .collect::<Vec<_>>(),
        ];
        for (c, name) in self.categories.iter().enumerate() {
            let mut row = vec![name.clone()];
            for s in &self.series {
                row.push(s.values[c].map_or(String::new(), |v| v.to_string()));
            }
            rows.push(row);
        }
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|cell| csv_cell(cell))
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    }

    /// Reads CSV rows as the data block: the header, the categories and the series values.
    /// `check_styles` makes a series line that names no column an error; a replaced block drops it.
    fn read_rows(
        &mut self,
        rows: &[(usize, Vec<String>)],
        check_styles: bool,
    ) -> Result<(), String> {
        let Some((_, header)) = rows.first() else {
            return Err("the data block needs a header row, such as Category,Value".into());
        };
        if self.kind == Kind::Plot {
            return Err("a plot takes fn and point lines, not a data block".into());
        }
        let columns = header.len().saturating_sub(1);
        if columns == 0 && self.kind != Kind::Scatter {
            return Err("the data needs a value column after the first column".into());
        }
        if rows.len() - 1 > MAX_CATEGORIES {
            return Err(format!("more than {MAX_CATEGORIES} rows of data"));
        }
        if columns > MAX_SERIES {
            return Err(format!("more than {MAX_SERIES} series"));
        }
        if rows.len() * header.len() > MAX_CELLS {
            return Err(format!("more than {MAX_CELLS} cells of data"));
        }
        let mut names: Vec<String> = Vec::new();
        for (i, name) in header.iter().skip(1).enumerate() {
            one_line("a column name", name)?;
            let name = name.trim();
            let name = if name.is_empty() {
                format!("Series {}", i + 1)
            } else {
                name.to_owned()
            };
            if names.contains(&name) {
                return Err(format!("the column {name} appears twice"));
            }
            names.push(name);
        }
        let mut categories = Vec::new();
        let mut xs = Vec::new();
        let mut values: Vec<Vec<Option<f64>>> = vec![Vec::new(); columns];
        for (line, row) in &rows[1..] {
            if row.iter().skip(header.len()).any(|c| !c.trim().is_empty()) {
                return Err(format!(
                    "line {line}: the row has more cells than the header"
                ));
            }
            let label = row.first().map_or(String::new(), |c| c.trim().to_owned());
            if self.kind == Kind::Scatter {
                let x = parse_cell(row.first().map_or("", String::as_str), *line, &header[0])?;
                xs.push(x);
            }
            categories.push(label);
            for (j, column) in values.iter_mut().enumerate() {
                let cell = row.get(j + 1).map_or("", String::as_str);
                column.push(parse_cell(cell, *line, &names[j])?);
            }
        }
        if self.kind == Kind::Scatter && xs.iter().any(Option::is_none) {
            return Err(
                "the first column of a scatter chart holds the x values, and each must be a number"
                    .into(),
            );
        }
        if self.kind.is_pie() && columns == 0 {
            return Err("a pie needs a label column and a value column".into());
        }
        self.first_name = header
            .first()
            .map_or(String::new(), |h| h.trim().to_owned());
        if self.first_name.is_empty() {
            self.first_name = "Category".into();
        }
        self.categories = categories;
        self.xs = xs;
        self.series = names
            .into_iter()
            .zip(values)
            .map(|(name, values)| Series { name, values })
            .collect();
        self.has_data = true;
        if check_styles {
            self.check_styles()?;
        } else {
            let names: Vec<String> = self.series.iter().map(|s| s.name.clone()).collect();
            self.styles.retain(|s| names.contains(&s.name));
        }
        Ok(())
    }

    fn check_styles(&self) -> Result<(), String> {
        for style in &self.styles {
            if !self.series.iter().any(|s| s.name == style.name) {
                return Err(format!(
                    "line {}: series {} is not a column of the data",
                    style.line, style.name
                ));
            }
        }
        Ok(())
    }

    /// The data block as the grid shows it: a header row (the first column's name, then each series),
    /// then one row per category. A gap is an empty cell.
    pub fn grid(&self) -> Vec<Vec<String>> {
        let mut rows = vec![
            std::iter::once(self.first_name.clone())
                .chain(self.series.iter().map(|s| s.name.clone()))
                .collect::<Vec<String>>(),
        ];
        for (c, category) in self.categories.iter().enumerate() {
            let mut row = vec![category.clone()];
            row.extend(self.series.iter().map(|s| match s.values.get(c) {
                Some(Some(v)) => v.to_string(),
                _ => String::new(),
            }));
            rows.push(row);
        }
        rows
    }

    /// Replaces the data block with CSV text, as `chart_edit set_data` does.
    pub fn set_data(&mut self, csv: &str) -> Result<(), String> {
        let rows = read_csv(csv, 1)?;
        self.read_rows(&rows, false)
    }
}

/// The words that start a setting on an axis line. They end a bare axis title.
const AXIS_WORDS: &[&str] = &["min", "max", "log", "format", "from", "to", "step"];

/// An axis title as source text. It goes in quotes when it has a setting word in it, or when its
/// spaces would not read back the same way.
fn axis_title_text(title: &str) -> String {
    let plain = title.split_whitespace().collect::<Vec<&str>>().join(" ");
    let has_setting_word = title.split_whitespace().any(|w| AXIS_WORDS.contains(&w));
    if plain != title || has_setting_word || title.starts_with('"') {
        format!("\"{title}\"")
    } else {
        title.to_owned()
    }
}

/// The words of an axis line after its name: title, then each setting that is set.
fn axis_words(axis: &Axis) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    if let Some(title) = axis.title.as_deref().filter(|t| !t.is_empty()) {
        words.push(axis_title_text(title));
    }
    if let Some(min) = axis.min {
        words.push(format!("min {min}"));
    }
    if let Some(max) = axis.max {
        words.push(format!("max {max}"));
    }
    if axis.log {
        words.push("log".into());
    }
    if let Some(format) = &axis.format {
        words.push(format!("format {format}"));
    }
    if let Some(from) = axis.from {
        words.push(format!("from {from}"));
    }
    if let Some(to) = axis.to {
        words.push(format!("to {to}"));
    }
    if let Some(step) = axis.step {
        words.push(format!("step {step}"));
    }
    (!words.is_empty()).then(|| words.join(" "))
}

fn style_words(style: &SeriesStyle) -> String {
    let name = if style.name.contains(char::is_whitespace) || style.name.starts_with(['"', '#']) {
        format!("\"{}\"", style.name)
    } else {
        style.name.clone()
    };
    let mut text = format!("series {name}");
    if let Some(colour) = &style.colour {
        text.push(' ');
        text.push_str(colour);
    }
    if let Some(fill) = style.fill {
        text.push(' ');
        text.push_str(fill.name());
    }
    if let Some(trace) = &style.trace {
        text.push(' ');
        text.push_str(trace);
    }
    if let Some(dash) = style.dash {
        text.push(' ');
        text.push_str(dash.name());
    }
    if style.right {
        text.push_str(" axis right");
    }
    if style.hidden {
        text.push_str(" hidden");
    }
    text
}

/// Appends a colour, a dash and a label, in that order, when they are set.
fn push_look(text: &mut String, colour: Option<&str>, dash: Option<Dash>, label: Option<&str>) {
    if let Some(colour) = colour {
        text.push(' ');
        text.push_str(colour);
    }
    if let Some(dash) = dash.filter(|d| *d != Dash::Solid) {
        text.push(' ');
        text.push_str(dash.name());
    }
    if let Some(label) = label {
        text.push(' ');
        text.push_str(label);
    }
}

/// CSV text for rows of cells, quoting where a cell needs it. Used to write a grid back as a data block.
pub fn csv_rows(rows: &[Vec<String>]) -> String {
    rows.iter()
        .map(|row| {
            row.iter()
                .map(|c| csv_cell(c))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn csv_cell(cell: &str) -> String {
    if cell.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_owned()
    }
}

/// One CSV cell as a number: empty is a gap, anything else must be a number.
fn parse_cell(cell: &str, line: usize, column: &str) -> Result<Option<f64>, String> {
    let cell = cell.trim();
    if cell.is_empty() {
        return Ok(None);
    }
    match cell.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(Some(v)),
        _ => Err(format!(
            "line {line}: {column} has {cell:?}, which is not a number"
        )),
    }
}

/// The CSV rows of a data block with the line each one starts on. Blank lines are skipped. Rows are
/// not counted here: `read_rows` refuses too many, so a block is never cut short without an error.
fn read_csv(text: &str, first_line: usize) -> Result<Vec<(usize, Vec<String>)>, String> {
    let rows = crate::import::table::delimited_all(text, ',')?;
    let mut out = Vec::new();
    for (index, row) in rows.into_iter().enumerate() {
        if row.len() == 1 && row[0].trim().is_empty() {
            continue;
        }
        out.push((first_line + index, row));
    }
    Ok(out)
}

/// Reads a chart's source. Errors name the line they are on.
pub fn parse(text: &str) -> Result<Chart, String> {
    if text.chars().count() > MAX_CHARS {
        return Err(format!("the chart is longer than {MAX_CHARS} characters"));
    }
    let lines: Vec<&str> = text.lines().collect();
    let data_at = lines.iter().position(|l| l.trim() == "data");
    let head = &lines[..data_at.unwrap_or(lines.len())];
    let mut chart: Option<Chart> = None;
    for (i, line) in head.iter().enumerate() {
        let number = i + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let at = |message: String| format!("line {number}: {message}");
        match chart.as_mut() {
            None => chart = Some(start(trimmed).map_err(at)?),
            Some(model) => header_line(model, trimmed, number).map_err(at)?,
        }
    }
    let mut chart = chart.ok_or_else(|| {
        "line 1: start with chart bar, line, area, pie, donut, scatter or plot".to_owned()
    })?;
    if let Some(i) = data_at {
        if chart.kind == Kind::Plot {
            return Err(format!(
                "line {}: a plot takes fn and point lines, not a data block",
                i + 1
            ));
        }
        if chart.data_from.is_some() {
            return Err(format!(
                "line {}: give either a data block or data_from, not both",
                i + 1
            ));
        }
        let csv = lines[i + 1..].join("\n");
        let rows = read_csv(&csv, i + 2)?;
        chart
            .read_rows(&rows, true)
            .map_err(|e| with_line(e, i + 1))?;
    } else if chart.data_from.is_none() {
        // A linked chart's columns come from its table, so its series lines are checked when the
        // link is resolved (`linked` parses the source with the table's rows), not here.
        chart.check_styles().map_err(|e| e.to_string())?;
    }
    if chart.kind == Kind::Plot && chart.data_from.is_some() {
        return Err("a plot cannot take data_from".into());
    }
    Ok(chart)
}

/// Adds a line number to a message that has none yet.
fn with_line(message: String, line: usize) -> String {
    if message.starts_with("line ") {
        message
    } else {
        format!("line {line}: {message}")
    }
}

/// Checks a source without keeping it.
pub fn check(text: &str) -> Result<(), String> {
    parse(text).map(|_| ())
}

fn start(line: &str) -> Result<Chart, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.first() != Some(&"chart") {
        return Err("start with chart bar, line, area, pie, donut, scatter or plot".into());
    }
    match words.as_slice() {
        [_, kind] => Kind::parse(kind).map(Chart::new).ok_or_else(|| {
            format!("unknown chart type {kind}; use bar, line, area, pie, donut, scatter or plot")
        }),
        _ => Err("the chart line is chart and one type word, such as chart bar".into()),
    }
}

/// Splits a line into its first word and the rest, trimmed.
fn split_first(text: &str) -> (&str, &str) {
    let text = text.trim();
    match text.find(char::is_whitespace) {
        Some(i) => (&text[..i], text[i..].trim()),
        None => (text, ""),
    }
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// A text value that goes on one source line. A line break or control character would write extra
/// lines, so it is refused, and the error names the key it was given for. Tabs are kept.
pub(crate) fn one_line<'a>(key: &str, value: &'a str) -> Result<&'a str, String> {
    if value.chars().any(|c| c.is_control() && c != '\t') {
        Err(format!(
            "{key} cannot contain a line break or control character"
        ))
    } else {
        Ok(value)
    }
}

/// `one_line` for an optional value.
fn one_line_opt(key: &str, value: Option<String>) -> Result<Option<String>, String> {
    if let Some(text) = &value {
        one_line(key, text)?;
    }
    Ok(value)
}

/// Applies one header line to a chart. Used by the parser and by `chart_edit set_option`.
pub(crate) fn header_line(chart: &mut Chart, text: &str, line: usize) -> Result<(), String> {
    let (word, rest) = split_first(text);
    one_line(word, text)?;
    let words: Vec<&str> = rest.split_whitespace().collect();
    match word {
        "title" => chart.title = non_empty(rest),
        "subtitle" => chart.subtitle = non_empty(rest),
        "x" => chart.x = axis(rest)?,
        "y" => chart.y = axis(rest)?,
        "y2" => chart.y2 = axis(rest)?,
        "stack" => {
            chart.stack = match words.as_slice() {
                [] => Stack::Stacked,
                ["100"] => Stack::Percent,
                _ => return Err("stack takes nothing, or 100 for a percent stack".into()),
            }
        }
        "horizontal" => chart.horizontal = no_words(&words, word)?,
        "legend" => {
            chart.legend = match one(&words, word)? {
                "top" => Legend::Top,
                "right" => Legend::Right,
                "bottom" => Legend::Bottom,
                "none" => Legend::Off,
                other => {
                    return Err(format!(
                        "legend takes top, right, bottom or none, not {other}"
                    ));
                }
            }
        }
        "labels" => {
            chart.labels = match one(&words, word)? {
                "values" => Labels::Values,
                "percent" => Labels::Percent,
                "none" => Labels::Off,
                other => return Err(format!("labels takes values, percent or none, not {other}")),
            }
        }
        "palette" => {
            if words.is_empty() {
                return Err("palette needs one or more colours, such as #1971c2".into());
            }
            for w in &words {
                colour(w)?;
            }
            chart.palette = words.iter().map(|w| (*w).to_owned()).collect();
        }
        "grid" => chart.grid = no_words(&words, word)?,
        "smooth" => chart.smooth = no_words(&words, word)?,
        "markers" => chart.markers = no_words(&words, word)?,
        "donut" => {
            let hole = number(rest, "donut")?;
            if !(0.0..=0.9).contains(&hole) {
                return Err("donut takes a hole between 0 and 0.9".into());
            }
            chart.hole = hole as f32;
        }
        "replay" => {
            let mode = one(&words, word)?;
            if !matches!(mode, "grow" | "pen" | "none") {
                return Err(format!("replay takes grow, pen or none, not {mode}"));
            }
            chart.replay = Some(mode.to_owned());
        }
        "look" => {
            chart.look = Some(match one(&words, word)? {
                "clean" => Look::Clean,
                "hand" => Look::Hand,
                other => return Err(format!("look takes clean or hand, not {other}")),
            })
        }
        "data_from" => {
            let id = one(&words, word)?;
            if chart.has_data {
                return Err("give either a data block or data_from, not both".into());
            }
            chart.data_from = Some(id.to_owned());
        }
        "series" => series(chart, rest, line)?,
        "fn" => function(chart, rest)?,
        "point" => point(chart, rest)?,
        "chart" => return Err("a chart has one chart line, at its top".into()),
        other => {
            return Err(format!(
                "unknown word {other}; header words are title, subtitle, x, y, y2, stack, horizontal, legend, labels, palette, grid, smooth, markers, donut, replay, look, data_from, series, fn and point"
            ));
        }
    }
    Ok(())
}

fn no_words(words: &[&str], word: &str) -> Result<bool, String> {
    if words.is_empty() {
        Ok(true)
    } else {
        Err(format!("{word} takes no words"))
    }
}

fn one<'a>(words: &[&'a str], word: &str) -> Result<&'a str, String> {
    match words {
        [only] => Ok(only),
        _ => Err(format!("{word} takes one word")),
    }
}

fn colour(word: &str) -> Result<String, String> {
    if valid_color(word) {
        Ok(word.to_owned())
    } else {
        Err(format!("{word} is not a colour; use #rrggbb"))
    }
}

fn number(text: &str, what: &str) -> Result<f64, String> {
    if text.trim().is_empty() {
        return Err(format!("{what} needs a number"));
    }
    expr::constant(text.trim()).map_err(|e| format!("{what}: {e}"))
}

/// An axis line: a title, then the settings (min, max, log, format, from, to, step).
fn axis(rest: &str) -> Result<Axis, String> {
    let (title, tail) = axis_title(rest)?;
    let words: Vec<&str> = tail.split_whitespace().collect();
    let mut axis = Axis {
        title,
        ..Axis::default()
    };
    if let Some(first) = words.first().filter(|w| !AXIS_WORDS.contains(*w)) {
        return Err(format!(
            "{first} is not an axis setting; use min, max, log, format, from, to or step. Quote a title that has one of those words in it"
        ));
    }
    let mut i = 0;
    while i < words.len() {
        let key = words[i];
        i += 1;
        let start = i;
        while i < words.len() && !AXIS_WORDS.contains(&words[i]) {
            i += 1;
        }
        let value = words[start..i].join(" ");
        match key {
            "log" => {
                if !value.is_empty() {
                    return Err("log takes no value".into());
                }
                axis.log = true;
            }
            "min" => axis.min = Some(number(&value, key)?),
            "max" => axis.max = Some(number(&value, key)?),
            "from" => axis.from = Some(number(&value, key)?),
            "to" => axis.to = Some(number(&value, key)?),
            "step" => {
                let step = number(&value, key)?;
                if step <= 0.0 {
                    return Err("step must be more than 0".into());
                }
                axis.step = Some(step);
            }
            _ => {
                if value.is_empty() || value.contains(' ') {
                    return Err("format takes one word, such as 0.0 or #,##0".into());
                }
                axis.format = Some(value);
            }
        }
    }
    if let (Some(a), Some(b)) = (axis.min, axis.max)
        && a >= b
    {
        return Err("min must be less than max".into());
    }
    if let (Some(a), Some(b)) = (axis.from, axis.to)
        && a >= b
    {
        return Err("from must be less than to".into());
    }
    Ok(axis)
}

/// The title at the start of an axis line, and the text after it. A quoted title runs to its closing
/// quote. A bare title runs up to the first setting word.
fn axis_title(rest: &str) -> Result<(Option<String>, &str), String> {
    let text = rest.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        let end = quoted
            .find('"')
            .ok_or_else(|| "the axis title has no closing quote".to_owned())?;
        return Ok((checked_title(&quoted[..end])?, &quoted[end + 1..]));
    }
    let mut words = Vec::new();
    let mut tail = text;
    loop {
        let (word, after) = split_first(tail);
        if word.is_empty() || AXIS_WORDS.contains(&word) {
            break;
        }
        words.push(word);
        tail = after;
    }
    Ok((checked_title(&words.join(" "))?, tail))
}

/// An axis title, or none when it is empty. A title cannot hold a double quote, since the quotes
/// are how a title is written.
fn checked_title(title: &str) -> Result<Option<String>, String> {
    if title.contains('"') {
        return Err("an axis title cannot contain a double quote".into());
    }
    Ok((!title.trim().is_empty()).then(|| title.to_owned()))
}

/// A `series` line: the column's name (in quotes when it has spaces), then its options.
fn series(chart: &mut Chart, rest: &str, line: usize) -> Result<(), String> {
    let (name, tail) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let end = quoted
                .find('"')
                .ok_or_else(|| "the series name has no closing quote".to_owned())?;
            (quoted[..end].to_owned(), &quoted[end + 1..])
        }
        None => {
            let (word, tail) = split_first(rest);
            (word.to_owned(), tail)
        }
    };
    if name.is_empty() {
        return Err("series needs the name of a column".into());
    }
    let mut style = SeriesStyle {
        name: name.clone(),
        line,
        ..SeriesStyle::default()
    };
    let words: Vec<&str> = tail.split_whitespace().collect();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        if w.starts_with('#') {
            style.colour = Some(colour(w)?);
        } else if let Some(fill) = FillStyle::parse(w).filter(|_| w != "none") {
            style.fill = Some(fill);
        } else if matches!(w, "line" | "bar" | "area") {
            style.trace = Some(w.to_owned());
        } else if let Some(dash) = Dash::parse(w).filter(|d| *d != Dash::Solid) {
            style.dash = Some(dash);
        } else if w == "axis" {
            style.right = match words.get(i + 1).copied() {
                Some("right") => true,
                Some("left") => false,
                _ => return Err("axis takes right or left".into()),
            };
            i += 1;
        } else if w == "hidden" {
            style.hidden = true;
        } else {
            return Err(format!("unknown series option {w}"));
        }
        i += 1;
    }
    match chart.styles.iter_mut().find(|s| s.name == name) {
        Some(existing) => *existing = style,
        None => chart.styles.push(style),
    }
    Ok(())
}

/// A `fn` line: the expression, then an optional colour, dash and label.
fn function(chart: &mut Chart, rest: &str) -> Result<(), String> {
    if chart.kind != Kind::Plot {
        return Err("fn only applies to plot charts".into());
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    let stop = words
        .iter()
        .position(|w| w.starts_with('#') || Dash::parse(w).is_some())
        .unwrap_or(words.len());
    let source = words[..stop].join(" ");
    if source.is_empty() {
        return Err("fn needs an expression, such as fn sin(x)".into());
    }
    let expr = expr::parse(&source)?;
    let mut f = Function {
        source,
        expr,
        colour: None,
        dash: None,
        label: None,
    };
    let mut label = Vec::new();
    for w in &words[stop..] {
        if w.starts_with('#') {
            f.colour = Some(colour(w)?);
        } else if let Some(dash) = Dash::parse(w) {
            f.dash = Some(dash);
        } else {
            label.push(*w);
        }
    }
    if !label.is_empty() {
        f.label = Some(label.join(" "));
    }
    if chart.functions.len() >= MAX_FUNCTIONS {
        return Err(format!("more than {MAX_FUNCTIONS} functions"));
    }
    chart.functions.push(f);
    Ok(())
}

/// A `point` line: x and y, then an optional colour and label.
fn point(chart: &mut Chart, rest: &str) -> Result<(), String> {
    if chart.kind != Kind::Plot {
        return Err("point only applies to plot charts".into());
    }
    let words: Vec<&str> = rest.split_whitespace().collect();
    if words.len() < 2 {
        return Err("point needs an x and a y, such as point 0 0 Origin".into());
    }
    let x = number(words[0], "point x")?;
    let y = number(words[1], "point y")?;
    let mut spot = Spot {
        x,
        y,
        colour: None,
        label: None,
    };
    let mut label = Vec::new();
    for w in &words[2..] {
        if w.starts_with('#') {
            spot.colour = Some(colour(w)?);
        } else {
            label.push(*w);
        }
    }
    if !label.is_empty() {
        spot.label = Some(label.join(" "));
    }
    if chart.points.len() >= MAX_POINTS {
        return Err(format!("more than {MAX_POINTS} points"));
    }
    chart.points.push(spot);
    Ok(())
}

/// The id a data point has, from its text: spaces and slashes become hyphens. Empty text is `item`.
pub fn slug(text: &str) -> String {
    let joined = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .replace(['/', '#'], "-");
    if joined.is_empty() {
        "item".into()
    } else {
        joined
    }
}

fn source(e: &Element) -> &str {
    e.chart.as_ref().map_or("", |c| c.text.as_str())
}

/// The chart with a linked table's rows written in as its data block. `Ok(None)` when the chart has no
/// link, or its own source does not parse (`expand` reports that). An error says why the link does not
/// resolve: the table is missing or not an ordinary table, it is an ERD table, or one of its rows does
/// not read (named by its row number).
pub fn linked<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
) -> Result<Option<Element>, String> {
    let text = source(e);
    let Ok(chart) = parse(text) else {
        return Ok(None);
    };
    let Some(id) = chart.data_from.as_deref() else {
        return Ok(None);
    };
    let table = find(id).and_then(|t| t.table.as_ref()).ok_or_else(|| {
        format!("the chart is linked to table {id}, which is not an ordinary table in this drawing")
    })?;
    if !table.row_ids.is_empty() {
        return Err(format!(
            "the chart is linked to table {id}, which is an ERD table; charts read ordinary tables"
        ));
    }
    let out = with_table_rows(text, &table.rows);
    parse(&out).map_err(|message| linked_error(id, &out, message))?;
    let mut resolved = e.clone();
    if let Some(data) = resolved.chart.as_mut() {
        data.text = out;
    }
    Ok(Some(resolved))
}

/// The chart source with its `data_from` line dropped and the table's rows written as a data block.
fn with_table_rows(text: &str, rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for line in text.lines().filter(|l| !l.trim().starts_with("data_from")) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("data\n");
    for row in rows {
        let cells: Vec<String> = row.iter().map(|c| csv_cell(c)).collect();
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

/// A parse error in a linked table's rows, with the line numbers of the generated source turned into
/// the table's row numbers (row 1 is the header). A message without a row names the table.
fn linked_error(id: &str, out: &str, message: String) -> String {
    let data_line = out
        .lines()
        .position(|l| l.trim() == "data")
        .map_or(0, |i| i + 1);
    let located = message
        .strip_prefix("line ")
        .and_then(|rest| rest.split_once(": "))
        .and_then(|(number, rest)| Some((number.parse::<usize>().ok()?, rest)));
    match located {
        Some((line, rest)) if line > data_line => {
            format!("linked table {id}, row {}: {rest}", line - data_line)
        }
        Some((_, rest)) => format!("linked table {id}: {rest}"),
        None => format!("linked table {id}: {message}"),
    }
}

/// The ordinary elements of a chart, with its link resolved against the drawing first. A link that
/// does not resolve draws an error card that says why.
#[allow(dead_code)]
pub fn expand_linked<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
    reveal: Option<f32>,
) -> Vec<Element> {
    match linked(e, find) {
        Ok(Some(resolved)) => expand(&resolved, reveal),
        Ok(None) => expand(e, reveal),
        Err(message) => draw::error_card(e, &message),
    }
}

/// `expand_pen_order`, with the chart's link resolved against the drawing first, as `expand_linked` does.
pub fn expand_linked_pen_order<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
) -> Vec<Element> {
    match linked(e, find) {
        Ok(Some(resolved)) => expand_pen_order(&resolved),
        Ok(None) => expand_pen_order(e),
        Err(message) => draw::error_card(e, &message),
    }
}

/// The ordinary elements a chart is drawn as. `reveal` (0 to 1) draws the replay's state, each part as far
/// as the replay has got with it; None draws the whole chart. A source that does not parse draws an error card, as a timeline does.
pub fn expand(e: &Element, reveal: Option<f32>) -> Vec<Element> {
    match parse(source(e)) {
        Ok(chart) if chart.data_from.is_some() => {
            let id = chart.data_from.unwrap_or_default();
            draw::error_card(
                e,
                &format!("the chart is linked to table {id}, which is not in this drawing"),
            )
        }
        Ok(chart) => {
            let plan = layout::plan(&chart, e.w, e.h);
            draw::children(e, &chart, &plan, reveal)
        }
        Err(message) => draw::error_card(e, &message),
    }
}

/// The ordinary elements a chart is drawn as, in the order `pen` replay traces them: axes first, its
/// data as `grow`'s own clock reaches each part, and its titles and legend last. Used only for that
/// replay; everywhere else (rendering, export, `get_state`) keeps `expand`'s own order.
pub fn expand_pen_order(e: &Element) -> Vec<Element> {
    match parse(source(e)) {
        Ok(chart) if chart.data_from.is_some() => {
            let id = chart.data_from.unwrap_or_default();
            draw::error_card(
                e,
                &format!("the chart is linked to table {id}, which is not in this drawing"),
            )
        }
        Ok(chart) => {
            let plan = layout::plan(&chart, e.w, e.h);
            draw::children_in_pen_order(e, &chart, &plan)
        }
        Err(message) => draw::error_card(e, &message),
    }
}

/// The error card a chart draws when its link to a table does not resolve.
pub fn error_parts(e: &Element, message: &str) -> Vec<Element> {
    draw::error_card(e, message)
}

/// One data point of a chart element, where it is now, in world coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkSpot {
    pub id: String,
    pub point: [f32; 2],
    pub shown: bool,
}

/// Every data point of a chart element, in world coordinates. A linked chart without its table has none.
pub fn marks(e: &Element) -> Vec<MarkSpot> {
    let Ok(chart) = parse(source(e)) else {
        return Vec::new();
    };
    if chart.data_from.is_some() {
        return Vec::new();
    }
    layout::plan(&chart, e.w, e.h)
        .datums
        .into_iter()
        .map(|d| MarkSpot {
            id: d.id,
            point: [e.x + d.point[0], e.y + d.point[1]],
            shown: true,
        })
        .collect()
}

/// The data points a source shows, for a box of `w` by `h`. A source that does not parse has none.
pub fn datum_ids(text: &str, w: f32, h: f32) -> BTreeSet<String> {
    match parse(text) {
        Ok(chart) if chart.data_from.is_none() => layout::plan(&chart, w, h)
            .datums
            .into_iter()
            .map(|d| d.id)
            .collect(),
        _ => BTreeSet::new(),
    }
}

/// Where a data point is, in world coordinates, when it is shown.
pub fn mark_point(e: &Element, id: &str) -> Option<[f32; 2]> {
    marks(e)
        .into_iter()
        .find(|m| m.id == id && m.shown)
        .map(|m| m.point)
}

/// The data point under the pointer: its id, for callouts and the hover label, and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub id: String,
    pub value: String,
}

/// The data point under a world point. Hovering a chart shows it; a linked chart without its table
/// has none.
pub fn hit(e: &Element, world: [f32; 2]) -> Option<Hover> {
    let chart = parse(source(e)).ok()?;
    if chart.data_from.is_some() {
        return None;
    }
    let local = [world[0] - e.x, world[1] - e.y];
    layout::plan(&chart, e.w, e.h)
        .datums
        .into_iter()
        .find(|d| {
            let r = d.rect;
            local[0] >= r[0] - 2.0
                && local[0] <= r[2] + 2.0
                && local[1] >= r[1] - 2.0
                && local[1] <= r[3] + 2.0
        })
        .map(|d| Hover {
            id: d.id,
            value: d.value,
        })
}

/// The data points of a chart as they are drawn: a chart linked to a table reads the table's rows first. A
/// link that does not resolve has none.
pub fn shown_marks<'a>(e: &Element, find: &dyn Fn(&str) -> Option<&'a Element>) -> Vec<MarkSpot> {
    match linked(e, find) {
        Ok(Some(resolved)) => marks(&resolved),
        Ok(None) => marks(e),
        Err(_) => Vec::new(),
    }
}

/// The ids of the data points a chart shows now, reading a linked table first. A chart whose link
/// does not resolve shows none, the same as `shown_marks`.
pub fn shown_datum_ids<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
) -> BTreeSet<String> {
    shown_marks(e, find).into_iter().map(|m| m.id).collect()
}

/// Where a data point is, in world coordinates, as the chart is drawn (its link resolved first). A chart's
/// marks never move during a replay, so this is the final place of the point.
pub fn shown_mark_point<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
    id: &str,
) -> Option<[f32; 2]> {
    shown_marks(e, find)
        .into_iter()
        .find(|m| m.id == id && m.shown)
        .map(|m| m.point)
}

/// The id of the data point nearest a world point, if it is within `within` world units.
pub fn nearest_mark<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
    world: [f32; 2],
    within: f32,
) -> Option<String> {
    shown_marks(e, find)
        .into_iter()
        .map(|m| ((m.point[0] - world[0]).hypot(m.point[1] - world[1]), m.id))
        .filter(|(distance, _)| *distance <= within)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// How a chart replays. `Grow` draws its axes, then its data growing out of them, then its labels.
/// `Pen` draws each ordinary element it expands to, in turn. `Whole` pops it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    Grow,
    Pen,
    Whole,
}

/// The look a chart is drawn with: its `look` word, or else the element's hand. An element with no hand,
/// or a clean one, is drawn clean; any other hand is drawn by the ink engine.
pub(super) fn effective_look(e: &Element, chart: &Chart) -> Look {
    chart.look.unwrap_or(match e.hand {
        None | Some(Hand::Clean) => Look::Clean,
        Some(_) => Look::Hand,
    })
}

/// The replay a chart's source asks for: its `replay` word, or else its look (a clean chart grows, a
/// hand-drawn one is drawn with the pen). None when the source does not parse.
pub fn replay_mode(e: &Element) -> Option<Replay> {
    let chart = parse(source(e)).ok()?;
    Some(match chart.replay.as_deref() {
        Some("pen") => Replay::Pen,
        Some("none") => Replay::Whole,
        Some(_) => Replay::Grow,
        None => match effective_look(e, &chart) {
            Look::Clean => Replay::Grow,
            Look::Hand => Replay::Pen,
        },
    })
}

/// A chart's replay as it grows: how many seconds it takes, and the stretches the pen travels over it in
/// turn. The stretches are in element coordinates and cover the replay from its first second to its last.
#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    pub seconds: f32,
    pub stretches: Vec<Stretch>,
}

/// The growing replay of a chart, with its table's rows resolved first. None when the source does not
/// parse or its link does not resolve, in which case the chart is shown whole.
pub fn timing<'a>(e: &Element, find: &dyn Fn(&str) -> Option<&'a Element>) -> Option<Timing> {
    let resolved = linked(e, find).ok()?;
    let shown = resolved.as_ref().unwrap_or(e);
    let chart = parse(source(shown)).ok()?;
    if chart.data_from.is_some() {
        return None;
    }
    let plan = layout::plan(&chart, shown.w, shown.h);
    Some(Timing {
        seconds: plan.seconds(),
        stretches: reveal::stretches(&plan),
    })
}

/// The data point under `world`, with a linked table's rows resolved first, as `marks_linked` does.
pub fn hit_linked<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
    world: [f32; 2],
) -> Option<Hover> {
    let resolved = linked(e, find).ok().flatten();
    hit(resolved.as_ref().unwrap_or(e), world)
}

/// The height of the band at the top of a chart where its title is. A double-click there edits it.
const TITLE_BAND: f32 = 48.0;

/// Whether a world point is over a chart's title band.
pub fn in_title_band(e: &Element, world: [f32; 2]) -> bool {
    let local_y = world[1] - e.y;
    (0.0..=TITLE_BAND.min(e.h * 0.2)).contains(&local_y) && world[0] >= e.x && world[0] <= e.x + e.w
}

/// The height of a chart's title band, clamped to its own box: the inline title editor's height.
pub fn title_band_height(e: &Element) -> f32 {
    TITLE_BAND.min(e.h * 0.2)
}

/// The series a legend entry under a world point names: None outside every entry, or on a chart
/// whose legend does not list series (a pie or a plot). A linked chart without its table has none.
pub fn legend_hit(e: &Element, world: [f32; 2]) -> Option<String> {
    let chart = parse(source(e)).ok()?;
    if chart.data_from.is_some() {
        return None;
    }
    let local = [world[0] - e.x, world[1] - e.y];
    layout::legend_hit(&chart, e.w, e.h, local)
}

/// `legend_hit`, with a linked chart's table rows resolved first.
pub fn legend_hit_linked<'a>(
    e: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
    world: [f32; 2],
) -> Option<String> {
    let resolved = linked(e, find).ok().flatten();
    legend_hit(resolved.as_ref().unwrap_or(e), world)
}

/// Which axis's title a world point lands on, and its box in world coordinates: `"x_title"` or
/// `"y_title"` (`chart_source`'s option keys). None off both axes, or on a chart that fails to
/// parse.
pub fn axis_title_hit(e: &Element, world: [f32; 2]) -> Option<(&'static str, [f32; 4])> {
    let chart = parse(source(e)).ok()?;
    let local = [world[0] - e.x, world[1] - e.y];
    let (key, rect) = layout::axis_title_hit(&chart, e.w, e.h, local)?;
    Some((
        key,
        [rect[0] + e.x, rect[1] + e.y, rect[2] + e.x, rect[3] + e.y],
    ))
}

/// Most data point ids a chart summary lists. `datum_count` gives the full number.
const MAX_LISTED_DATUMS: usize = 200;

/// A summary of a parsed chart for `get_state`: the type, categories, series, axes and data points.
/// Its `datums` are the first ids only; `datum_count` and `datums_truncated` say whether there are more.
pub fn summary(chart: &Chart, e: &Element) -> Value {
    let series: Vec<Value> = chart
        .series
        .iter()
        .take(MAX_SERIES)
        .map(|s| {
            let values: Vec<f64> = s.values.iter().flatten().copied().collect();
            let min = values.iter().copied().fold(f64::INFINITY, f64::min);
            let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            json!({
                "name": s.name,
                "min": if values.is_empty() { Value::Null } else { json!(min) },
                "max": if values.is_empty() { Value::Null } else { json!(max) },
                "values": s.values.iter().take(20).collect::<Vec<_>>(),
            })
        })
        .collect();
    let axis = |a: &Axis| json!({"title": a.title, "min": a.min, "max": a.max, "log": a.log, "from": a.from, "to": a.to, "step": a.step});
    let ids = datum_ids(source(e), e.w, e.h);
    let count = ids.len();
    json!({
        "type": chart.kind.name(),
        "title": chart.title,
        "categories": chart.categories.iter().take(50).collect::<Vec<_>>(),
        "series": series,
        "axes": {"x": axis(&chart.x), "y": axis(&chart.y)},
        "functions": chart.functions.iter().map(|f| f.source.clone()).collect::<Vec<_>>(),
        "points": chart.points.len(),
        "data_from": chart.data_from,
        "datum_count": count,
        "datums": ids.into_iter().take(MAX_LISTED_DATUMS).collect::<Vec<_>>(),
        "datums_truncated": count > MAX_LISTED_DATUMS,
    })
}

/// A chart argument as source text: a JSON object, or the same object encoded as a string, which
/// MCP clients often send. Source text never starts with `{`, so the two cannot be confused.
pub fn from_value(value: &Value) -> Result<String, String> {
    match value {
        Value::Object(_) => from_json(value),
        Value::String(text) if text.trim_start().starts_with('{') => {
            let parsed: Value =
                serde_json::from_str(text).map_err(|e| format!("chart is not valid JSON: {e}"))?;
            from_json(&parsed)
        }
        Value::String(text) => Ok(text.clone()),
        _ => Err("give chart as source text, or as a JSON object with a type".to_owned()),
    }
}

/// A chart from the JSON form `place` takes, as source text. Settings reuse the header words, so
/// the same checks apply. Errors name the key they are about.
pub fn from_json(value: &Value) -> Result<String, String> {
    let object = value.as_object().ok_or("chart must be a JSON object")?;
    let word = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or("chart needs a type: bar, line, area, pie, donut, scatter or plot")?;
    let kind = Kind::parse(word).ok_or_else(|| format!("unknown chart type {word}"))?;
    let mut chart = Chart::new(kind);
    let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_owned);
    let flag = |key: &str| object.get(key).and_then(Value::as_bool).unwrap_or(false);
    chart.title = one_line_opt("title", text("title"))?;
    chart.subtitle = one_line_opt("subtitle", text("subtitle"))?;
    chart.x = json_axis(object.get("x"), "x")?;
    chart.y = json_axis(object.get("y"), "y")?;
    chart.y2 = json_axis(object.get("y2"), "y2")?;
    chart.stack = match object.get("stack") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Stack::Off,
        Some(Value::Bool(true)) => Stack::Stacked,
        Some(Value::String(s)) if s == "stacked" => Stack::Stacked,
        Some(Value::String(s)) if s == "100" || s == "percent" => Stack::Percent,
        Some(Value::Number(n)) if n.as_f64() == Some(100.0) => Stack::Percent,
        Some(_) => return Err("stack takes true, \"stacked\" or \"100\"".into()),
    };
    chart.horizontal = flag("horizontal");
    chart.grid = flag("grid");
    chart.smooth = flag("smooth");
    chart.markers = flag("markers");
    for key in ["legend", "labels", "look", "replay"] {
        if let Some(word) = text(key) {
            header_line(&mut chart, &format!("{key} {word}"), 0)?;
        }
    }
    match object.get("donut") {
        None | Some(Value::Null) => {}
        Some(value) => {
            let hole = value.as_f64().ok_or("donut takes a number, such as 0.5")?;
            header_line(&mut chart, &format!("donut {hole}"), 0)?;
        }
    }
    if let Some(colours) = object.get("palette").and_then(Value::as_array) {
        let words: Vec<&str> = colours.iter().filter_map(Value::as_str).collect();
        header_line(&mut chart, &format!("palette {}", words.join(" ")), 0)?;
    }
    if let Some(id) = text("data_from") {
        one_line("data_from", &id)?;
        chart.data_from = Some(id);
    }
    if kind == Kind::Plot {
        for f in json_list(object.get("functions"))? {
            let expr = f
                .get("expr")
                .and_then(Value::as_str)
                .ok_or("each function needs an expr")?;
            let line = format!(
                "fn {expr}{}",
                json_look(&f, "fn", &["colour", "dash", "label"])?
            );
            header_line(&mut chart, &line, 0)?;
        }
        for p in json_list(object.get("points"))? {
            let x = p
                .get("x")
                .and_then(Value::as_f64)
                .ok_or("each point needs an x")?;
            let y = p
                .get("y")
                .and_then(Value::as_f64)
                .ok_or("each point needs a y")?;
            let line = format!(
                "point {x} {y}{}",
                json_look(&p, "point", &["colour", "label"])?
            );
            header_line(&mut chart, &line, 0)?;
        }
    } else {
        let categories = json_list(object.get("categories"))?;
        let series = json_list(object.get("series"))?;
        if chart.data_from.is_some() && (!categories.is_empty() || !series.is_empty()) {
            return Err(
                "data_from cannot be combined with categories or series; give either data_from, or categories and series"
                    .into(),
            );
        }
        if !categories.is_empty() || !series.is_empty() || chart.data_from.is_none() {
            chart.has_data = true;
            chart.categories = categories.iter().map(json_label).collect();
            if kind == Kind::Scatter {
                chart.xs = chart
                    .categories
                    .iter()
                    .map(|c| c.parse::<f64>().ok())
                    .collect();
            }
        }
        for s in series {
            let name = s
                .get("name")
                .and_then(Value::as_str)
                .ok_or("each series needs a name")?;
            one_line("series name", name)?;
            if name.contains('"') {
                return Err("series name cannot contain a double quote".into());
            }
            let raw = json_list(s.get("values").or(Some(&Value::Null)))?;
            if !raw.is_empty() && chart.categories.is_empty() {
                return Err(format!(
                    "series {name} has values, but the chart has no categories"
                ));
            }
            if raw.len() > chart.categories.len() {
                return Err(format!(
                    "series {name} has {} values, but there are {} categories",
                    raw.len(),
                    chart.categories.len()
                ));
            }
            let values =
                raw.iter()
                    .map(|v| match v {
                        Value::Null => Ok(None),
                        other => other.as_f64().map(Some).ok_or_else(|| {
                            format!("series {name} has {other}, which is not a number")
                        }),
                    })
                    .collect::<Result<Vec<Option<f64>>, String>>()?;
            chart.series.push(Series {
                name: name.to_owned(),
                values: pad(values, chart.categories.len()),
            });
            let options = json_look(&s, "series", &["colour", "dash"])?;
            let fill = match s.get("fill") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(word)) => {
                    let style = FillStyle::parse(word)
                        .filter(|_| word != "none")
                        .ok_or_else(|| {
                            format!("series fill takes solid, hatch or marker, not {word}")
                        })?;
                    format!(" {}", style.name())
                }
                Some(_) => return Err("series fill must be text".into()),
            };
            let trace = match s.get("trace") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(word)) if matches!(word.as_str(), "line" | "bar" | "area") => {
                    format!(" {word}")
                }
                Some(Value::String(word)) => {
                    return Err(format!("series trace takes line, bar or area, not {word}"));
                }
                Some(_) => return Err("series trace must be text".into()),
            };
            let axis = match s.get("axis") {
                None | Some(Value::Null) => "",
                Some(Value::String(word)) if word == "right" => " axis right",
                Some(Value::String(word)) if word == "left" => "",
                Some(Value::String(word)) => {
                    return Err(format!("series axis takes right or left, not {word}"));
                }
                Some(_) => return Err("series axis must be text".into()),
            };
            let hidden = if s.get("hidden").and_then(Value::as_bool) == Some(true) {
                " hidden"
            } else {
                ""
            };
            let extra = format!("{options}{fill}{trace}{axis}{hidden}");
            if !extra.is_empty() {
                header_line(&mut chart, &format!("series \"{name}\"{extra}"), 0)?;
            }
        }
    }
    let source = chart.to_source();
    parse(&source).map(|_| source)
}

/// The values of a JSON array (an empty list when the key is absent).
fn json_list(value: Option<&Value>) -> Result<Vec<Value>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items.clone()),
        Some(_) => Err("expected a list".into()),
    }
}

/// A category label: text as it is, a number as it reads.
fn json_label(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_owned(),
        other => other.to_string(),
    }
}

fn pad(mut values: Vec<Option<f64>>, len: usize) -> Vec<Option<f64>> {
    values.resize(len, None);
    values
}

/// The look of a function, point or series, as header words: its colour, dash and label, for the
/// keys the line takes. Each value is checked the way the header checks it, so a bad one is named
/// instead of being read as another word. `owner` names the line in errors.
fn json_look(object: &Value, owner: &str, keys: &[&str]) -> Result<String, String> {
    for key in ["colour", "dash", "label"] {
        let given = object.get(key).is_some_and(|v| !v.is_null());
        if given && !keys.contains(&key) {
            return Err(format!("{owner} takes no {key}"));
        }
    }
    let mut words = String::new();
    if let Some(colour_text) = json_text(object, "colour")? {
        words.push(' ');
        words.push_str(&colour(&colour_text)?);
    }
    if let Some(dash_text) = json_text(object, "dash")? {
        let dash = Dash::parse(&dash_text).ok_or_else(|| {
            format!(
                "dash takes one of {}, not {dash_text}",
                Dash::NAMES.join(", ")
            )
        })?;
        if dash != Dash::Solid {
            words.push(' ');
            words.push_str(dash.name());
        }
    }
    if let Some(label) = json_text(object, "label")? {
        let label = label.split_whitespace().collect::<Vec<&str>>().join(" ");
        let reads_as_look =
            |w: &str| w.starts_with('#') || (keys.contains(&"dash") && Dash::parse(w).is_some());
        if label.split_whitespace().any(reads_as_look) {
            return Err(format!(
                "{owner} label {label} has a word the chart reads as a colour or dash"
            ));
        }
        if !label.is_empty() {
            words.push(' ');
            words.push_str(one_line(&format!("{owner} label"), &label)?);
        }
    }
    Ok(words)
}

/// A text key of a JSON object: none when it is absent or null, and an error when it is not text.
fn json_text(object: &Value, key: &str) -> Result<Option<String>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{key} must be text")),
    }
}

/// An axis from its JSON object: title, min, max, log and format.
fn json_axis(value: Option<&Value>, which: &str) -> Result<Axis, String> {
    let Some(object) = value.filter(|v| !v.is_null()) else {
        return Ok(Axis::default());
    };
    let object = object
        .as_object()
        .ok_or_else(|| format!("{which} must be an object"))?;
    let axis = Axis {
        title: object
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned),
        min: object.get("min").and_then(Value::as_f64),
        max: object.get("max").and_then(Value::as_f64),
        log: object.get("log").and_then(Value::as_bool).unwrap_or(false),
        format: object
            .get("format")
            .and_then(Value::as_str)
            .map(str::to_owned),
        from: object.get("from").and_then(Value::as_f64),
        to: object.get("to").and_then(Value::as_f64),
        step: object.get("step").and_then(Value::as_f64),
    };
    one_line_opt(&format!("{which} title"), axis.title.clone())?;
    one_line_opt(&format!("{which} format"), axis.format.clone())?;
    if let (Some(a), Some(b)) = (axis.min, axis.max)
        && a >= b
    {
        return Err(format!("{which}: min must be less than max"));
    }
    if let (Some(a), Some(b)) = (axis.from, axis.to)
        && a >= b
    {
        return Err(format!("{which}: from must be less than to"));
    }
    if axis.step.is_some_and(|s| !s.is_finite() || s <= 0.0) {
        return Err(format!("{which}: step must be more than 0"));
    }
    Ok(axis)
}

#[cfg(test)]
mod tests;

/// The chart as a registered source kind.
pub const KIND: ChartKind = ChartKind;
pub struct ChartKind;

impl SourceKind for ChartKind {
    fn kind(&self) -> &'static str {
        "chart"
    }

    fn title(&self) -> &'static str {
        "Chart"
    }

    fn source<'e>(&self, e: &'e Element) -> Option<&'e str> {
        e.chart.as_ref().map(|c| c.text.as_str())
    }

    fn source_mut<'e>(&self, e: &'e mut Element) -> Option<&'e mut String> {
        e.chart.as_mut().map(|c| &mut c.text)
    }

    fn set_source(&self, e: &mut Element, text: String) -> Result<Vec<String>, SourceError> {
        parse(&text).map_err(SourceError::new)?;
        e.chart.get_or_insert_with(Default::default).text = text;
        Ok(Vec::new())
    }

    fn clear(&self, e: &mut Element) {
        e.chart = None;
    }

    fn reveal(&self, e: &Element) -> Option<f32> {
        e.chart.as_ref().and_then(|c| c.reveal)
    }

    fn with_progress(&self, e: &Element, progress: f32) -> Element {
        let mut e = e.clone();
        if let Some(chart) = e.chart.as_mut() {
            chart.reveal = Some(progress);
        }
        e
    }

    fn uses_own_fill(&self) -> bool {
        false
    }

    fn expand(
        &self,
        e: &Element,
        ctx: &Ctx,
        reveal: Option<f32>,
    ) -> Result<Vec<Element>, SourceError> {
        let chart = parse(source(e)).map_err(SourceError::new)?;
        let Some(id) = chart.data_from.clone() else {
            return Ok(expand(e, reveal));
        };
        if !ctx.has_lookup() {
            return Err(SourceError::new(format!(
                "the chart is linked to table {id}, which is not in this drawing"
            )));
        }
        let find = |name: &str| ctx.lookup(name);
        match linked(e, &find).map_err(SourceError::new)? {
            Some(resolved) => Ok(expand(&resolved, reveal)),
            None => Ok(expand(e, reveal)),
        }
    }

    fn error_parts(&self, e: &Element, err: &SourceError) -> Vec<Element> {
        error_parts(e, &err.full())
    }

    fn resolved(&self, e: &Element, ctx: &Ctx) -> Result<Option<Element>, SourceError> {
        if !ctx.has_lookup() {
            return Ok(None);
        }
        let find = |name: &str| ctx.lookup(name);
        linked(e, &find).map_err(SourceError::new)
    }

    fn needs_index(&self) -> bool {
        true
    }

    fn mark_ids(&self, e: &Element, ctx: &Ctx) -> Vec<String> {
        if ctx.has_lookup() {
            let find = |name: &str| ctx.lookup(name);
            shown_datum_ids(e, &find).into_iter().collect()
        } else {
            datum_ids(source(e), e.w, e.h).into_iter().collect()
        }
    }

    fn mark_point(&self, e: &Element, ctx: &Ctx, id: &str) -> Option<[f32; 2]> {
        if ctx.has_lookup() {
            let find = |name: &str| ctx.lookup(name);
            shown_mark_point(e, &find, id)
        } else {
            mark_point(e, id)
        }
    }

    fn marks(&self, e: &Element, ctx: &Ctx) -> Result<Vec<Mark>, SourceError> {
        let find = |name: &str| ctx.lookup(name);
        linked(e, &find).map_err(SourceError::new)?;
        Ok(shown_marks(e, &find)
            .into_iter()
            .map(|m| Mark {
                id: m.id,
                point: m.point,
                shown: m.shown,
            })
            .collect())
    }

    fn nearest_mark(&self, e: &Element, ctx: &Ctx, at: [f32; 2], within: f32) -> Option<String> {
        let find = |name: &str| ctx.lookup(name);
        nearest_mark(e, &find, at, within)
    }

    fn mark_noun(&self) -> &'static str {
        "data point"
    }

    fn replay_parts(&self, e: &Element, ctx: &Ctx) -> Vec<(Element, f32)> {
        let find = |name: &str| ctx.lookup(name);
        let children = expand_linked_pen_order(e, &find);
        let n = children.len().max(1) as f32;
        children.into_iter().map(|c| (c, 1.0 / n)).collect()
    }

    fn reach(&self, e: &Element) -> [f32; 4] {
        let centre = crate::geometry::centre(e);
        let reach = e.w.abs().hypot(e.h.abs()) / 2.0 + 24.0;
        [
            centre[0] - reach,
            centre[1] - reach,
            centre[0] + reach,
            centre[1] + reach,
        ]
    }

    fn max_chars(&self) -> usize {
        MAX_CHARS
    }
}
