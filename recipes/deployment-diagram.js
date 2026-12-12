// Deployment diagram: the same services deployed in two environments (lanes),
// an artifact registry below that both pull from, and a promote arrow from the
// first environment to the second. The lanes are vertical swimlanes, so their
// header band runs along the top and the service boxes sit clear below it;
// the promote gap is sized to its label.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_deploy_');
var shapes = [];
var arrows = [];
var titleW = 1100;
var titleLines = __lines(P.title, titleW, 28);
shapes.push(__text(pre + 'root', X, Y, P.title, 28, titleW));
var regionY = Y + titleLines * 40 + 10;
var regionLines = __lines(P.region_label, titleW, 16);
shapes.push(__text(pre + 'region', X, regionY, P.region_label, 16, titleW));
var top = regionY + regionLines * 23 + 18;
var laneW = 470;
var laneGap = __hgap('promote', 64);
var laneH = P.services.length * 78 + 54;
shapes.push({ id: pre + 'envl', kind: 'lane', orientation: 'vertical', at: [X, top], box: [laneW, laneH], label: P.environment_left });
shapes.push({ id: pre + 'envr', kind: 'lane', orientation: 'vertical', at: [X + laneW + laneGap, top], box: [laneW, laneH], label: P.environment_right });
var i;
for (i = 0; i < P.services.length; i++) {
  var sy = top + 56 + i * 78;
  shapes.push({ id: pre + 'sl' + i, kind: 'rect', at: [X + 24, sy], box: [laneW - 48, 56], label: P.services[i], fill: '#ffffff', color: P.accent, parent: pre + 'envl' });
  shapes.push({ id: pre + 'sr' + i, kind: 'rect', at: [X + laneW + laneGap + 24, sy], box: [laneW - 48, 56], label: P.services[i], fill: '#ffffff', color: P.accent, parent: pre + 'envr' });
}
var totalW = laneW * 2 + laneGap;
var regW = 460;
var ry = top + laneH + 72;
shapes.push({ id: pre + 'reg', kind: 'rect', at: [X + (totalW - regW) / 2, ry], box: [regW, 66], label: P.registry_label, fill: '#f8f0fc', color: P.accent });
arrows.push({ id: pre + 'a_regl', from: pre + 'reg', to: pre + 'envl', label: 'pull', style: { dash: 'dashed' } });
arrows.push({ id: pre + 'a_regr', from: pre + 'reg', to: pre + 'envr', label: 'pull', style: { dash: 'dashed' } });
arrows.push({ id: pre + 'a_promote', from: pre + 'envl', to: pre + 'envr', label: 'promote' });
canvas.shapes({ shapes: shapes, arrows: arrows });
