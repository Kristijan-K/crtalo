import { describe, expect, test } from "bun:test"
import { harness, run } from "./harness"

describe("memory", () => {
  test("get, set, delete and all change the run's memory, and the done message carries it", async () => {
    const h = harness()
    const done = await run(h, {
      code: "const before = memory.get('a'); memory.set('a', before + 1); memory.delete('gone'); return [before, memory.get('missing'), memory.all()]",
      memory: { a: 1, gone: true },
    })
    expect(done.ok).toBe(true)
    expect(done.value).toEqual([1, null, { a: 2 }])
    expect(done.memory).toEqual({ a: 2 })
  })

  test("a value past 256 KiB throws a RangeError and changes nothing", async () => {
    const h = harness()
    const done = await run(h, {
      code: "try { memory.set('big', 'x'.repeat(262144)) } catch (e) { return [e.name, e.message, memory.get('big')] }",
    })
    expect(done.value).toEqual(["RangeError", "memory may hold at most 262144 bytes of JSON", null])
    expect(done.memory).toEqual({})
  })

  test("a failed run keeps no memory", async () => {
    const h = harness()
    const done = await run(h, { code: "memory.set('a', 2); throw new Error('x')", memory: { a: 1 } })
    expect(done.ok).toBe(false)
    expect(done.memory).toBeUndefined()
  })

  test("bad keys and values are TypeErrors with the Rust engine's messages", async () => {
    const h = harness()
    const done = await run(h, {
      code: "const out = []; try { memory.get(1) } catch (e) { out.push([e.name, e.message]) } try { memory.set('k') } catch (e) { out.push([e.name, e.message]) } return out",
    })
    expect(done.value).toEqual([
      ["TypeError", "memory: give a key as a string"],
      ["TypeError", "memory.set: give a JSON value"],
    ])
  })
})
