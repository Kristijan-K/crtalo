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

Rules:

- `t` is a number: a year (`1990`), a step (`1`, `2`, `3`) or a decimal. Events may come in any order; they are sorted by time.
- Ids are 1 to 40 letters, digits, `_` or `-`. Every lane and track used must be declared with its own line somewhere in the source.
- A track starts once, with `start` or as the new track of a `split`. Nothing may happen to a track before it starts or after it ends or merges. A merge target must be alive at that time.
- A time can be a range `t1-t2`, for `move`, `join`, `leave` and `merge` only. The event happens at `t2`, and its curve runs exactly from `t1` to `t2`. A single negative time is written `-5`; `-10--5` is a range.
- Labels are the rest of the line, up to 120 characters.
- Limits: 30 lanes, 100 tracks, 1000 events, 100,000 characters.

An error names its line, for example `line 7: track ana has not started`. Fix that line and send the call again. Nothing is placed when the source does not parse.

## Example

```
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

## Placing it

Use `place` with `timeline` set to the source. Use `at` for the top-left corner and optionally `box` to scale it:

```json
{"timeline": "timeline\nlane home Home\nlane work Work\ntrack ana Ana\n1990 start ana home Born\n2008 move ana work First job", "at": [80, 80]}
```

A timeline is 760 by 520 units. A timeline with many distinct times is taller. Timelines ignore rotation.

## In the app

Insert ▾ > Timeline places one at the centre of the view and opens its source. Double-click any timeline to edit its source. Ctrl+Enter saves. A source error keeps the editor open and shows its message. Pasting text whose first line is `timeline` makes a timeline.

## Threads style

`style threads` draws each track as a glowing thread rising through time on a night sky, with a bright head at its tip and its name riding above the head. It suits vertical 9:16 videos, so a timeline placed in this style without a `box` is 540 by 960 units. Without any `lane` lines, each track has its own column, in the order the tracks are declared, and a `start` needs no lane:

```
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

In a replay the heads stay near a fixed height and the threads scroll down behind them. Ended tracks keep a dim head. Only ends and explicit events show their labels in this style.

## Moving, sharing a lane and walking together

A move's curve bends sideways from the old lane to the new one and crosses the threads of the tracks it passes. Its height is set by the gap to the track's previous event, and in the threads style it stays between 12 and 40 units, so a move shows close to its time. Use a range such as `16-18 move ivo east` to make the curve run exactly across those two times.

Tracks in one lane walk side by side and never overlap. Each lane has fixed slots, one per track that has ever been in it, so a spot stays empty after its track has left. Nothing jumps sideways to fill it.

`join` makes a track walk beside another. The track keeps `7` units to one side of it, the side it came from, and copies its partner's line, so it follows the partner through the partner's moves. Both sway together in the threads style. Two walking heads close together share one name, such as "Me & Ana". `leave` ends the walk, and the track curves to its own slot in its partner's lane, or to the lane given. A track can walk with one other track at a time. A track that is walking cannot be walked with, and a track that is walked with cannot walk with anyone else. A walk also ends when the partner ends or merges, and the walker carries on straight from where it is. A `move`, `split`, `merge` or `end` of a walking track ends its walk at once, and a move curves it straight to its new lane.

```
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

A timeline replays as a clock. The now line sweeps up the time axis, and each frame shows the timeline as it stands at that time, so every track grows together and the tracks stop at the now line. MP4 export works as for any drawing (see `export-and-replay.md`).
