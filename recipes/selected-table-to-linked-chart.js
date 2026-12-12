// Selected table to linked chart: find the table (P.table_id, or the first
// table on the canvas), then place a chart beside it whose source links back
// with data_from, so editing the table updates the chart. A bound arrow shows
// the link. The gap between the table and the chart is sized to the arrow
// label, so the label sits between the two boxes with clear space around it.
// The placement corner is only a fallback when the table element carries no
// position.
var pre = __pre(P._prefix || 'r_linked_');
var tid = P.table_id || '';
var el = null;
if (tid) { el = canvas.element(tid); }
if (!el) {
  var all = canvas.ids();
  for (var i = 0; i < all.length && i < 200; i++) {
    var cand = canvas.element(all[i]);
    if (cand && cand.kind === 'table') {
      tid = all[i];
      el = cand;
      break;
    }
  }
}
if (!el || el.kind !== 'table') {
  throw new Error('selected-table-to-linked-chart: no table element found; select a table first or set table_id');
}
if (tid !== P.table_id && P.table_id) {
  throw new Error('selected-table-to-linked-chart: table ' + P.table_id + ' was not found on this canvas');
}
var x = P._at[0];
var y = P._at[1];
var linkLabel = 'linked (data_from)';
if (typeof el.x === 'number' && typeof el.w === 'number') { x = el.x + el.w + __hgap(linkLabel, 64); }
if (typeof el.y === 'number') { y = el.y; }
var title = (P.title || '').split('\n').join(' ');
var src = 'chart ' + P.chart_type + '\n';
if (title) { src += 'title ' + title + '\n'; }
src += 'labels values\n';
src += 'data_from ' + tid + '\n';
canvas.place({ chart: src, at: [x, y], box: [560, 380], element_id: pre + 'chart' });
canvas.shapes({
  arrows: [
    { id: pre + 'link', from: tid, to: pre + 'chart', label: linkLabel }
  ]
});
