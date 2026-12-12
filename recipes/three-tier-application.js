// Three-tier application: a client on the left, then presentation, application
// and data tiers stacked to its right, with the labelled request path down the
// tiers and an optional cache beside the application tier. Gaps between boxes
// are sized from the link labels (__hgap/__vgap estimate the rendered label at
// the connector font size), so a label always clears the boxes it sits between
// with room to spare. The title gets an explicit wide box, and everything
// below it starts after however many lines that title wrapped to.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_threetier_');
var shapes = [];
var arrows = [];
var titleW = 940;
var titleLines = __lines(P.title, titleW, 28);
shapes.push(__text(pre + 'root', X, Y, P.title, 28, titleW));
var B = Y + titleLines * 40 + 20;
var tierW = 470;
var tierH = 92;
var clientW = 190;
var clientH = 96;
var tx = X + clientW + __hgap(P.client_link, 56);
var frontY = B;
var backY = frontY + tierH + __vgap(P.frontend_link, 40);
var dbY = backY + tierH + __vgap(P.backend_link, 40);
shapes.push({ id: pre + 'client', kind: 'rect', at: [X, frontY + (tierH - clientH) / 2], box: [clientW, clientH], label: P.client_label, fill: '#ffffff', color: P.accent });
shapes.push({ id: pre + 'front', kind: 'rect', at: [tx, frontY], box: [tierW, tierH], label: P.frontend_label, fill: '#e7f5ff', color: P.accent });
shapes.push({ id: pre + 'back', kind: 'rect', at: [tx, backY], box: [tierW, tierH], label: P.backend_label, fill: '#e6fcf5', color: P.accent });
var dbkind = P.database_kind === 'database' ? 'database' : 'rect';
shapes.push({ id: pre + 'db', kind: dbkind, at: [tx, dbY], box: [tierW, tierH], label: P.database_label, fill: '#fff4e6', color: P.accent });
arrows.push({ id: pre + 'a_client', from: pre + 'client', to: pre + 'front', label: P.client_link });
arrows.push({ id: pre + 'a_front', from: pre + 'front', to: pre + 'back', label: P.frontend_link });
arrows.push({ id: pre + 'a_back', from: pre + 'back', to: pre + 'db', label: P.backend_link });
if (P.show_cache) {
  shapes.push({ id: pre + 'cache', kind: 'rect', at: [tx + tierW + __hgap('read-through', 56), backY], box: [190, tierH], label: P.cache_label, fill: '#f8f0fc', color: P.accent });
  arrows.push({ id: pre + 'a_cache', from: pre + 'back', to: pre + 'cache', label: 'read-through', style: { dash: 'dashed' } });
}
canvas.shapes({ shapes: shapes, arrows: arrows });
