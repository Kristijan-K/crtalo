# Styles: reusable art direction for the AI

Status: design agreed 2026-12-17, built on `feat/styles`. This file is the build contract; the user-facing
reference is `docs/features/styles.md`.

## 1. What a style is

A style is a Markdown file of instructions for the AI about how a drawing should look: line, brush, colour,
light, diagram colours, words and composition. It is guidance only:

- Crtalo never enforces it. There are no tokens, no `off_style` warnings and no default brush or colour changes.
- It is not saved in a drawing. A style is chosen per request (an Ask AI run or an MCP chat) and read by the
  agent on demand.
- The request wins where it differs from the style.

Every style is made from a **style board**: an ordinary Crtalo drawing with example elements, numbered pins with
notes, and sticky notes for the AI. Saving a board compiles it into `style.md`.

## 2. Where styles live

| Style | Where | Editable |
|---|---|---|
| `default` (built-in) | Inside the binary: `styles/default/style.md` and `styles/default/board.rune-canvas.json` in the repo, embedded with `include_str!` | No. It can be duplicated. |
| Starter board | Inside the binary: `styles/starter/board.rune-canvas.json`; every new style starts as a copy | n/a |
| A person's styles | `<data dir>/styles/<slug>/` (`~/.local/share/crtalo/styles/` on Linux). `CRTALO_STYLE_DIR` overrides the folder (tests, demos) | Yes |

One style folder:

```
<data dir>/styles/<slug>/
  board.rune-canvas.json   the style board (an ordinary drawing file)
  style.md                 what the AI reads; written by compile
  meta.json                {name, board_digest, compiled_at, by: "rules" | "ai", error?}
```

- `slug` is `[a-z0-9-]{1,48}` made from the name; `default` and `starter` are reserved. A taken slug gets the
  next free suffix (`blueprint-2`).
- The styles folder, a style folder and every file in it must be a real file or directory: a symlink is refused,
  as for shared templates.
- `style.md` is capped at 16 KiB (compile truncates at a line boundary and ends with a line saying it was cut);
  a board file over 16 MiB is refused.
- The default style is kept in `<styles dir>/settings.json` as `{"default": "<slug>"}`. A missing file, a slug that names no style, or a symlinked file means the built-in `default`. Deleting the default resets the file.
- Nothing in `<data dir>/styles/` is written by the installer or by an update, so a person's styles survive
  updates. The built-in default always comes from the running binary.

## 3. Compile: board to style.md

Compile is two passes. The first is deterministic and always runs; the second is the AI pass and runs only in the
headless service when an AI agent is configured.

### 3.1 Rules pass (deterministic, `styles::compile_board`)

Reads the board `Document` and writes Markdown with this shape:

```markdown
---
name: <style name>
summary: <first sticky note, or the board subtitle, one line>
compiled_by: rules
---

# <style name>

## <Section heading>            (one per section, in reading order: top to bottom, then left to right)
- Pin <n>: <note text> (on <specimen description>)
- <any other text in the section that is not the heading>
- Example: <specimen description>   (one per specimen not already named by a pin)

## Notes for AI
- <every sticky note's text>

## Do
- <specimens and texts inside a rect or frame labelled "Do">

## Don't
- <specimens and texts inside a rect or frame labelled "Don't" / "Dont" / "Do not">
```

Definitions:

- **Section**: a `rect` or `frame` that contains at least one other element and has a `text` element whose box lies
  inside the section's top 70 units. That text is its heading. A `frame` with a `label` uses the label. An element
  belongs to the smallest section whose box contains its centre. Elements in no section go under `## Other`.
  Do / Don't rects are not sections; their contents go to `## Do` / `## Don't`.
- **Pin**: an element with `pin: true`; its number is its `label`. Its **note** is the `text` element in the same
  `group` (pins and notes share a group; see `src/canvas_api/pins.rs`). Line breaks in a note are joined with a
  space. A pin with no note is listed as `Pin <n>` with no text.
- **The pin's specimen**: the nearest element to the pin's centre in the same section that is not a pin, a note, a
  heading, a sticky, or the section itself.
- **Specimen description** (short, factual, from the element): kind; for freehand `brush`, stroke colour, stroke
  width and fill / fill style when set; for shapes stroke, fill, text colour, font size, hand when not clean, and
  the label in quotes; for text the font size and the label in quotes; for arrows route and dash. Example:
  `freehand, brush ink, #1e1e1e, size 5`.
- A text that starts with `Pin <n>.` (a legend, as on the default board) is listed as written.
- Text outside every section: the topmost text is the board's title and is not listed; the next one, if any, is the
  subtitle and becomes `summary` when there is no sticky.

### 3.2 AI pass (headless service only)

`crtalo.styles.compile({slug, ai})` (`ai` defaults to true) runs the rules pass, answers at once with `ai: "started"` and `job: "style:<slug>"`, and runs the AI pass on a thread (`compile` and `compile_with` in `src/canvas_api/headless/service_styles.rs`). The pass uses the agent `prompt_document` uses: `run_agent` in `src/service.rs`, with the same client and lock. It reads the board (`styles::board_snapshot`) and sends it as the document, with the prompt (`STYLE_PROMPT`) filled with the style's name and the rules-pass Markdown. The agent returns the board with one Markdown card, element id `style_md`.

The pass takes that card's text and checks it: not empty, at most 16 KiB, and a heading line. It then checks that the board's digest is the one it read, and writes the card as `style.md` with `by: "ai"` (`styles::write_markdown`). Any failure (no card, a bad card, a board changed during the pass, an agent error) keeps the rules-pass file and stores the message in meta.json `error`. The pass sets `compiling_since` in meta.json while it runs, and a success or a failure clears it. A mark older than an hour is ignored, so a crash does not leave a style compiling. A compile that succeeds clears `error`.

One pass runs per style in the process: a second compile answers `ai: "already running"` with the same `job` and starts nothing. `ai: false` answers `ai: "off"` and starts nothing. Tests inject a fake agent (`compile_with`), and the test build's default agent fails at once, so no test calls a real agent.

## 4. Script functions (service)

All are service functions in `registry::SERVICE_FUNCTIONS`, bound on both engines, documented in the generated
`skills/crtalo/functions.md`, each with a service-level test.

| Function | Effect | Answer |
|---|---|---|
| `crtalo.styles.list()` | read | `{default, styles: [{slug, name, builtin, summary, compiled, stale, by, compiling, error, is_default}]}`, `default` first, then by name; `default` is the default style's slug |
| `crtalo.style()`, `crtalo.style(slug)` or `crtalo.style({slug})` | read | `{slug, name, builtin, markdown, is_default}`. With no argument it is the default style the person chose (the built-in one unless they set another); an unknown slug errors with the list of slugs. Also callable in drawing runs and in editor-agent (scoped) runs, like `crtalo.skill` |
| `crtalo.styles.create({name, from})` | outside | `{slug, name, id, revision, mode, board, canvas, next}`: makes the style folder with its board (the starter, or a copy of `from`: `'default'` or a slug) and opens the board as a drawing in draw mode. `board` is the board file's path; the drawing's location is the style's folder (`location.json` has `style`), so its edits save to the board file and its exports go to `<styles dir>/<slug>/export/`. A `crtalo.export` answer has an absolute `path` and no `relative_path`. Refused inside a drawing run. |
| `crtalo.styles.open({slug})` | outside | The same answer as `create`, for an existing style's board. Reopening a style gives its existing drawing id. Refuses `default`: "Default can't be edited; crtalo.styles.create({name, from:'default'}) makes a copy." |
| `crtalo.styles.set_default({slug})` | outside | `{default, name}`: makes a style the default that Ask AI and agents read when no style is named, kept in `settings.json`. `default` puts the built-in back. An unknown slug is refused with the list. Refused inside a drawing run |
| `crtalo.styles.compile({slug, ai})` | outside | `{slug, by, bytes, ai, job?}`: `ai` is `started`, `already running` or `off`; `job` is `style:<slug>` unless `ai` is off; refuses `default` |
| `crtalo.open({..., style})` | outside (existing) | with `style`, the answer adds `style: {slug, name, read: "crtalo.style('<slug>')"}`. Nothing is stored on the drawing; an unknown slug is refused with the list |

`stale` is true when the board's digest differs from `meta.json`'s `board_digest`, or `style.md` is missing.

## 5. The app

### 5.1 Command palette: Styles mode

A fourth mode after Templates (Tab cycles Commands, Find, Templates, Styles). Rows:

- **Default** (built-in), then the person's styles by name. Each row shows the name, the summary, and a badge:
  `built-in`, `needs compile` (stale) or nothing. The default style also shows a `default` badge.
- **New style…** asks for a name (like Save as template), creates `<slug>/board.rune-canvas.json` from the starter
  board, and opens it in the window through the guarded open path.
- Keys: **Enter** opens Ask AI with that style chosen; **Alt+S** makes the row the default style (5.4); **Alt+E** opens the board (a person's style only; on Default
  the status line says it cannot be edited and offers Alt+D); **Alt+D** duplicates the style (Default's board
  included) into a new style and opens it; **Alt+Delete** deletes a person's style on a second press.
- Palette commands with the same effect: "New style…", "Duplicate style", "Edit style board", "Delete style", "Set default style".

### 5.2 Style board window

When the window's document is `<styles dir>/<slug>/board.rune-canvas.json`, a slim **Style board** bar along the
bottom edge of the window shows `Style board · <name>`, **Rules only**, **Save & compile**, and a disclosure that
Save & compile sends the board to the AI agent while Rules only compiles locally and sends nothing. Save & compile
saves the board, then asks the running headless service to run `crtalo.styles.compile({slug})`; when the service is
not running it runs the rules pass locally and the status line says the AI pass needs the Crtalo service. The bar
shows `Compiling…`, then `Compiled (rules) · AI pass running…`, follows the background AI pass through
`crtalo.styles.list()` without stale updates from a board you left, and ends at `Compiled (AI)` or the error.
**Rules only** saves and runs the local rules pass alone. `compile` answers `job` only when the AI pass runs.

### 5.3 Ask AI style picker

The Ask AI prompt gets a **Style** picker beside the scope, listing Default and the person's styles. Each new ask starts with the default style (Default until the person chooses another); Enter on a palette style preselects it. The chosen slug rides on `ai::Request`
(`style: Option<String>`), and the prompt text gets one line:

`Style: <name>. Read it before drawing with crtalo.style('<slug>') and follow it; the request wins where they differ.`

### 5.4 The default style

Ask AI and agents read the default style when a request names none. It is the built-in `default` until a person chooses another:

- **Alt+S** on a row in Styles mode makes it the default. The status line says so; Alt+S on the current default says it already is. The palette command **Set default style** opens Styles mode with that hint.
- The row shows a `default` badge. The Ask AI picker marks the default entry (`Blueprint · default`) and opens on it for each new ask.
- `crtalo.styles.set_default({slug})` does the same for an agent (4). Only an agent asked by the person to make a style the default calls it.
- The choice is kept in `<styles dir>/settings.json`. Deleting the default resets it to `default`.

## 6. The skill

The art rules (stages and order as taste, line sizes, brush choice, colour, light, diagram palette and spacing,
type hierarchy, composition) move out of `hand-drawing.md`, `composition.md`, `typography.md` and `diagrams.md` into
`styles/default/style.md`. The skill keeps the mechanics (function arguments, warnings, how fills stack) and says,
in `SKILL.md` and each of those files: read the style first with `crtalo.style()` (the default style the person chose), or the style the person
or prompt names. `EDITOR_PREFACE` and `HEADLESS_INSTRUCTIONS` in `src/canvas_api/schema.rs` say the same in one
sentence.

## 7. Not in this change

Project-shared styles, style versions, enforcing a style, attaching a style to a drawing, and pictures of a style
in the palette beyond its summary.
