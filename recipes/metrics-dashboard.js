// Metrics dashboard: a row of KPI cards (name, value, optional delta) over a
// chart of the same values. Metric colours colour the card value and the
// chart series takes the chart palette.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_metrics_');
var shapes = [];
shapes.push({ id: pre + 'root', kind: 'text', at: [X, Y], label: P.title, font_size: 28 });
var n = P.metrics.length;
var gap = 20;
var totalW = 980;
var cw = (totalW - (n - 1) * gap) / n;
var cats = [];
var vals = [];
var i;
for (i = 0; i < n; i++) {
  var m = P.metrics[i];
  cats.push(m.label);
  vals.push(m.value);
  var cx = X + i * (cw + gap);
  var col = m.colour || P.accent;
  shapes.push({ id: pre + 'card' + i, kind: 'rect', at: [cx, Y + 64], box: [cw, 118], fill: '#ffffff', color: col });
  shapes.push({ id: pre + 'name' + i, kind: 'text', at: [cx + 16, Y + 82], label: m.label, font_size: 17 });
  shapes.push({ id: pre + 'val' + i, kind: 'text', at: [cx + 16, Y + 108], label: String(m.value) + (m.unit || ''), font_size: 34, color: col });
  if (m.delta) {
    var dcol = String(m.delta).charAt(0) === '-' ? '#e03131' : '#2f9e44';
    shapes.push({ id: pre + 'delta' + i, kind: 'text', at: [cx + 16, Y + 152], label: m.delta, font_size: 15, color: dcol });
  }
}
canvas.shapes({ shapes: shapes });
canvas.place({
  chart: { type: P.chart_type, title: P.chart_title, categories: cats, series: [{ name: 'Value', values: vals }] },
  at: [X, Y + 212],
  box: [totalW, 330],
  element_id: pre + 'chart'
});
