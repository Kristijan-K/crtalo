# Agent install: "Install Crtalo via https://crtalo.app/skill.md"

Status: approved 2026-12-11, being built for v0.6.0.

Modelled on bgrep's https://blood-lang.org/skill.md: a person pastes one sentence into any coding agent,

> Install Crtalo via https://crtalo.app/skill.md and draw me a sleeping fox

and the agent installs Crtalo, connects itself to the drawing service and proves it works.

## Pieces

| Piece | Where | Track |
|---|---|---|
| `release/skill.md` | crtalo repo; attached to every GitHub release with `{{VERSION}}` replaced | install |
| `crtalo selftest [--json] [--port N]` | crtalo repo, `src/selftest.rs` | selftest |
| `CRTALO_VERSION` env in `install.sh` / `install.ps1`; latest version without the GitHub API as a fallback | crtalo repo | install |
| Test that skill.md only names real commands | crtalo repo, `tests/` or unit test | install |
| `/skill.md`, `/install.sh`, `/install.ps1`, `/llms.txt` routes and the "Let your agent install it" block | crtalo-web | web |

## 1. `release/skill.md` (agent-facing)

- Frontmatter `name: crtalo-setup` (NOT `crtalo`: a folder named `crtalo` that is not Crtalo's would shadow the managed drawing skill that `crtalo install` links). `description`: Install Crtalo (local drawing app with an MCP drawing service), connect it to this coding agent, and prove it works by rendering a drawing. Linux x86_64, macOS arm64/x86_64, Windows x86_64.
- Title `# Crtalo setup (v{{VERSION}})`. The release workflow replaces `{{VERSION}}` with the tag's version.
- Sections, in order:
  1. **Install**: `curl -fsSL https://crtalo.app/install.sh | sh`; Windows `irm https://crtalo.app/install.ps1 | iex`. Say what it does (downloads the GitHub release, verifies SHA-256 against SHA256SUMS.txt, installs per user to `~/.local/bin/crtalo` on Linux, `~/Applications/Crtalo.app` on macOS, `%LOCALAPPDATA%\Programs\Crtalo` on Windows, no admin rights; links the `crtalo` drawing skill into every coding agent it finds). Pin a version with `CRTALO_VERSION=0.6.0` (env) or `sh -s -- --version 0.6.0`. Linux needs glibc 2.35+; no Linux arm64 build yet. Verify: `crtalo --version` (if not on PATH, use the full launcher path the installer printed).
  2. **Start the drawing service**: `crtalo service install --create-token` (systemd user unit / LaunchAgent / logon task; binds 127.0.0.1:7332 only; token file readable only by the user). It is part of what the person asked for, so do it without asking, and tell them.
  3. **Connect yourself**: table agent -> slug: OpenCode `opencode`, Claude Code `claude`, Codex `codex`, Antigravity `agy`, Gemini CLI `gemini`. Run `crtalo connect --agent <slug>` for the agent you are. `crtalo connect --agent <slug> --dry-run` prints the command only. OpenCode: connect prints a config fragment; show it and ask the person before merging it into their `opencode.json` (Crtalo never edits it).
  4. **Prove it**: `crtalo doctor`, then `crtalo selftest` (or `crtalo selftest --json`). It draws a small diagram through the running service and prints the PNG path and how long it took. Show the person the path and the time. Exit code 0 = works.
  5. **Draw**: the MCP tools appear in a new chat or after `/reload` (OpenCode); existing chats keep their old tool list. Tell the person this plainly. After that, the `crtalo` skill loads by itself for requests like drawing, sketches, flowcharts, swimlanes, ERDs, charts, timelines, annotated screenshots, replay videos.
  6. **Everyday commands**: `crtalo` (open the app), `crtalo update`, `crtalo rollback`, `crtalo doctor`, `crtalo service status|restart|stop`, `crtalo uninstall`.
  7. **Limits**: Linux tested; macOS/Windows built but less tested; Linux arm64 and musl/Alpine not built; in-app AI panel is optional; drawing works offline with no model.
  8. **Links**: https://crtalo.app, https://github.com/Kristijan-K/crtalo, docs/install.md and docs/agents.md on GitHub, releases/latest, SHA256SUMS.txt of the release (`https://github.com/Kristijan-K/crtalo/releases/download/v{{VERSION}}/SHA256SUMS.txt`).
- Plain, short sentences; commands in code blocks. No HTML.

## 2. `crtalo selftest`

- New subcommand registered in `src/main.rs` like `connect`/`mcp`, in `src/selftest.rs`. Never needs a display.
- Reads the service token file and port the same way `src/bridge.rs` does (reuse its helpers; refactor into `pub(crate)` functions if needed). `--port N` overrides.
- Talks MCP JSON-RPC over HTTP to `http://127.0.0.1:<port>/mcp` with `Authorization: Bearer <token>`: `initialize` (read `serverInfo.version`), then `tools/call` `create_drawing` with a small 3-box + 2-arrow plan (title "Crtalo selftest", like `skills/crtalo/examples/checkout-plan.json`, no video), then `wait`/`get_drawing` until the job is `succeeded` (timeout 60 s), and read the PNG path from the result.
- Human output, e.g.:
  ```
  Crtalo selftest: OK
    service:  0.6.0 at http://127.0.0.1:7332/mcp
    drawing:  /home/u/.local/share/crtalo/.../selftest.png
    time:     1.42 s
  ```
  `--json`: `{"ok":true,"service_version":"...","url":"...","png":"...","document":"...","seconds":1.42}`.
- Failures exit non-zero with one clear next step: no token file -> "run `crtalo service install --create-token`"; connection refused -> "start the service: `crtalo service install --create-token` or `crtalo service restart`"; 401 -> token mismatch, restart the service; job failed/timeout -> show the job error. With `--json` failures print `{"ok":false,"error":"...","hint":"..."}`.
- The token never appears in output.
- Unit tests for argument parsing and output formatting; an integration test that starts the service on a free port with a temp token under a scratch `CRTALO_HOME` if the existing tests already do that pattern (look at tests for `--serve`), otherwise test against a tiny in-process fake.
- Docs: `docs/cli.md`, `docs/agents.md` (MCP service section), CHANGELOG Unreleased > Added.

## 3. Installers

- `install.sh`: `CRTALO_VERSION` env is the default for `--version` (flag wins). When the GitHub API call fails or is rate limited, fall back to reading the tag from the redirect of `https://github.com/Kristijan-K/crtalo/releases/latest` (`curl -fsSLI -o /dev/null -w '%{url_effective}'`). Update the usage text and comments to mention `https://crtalo.app/install.sh` as the short URL.
- `install.ps1`: `$env:CRTALO_VERSION` likewise.
- `.github/workflows/release.yml` release job: `sed "s/{{VERSION}}/${ver}/g" release/skill.md > dist/skill.md` before checksums.
- Docs (`docs/install.md`, `README.md` install lines, `docs/agents.md`): short URLs `https://crtalo.app/install.sh` / `.ps1`, and a section "Let your agent install it" with the one-sentence prompt.
- Test: a Rust test reads `release/skill.md` and checks: frontmatter name is `crtalo-setup`; every `crtalo <sub>` it names is a real subcommand (install, update, rollback, uninstall, doctor, service, mcp, connect, selftest); every `--agent <slug>` matches `Agent::ALL` slugs in `src/agents.rs`.

## 4. crtalo-web

- `server.js`:
  - `/skill.md`: `text/markdown; charset=utf-8`. Fetch `https://github.com/Kristijan-K/crtalo/releases/latest/download/skill.md` (global fetch, follows redirects), cache in memory 10 minutes; on any failure serve `public/skill.md` (bundled fallback). `Cache-Control: public, max-age=300`. Never a redirect (some agent fetch tools stop at cross-host redirects).
  - `/install.sh`, `/install.ps1`: 302 to `https://github.com/Kristijan-K/crtalo/releases/latest/download/install.sh` / `.ps1`, `Cache-Control: no-store`.
  - `/llms.txt`: plain text: what Crtalo is in two lines, the agent prompt, links to /skill.md, GitHub, docs.
  - MIME: add `.md` and `.webp`/`.gif` if missing. Unknown paths **with a file extension** return 404 text, not index.html. Paths without an extension keep the SPA fallback.
- `public/index.html`:
  - In `#install`, a first block **Let your agent install it**: the prompt `Install Crtalo via https://crtalo.app/skill.md and draw me a sleeping fox` with a Copy button (reuse the existing `copybtn` pattern), and one line: works with OpenCode, Claude Code, Codex, Antigravity and Gemini CLI.
  - Replace the long GitHub installer URLs with `curl -fsSL https://crtalo.app/install.sh | sh` and `irm https://crtalo.app/install.ps1 | iex` (text and data-copy).
  - AI & MCP section: remove "AI works with OpenCode only"; say the AI panel and MCP work with OpenCode, Claude Code, Codex, Antigravity (agy) and Gemini CLI (Gemini less tested); replace the "paste the MCP entry from Settings > OpenCode connection" steps with `crtalo service install --create-token` then `crtalo connect --agent <opencode|claude|codex|agy|gemini>` (OpenCode: prints a fragment for opencode.json), then reload/new chat. Settings menu name is now **Settings > Agent connections**.
  - Keep the visual style; check mobile width.
- `public/skill.md`: copy of `release/skill.md` with the version filled in (0.6.0).
- README: document the routes.
