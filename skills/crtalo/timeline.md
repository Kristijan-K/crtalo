# Timelines

A timeline shows a life, a project or a history over time. Lanes are columns (Home, School, Work, or Team A and Team B). Tracks are people or systems, drawn as coloured lines inside a lane. A track can move to another lane, split into a new track, merge into another, or end. Events are labelled dots on a track. Time runs up the page by default, earliest at the bottom. In the replay a clock sweeps the time axis and every track grows at the same moment.

Use a timeline for a story across time. For a flowchart or architecture, use `diagrams.md` or `architecture.md`.

## Source

The source is plain text, one statement per line. `//` starts a comment line, and blank lines are ignored. The first line may be `timeline`.

| Line | Meaning |
|---|---|
| `direction up` or `direction down` | Which way time runs. Up is the default. |
| `style chart` or `style threads` | How it is drawn. Chart is the default (see Threads style below). |
| `lane <id> <label>` | A column. |
| `track <id> [#rrggbb] <label>` | An entity. Without a colour, tracks take the next of eight default colours. |
| `<t> start <track> <lane> [label]` | The track begins in the lane. |
| `<t> event <track> [label]` | A dot on the track. |
| `<t> move <track> <lane> [label]` | The track moves to another lane. |
| `<t> split <track> <new> [<lane>] [label]` | `new` branches off `track` at time `t`. With no lane id the new track stays in the parent's lane. |
| `<t> merge <track> <into> [label]` | The track joins `into` and ends. |
| `<t> end <track> [label]` | The track ends with a short bar. |
| `<t> join <track> <other> [label]` | The track walks beside `other` from `t`, on the side it came from, and goes on moving with it. |
| `<t> leave <track> [<lane>] [label]` | The track stops walking and goes its own way: to its own slot in the lane of the track it walked with, or to `lane`. |
| `<t> milestone <track> [@id] [label]` | A diamond on the track at `t`, labelled. Milestones are for a moment that matters, such as a first job. |
| `<t> milestone * [@id] [label]` | A line across the whole drawing at `t`, labelled, for an event that touches every lane, such as a pandemic. |

Rules:

- `t` is a number: a year (`1990`), a step (`1`, `2`, `3`) or a decimal. Events may come in any order; they are sorted by time.
- Ids are 1 to 40 letters, digits, `_` or `-`. Every lane and track used must be declared with its own line somewhere in the source.
- A track starts once, with `start` or as the new track of a `split`. Nothing may happen to a track before it starts or after it ends or merges. A merge target must be alive at that time.
- A time can be a range `t1-t2`, for `move`, `join`, `leave` and `merge` only. The event happens at `t2`, and its curve runs exactly from `t1` to `t2`. A single negative time is written `-5`; `-10--5` is a range.
- Labels are the rest of the line, up to 120 characters.
- Limits: 30 lanes, 100 tracks, 1000 events, 100,000 characters.
- A milestone's track must be alive at its time. `milestone *` needs no track.

An error names its line, for example `line 7: track ana has not started`. Fix that line and send the call again. Nothing is placed when the source does not parse.

## Example

```text
timeline
lane home Home
lane school School
lane work Work
track ana #e03131 Ana
track ivo #1971c2 Ivo
1990 start ana home Born
1996 move ana school School
2008 move ana work First job
2012 split ana ivo work Ivo joins
2019 move ivo home Leaves
2024 end ivo Retires
2025 event ana Promotion
```

## Milestones

A milestone marks a moment with a label. On a track it is a diamond on that track's line. With `*` it is a dashed line across the whole timeline, labelled at its right end, and its time appears on the axis.

```text
2008 milestone ana @job First job
2016 milestone ana @lead Team lead
2020 milestone * @covid Pandemic
```

The id after `@` names the milestone. It must be unique in the timeline, and a repeated id is an error that names both lines. Without one, the id is a slug of the label (`First job` becomes `first-job`), and a repeat gets `-2`, `-3` and so on. With no label either, it is `m` followed by the milestone's number in time order: `m1`, `m2` and so on. Ids are 1 to 40 letters, digits, `_` or `-`.

### Arrows to a milestone

An arrow can start or end on a milestone. Give the end the timeline's id and the milestone's id as `mark`:

```js
canvas.shapes({ arrows: [{ id: 'job_link', from: { id: 'life', mark: 'job' }, to: 'shot1' }] });
```

The arrow meets the milestone exactly. A milestone the replay has not reached yet, or one that has scrolled out of a threads timeline, is not drawn, so its arrow is not either. An unknown `mark` is an error that lists the timeline's milestones.

### The replay pauses at a milestone

An arrow that ends on a milestone brings in its other end, the note or picture there, and that element's children. In the replay the clock runs to the milestone and the arrow is traced first, at twice the hand's pace. Then the other end pops in whole over about a third of a second, with the pen gliding along its top edge, and the clock holds for a moment before it goes on. The timeline stays at the milestone's time during the pause. The pause is longer than the arrow alone, because the pen travels between these parts. The final frame is the finished drawing. Drawings without milestone arrows replay as before.

### Callouts from milestones

A callout can start on a milestone. In the editor, drag a Callout from near a milestone (within about 24 units): it starts on that milestone instead of at a fraction of the box. From a program, give `on` the timeline and `mark` the milestone's id, instead of `at`, `line`, `row` or `point`:

```js
canvas.callouts({ callouts: [
  { on: 'life', mark: 'job', to: 'shot1' },
  { on: 'life', mark: 'lead', note: 'Promoted to team lead' },
] });
```

The arrow starts on the milestone in the final picture, and its note is placed beside that spot without covering anything, sliding along the nearest edge of the timeline when that edge is blocked. `to` binds the arrow to an existing element such as a screenshot. An unknown `mark` is an error that lists the timeline's milestones. `mark` needs `on` to be a timeline or a chart, and cannot be combined with `at`, `line`, `row` or `point`. A chart's data points are marks too; see `charts.md`.

## Placing it

Use `canvas.place` with `timeline` set to the source. Use `at` for the top-left corner and optionally `box` to scale it:

```js
canvas.place({ timeline: 'timeline\nlane home Home\nlane work Work\ntrack ana Ana\n1990 start ana home Born\n2008 move ana work First job', at: [80, 80], element_id: 'life' });
```

A timeline is 760 by 520 units. A timeline with many distinct times is taller. Timelines ignore rotation.

## Editing it in place

Use `canvas.timeline_edit` to change lanes, tracks and events without replacing the whole source or losing the element's id, box, style and milestone arrows. It takes the timeline's `element_id`, and either `ops` or a whole new `source`. The ops are applied in order and checked after each one; a step that would leave the timeline invalid refuses the whole call and changes nothing.

| Op | What it does |
|---|---|
| `add_lane`, `set_lane`, `remove_lane` | Add a lane from `id` and `label`; rename its `label` (the id stays); remove it. |
| `add_track`, `set_track`, `remove_track` | Add a track from `id`, optional `colour` and `label`; change its label or colour; remove it. |
| `add_event`, `set_event`, `remove_event` | Add a `statement`; replace the event on `line`; remove the event on `line`. |

`line` is the event's 1-based line in the source as the call began, so a list can change one line and remove another without the numbers moving. A milestone an arrow is attached to cannot be removed or renamed: the call names the arrow, and you detach it first. Example:

```js
canvas.timeline_edit({ element_id: 'tl1', ops: [
  { op: 'add_lane', id: 'club', label: 'Club' },
  { op: 'add_event', statement: '2001 start ivo club Joins' },
] });
```

The answer includes the new `source`, its `lanes` and `tracks`, the number of `events`, and the `milestones` still present. See `function-reference.md` for every argument and error.

## In the app

Insert ▾ > Timeline lets you choose the starting number of lanes and tracks, then places it at the centre of the view and opens its source. The defaults are 3 lanes and 2 tracks. Double-click any timeline to edit its source; you can also select it and choose Edit text in the style panel, or press Ctrl+E. Ctrl+Enter saves. A source error keeps the editor open and shows the line and message beside the box. Pasting text whose first line is `timeline` makes a timeline.

Select one timeline and a small bar appears above it. **Edit timeline** opens lane, track and event controls: add a lane, track or event; rename a lane or track label; change a track colour; edit an event statement; or remove any of them. Changes are applied to the source in place, as one undo step, so the timeline keeps its id, box, style, and any arrow bound to a milestone. A change that would remove a milestone an arrow uses is refused with the arrow's id; detach the arrow first, or keep the milestone. **Edit source** opens the whole text for larger rewrites.

The same timeline with milestones, and an arrow that appears at the first job:

```text
timeline
lane home Home
lane work Work
track ana #e03131 Ana
1990 start ana home Born
2008 move ana work First job
2008 milestone ana @job First job
2016 milestone ana @lead Team lead
2020 milestone * @covid Pandemic
2025 event ana Today
```

## Threads style

`style threads` draws each track as a glowing thread rising through time on a night sky, with a bright head at its tip and its name riding above the head. It suits vertical 9:16 videos, so a timeline placed in this style without a `box` is 540 by 960 units. Without any `lane` lines, each track has its own column, in the order the tracks are declared, and a `start` needs no lane:

```text
timeline
style threads
track grandma #8ea2ff Grandma
track mom #ff7aa8 Mom
track me #d4ff5e Me
track dad #7ab8ff Dad
track grandpa #e6e9f2 Grandpa
0 start grandma
0 start mom
0 start dad
0 start grandpa
30 start me Born
62 end grandpa
71 end grandma
80 event mom Retires
```

In a replay the heads stay near a fixed height and the threads scroll down behind them. Ended tracks keep a dim head. Only ends and explicit events show their labels in this style, and milestones: a track milestone is a lighter diamond with its label always up, and a drawing-wide one is a faint dashed line.

## Moving, sharing a lane and walking together

A move's curve bends sideways from the old lane to the new one and crosses the threads of the tracks it passes. Its height is set by the gap to the track's previous event, and in the threads style it stays between 12 and 40 units, so a move shows close to its time. Use a range such as `16-18 move ivo east` to make the curve run exactly across those two times.

Tracks in one lane walk side by side and never overlap. Each lane has fixed slots, one per track that has ever been in it, so a spot stays empty after its track has left. Nothing jumps sideways to fill it.

`join` makes a track walk beside another. The track keeps `7` units to one side of it, the side it came from, and copies its partner's line, so it follows the partner through the partner's moves. Both sway together in the threads style. Two walking heads close together share one name, such as "Me & Ana". `leave` ends the walk, and the track curves to its own slot in its partner's lane, or to the lane given. A track can walk with one other track at a time. A track that is walking cannot be walked with, and a track that is walked with cannot walk with anyone else. A walk also ends when the partner ends or merges, and the walker carries on straight from where it is. A `move`, `split`, `merge` or `end` of a walking track ends its walk at once, and a move curves it straight to its new lane.

```text
timeline
style threads
lane west Split
lane home Zagreb
lane east Vienna
track me #d4ff5e Me
track ana #ff7aa8 Ana
track ivo #7ab8ff Ivo
track kid #ffd166 Kid
0 start me home
0 start ivo home
2 start ana west
16-18 move ivo east Studies abroad
22 join ana me Meets Me
24 move ivo home Comes back
27-28 move me east Job in Vienna
33 start kid east Born
36 join kid me
40 move ivo west Moves to the coast
44-45 move me home Back home
50 leave kid Own way
60 end ivo
```

## Replay

A timeline replays as a clock. Linked milestones (see Milestones) pause it. The now line sweeps up the time axis, and each frame shows the timeline as it stands at that time, so every track grows together and the tracks stop at the now line. MP4 export works as for any drawing (see `export-and-replay.md`).
