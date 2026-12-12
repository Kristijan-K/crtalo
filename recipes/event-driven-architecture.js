// Event-driven architecture: producers on the left publish event types to a
// broker in the middle, which delivers them to consumers on the right. The
// i-th producer and consumer are labelled with events[i mod n], so short event
// lists repeat rather than leaving an arrow unlabelled. The horizontal gaps
// grow to fit the longest event label, so no label touches a box.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_events_');
var shapes = [];
var arrows = [];
var titleW = 1100;
var titleLines = __lines(P.title, titleW, 28);
shapes.push(__text(pre + 'root', X, Y, P.title, 28, titleW));
var top = Y + titleLines * 40 + 28;
var prodW = 215;
var consW = 215;
var brokerW = 255;
var boxH = 74;
var step = 106;
var gap = 132;
var i;
for (i = 0; i < P.events.length; i++) {
  var g = __hgap(P.events[i], 56);
  if (g > gap) { gap = g; }
}
var brokerX = X + prodW + gap;
var consX = brokerX + brokerW + gap;
var np = P.producers.length;
var nc = P.consumers.length;
var rows = np > nc ? np : nc;
var bh = rows * step - (step - boxH);
var brokerLabel = P.broker_label + '\n' + P.events.length + ' event types';
for (i = 0; i < np; i++) {
  shapes.push({ id: pre + 'p' + i, kind: 'rect', at: [X, top + i * step], box: [prodW, boxH], label: P.producers[i], fill: '#e7f5ff', color: P.accent });
  arrows.push({ id: pre + 'ap' + i, from: pre + 'p' + i, to: pre + 'broker', label: P.events[i % P.events.length] });
}
shapes.push({ id: pre + 'broker', kind: 'rect', at: [brokerX, top], box: [brokerW, bh], label: brokerLabel, fill: '#fff4e6', color: P.accent, font_size: 19 });
for (i = 0; i < nc; i++) {
  shapes.push({ id: pre + 'c' + i, kind: 'rect', at: [consX, top + i * step], box: [consW, boxH], label: P.consumers[i], fill: '#e6fcf5', color: P.accent });
  arrows.push({ id: pre + 'ac' + i, from: pre + 'broker', to: pre + 'c' + i, label: P.events[i % P.events.length] });
}
canvas.shapes({ shapes: shapes, arrows: arrows });
