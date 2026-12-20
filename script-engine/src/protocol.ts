// The JSON-lines protocol between Crtalo and this engine: docs/next/script-ts-engine.md, section 3.

export const ENGINE = "psychoscript-ts"
export const ENGINE_VERSION = "0.17.1"

/** The host/engine protocol version: v2 adds `max_session_bytes` to a run and `api` to ready. */
export const PROTOCOL_VERSION = 2

// The drawing tools a program may call as canvas.<name>(args): the fallback used when a run
// carries no tools list. Crtalo sends the canonical registry list (src/canvas_api/registry.rs)
// with every run; a Rust test holds this fallback to the same list.
export const TOOLS = [
  "draw", "fill", "letter", "shapes", "stencils", "revise", "place", "pins", "scenes", "callouts", "layout_align",
  "tidy", "auto_layout", "diagram", "picture", "edit_content", "timeline_edit", "chart_edit", "diagram_edit", "uml_edit", "sequence_edit", "diagram_source", "components", "get_state", "look", "inspect", "stamps",
  "finish", "set_mode", "generate_image",
  // Answered by Crtalo through revise: deletes by ids or by a rectangle.
  "erase",
  // The validation toolkit (script_checks.rs). validate and applyFixes take two arguments and spec.* is a
  // nested namespace; engine.ts binds those by hand, so only the flat functions are listed.
  "savepoint", "restore", "diff", "score", "expect", "graph", "texts", "pixels", "handoff", "help",
  "validate", "applyFixes",
  // Document import in a drawing run (canvas.documents: reference and import of a prepared plan, smart-import.md section 10).
  "documents",
  // Not tools: the canvas.state, canvas.element, canvas.ids and canvas.query shorthands travel
  // as "get_state", "element", "ids" and "query" calls (see engine.ts). The layout helpers
  // beyond row/column/grid/center travel as "layout" calls ({name, args}) and Crtalo computes
  // them in Rust (script_layout::compute), so both engines answer identically.
] as const

// The service functions a program may call as crtalo.<name>(args) (dotted names nest: "preview.apply" is
// crtalo.preview.apply). Crtalo sends the registry's list with every run; a Rust test holds this fallback to it.
export const SERVICES = [
  "open", "list", "import_copy", "create_drawing", "job", "wait", "export", "voices", "narration_plan", "open_in_editor",
  "preview.apply", "preview.discard", "stamps", "stamp_add", "packs", "skill", "style", "styles.list", "styles.compile", "styles.create", "styles.open", "styles.set_default",
  "templates.list", "templates.create", "templates.open", "templates.delete",
  "documents.inspect", "documents.status", "documents.prepare", "documents.discard",
  "workspace.begin", "workspace.commit", "workspace.discard", "workspace.list", "workspace.status",
  "jobs.script", "jobs.cancel", "jobs.list", "recipes.save", "recipes.list", "recipes.get", "recipes.delete", "recipes.run",
  "ask", "runs.list", "merge.analyze", "help", "progress",
  "share.create", "share.list", "share.link", "share.pause", "share.resume", "share.revoke", "share.disable_web",
] as const

/** Which globals a run gets: a drawing run has canvas, and a service run (no drawing) has crtalo and layout only. */
export type Scope = "drawing" | "service"

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }

export type RunRequest = {
  type: "run"
  run: RunId
  key: string
  code: string
  library: string | null
  reset: boolean
  /** On an uncaught error keep the session as the failed cell left it, and send it with the failure. */
  keep: boolean
  session: string | null
  memory: { [key: string]: Json }
  timeout_ms: number
  max_output_bytes: number
  /** The most bytes a saved session may hold; a larger save fails the run as SessionTooLarge. */
  max_session_bytes: number
  /** The registry's script-callable tool names, sent by Crtalo with every run; the fallback TOOLS applies when absent. */
  tools?: string[]
  /** The PsychoScript API version the tools list belongs to. */
  script_api?: number
  /** `drawing` (the default: canvas, memory and crtalo) or `service` (no drawing: crtalo and layout only). */
  scope?: Scope
  /** The registry's service function names (dotted for nested ones), sent by Crtalo; the bundled list applies when absent. */
  services?: string[]
  /** The most bytes a suspended run's saved state may hold; a larger one fails the suspend. */
  max_snapshot_bytes: number
  /**
   * Continue a paused run from its saved state (base64 of the snapshot bytes) instead of running `code`, which must then
   * be empty. `key` is the call that paused it, and `answer` is what that call returns now.
   */
  resume: { state: string; key: string; answer: Json } | null
}

export type ReplyMessage = {
  type: "reply"
  run: RunId
  call: number
  ok: boolean
  value?: Json
  error?: string
}

/**
 * Crtalo asks whether a program parses and compiles on this engine, as its run would, without running it. The
 * answer is `checked` with the same id. Only Crtalo sends it, before it saves a recipe (script_ts.rs `check`).
 */
export type CheckRequest = {
  type: "check"
  check: RunId
  code: string
}

export type Incoming = RunRequest | ReplyMessage | CheckRequest

export type Diagnostic = {
  kind: string
  message: string
  location?: { line: number; column: number }
  in?: "library"
}

export type Outgoing =
  | { type: "ready"; engine: string; version: string; api: number }
  | { type: "checked"; check: RunId; ok: true }
  | { type: "checked"; check: RunId; ok: false; error: Diagnostic }
  | { type: "call"; run: RunId; call: number; tool: string; args: Json }
  /** `crtalo.ask(args)`: asks Crtalo whether this run may pause; the reply is `{pause: true}` or an error. */
  | { type: "ask"; run: RunId; call: number; args: Json }
  /** The hidden error hook of on_error pause: asks Crtalo to pause at an uncaught error. */
  | { type: "error_pause"; run: RunId; call: number; args: Json }
  /**
   * The run paused at `call` (its call key). `state` is the saved snapshot, base64 of its bytes; `memory` is the run's
   * memory at the pause. Its logs stay in the snapshot and come back with the final answer.
   */
  | { type: "suspended"; run: RunId; call: string; state: string; memory: { [key: string]: Json }; segment_ms: number }
  | { type: "done"; run: RunId; ok: true; value: Json; logs: string[]; memory: { [key: string]: Json }; session: string }
  | {
      type: "done"
      run: RunId
      ok: false
      error: Diagnostic
      logs: string[]
      /** With keep: the session and memory as the failed cell left them. */
      memory?: { [key: string]: Json }
      session?: string
    }

/** A run id as Crtalo sends it: a string or a whole number. It is echoed back unchanged. */
export type RunId = string | number

const isRunId = (v: unknown): v is RunId => typeof v === "string" || (typeof v === "number" && Number.isSafeInteger(v))

export type Parsed = { ok: true; message: Incoming } | { ok: false; reason: string; run?: RunId }

const DEFAULT_TIMEOUT_MS = 20000
const DEFAULT_MAX_OUTPUT_BYTES = 65536
const DEFAULT_MAX_SESSION_BYTES = 64 * 1024 * 1024
const DEFAULT_MAX_SNAPSHOT_BYTES = 16 * 1024 * 1024

type Record_ = { [key: string]: unknown }

function isRecord(value: unknown): value is Record_ {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

// The value, or the default when it is absent; undefined when it is not a positive number.
function positive(value: unknown, fallback: number): number | undefined {
  if (value === undefined) return fallback
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : undefined
}

// Reads one line. A run that is well formed but has a bad field carries its run id, so the engine can answer it.
export function parseLine(line: string): Parsed {
  let raw: unknown
  try {
    raw = JSON.parse(line)
  } catch {
    return { ok: false, reason: "not JSON" }
  }
  if (!isRecord(raw)) return { ok: false, reason: "not a JSON object" }
  if (raw.type === "reply") return parseReply(raw)
  if (raw.type === "run") return parseRun(raw)
  if (raw.type === "check") return parseCheck(raw)
  return { ok: false, reason: "unknown message type" }
}

// A check with its id and its code as text; anything else is a bad line, like any other.
function parseCheck(raw: Record_): Parsed {
  if (!isRunId(raw.check)) return { ok: false, reason: "check needs an id" }
  if (typeof raw.code !== "string") return { ok: false, reason: "check needs its code as text" }
  return { ok: true, message: { type: "check", check: raw.check, code: raw.code } }
}

function parseReply(raw: Record_): Parsed {
  if (!isRunId(raw.run)) return { ok: false, reason: "reply without a run" }
  if (typeof raw.call !== "number" || !Number.isInteger(raw.call)) return { ok: false, reason: "reply without a call number" }
  if (typeof raw.ok !== "boolean") return { ok: false, reason: "reply without ok" }
  return {
    ok: true,
    message: {
      type: "reply",
      run: raw.run,
      call: raw.call,
      ok: raw.ok,
      value: raw.value as Json,
      error: typeof raw.error === "string" ? raw.error : undefined,
    },
  }
}

function parseRun(raw: Record_): Parsed {
  if (!isRunId(raw.run)) return { ok: false, reason: "run without a run id" }
  const run = raw.run
  const bad = (reason: string): Parsed => ({ ok: false, reason, run })
  if (typeof raw.key !== "string") return bad("key must be a string")
  if (typeof raw.code !== "string") return bad("code must be a string")
  const code = raw.code
  let library: string | null = null
  if (raw.library !== undefined && raw.library !== null) {
    if (typeof raw.library !== "string") return bad("library must be a string or null")
    library = raw.library
  }
  if (raw.reset !== undefined && typeof raw.reset !== "boolean") return bad("reset must be a boolean")
  if (raw.keep !== undefined && typeof raw.keep !== "boolean") return bad("keep must be a boolean")
  let session: string | null = null
  if (raw.session !== undefined && raw.session !== null) {
    if (typeof raw.session !== "string") return bad("session must be a string or null")
    session = raw.session
  }
  let memory: { [key: string]: Json } = {}
  if (raw.memory !== undefined) {
    if (!isRecord(raw.memory)) return bad("memory must be an object")
    memory = raw.memory as { [key: string]: Json }
  }
  const timeout = positive(raw.timeout_ms, DEFAULT_TIMEOUT_MS)
  if (timeout === undefined) return bad("timeout_ms must be a positive number")
  const maxOutput = positive(raw.max_output_bytes, DEFAULT_MAX_OUTPUT_BYTES)
  if (maxOutput === undefined) return bad("max_output_bytes must be a positive number")
  const maxSession = positive(raw.max_session_bytes, DEFAULT_MAX_SESSION_BYTES)
  if (maxSession === undefined) return bad("max_session_bytes must be a positive number")
  let tools: string[] | undefined
  if (raw.tools !== undefined) {
    if (!Array.isArray(raw.tools) || !raw.tools.every((t) => typeof t === "string" && t !== "")) return bad("tools must be a list of tool names")
    tools = raw.tools as string[]
  }
  let scriptApi: number | undefined
  if (raw.script_api !== undefined) {
    if (typeof raw.script_api !== "number" || !Number.isInteger(raw.script_api) || raw.script_api <= 0) return bad("script_api must be a positive integer")
    scriptApi = raw.script_api
  }
  let scope: Scope | undefined
  if (raw.scope !== undefined) {
    if (raw.scope !== "drawing" && raw.scope !== "service") return bad("scope must be drawing or service")
    scope = raw.scope
  }
  const maxSnapshot = positive(raw.max_snapshot_bytes, DEFAULT_MAX_SNAPSHOT_BYTES)
  if (maxSnapshot === undefined) return bad("max_snapshot_bytes must be a positive number")
  let resume: RunRequest["resume"] = null
  if (raw.resume !== undefined && raw.resume !== null) {
    if (!isRecord(raw.resume)) return bad("resume must be an object with state, key and answer")
    if (typeof raw.resume.state !== "string") return bad("resume.state must be the saved state as base64 text")
    if (typeof raw.resume.key !== "string") return bad("resume.key must be the paused call's key")
    if (code !== "") return bad("a resumed run takes no code")
    resume = { state: raw.resume.state, key: raw.resume.key, answer: (raw.resume.answer ?? null) as Json }
  }
  let services: string[] | undefined
  if (raw.services !== undefined) {
    if (!Array.isArray(raw.services) || !raw.services.every((t) => typeof t === "string" && t !== "")) return bad("services must be a list of names")
    services = raw.services as string[]
  }
  return {
    ok: true,
    message: {
      type: "run",
      run,
      key: raw.key,
      code: raw.code,
      library,
      reset: raw.reset === true,
      keep: raw.keep === true,
      session,
      memory,
      timeout_ms: timeout,
      max_output_bytes: maxOutput,
      max_session_bytes: maxSession,
      max_snapshot_bytes: maxSnapshot,
      resume,
      ...(tools !== undefined ? { tools } : {}),
      ...(scriptApi !== undefined ? { script_api: scriptApi } : {}),
      ...(scope !== undefined ? { scope } : {}),
      ...(services !== undefined ? { services } : {}),
    },
  }
}
