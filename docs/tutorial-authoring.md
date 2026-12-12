# Maintaining the tutorial cards

The in-app library uses the static catalog in [`src/tutorials.rs`](../src/tutorials.rs); it does not
need a model, a connection, or a separately installed documentation bundle. The companion
[`tutorials.md`](tutorials.md) is the human-readable index for people browsing the repository.

When adding or changing a topic:

1. Give it a stable, unique ID and place it in the existing category order. Add a category or a
   semantic icon key to the catalog lists if needed.
2. Write a short summary, meaningful search terms, an accurate shortcut if there is one, and three
   to six concrete steps. Check the current editor and README rather than assuming a tool's behavior.
3. Keep the matching entry and category in `tutorials.md` in sync. Preserve the existing IDs when
   editing a topic so links and future integrations remain stable.
4. Link a replay only when the file is in this repository and it actually performs the skill the
   card claims to teach. A replay of a finished drawing does not demonstrate the tool, region or
   prompt that made it, so leave `video` unset rather than pointing at the result. Demo paths are
   source-documentation references: the desktop binary does not automatically bundle or play
   those files. The in-app demo preview is the authored document in `src/tutorial_demo.rs`; every
   catalogued tutorial needs its own builder there (never the generic fallback), and readers
   cannot replace it with their own canvas.
5. Run `cargo test --locked --test tutorial_catalog` and test the visible card and detail view at a
   narrow window size as well as a regular one.

Describe security boundaries explicitly: AI can send the prompt and relevant canvas context to the
configured provider; a redacted export does not securely erase the source image; an independent
headless MCP service and permission to draw into an open window are separate. Do not put credentials,
private screenshots, or user documents into tutorials or demos.
