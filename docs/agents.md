# AI and agents

[Back to README](../README.md)

Crtalo has two separate AI integrations, and both are optional. The in-app AI panel draws into the open window. OpenCode chats use the Crtalo skill and a separate local MCP service. By default that service draws independent drawings while the editor is open or closed and never changes the open window's document; the exception is a live drawing a chat opens deliberately into a window whose owner allowed it (see **Live drawing from chats** below). The MCP service lists one tool, `script`, and every drawing and session action is a JavaScript function inside it (`canvas.*` for the drawing, `crtalo.*` for opening, exporting and reading, such as `crtalo.create_drawing`, which takes a structured plan written by that model), so neither makes an extra model call; the HTTP API also accepts a prompt, which uses the configured AI settings and can use model credits. Local drawing, saving and export work without either.

The OpenCode tool guide is in `src/canvas_api/guide.md`; the skill that goes with it is in `skills/crtalo/`, and `skills/crtalo/functions.md` lists every function with a runnable example.

## Let your agent install it

Paste this one sentence into a coding agent (OpenCode, Claude Code, Codex, Antigravity or Gemini CLI):

```text
Install Crtalo via https://crtalo.app/skill.md and draw me a sleeping fox
```

The agent reads the setup guide, installs Crtalo, starts the drawing service, connects itself with `crtalo connect`, and draws a check diagram with `crtalo selftest`. The guide is `release/skill.md`, which every release attaches as `skill.md` with its own version. The steps are the same as in [Installing Crtalo](install.md).

## In-app AI panel

Press Ctrl+K near the pointer, the **AI** button, or **Ask AI** on the region or selection bar to open the panel. There is one prompt and one editing agent per request, whichever agent you chose in setup (see **Choose the agent** below): it has every editing tool of the headless MCP service and the Crtalo skill, and it picks the workflow itself (a hand drawing, a diagram, marks over a picture, or a clean-up). It edits through one scoped `script` tool, and that is the only tool it lists. Every editing tool, and every read, look, inspect, `set_mode`, `generate_image` and `finish`, is a `canvas.<tool>(args)` function inside a program (`crtalo.skill(file)` reads a reference file, or one section or part of a large one), one program per stage, so a request takes a handful of calls instead of dozens. `set_mode` and `generate_image` are editor-agent only, and `finish` ends the run. Agent scripting is on by default; set `CRTALO_SCRIPT=0` (or `false`, `off` or `no`) in the editor process to turn it off, and Ask AI's `script` tool follows that setting. The editor's Automation panel (free-form scripts, Ctrl+Alt+A) is hidden in this build (`SHOW_AUTOMATION_UI` is off), so its entry points are not shown; recipes run from Ask AI or the service as usual. Where it works is the only limit: with nothing selected it may change anything and add anywhere on the canvas; with a selection it may change the selected elements and add new ones inside their bounds plus a margin; with a marked region it works inside that region. Each running job shows a dashed frame in its own colour around its area, and jobs whose areas do not overlap run at the same time. The full panel behaviour is in the [feature tour](features.md#ai-in-the-app). Component edits follow the same limit: a selection- or region-scoped run may change instances inside it, but shared master, token or named-style definitions (creating or adopting a master, updating every instance) need an unscoped, whole-canvas run — the job is refused rather than silently widening the selection or region.

Settings (Ctrl+,) shows the configured OpenCode server and provider/model under **AI & models**; **AI & chat setup** is where you choose them. The gear button lists tool-capable models, so the model must support tools. OpenCode handles provider sign-in, and Crtalo does not ask for provider credentials. See [Privacy and security](privacy.md) for what leaves your machine. The panel needs the OpenCode V2 CLI and a running, signed-in OpenCode service.

**Choose the agent.** **AI & chat setup** has an **Agent** button. Each press moves to the next of OpenCode, Claude Code, Codex, Antigravity (`agy`) and Gemini CLI. Crtalo marks the ones whose program it finds on your PATH, but it never runs them to check. There is no switching per prompt: the agent you save is the one the panel runs. The model goes with it. For OpenCode it is `provider/model`. For the others it is that agent's own model name (Claude Code takes `sonnet`, `opus` or `haiku`), and an empty field uses the agent's default. A missing setting means OpenCode, so existing setups keep working.

**What each agent runs.** Every request runs in a fresh session of the chosen agent, with only Crtalo's canvas tools available to it.

| Agent | What Crtalo starts for each request | Follow-ups |
| --- | --- | --- |
| OpenCode | The OpenCode service and its Crtalo agent, as described below | Continue the OpenCode session |
| Claude Code | `claude -p` with stream-json input and output. Its built-in tools are off; the only tool server is Crtalo's canvas endpoint for that request. | `--resume` the same session |
| Codex | `codex exec --json` in a read-only sandbox, with Crtalo's canvas endpoint as its only MCP server | `codex exec resume` the same thread |
| Antigravity (`agy`) | `agy -p` in print mode, with Crtalo's canvas endpoint in a plugin in the request's folder | Continue the same conversation (`--conversation`) |
| Gemini CLI | `gemini -p` in print mode, with Crtalo's canvas endpoint in the request folder's project settings | Start fresh on the drawing as it is now |

Each request works in Crtalo's private run location: Claude Code and Codex run in the shared location itself, while Antigravity and Gemini CLI run in a per-turn `.work` folder. Crtalo writes the endpoint there with the service's bearer token, readable only by you, and removes those private files (and the `.work` folder) when the request ends or is cancelled. Cancelling stops the agent's process. The token never appears on a command line for Claude Code or Codex; the agents' own configuration files are never changed.

**What leaves your machine.** The request text, the canvas context and the frozen pictures go to the chosen agent's own program or service, and from there to its model provider. Claude Code and Codex get the pictures; Antigravity and Gemini CLI get the words only in this version. Your agent's own sign-in, settings and history still apply: Crtalo does not replace them.

**Verification status.** Claude Code, Codex and Antigravity were each run end to end with `crtalo --smoke-ai`: the real program drew a five-element diagram through Crtalo's canvas endpoint. Gemini CLI is **not verified**: `gemini` could not run on the machine this was built on, so treat it as best effort. Claude Code runs with its own tools off and only the canvas server (`--tools "" --strict-mcp-config`); Codex runs read-only with only the canvas server; Antigravity keeps its own built-in tools and global MCP servers, and asks for permission as it normally does.

The model draws as it works. You see live strokes, and you can pause, take the pen yourself, stop, or send a follow-up. Each AI run is one undo step. Starting a gesture on the canvas cancels an AI run that is still going, so the two cannot collide.

## The Crtalo skill for every agent

`crtalo install` (which `bin/install` and `bin\install.ps1` run after building) and every update write the skill once, to `<data>/skills/crtalo/`, where `<data>` is Crtalo's data folder (`~/.local/share/crtalo` on Linux; the platform's application-data folder elsewhere). Then each coding agent on the machine gets a link to that one copy in its own skills folder, so an update changes every agent at once:

| Agent | Skills folder |
|---|---|
| OpenCode | `~/.config/opencode/skills/crtalo` |
| Claude Code | `~/.claude/skills/crtalo` |
| Codex | `~/.agents/skills/crtalo` (OpenCode and Gemini CLI read this folder too) |
| Antigravity (`agy`) | `~/.gemini/config/skills/crtalo` |
| Gemini CLI | `~/.gemini/skills/crtalo` |

An agent counts as present when its config folder exists or its program is on PATH. An agent that is not present is skipped, and the install still succeeds. Each install prints one line per agent: linked, already linked, replaced, shadowed, skipped or copied. On Windows, where Crtalo does not make links, each folder gets a copy instead.

The install never takes over a folder that is yours. If a `crtalo` folder or link in an agent's skills folder does not point at Crtalo's copy and has no Crtalo `VERSION` file, it is left alone and reported as shadowed. The one exception is an older Crtalo copy, one with a `VERSION` file from Crtalo, such as the OpenCode copy that earlier installs wrote; that copy is replaced by the link. `crtalo uninstall` removes only the links that point at Crtalo's copy, the managed copies, and then the shared copy. Your other skills and every agent's own config folder are kept.

For an agent that is not in this table, install the skill from the shared copy with the `skills` CLI: `npx skills add <data>/skills -g -a <agent>`, where `<data>` is the data folder above. Crtalo does not use `npx skills add` itself, because it needs Node 22.20 or later, fetches from git, and would track the repository rather than the build you installed.

`crtalo doctor` has one skill line per present agent: linked to this build, a stale build, missing, or shadowed by your own folder.

Every agent with the skill offers it when someone asks for a drawing, a sketch, a flowchart or sequence diagram, an architecture or ERD (swimlanes, databases, cardinalities), a wireframe, an annotated screenshot, a style or a template board, or a replay video. `SKILL.md` gives the workflow and says which reference to read: `hand-drawing.md`, `diagrams.md`, `architecture.md`, `timeline.md`, `charts.md`, `annotate.md`, `export-and-replay.md`, `scripting.md`, `styles.md`, `templates.md`, `composition.md`, `typography.md`, `layout.md`, `presentations.md`, `automation.md`, `quality-review.md`, `live-editing.md`, `performance.md` and `function-reference.md` (every tool and argument, errors and warnings). `examples/` holds complete call sequences for 30 pictures. The same files are MCP resources at `crtalo://skill/<file>` (start with `crtalo://skill/SKILL.md`), and the server instructions tell a client to load the skill when it has one. `cargo test` checks every example against the tool schema and runs its drawing calls, so the examples cannot drift from the server.
To verify it, check that `SKILL.md` exists in the agent's skills folder above (it is a link to the shared copy). `crtalo doctor` checks the skill for each agent it finds, and the OpenCode entry.

## Scripting

The headless MCP service lists one tool, `script`. An agent makes every drawing change as a JavaScript program: `canvas.<tool>(args)` edits the drawing, and `crtalo.<name>(args)` opens, exports, lists and reads things outside it. Scripting is **on by default**. To turn it off, set `CRTALO_SCRIPT=0` (or `false`, `off` or `no`) in the service's environment and restart the service; a call then fails with that reason, and no other tool is offered in its place. For example, on Linux add a systemd user-service drop-in with `Environment=CRTALO_SCRIPT=0`, then run `systemctl --user daemon-reload` and `systemctl --user restart crtalo-headless.service`. Other platforms must set the variable in their service environment; setting it only in a terminal does not change an already-running service.

The default engine uses the bundled TypeScript psychoscript sidecar with Bun 1.4+ or Node 24+ (or the program named by `CRTALO_SCRIPT_RUNTIME`); without a suitable runtime Crtalo uses its Rust fallback. `CRTALO_SCRIPT_ENGINE=rust` selects that fallback explicitly. The response identifies `engine: "ts"` or `"rust"`. In TS, top-level helpers and variables persist between calls for the same drawing; both engines also offer a saved helper `library` and JSON `memory`, and both expose `canvas.components` with the same ops, scope and lock checks as the drawing tool (Boolean stays reachable as `canvas.revise` in both). The engine bundle is materialised under the data folder as `script-engine/engine-<hash>.mjs`, verified against the copy built into the app before it runs (a non-regular or differing file is rewritten, never executed as found). On a drawing open in a window, a headless `script` call is routed by its drawing `id` (the program inside takes no `id`) and delegates to that window's scoped runner (see [Scoped PsychoScript](features/scoped.md)) when agent scripting is allowed in the window process — on by default there, off only with an explicit off value — and previews stay headless-only. The interpreter is not an OS-level sandbox, so give the service's `script` tool only to agents you trust.

After a script error, `kept: true` means completed work was saved: use the returned revision and run only the remaining operations. A failure without a consistent checkpoint, or one run with `on_error: "rollback"`, instead reports `rolled_back: true`. This is recovery between calls, not suspension and resumption of a running program. See the [scripting guide](../skills/crtalo/scripting.md#worked-session-and-recovery) for a complete persistent-helper and recovery example.

You can ask for **minimal**, **standard** or **polished** effort. Standard is the default in the agent guide. These are planning and stop-rule suggestions, not server parameters or guarantees about time, quality or call counts.

### Workspaces, background runs, recipes and pauses

A longer flow is still one `script` call at a time. [`scripting.md`](../skills/crtalo/scripting.md) has the JavaScript for each of these, in its sections "Check, correct and hand off", "Workspaces", "Background jobs from a script", "Pause and ask" and "Recipes".

- **Workspaces** (`crtalo.workspace.begin`, `commit`, `discard`, `list`, `status`). `begin` takes an area (`region`, `scene`, `elements`, or `region: "whole"`) and a time to live, and answers a workspace id. `script {id, workspace, code}` edits that copy without a revision, and the drawing file does not change. `crtalo.workspace.commit` applies every change as one revision, rebased over what others changed meanwhile. It refuses when the drawing changed the same area or the saved checklist fails. A locked workspace holds its area: an overlapping `begin`, and a direct edit into that area, are refused by name.
- **Background runs.** `script {id, workspace or revision, code, background: true}` starts a job and answers at once with `status: "running"`. Poll it with `crtalo.wait` (a drawing's job) or `crtalo.workspace.status` (a workspace's run). From a service-level run, `crtalo.jobs.script` starts one, `crtalo.jobs.cancel` stops it and `crtalo.jobs.list` lists the jobs.
- **Recipes** (`crtalo.recipes.save`, `list`, `get`, `delete`, `run`). A checked program is kept at user level with a small parameter schema, and `script {id, revision, recipe, params}` runs it. A recipe the Automation panel made is never replaced by a script.
- **Pause and ask.** `await crtalo.ask({question, crops, findings, options})` stops the program on that line and answers `waiting` with a run id. `script {resume: run, answer}` continues it, and `script {cancel: run}` drops it. `crtalo.runs.list` lists the waiting runs.
- **Self-checks.** `canvas.savepoint()` and `canvas.restore(sp)` try a layout and undo it, and `canvas.diff(sp)` says what changed since. `canvas.applyFixes(findings, {codes})` applies the fixes inspect reports, and `canvas.score({weights})` gives one number, lower is better. `canvas.expect({checks})` runs declarative checks. `canvas.spec.set` saves a checklist that `canvas.finish` must pass, and `canvas.handoff({...})` ends a run as `needs_decision` with its crops.

The examples in `skills/crtalo/examples/` show each one: `workspace-commit`, `two-workspaces`, `savepoint-search`, `auto-repair-loop`, `checklist-finish`, `handoff-decision`, `background-loop-job` and `paused-run`.

**What a person sees.** An open window that has the drawing open shows each workspace lease. It frames the leased area with the workspace's short name and the time left, and refuses the person's own edits there. The AI panel lists each lease with a **Release** button. Releasing it frees the area and marks the lease released: the workspace's next call and its commit are refused with the reason, and it can still be discarded. A window reads the leases about every two seconds from the service's default data folder, so a service started with `--data-dir` is not seen from a window. A lease does not stop a background job that started before it, but that job's result is refused at commit.

## MCP service

Create a token that only you can read, then install the background service:

```bash
crtalo service install --create-token
```

On Linux this writes a systemd user unit. On macOS it writes a LaunchAgent. On Windows it creates a logon task, so the service starts when you sign in. Nothing starts at login until you run this command.

Other service commands:

```bash
crtalo service status
crtalo service restart
crtalo service stop
crtalo service uninstall
```

The service binds **only** `127.0.0.1` and needs a bearer token on every route. The address, port and token path never change between updates, so an entry you paste into OpenCode keeps working.

**Connect OpenCode.** Open Crtalo, go to **Settings > Agent connections**, and copy the MCP entry shown there. Other agents are covered in [Connect any agent](#connect-any-agent). It contains the address (`http://127.0.0.1:7332/mcp`) and the path to your token file. Merge this fragment into the OpenCode V2 configuration, replacing `/home/YOU` with your absolute home path:

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": { "servers": { "crtalo-headless": {
    "type": "remote",
    "url": "http://127.0.0.1:7332/mcp",
    "oauth": false,
    "codemode": false,
    "protocol": "legacy",
    "headers": { "Authorization": "Bearer {file:/home/YOU/.config/crtalo/service-token}" }
  } } }
}
```

Crtalo never edits your OpenCode configuration for you. Run `/reload` in OpenCode, then check the connection with `opencode mcp list`; `serverInfo.version` in the client tells you which service build answered.

**Check the service.** `crtalo selftest` opens an MCP session with the running service, runs a small `crtalo.create_drawing` program and prints the PNG path and the time. It exits 0 when the service works. Use `crtalo selftest --json` for one JSON object. If it fails, it names the step to take: create the token with `crtalo service install --create-token`, or restart the service with `crtalo service restart`.

`--import-root DIR` is optional and off by default. It must be an absolute folder and not a link, and it is the only folder tree the service may read source files from: `crtalo.import_copy` makes a new drawing from a COPY of a `.rune-canvas.json` file inside it; the Smart Import functions (`crtalo.documents.inspect`, `status`, `prepare`, `discard`) admit documents inside it; and a merge may read a drawing named by absolute path inside it (`canvas.merge.begin({from: {path}})` and `crtalo.merge.analyze`). The original is only read, never written or moved. Paths outside the folder, `..` parts below it, links, special files, drawings over 64 MiB (documents over the same limit), and images that do not match their hashes are refused. Without `--import-root` all path-based reads are off (document functions answer `import_disabled`).

To run the service in the foreground instead of installing it, create the token and start it yourself (manage it with your own service manager if you want it always on):

```bash
mkdir -p "$HOME/.config/crtalo"
(umask 077; set -C; openssl rand -hex 32 > "$HOME/.config/crtalo/service-token")
./target/debug/crtalo --serve --port 7332 \
  --token-file "$HOME/.config/crtalo/service-token"
```

**After an update.** After installing a new build, restart the service and reconnect OpenCode to it; chats that were already open keep their old tool list. An editor and headless drawings are separate: the service draws independent drawings while the editor is open or closed, and it never changes the open window's document.

**Live drawing from chats.** Agent chats draw in an open window only when **Let agent chats draw in this window** (Settings > Agent connections) is on. A chat is labelled in the window by its agent, such as "Claude Code chat". It is **off** by default, is not saved between windows, and you can turn it off at any time; closing the window or switching it off ends its live drafts. A chat picks its scope when it opens: `"whole"`, or exactly one of `region`, `scene` or `elements`; with no scope it takes the marked region, or the whole drawing. Overlapping claims are refused and name the holder — the chat asks for a free region or waits and asks again. (`wait: true` reaches the window but live-chat opens ignore it and request a non-queueing claim today; in-app panel jobs queue separately and start when their area frees.) The AI panel only runs when you send a prompt. For components, a scoped live claim can change instances inside it, but shared master/token/style definitions and library imports need a `"whole"` claim: a narrowed chat must ask for a whole-drawing scope instead of having its scope silently widened, exactly as a narrowed in-app selection/region job is refused for those ops.

### Drawing from a chat

An example chat request: "Use Crtalo to create an editable three-box checkout diagram, and make a short drawing replay video. Return the document and preview." For a diagram the model runs `crtalo.create_drawing({plan})` in a service-level program, then `crtalo.job({job_id})` until the job completes. For a hand drawing the model should open the drawing with `crtalo.open` and draw in stages with `canvas.draw`, `canvas.fill`, `canvas.look` and `canvas.finish`, then `crtalo.export`, which draw stroke by stroke: pencil construction, ink, marker colour, shading. A `create_drawing` plan with no arrows, frames, sticky notes, UI kinds, bound lines or labelled shapes is also drawn as a hand drawing: smoothed ink, thin light-grey strokes as pencil construction without fill, and fills as marker colouring after their outlines. Elements without `style.fill` get no fill.

`include_preview: true` returns a PNG in the result when it is at most 2 MB. The result has authenticated artifact URLs and absolute local paths. The returned document opens in Crtalo.

For architecture, open the drawing with `crtalo.open` in `diagram` mode, then `canvas.shapes` with `lane`, `database` and `erd_table` kinds. Search the bundled shape packs (333 shapes in 10 packs) with `canvas.stencils({query})` and place a stencil as a `shape` item (or list packs with `crtalo.packs()`); in `canvas.shapes` a UML class is `kind: 'uml_class'` (a sequence is separate: `canvas.place({uml_sequence: text, at})`), and the UML pack covers use-case, state and activity notation. Scripts import Mermaid (flowchart, sequence, state, class and ER) and D2 explicitly: `canvas.place({diagram: {lang, text}})` (or `mermaid` with `keep: true`) keeps one editable diagram block, while a plain `mermaid` import without `keep` is loose shapes — the editor UI paste default is the opposite (one block by default, **Shapes** explicit in the chooser) — plus SQL `CREATE TABLE`, SVG and CSV or Markdown tables as editable elements, with `at` as the top-left corner and `box` as the size, and `canvas.stamps({})` lists the saved stamps. Placing a stamp puts down an independent snapshot (look, group and internal connections kept; no master or style link), which is different from inserting a linked component instance. Elbow connectors take `smart_grid` routing and animated `flow`; narrated exports take `narration`/`subtitles`/`voice` (see `crtalo.voices()` and `crtalo.narration_plan({id})`), and still exports never draw flow particles.

External headless chats draw editable vector art and export PNG/SVG/PDF previews from it; they do **not** generate raster pictures directly — `canvas.generate_image` exists only in the editor Ask AI run, and only when a picture was asked for, after which the script places the result like any image. A headless chat can also make and manage a saved drawing's persistent link on request, in a service-level script run only: `crtalo.share.create({id})` answers the native `crtalo://join/…` link (view-only unless the call explicitly says `access: 'can_edit'`), `crtalo.share.list({id})` lists its links without any secret, `crtalo.share.link({id, wait_ms})` retrieves the ready addresses, and `crtalo.share.pause`/`resume`/`disable_web`/`revoke` stop it. A drawing run refuses every mutating share call. Browser (web) guests are always view-only: `web: true` enables them over the service's loopback listener (the viewer is bundled with a standard install) and stays local-only, and only an explicit `tunnel: true` with it publishes that address through OpenTunnel — available by default with zero setup, nothing exposed before that opt-in, and `CRTALO_WEB_PROVIDER=off` on the service turns publishing off (the same explicit Publish opt-in as the persistent-share UI and the service's bearer-token HTTP API; see [Live Share](features/live-share.md#browser-guests-and-the-tunnel-provider)).

Reusable components are the `canvas.components` function (one op per call: `list`/`get`, `create`, `insert`, `update`, `set_param`, `reset`, `detach`, `adopt`, ports, tokens, named styles, and library `export_library`/`import_library`), in both engines. Mutating ops accept `preview: true` on a headless drawing and commit with `crtalo.preview.apply`. Editing an instance never changes its master — only the explicit `adopt` op writes an instance back — and pending manual edits become overrides on update or token/style propagation, so shared changes do not lose local work. Masters live in that one drawing: library JSON is a manual snapshot exchange with no cross-drawing sync, and its JSON carries picture asset names but not the picture bytes (the editor's library file, with its sibling `.assets` folder, carries those). On import, `conflict: "replace"` only swaps a compatible same-id master; a same-name, different-id master is refused — retry with `rename` (keep both) or `skip` (keep existing). ERD fields take `{id,name,type,key}`; arrow ends can use `{id,field}`. Use `canvas.diagram` to change lane membership or edit/reorder fields without losing relationships; `canvas.revise` to move lanes with their contents, duplicate, group, flip, lock, hide or match the size of objects; `canvas.get_state` with full detail to inspect field IDs; `canvas.layout_align` to snap, align or distribute elements; `canvas.tidy` for the app's deterministic region tidy over exact ids or a region; and `canvas.timeline_edit` to change a timeline's lanes, tracks and events in place without losing milestone arrows. Each headless `script` call passes the drawing's latest `revision`; the same shapes and diagram tools are available to the in-editor Diagram and Tidy agents. The complete workflow, with worked examples, is the Crtalo skill (`crtalo://skill/SKILL.md`); `crtalo://guide/drawing` is the short version.

### MCP prompts and resources

The headless profile also serves MCP prompts and resources; the editor and live endpoints do not (they advertise no prompts capability). `prompts/list` offers three: `draw_like_a_person` (argument `subject`, required), `annotate_image` (`image`, `notes`, both required) and `diagram` (`description`, required). `prompts/get` returns one user message built from those arguments; a missing required argument or an unknown prompt name is an error. These are local text templates in the service: choosing one sends nothing to a model until your chat's model acts on the returned message. `resources/list` offers the drawing guide (`crtalo://guide/drawing`) and every skill file under `crtalo://skill/<path>`; there are no resource templates.

### Where MCP drawings are saved

Give `folder` (the chat's working directory, as an absolute path) to `crtalo.open` for a new drawing, and to `crtalo.create_drawing`. The service is one shared process and cannot find a chat's folder by itself, so the agent has to pass it. The drawing is then saved in `<folder>/.crtalo/drawings/`:

- `<name>.rune-canvas.json`: the editable drawing, which the app opens directly. Its images are inside it, so no `.assets` folder is made.
- `export/<name>-<label>-<nnn>.<ext>`: every export, numbered so that none is overwritten.

The name comes from the title: lowercase letters and digits, so "Fox" becomes `fox`, then `fox-2` if that is taken. The folder must be an existing directory that belongs to the user running the service, with no part of its path starting with a dot, and not one of Crtalo's own folders. `.crtalo`, `drawings` and `export` must be real folders, not links; Crtalo checks this on every use. Revision records, baselines (`baseline-<revision>-<digest>.rune-canvas.json`), previews, locks and review records stay in the private job folder, `~/.local/share/crtalo/jobs/<id>/`. Newly placed images go to a private `.headless-embedded-assets/` cache in that folder, never beside a project's file. The job folder also holds its `script-library.js`, `script-memory.json` and `script-session.bin`, and — only while a script save is being committed or recovered — `script-transaction.json`, the journal that completes or undoes an interrupted script write on the next load; a journal left by a failed recovery write is kept for manual recovery.

A drawing made without `folder` stays in that job folder, and the result warns that it should have one. To open a drawing already in a project, such as one that came with a clone of a repository, call `crtalo.open` with `folder` and `file` (for example `fox.rune-canvas.json`). `crtalo.list` with `folder` shows that project's drawings, including files that no one has opened yet. Existing drawings are not moved.


### Editor and headless drawings

Headless drawings and editor windows are not automatically synchronized. If an editor saves the editable file, headless detects the mismatch and refuses to overwrite either version. Preserve the file with `crtalo.open_in_editor` and Save As, along with `canvas.json` and any `baseline-<revision>-<digest>.rune-canvas.json` files. After the owner explicitly chooses the file, `crtalo.open` with `id`, `accept_external: true`, the recorded `revision` and the exact `external_digest` from the conflict error validates and adopts it, backs up the old record and a reopenable copy with images embedded, and returns a new revision. The digest binds the approval to those exact bytes: if the file changes between review and approval, the call is refused and reports the new digest, so ask the owner again. This is not a merge. Each recorded version also keeps a self-contained baseline in the job folder with its images embedded, so the previous version can be preserved after an editor prunes its shared image cache. Interrupted saves can leave an exact `drawing-before-save-<id>.rune-canvas.json` backup; for a legacy version 2 file (one with a `drawing.assets` folder), copy that folder to `drawing-before-save-<id>.assets` before opening that backup. Cooperating Crtalo processes serialize saves with a persistent hidden lock file; other programs must not remove that lock file or write concurrently. Use one service process per data folder. Before upgrading, stop or quiesce any older Crtalo service or editor build that does not take that lock: a non-cooperating writer can still change a file after a check, and the service can report that only as a later conflict, never as a merge.

## Connect any agent

Claude Code, Codex, Antigravity (`agy`) and Gemini CLI start a command rather than reading a URL, so they connect through `crtalo mcp`. It is a small stdio bridge: the agent runs it, it reads the service token from your token file, and it forwards each MCP message to the background service on `127.0.0.1`. The token is in no agent's configuration and on no command line, so an agent's config can be shared or committed without exposing it.

Start the service first (see [Installing Crtalo](install.md#optional-the-background-service-for-agent-chats)). Then connect each agent once:

| Agent | Command that registers the bridge |
|---|---|
| Claude Code | `claude mcp add --scope user crtalo-headless -- <crtalo> mcp` |
| Codex | `codex mcp add crtalo-headless -- <crtalo> mcp` |
| Antigravity (`agy`) | `agy mcp add crtalo-headless -- <crtalo> mcp` |
| Gemini CLI | `gemini mcp add --scope user crtalo-headless <crtalo> mcp` |

`<crtalo>` is the installed launcher (`~/.local/bin/crtalo` on Linux). The exact commands for your machine come from:

```bash
crtalo connect --agent all --dry-run    # print the commands for the agents on PATH
crtalo connect --agent claude           # run one agent's command
crtalo connect --agent all              # run them for every agent on PATH
```

Crtalo runs the agent's own command and never writes its config file itself. Settings > Agent connections lists the agents on PATH, each with its command and a **Connect** button; the press is your approval. `crtalo doctor` says, for each agent on PATH, whether the bridge is registered.

`crtalo mcp` takes `--port N` (default: the installed service's port, else 7332) and `--token-file PATH` (default: the service's token file). If the service is not running it answers each request with an error that says `crtalo service start`, and a rejected token gets an error that says what to do. Chats that were already open keep their tool list until the agent reloads.

OpenCode keeps its HTTP entry above; the bridge works for it as well.

## Headless HTTP API

`POST /v1/jobs` returns HTTP 202 and a job ID. Send exactly one of `plan` or `prompt`. A plan may also send `folder`, the absolute path of the chat's project folder, as the MCP tool does (see [Where MCP drawings are saved](#where-mcp-drawings-are-saved)):

```bash
TOKEN="$(cat "$HOME/.config/crtalo/service-token")"
curl -sS -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  http://127.0.0.1:7332/v1/jobs -d '{
    "plan": {"title":"Checkout", "elements":[
      {"id":"browser","kind":"rect","x":100,"y":160,"w":220,"h":90,"label":"Browser"},
      {"id":"stroke","kind":"freehand","x":360,"y":205,"w":200,"h":30,
       "points":[[0,0],[70,8],[140,4],[200,30]],
       "style":{"stroke":"#5541bf","fill":"transparent","stroke_width":3}}
    ]},
    "video":{"duration_seconds":8,"show_tip":true}
  }'
# Read the returned id, then:
curl -sS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7332/v1/jobs/JOB_ID
# Use the returned document, png, or mp4 URL with the same Authorization header.
```

`video` takes `chrome: true` (off by default) to draw a window frame around the replay, with its toolbar and panels, instead of the canvas alone. The frame is a drawn picture, not a screen recording.

A plan uses a 1200×800 canvas and an ordered list of editable elements. Each element needs `id`, `kind`, `x`, `y`, `w` and `h`. Paths (`freehand`, `line`, `arrow`) need at least two `points` relative to `x,y`. Coordinates outside the canvas are not fitted automatically. The MCP tool's schema lists every allowed kind and field.

A `prompt` job makes a separate OpenCode request and can use model credits. It needs a tool-capable configured model. The MCP interface accepts plans only.

Jobs run asynchronously. `GET /v1/jobs/{id}` reports `queued`, `running`, `succeeded` or `failed`, with the stage, any error and the ready artifacts. `GET /v1/jobs/{id}/files/{name}` serves the document, the PNG, the optional MP4 and GIF, and the files of exports (`export-<label>-<nnn>.<png|svg|pdf|mp4|gif>`), which the export reports by name. For a project drawing, the same route also serves its document as `drawing.rune-canvas.json` and each project export by its name (`<name>-<label>-<nnn>.<ext>`). The MP4 can take much longer than the preview. The final frame is the same scene as the PNG.

## Troubleshooting

**An OpenCode chat does not see new Crtalo tools.** Run `/reload` in the chat. Chats that were already open keep their old tool list until then.

**The service does not answer.** Check `crtalo service status`, then `crtalo service restart`. Run `crtalo doctor` to check the service, the skill and the OpenCode entry.

**The token is rejected.** Check that the file exists and only you can read it, and that the `Authorization` header uses the same path. A token created before the service was reinstalled still works, because updates do not change it.

**A headless edit is refused with a conflict.** An editor saved the file after the headless service read it. See [Editor and headless drawings](#editor-and-headless-drawings); this is not a merge.
