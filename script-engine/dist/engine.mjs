// Placeholder until script-engine is built (bun run build). Answers every run with a failure.
import { createInterface } from "node:readline"
process.stdout.write(JSON.stringify({ type: "ready", engine: "psychoscript-ts", version: "placeholder" }) + "\n")
createInterface({ input: process.stdin }).on("line", (line) => {
  let m
  try { m = JSON.parse(line) } catch { return }
  if (m.type === "run") process.stdout.write(JSON.stringify({ type: "done", run: m.run, ok: false, error: { kind: "Internal", message: "the script engine is a placeholder" }, logs: [] }) + "\n")
})
