# Crtalo documentation

[Back to README](../README.md)

Every Crtalo page in one place. If you are new, start with [Installing Crtalo](install.md), then the [feature tour](features.md).

## Using

- [Installing Crtalo](install.md): the four install paths, where things go, Linux distributions, updates, rollback and uninstall.
- [Getting started](getting-started.md): the welcome tour, the tutorial library and optional AI setup.
- [Feature tour](features.md): drawing and ink, shapes, diagrams, paste, images and annotation, slides, replay, export, themes and the AI panel.
- [Keyboard shortcuts](keyboard-shortcuts.md): every tool, editing, view, file, AI and presentation key.
- [Command line](cli.md): starting flags, environment variables, install and service commands, and headless renders and exports.
- [Files and folders](files.md): drawing files, images, history, recovery, settings and the install record.
- [Current limitations](limitations.md): what is not implemented or not yet confirmed, platform by platform.

## AI and agents

- [AI and agents](agents.md): the in-app AI panel, the OpenCode skill, the MCP service, live drawing from chats, the HTTP API and troubleshooting.
- [Scripting](agents.md#scripting): the script tool, which is the only tool the service lists, effort guidance, persistent helpers and error recovery.
- [Crtalo skill for OpenCode](../skills/crtalo/SKILL.md): the workflow the agent follows, with references for hand drawing, diagrams, architecture, timelines, charts, annotation and export.

## Reference

- [Privacy and security](privacy.md): what leaves your machine, how the service is protected, and what updates contact.
- [Tutorial catalog](tutorials.md): the human-readable index of the in-app tutorial cards.
- Feature deep dives (`docs/features/`): [auto-layout](features/layout.md), [boolean operations](features/boolean.md), [smart snapping](features/snap.md), [presentation settings](features/present.md), [viewport & settings](features/viewport.md), [query & paging](features/query.md), [recipes](features/recipes.md), [shipped examples](features/examples.md), [benchmark harness](features/bench.md), [platform release validation](features/platform.md).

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
