// Metrics dashboard: a row of KPI cards (name, value, optional delta) over a
// chart of the same values. Metric colours colour the card value and the
// chart series takes the chart palette. Card texts are left-aligned lines in
// explicit boxes inside their cards, so a long value wraps or stops at the
// card edge instead of pushing the text box sideways over its neighbour.
// Every metric is plotted on the one chart axis, so all metrics must share
// the same unit: convert the values to a common unit first (for example
// express every value in EUR k) instead of mixing %, counts and thousands.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_metrics_');
function unitOf(m) {
  return String(m.unit || '').trim();
}
var sharedUnit = P.metrics.length ? unitOf(P.metrics[0]) : '';
for (var u = 1; u < P.metrics.length; u++) {
  if (unitOf(P.metrics[u]).toLowerCase() !== sharedUnit.toLowerCase()) {
    throw new Error(
      'metrics-dashboard: metrics[' + u + '].unit "' + unitOf(P.metrics[u]) + '"' +
      ' differs from metrics[0].unit "' + sharedUnit + '"' +
      '; all metrics share one chart axis, so give every metric the same unit and convert metrics[' + u + '] to it (or chart only one unit)'
    );
  }
}
var shapes = [];
var totalW = 980;
var titleLines = __lines(P.title, totalW, 28);
shapes.push(__text(pre + 'root', X, Y, P.title, 28, totalW));
var cardsY = Y + titleLines * 40 + 24;
var n = P.metrics.length;
var gap = 20;
var cw = (totalW - (n - 1) * gap) / n;
if (cw > 300) { cw = 300; }
var rowW = n * cw + (n - 1) * gap;
var startX = X + (totalW - rowW) / 2;
if (startX < X) { startX = X; }
var cardH = 124;
var cats = [];
var vals = [];
var i;
for (i = 0; i < n; i++) {
  var m = P.metrics[i];
  cats.push(m.label);
  vals.push(m.value);
  var cx = startX + i * (cw + gap);
  var col = m.colour || P.accent;
  shapes.push({ id: pre + 'card' + i, kind: 'rect', at: [cx, cardsY], box: [cw, cardH], fill: '#ffffff', color: col });
  shapes.push(__text(pre + 'name' + i, cx + 16, cardsY + 16, m.label, 17, cw - 32));
  shapes.push(__text(pre + 'val' + i, cx + 16, cardsY + 42, String(m.value) + (m.unit || ''), 34, cw - 32, 'left', col));
  if (m.delta) {
    var dcol = String(m.delta).charAt(0) === '-' ? '#e03131' : '#2f9e44';
    shapes.push(__text(pre + 'delta' + i, cx + 16, cardsY + 94, m.delta, 15, cw - 32, 'left', dcol));
  }
}
canvas.shapes({ shapes: shapes });
var chartSpec = { type: P.chart_type, title: P.chart_title, categories: cats, series: [{ name: 'Value', values: vals }] };
if (sharedUnit) { chartSpec.y = { title: sharedUnit }; }
canvas.place({
  chart: chartSpec,
  at: [X, cardsY + cardH + 30],
  box: [totalW, 330],
  element_id: pre + 'chart'
});
