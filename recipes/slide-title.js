// Slide title: a full-bleed slide rectangle with an accent bar, a large title,
// a subtitle, and a presenter/date line at the foot.
var X = P._at[0];
var Y = P._at[1];
var W = P.slide_w;
var H = P.slide_h;
var pre = __pre(P._prefix || 'r_slide_');
var shapes = [];
shapes.push({ id: pre + 'root', kind: 'rect', at: [X, Y], box: [W, H], fill: '#ffffff', color: '#ced4da' });
shapes.push({ id: pre + 'bar', kind: 'rect', at: [X, Y], box: [W, 12], fill: P.accent, color: P.accent });
shapes.push({ id: pre + 'title', kind: 'text', at: [X + 64, Y + H * 0.28], label: P.title, font_size: 48, color: P.accent });
if (P.subtitle) {
  shapes.push({ id: pre + 'subtitle', kind: 'text', at: [X + 64, Y + H * 0.28 + 86], label: P.subtitle, font_size: 26 });
}
var foot = P.presenter || '';
if (P.date_label) { foot = foot ? foot + ' - ' + P.date_label : P.date_label; }
if (foot) {
  shapes.push({ id: pre + 'foot', kind: 'text', at: [X + 64, Y + H - 88], label: foot, font_size: 20 });
}
canvas.shapes({ shapes: shapes });
