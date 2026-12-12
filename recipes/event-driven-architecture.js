// Event-driven architecture: producers on the left publish event types to a
// broker in the middle, which delivers them to consumers on the right. The
// i-th producer and consumer are labelled with events[i mod n], so short event
// lists repeat rather than leaving an arrow unlabelled.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_events_');
var shapes = [];
var arrows = [];
shapes.push({ id: pre + 'root', kind: 'text', at: [X, Y], label: P.title, font_size: 28 });
var np = P.producers.length;
var nc = P.consumers.length;
var step = 106;
var top = Y + 80;
var rows = np > nc ? np : nc;
var bh = rows * step - 28;
var i;
for (i = 0; i < np; i++) {
  shapes.push({ id: pre + 'p' + i, kind: 'rect', at: [X, top + i * step], box: [215, 74], label: P.producers[i], fill: '#e7f5ff', color: P.accent });
  arrows.push({ id: pre + 'ap' + i, from: pre + 'p' + i, to: pre + 'broker', label: P.events[i % P.events.length] });
}
shapes.push({ id: pre + 'broker', kind: 'rect', at: [X + 335, top], box: [255, bh], label: P.broker_label + '\n' + P.events.length + ' event types', fill: '#fff4e6', color: P.accent, font_size: 19 });
for (i = 0; i < nc; i++) {
  shapes.push({ id: pre + 'c' + i, kind: 'rect', at: [X + 710, top + i * step], box: [215, 74], label: P.consumers[i], fill: '#e6fcf5', color: P.accent });
  arrows.push({ id: pre + 'ac' + i, from: pre + 'broker', to: pre + 'c' + i, label: P.events[i % P.events.length] });
}
canvas.shapes({ shapes: shapes, arrows: arrows });
