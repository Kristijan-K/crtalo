import { describe, expect, test } from "bun:test"
import { serve } from "../src/loop"
import { runLine } from "./harness"

describe("the stdio loop", () => {
  test("writes ready first, answers calls from the input, ignores bad lines, and ends at the end of input", async () => {
    const inbox: string[] = ["not json", runLine("s1", { code: "return canvas.ids()" })]
    const written: any[] = []
    const logs: string[] = []
    await serve(
      {
        read: () => (inbox.length > 0 ? (inbox.shift() as string) : null),
        write: (line) => {
          const message = JSON.parse(line)
          written.push(message)
          if (message.type === "call") {
            inbox.push(JSON.stringify({ type: "reply", run: message.run, call: message.call, ok: true, value: { echoed: message.tool } }))
          }
        },
      },
      (text) => logs.push(text),
    )
    expect(written[0]).toEqual({ type: "ready", engine: "psychoscript-ts", version: "0.17.1", api: 2 })
    expect(written.find((m) => m.type === "call").tool).toBe("ids")
    expect(written.find((m) => m.type === "done")).toMatchObject({ ok: true, value: { echoed: "ids" } })
    expect(logs.some((l) => l.includes("ignored"))).toBe(true)
  })

  test("a numeric run id, as Crtalo sends it, is answered and echoed as a number", async () => {
    const line = JSON.parse(runLine("x", { code: "return canvas.ids().length" }))
    line.run = 7
    const inbox: string[] = [JSON.stringify(line)]
    const written: any[] = []
    await serve(
      {
        read: () => (inbox.length > 0 ? (inbox.shift() as string) : null),
        write: (text) => {
          const message = JSON.parse(text)
          written.push(message)
          if (message.type === "call") {
            inbox.push(JSON.stringify({ type: "reply", run: 7, call: message.call, ok: true, value: ["a", "b"] }))
          }
        },
      },
      () => {},
    )
    expect(written.find((m) => m.type === "call").run).toBe(7)
    expect(written.find((m) => m.type === "done")).toMatchObject({ run: 7, ok: true, value: 2 })
  })
})
