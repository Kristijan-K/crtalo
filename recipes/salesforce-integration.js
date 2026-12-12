// Salesforce integration: the org (a database cylinder) talks to a middleware
// layer, which talks to an external system. The org's objects sit in a chip
// row below the main row, then the authentication line and the operations
// note, each clear of the others. Gaps beside the main row grow to fit their
// arrow labels. The direction parameter flips the org-to-middleware arrow.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_sf_');
var shapes = [];
var arrows = [];
var titleW = 1200;
var titleLines = __lines(P.title, titleW, 28);
shapes.push(__text(pre + 'root', X, Y, P.title, 28, titleW));
var cy = Y + titleLines * 40 + 28;
var orgW = 230;
var midW = 300;
var extW = 230;
var rowH = 104;
var midX = X + orgW + __hgap(P.sync_label, 56);
var extX = midX + midW + __hgap(P.flow_label, 56);
var totalW = extX + extW - X;
shapes.push({ id: pre + 'org', kind: 'database', at: [X, cy], box: [orgW, rowH], label: P.org_label, fill: '#e7f5ff', color: P.accent });
shapes.push({ id: pre + 'mid', kind: 'rect', at: [midX, cy], box: [midW, rowH], label: P.middleware_label, fill: '#fff4e6', color: P.accent });
shapes.push({ id: pre + 'ext', kind: 'rect', at: [extX, cy], box: [extW, rowH], label: P.external_label, fill: '#e6fcf5', color: P.accent });
var inbound = P.direction === 'inbound';
arrows.push({
  id: pre + 'a_org',
  from: inbound ? pre + 'mid' : pre + 'org',
  to: inbound ? pre + 'org' : pre + 'mid',
  label: P.sync_label,
  tail: P.direction === 'bidirectional' ? 'arrow' : 'none'
});
arrows.push({ id: pre + 'a_ext', from: pre + 'mid', to: pre + 'ext', label: P.flow_label });
var n = P.objects.length;
var chipGap = 16;
var chipW = n > 0 ? (totalW - (n - 1) * chipGap) / n : 0;
if (chipW > 210) { chipW = 210; }
if (chipW < 118) { chipW = 118; }
var chipY = cy + rowH + 48;
var chipH = 52;
var i;
for (i = 0; i < n; i++) {
  shapes.push({ id: pre + 'obj' + i, kind: 'rect', at: [X + i * (chipW + chipGap), chipY], box: [chipW, chipH], label: P.objects[i], fill: '#ffffff', color: P.accent });
  arrows.push({ id: pre + 'ao' + i, from: pre + 'org', to: pre + 'obj' + i });
}
var authY = chipY + chipH + 28;
shapes.push(__text(pre + 'auth', X, authY, P.auth_label, 17, Math.min(totalW, __tw(P.auth_label, 17) + 48)));
var noteY = authY + 36;
var noteW = Math.min(totalW, Math.max(460, __tw(P.note_label, 16) + 56));
var noteH = Math.max(104, __lines(P.note_label, noteW - 28, 16) * 23 + 40);
shapes.push({ id: pre + 'note', kind: 'sticky', at: [X, noteY], box: [noteW, noteH], label: P.note_label });
canvas.shapes({ shapes: shapes, arrows: arrows });
