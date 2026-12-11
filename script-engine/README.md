# Crtalo script engine (TypeScript)

The engine behind the `script` tool when Crtalo runs with `CRTALO_SCRIPT_ENGINE=ts` (the default
once the runtime is found). It runs each program in a psychoscript session (npm `psychoscript@0.17.1`), one
session per drawing, and forwards every `canvas.*` call to Crtalo over stdio. The design, the protocol and the
semantics are in `docs/next/script-ts-engine.md` (section 3 is the protocol, section 4 the engine).

## Layout

- `src/protocol.ts` the JSON-lines messages and their checks
- `src/engine.ts` sessions, runs, canvas and layout globals, memory
- `src/layout.ts`, `src/memory.ts` the helpers, with the Rust engine's messages
- `src/loop.ts` the loop over a transport; `src/main.ts` is the entry point (stdin and stdout)
- `test/` tests with an in-process fake Crtalo

Host calls are synchronous: a call writes its line and reads stdin until its reply comes back, so programs need no await.

## Commands

```sh
bun install
bun test
bun run build
```

Commit `dist/engine.mjs` after changes: Crtalo embeds it. The bundle runs under Bun ≥ 1.4 and Node ≥ 24:

```sh
printf '%s\n' '{"type":"run","run":"r1","key":"k","code":"return 1 + 1","library":null,"reset":false,"session":null,"memory":{},"timeout_ms":2000,"max_output_bytes":65536}' | bun dist/engine.mjs
```
