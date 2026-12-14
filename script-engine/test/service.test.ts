import { describe, expect, test } from "bun:test"
import { callsOf, harness, run } from "./harness"

// Service functions (crtalo.<name>) and the two run scopes: a drawing run has canvas, and a service run
// has crtalo and layout only (docs/next/script-workspaces.md section 2.2).
describe("the crtalo namespace", () => {
  test("a drawing run binds crtalo beside canvas, and a service call is one service message with its name and arguments", async () => {
    const h = harness()
    const done = await run(h, { code: "return crtalo.list({ query: 'fox', limit: 3 })", scope: "drawing" })
    expect(done.ok).toBe(true)
    expect(callsOf(h).map((c) => [c.tool, c.args])).toEqual([["service", { name: "list", args: { query: "fox", limit: 3 } }]])
    expect(done.value).toEqual({ tool: "service", args: { name: "list", args: { query: "fox", limit: 3 } } })
  })

  test("dotted names nest: crtalo.preview.apply and crtalo.preview.discard are one call each", async () => {
    const h = harness()
    const done = await run(h, {
      code: "crtalo.preview.apply({ id: 'd1', preview_token: 't1' }); return crtalo.preview.discard({ id: 'd1', preview_token: 't2' })",
    })
    expect(done.ok).toBe(true)
    expect(callsOf(h).map((c) => c.args.name)).toEqual(["preview.apply", "preview.discard"])
    expect(callsOf(h)[1].args.args).toEqual({ id: "d1", preview_token: "t2" })
  })

  test("a service run has crtalo and layout, and no canvas and no memory", async () => {
    const h = harness()
    const done = await run(h, {
      code: "return [typeof crtalo.open, typeof crtalo.preview.apply, typeof layout.row, typeof canvas, typeof memory]",
      scope: "service",
    })
    expect(done.ok).toBe(true)
    expect(done.value).toEqual(["function", "function", "function", "undefined", "undefined"])
  })

  test("a service run that names canvas fails as an unknown name, and nothing reaches the drawing", async () => {
    const h = harness()
    const done = await run(h, { code: "canvas.shapes({ shapes: [] })", scope: "service" })
    expect(done.ok).toBe(false)
    expect(done.error.message).toContain("canvas")
    expect(callsOf(h)).toEqual([])
  })

  test("a service run answers its service call with the same message as a drawing run", async () => {
    const h = harness((tool, args) => ({ ok: true, value: { tool, args } }))
    const done = await run(h, { code: "return crtalo.job({ job_id: 'j' })", scope: "service" })
    expect(done.value).toEqual({ tool: "service", args: { name: "job", args: { job_id: "j" } } })
  })

  test("a sent services list replaces the bundled one, and an undefined argument is an empty object", async () => {
    const h = harness()
    const done = await run(h, {
      code: "return [typeof crtalo.skill, typeof crtalo.open, crtalo.skill()]",
      services: ["skill", "open"],
    })
    expect(done.ok).toBe(true)
    expect(done.value[0]).toBe("function")
    expect(done.value[2]).toEqual({ tool: "service", args: { name: "skill", args: {} } })
    const bad = await run(h, { code: "return 1", services: ["skill", 3] as unknown as string[] })
    expect(bad.ok).toBe(false)
  })

  test("the bundled fallback has every service function, and a bad scope is refused before anything runs", async () => {
    const h = harness()
    const done = await run(h, { code: "return [typeof crtalo.stamp_add, typeof crtalo.skill, typeof crtalo.preview.discard]" })
    expect(done.value).toEqual(["function", "function", "function"])
    const bad = await run(h, { code: "return 1", scope: "everything" as unknown as "drawing" })
    expect(bad.ok).toBe(false)
    expect(bad.error.kind).toBe("BadRequest")
  })
})
