// crtalo.ask: a run pauses to bytes and continues from them (docs/next/script-workspaces.md section 7). The host here
// is the fake Crtalo of harness.ts: it answers `ask` with {pause: true} unless a test says otherwise.
import { describe, expect, test } from "bun:test"
import { harness, run, runLine, endOf, type Msg } from "./harness"

const b64 = (text: string) => Buffer.from(text, "utf8").toString("base64")
const unb64 = (text: string) => Buffer.from(text, "base64").toString("utf8")

// Runs one program; returns its last message (suspended or done) and the harness.
async function start(h: ReturnType<typeof harness>, id: string, code: string, extra: Record<string, unknown> = {}): Promise<Msg> {
  h.feed(runLine(id, { run: id, code, ...extra }))
  await h.engine.serve()
  const end = endOf(h, id)
  if (end === undefined) throw new Error("no end for " + id)
  return end
}

// Continues a suspended run with an answer, as Crtalo does on `script {resume, answer}`.
async function resume(h: ReturnType<typeof harness>, id: string, suspended: Msg, answer: unknown, timeout = 2000): Promise<Msg> {
  h.feed(runLine(id, { code: "", run: id, timeout_ms: timeout, resume: { state: suspended.state, key: suspended.call, answer } }))
  await h.engine.serve()
  const end = endOf(h, id)
  if (end === undefined) throw new Error("no end for " + id)
  return end
}

describe("crtalo.ask pauses and resumes", () => {
  test("a program pauses at ask and the answer comes back on resume, with variables intact", async () => {
    const h = harness()
    const first = await start(h, "p1", "const before = 7; const a = await crtalo.ask({question: 'which?'}); return {before, a}")
    expect(first.type).toBe("suspended")
    expect(typeof first.call).toBe("string")
    expect(first.state.length).toBeGreaterThan(0)
    // The ask request reached Crtalo before the pause, with its arguments.
    const asked = h.out.find((m) => m.type === "ask")
    expect(asked.args).toEqual({ question: "which?" })
    const done = await resume(h, "p1b", first, { pick: "left" })
    expect(done.type).toBe("done")
    expect(done.ok).toBe(true)
    expect(done.value).toEqual({ before: 7, a: { pick: "left" } })
  })

  test("a loop over answers pauses many times in one run and keeps its helpers", async () => {
    const h = harness()
    const code = `
      function double(x) { return x * 2 }
      let total = 0
      let a
      while (!(a = await crtalo.ask({question: 'next?', n: total})).done) {
        total += double(a.value)
      }
      return { total, asks: a.asked }
    `
    const answers = [{ value: 1 }, { value: 2 }, { value: 3 }, { done: true, asked: 3 }]
    let end = await start(h, "loop0", code)
    for (let i = 0; i < answers.length; i++) {
      expect(end.type).toBe("suspended")
      end = await resume(h, "loop" + (i + 1), end, answers[i])
    }
    expect(end.type).toBe("done")
    expect(end.ok).toBe(true)
    expect(end.value).toEqual({ total: 12, asks: 3 })
    expect(h.out.filter((m) => m.type === "suspended").length).toBe(4)
  })

  test("the answer steers the branch the program takes", async () => {
    const h = harness()
    const end = await start(h, "steer", "const r = await crtalo.ask({question: 'fix?'}); return r.action === 'skip' ? 'skipped' : 'applied ' + r.action")
    const skipped = await resume(h, "steer-skip", end, { action: "skip" })
    expect(skipped.value).toBe("skipped")
    const h2 = harness()
    const end2 = await start(h2, "steer2", "const r = await crtalo.ask({question: 'fix?'}); return r.action === 'skip' ? 'skipped' : 'applied ' + r.action")
    const applied = await resume(h2, "steer2-apply", end2, { action: "move" })
    expect(applied.value).toBe("applied move")
  })

  test("a snapshot resumes in a fresh engine, as after a restart", async () => {
    const first = harness()
    const end = await start(first, "restart", "let n = 5; const a = await crtalo.ask({question: 'go?'}); return n + a")
    const second = harness()
    const done = await resume(second, "restart-b", end, 10)
    expect(done.ok).toBe(true)
    expect(done.value).toBe(15)
  })

  test("a refused ask throws inside the program, where it can be caught, and the run does not pause", async () => {
    const h = harness(undefined, () => ({ ok: false, error: "crtalo.ask pauses a drawing run only" }))
    const end = await start(h, "refused", "try { await crtalo.ask({question: 'q'}); return 'paused' } catch (e) { return 'caught: ' + e.message }")
    expect(end.type).toBe("done")
    expect(end.ok).toBe(true)
    expect(end.value).toBe("caught: crtalo.ask pauses a drawing run only")
    expect(h.out.some((m) => m.type === "suspended")).toBe(false)
  })

  test("ask in a library is an error, not a pause nobody could end", async () => {
    const h = harness()
    await run(h, { run: "lib", code: "return 1", library: "const x = await crtalo.ask({question: 'q'})" })
    const done = endOf(h, "lib")
    expect(done.type).toBe("done")
    expect(done.ok).toBe(false)
    expect(done.error.in).toBe("library")
    expect(done.error.message).toContain("cannot be called from a library")
  })

  test("a resume that names a different build is refused by name", async () => {
    const h = harness()
    const end = await start(h, "build", "const a = await crtalo.ask({question: 'q'}); return a")
    const snapshot = JSON.parse(unb64(end.state))
    snapshot.header.build = "0".repeat(64)
    const done = await resume(h, "build-b", { ...end, state: b64(JSON.stringify(snapshot)) }, 1)
    expect(done.type).toBe("done")
    expect(done.ok).toBe(false)
    expect(done.error.kind).toBe("SnapshotError")
  })

  test("a resume that carries code is refused as a bad line", async () => {
    const h = harness()
    const end = await start(h, "code", "const a = await crtalo.ask({question: 'q'}); return a")
    h.feed(JSON.stringify({ type: "run", run: "code-b", key: "drawing", code: "return 2", resume: { state: end.state, key: end.call, answer: 1 } }))
    await h.engine.serve()
    const done = endOf(h, "code-b")
    expect(done.type).toBe("done")
    expect(done.ok).toBe(false)
    expect(done.error.kind).toBe("BadRequest")
  })

  test("the time limit is summed across resumes, and waiting between them is free", async () => {
    // Each segment spends 150 ms of run time (a busy wait on the clock); the limit is 250 ms, so the second
    // segment cannot finish even though each one alone would fit. A pause in between costs nothing.
    const busy = "{ const t = Date.now(); while (Date.now() - t < 150) {} }"
    const h = harness()
    const end = await start(h, "budget", `${busy}; const a = await crtalo.ask({question: 'q'}); ${busy}; return a`, { timeout_ms: 250 })
    expect(end.type).toBe("suspended")
    await new Promise((resolve) => setTimeout(resolve, 300))
    const done = await resume(h, "budget-b", end, "ok", 250)
    expect(done.type).toBe("done")
    expect(done.ok).toBe(false)
    expect(done.error.kind).toBe("TimeoutExceeded")
  })

  test("the saved state records the active time spent so far", async () => {
    const busy = "{ const t = Date.now(); while (Date.now() - t < 60) {} }"
    const h = harness()
    const first = await start(h, "active", `${busy}; await crtalo.ask({question: 'q'}); ${busy}; await crtalo.ask({question: 'r'}); return 1`, { timeout_ms: 5000 })
    const firstMs = JSON.parse(unb64(first.state)).header.budget.activeMs
    const second = await resume(h, "active-b", first, null, 5000)
    expect(second.type).toBe("suspended")
    const secondMs = JSON.parse(unb64(second.state)).header.budget.activeMs
    expect(secondMs).toBeGreaterThan(firstMs)
  })

  test("a run with no ask is unchanged: no suspended line, the same done line", async () => {
    const h = harness()
    await run(h, { run: "plain", code: "return 2 + 2" })
    expect(h.out.some((m) => m.type === "suspended" || m.type === "ask")).toBe(false)
    expect(endOf(h, "plain")).toMatchObject({ type: "done", ok: true, value: 4 })
  })

  test("a snapshot over max_snapshot_bytes fails the run instead of waiting forever", async () => {
    const h = harness()
    await run(h, { run: "big", code: "const pad = 'x'.repeat(20000); const a = await crtalo.ask({question: 'q'}); return pad.length + a", max_snapshot_bytes: 100 })
    const end = endOf(h, "big")
    expect(end.type).toBe("done")
    expect(end.ok).toBe(false)
    expect(h.out.some((m) => m.type === "suspended")).toBe(false)
  })
})
