# Tool registry

One typed table, `src/canvas_api/registry.rs` (`ENTRIES`), is the canonical list of Crtalo's tools. Everything else is derived from it:

- **MCP schemas** (`tools/list` for the headless, editor and live servers) are built by iterating the entries and calling each entry's schema builder in `src/canvas_api/schema.rs`. The builders stay authoritative for argument shapes, titles, descriptions and annotations; the registry decides which profiles advertise a tool and injects the headless `id`/`revision` fields from each entry's `Revision` contract.
- **Dispatch** — the draft dispatch in `canvas_api::call`, the headless routing in `headless/dispatch.rs`, and the `create_drawing`/`get_drawing` arms in `service.rs` — keys off the entry: its draft handler, its `HeadlessRoute`, and its revision contract (the service's "revision is required for edits" refusal reads the same field the schema injection uses).
- **Permissions** — the editor agent's tool list, the legacy `canvas_*` grant, and each working mode's allowed list (`Mode::allowed`) are derived from the entries' profiles and mode bits.
- **Script bindings** — `canvas.<tool>(args)` for both the Rust and TypeScript engines is the entries marked `ScriptBinding::Tool`; the TypeScript engine also receives the list with every run (`tools` in the run protocol, plus `script_api`). Its bundled fallback list in `script-engine/src/protocol.ts` is held to the registry by a test. The script-only extras (`canvas.erase`, `canvas.state`, `canvas.element`, `canvas.ids`, `canvas.query`) are `SCRIPT_EXTRAS` in the same module.
- **Reference tables** — `registry::reference_markdown()` generates the table below. Inside a script, `canvas.help()` describes each function and its arguments; no tool returns the table.
- **Capability discovery** — every `get_state` answer carries `capabilities` (see below), read from the registry.

## Adding a tool

1. Write the handler (a draft tool in its own module under `canvas_api/`, a session action in `headless/`, or a service action in `service.rs`).
2. Write its schema builder in `schema.rs`: `pub(crate) fn my_tool(profile: Profile) -> ToolDef` returning name, title, read-only/destructive flags, description (with a working `Example:`) and the argument schema. Builders that do not vary by profile ignore the argument. The builder is authoritative for arguments — put every supported canonical argument in the schema; aliases the runtime accepts need not be listed.
3. Add one `Entry` to `ENTRIES` in `registry.rs`: name (must match the builder), builder, `profiles`, mode bits, draft handler if any, `HeadlessRoute`, `Revision`, script binding, compact membership and legacy flag.
4. Document it in `skills/crtalo/tools.md` (a section headed with its name naming every schema argument — a test enforces this) and, if it is script-callable, in `scripting.md`.
5. Run the registry tests (`cargo test --locked --bin crtalo registry::` plus the schema, skill and service-protocol tests). They fail on a builder/entry name mismatch, a duplicate name, an advertised tool with no route, a mode/editor list that disagrees, compact drift, or a TypeScript fallback list that drifted.

Tools added after the registry landed (the quality `inspect`, `auto_layout`, `components`, `apply_preview` and the scoped editor/live `script`) slot in the same way: a new `HeadlessRoute` or `ScriptBinding` variant only if the routing kind is genuinely new, otherwise just an entry. Granular script permissions belong in `ScriptBinding` (for example a read-only tier) rather than a new list.

## MCP surfaces

The **script-only surface** is the default (`registry::Surface::Script`). `tools/list` returns exactly one tool, `script`, for the headless service, the editor endpoint and live chats, whatever the scripting gate says. `tools/call` refuses every other name with `registry::direct_refusal`, which names the JavaScript form of the call (`canvas.<tool>(args)` or `crtalo.<fn>(args)`), including names a client holds from an older cached list. Every drawing action is a function inside `script`: `canvas.<tool>` is the `ScriptBinding::Tool` entries, and the service functions are `registry::SERVICE_FUNCTIONS`, each answered by a registered tool and marked with its effect (an outside effect is refused inside a drawing run). The workspace functions are answered by the `workspace` entry; the background-job and recipe functions (`crtalo.jobs.*`, `crtalo.recipes.*`) are answered by the `script` tool itself (`headless/service_jobs.rs`, `headless/service_recipes.rs`).

| Environment | Effect |
|---|---|
| unset, or any value other than the two below | The script-only surface. |
| `CRTALO_MCP_PROFILE=full` | Explicit operator choice (tests and the bench): every advertised tool with its complete schema. |
| `CRTALO_MCP_PROFILE=compact` | Explicit operator choice: the compact list. Falls back to full when scripting is off. |
| `CRTALO_SCRIPT` unset or on | Scripting is on. |
| `CRTALO_SCRIPT=0`, `false`, `off` or `no` | Scripting is off: `script` is still the only listed tool, and every call fails with that reason. Nothing falls back to direct tools. |

`tool_reference` is not advertised in any surface: discovery moved into JavaScript.

The compact surface's list, for the operator who asked for it, is 15 tools: `canvas_open`, `import_copy`, `get_state`, `look`, `stamps`, `inspect`, `finish`, `export`, `wait`, `list`, `open_in_editor`, `apply_preview`, `create_drawing`, `get_drawing` and `script`. The remaining drawing tools stay reachable as `canvas.<tool>` inside a program. A registry test pins that every headless entry is either compact or scriptable.

## Capability discovery

Every `get_state` answer includes `capabilities`:

```json
{
  "version": "0.12.0",
  "profile": "headless",
  "connection_profile": "headless",
  "mode": "draw",
  "mcp": {"profile": "script", "compact_requested": false, "fingerprint": "<sha256 of the advertised list>", "full_fingerprint": "<sha256 of the full list>", "tools": ["script"]},
  "script": {"enabled": true, "usable": true, "gateway_enabled": true, "window_enabled": null, "blocked_by": null, "executor": "service", "api_version": 2, "engine": "ts", "runtime": "bun", "persistent": true, "session_lifetime": "file-sidecar", "tools": ["draw", "..."], "bound_tools": ["draw", "...", "erase"], "allowed_tools": ["draw", "..."], "extras": ["erase", "state", "element", "ids", "query"]},
  "persistence": {"kind": "file", "locking": "per-drawing", "revision_checked": true},
  "limits": {"script_calls": 2000, "script_seconds": 20, "script_source_chars": 200000, "script_library_chars": 100000, "script_memory_bytes": 262144, "script_pictures": 6, "get_state_page_bytes": 120000, "get_state_page_limit": 1000}
}
```

- `mcp.fingerprint` is the sha256 of the canonical JSON of the **actually advertised** `tools/list`: the one-tool script list by default (`mcp.profile` `script`), the compact or full list under the explicit opt-in. A changed surface changes it, so a client compares it with a cached list to detect staleness. `script.functions` lists the JavaScript functions by namespace (`canvas`, `layout`, `crtalo`). `mcp.full_fingerprint` is the digest of the full (never compact) list: stable across the compact selection, still following the scripting gate. `version::tools_digest` reports the advertised fingerprint, inheriting the caller's environment. A live drawing delegated to a window reports the gateway advertisement with the window's engine facts overlaid (`connection_profile` stays `"headless"` while `profile` is `"live"`).
- `script.enabled`/`usable` is the end-to-end answer for this connection (`gateway_enabled` and, for live drawings, the window's `window_enabled`; `blocked_by` names the refusing gate). `script.engine`/`runtime` always describe the executor process (`service`, `editor`, `window`); `session_lifetime` is `file-sidecar` (headless TS), `job` (editor/live TS, in-memory only) or `none` (Rust fallback). `script.tools` keeps its historic meaning; `bound_tools` is what the engines actually bind (including `erase`), and `allowed_tools` narrows that by the profile/mode gates a direct call would meet. `script.api_version` is `script::SCRIPT_API_VERSION` (currently 2); the TypeScript engine receives it as `script_api` with every run.
- `persistence.kind` is `file` (headless), `draft` (editor) or `window` (live).

## Regenerating the TypeScript engine bundle

`script-engine/dist/engine.mjs` is embedded in the binary (`include_str!` in `script_ts.rs`). After changing anything under `script-engine/src/`, rebuild it:

```sh
cd script-engine && bun run build   # bun build src/main.ts --target=node --format=esm --outfile dist/engine.mjs
bun test                             # the engine's own tests, including the registry tools-list test
```

Commit the rebuilt bundle with the source change; a stale bundle is caught by the Rust test that runs the committed engine (`the_real_engine_answers...` in `script_ts.rs` tests) and by the registry drift test.

## Drift corrections made with the registry

- `revise.replace` schema now lists the supported `at`, `box`, `pressure` and `style`.
- `fill` schema now lists `size`, `hand`, `d`, `points`, `group`, `id` and its `element_id` alias (the shared defaults beside `fills` included `size`/`hand` already); scripts use `element_id` for the new colour area.
- `letter` advertises only the `hand` font (others are refused at runtime) and lists `hand`, `stage` and, outside headless, `id`.
- `canvas_open.wait`: `wait:false` without `live:true` is accepted as a no-op; only `wait:true` is refused, and the schema says so.
- `draw` strokes list `pressure`/`label`; `shapes` items list `x`/`y`/`w`/`h`, `rotation`, `corner_radius`, `points`, and arrows list `via`; the `create_drawing` plan lists the common element fields (`rotation`, `group`, `closed`, `brush`, `hand`, `stage`, style `opacity`/`fill_style`).

Known remaining simplification: the `create_drawing` plan schema is a deliberate subset of the full element JSON the plan reader accepts (timestamps, images, code/table payloads, locks). It describes the simple-diagram plan the tool is documented for, not every element field.

## Generated reference table

| Tool | Profiles | Revision (headless) | Script | Compact |
|---|---|---|---|---|
| `canvas_open` | headless | own | - | yes |
| `import_copy` | headless | own | - | yes |
| `get_state` | headless, editor, live | id | canvas tool | yes |
| `draw` | headless, editor, live | id + revision | canvas tool | - |
| `fill` | headless, editor, live | id + revision | canvas tool | - |
| `letter` | headless, editor, live | id + revision | canvas tool | - |
| `shapes` | headless, editor, live | id + revision | canvas tool | - |
| `diagram` | headless, editor, live | id + revision | canvas tool | - |
| `look` | headless, editor, live | id | canvas tool | yes |
| `revise` | headless, editor, live | id + revision | canvas tool | - |
| `edit_content` | headless, editor, live | id + revision | canvas tool | - |
| `place` | headless, editor, live | id + revision | canvas tool | - |
| `pins` | headless, editor, live | id + revision | canvas tool | - |
| `scenes` | headless, editor, live | id + revision | canvas tool | - |
| `picture` | headless, editor, live | id + revision | canvas tool | - |
| `callouts` | headless, editor, live | id + revision | canvas tool | - |
| `stamps` | headless, editor, live | own | canvas tool | yes |
| `stamp_add` | headless | id | - | - |
| `layout_align` | headless, editor, live | id + revision | canvas tool | - |
| `tidy` | headless, editor, live | id + revision | canvas tool | - |
| `inspect` | headless, editor, live | id | canvas tool | yes |
| `timeline_edit` | headless, editor, live | id + revision | canvas tool | - |
| `chart_edit` | headless, editor, live | id + revision | canvas tool | - |
| `components` | headless, editor, live | id + revision | canvas tool | - |
| `finish` | headless, editor, live | id, revision optional | canvas tool | yes |
| `export` | headless | own | - | yes |
| `workspace` | headless | own | - | - |
| `wait` | headless | own | - | yes |
| `list` | headless | own | - | yes |
| `open_in_editor` | headless | own | - | yes |
| `apply_preview` | headless | own | - | yes |
| `create_drawing` | headless | own | - | yes |
| `get_drawing` | headless | own | - | yes |
| `generate_image` | editor | id + revision | canvas tool | - |
| `read_skill` | editor | own | - | - |
| `set_mode` | editor | own | canvas tool | - |
| `canvas_get_state` | editor | own | - | - |
| `canvas_layout_align` | editor | own | - | - |
| `canvas_apply_patch` | editor | own | - | - |
| `auto_layout` | headless, editor, live | id + revision | canvas tool | - |
| `script` | headless, editor, live | own | - | yes |
| `tool_reference` |  | own | - | - |

Script extras (not MCP tools): `canvas.erase`, `canvas.state`, `canvas.element`, `canvas.ids`, `canvas.query`
