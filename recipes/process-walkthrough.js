// Process walkthrough: numbered steps joined by arrows, either left to right
// or top to bottom. Each step card shows its title and body verbatim (the
// renderer wraps them to the card width), and the card height grows to the
// longest step, so long custom wording stays inside its card.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_process_');
var shapes = [];
var arrows = [];
var titleW = 1140;
var titleLines = __lines(P.title, titleW, 28);
shapes.push(__text(pre + 'root', X, Y, P.title, 28, titleW));
var B = Y + titleLines * 40 + 24;
var n = P.steps.length;
var i;
function stepLines(step, width) {
  return __lines(step.title, width, 17) + __lines(step.body, width, 17);
}
function stepText(step) {
  return step.title + '\n' + step.body;
}
if (P.layout === 'vertical') {
  var vy = B + 8;
  for (i = 0; i < n; i++) {
    var vtext = stepText(P.steps[i]);
    var vlines = stepLines(P.steps[i], 680 - 48);
    var vcardH = Math.max(124, vlines * 24 + 32);
    shapes.push({ id: pre + 'num' + i, kind: 'ellipse', at: [X + 8, vy + vcardH / 2 - 24], box: [48, 48], label: String(i + 1), fill: P.accent, color: P.accent, text_color: '#ffffff', font_size: 20 });
    shapes.push({ id: pre + 'step' + i, kind: 'rect', at: [X + 80, vy], box: [680, vcardH], label: vtext, fill: '#ffffff', color: P.accent, font_size: 17 });
    if (i > 0) { arrows.push({ id: pre + 'a' + i, from: pre + 'step' + (i - 1), to: pre + 'step' + i }); }
    vy = vy + vcardH + 28;
  }
} else {
  var totalW = 1140;
  var gap = n > 4 ? 56 : 104;
  var cw = n > 0 ? (totalW - (n - 1) * gap) / n : 0;
  if (cw > 340) { cw = 340; }
  if (cw < 150) { cw = 150; }
  var rowW = n * cw + (n - 1) * gap;
  var startX = X + (totalW - rowW) / 2;
  if (startX < X) { startX = X; }
  var maxLines = 1;
  var texts = [];
  for (i = 0; i < n; i++) {
    texts.push(stepText(P.steps[i]));
    var lines = stepLines(P.steps[i], cw - 48);
    if (lines > maxLines) { maxLines = lines; }
  }
  var cardH = maxLines * 24 + 32;
  if (cardH < 176) { cardH = 176; }
  if (cardH > 380) { cardH = 380; }
  for (i = 0; i < n; i++) {
    var cx = startX + i * (cw + gap);
    shapes.push({ id: pre + 'num' + i, kind: 'ellipse', at: [cx + cw / 2 - 24, B + 4], box: [48, 48], label: String(i + 1), fill: P.accent, color: P.accent, text_color: '#ffffff', font_size: 20 });
    shapes.push({ id: pre + 'step' + i, kind: 'rect', at: [cx, B + 68], box: [cw, cardH], label: texts[i], fill: '#ffffff', color: P.accent, font_size: 17 });
    if (i > 0) { arrows.push({ id: pre + 'a' + i, from: pre + 'step' + (i - 1), to: pre + 'step' + i }); }
  }
}
canvas.shapes({ shapes: shapes, arrows: arrows });
