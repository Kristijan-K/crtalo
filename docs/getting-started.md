# Getting started and tutorials

[Back to README](../README.md)

## First run

On a new installation, a one-time welcome introduces the canvas and offers a six-step hands-on
tour: **Draw**, **Shapes**, **Select & style**, **Import**, **Save & export** and **Explore**. The
first two invite you to try the Pen and a shape, while the rest point at the real controls for
selecting and styling, importing a file or pasting one, saving and exporting, and opening Help,
Settings and the Tutorial library. The Explore step also offers optional paths into **Set up AI…**
and **Tutorials**; you can press **Done** or **Skip tour** instead and draw locally without an
account or a model. Reopen the tour or setup later from Help or Settings.

Opening a drawing or responding to a recovery offer takes precedence over the first-run welcome.
The welcome is recorded as seen only when you start or skip it, so closing the window while the
card is showing still welcomes you next time. An empty config folder, the service token written by
the installer or `connect`, and the onboarding record itself are not treated as evidence of a
returning user; settings, recents, a taught hand, saved stamps or real config files are.

The guided tour highlights the real controls in the editor. Its prompts are not drawing elements
and do not appear in exports, and the tour stays skippable throughout: **Next** is never trapped,
**Skip tour** and **Escape** leave at once. If you choose to try a tool, the marks you make are
ordinary editable, undoable drawing content. The welcome card is a modal focus trap, so Tab stays
in its buttons and background controls cannot be clicked while it is open.

## Quick starts

A blank new drawing shows the **Start something** quick-start card instead of an empty canvas:
**Draw** (Pen), **Open file**, **Insert image** and **Ask AI** in two rows, **Commands** across the
bottom, up to three recent drawings with previews, and **Dismiss**. The card does not offer
Templates; use Templates in the command palette or **File → Templates…** instead. A waiting
recovery copy is offered inside the top of this card with **Recover** and **Discard**, so it never
covers the way-in buttons; dismissing the card never dismisses the offer. When quick starts are
dismissed or not eligible, the standalone recovery banner appears instead on a blank drawing. The
guided tour always wins over quick starts.

## Tutorial library and Guide me walkthroughs

Help (**?**) has two tabs: **Shortcuts** and **What's new**, the latter built from the bundled
`CHANGELOG.md` offline: the installed version and date, highlights, previous releases, unreleased
notes marked as not yet released and the full changelog, with Tutorial library and Guided tour
buttons always in its footer.

The in-app Tutorial library has searchable visual cards with shortcuts and step-by-step
instructions. It works offline and is opened from **?** in the top-right pill or Help. The same
topics are indexed in [Tutorials](tutorials.md); existing [replay demos](features.md#replay-videos-and-the-window-frame)
supplement the cards. For maintainers, [Tutorial authoring](tutorial-authoring.md) explains how to
keep the catalog and documentation in sync.

Cards with a hands-on walkthrough show **Guide me** in their detail view. The button closes the
library and starts a skippable tour of the real controls, with the same spotlight, Skip and Escape
handling as the welcome tour; it never edits the drawing. Available walkthroughs include:

- **First five minutes** — Pen, a shape, select and undo, pan and zoom, then Help.
- **Open & save files** — the separate Files tour: the File bar, opening another drawing, numbered
  pills, the Open images sidebar, closing with unsaved edits, and save/export. Its highlights follow
  the real active pill and sidebar whether the sidebar is open or closed.
- **Diagram cards** — Insert, shapes, bound arrows and the selection bar for tidy/align.
- **Import a presentation or workbook** (Smart Import) — File → Import document…, the review and
  undoable apply, and the optional AI redraw agent.
- **Share a drawing live** — the Share button, the external-link join path and access choices.
- **Present full screen** — File → Present, scenes/frames as slides (falling back to Layers when
  the toolbar hides the Scene tool), and Presentation settings.
- **Export PNG, SVG, PDF** — the File → Export entry and format, crop, size and destination.
- **Templates & boards** and **Make your own style / Choose the default style** cards — the palette
  Templates/Styles entry, the bottom template or style board bar when a board is open, Save
  template / Save & compile, and the Ask AI Style picker. The **Stroke, fill & opacity** card's
  Guide me points at the style panel once a drawing tool or selection shows it.

Optional and conditional controls use real fallbacks: if a control is hidden at the current window
size or only appears after an action (the sidebar, a selection bar, a template or style board, the
style panel), the highlight follows the control that is actually laid out, and never invents a
target. Every walkthrough is optional and skippable at any step.

## AI setup and the five agents

AI setup uses an existing coding agent and shows its enabled tool-capable models. OpenCode handles
provider sign-in; Crtalo does not ask for provider credentials. The optional setup guide has two
pages: **AI model** and **Chat MCP**. **AI & chat setup** has an **Agent** button that cycles the
five supported agents: **OpenCode**, **Claude Code**, **Codex**, **Antigravity** (`agy`) and
**Gemini CLI**. Crtalo marks the ones whose program it finds on your PATH but never runs them to
check. The chosen agent is the only one the AI panel runs; the model goes with it (OpenCode uses
`provider/model`, the others use their own model name and fall back to that agent's default).

Connecting a chat to the separate local MCP service is optional, as is allowing a chat to draw
into a particular open window. Review the instructions and permissions before making either
connection. See [AI and agents](agents.md) for the setup paths and what each agent runs.

Setup never rewrites your OpenCode configuration: it prepares a fragment to merge by hand, so
comments and unrelated settings stay as they are. Checking the connection without approval sends
no token; a separate, clearly labelled action can send the token to the local listener after you
approve the exposure. Creating a token or starting the local service happens only after its own
confirmation, never at startup or login. Opening, checking or skipping setup changes no settings
and starts nothing.
