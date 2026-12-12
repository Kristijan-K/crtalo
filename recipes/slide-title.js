// Slide title: a full-bleed slide rectangle with an accent bar, a large title,
// a subtitle, and a presenter/date line at the foot. Every text line gets the
// slide's inner width as its box, so long custom text wraps inside the slide
// instead of running past its edge, and the subtitle sits below however many
// lines the title needed.
var X = P._at[0];
var Y = P._at[1];
var W = P.slide_w;
var H = P.slide_h;
var pre = __pre(P._prefix || 'r_slide_');
var margin = 64;
var avail = W - margin * 2;
var shapes = [];
shapes.push({ id: pre + 'root', kind: 'rect', at: [X, Y], box: [W, H], fill: '#ffffff', color: '#ced4da' });
shapes.push({ id: pre + 'bar', kind: 'rect', at: [X, Y], box: [W, 12], fill: P.accent, color: P.accent });
var titleY = Y + H * 0.28;
var titleLines = __lines(P.title, avail, 48);
shapes.push(__text(pre + 'title', X + margin, titleY, P.title, 48, avail, 'left', P.accent));
var belowY = titleY + titleLines * 70 + 16;
if (P.subtitle) {
  shapes.push(__text(pre + 'subtitle', X + margin, belowY, P.subtitle, 26, avail));
  belowY = belowY + __lines(P.subtitle, avail, 26) * 38 + 12;
}
var foot = P.presenter || '';
if (P.date_label) { foot = foot ? foot + ' - ' + P.date_label : P.date_label; }
if (foot) {
  var footY = Y + H - 88;
  if (footY < belowY) { footY = belowY; }
  shapes.push(__text(pre + 'foot', X + margin, footY, foot, 20, avail));
}
canvas.shapes({ shapes: shapes });
