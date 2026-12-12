// The layout helpers: pure arithmetic, the same arguments, results and messages as the Rust engine's
// row, column, grid and center (src/canvas_api/script.rs). Errors are plain Errors; engine.ts adds the
// "layout.<name>: " prefix and throws them as TypeError, as the Rust engine does.

type Input = unknown
export type Slot = { at: [number, number]; box: [number, number] }

function isRecord(value: unknown): value is { [key: string]: unknown } {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

const field = (input: Input, key: string): unknown => (isRecord(input) ? input[key] : undefined)
const absent = (value: unknown): boolean => value === undefined || value === null

function numberOf(value: unknown, what: string): number {
  if (typeof value === "number" && Number.isFinite(value)) return value
  throw new Error(what + " must be a number")
}

// A pair [a, b] under key; the fallback when it is absent, an error when it is absent and there is none.
function pairOf(input: Input, key: string, fallback?: [number, number]): [number, number] {
  const value = field(input, key)
  if (absent(value)) {
    if (fallback !== undefined) return fallback
    throw new Error(key + " is required")
  }
  if (Array.isArray(value) && value.length === 2) return [numberOf(value[0], key), numberOf(value[1], key)]
  throw new Error(key + " must be [a, b]")
}

function sizeOf(input: Input): [number, number] {
  const [w, h] = pairOf(input, "size")
  if (w < 0 || h < 0) throw new Error("size must not be negative")
  return [w, h]
}

// A number for both directions, or [gx, gy]. Missing is 0.
function gapOf(input: Input): [number, number] {
  const value = field(input, "gap")
  if (absent(value)) return [0, 0]
  if (Array.isArray(value)) return pairOf(input, "gap")
  const g = numberOf(value, "gap")
  return [g, g]
}

function countOf(input: Input): number {
  const n = numberOf(field(input, "count"), "count")
  if (!Number.isInteger(n) || n < 1 || n > 1000) throw new Error("count must be a whole number from 1 to 1000")
  return n
}

function originOf(input: Input): [number, number] {
  return pairOf(input, "at", [0, 0])
}

function slot(x: number, y: number, w: number, h: number): Slot {
  return { at: [x, y], box: [w, h] }
}

const range = (n: number): number[] => Array.from({ length: n }, (_, i) => i)

// Left to right, the gap between them horizontal.
export function row(input: Input): Slot[] {
  const n = countOf(input)
  const [x, y] = originOf(input)
  const [w, h] = sizeOf(input)
  const [gx] = gapOf(input)
  return range(n).map((i) => slot(x + i * (w + gx), y, w, h))
}

// Top to bottom, the gap between them vertical.
export function column(input: Input): Slot[] {
  const n = countOf(input)
  const [x, y] = originOf(input)
  const [w, h] = sizeOf(input)
  const [, gy] = gapOf(input)
  return range(n).map((i) => slot(x, y + i * (h + gy), w, h))
}

// Row by row, cols to a row.
export function grid(input: Input): Slot[] {
  const n = countOf(input)
  const cols = numberOf(field(input, "cols"), "cols")
  if (!Number.isInteger(cols) || cols < 1 || cols > 1000) throw new Error("cols must be a whole number from 1 to 1000")
  const [x, y] = originOf(input)
  const [w, h] = sizeOf(input)
  const [gx, gy] = gapOf(input)
  return range(n).map((i) => {
    const r = Math.floor(i / cols)
    const c = i % cols
    return slot(x + c * (w + gx), y + r * (h + gy), w, h)
  })
}

// One slot: box centred in in = [x, y, w, h].
export function center(input: Input): Slot {
  const [w, h] = pairOf(input, "box")
  const area = field(input, "in")
  if (!Array.isArray(area) || area.length !== 4) throw new Error("in must be [x, y, w, h]")
  const [x, y, rw, rh] = [
    numberOf(area[0], "in"),
    numberOf(area[1], "in"),
    numberOf(area[2], "in"),
    numberOf(area[3], "in"),
  ]
  return slot(x + (rw - w) / 2, y + (rh - h) / 2, w, h)
}

export const layoutFunctions = { row, column, grid, center }

// The remaining layout helpers have no local arithmetic: Crtalo computes them in Rust
// (src/canvas_api/script_layout.rs, NAMES there must match this list) and the engine forwards
// each call as a "layout" call. That keeps stack/wrap/flow/tree/graph/radial/fit/distribute/
// measureText/avoidCollisions/routeOrthogonal identical in both engines, and measureText uses
// the renderer's real font metrics, which only Rust has.
export const forwardedLayout = [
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
] as const

export type ForwardedLayout = (typeof forwardedLayout)[number]
