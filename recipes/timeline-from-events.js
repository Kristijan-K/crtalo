// Timeline from events: build timeline source text from the declared lanes,
// tracks and events, then place it as a native timeline element under a title.
// The parser sorts events by time; the recipe validator checks the track and
// lane references and that the generated source parses before anything runs.
var X = P._at[0];
var Y = P._at[1];
var pre = __pre(P._prefix || 'r_timeline_');
var titleW = 900;
var titleLines = __lines(P.title, titleW, 28);
var lines = ['timeline'];
var i;
for (i = 0; i < P.lanes.length; i++) {
  lines.push('lane ' + P.lanes[i].id + ' ' + P.lanes[i].label);
}
for (i = 0; i < P.tracks.length; i++) {
  lines.push('track ' + P.tracks[i].id + ' ' + P.tracks[i].colour + ' ' + P.tracks[i].label);
}
for (i = 0; i < P.events.length; i++) {
  var ev = P.events[i];
  var line = String(ev.time) + ' ';
  if (ev.verb === 'start') {
    line += 'start ' + ev.track + ' ' + ev.lane + ' ' + ev.label;
  } else if (ev.verb === 'move') {
    line += 'move ' + ev.track + ' ' + ev.lane + ' ' + ev.label;
  } else if (ev.verb === 'event') {
    line += 'event ' + ev.track + ' ' + ev.label;
  } else if (ev.verb === 'end') {
    line += 'end ' + ev.track + ' ' + ev.label;
  } else {
    line += 'milestone ' + (ev.track && ev.track !== '*' ? ev.track : '*') + ' ' + ev.label;
  }
  lines.push(line);
}
canvas.shapes({
  shapes: [
    __text(pre + 'root', X, Y, P.title, 28, titleW)
  ]
});
canvas.place({ timeline: lines.join('\n'), at: [X, Y + titleLines * 40 + 16], box: [880, 540], element_id: pre + 'timeline' });
