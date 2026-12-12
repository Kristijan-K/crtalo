// Salesforce integration: the org (a database cylinder) talks to a middleware
// layer, which talks to an external system. The org's objects sit below it as
// chips, and an operations note records dedupe and logging rules. The
// direction parameter flips the org-to-middleware arrow.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_sf_');
var shapes = [];
var arrows = [];
shapes.push({ id: pre + 'root', kind: 'text', at: [X, Y], label: P.title, font_size: 28 });
var cy = Y + 84;
shapes.push({ id: pre + 'org', kind: 'database', at: [X, cy], box: [230, 104], label: P.org_label, fill: '#e7f5ff', color: P.accent });
shapes.push({ id: pre + 'mid', kind: 'rect', at: [X + 350, cy], box: [300, 104], label: P.middleware_label, fill: '#fff4e6', color: P.accent });
shapes.push({ id: pre + 'ext', kind: 'rect', at: [X + 770, cy], box: [230, 104], label: P.external_label, fill: '#e6fcf5', color: P.accent });
var inbound = P.direction === 'inbound';
arrows.push({
  id: pre + 'a_org',
  from: inbound ? pre + 'mid' : pre + 'org',
  to: inbound ? pre + 'org' : pre + 'mid',
  label: P.sync_label,
  tail: P.direction === 'bidirectional' ? 'arrow' : 'none'
});
arrows.push({ id: pre + 'a_ext', from: pre + 'mid', to: pre + 'ext', label: P.flow_label });
var i;
for (i = 0; i < P.objects.length; i++) {
  var ox = X + i * 168;
  shapes.push({ id: pre + 'obj' + i, kind: 'rect', at: [ox, cy + 150], box: [150, 52], label: P.objects[i], fill: '#ffffff', color: P.accent });
  arrows.push({ id: pre + 'ao' + i, from: pre + 'org', to: pre + 'obj' + i });
}
shapes.push({ id: pre + 'auth', kind: 'text', at: [X + 350, cy + 150], label: P.auth_label, font_size: 17 });
shapes.push({ id: pre + 'note', kind: 'sticky', at: [X + 350, cy + 196], box: [460, 104], label: P.note_label });
canvas.shapes({ shapes: shapes, arrows: arrows });
