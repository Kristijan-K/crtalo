# Examples

Each file is one complete call sequence for a finished picture. Copy the calls in order; each one is an MCP `tools/call` with the tool name and arguments shown.

## Format

```json
{
  "title": "Sleeping fox",
  "about": "What the example shows.",
  "calls": [
    {"note": "Why this call", "tool": "canvas_open", "arguments": {"title": "Fox", "brief": "...", "size": [1200, 800]}}
  ]
}
```

- `note` is for you. Leave it out of the call.
- `arguments` contains only documented fields (see tools.md). The checks in `cargo test` reject unknown names.

## Placeholders

Replace these as you go. They are not literal values.

| Placeholder | Replace with |
|---|---|
| `$drawing` | the `id` returned by `canvas_open` (or the job id from `create_drawing`) |
| `$revision` | the `revision` in the latest result of an edit call, or from `canvas_open` |
| `$job` | the `id` returned by `create_drawing` |
| `$image` | the absolute path of the picture the person gave you (not in a hidden folder) |

## The examples

For a multi-call script example covering persistent helpers and recovery after an error, see `../scripting.md` under **Worked session and recovery**. It requires the experimental script tool and the TS engine; the examples below use ordinary tools.

| File | Shows |
|---|---|
| `fox-sleeping.json` | A hand drawing of an animal in stages, with two looks, marker colour, shade, a png and a replay mp4 |
| `teapot-still-life.json` | An object: pencil construction, one group per part, a fill by group name, highlights |
| `cloud-architecture.json` | Horizontal swimlanes, a database cylinder, arrows across lanes, `layout_align` |
| `orders-erd.json` | Four ERD tables with field ids, cardinalities, and a `diagram` edit that keeps relationships |
| `login-sequence.json` | A sequence diagram: boxes, dashed lifelines, arrows between points |
| `login-wireframe.json` | UI kinds: navbar, card, inputs, button, text; `layout_align` in a column |
| `annotate-screenshot.json` | Annotate mode: a picture, a grid look, a circle tied to the picture, a note |
| `checkout-plan.json` | One `create_drawing` call, then `wait`, `get_drawing` and `canvas_open` on the job |
| `import-diagrams.json` | Imports: a Mermaid flowchart sized with `box`, an SQL schema and a CSV table, each at its top-left `at`; then `look` and an export |
| `sales-chart.json` | A combo bar+line chart with a right `y2` axis, `chart_edit`, mark-bound callout and pin, and a speed-driven replay |
| `feature-tour-scenes.json` | Two chapters framed with `scenes` (`hold`, `speed`, `transition`) for presentation mode (`F5`) and a captioned scene-camera replay |
