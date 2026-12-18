# Design guidance skill files

New model-facing references in the Crtalo skill, plus corrections to the short guide and the public docs they must not contradict. No new tools, no new document fields, no UI change: this is guidance text and its registration, verified against the v0.8 APIs already shipped.

## What shipped

Eight new files under `skills/crtalo/`, each registered in `src/canvas_api/skill.rs` (`FILES`) so they are served as MCP resources at `crtalo://skill/<file>`, installed into every agent's skills folder by `crtalo install` (shared copy + `VERSION`), and readable by the editor agent with `read_skill`. `SKILL.md` dispatch points at each one; a test fails if a skill file is not listed there or not in `FILES`.

| File | Covers |
|---|---|
| `composition.md` | Focal point, balance, grouping, margins, depth/far-to-near, reading path |
| `typography.md` | Hand `letter` vs typeset `text`/labels, hierarchy, fitting words in boxes |
| `layout.md` | Grid, gaps, `layout_align` vs `tidy`, lanes/frames/scenes placement |
| `presentations.md` | One message per slide, scene framing/timing/transitions, intros, rehearsal |
| `automation.md` | When to batch, normal-tool batching vs `script`, partial-state recovery |
| `quality-review.md` | The look → warnings → fix loop, per-kind checks, adversarial checks, reporting |
| `live-editing.md` | Headless vs editor vs live: scope, modes, claims, `read_skill`/`set_mode`, no-session-tool rules |
| `performance.md` | Stroke/element budgets, read/render costs, fill/export costs, slow-result fixes |

`src/canvas_api/guide.md` (the `crtalo://guide/drawing` resource) was corrected where it offered the retired `brush` value: highlights and bold outlines now say `ink`, and the brush list names only the offered brushes (`ink`, `pencil`, `marker`, `highlighter`), noting the retired value still loads from old files and draws as ink but must never be sent. The guide stays under its 120-line test budget.

Public docs corrected against the sources: `docs/privacy.md` (full editor tool set instead of "three tools", per-agent session handling, generated-image sends, MCP-prompt locality, service origin/job-interruption detail, live switch not saved, embedded-vs-sidecar image storage), `docs/limitations.md` (lane move/reorder tools, ordinary-vs-ERD table field IDs, precise embedded/legacy image behaviour, new script-sidecar and prompts/live-scope limits), `docs/agents.md` (full canvas tool set alongside `create_drawing`, per-agent run folders, script bundle/headless-only detail, MCP prompts section, live scope/claims, job-folder script sidecars), `docs/files.md` (v1/v2/v3 and sidecar migration, history file naming, job-folder contents, shared skill copy, script-engine bundle, live registrations, runtime temporaries, 7331-vs-7332 ports, newer-build behaviour).

## Usage

Headless chats load the skill (or read `crtalo://skill/SKILL.md`, then the named file). The editor agent reads the same files in-window:

```json
crtalo.skill('quality-review.md')
```

Headless MCP clients can fetch any file as a resource, for example `resources/read` with uri `crtalo://skill/layout.md`. Examples inside the new files use only shipped arguments: `letter`/`text` shapes, `shapes` + bound `arrows`, `layout_align`, `scenes` `set` with `show_for`, and the `script` flowchart from `scripting.md`.

## Limitations

- Guidance only: no tool, schema or document-format change. Later feature-wave contracts (new tools or arguments) are not described here; where those land, these files must be rechecked (below).
- `function-reference.md`, `scripting.md`, `skills/crtalo/examples/`, `README.md`, `docs/features.md` and `docs/keyboard-shortcuts.md` were deliberately not edited (other builders own them). `function-reference.md` remains the exact argument contract; new guidance defers to it.
- Live `wait` is described from the code today: the bridge carries it to the window (`LiveEvent::Open`), but the live handler in `src/app/assist.rs` ignores it and requests a non-queueing claim, so an overlapping live open is refused — while in-app panel jobs (`src/app/jobs.rs`) queue with `queue=true`. (The `canvas_open` schema description still says "queue rather than refuse"; treat the code, not that sentence, as current.) If the live handler learns to queue, `live-editing.md`, `docs/agents.md` and `docs/limitations.md` all need the same sentence changed together.

## Revisit for the new feature wave

When the r9 features land, recheck in this order:

1. `skills/crtalo/function-reference.md` (owner: later agent) — every new tool/argument needs its section; `function_reference_documents_every_tool_and_argument_by_called_name` enforces it. Then align `automation.md`, `live-editing.md` and `quality-review.md` examples and tool lists with it.
2. `skills/crtalo/scripting.md` and `examples/` (later agents) — if `script` gains contracts, update the worked session/recovery text and add a validated example; `automation.md` summarises it and must not drift.
3. `src/canvas_api/schema.rs` — `EDITOR_PREFACE` names example skill files for `read_skill` (illustrative, but keep the examples valid), and `instructions()` text plus its tests if profiles change. `prompts()` additions must be mirrored in `docs/agents.md` and `docs/privacy.md`.
4. `src/canvas_api/guide.md` — keep under 120 lines; prefer pointing at a skill file over adding rules. Recheck brush/hand/font offers against `scene.rs` (`Brush::OFFERED`) whenever they change.
5. `docs/files.md`, `docs/limitations.md`, `docs/privacy.md` — any new sidecar file, document version, `requires` feature tag, runtime folder or endpoint port needs a row/bullet in the same change.
6. `skills/crtalo/SKILL.md` + `src/canvas_api/skill.rs` — adding or renaming a skill file requires both, or `skill_md_points_to_every_reference_file` / `the_folder_and_the_served_files_are_the_same` fail. Renaming also breaks `read_skill` and resource URIs clients may have saved.
7. Brushes: if a new brush is offered or the retired `brush` stops being accepted on load, update `hand-drawing.md` (later owner), `guide.md`, `typography.md` and `performance.md` together — they currently all say the same thing.
