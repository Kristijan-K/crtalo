// A fake Crtalo in the same process: the engine's output goes to a function that answers canvas calls by
// putting reply lines in the inbox, which is the engine's input. Everything is synchronous, as on the pipe.
import { createEngine } from "../src/engine"

export type Msg = any
export type Reply = { ok: boolean; value?: unknown; error?: string } | undefined
export type Answer = (tool: string, args: unknown, call: number) => Reply

export type Harness = {
  engine: ReturnType<typeof createEngine>
  out: Msg[]
  logs: string[]
  inbox: string[]
  feed: (line: string) => void
}

export function harness(answer: Answer = (tool, args) => ({ ok: true, value: { tool, args } })): Harness {
  const out: Msg[] = []
  const logs: string[] = []
  const inbox: string[] = []
  const engine = createEngine(
    {
      send: (message: Msg) => {
        out.push(message)
        if (message.type !== "call") return
        const reply = answer(message.tool, message.args, message.call)
        if (reply === undefined) return
        inbox.push(JSON.stringify({ type: "reply", run: message.run, call: message.call, ...reply }))
      },
      read: () => (inbox.length > 0 ? (inbox.shift() as string) : null),
    },
    (text) => logs.push(text),
  )
  return { engine, out, logs, inbox, feed: (line) => inbox.push(line) }
}

export type RunInput = {
  run?: string
  key?: string
  code: string
  library?: string | null
  reset?: boolean
  keep?: boolean
  session?: string | null
  memory?: Record<string, unknown>
  timeout_ms?: number
  max_output_bytes?: number
  max_session_bytes?: number
  tools?: string[]
  script_api?: number
  scope?: "drawing" | "service"
  services?: string[]
}

let serial = 0

export function runLine(id: string, input: RunInput): string {
  return JSON.stringify({
    type: "run",
    run: id,
    key: input.key ?? "drawing",
    code: input.code,
    library: input.library ?? null,
    reset: input.reset ?? false,
    keep: input.keep ?? false,
    session: input.session ?? null,
    memory: input.memory ?? {},
    timeout_ms: input.timeout_ms ?? 2000,
    max_output_bytes: input.max_output_bytes ?? 65536,
    ...(input.max_session_bytes === undefined ? {} : { max_session_bytes: input.max_session_bytes }),
    ...(input.tools !== undefined ? { tools: input.tools } : {}),
    ...(input.script_api !== undefined ? { script_api: input.script_api } : {}),
    ...(input.scope !== undefined ? { scope: input.scope } : {}),
    ...(input.services !== undefined ? { services: input.services } : {}),
  })
}

// One run, fed and served; returns its done message.
export async function run(h: Harness, input: RunInput): Promise<Msg> {
  const id = input.run ?? "run" + ++serial
  h.feed(runLine(id, input))
  await h.engine.serve()
  const done = h.out.find((m) => m.type === "done" && m.run === id)
  if (done === undefined) throw new Error("no done message for " + id)
  return done
}

export const callsOf = (h: Harness): Msg[] => h.out.filter((m) => m.type === "call")
