# Crtalo documentation

[Back to README](../README.md)

Every Crtalo page in one place. If you are new, start with [Installing Crtalo](install.md), then the [feature tour](features.md).

Pages describe the current build. The latest published release is 0.16.2; features added after it (shape packs, Elements drawer with armed click-to-place, default anchor points, direct line bending, interior rect containment and saved arrow defaults, UML, diagram blocks, smart grid routing and connector flow with size/hex controls, Slide/Fade presentation transitions, narration, blur/pixelate, Crtalo projects in the unified Open/Save **Projects** view, and the browser viewer) are unreleased until the next tag and are listed under Unreleased in [CHANGELOG.md](../CHANGELOG.md).

## Using

- [Installing Crtalo](install.md): the four install paths, where things go, Linux distributions, updates, rollback and uninstall.
- [Getting started](getting-started.md): the six-step guided start, the tutorial library and walkthroughs, What's new, and optional AI setup.
- [Feature tour](features.md): drawing and ink, shapes, diagrams, paste, Smart Import, images and annotation, slides, replay, export, themes, Live Share, merge drawings and the AI panel.
- [Smart Import](features/smart-import.md): importing PowerPoint, PDF and Excel documents, the Original and converted review panes, paste as, MCP document functions, limits and safety.
- [Keyboard shortcuts](keyboard-shortcuts.md): every tool, editing, view, file, AI and presentation key.
- [Command line](cli.md): starting flags, environment variables, install and service commands, merging drawings and headless renders and exports.
- [Files and folders](files.md): drawing files, images, history, recovery, settings and the install record.
- [Current limitations](limitations.md): what is not implemented or not yet confirmed, platform by platform.

## AI and agents

- [AI and agents](agents.md): the in-app AI panel, the OpenCode skill, the MCP service, live drawing from chats, the HTTP API, `--import-root` scope and troubleshooting.
- [Scripting](agents.md#scripting): the script tool, which is the only tool the service lists, effort guidance, persistent helpers and error recovery.
- [Crtalo skill for OpenCode](../skills/crtalo/SKILL.md): the workflow the agent follows, with references for hand drawing, diagrams, architecture, timelines, charts, annotation and export.

## Reference

- [Privacy and security](privacy.md): what leaves your machine, how the service is protected, and what updates contact.
- [Tutorial catalog](tutorials.md): the human-readable index of the in-app tutorial cards.
- Feature deep dives (`docs/features/`), one status page per area:
  - Editor: [auto-layout](features/layout.md), [auto-layout panel](features/layoutui.md), [boolean operations](features/boolean.md), [smart snapping](features/snap.md), [Smart Import](features/smart-import.md), [shape packs](features/shape-packs.md), [components](features/components.md), [components panel](features/project.md), [templates](features/templates.md), [command palette, find & replace](features/palette.md), [styles](features/styles.md), [finding commands and reviewing drawings](features/editorstack.md), [presentation settings](features/present.md), [viewport & settings](features/viewport.md), [look crops and comparisons](features/look.md), [quality inspector](features/inspectui.md).
  - Collaboration: [Live Share](features/live-share.md), quick and persistent links over `iroh`; [merge drawings](features/merge.md), three-way copies, auto-apply, conflict review, the queue and merging in a live room.
  - Scripting and the headless service: [script engines](features/engine.md), [script layout helpers](features/jshelpers.md), [scoped scripting](features/scoped.md), [recipes](features/recipes.md), [automation panel](features/automation.md), [edit previews](features/preview.md), [tool registry](features/registry.md), [query & paging](features/query.md), [storage](features/storage.md), [project API](features/projectapi.md), [design guidance skill files](features/guides.md), [copy-on-write snapshots](features/snapshots.md), [performance](features/perf.md).
  - Quality: [drawing quality inspection](features/quality.md), [inspector repair example](features/repair.md).
  - Examples, tests and release: [shipped examples](features/examples.md), [example visual fixes](features/exvisual.md), [auto-layout diagram example](features/archex.md), [benchmark harness](features/bench.md), [platform release validation](features/platform.md), [module split](features/modules.md).

## Developing

- [Building from source](building.md): prerequisites for each OS, the development loop, tests, cross-platform builds and the release build.
- [Releasing Crtalo](releasing.md): signed tags, the release checklist, GitHub Actions, and rehearsing an update locally.
- [Tutorial authoring](tutorial-authoring.md): how to keep the tutorial catalog and documentation in sync.

## Design notes

- [Design record](../DESIGN.md): the design decisions and a status section at the top.
- [design.md](next/design.md): the ink engine, paste, AI protocol and document format 2 plan.
- [contract.md](next/contract.md): the build contract and module boundaries for that plan.
- [charts.md](next/charts.md): the proposal for bar, line, pie and other charts.
- [distribution-and-updates.md](next/distribution-and-updates.md): the plan for building and shipping on three platforms.
- [drawing-tools.md](next/drawing-tools.md): design notes for brushes, shape defaults, connectors, labels and callouts.
- [replay-scenes.md](next/replay-scenes.md): the replay camera and scenes proposal.
- [scene-slides.md](next/scene-slides.md): scenes without the pen, and a PDF page per scene.
- [persistent-share-links.md](next/persistent-share-links.md): Live Share links the service keeps open after the window closes, and File → Live connections to manage and stop them (built in 0.14.0).
- [collab-finish.md](next/collab-finish.md): the remaining Live Share, persistent link and merge work, in three tracks (built in 0.14.0).
- [merge-drawings.md](next/merge-drawings.md): merge another drawing or a copy into the open one, with lineage, three-way rules and a visual conflict review (built in 0.14.0; the current review is described in [features/merge.md](features/merge.md)).
