import { describe, expect, test } from "bun:test"
import { callsOf, harness, run, runLine, type Harness } from "./harness"

describe("runs", () => {
  test("programs cannot reach the host runtime, files, network or dynamic code", async () => {
    const h = harness()
    const globals = await run(h, { code: "return [typeof process, typeof fetch, typeof setTimeout, typeof Bun, typeof Deno, typeof globalThis]" })
    expect(globals.value).toEqual(["undefined", "undefined", "undefined", "undefined", "undefined", "undefined"])
    for (const code of [
      "return require('node:fs')",
      "return import('node:fs')",
      "return ({}).constructor.constructor('return process')()",
      "return canvas.shapes.constructor('return process')()",
    ]) {
      const denied = await run(h, { code })
      expect(denied.ok).toBe(false)
    }
  })
  test("three canvas.shapes calls are three call messages, numbered in the run, and the program gets the last answer", async () => {
    let n = 0
    const h = harness(() => ({ ok: true, value: { n: ++n } }))
    const done = await run(h, {
      code: "canvas.shapes({ id: 'x', revision: 1, shapes: [1] }); canvas.shapes({ shapes: [2] }); return canvas.shapes({ shapes: [3] }).n",
    })
    expect(done.ok).toBe(true)
    expect(done.value).toBe(3)
    const calls = callsOf(h)
    expect(calls.map((c) => c.call)).toEqual([1, 2, 3])
    expect(calls.every((c) => c.run === done.run)).toBe(true)
    expect(calls.map((c) => c.tool)).toEqual(["shapes", "shapes", "shapes"])
    expect(calls[0].args).toEqual({ shapes: [1] })
    expect(calls[2].args).toEqual({ shapes: [3] })
  })

  test("a refused call throws a catchable Error with the reply's exact message", async () => {
    const h = harness(() => ({ ok: false, error: "revise: No element zz" }))
    const done = await run(h, { code: "try { canvas.revise({ delete: ['zz'] }) } catch (e) { return [e.name, e.message] }" })
    expect(done.ok).toBe(true)
    expect(done.value).toEqual(["Error", "revise: No element zz"])
  })

  test("an uncaught refused call ends the run with ok false and the line it failed on", async () => {
    const h = harness(() => ({ ok: false, error: "revise: No element zz" }))
    const done = await run(h, { code: "const a = 1\nconst b = 2\ncanvas.revise({})" })
    expect(done.ok).toBe(false)
    expect(done.error.kind).toBe("ExecutionFailure")
    expect(done.error.message).toContain("revise: No element zz")
    expect(done.error.location.line).toBe(3)
  })

  test("a program's calls see each answer before the next call, and each reply comes back to the program that made the call", async () => {
    const h = harness((tool, args) => ({ ok: true, value: { tool, echo: args } }))
    const done = await run(h, { code: "const a = canvas.ids(); const b = canvas.element('q'); return [a.tool, b.echo.id]" })
    expect(done.value).toEqual(["ids", "q"])
  })

  test("the shorthands call get_state, element and ids", async () => {
    const h = harness()
    const done = await run(h, { code: "canvas.state(); canvas.element('a'); return canvas.ids()" })
    expect(done.ok).toBe(true)
    expect(callsOf(h).map((c) => [c.tool, c.args])).toEqual([
      ["get_state", {}],
      ["element", { id: "a" }],
      ["ids", {}],
    ])
    expect(done.value).toEqual({ tool: "ids", args: {} })
  })

  test("the bundled fallback binds canvas.inspect, stripped of id and revision", async () => {
    const h = harness()
    const done = await run(h, {
      code: "return [typeof canvas.inspect, canvas.inspect({ id: 'x', revision: 9, codes: ['text_clipped'] })]",
    })
    expect(done.ok).toBe(true)
    expect(done.value[0]).toBe("function")
    expect(done.value[1]).toEqual({ tool: "inspect", args: { codes: ["text_clipped"] } })
    expect(callsOf(h).map((c) => c.tool)).toEqual(["inspect"])
  })

  test("a tools list sent with a run can bind canvas.inspect too", async () => {
    const h = harness()
    const done = await run(h, {
      code: "return typeof canvas.inspect",
      tools: ["inspect"],
      script_api: 2,
    })
    expect(done.ok).toBe(true)
    expect(done.value).toBe("function")
  })

  test("the tools list Crtalo sends with a run replaces the bundled fallback", async () => {
    const h = harness()
    const done = await run(h, {
      code: "return [typeof canvas.shapes, typeof canvas.draw, typeof canvas.erase]",
      tools: ["shapes", "erase"],
      script_api: 2,
    })
    expect(done.ok).toBe(true)
    expect(done.value).toEqual(["function", "undefined", "function"])
    const bad = await run(h, { code: "return 1", tools: ["shapes", 3] as unknown as string[] })
    expect(bad.ok).toBe(false)
  })

  test("canvas.query carries its filters, and no argument is an empty filter", async () => {
    const h = harness()
    const done = await run(h, {
      code: "canvas.query({ kind: 'rect', labelPrefix: 'Pending', projection: 'ids' }); return canvas.query()",
    })
    expect(done.ok).toBe(true)
    expect(callsOf(h).map((c) => [c.tool, c.args])).toEqual([
      ["query", { kind: "rect", labelPrefix: "Pending", projection: "ids" }],
      ["query", {}],
    ])
  })

  test("console.log lines are logs, and an empty program answers null", async () => {
    const h = harness()
    const done = await run(h, { code: "console.log('a', 1); return 2" })
    expect(done.logs).toEqual(["a 1"])
    expect(done.value).toBe(2)
    const empty = await run(h, { code: "   " })
    expect(empty.ok).toBe(true)
    expect(empty.value).toBeNull()
    expect(typeof empty.session).toBe("string")
  })

  test("a syntax error fails the run as ParseError", async () => {
    const done = await run(harness(), { code: "let x = ;" })
    expect(done.ok).toBe(false)
    expect(done.error.kind).toBe("ParseError")
  })

  test("a runaway program times out as TimeoutExceeded, and the next run still works", async () => {
    const h = harness()
    const slow = await run(h, { code: "while (true) {}", timeout_ms: 300 })
    expect(slow.ok).toBe(false)
    expect(slow.error.kind).toBe("TimeoutExceeded")
    const next = await run(h, { code: "return 1 + 1", timeout_ms: 300 })
    expect(next.ok).toBe(true)
    expect(next.value).toBe(2)
  })

  test("a malformed line is ignored; a run with a bad field is answered BadRequest", async () => {
    const h = harness()
    await h.engine.handle("{nope")
    expect(h.out.length).toBe(0)
    expect(h.logs.some((l) => l.includes("ignored"))).toBe(true)
    h.feed(JSON.stringify({ type: "run", run: "bad1", code: "return 1" }))
    await h.engine.serve()
    expect(h.out.find((m) => m.run === "bad1")).toMatchObject({ type: "done", ok: false, error: { kind: "BadRequest" } })
    const ok = await run(h, { code: "return 5" })
    expect(ok.value).toBe(5)
  })

  test("a run that arrives during a call waits until the run in progress has finished", async () => {
    let feed: (line: string) => void = () => {}
    const h: Harness = harness((tool) => {
      if (tool === "ids") feed(runLine("b", { code: "return 2" }))
      return { ok: true, value: null }
    })
    feed = h.feed
    h.feed(runLine("a", { code: "canvas.ids(); return 1" }))
    await h.engine.serve()
    const finished = h.out.filter((m) => m.type === "done").map((m) => [m.run, m.value])
    expect(finished).toEqual([
      ["a", 1],
      ["b", 2],
    ])
  })
})

describe("sessions", () => {
  test("declarations from one run are there in the next, from the saved bytes", async () => {
    const h = harness()
    const one = await run(h, { code: "function box() { return 'box' }\nlet n = 1" })
    expect(one.ok).toBe(true)
    const two = await run(h, { code: "return [box(), n]", session: one.session })
    expect(two.ok).toBe(true)
    expect(two.value).toEqual(["box", 1])
  })

  test("a saved session keeps its declarations when the registry adds inspect", async () => {
    const h = harness()
    const before = await run(h, {
      code: "let n = 7; function twice(x) { return x * 2 }",
      tools: ["shapes"],
    })
    expect(before.ok).toBe(true)
    const after = await run(h, {
      code: "return [n, twice(n), typeof canvas.inspect, canvas.inspect({limit: 1}).tool]",
      session: before.session,
      tools: ["shapes", "inspect"],
    })
    expect(after.ok).toBe(true)
    expect(after.value).toEqual([7, 14, "function", "inspect"])
  })

  test("a failed run leaves the session as the last good run saved it", async () => {
    const h = harness()
    const one = await run(h, { code: "function box() { return 'box' }\nlet n = 1" })
    const failing = await run(h, { code: "n = 99; throw new Error('x')", session: one.session })
    expect(failing.ok).toBe(false)
    const after = await run(h, { code: "return n", session: one.session })
    expect(after.value).toBe(1)
  })

  test("with keep, a failed run sends the session as it stopped, and the next run goes on from there", async () => {
    const h = harness()
    const one = await run(h, { code: "let n = 1" })
    const failing = await run(h, {
      code: "function wall() { return 'wall' }\nn = 2\nmemory.set('done', 'wall')\nthrow new Error('half way')",
      session: one.session,
      keep: true,
    })
    expect(failing.ok).toBe(false)
    expect(typeof failing.session).toBe("string")
    expect(failing.memory).toEqual({ done: "wall" })
    const after = await run(h, { code: "return [n, wall()]", session: failing.session })
    expect(after.value).toEqual([2, "wall"])
  })

  test("a run that continues the live session sees its changes", async () => {
    const h = harness()
    const one = await run(h, { code: "let n = 1" })
    const two = await run(h, { code: "n = 2", session: one.session })
    const three = await run(h, { code: "return n", session: two.session })
    expect(three.value).toBe(2)
  })

  test("a fresh engine restores the session from its bytes", async () => {
    const first = harness()
    const one = await run(first, { code: "function box() { return 'box' }\nlet n = 1" })
    const second = harness()
    const two = await run(second, { code: "return [box(), n]", session: one.session })
    expect(two.value).toEqual(["box", 1])
  })

  test("reset drops the bindings", async () => {
    const h = harness()
    const one = await run(h, { code: "let n = 1" })
    const two = await run(h, { code: "return typeof n", session: one.session, reset: true })
    expect(two.value).toBe("undefined")
  })

  test("a library runs first, its functions stay for later runs, and a failure says in library", async () => {
    const h = harness()
    const lib = "function dbl(x) { return x * 2 }\nconst k = 3"
    const one = await run(h, { code: "return dbl(k)", library: lib })
    expect(one.value).toBe(6)
    const two = await run(h, { code: "return dbl(1) + k", session: one.session })
    expect(two.value).toBe(5)
    const broken = await run(h, { code: "return 1", library: "const x = 1;\nmissing();" })
    expect(broken.ok).toBe(false)
    expect(broken.error.in).toBe("library")
    expect(broken.error.location.line).toBe(2)
    expect(broken.error.message).toContain("<library>:2")
  })
})

describe("session budget", () => {
  test("a save over max_session_bytes fails SessionTooLarge with no session or memory", async () => {
    const h = harness()
    const done = await run(h, {
      code: "const big = 'x'.repeat(4096); memory.set('a', 1); return 1",
      max_session_bytes: 16,
    })
    expect(done.ok).toBe(false)
    expect(done.error.kind).toBe("SessionTooLarge")
    expect(done.session).toBeUndefined()
    expect(done.memory).toBeUndefined()
  })

  test("a kept failure over the session cap keeps nothing", async () => {
    const h = harness()
    const done = await run(h, {
      code: "throw new Error('boom')",
      keep: true,
      max_session_bytes: 16,
    })
    expect(done.ok).toBe(false)
    expect(done.error.message).toContain("boom")
    expect(done.session).toBeUndefined()
  })
})

describe("canvas tool arguments", () => {
  test("canvas.components is offered and travels as the components tool, id and revision stripped", async () => {
    const h = harness()
    const done = await run(h, {
      code: "const made = canvas.components({ id: 'drawing', revision: 3, op: 'create', name: 'Button', ids: ['bg'] }); return [typeof canvas.components, made.tool]",
    })
    expect(done.ok).toBe(true)
    expect(done.value).toEqual(["function", "components"])
    const calls = callsOf(h)
    expect(calls.map((c) => c.tool)).toEqual(["components"])
    expect(calls[0].args).toEqual({ op: "create", name: "Button", ids: ["bg"] })
  })

  test("undefined is an empty object, and a value that is not an object goes through as it is", async () => {
    const h = harness()
    await run(h, { code: "canvas.tidy(); canvas.tidy([1])" })
    const calls = callsOf(h)
    expect(calls[0].args).toEqual({})
    expect(calls[1].args).toEqual([1])
  })

  test("the validation toolkit's positional helpers and checklist travel as the objects the Rust engine reads", async () => {
    const h = harness()
    const done = await run(h, {
      code: "canvas.validate('shapes', { shapes: [1] }); canvas.validate('shapes'); canvas.applyFixes([{ code: 'x' }], { codes: ['x'] }); canvas.applyFixes([]); canvas.spec.set({ checks: [] }); canvas.spec.get(); canvas.spec.check(); return 1",
    })
    expect(done.ok).toBe(true)
    const calls = callsOf(h)
    expect(calls.map((c) => c.tool)).toEqual(["validate", "validate", "applyFixes", "applyFixes", "spec.set", "spec.get", "spec.check"])
    expect(calls[0].args).toEqual({ tool: "shapes", args: { shapes: [1] } })
    expect(calls[1].args).toEqual({ tool: "shapes", args: {} })
    expect(calls[2].args).toEqual({ findings: [{ code: "x" }], options: { codes: ["x"] } })
    expect(calls[3].args).toEqual({ findings: [], options: {} })
    expect(calls[4].args).toEqual({ spec: { checks: [] } })
    expect(calls[5].args).toEqual({})
  })

  test("the flat toolkit functions are bound like tools, and restore takes its savepoint id as it is", async () => {
    const h = harness((tool) => ({ ok: true, value: tool === "savepoint" ? "sp1-1" : null }))
    const done = await run(h, { code: "const sp = canvas.savepoint(); canvas.restore(sp); return typeof canvas.handoff" })
    expect(done.ok).toBe(true)
    expect(done.value).toBe("function")
    const calls = callsOf(h)
    expect(calls.map((c) => c.tool)).toEqual(["savepoint", "restore"])
    expect(calls[1].args).toEqual("sp1-1")
  })
})

describe("checks", () => {
  // One check line, served; returns the checked answers it produced.
  async function check(h: Harness, code: string, id = "k1"): Promise<any[]> {
    h.feed(JSON.stringify({ type: "check", check: id, code }))
    await h.engine.serve()
    return h.out.filter((m) => m.type === "checked")
  }

  test("a program that parses is answered ok with its id, and nothing runs", async () => {
    const h = harness()
    const answers = await check(h, "canvas.shapes({ shapes: [] }); throw new Error('ran')")
    expect(answers).toEqual([{ type: "checked", check: "k1", ok: true }])
    expect(callsOf(h)).toEqual([])
    expect(h.out.some((m) => m.type === "done")).toBe(false)
  })

  test("a top-level return parses, as it does in a run", async () => {
    const answers = await check(harness(), "return canvas.ids()")
    expect(answers).toEqual([{ type: "checked", check: "k1", ok: true }])
  })

  test("a syntax error is answered with the diagnostic a run of the same text fails with", async () => {
    const checked = harness()
    const [answer] = await check(checked, "const = ;")
    expect(answer.ok).toBe(false)
    const ran = await run(harness(), { code: "const = ;" })
    expect(ran.ok).toBe(false)
    expect(answer.error).toEqual(ran.error)
  })

  test("a check keeps no session: a name it declares is not there for the next run", async () => {
    const h = harness()
    await check(h, "const kept = 5; return kept")
    const done = await run(h, { code: "return typeof kept" })
    expect(done.value).toBe("undefined")
  })

  test("a check with no code text or no id is a bad line, and answers nothing", async () => {
    const h = harness()
    h.feed(JSON.stringify({ type: "check", check: "k2", code: 7 }))
    h.feed(JSON.stringify({ type: "check", code: "return 1" }))
    await h.engine.serve()
    expect(h.out.filter((m) => m.type === "checked")).toEqual([])
    expect(h.logs.join("\n")).toContain("check needs")
  })
})
