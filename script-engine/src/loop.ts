// The stdio loop, factored over its input and output: main.ts wires it to stdin and stdout; the tests wire it
// to an in-memory inbox.
import { createEngine, type Log } from "./engine"

export type Transport = {
  // The next input line; blocks until it comes; null at the end of input.
  read: () => string | null
  // Writes one line.
  write: (line: string) => void
}

// Writes ready, then serves lines until the input ends.
export async function serve(transport: Transport, log: Log): Promise<void> {
  const engine = createEngine({ send: (message) => transport.write(JSON.stringify(message)), read: transport.read }, log)
  engine.ready()
  await engine.serve()
}
