# Example: auto-layout-diagram

A shipped skill example
([auto-layout-diagram.json](../../skills/crtalo/examples/auto-layout-diagram.json)) showing
the native `canvas.auto_layout` function arranging a large, real editable architecture diagram. It is
one of the 30 shipped skill examples ([examples](examples.md),
[examples README](../../skills/crtalo/examples/README.md)); the other two
API examples alongside it are `inspector-repair` and `component-library`.

## What it shows

A shop platform with 29 components (3 clients, CDN/WAF/gateway, 3 APIs, 6 core services,
4 domain services, 4 settlement services, 5 databases and an event bus) and 40 bound arrows,
colour-coded by layer. The components are created deliberately scrambled on a reversed grid, so
the first `look` shows a tangle. Then:

1. `canvas.auto_layout` with `"preview": true`, `kind: "flow"`, `direction: "tb"`,
   explicit `ids` (the 29 components only; title and tier labels stay put), `at: [160, 150]`,
   `h_gap: 48`, `v_gap: 52`, `route_connectors: true`. Preview changes nothing and spends
   no revision; it returns `positions`, `routes`, `moved`, `rerouted` and `changed`.
2. The identical call with `"preview": false` applies the plan: one revision spent, boxes moved
   into longest-path ranks, bound connectors rerouted orthogonally around the boxes (bindings,
   labels, styles and sizes preserved).
3. `look`, `finish` (clean: `finished: true`, no warnings) and a width-capped PNG `export`.

Key actions in order: `crtalo.open` (diagram mode, `folder: "$folder"`) -> `canvas.shapes` -> `canvas.look` ->
`canvas.auto_layout` preview -> `canvas.auto_layout` apply -> `canvas.look` -> `canvas.finish` -> `crtalo.export`. No keyboard
shortcuts or editor-only actions are involved; this is the headless script surface documented in
`skills/crtalo/function-reference.md` under `auto_layout` and in `docs/features/layout.md`.

## Architecture of the graph

Ranks are longest-path over the arrows: clients (0) -> CDN (1) -> WAF (2) -> gateway (3) ->
APIs (4) -> core services (5) -> domain (6) -> settlement (7) -> data (8). Every database also
has a downstream consumer edge (for example `fraud -> identity_db`,
`fulfillment -> catalog_db`), which is what legitimately pushes the data row to the bottom rank
rather than beside its owning service. The diagram is acyclic, so there are no back edges:
the applied call answers `layout_warnings: []`.

## Contract checked by the bench

`bench/expectations.json` (`auto-layout-diagram`) asserts, against a real isolated service:
no failed calls and no warnings anywhere; 2 looks; exactly 2 `auto_layout` calls; the preview
reports `flow`/`tb`, many changes, at the unchanged shapes revision (the apply spends exactly one: 1 -> 2), and planned `positions`/`routes`; the apply reports the same
kind/direction, the expected components in `moved`, the expected connectors in `rerouted`, and
no layout warnings; `finish` is clean; and the saved document still binds, among others,
`gateway -> customer_api`, `payments -> orders_db` and `web_app -> cdn` (bindings preserved).

## Limitations

- The seven tier labels at the left are ordinary text placed for the exact `at` origin and
  `v_gap` used by the example; change those gaps and the labels no longer line up with the rows.
  They are deliberately not part of the layout `ids`.
- Flow ranks are by longest path, so the layer a component lands in is its deepest dependency
  depth, not a hand-assigned tier. Add an edge and a component can move down a row.
- Connector routing is orthogonal obstacle avoidance around boxes; it does not promise zero
  crossings, only routes that do not pass through box interiors (see `docs/features/layout.md`).

## Running it

```
python3 bench/run.py examples --only auto-layout-diagram            # replay + compare reference
python3 bench/run.py examples --only auto-layout-diagram --update-references
python3 bench/run.py validate
```
