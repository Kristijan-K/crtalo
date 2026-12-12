// Slide comparison: a slide with two option cards side by side, bulleted
// points inside each, and an optional verdict band across the foot.
var X = P._at[0];
var Y = P._at[1];
var W = P.slide_w;
var H = P.slide_h;
var pre = __pre(P._prefix || 'r_compare_');
function bullets(list) {
  var s = '';
  for (var i = 0; i < list.length; i++) {
    if (i > 0) { s += '\n'; }
    s += '- ' + list[i];
  }
  return s;
}
var shapes = [];
shapes.push({ id: pre + 'root', kind: 'rect', at: [X, Y], box: [W, H], fill: '#ffffff', color: '#ced4da' });
shapes.push({ id: pre + 'bar', kind: 'rect', at: [X, Y], box: [W, 12], fill: P.accent, color: P.accent });
shapes.push({ id: pre + 'title', kind: 'text', at: [X + 48, Y + 34], label: P.title, font_size: 32 });
var cardY = Y + 104;
var cardH = H - 104 - (P.verdict ? 112 : 48);
var cardW = (W - 144) / 2;
shapes.push({ id: pre + 'left', kind: 'rect', at: [X + 48, cardY], box: [cardW, cardH], label: P.left_title, fill: '#e7f5ff', color: P.accent, font_size: 22 });
shapes.push({ id: pre + 'leftpts', kind: 'text', at: [X + 72, cardY + 64], label: bullets(P.left_points), font_size: 19, align: 'left' });
var rx = X + 96 + cardW;
shapes.push({ id: pre + 'right', kind: 'rect', at: [rx, cardY], box: [cardW, cardH], label: P.right_title, fill: '#fff4e6', color: P.accent, font_size: 22 });
shapes.push({ id: pre + 'rightpts', kind: 'text', at: [rx + 24, cardY + 64], label: bullets(P.right_points), font_size: 19, align: 'left' });
if (P.verdict) {
  shapes.push({ id: pre + 'verdict', kind: 'rect', at: [X + 48, Y + H - 92], box: [W - 96, 58], label: P.verdict, fill: P.accent, color: P.accent, text_color: '#ffffff', font_size: 20 });
}
canvas.shapes({ shapes: shapes });
