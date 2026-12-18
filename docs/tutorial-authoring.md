# Maintaining the tutorial cards

The in-app library uses the static catalog in [`src/tutorials.rs`](../src/tutorials.rs); it does not
need a model, a connection, or a separately installed documentation bundle. The companion
[`tutorials.md`](tutorials.md) is generated from that catalog by `tutorials::render_markdown()`, so
the index, category table, beginner workflow path, cards, steps, shortcuts, keywords and demo links
cannot drift apart from the in-app library.

When adding or changing a topic:

1. Give it a stable, unique ID and place it in the existing category order. Keep existing IDs when
   editing a topic so links and saved lookups remain stable. New everyday workflows belong in the
   prominent **Everyday workflows** category beside **First steps**; add their IDs to
   `BEGINNER_PATH` if they belong on the curated beginner path.
2. Write a short one-sentence summary ending in a full stop, meaningful search terms, an accurate
   shortcut if there is one, and three to six concrete steps. Check the current editor, docs and
   code rather than assuming a tool's behaviour. Quote exact limits and states (for example a
   replay length of 2–300 seconds, HTTP job states, or the palette order: Shift+Tab once for
   Styles and twice for Templates).
3. Add a semantic icon key to `ICON_KEYS` (sorted) if needed.
4. Link a replay only when the file is in this repository and it actually performs the skill the
   card claims to teach. A replay of a finished drawing does not demonstrate the tool, region or
   prompt that made it, so leave `video` unset rather than pointing at the result. Demo paths are
   source-documentation references: the desktop binary does not automatically bundle or play
   those files.
5. Every catalogued tutorial needs its own authored builder in `src/tutorial_demo.rs` plus its arm
   in `built_in` (never the generic `fallback`, titled "Crtalo"). The in-app demo preview is that
   authored document; readers cannot replace it with their own canvas. Keep `first-five-minutes`
   text-only: it teaches the keyboard before any tool.
6. Regenerate the documentation from the catalog:
   `CRTALO_REGEN_TUTORIAL_DOCS=1 cargo test --locked -j 2 --test tutorial_catalog`.
   Never hand-edit `docs/tutorials.md`; change the catalog and regenerate.
7. Run the checks:
   `cargo test --locked -j 2 --test tutorial_catalog` and
   `cargo test --locked -j 2 tutorial_demo`.
   The catalog test checks full parity between the catalog and generated docs (titles, summaries,
   category headings, steps, shortcuts, icons, keywords and demo links), validates shortcut tokens
   against the keyboard and feature reference, and guards the limits and workflow statements the
   cards make. The demo test checks that every card has its own non-fallback demo, that the first
   demo is text-only, and that new feature cards show the actual controls and states they teach.
   Also test the visible card and detail view at a narrow window size as well as a regular one.

Describe security boundaries explicitly: AI can send the prompt and relevant canvas context to the
configured provider; a redacted export does not securely erase the source image; an independent
headless MCP service and permission to draw into an open window are separate; Smart Import
converts locally and its optional AI redraw sends only that unit's sanitized draft; Save &
compile's AI pass sends the style board and rules text to the configured agent. Do not put
credentials, private screenshots, or user documents into tutorials or demos.
