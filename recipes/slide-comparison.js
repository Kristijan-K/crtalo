// Slide comparison: a slide with two option cards side by side, bulleted
// points inside each under the option title, and an optional verdict band
// across the foot. Card titles and points are separate text lines inside the
// cards (not the card's own centred label); the points step down a font size
// before they would spill past the card, and the cards shrink to make room
// for a verdict estimated at more than one line.
var X = P._at[0];
var Y = P._at[1];
var W = P.slide_w;
var H = P.slide_h;
var pre = __pre(P._prefix || 'r_compare_');
function ptsText(list) {
  var s = '';
  for (var i = 0; i < list.length; i++) {
    if (i > 0) { s += '\n'; }
    s += '- ' + list[i];
  }
  return s;
}
function ptsLines(list, width, size) {
  var n = 0;
  for (var i = 0; i < list.length; i++) {
    n += __lines('- ' + list[i], width, size);
  }
  return n;
}
var shapes = [];
shapes.push({ id: pre + 'root', kind: 'rect', at: [X, Y], box: [W, H], fill: '#ffffff', color: '#ced4da' });
shapes.push({ id: pre + 'bar', kind: 'rect', at: [X, Y], box: [W, 12], fill: P.accent, color: P.accent });
var titleW = W - 96;
var titleLines = __lines(P.title, titleW, 32);
shapes.push(__text(pre + 'title', X + 48, Y + 34, P.title, 32, titleW));
var cardY = Y + 34 + titleLines * 46 + 20;
var verdictH = 0;
var verdictText = '';
if (P.verdict) {
  verdictText = P.verdict;
  verdictH = Math.max(58, __lines(P.verdict, W - 132, 20) * 29 + 24);
}
var cardBottom = Y + H - 32 - (verdictH ? verdictH + 16 : 0);
var cardH = cardBottom - cardY;
if (cardH < 140) { cardH = 140; }
var cardW = (W - 144) / 2;
var rx = X + 96 + cardW;
var ptsSize = 19;
while (ptsSize > 13) {
  var cap = Math.max(1, Math.floor((cardH - 86) / (ptsSize * 1.4)));
  if (ptsLines(P.left_points, cardW - 48, ptsSize) <= cap && ptsLines(P.right_points, cardW - 48, ptsSize) <= cap) { break; }
  ptsSize = ptsSize - 1;
}
shapes.push({ id: pre + 'left', kind: 'rect', at: [X + 48, cardY], box: [cardW, cardH], fill: '#e7f5ff', color: P.accent });
shapes.push({ id: pre + 'right', kind: 'rect', at: [rx, cardY], box: [cardW, cardH], fill: '#fff4e6', color: P.accent });
var leftTitleLines = __lines(P.left_title, cardW - 48, 22);
var rightTitleLines = __lines(P.right_title, cardW - 48, 22);
shapes.push(__text(pre + 'lefttitle', X + 72, cardY + 18, P.left_title, 22, cardW - 48));
shapes.push(__text(pre + 'righttitle', rx + 24, cardY + 18, P.right_title, 22, cardW - 48));
shapes.push(__text(pre + 'leftpts', X + 72, cardY + 18 + leftTitleLines * 32 + 12, ptsText(P.left_points), ptsSize, cardW - 48));
shapes.push(__text(pre + 'rightpts', rx + 24, cardY + 18 + rightTitleLines * 32 + 12, ptsText(P.right_points), ptsSize, cardW - 48));
if (P.verdict) {
  shapes.push({ id: pre + 'verdict', kind: 'rect', at: [X + 48, Y + H - 32 - verdictH], box: [W - 96, verdictH], label: verdictText, fill: P.accent, color: P.accent, text_color: '#ffffff', font_size: 20 });
}
canvas.shapes({ shapes: shapes });
