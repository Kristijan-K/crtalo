// Process walkthrough: numbered steps joined by arrows, either left to right
// or top to bottom. Each step card shows its title and body on two lines.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_process_');
var shapes = [];
var arrows = [];
shapes.push({ id: pre + 'root', kind: 'text', at: [X, Y], label: P.title, font_size: 28 });
var n = P.steps.length;
var i;
if (P.layout === 'vertical') {
  for (i = 0; i < n; i++) {
    var cy = Y + 72 + i * 152;
    shapes.push({ id: pre + 'num' + i, kind: 'ellipse', at: [X + 8, cy + 30], box: [48, 48], label: String(i + 1), fill: P.accent, color: P.accent, text_color: '#ffffff', font_size: 20 });
    shapes.push({ id: pre + 'step' + i, kind: 'rect', at: [X + 80, cy], box: [680, 124], label: P.steps[i].title + '\n' + P.steps[i].body, fill: '#ffffff', color: P.accent, font_size: 17 });
    if (i > 0) { arrows.push({ id: pre + 'a' + i, from: pre + 'step' + (i - 1), to: pre + 'step' + i }); }
  }
} else {
  var totalW = 1140;
  var gap = 104;
  var cw = (totalW - (n - 1) * gap) / n;
  if (cw < 140) { cw = 140; }
  for (i = 0; i < n; i++) {
    var cx = X + i * (cw + gap);
    shapes.push({ id: pre + 'num' + i, kind: 'ellipse', at: [cx + cw / 2 - 24, Y + 66], box: [48, 48], label: String(i + 1), fill: P.accent, color: P.accent, text_color: '#ffffff', font_size: 20 });
    shapes.push({ id: pre + 'step' + i, kind: 'rect', at: [cx, Y + 132], box: [cw, 176], label: P.steps[i].title + '\n' + P.steps[i].body, fill: '#ffffff', color: P.accent, font_size: 17 });
    if (i > 0) { arrows.push({ id: pre + 'a' + i, from: pre + 'step' + (i - 1), to: pre + 'step' + i }); }
  }
}
canvas.shapes({ shapes: shapes, arrows: arrows });
