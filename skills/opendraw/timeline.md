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

Rules:

- `t` is a number: a year (`1990`), a step (`1`, `2`, `3`) or a decimal. Events may come in any order; they are sorted by time.
- Ids are 1 to 40 letters, digits, `_` or `-`. Every lane and track used must be declared with its own line somewhere in the source.
- A track starts once, with `start` or as the new track of a `split`. Nothing may happen to a track before it starts or after it ends or merges. A merge target must be alive at that time.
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

## Replay

A timeline replays as a clock. The now line sweeps up the time axis, and each frame shows the timeline as it stands at that time, so every track grows together and the tracks stop at the now line. MP4 export works as for any drawing (see `export-and-replay.md`).
