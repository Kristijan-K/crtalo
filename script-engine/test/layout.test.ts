import { describe, expect, test } from "bun:test"
import { center, column, forwardedLayout, grid, row } from "../src/layout"
import { callsOf, harness, run } from "./harness"

const err = (fn: () => unknown): string => {
  try {
    fn()
  } catch (e) {
    return (e as Error).message
  }
  return "no error"
}

describe("layout values (as the Rust engine's tests)", () => {
  test("grid and center compute slots", () => {
    const slots = grid({ count: 5, cols: 2, at: [10, 20], size: [100, 50], gap: [10, 5] })
    expect(slots.length).toBe(5)
    expect(slots[0]).toEqual({ at: [10, 20], box: [100, 50] })
    expect(slots[1].at).toEqual([120, 20])
    expect(slots[2].at).toEqual([10, 75])
    expect(slots[4].at).toEqual([10, 130])
    expect(center({ box: [40, 20], in: [0, 0, 200, 100] })).toEqual({ at: [80, 40], box: [40, 20] })
  })

  test("row and column use the gap on their own axis", () => {
    expect(row({ count: 2, size: [10, 4], gap: 3 })[1].at).toEqual([13, 0])
    expect(column({ count: 2, at: [1, 1], size: [10, 4], gap: 3 })[1].at).toEqual([1, 8])
  })

  test("the default origin is [0, 0] and a missing gap is 0", () => {
    expect(row({ count: 2, size: [10, 4] })).toEqual([
      { at: [0, 0], box: [10, 4] },
      { at: [10, 0], box: [10, 4] },
    ])
  })
})

describe("layout errors (as the Rust engine's messages)", () => {
  test("each refused argument names itself", () => {
    expect(err(() => row({ count: 0, size: [1, 1] }))).toBe("count must be a whole number from 1 to 1000")
    expect(err(() => row({ count: "2", size: [1, 1] }))).toBe("count must be a number")
    expect(err(() => row({ count: 2 }))).toBe("size is required")
    expect(err(() => row({ count: 2, size: [-1, 1] }))).toBe("size must not be negative")
    expect(err(() => row({ count: 2, size: [1] }))).toBe("size must be [a, b]")
    expect(err(() => row({ count: 2, size: [1, 1], at: [1] }))).toBe("at must be [a, b]")
    expect(err(() => row({ count: 2, size: [1, 1], gap: [1] }))).toBe("gap must be [a, b]")
    expect(err(() => row({ count: 2, size: [1, 1], gap: "x" }))).toBe("gap must be a number")
    expect(err(() => grid({ count: 2, size: [1, 1] }))).toBe("cols must be a number")
    expect(err(() => grid({ count: 2, cols: 1.5, size: [1, 1] }))).toBe("cols must be a whole number from 1 to 1000")
    expect(err(() => center({ box: [1, 1], in: [0, 0, 1] }))).toBe("in must be [x, y, w, h]")
    expect(err(() => center({ in: [0, 0, 1, 1] }))).toBe("box is required")
  })

  test("from a program, a layout error is a TypeError with the layout name in front", async () => {
    const h = harness()
    const done = await run(h, {
      code: "try { layout.row({ count: 0, size: [1, 1] }) } catch (e) { return [e.name, e.message] }",
    })
    expect(done.value).toEqual(["TypeError", "layout.row: count must be a whole number from 1 to 1000"])
  })
})

describe("forwarded layout helpers (computed in Rust, as in the Rust engine)", () => {
  test("the forwarded names are the Rust NAMES list", () => {
    expect([...forwardedLayout]).toEqual([
      "stack",
      "wrap",
      "flow",
      "tree",
      "graph",
      "radial",
      "fit",
      "distribute",
      "measureText",
      "avoidCollisions",
      "routeOrthogonal",
    ])
  })

  test("object and positional calls travel as one layout call each, with their arguments", async () => {
    const h = harness((tool, args) => ({ ok: true, value: { tool, echo: args } }))
    const done = await run(h, {
      code: "const a = layout.graph({ nodes: ['a', 'b'], edges: [['a', 'b']] }); const b = layout.avoidCollisions([[0, 0, 10, 10]], [], 4); const m = layout.measureText('hi', { size: 20 }); return [a.echo.name, b.echo.name, b.echo.args[2], m.echo.args]",
    })
    expect(done.ok).toBe(true)
    expect(done.value).toEqual(["graph", "avoidCollisions", 4, ["hi", { size: 20 }]])
    expect(callsOf(h).map((c) => [c.tool, c.args])).toEqual([
      ["layout", { name: "graph", args: [{ nodes: ["a", "b"], edges: [["a", "b"]] }] }],
      ["layout", { name: "avoidCollisions", args: [[[0, 0, 10, 10]], [], 4] }],
      ["layout", { name: "measureText", args: ["hi", { size: 20 }] }],
    ])
  })

  test("a refused forwarded helper is the same TypeError the Rust engine throws", async () => {
    const h = harness(() => ({ ok: false, error: "layout.graph: nodes is required" }))
    const done = await run(h, {
      code: "try { layout.graph({}) } catch (e) { return [e.name, e.message] }",
    })
    expect(done.value).toEqual(["TypeError", "layout.graph: nodes is required"])
  })

  test("canvas.auto_layout is offered and travels as the auto_layout tool", async () => {
    const h = harness()
    const done = await run(h, {
      code: "canvas.auto_layout({ kind: 'graph', preview: true }); return typeof canvas.auto_layout",
    })
    expect(done.value).toBe("function")
    expect(callsOf(h).map((c) => [c.tool, c.args])).toEqual([
      ["auto_layout", { kind: "graph", preview: true }],
    ])
  })
})
