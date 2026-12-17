//! The chart's visible editor: a bar over the selected chart with its type, look and the way into each
//! panel, the editor itself with its Data, Series and Axes panels, and the hover label that names a
//! data point. Each control calls the chart editor in app/chart.rs, which makes one undo step per change.
use super::timeline_panel::field;
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::app::chart::{GridEdit, InlineBox, SWITCH_KINDS, Tab};
use crate::chart::{self, Look};
use rune::tok::type_;
use rune::{Color, El, Key, col, el, row, text, text_input};

const DANGER: &str = "#ae303c";
/// Room the bar takes above the chart's top-left corner, in screen points.
const CLEARANCE: f32 = 52.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
const BAR_WIDTH: f32 = 520.0;
/// Width of one grid cell, in screen points.
const CELL_WIDTH: f32 = 104.0;

fn danger() -> Color {
    rune::color::hex(DANGER).unwrap()
}

fn section_label(p: &Palette, label: &str) -> El {
    small(p, label.to_uppercase())
}

/// The chart type words the switcher shows, with their labels.
fn kind_label(word: &str) -> &'static str {
    match word {
        "bar" => "Bar",
        "line" => "Line",
        "area" => "Area",
        "pie" => "Pie",
        "scatter" => "Scatter",
        _ => "Chart",
    }
}

/// The bar shown above the one selected chart: its type, its look, and the way into each panel.
pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    if s.versions.preview.is_some() {
        return None;
    }
    let chart_el = s.selected_chart()?;
    if chart_el.locked {
        return None;
    }
    let model = chart::parse(&chart_el.chart.as_ref()?.text).ok();
    let current = model.as_ref().map(|c| c.kind.name());
    let look = model.as_ref().and_then(|c| c.look).unwrap_or_default();
    let anchor = s.world_to_screen(chart_el.x, chart_el.y);
    let x = anchor[0].min(w - BAR_WIDTH - 8.0).max(8.0);
    let bottom = s.world_to_screen(chart_el.x, chart_el.y + chart_el.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };
    let mut types = row().key("chart-bar-types").gap(4.0).items_center();
    for kind in SWITCH_KINDS {
        let word = kind.name();
        types = types.child(
            button(p, kind_label(word), current == Some(word))
                .key(format!("chart-type-{word}"))
                .on_press(move |s: &mut AppState| s.chart_set_type(word)),
        );
    }
    let looks = row()
        .gap(4.0)
        .items_center()
        .child(
            button(p, "Clean", look == Look::Clean)
                .key("chart-look-clean")
                .on_press(|s: &mut AppState| s.chart_set_look(Look::Clean)),
        )
        .child(
            button(p, "Hand", look == Look::Hand)
                .key("chart-look-hand")
                .on_press(|s: &mut AppState| s.chart_set_look(Look::Hand)),
        );
    let open = |tab: Tab| -> fn(&mut AppState) {
        match tab {
            Tab::Data => |s: &mut AppState| s.open_chart_edit(Tab::Data),
            Tab::Series => |s: &mut AppState| s.open_chart_edit(Tab::Series),
            Tab::Axes => |s: &mut AppState| s.open_chart_edit(Tab::Axes),
        }
    };
    let panels = row()
        .gap(4.0)
        .items_center()
        .child(
            button(p, "Data", false)
                .key("chart-data")
                .on_press(open(Tab::Data)),
        )
        .child(
            button(p, "Series", false)
                .key("chart-series")
                .on_press(open(Tab::Series)),
        )
        .child(
            button(p, "Axes & labels", false)
                .key("chart-axes")
                .on_press(open(Tab::Axes)),
        )
        .child(
            button(p, "Source", false)
                .key("chart-source")
                .on_press(|s: &mut AppState| s.edit_chart_source()),
        );
    let mut body = col()
        .key("chart-bar-list")
        .padding(6.0)
        .gap(4.0)
        .child(types)
        .child(row().gap(8.0).items_center().child(looks).child(panels));
    // A refused type or look says why here, since the editor may not be open.
    if let Some(error) = &s.chart_edit.error {
        body = body.child(
            text(error.clone())
                .font(type_::LABEL)
                .color(danger())
                .w_full()
                .wrap(),
        );
    } else if let Some(message) = &s.chart_edit.message {
        body = body.child(super::muted_wrap(p, message.clone()));
    }
    Some(panel(p).key("chart-bar").absolute(x, y).child(body))
}

/// The editor, shown while `Modal::Chart` is open.
pub(super) fn editor(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 720.0_f32.min((w - 32.0).max(320.0));
    let height = (h - 100.0).clamp(340.0, 820.0).min((h - 24.0).max(240.0));
    let x = (w - width) / 2.0;
    let y = ((h - height) / 2.0).max(12.0);
    let scrim = el()
        .key("chart-editor-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.28))
        .on_press(|s: &mut AppState| s.close_chart_edit());

    let form = &s.chart_edit;
    let chart_el = s.selected_chart();
    let mut body = col().key("chart-editor-body").gap(9.0).w_full();
    body = body.child(
        row()
            .gap(8.0)
            .items_center()
            .child(title(p, "Edit chart"))
            .child(
                button(p, "Source", false)
                    .key("chart-editor-source")
                    .on_press(|s: &mut AppState| s.edit_chart_source()),
            )
            .child(
                button(p, "Close", false)
                    .key("chart-close")
                    .on_press(|s: &mut AppState| s.close_chart_edit()),
            ),
    );
    body = body.child(tabs(s, p));
    if let Some(message) = &form.message {
        body = body.child(
            text(message.clone())
                .font(p.font_label())
                .color(p.accent)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        );
    }
    if let Some(error) = &form.error {
        body = body.child(
            text(error.clone())
                .font(type_::LABEL)
                .color(danger())
                .w_full()
                .wrap(),
        );
    }
    if let Some(e) = chart_el {
        if let Err(error) = s.chart_model(e) {
            body = body.child(
                text(format!(
                    "The source has an error: {error}. Use Source to fix it."
                ))
                .font(type_::LABEL)
                .color(danger())
                .w_full()
                .wrap(),
            );
        }
        body = body.child(match form.tab {
            Tab::Data => data_panel(s, e, p),
            Tab::Series => series_panel(s, e, p),
            Tab::Axes => axes_panel(s, e, p),
        });
    } else {
        body = body.child(super::muted_wrap(
            p,
            "The selected chart is gone. Close this and select one.",
        ));
    }

    let scroll = col()
        .key("chart-editor-scroll")
        .w_full()
        .max_h((height - 36.0).max(120.0))
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    root.child(scrim).child(
        panel(p)
            .key("chart-editor")
            .absolute(x, y)
            .size(width, height)
            .padding(18.0)
            .child(scroll),
    )
}

/// The three panels as tabs.
fn tabs(s: &AppState, p: &Palette) -> El {
    let current = s.chart_edit.tab;
    row()
        .key("chart-tabs")
        .gap(6.0)
        .items_center()
        .child(
            button(p, "Data", current == Tab::Data)
                .key("chart-tab-data")
                .on_press(|s: &mut AppState| s.chart_show(Tab::Data)),
        )
        .child(
            button(p, "Series", current == Tab::Series)
                .key("chart-tab-series")
                .on_press(|s: &mut AppState| s.chart_show(Tab::Series)),
        )
        .child(
            button(p, "Axes & labels", current == Tab::Axes)
                .key("chart-tab-axes")
                .on_press(|s: &mut AppState| s.chart_show(Tab::Axes)),
        )
}

/// The data grid. A linked chart shows its table's rows, and says so, with a way to unlink.
fn data_panel(s: &AppState, e: &crate::scene::Element, p: &Palette) -> El {
    let mut col_body = col().key("chart-data-panel").gap(6.0).w_full();
    if chart::parse(e.chart.as_ref().map_or("", |c| c.text.as_str()))
        .is_ok_and(|c| c.kind == crate::chart::Kind::Plot)
    {
        return col_body.child(super::muted_wrap(
            p,
            "A plot takes fn and point lines, not a data grid. Edit its source.",
        ));
    }
    let grid = match s.chart_grid(e) {
        Ok(grid) => grid,
        Err(error) => {
            return col_body.child(
                text(error)
                    .font(type_::LABEL)
                    .color(danger())
                    .w_full()
                    .wrap(),
            );
        }
    };
    // A pie or donut only ever draws its first series; the rest are named here, since nothing on
    // the chart itself shows them.
    if let Ok(model) = s.chart_model(e)
        && model.kind.is_pie()
        && model.series.len() > 1
    {
        let used = model.series[0].name.clone();
        let unused = model.series[1..]
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        col_body = col_body.child(super::muted_wrap(
            p,
            format!("A pie or donut draws one series: {used}. Not shown: {unused}."),
        ));
    }
    if let Some(table) = &grid.table {
        col_body = col_body.child(
            row()
                .key("chart-linked")
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    super::muted_wrap(
                        p,
                        format!("Linked to table {table}. Edits change the table."),
                    )
                    .grow(1.0),
                )
                .child(
                    button(p, "Unlink", false)
                        .key("chart-unlink")
                        .on_press(|s: &mut AppState| s.chart_unlink()),
                ),
        );
    }
    let width = grid.rows.iter().map(Vec::len).max().unwrap_or(0);
    // Column actions sit above the header, one per series (never the first column).
    let mut actions = row().gap(0.0).items_center().child(el().w(CELL_WIDTH));
    for c in 1..width {
        actions = actions.child(
            el().w(CELL_WIDTH).child(
                button(p, "Remove", false)
                    .key(format!("chart-column-remove-{c}"))
                    .on_press(move |s: &mut AppState| s.chart_grid_edit(GridEdit::RemoveColumn(c))),
            ),
        );
    }
    col_body = col_body.child(actions);
    let shown = s.chart_edit.rows_shown;
    for (r, cells) in grid.rows.iter().enumerate().take(shown) {
        let mut line = row().key(format!("chart-row-{r}")).gap(0.0).items_center();
        for (c, value) in cells.iter().enumerate() {
            line = line.child(cell(s, p, r, c, value));
        }
        if r >= 1 {
            line = line.child(
                button(p, "Remove", false)
                    .key(format!("chart-row-remove-{r}"))
                    .on_press(move |s: &mut AppState| s.chart_grid_edit(GridEdit::RemoveRow(r))),
            );
        }
        col_body = col_body.child(line);
    }
    if grid.rows.len() > shown {
        col_body = col_body.child(
            row()
                .key("chart-rows-more")
                .gap(8.0)
                .items_center()
                .child(small(
                    p,
                    format!("Showing {shown} of {} rows.", grid.rows.len()),
                ))
                .child(
                    button(p, "Show more rows", false)
                        .key("chart-rows-show-more")
                        .on_press(|s: &mut AppState| s.chart_show_more_rows()),
                ),
        );
    }
    col_body.child(
        row()
            .key("chart-grid-add")
            .gap(6.0)
            .items_center()
            .child(
                button(p, "Add row", false)
                    .key("chart-row-add")
                    .on_press(|s: &mut AppState| s.chart_grid_edit(GridEdit::AddRow)),
            )
            .child(
                button(p, "Add column", false)
                    .key("chart-column-add")
                    .on_press(|s: &mut AppState| s.chart_grid_edit(GridEdit::AddColumn)),
            ),
    )
}

/// One grid cell: a button that starts typing in it, or the typing field with a Save while it is open.
fn cell(s: &AppState, p: &Palette, r: usize, c: usize, value: &str) -> El {
    if s.chart_edit.cell == Some((r, c)) {
        return row()
            .key(format!("chart-cell-{r}-{c}"))
            .gap(4.0)
            .items_center()
            .child(
                field(
                    &s.chart_edit.cell_text,
                    "chart-cell-input",
                    "Value",
                    p,
                    CELL_WIDTH - 40.0,
                )
                .on_edit(|s: &mut AppState| &mut s.chart_edit.cell_text)
                .on_submit(|s: &mut AppState, _| s.chart_cell_enter())
                .on_input_paste(|s: &mut AppState, content, _tx| {
                    s.chart_paste_range(content.text())
                })
                .on_key(|s: &mut AppState, key, _tx| match key.key {
                    Key::Tab => {
                        s.chart_cell_tab(key.mods.shift);
                        true
                    }
                    Key::Escape => {
                        s.chart_cell_cancel();
                        true
                    }
                    _ => false,
                }),
            )
            .child(
                button(p, "OK", true)
                    .key("chart-cell-save")
                    .on_press(|s: &mut AppState| s.chart_cell_save()),
            );
    }
    let label = if value.is_empty() {
        "·".to_owned()
    } else {
        value.to_owned()
    };
    el().w(CELL_WIDTH).child(
        button(p, label, r == 0 || c == 0)
            .key(format!("chart-cell-{r}-{c}"))
            .on_press(move |s: &mut AppState| s.chart_edit_cell(r, c)),
    )
}

/// The series: the list of them, and the settings of the one chosen.
fn series_panel(s: &AppState, e: &crate::scene::Element, p: &Palette) -> El {
    let mut body = col().key("chart-series-panel").gap(8.0).w_full();
    let Ok(model) = s.chart_model(e) else {
        return body.child(super::muted_wrap(
            p,
            "The source has an error; use Source to fix it.",
        ));
    };
    if model.kind == crate::chart::Kind::Plot {
        return body.child(super::muted_wrap(
            p,
            "A plot's functions and points are set in its source.",
        ));
    }
    if model.series.is_empty() {
        return body.child(super::muted_wrap(
            p,
            "No series yet. Add a column in the Data panel.",
        ));
    }
    let mut list = row().gap(6.0).items_center();
    for (index, series) in model.series.iter().enumerate() {
        let name = series.name.clone();
        let active = s.chart_edit.series.as_deref() == Some(series.name.as_str());
        let swatch = rune::color::hex(&model.series_colour(index)).unwrap_or(p.ink);
        list = list.child(
            button(p, series.name.clone(), active)
                .key(format!("chart-series-{}", series.name))
                .on_press(move |s: &mut AppState| s.chart_select_series(&name))
                .child(el().w(8.0).h(8.0).radius(2.0).fill(swatch)),
        );
    }
    body = body.child(list);
    let Some(name) = s.chart_edit.series.clone() else {
        return body.child(super::muted_wrap(
            p,
            "Choose a series to change its colour, fill, mark, dash and axis.",
        ));
    };
    let Some(index) = model.series.iter().position(|x| x.name == name) else {
        return body.child(super::muted_wrap(
            p,
            format!("There is no series named {name}."),
        ));
    };
    let style = model.style(&name).cloned().unwrap_or_default();
    let mut palette = row().gap(4.0).items_center();
    for colour in chart::PALETTE {
        let pick = colour.to_owned();
        let target = name.clone();
        palette = palette.child(
            button(p, "", model.series_colour(index) == colour)
                .key(format!("chart-colour-{colour}"))
                .w(26.0)
                .on_press(move |s: &mut AppState| {
                    s.chart_series_colour(&target, Some(pick.clone()))
                }),
        );
    }
    let choice =
        |key: String, label: &'static str, active: bool, on: Box<dyn Fn(&mut AppState)>| {
            button(p, label, active)
                .key(key)
                .on_press(move |s: &mut AppState| on(s))
        };
    let fill_word = model.series_fill(index).name();
    let trace = style.trace.clone().unwrap_or_else(|| match model.kind {
        crate::chart::Kind::Line => "line".into(),
        crate::chart::Kind::Area => "area".into(),
        _ => "bar".into(),
    });
    let dash = model.series_dash(index).name();
    let mut fills = row().gap(4.0).items_center();
    for word in ["solid", "hatch", "marker"] {
        let target = name.clone();
        fills = fills.child(choice(
            format!("chart-fill-{word}"),
            word,
            fill_word == word,
            Box::new(move |s: &mut AppState| s.chart_series_fill(&target, word)),
        ));
    }
    let mut marks = row().gap(4.0).items_center();
    for word in ["bar", "line", "area"] {
        let target = name.clone();
        marks = marks.child(choice(
            format!("chart-trace-{word}"),
            word,
            trace == word,
            Box::new(move |s: &mut AppState| s.chart_series_trace(&target, word)),
        ));
    }
    let mut dashes = row().gap(4.0).items_center();
    for word in ["solid", "dashed", "dotted"] {
        let target = name.clone();
        dashes = dashes.child(choice(
            format!("chart-dash-{word}"),
            word,
            dash == word,
            Box::new(move |s: &mut AppState| s.chart_series_dash(&target, word)),
        ));
    }
    let (left_target, right_target) = (name.clone(), name.clone());
    let axis = row()
        .gap(4.0)
        .items_center()
        .child(choice(
            "chart-axis-left".into(),
            "Left axis",
            !style.right,
            Box::new(move |s: &mut AppState| s.chart_series_right_axis(&left_target, false)),
        ))
        .child(choice(
            "chart-axis-right".into(),
            "Right axis",
            style.right,
            Box::new(move |s: &mut AppState| s.chart_series_right_axis(&right_target, true)),
        ));
    let (hide_target, remove_target) = (name.clone(), name.clone());
    let shown = row()
        .gap(6.0)
        .items_center()
        .child(choice(
            "chart-hidden".into(),
            if style.hidden { "Show" } else { "Hide" },
            style.hidden,
            Box::new(move |s: &mut AppState| s.chart_series_hidden(&hide_target, !style.hidden)),
        ))
        .child(choice(
            "chart-series-remove".into(),
            "Remove series",
            false,
            Box::new(move |s: &mut AppState| s.chart_remove_series(&remove_target)),
        ));
    let rename_target = name.clone();
    body.child(section_label(p, &format!("Series {rename_target}")))
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    field(
                        &s.chart_edit.series_name,
                        "chart-series-name",
                        "Name",
                        p,
                        220.0,
                    )
                    .on_edit(|s: &mut AppState| &mut s.chart_edit.series_name),
                )
                .child(
                    button(p, "Rename", false)
                        .key("chart-series-rename")
                        .on_press(|s: &mut AppState| s.chart_rename_series()),
                ),
        )
        .child(section_label(p, "Colour"))
        .child(palette)
        .child(section_label(p, "Fill"))
        .child(fills)
        .child(section_label(p, "Mark"))
        .child(marks)
        .child(section_label(p, "Dash"))
        .child(dashes)
        .child(section_label(p, "Axis"))
        .child(axis)
        .child(shown)
}

/// The title, axis titles and limits, the number format, and the switches for the chart as a whole.
fn axes_panel(s: &AppState, e: &crate::scene::Element, p: &Palette) -> El {
    let model = s.chart_model(e).ok();
    let form = &s.chart_edit;
    let legend = model.as_ref().map(|c| c.legend);
    let labels = model.as_ref().map(|c| c.labels);
    let stack = model.as_ref().map(|c| c.stack);
    let line_kind = model
        .as_ref()
        .is_some_and(|c| c.kind == crate::chart::Kind::Line);
    let mut body = col().key("chart-axes-panel").gap(7.0).w_full();
    body = body
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    field(&form.title, "chart-title", "Title", p, 300.0)
                        .on_edit(|s: &mut AppState| &mut s.chart_edit.title),
                )
                .child(
                    field(&form.subtitle, "chart-subtitle", "Subtitle", p, 300.0)
                        .on_edit(|s: &mut AppState| &mut s.chart_edit.subtitle),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    field(&form.x_title, "chart-x-title", "X axis title", p, 220.0)
                        .on_edit(|s: &mut AppState| &mut s.chart_edit.x_title),
                )
                .child(
                    field(&form.y_title, "chart-y-title", "Y axis title", p, 220.0)
                        .on_edit(|s: &mut AppState| &mut s.chart_edit.y_title),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    field(&form.y_min, "chart-y-min", "Y min", p, 120.0)
                        .on_edit(|s: &mut AppState| &mut s.chart_edit.y_min),
                )
                .child(
                    field(&form.y_max, "chart-y-max", "Y max", p, 120.0)
                        .on_edit(|s: &mut AppState| &mut s.chart_edit.y_max),
                )
                .child(
                    field(&form.y_format, "chart-y-format", "Y format", p, 160.0)
                        .on_edit(|s: &mut AppState| &mut s.chart_edit.y_format),
                )
                .child(
                    button(p, "Save labels", true)
                        .key("chart-labels-save")
                        .on_press(|s: &mut AppState| s.chart_save_labels()),
                ),
        );
    body = body.child(section_label(p, "Legend"));
    let mut legend_row = row().gap(4.0).items_center();
    for (word, value) in [
        ("Top", "top"),
        ("Right", "right"),
        ("Bottom", "bottom"),
        ("None", "none"),
        ("Auto", "auto"),
    ] {
        let on = matches!(
            (value, legend),
            ("auto", Some(chart::Legend::Auto))
                | ("top", Some(chart::Legend::Top))
                | ("right", Some(chart::Legend::Right))
                | ("bottom", Some(chart::Legend::Bottom))
                | ("none", Some(chart::Legend::Off))
        );
        legend_row = legend_row.child(
            button(p, word, on)
                .key(format!("chart-legend-{value}"))
                .on_press(move |s: &mut AppState| s.chart_set_option("legend", value)),
        );
    }
    body = body.child(legend_row);
    body = body.child(section_label(p, "Value labels"));
    let mut label_row = row().gap(4.0).items_center();
    for (word, value, on) in [
        ("Values", "values", labels == Some(chart::Labels::Values)),
        ("Percent", "percent", labels == Some(chart::Labels::Percent)),
        ("None", "", labels == Some(chart::Labels::Off)),
    ] {
        label_row = label_row.child(
            button(p, word, on)
                .key(format!(
                    "chart-labels-{}",
                    if value.is_empty() { "none" } else { value }
                ))
                .on_press(move |s: &mut AppState| s.chart_set_option("labels", value)),
        );
    }
    body = body.child(label_row);
    if model
        .as_ref()
        .is_some_and(|c| c.kind == crate::chart::Kind::Donut)
    {
        body = body.child(section_label(p, "Donut hole"));
        let hole = model.as_ref().map(|c| c.hole).unwrap_or(0.5);
        let mut hole_row = row().gap(4.0).items_center();
        for value in [0.2_f32, 0.35, 0.5, 0.65, 0.8] {
            hole_row = hole_row.child(
                button(p, format!("{value}"), (hole - value).abs() < 0.001)
                    .key(format!("chart-donut-{value}"))
                    .on_press(move |s: &mut AppState| s.chart_set_donut(value)),
            );
        }
        body = body.child(hole_row);
    }
    body = body.child(section_label(p, "Stacking"));
    let mut stack_row = row().gap(4.0).items_center();
    for (word, value, on) in [
        ("Side by side", "off", stack == Some(chart::Stack::Off)),
        ("Stacked", "", stack == Some(chart::Stack::Stacked)),
        ("To 100%", "100", stack == Some(chart::Stack::Percent)),
    ] {
        stack_row = stack_row.child(
            button(p, word, on)
                .key(format!(
                    "chart-stack-{}",
                    if value.is_empty() { "stacked" } else { value }
                ))
                .on_press(move |s: &mut AppState| s.chart_set_option("stack", value)),
        );
    }
    body = body.child(stack_row);
    body = body.child(section_label(p, "Switches"));
    let switch = |key: &'static str, label: &'static str, on: bool| {
        let next = if on { "false" } else { "true" };
        button(p, format!("{label}: {}", if on { "on" } else { "off" }), on)
            .key(format!("chart-switch-{key}"))
            .on_press(move |s: &mut AppState| s.chart_set_option(key, next))
    };
    let grid_on = model.as_ref().is_some_and(|c| c.grid);
    let horizontal_on = model.as_ref().is_some_and(|c| c.horizontal);
    let mut switches = row().gap(4.0).items_center();
    switches = switches.child(switch("grid", "Gridlines", grid_on));
    switches = switches.child(switch("horizontal", "Horizontal", horizontal_on));
    if model.as_ref().is_some_and(|c| !c.kind.is_pie()) {
        let log_on = model.as_ref().is_some_and(|c| c.y.log);
        switches = switches.child(switch("y_log", "Log Y", log_on));
    }
    if line_kind {
        let smooth_on = model.as_ref().is_some_and(|c| c.smooth);
        let markers_on = model.as_ref().is_some_and(|c| c.markers);
        switches = switches.child(switch("smooth", "Smooth", smooth_on));
        switches = switches.child(switch("markers", "Markers", markers_on));
    }
    body.child(switches)
}

/// The label of the data point under the pointer: its id and value, for a chart under the pointer
/// that is not the one being edited. None when nothing is hovered.
pub(super) fn hover(s: &AppState, p: &Palette) -> Option<El> {
    let cursor = s.cursor?;
    if !s.chart_hover_allowed() {
        return None;
    }
    let world = s.cursor_world();
    let find = |id: &str| s.store.document.elements.iter().find(|x| x.id == id);
    let hovered = s.store.document.elements.iter().rev().find_map(|e| {
        let inside = e.kind == "chart"
            && !e.hidden
            && world[0] >= e.x
            && world[0] <= e.x + e.w
            && world[1] >= e.y
            && world[1] <= e.y + e.h;
        if !inside {
            return None;
        }
        chart::hit_linked(e, &find, world)
    })?;
    let label = format!("{} · {}", hovered.id, hovered.value);
    Some(
        panel(p)
            .key("chart-hover")
            .absolute(cursor[0] + 14.0, cursor[1] + 14.0)
            .padding(6.0)
            .child(small(p, label).key("chart-hover-text")),
    )
}

/// The inline text box over a chart's title or an axis title, for a double-click there: like a
/// shape's inline label (`view/inline_text.rs`), but placed on the title's own band rather than
/// the whole box. A press outside saves it, as the inline label does.
pub(super) fn inline_title(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(target) = s.selected_chart() else {
        return root;
    };
    let Some(inline) = s.chart_edit.inline else {
        return root;
    };
    let zoom = s.store.document.viewport.zoom;
    let (origin, size, label) = match inline {
        InlineBox::Title => (
            [target.x, target.y],
            [target.w, chart::title_band_height(target)],
            "Chart title · Enter saves",
        ),
        InlineBox::Axis { key, rect } => (
            [rect[0], rect[1]],
            [rect[2] - rect[0], rect[3] - rect[1]],
            if key == "y_title" {
                "Y axis title · Enter saves"
            } else {
                "X axis title · Enter saves"
            },
        ),
    };
    let [x, y] = s.world_to_screen(origin[0], origin[1]);
    let width = (size[0] * zoom).max(120.0);
    let band = size[1] * zoom;

    let scrim = el()
        .key("chart-title-inline-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .on_press(|s: &mut AppState| s.chart_inline_save());

    let field = text_input(
        &s.chart_edit.inline_text,
        rune::tok::TextStyle::new(16.0 * zoom.max(0.1), 600.0),
    )
    .key("chart-title-inline-input")
    .label(label)
    .align(rune::Align::Start)
    .color(p.ink)
    .caret(p.accent, p.accent.alpha(0.25))
    .w(width - 16.0)
    .min_h(band.max(24.0))
    .on_edit(|s: &mut AppState| &mut s.chart_edit.inline_text)
    .on_submit(|s: &mut AppState, _| s.chart_inline_save());

    root.child(scrim).child(
        el().key("chart-title-inline")
            .absolute(x + 8.0, y + 4.0)
            .fill(p.panel)
            .padding(4.0)
            .child(field),
    )
}
