// Three-tier application: a client on the left, then presentation, application
// and data tiers stacked to its right, with the labelled request path down the
// tiers and an optional cache beside the application tier. P comes from the
// recipe resolver as JSON; P._at is where to put the top-left corner.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_threetier_');
var shapes = [];
var arrows = [];
shapes.push({ id: pre + 'root', kind: 'text', at: [X, Y], label: P.title, font_size: 28 });
shapes.push({ id: pre + 'client', kind: 'rect', at: [X, Y + 76], box: [190, 96], label: P.client_label, fill: '#ffffff', color: P.accent });
var tx = X + 255;
var tw = 470;
shapes.push({ id: pre + 'front', kind: 'rect', at: [tx, Y + 64], box: [tw, 92], label: P.frontend_label, fill: '#e7f5ff', color: P.accent });
shapes.push({ id: pre + 'back', kind: 'rect', at: [tx, Y + 184], box: [tw, 92], label: P.backend_label, fill: '#e6fcf5', color: P.accent });
var dbkind = P.database_kind === 'database' ? 'database' : 'rect';
shapes.push({ id: pre + 'db', kind: dbkind, at: [tx, Y + 304], box: [tw, 92], label: P.database_label, fill: '#fff4e6', color: P.accent });
arrows.push({ id: pre + 'a_client', from: pre + 'client', to: pre + 'front', label: P.client_link });
arrows.push({ id: pre + 'a_front', from: pre + 'front', to: pre + 'back', label: P.frontend_link });
arrows.push({ id: pre + 'a_back', from: pre + 'back', to: pre + 'db', label: P.backend_link });
if (P.show_cache) {
  shapes.push({ id: pre + 'cache', kind: 'rect', at: [tx + tw + 36, Y + 184], box: [190, 92], label: P.cache_label, fill: '#f8f0fc', color: P.accent });
  arrows.push({ id: pre + 'a_cache', from: pre + 'back', to: pre + 'cache', label: 'read-through', style: { dash: 'dashed' } });
}
canvas.shapes({ shapes: shapes, arrows: arrows });
