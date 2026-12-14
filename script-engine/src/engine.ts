// The engine: a psychoscript runtime per pair of limits, a live session per drawing key, and the run semantics of
// docs/next/script-ts-engine.md section 4.
//
// Host calls are synchronous. A canvas call writes its call line and then reads lines until the reply with its run
// and call numbers comes back, so a program needs no await (psychoscript's sync host functions cannot wait for a
// pending Promise). Lines that arrive during a call and are not its reply wait in a queue until the current run ends.
import { createHash } from "node:crypto"
import { Buffer } from "node:buffer"
import { Host, Runtime, SnapshotError, toBytes } from "psychoscript"
import {
  ENGINE,
  ENGINE_VERSION,
  PROTOCOL_VERSION,
  SERVICES,
  TOOLS,
  parseLine,
  type CheckRequest,
  type Diagnostic,
  type Json,
  type Outgoing,
  type RunRequest,
  type RunId,
  type Scope,
} from "./protocol"
import { forwardedLayout, layoutFunctions } from "./layout"
import { memoryGlobal, type MemoryMap } from "./memory"

export type Io = {
  // Writes one message.
  send: (message: Outgoing) => void
  // The next line of input, waiting for it if need be; null at the end of input.
  read: () => string | null
}
export type Log = (text: string) => void
export type Engine = {
  ready: () => void
  handle: (line: string) => Promise<void>
  serve: () => Promise<void>
}

type RuntimeHandle = ReturnType<typeof Runtime.make>
type SessionHandle = ReturnType<RuntimeHandle["experimental"]["session"]>
type Active = { run: RunId; memory: MemoryMap; calls: number }
type Kept = { session: SessionHandle; digest: string; limits: string; bytes: number }

const MAX_SESSIONS = 32
// Retained session bytes across all keys: states are evicted oldest-first past this, and a
// single save past the run's own cap fails as SessionTooLarge instead of being kept.
const MAX_RETAINED_SESSION_BYTES = 256 * 1024 * 1024
const MAX_RUNTIMES = 8
// Lines that arrive while a run is busy and wait for the next serve pass.
const MAX_DEFERRED = 1024

export function createEngine(io: Io, log: Log = () => {}): Engine {
  let active: Active | null = null
  const deferred: string[] = []
  const runtimes = new Map<string, RuntimeHandle>()
  const sessions = new Map<string, Kept>()

  // A canvas call: send it, then read until its reply comes. Other runs or stray lines wait for later.
  function call(tool: string, args: Json): Json {
    const run = active
    if (run === null) throw new Error("script: the drawing is not reachable from here")
    run.calls += 1
    const number = run.calls
    io.send({ type: "call", run: run.run, call: number, tool, args })
    for (;;) {
      const line = io.read()
      if (line === null) throw new Error("script: the drawing stopped answering")
      if (line.trim() === "") continue
      const parsed = parseLine(line)
      if (parsed.ok && parsed.message.type === "reply") {
        if (parsed.message.run === run.run && parsed.message.call === number) {
          if (parsed.message.ok) return parsed.message.value ?? null
          throw new Error(parsed.message.error ?? "the drawing did not answer")
        }
        log("ignored a reply for run " + parsed.message.run + ", call " + parsed.message.call)
        continue
      }
      if (deferred.length >= MAX_DEFERRED) {
        deferred.shift()
        log("dropped the oldest deferred line at the cap")
      }
      deferred.push(line)
    }
  }

  // The tool list Crtalo sent with the current run (its registry), or the
  // bundled fallback before the first run names one. Part of the runtime
  // cache key, so a changed list rebuilds the canvas globals.
  let sentTools: readonly string[] | null = null
  // The service functions and the scope of the current run, with the same rules: both are part of
  // the runtime cache key. A service run has no canvas and no memory.
  let sentServices: readonly string[] | null = null
  let sentScope: Scope = "drawing"

  function globals(): { [name: string]: unknown } {
    const crtalo = serviceGlobals(call, sentServices ?? SERVICES)
    if (sentScope === "service") return { crtalo, layout: layoutGlobals(call) }
    return {
      canvas: canvasGlobals(call, sentTools ?? TOOLS),
      crtalo,
      layout: layoutGlobals(call),
      memory: memoryGlobal(() => {
        if (active === null) throw new Error("memory is unavailable")
        return active.memory
      }),
    }
  }

  function runtimeFor(timeoutMs: number, maxOutputBytes: number): { runtime: RuntimeHandle; limits: string } {
    const limits =
      timeoutMs + ":" + maxOutputBytes + ":" + (sentTools ?? TOOLS).join(",") + ":" + (sentServices ?? SERVICES).join(",") + ":" + sentScope
    let runtime = runtimes.get(limits)
    if (runtime === undefined) {
      if (runtimes.size >= MAX_RUNTIMES) runtimes.clear()
      // psychoscript's JS limits are time and output only: there is no heap budget to pass.
      // Node's heap is capped by the host's --max-old-space-size flag and Bun's by the host's
      // RSS watchdog; see script_ts.rs.
      runtime = Runtime.make({ globals: () => globals(), limits: { timeoutMs, maxOutputBytes } })
      runtimes.set(limits, runtime)
    }
    return { runtime, limits }
  }

  // Keeps a session as the newest for its key, and forgets the oldest past the count or byte
  // caps. A forgotten session is restored from the bytes Crtalo sends with the next run.
  function keep(key: string, kept: Kept): void {
    sessions.delete(key)
    sessions.set(key, kept)
    const retained = () => [...sessions.values()].reduce((sum, s) => sum + s.bytes, 0)
    while (sessions.size > MAX_SESSIONS || retained() > MAX_RETAINED_SESSION_BYTES) {
      const oldest = sessions.keys().next().value
      if (oldest === undefined || oldest === key) break
      sessions.delete(oldest)
    }
  }

  // The saved state, or null when it is over the run's session cap.
  function saveBounded(session: SessionHandle, maxBytes: number): Uint8Array | null {
    const bytes = toBytes(session.save())
    return bytes.length <= maxBytes ? bytes : null
  }

  function touch(key: string): Kept | undefined {
    const kept = sessions.get(key)
    if (kept !== undefined) keep(key, kept)
    return kept
  }

  // A program's parse and compile, as its run would do them, with nothing run: the same diagnostic a run would
  // fail with first (psychoscript's Runtime.compile). A check touches no session and no host.
  let checker: ReturnType<typeof Runtime.make> | undefined
  function checkAnswer(request: CheckRequest): Outgoing {
    checker ??= Runtime.make()
    const compiled = checker.compile(request.code)
    if (compiled.ok) return { type: "checked", check: request.check, ok: true }
    return { type: "checked", check: request.check, ok: false, error: { ...compiled.error } }
  }

  // A failed run drops its session: the live one may hold the changes of the failed cell.
  function failed(request: RunRequest, error: Diagnostic, logs: string[]): void {
    sessions.delete(request.key)
    io.send({ type: "done", run: request.run, ok: false, error, logs })
  }

  async function execute(request: RunRequest): Promise<void> {
    if (request.tools !== undefined) sentTools = request.tools
    if (request.services !== undefined) sentServices = request.services
    sentScope = request.scope ?? "drawing"
    const run: Active = { run: request.run, memory: new Map(Object.entries(request.memory)), calls: 0 }
    active = run
    const logs: string[] = []
    try {
      const { runtime, limits } = runtimeFor(request.timeout_ms, request.max_output_bytes)
      const fresh = request.reset || request.library !== null
      let session: SessionHandle
      if (fresh) {
        session = runtime.experimental.session()
      } else if (request.session !== null) {
        const bytes = new Uint8Array(Buffer.from(request.session, "base64"))
        const digest = sha256(bytes)
        const kept = touch(request.key)
        session =
          kept !== undefined && kept.limits === limits && kept.digest === digest
            ? kept.session
            : runtime.experimental.restore(bytes)
      } else {
        session = runtime.experimental.session()
      }

      if (fresh && request.library !== null && request.library.trim() !== "") {
        const result = await session.eval(request.library)
        logs.push(...(result.logs ?? []))
        if (!result.ok) {
          failed(request, libraryDiagnostic(result.error), logs)
          return
        }
      }

      let value: Json = null
      if (request.code.trim() !== "") {
        const result = await session.eval(request.code)
        logs.push(...(result.logs ?? []))
        if (!result.ok) {
          if (request.keep) {
            // Keep what the cell declared and changed before it failed, as Crtalo keeps the drawing.
            const bytes = saveBounded(session, request.max_session_bytes)
            if (bytes !== null) {
              keep(request.key, { session, digest: sha256(bytes), limits, bytes: bytes.length })
              io.send({
                type: "done",
                run: request.run,
                ok: false,
                error: { ...result.error },
                logs,
                memory: Object.fromEntries(run.memory),
                session: Buffer.from(bytes).toString("base64"),
              })
              return
            }
            // Too large to keep: the failure stands with no checkpoint, so the host rolls back.
            failed(request, { ...result.error }, logs)
            return
          }
          failed(request, { ...result.error }, logs)
          return
        }
        value = result.value as Json
      }

      const bytes = saveBounded(session, request.max_session_bytes)
      if (bytes === null) {
        failed(
          request,
          {
            kind: "SessionTooLarge",
            message:
              "the saved session is over the " + request.max_session_bytes + " byte limit, so nothing was kept; start fresh with reset and smaller declarations",
          },
          logs,
        )
        return
      }
      keep(request.key, { session, digest: sha256(bytes), limits, bytes: bytes.length })
      io.send({
        type: "done",
        run: request.run,
        ok: true,
        value,
        logs,
        memory: Object.fromEntries(run.memory),
        session: Buffer.from(bytes).toString("base64"),
      })
    } catch (error) {
      sessions.delete(request.key)
      io.send({ type: "done", run: request.run, ok: false, error: internalDiagnostic(error), logs })
    } finally {
      active = null
    }
  }

  async function handle(line: string): Promise<void> {
    const parsed = parseLine(line)
    if (!parsed.ok) {
      log("ignored a line: " + parsed.reason)
      if (parsed.run !== undefined) {
        io.send({ type: "done", run: parsed.run, ok: false, error: { kind: "BadRequest", message: parsed.reason }, logs: [] })
      }
      return
    }
    if (parsed.message.type === "reply") {
      log("ignored a reply for run " + parsed.message.run + ": no call is waiting")
      return
    }
    if (parsed.message.type === "check") {
      io.send(checkAnswer(parsed.message))
      return
    }
    await execute(parsed.message)
  }

  async function serve(): Promise<void> {
    for (;;) {
      const line = deferred.length > 0 ? (deferred.shift() as string) : io.read()
      if (line === null) return
      if (line.trim() === "") continue
      try {
        await handle(line)
      } catch (error) {
        log("could not handle a line: " + String(error))
      }
    }
  }

  return {
    ready() {
      io.send({ type: "ready", engine: ENGINE, version: ENGINE_VERSION, api: PROTOCOL_VERSION })
    },
    handle,
    serve,
  }
}

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex")
}

// A failure inside the library: its lines are its own, and its "<program>" frames say "<library>".
function libraryDiagnostic(error: Diagnostic): Diagnostic {
  const out: Diagnostic = { kind: error.kind, message: error.message.split("<program>:").join("<library>:"), in: "library" }
  if (error.location !== undefined) out.location = { line: error.location.line, column: error.location.column }
  return out
}

function internalDiagnostic(error: unknown): Diagnostic {
  if (error instanceof SnapshotError) return { kind: "SnapshotError", message: error.message }
  return { kind: "Internal", message: error instanceof Error ? error.message : String(error) }
}

function isRecord(value: unknown): value is { [key: string]: unknown } {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

// canvas.<tool>(args): the arguments without id and revision, which the run supplies; undefined is {}.
function toolCall(call: (tool: string, args: Json) => Json, tool: string, input: unknown): Json {
  const args = input === undefined ? {} : input
  if (isRecord(args)) {
    delete args.id
    delete args.revision
  }
  return call(tool, args as Json)
}

function canvasGlobals(call: (tool: string, args: Json) => Json, tools: readonly string[]): { [name: string]: unknown } {
  const canvas: { [name: string]: unknown } = {}
  for (const tool of tools) {
    canvas[tool] = Host.fn((args) => toolCall(call, tool, args[0]))
  }
  canvas.state = Host.fn((args) => toolCall(call, "get_state", args[0]))
  canvas.element = Host.fn((args) => {
    const id = args[0]
    if (typeof id !== "string") throw new TypeError("canvas.element(id) needs an element id as a string")
    return call("element", { id })
  })
  canvas.ids = Host.fn(() => call("ids", {}))
  // canvas.query(filters): Crtalo matches it against the draft itself and pages internally, so
  // a program gets every match in one call. Undefined filters are {} (every element).
  canvas.query = Host.fn((args) => call("query", args[0] === undefined ? {} : args[0]))
  // The validation toolkit's two-argument helpers, sent as the object the Rust engine sends too:
  // canvas.validate(tool, args) and canvas.applyFixes(findings, options) (script_checks.rs).
  canvas.validate = Host.fn((args) =>
    call("validate", { tool: (args[0] ?? null) as Json, args: (args[1] ?? {}) as Json }),
  )
  canvas.applyFixes = Host.fn((args) =>
    call("applyFixes", { findings: (args[0] ?? null) as Json, options: (args[1] ?? {}) as Json }),
  )
  // canvas.spec.set(spec), canvas.spec.get(), canvas.spec.check(): the checklist namespace.
  canvas.spec = {
    set: Host.fn((args) => call("spec.set", { spec: (args[0] ?? null) as Json })),
    get: Host.fn(() => call("spec.get", {})),
    check: Host.fn(() => call("spec.check", {})),
  }
  return canvas
}

// crtalo.<name>(args): a service function, answered by Crtalo as a "service" call with its name and arguments
// (undefined is {}). Dotted names nest, so "preview.apply" is crtalo.preview.apply. Crtalo decides what each
// one may do in this run (a drawing run refuses the ones with outside effects).
function serviceGlobals(call: (tool: string, args: Json) => Json, names: readonly string[]): { [name: string]: unknown } {
  const crtalo: { [name: string]: unknown } = {}
  for (const name of names) {
    const path = name.split(".")
    const leaf = path.pop() as string
    let group = crtalo
    for (const part of path) {
      if (!isRecord(group[part])) group[part] = {}
      group = group[part] as { [name: string]: unknown }
    }
    group[leaf] = Host.fn((args) => call("service", { name, args: args[0] === undefined ? {} : args[0] }))
  }
  return crtalo
}

function layoutGlobals(call: (tool: string, args: Json) => Json): { [name: string]: unknown } {
  const layout: { [name: string]: unknown } = {}
  for (const name of Object.keys(layoutFunctions) as Array<keyof typeof layoutFunctions>) {
    const f = layoutFunctions[name]
    layout[name] = Host.fn((args) => {
      const input = args[0] === undefined ? {} : args[0]
      try {
        return f(input)
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error)
        throw new TypeError("layout." + name + ": " + message)
      }
    })
  }
  // Helpers Crtalo computes in Rust (script_layout::compute), so both engines agree and
  // measureText can use the renderer's font metrics. Errors come back already named
  // "layout.<name>: ..." from Rust; keep that exact text as a TypeError, as the Rust engine does.
  for (const name of forwardedLayout) {
    layout[name] = Host.fn((args) => {
      try {
        return call("layout", { name, args: args.map((a) => (a === undefined ? null : a)) })
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error)
        throw new TypeError(message.startsWith("layout.") ? message : "layout." + name + ": " + message)
      }
    })
  }
  return layout
}
