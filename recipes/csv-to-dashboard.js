// CSV to dashboard: parse the CSV text, chart every numeric column (except
// the category column) on the left, and place the CSV itself as a table card
// on the right so the numbers stay editable in place. The table box grows
// with the row count so a long CSV is not squeezed into the chart's height.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_csv_');
var rows = __csv(P.csv);
var header = rows[0];
var data = rows.slice(1);
var catIdx = P.category_column;
if (catIdx < 0 || catIdx >= header.length) { catIdx = 0; }
var cats = [];
var i;
for (i = 0; i < data.length; i++) { cats.push(data[i][catIdx] !== undefined ? data[i][catIdx] : ''); }
var series = [];
for (var c = 0; c < header.length; c++) {
  if (c === catIdx) { continue; }
  var vals = [];
  var numeric = 0;
  for (i = 0; i < data.length; i++) {
    var v = __num(data[i][c]);
    vals.push(v);
    if (v !== null) { numeric = numeric + 1; }
  }
  if (numeric > 0 && numeric * 2 >= data.length) {
    series.push({ name: header[c] || ('Column ' + (c + 1)), values: vals });
  }
}
if (series.length === 0) {
  throw new Error('csv-to-dashboard: no numeric data column found; check the category column and the CSV values');
}
// The layout is 1120 wide in total (560 chart + 40 gap + 520 table), so at
// the usual [40, 40] placement it ends at x=1160: inside a default
// 1200-wide page with a 40-unit margin on the right as well as the left.
var totalW = 1120;
var chartW = 560;
var gapW = 40;
var tableW = totalW - chartW - gapW;
var titleW = totalW;
var titleLines = __lines(P.title, titleW, 28);
var summaryY = Y + titleLines * 40 + 8;
var contentY = summaryY + 30;
canvas.shapes({
  shapes: [
    __text(pre + 'root', X, Y, P.title, 28, titleW),
    __text(pre + 'summary', X, summaryY, data.length + ' rows - ' + series.length + ' numeric series', 16, 700)
  ]
});
canvas.place({
  chart: { type: P.chart_type, title: P.chart_title, categories: cats, series: series },
  at: [X, contentY],
  box: [chartW, 400],
  element_id: pre + 'chart'
});
canvas.place({
  table: P.csv,
  at: [X + chartW + gapW, contentY],
  box: [tableW, Math.max(400, data.length * 40 + 56)],
  element_id: pre + 'table'
});
