// The engine: a psychoscript runtime per pair of limits, a live session per drawing key, and the run semantics of
// docs/next/script-ts-engine.md section 4.
//
// Host calls are synchronous. A canvas call writes its call line and then reads lines until the reply with its run
// and call numbers comes back, so a program needs no await (psychoscript's sync host functions cannot wait for a
// pending Promise). Lines that arrive during a call and are not its reply wait in a queue until the current run ends.
//
// One host function is asynchronous: `crtalo.ask`. It asks Crtalo whether the run may pause (a synchronous "ask"
// call); if so, the program waits on a promise that never settles, the run is suspended to bytes, and the saved state
// goes to Crtalo as a `suspended` line. A later `run` with `resume` continues it: psychoscript calls the same host
// call again with the same key, and `crtalo.ask` returns the answer instead of pausing again (docs/next/script-workspaces.md
// section 7).
import { createHash } from "node:crypto"
import { Buffer } from "node:buffer"
import { Host, Runtime, SnapshotError, fromBytes, toBytes, type Snapshot } from "psychoscript"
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
type ProgramHandle = ReturnType<SessionHandle["program"]>
type RunOutcome = Awaited<ReturnType<ProgramHandle["run"]>>
type RunResult = Exclude<RunOutcome, { ok: "suspended" }>
type SnapshotState = Extract<RunOutcome, { ok: "suspended" }>["state"]
// What one segment of a program ended as: its result, or a pause with the saved state and the call that paused it.
type Driven = { suspended: false; result: RunResult } | { suspended: true; key: string; state: SnapshotState; segmentMs: number }
type Active = { run: RunId; memory: MemoryMap; calls: number }
type Kept = { session: SessionHandle; digest: string; limits: string; bytes: number }
type ResumeAnswer = { key: string; answer: Json }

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
  // While a program runs: how to pause it. `crtalo.ask` calls it with the key of the call that wants the pause; null
  // means no program is running (a library, or a check), so an ask there is an error, not a wait nobody ends.
  let pauseRequest: ((key: string) => void) | null = null
  // While a paused run continues: the call that paused it and its answer, given back when psychoscript calls it again.
  let resumeAnswer: ResumeAnswer | null = null

  // A canvas call: send it, then read until its reply comes. Other runs or stray lines wait for later.
  function call(tool: string, args: Json, kind: "call" | "ask" | "error_pause" = "call"): Json {
    const run = active
    if (run === null) throw new Error("script: the drawing is not reachable from here")
    run.calls += 1
    const number = run.calls
    io.send(
      kind === "ask"
        ? { type: "ask", run: run.run, call: number, args }
        : kind === "error_pause"
          ? { type: "error_pause", run: run.run, call: number, args }
          : { type: "call", run: run.run, call: number, tool, args },
    )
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

  // crtalo.ask: the one asynchronous host function (see the header). Crtalo answers the synchronous "ask" with
  // `{pause: true}` or refuses it by name, so a refused ask throws inside the program, where it can be caught.
  const ask = Host.fn(
    (args, host) => {
      const key = host.key
      if (resumeAnswer !== null && resumeAnswer.key === key) {
        const { answer } = resumeAnswer
        resumeAnswer = null
        return answer
      }
      if (pauseRequest === null) throw new Error("crtalo.ask pauses a program, so it cannot be called from a library or a check")
      const request = (args[0] === undefined ? {} : args[0]) as Json
      call("ask", request, "ask")
      pauseRequest(key)
      // Never settles: the run is suspended while this call is in progress, and resumes into it (drive).
      return new Promise<never>(() => {})
    },
    { type: "async", idempotent: true },
  )

  // The hidden error hook of on_error:"pause": like crtalo.ask, it suspends the run at an uncaught error. On resume
  // it returns the answer ({retry:true} or {skip:true}) that the statement wrapper acts on.
  const errorPause = Host.fn(
    (args, host) => {
      const key = host.key
      if (resumeAnswer !== null && resumeAnswer.key === key) {
        const { answer } = resumeAnswer
        resumeAnswer = null
        return answer
      }
      if (pauseRequest === null) throw new Error("the error pause hook can only run inside a program")
      const request = (args[0] === undefined ? {} : args[0]) as Json
      call("error_pause", request, "error_pause")
      pauseRequest(key)
      return new Promise<never>(() => {})
    },
    { type: "async", idempotent: true },
  )

  function globals(): { [name: string]: unknown } {
    const crtalo = serviceGlobals(call, sentServices ?? SERVICES, ask)
    if (sentScope === "service") return { crtalo, layout: layoutGlobals(call) }
    return {
      canvas: canvasGlobals(call, sentTools ?? TOOLS),
      crtalo,
      layout: layoutGlobals(call),
      __crtalo_error_pause: errorPause,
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

  // A saved state read back for a run: psychoscript restores a state under the limits it was saved with, so a session
// kept under another time limit would ignore this run's timeout_ms (and a paused run would keep its first run's).
// The limits of the run are written into the saved header first, which is checked by build and sources only.
function underLimits(bytes: Uint8Array, timeoutMs: number, maxOutputBytes: number): Snapshot {
  const state = fromBytes(bytes) as Snapshot
  const limits = state.header.limits as { timeoutMs: number | null; maxOutputBytes: number | null }
  limits.timeoutMs = timeoutMs
  limits.maxOutputBytes = maxOutputBytes
  return state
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

  // Runs one segment of a program: until it ends, or until `crtalo.ask` asks to pause it, in which case the program
  // is suspended to bytes at once. The race is set up before the run starts, since a run may call its host right away.
  async function drive(program: ProgramHandle, maxBytes: number): Promise<Driven> {
    const started = performance.now()
    const controller = new AbortController()
    const requested = new Promise<string>((resolve) => {
      pauseRequest = resolve
    })
    const pending = program.run({ signal: controller.signal })
    let first: RunOutcome | string
    try {
      first = await Promise.race([pending, requested])
    } finally {
      pauseRequest = null
    }
    if (typeof first === "string") {
      let suspended: RunOutcome
      try {
        suspended = await program.suspend({ maxBytes })
      } catch (error) {
        // Not saved (too large, or a call that cannot be suspended): the run is stopped, not left waiting.
        controller.abort()
        pending.catch(() => {})
        throw error
      }
      await pending.catch(() => {})
      if (suspended.ok !== "suspended") throw new Error("the program did not pause")
      return { suspended: true, key: first, state: suspended.state, segmentMs: performance.now() - started }
    }
    return { suspended: false, result: first as RunResult }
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
      let session: SessionHandle
      // A paused run continues from its saved state: the snapshot holds its program, its declarations and its
      // position, so no library runs and no code is given. The runtime must be the one that wrote it (build pinned).
      let program: ProgramHandle | null = null
      if (request.resume !== null) {
        const saved = new Uint8Array(Buffer.from(request.resume.state, "base64"))
        const resumed = runtime.experimental.resume(underLimits(saved, request.timeout_ms, request.max_output_bytes))
        session = resumed.session
        program = resumed.program
        resumeAnswer = { key: request.resume.key, answer: request.resume.answer }
      } else {
        const fresh = request.reset || request.library !== null
        if (fresh) {
          session = runtime.experimental.session()
        } else if (request.session !== null) {
          const bytes = new Uint8Array(Buffer.from(request.session, "base64"))
          const digest = sha256(bytes)
          const kept = touch(request.key)
          session =
            kept !== undefined && kept.limits === limits && kept.digest === digest
              ? kept.session
              : runtime.experimental.restore(underLimits(bytes, request.timeout_ms, request.max_output_bytes))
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
        if (request.code.trim() !== "") program = session.program(request.code)
      }

      let value: Json = null
      if (program !== null) {
        const driven = await drive(program, request.max_snapshot_bytes)
        if (driven.suspended) {
          // The session is in the snapshot now; the kept copy would be stale, so it goes.
          sessions.delete(request.key)
          io.send({
            type: "suspended",
            run: request.run,
            call: driven.key,
            state: Buffer.from(toBytes(driven.state)).toString("base64"),
            memory: Object.fromEntries(run.memory),
            segment_ms: Math.round(driven.segmentMs),
          })
          return
        }
        const result = driven.result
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
      pauseRequest = null
      resumeAnswer = null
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
  // canvas.merge.*: the merge namespace (docs/next/merge-drawings.md section 9). Each takes one object argument.
  canvas.merge = {
    begin: Host.fn((args) => call("merge.begin", (args[0] ?? {}) as Json)),
    look: Host.fn((args) => call("merge.look", (args[0] ?? {}) as Json)),
    resolve: Host.fn((args) => call("merge.resolve", (args[0] ?? {}) as Json)),
    status: Host.fn(() => call("merge.status", {})),
    apply: Host.fn((args) => call("merge.apply", (args[0] ?? {}) as Json)),
    abort: Host.fn(() => call("merge.abort", {})),
  }
  return canvas
}

// crtalo.<name>(args): a service function, answered by Crtalo as a "service" call with its name and arguments
// (undefined is {}). Dotted names nest, so "preview.apply" is crtalo.preview.apply. Crtalo decides what each
// one may do in this run (a drawing run refuses the ones with outside effects). `crtalo.ask` is the one
// asynchronous function: it is the engine's own, not a service call.
function serviceGlobals(
  call: (tool: string, args: Json) => Json,
  names: readonly string[],
  ask: unknown,
): { [name: string]: unknown } {
  const crtalo: { [name: string]: unknown } = {}
  for (const name of names) {
    if (name === "ask") {
      crtalo.ask = ask
      continue
    }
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
