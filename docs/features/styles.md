# Styles

A style is a short written guide to how a drawing should look: the line, the brush, the colour, the light, the colours of diagrams, the words and the composition. The AI reads it before it draws, so a set of drawings can share one look without repeating it in every prompt.

A style is guidance only. Crtalo does not enforce it, and it is not saved in a drawing. Each request chooses a style (an Ask AI run, or an agent chat over MCP), and the request wins wherever it differs from the style.

Every style is made from a **style board**: an ordinary Crtalo drawing with example elements, numbered pins with notes, and sticky notes for the AI. Saving the board compiles it into a Markdown file, `style.md`, which is what the AI reads.

## The default style

Crtalo ships one style, **Default**. It is built into the app, and it is the look Crtalo draws in when no other style is named: a felt-marker sketch over ink with light pencil construction, one light source, and clean diagrams in four hues. It can be read and duplicated, but not edited. To change it, duplicate it (Alt+D in Styles mode) and edit the copy.

### Make a style the default

Ask AI and agents read the **default style** when a request names no style. It is the built-in Default until you choose another. To choose one, open Styles mode, select the style and press **Alt+S**, or run the palette command **Set default style**. The row then shows a `default` badge, Ask AI's style picker opens on it for each new ask, and an agent reads it with `crtalo.style()`. Alt+S on the default says it already is. Alt+S on the built-in row puts the built-in default back.

Over MCP, `return crtalo.styles.set_default({slug: 'blueprint'})` does the same and answers `{default, name}`. It writes to the styles folder, so it is refused inside a drawing run. An agent should call it only when the person asks to make a style their default. `{slug: 'default'}` puts the built-in back.

The choice is kept in `settings.json` in the styles folder, as `{"default": "blueprint"}`. Deleting the default style resets the default to Default, and a default that no longer exists is ignored. A symlinked `settings.json` is refused, as the other style files are. A style must be compiled before it can be the default: Alt+S and `set_default` refuse one with no `style.md` ("<name> isn't compiled yet. Save & compile its board first."), and if a default's `style.md` is deleted by hand, Crtalo uses Default until it is compiled again.

## Making a style

1. Open the command palette with Ctrl+Shift+P, press **Shift+Tab** once to **Styles** (Commands → Styles), and choose **New style…**. Type a name. Crtalo creates the style from the starter board and opens its board in the window.
2. Rename the board, then replace each example with your own. Keep one section per kind of thing you want to describe.
3. Write each pin's note as text in the same group as the pin. The note says what the example shows, for example "Pin 2: the outline is one long stroke that closes at its start".
4. Use the sticky notes for anything the AI should know that does not fit a section.
5. Add Do and Don't areas: a rectangle or frame labelled **Do**, and one labelled **Don't**, each holding the examples that belong there.
6. Click **Save & compile** on the **Style board** bar along the bottom of the window. To compile without sending the board to the AI, click **Rules only** beside it instead.

The starter board is titled **New style**, with the subtitle "Rename this board, replace each example, and write a note on each pin. Pin notes become rules in style.md." It lays out six sections in two rows of three: **Lines & brushes**, **Stages** and **Colour** on the top row; **Diagrams**, **Text** and **Composition** below. Each section has its heading, one example drawing and a numbered pin (1 to 6) with a placeholder note beside it, such as "Describe the line: brush, size, colour". The bottom row, **Notes for AI**, holds one yellow sticky, "Write a general rule for the AI here", beside an empty **Do** box and an empty **Don't** box. Replace the examples and the placeholder notes, and fill the Do and Don't boxes with examples of your own.

The style board is a normal drawing. You can draw on it, move things, undo and save it like any other drawing, and it lives in the styles folder (see below).

### Save & compile

The **Style board** bar runs along the bottom edge of the window. It shows `Style board · <name>`, **Rules only**, **Save & compile**, and the line:

> Save & compile sends this board to the AI agent for the AI pass. Rules only compiles locally and sends nothing.

**Save & compile** saves the board and compiles it in two passes:

- **Rules pass.** Crtalo reads the board and writes `style.md` from it: one section per heading, the pin notes, the sticky notes under **Notes for AI**, and the Do and Don't lists. A specimen's kind, colour, size and label are written as short factual lines. This pass always runs, and it needs nothing else.
- **AI pass.** When the Crtalo service is running, the service then starts the AI pass in the background on its AI agent, the one Ask AI uses, and answers at once. The board is sent to that configured AI agent as the drawing, together with the rules-pass text, and the agent writes the finished guide as one Markdown card, `style_md`. The service checks the card (not empty, at most 16 KiB, with a heading) and keeps it as `style.md` by `ai`. If the agent cannot start, the pass fails, or the board changes while it runs, the rules-pass file stays and `error` says why.

The bar shows `Compiling…`, then `Compiled (rules) · AI pass running…` once the initial rules response lands. It keeps tracking the background pass and updates to `Compiled (AI)` when the AI writes `style.md`, or shows the error while the rules-pass file stays. A late result for a board you already switched away from is ignored.

**Rules only** saves the board and runs only the deterministic rules pass locally. It does not call the service and sends nothing to the AI; its line reads `Compiled (rules) · local rules only; board not sent to AI`. If the service is not running, **Save & compile** also falls back to the local rules pass, and the status line says that the AI pass needs the Crtalo service.

Compile answers `{slug, by, bytes, ai, job?}`: `ai` is `started` when the AI pass began, `already running` when one is still running for this style (one pass per style at a time), or `off` with `ai: false`. `job` is optional: it is `style:<slug>` when `ai` is `started` or `already running`, and is omitted when `ai` is `off`. `crtalo.styles.list()` shows the result: `compiling` is true while a pass runs (a mark older than an hour, left by a crash, is ignored), `error` is the last failure, and `by` says who wrote `style.md`.

A style is **stale** when its board has changed since it was last compiled, or when `style.md` is missing. The palette shows a `needs compile` badge until you compile it again.

## Using a style

- **Ask AI.** The Ask AI prompt has a **Style** picker beside the scope. It lists Default and your styles, and each new ask starts with the default style: Default until you choose another. Pick a style there and the prompt adds one line naming it, so the agent reads that style before it draws.
- **Command palette.** In Styles mode, Enter on a style opens Ask AI with that style already chosen.
- **Agents over MCP.** An agent reads the default style with `crtalo.style()`, another style with `crtalo.style('<slug>')`, and lists them with `crtalo.styles.list()`, whose answer also names the default's slug. A drawing opened with a style names it in its answer:

```js
// service-level run: open a drawing that should follow the blueprint style
return crtalo.open({ title: 'Cache layers', brief: 'three cache layers, one diagram', folder: '<working directory>', mode: 'diagram', style: 'blueprint' });
```

  The answer has `style: {slug, name, read: "crtalo.style('blueprint')"}`. The agent then runs `return crtalo.style('blueprint')` and follows the guide. Nothing is stored on the drawing.

## Where the files live

| Path | What it is |
|---|---|
| `<data dir>/styles/<slug>/board.rune-canvas.json` | The style board, an ordinary drawing file |
| `<data dir>/styles/<slug>/style.md` | What the AI reads, written by compile |
| `<data dir>/styles/settings.json` | The default style, `{"default": "<slug>"}`, set by Alt+S or `crtalo.styles.set_default`. Missing means the built-in Default |
| `<data dir>/styles/<slug>/meta.json` | The style's name, the board's digest, when it was compiled, and whether the rules or the AI wrote `style.md` (with an error, if the AI pass failed) |

The data folder is `~/.local/share/crtalo/` on Linux (see [Files and folders](../files.md)). Set `CRTALO_STYLE_DIR` to use another folder for styles, which is how tests and demos keep their styles apart.

Styles are plain files. You can copy a style folder to another machine, or delete one by hand. Nothing in the styles folder is written by the installer or by an update, so your styles stay when Crtalo updates. The built-in Default always comes from the running version of the app.

The slug is made from the name: lower-case letters, digits and hyphens, up to 48 characters. `default` and `starter` are reserved. A slug already in use gets the next free number (`blueprint-2`).

## What the compiler reads

You do not need to know the file format to make a style, but this is what a board says:

- **A section** is a rectangle or frame that holds at least one other element and has a text at its top, inside its first 70 units. That text is the section's heading. A frame with a label uses the label as its heading. Each element belongs to the smallest section that contains its centre. Elements outside every section are listed under **Other**.
- **A pin** is a numbered pin. Its note is the text in the same group as the pin. The pin's example is the element nearest to it in the same section. An example with no pin is listed as **Example**.
- **Sticky notes** become the **Notes for AI** list, one line each.
- **Do** and **Don't** are rectangles or frames labelled `Do`, `Don't`, `Dont` or `Do not`. Their contents go to the matching list.
- **Text outside every section.** The topmost text is the board's title. The next one becomes the summary, unless the board has a sticky note, which then gives the summary.

## Make a style from a chat

An agent can make a style with the same steps as the app, over MCP:

1. `return crtalo.styles.create({name: 'Ink Sketch'})` makes the style folder and opens its board as a drawing. Pass `from: 'default'` to start from the built-in Default instead of the starter board.
2. Drawing runs on that `id` replace the examples, add pins with notes and stickies, and look between stages.
3. `canvas.finish({summary: 'Ink Sketch style board'})` finishes the board.
4. `return crtalo.export({id, format: 'png'})` exports the board into the style's `export` folder. The agent shows the picture (and its path) to the person.
5. **Ask the person to approve the board before compiling.** Do not compile before they approve. If they ask for changes, go back to step 2 and export again.
6. After the person approves it, `return crtalo.styles.compile({slug: 'ink-sketch'})` writes the rules-pass `style.md` and starts the background AI pass. The answer's `by` is `rules`; when the AI pass starts, `ai` is `started` and `job` is `style:ink-sketch` (when `ai: false`, `ai` is `off`, `job` is omitted and nothing is sent to the AI). While the AI pass runs, `crtalo.styles.list()` shows `compiling: true`; poll it until `compiling` is false. Then `error` names why an AI pass failed (the rules-pass file stays), and `by` says who wrote `style.md` (`rules` or `ai`).
7. `return crtalo.style('ink-sketch').markdown` shows the final `style.md` to the person.

To change a style later, `return crtalo.styles.open({slug: 'ink-sketch'})` opens its board again. The default cannot be opened; copy it instead. The steps are in the crtalo skill's `styles.md`.

## Limits

- `style.md` is capped at 16 KiB. A longer result is cut at a line boundary, and the file ends with a line saying it was cut.
- A board file larger than 16 MiB is refused.
- A style is guidance only. Crtalo does not check a drawing against it, does not change brushes or colours to match it, and raises no warning when a drawing departs from it.
- A style is not saved in a drawing. Opening the drawing later does not bring its style back; name the style again.
- The Default style is read-only. Duplicate it to make changes.

## Limitations

- Styles are personal. There is no shared style library for a project, and no style versions.
- Styles are not enforced, and a style cannot be attached to a drawing.
- The palette shows a style's name and summary only. It does not show pictures of the style.
