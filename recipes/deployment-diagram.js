// Deployment diagram: the same services deployed in two environments (lanes),
// an artifact registry below that both pull from, and a promote arrow from the
// first environment to the second.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_deploy_');
var shapes = [];
var arrows = [];
shapes.push({ id: pre + 'root', kind: 'text', at: [X, Y], label: P.title, font_size: 28 });
shapes.push({ id: pre + 'region', kind: 'text', at: [X, Y + 42], label: P.region_label, font_size: 16 });
var top = Y + 84;
var laneW = 470;
var laneH = 96 + P.services.length * 78;
shapes.push({ id: pre + 'envl', kind: 'lane', at: [X, top], box: [laneW, laneH], label: P.environment_left });
shapes.push({ id: pre + 'envr', kind: 'lane', at: [X + laneW + 60, top], box: [laneW, laneH], label: P.environment_right });
var i;
for (i = 0; i < P.services.length; i++) {
  var sy = top + 52 + i * 78;
  shapes.push({ id: pre + 'sl' + i, kind: 'rect', at: [X + 24, sy], box: [laneW - 48, 56], label: P.services[i], fill: '#ffffff', color: P.accent, parent: pre + 'envl' });
  shapes.push({ id: pre + 'sr' + i, kind: 'rect', at: [X + laneW + 84, sy], box: [laneW - 48, 56], label: P.services[i], fill: '#ffffff', color: P.accent, parent: pre + 'envr' });
}
var ry = top + laneH + 36;
shapes.push({ id: pre + 'reg', kind: 'rect', at: [X + 240, ry], box: [460, 66], label: P.registry_label, fill: '#f8f0fc', color: P.accent });
arrows.push({ id: pre + 'a_regl', from: pre + 'reg', to: pre + 'envl', label: 'pull', style: { dash: 'dashed' } });
arrows.push({ id: pre + 'a_regr', from: pre + 'reg', to: pre + 'envr', label: 'pull', style: { dash: 'dashed' } });
arrows.push({ id: pre + 'a_promote', from: pre + 'envl', to: pre + 'envr', label: 'promote' });
canvas.shapes({ shapes: shapes, arrows: arrows });
