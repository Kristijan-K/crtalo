# Every coding agent, not only OpenCode

Status: in progress. The shared table is `src/agents.rs` (`Agent`: OpenCode, Claude Code, Codex,
Antigravity `agy`, Gemini CLI). Every track below reads it; none hard-codes an agent's paths.

## Goals

1. **Skill for every agent.** The Crtalo skill is installed once and reaches every agent on the machine.
2. **MCP for every agent.** Chats in any agent can draw through the background service, with no token
   copied into any agent's config.
3. **One chosen agent for the AI panel.** Setup chooses which agent the in-app panel runs. There is no
   per-prompt switching. A missing setting means OpenCode, so existing setups keep working.

## 1. Skill (track: skills)

- `crtalo install` and every update write the skill files once to `agents::canonical_skill_dir(dirs)`
  (`<data>/skills/crtalo`) with `VERSION`, using the existing staged swap.
- For every entry of `agents::skill_targets(dirs)` whose agent is present (its `config_dir` exists or its
  program is on PATH), it makes `<skills_dir>/crtalo` a symlink to the canonical folder. Windows copies
  instead of linking.
- A real folder or a link of the person's own named `crtalo` that does not point at the canonical copy is
  left alone and reported, except the legacy managed copy at `~/.config/opencode/skills/crtalo` that has
  a `VERSION` file written by Crtalo, which is replaced by a link.
- Uninstall removes only links that point at the canonical copy (and managed copies), then the canonical
  folder.
- `crtalo doctor` reports one line per present agent: linked to the current build, stale, missing, or
  shadowed by the person's own folder.
- Agent folders: OpenCode `~/.config/opencode/skills`, Claude `~/.claude/skills`, Codex `~/.agents/skills`
  (also read by OpenCode and Gemini CLI), Antigravity `~/.gemini/config/skills`, Gemini `~/.gemini/skills`.
  Several agents reading the same skill twice is harmless because every link points at one copy.
- Why not `npx skills add`: it needs Node 22.20+, fetches from git (the repo is private), would track the
  repo head rather than the installed build, and sends telemetry. People with other agents can still run
  `npx skills add <data>/skills -g -a <agent>` from the local folder.

## 2. MCP for every agent (track: bridge)

- `crtalo mcp`: a stdio MCP server that reads the service token file itself and forwards each JSON-RPC
  message to `http://127.0.0.1:<port>/mcp` with the bearer token. The token never appears in any agent's
  config or command line.
- Each agent registers it with its own command (`Agent::mcp_add_command`), run from Settings after an
  explicit approval, or from `crtalo connect --agent <slug>|all`. The exact command is also shown for
  pasting. Crtalo never writes an agent's config file itself.
- OpenCode keeps the current `{file:...}` HTTP fragment; the stdio form also works.
- The service labels a window's chat holder from the MCP `clientInfo.name` (`Agent::from_client_name`,
  `Agent::chat_label`) instead of the fixed "OpenCode chat".

## 3. AI panel runs the chosen agent (track: engine)

- `Settings.agent` (`agents::Agent`, default OpenCode) and `Settings.agent_model` (empty means the agent's
  default). OpenCode keeps `server`/`model`.
- `ai.rs` keeps the run lifecycle (Draft, Control, events, pause, cancel, follow-up, undo patch). Only the
  four OpenCode steps of `run_inner` (discover model, create session, prompt, wait/archive) move behind an
  engine interface.
- Runs are told which run they are by the URL path of the private MCP endpoint (`/mcp/run/<id>`) with the
  same bearer token, because other agents do not send OpenCode's `ai.opencode/sessionID` metadata.
- Claude Code: `claude -p --output-format stream-json --verbose --tools "" --strict-mcp-config
  --mcp-config <0600 file> --allowedTools mcp__crtalo --append-system-prompt <editor system> --session-id
  <uuid>`; follow-up with `--resume <uuid>`; cancel by killing the process.
- Codex: `codex exec --json --skip-git-repo-check -s read-only -C <private dir> -c mcp_servers.crtalo...`;
  follow-up with `codex exec resume <id>`; pictures with `-i`.
- Antigravity / Gemini: print mode with stream-json output (or ACP later).
- Setup shows the detected agents and the person picks one; the model field is free text with the agent's
  common aliases.
