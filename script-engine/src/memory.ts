// "memory": get, set, delete and all over a JSON object the drawing keeps between runs (docs/next/script-ts-engine.md
// section 4; the rules are those of memory_object in src/canvas_api/script.rs). The object is the run's own copy.
import { Host } from "psychoscript"
import type { Json } from "./protocol"

export type MemoryMap = Map<string, Json>

// The most bytes memory may hold, as JSON (256 KiB).
export const MAX_MEMORY_BYTES = 256 * 1024

// Whether a value is plain JSON data: no undefined, functions or non-finite numbers.
export function isJson(value: unknown): value is Json {
  if (value === null || typeof value === "string" || typeof value === "boolean") return true
  if (typeof value === "number") return Number.isFinite(value)
  if (Array.isArray(value)) return value.every(isJson)
  if (typeof value === "object") return Object.values(value).every(isJson)
  return false
}

// The bytes the whole memory takes as JSON.
export function memorySize(map: MemoryMap): number {
  return new TextEncoder().encode(JSON.stringify(Object.fromEntries(map))).length
}

function keyOf(args: ReadonlyArray<unknown>): string {
  const key = args[0]
  if (typeof key !== "string") throw new TypeError("memory: give a key as a string")
  return key
}

// The "memory" global. current() is the run's memory; it is called on each use.
export function memoryGlobal(current: () => MemoryMap): { [name: string]: unknown } {
  return {
    get: Host.fn((args) => {
      const value = current().get(keyOf(args))
      return value === undefined ? null : value
    }),
    set: Host.fn((args) => {
      const key = keyOf(args)
      const value = args[1]
      if (value === undefined || !isJson(value)) throw new TypeError("memory.set: give a JSON value")
      const map = current()
      const had = map.has(key)
      const old = map.get(key)
      map.set(key, value)
      if (memorySize(map) > MAX_MEMORY_BYTES) {
        if (had && old !== undefined) map.set(key, old)
        else map.delete(key)
        throw new RangeError("memory may hold at most " + MAX_MEMORY_BYTES + " bytes of JSON")
      }
      return value
    }),
    delete: Host.fn((args) => current().delete(keyOf(args))),
    all: Host.fn(() => Object.fromEntries(current())),
  }
}
