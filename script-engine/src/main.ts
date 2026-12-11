// The entry point: the script engine as a child process of Crtalo. JSON lines on stdin and stdout, diagnostics on
// stderr. Stdin and stdout are read and written synchronously: a canvas call waits for its reply line in the middle
// of a program, and the program must not need await.
import { readSync, writeSync } from "node:fs"
import { Buffer } from "node:buffer"
import { StringDecoder } from "node:string_decoder"
import { serve } from "./loop"

const log = (text: string): void => {
  process.stderr.write("crtalo-script-engine: " + text + "\n")
}

process.on("uncaughtException", (error) => log("uncaught: " + String(error?.stack ?? error)))
process.on("unhandledRejection", (reason) => log("unhandled: " + String(reason)))

const sleep = (ms: number): void => {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms)
}

const decoder = new StringDecoder("utf8")
const chunk = Buffer.alloc(64 * 1024)
let buffered = ""
let ended = false

function read(): string | null {
  for (;;) {
    const at = buffered.indexOf("\n")
    if (at >= 0) {
      const line = buffered.slice(0, at)
      buffered = buffered.slice(at + 1)
      return line
    }
    if (ended) {
      if (buffered.length === 0) return null
      const rest = buffered
      buffered = ""
      return rest
    }
    let count = 0
    try {
      count = readSync(0, chunk, 0, chunk.length, null)
    } catch (error) {
      const code = (error as { code?: string }).code
      if (code === "EAGAIN") {
        sleep(5)
        continue
      }
      log("stdin: " + String(error))
    }
    if (count === 0) {
      ended = true
      buffered += decoder.end()
    } else {
      buffered += decoder.write(chunk.subarray(0, count))
    }
  }
}

function write(line: string): void {
  const bytes = Buffer.from(line + "\n", "utf8")
  let offset = 0
  while (offset < bytes.length) {
    try {
      offset += writeSync(1, bytes, offset, bytes.length - offset)
    } catch (error) {
      if ((error as { code?: string }).code !== "EAGAIN") throw error
      sleep(2)
    }
  }
}

await serve({ read, write }, log)
