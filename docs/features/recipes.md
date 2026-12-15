# Recipes: parameterized PsychoScript templates

A recipe is a named, reusable template that inserts a finished piece of drawing
(architecture diagram, slide, dashboard, chart, timeline) in one script run.
Crtalo includes eleven templates with thumbnails. A script runs one with
`script {id, revision, recipe, params}` (or `crtalo.recipes.run` in a service-level run),
and the `crtalo recipes` commands check and resolve a recipe without running it. The
Automation panel that also lists them is hidden in this build.

## Safety contract

- Loading, listing, validating and resolving a recipe never executes it. Only
  an explicit run or preview executes the generated code.
- Parameters are validated in Rust, then injected into the generated program
  as one JSON object named P (placement under _at and _prefix). Values are
  never interpolated as raw text: a title containing quotes, a newline or a
  script tag stays data (see the json_literal tests).
- A template may use double-brace placeholders (for example {{title}}); each
  is replaced by the JSON literal of the validated value, and an unknown
  placeholder refuses the recipe at validation time.
- User recipes are data files (format crtalo-recipe/1) in the recipes folder
  of the app data directory, beside stamps. A file that does not parse, is
  oversized, or fails validation is skipped with a warning when listed. It is
  never run on load, and running one still requires the same explicit insert
  a built-in gets.
- Generated code runs inside a function scope with the script runner's
  default rollback: a failing insert leaves the draft unchanged, and a
  successful one is a single script run (one editor history step).

## The eleven built-ins

| Id | Title | Inserts |
| --- | --- | --- |
| three-tier-application | Three-tier application | Client, presentation / application / data tiers, labelled links, optional cache |
| event-driven-architecture | Event-driven architecture | Producers, a broker, consumers, event-labelled arrows |
| salesforce-integration | Salesforce integration | Org cylinder, middleware, external system, object chips, note |
| deployment-diagram | Deployment diagram | Two environment lanes with the same services, registry, promote arrow |
| slide-title | Slide title | Full-slide rectangle, accent bar, title, subtitle, presenter line |
| slide-comparison | Slide comparison | Two option cards with bullets and an optional verdict band |
| metrics-dashboard | Metrics dashboard | KPI cards over a bar, line or area chart of the same values |
| process-walkthrough | Process walkthrough | Numbered steps with arrows, horizontal or vertical |
| csv-to-dashboard | CSV to dashboard | Chart of the numeric CSV columns plus the CSV as an editable table |
| selected-table-to-linked-chart | Selected table to linked chart | Chart beside a table, linked with data_from; edits to the table redraw it |
| timeline-from-events | Timeline from events | Native timeline element from lanes, tracks and events |

Ids, titles, categories, descriptions, parameter schemas (names, labels,
kinds, defaults, bounds, help text) and templates are all editable data:
built-ins are Rust data in builtin_recipes(), user recipes are JSON files.

## Layout contract of the built-ins

Every built-in lays itself out from its parameters, so the defaults (and
longer custom wording) come out clear of every neighbouring box:

- Connector gaps are sized from the label that sits in them. Templates use
  the shared helpers below to estimate the rendered label at the connector
  font size (13px, wrapped at 180px) and widen the gap with clear space on
  both sides; vertical gaps grow by the label's wrapped line count.
- Titles get an explicit wide, left-aligned text box instead of the
  auto-fit box, whose tighter measurement wrapped titles like "Deployment
  diagram" onto a second line over the content below. Everything under a
  title starts after however many lines that title actually took.
- Text inside slides and KPI cards sits in explicit boxes inside its card
  or slide, so long custom text wraps inside the boundary (stepping down a
  font size first where a card would overflow) instead of escaping it.
  Labels themselves are never rewritten: templates measure with the helpers
  below and keep the parameter text verbatim; the renderer wraps it.
- Deployment lanes are vertical swimlanes, so the lane header band runs
  along the top and the service boxes sit below it, not over the lane name.
- The linked-chart recipe places its chart far enough from the table for
  the "linked (data_from)" label to sit between them untouched.
- The CSV dashboard is 1120 wide in total (560 chart + 40 gap + 520 table),
  so at the usual [40, 40] placement its right edge is x=1160: inside a
  default 1200-wide page with a 40-unit margin on the right too. The title
  box is the same 1120 wide.
- The metrics dashboard fits its default page width as well (980 wide), and
  the chart's y axis carries the metrics' shared unit as its title.

Shared template helpers (in the generated program's prelude, available to
user recipes too): __pre, __csv, __num as before, plus __tw(text, size)
(estimated rendered text width), __wrap(text, maxWidth, size) and
__lines(text, maxWidth, size) (word wrap and its line count),
__hgap(label, pad) and __vgap(label, pad) (a connector gap that fits the
label plus padding), and __text(id, x, y, label, size, width, align,
color) for a left-aligned text line in an explicit box.

Regression coverage: `default_recipe_layouts_keep_every_label_clear` runs
every built-in at its defaults on an isolated document and fails if any
box overlaps another (containment such as a lane holding its services or a
slide holding its cards is allowed), any text line crosses a box it is not
inside, any two text lines cross, any default title wraps, or any
connector label's estimated rectangle touches a box.
`long_custom_labels_still_clear_their_neighbours` repeats the checks with
long link labels, a wrapping slide title, a long process step body, five
deployment services, and the linked-chart gap.

## Parameter kinds

text (one line), textarea, number, integer, boolean, select (fixed options),
color (#rrggbb), string_list, object_list (each item has its own fields with
kinds and defaults), and csv (header row plus data rows, checked for shape).
Required fields must be present in an object-list item; optional fields take
their declared default. Unknown keys are refused.

Two recipes validate more than shape:

- csv-to-dashboard: the category column must exist, and at least one other
  column must be mostly numeric to chart.
- metrics-dashboard: every metric must use the same unit (compared trimmed
  and case-insensitively), because all values share one chart axis. Mixed
  units are refused by index (metrics[2].unit naming the offending unit and
  the shared one) and the template repeats the refusal when it runs, so a
  copied user recipe cannot plot mixed units either. Convert values to a
  common unit (the defaults are EUR k sales by region) or drop the odd
  metric from the chart.
- timeline-from-events: track and lane ids must be declared and unique, start
  and move need a lane, a milestone track of * spans every lane, and the
  generated timeline source must parse (checked with the real parser).
- selected-table-to-linked-chart: with a document, table_chart_params and
  resolve_for_document check that the table is an ordinary (not ERD) table
  with a header and numeric data columns. With several tables the caller
  must pass table_id; with exactly one it is pinned automatically.

## Rust API

All in crate::recipes (module declared in src/main.rs):

    catalog(dir) -> (Vec<RecipeDefinition>, Vec<String> warnings)
        Built-ins first, then readable user recipes from dir (the app data
        recipes folder when dir is None). Skipped files come back as warnings.
    find_recipe(id, dir) -> Result<RecipeDefinition, RecipeError>
    builtin_recipes() / builtin_recipe_ids()
    defaults(def) -> Value                  parameter object at defaults
    validate_params(def, params) -> Result<Value, RecipeError>
        Normalized parameters (defaults filled), or every problem found.
    resolve(def, params, placement) -> Result<String, RecipeError>
        The PsychoScript source: P as JSON, shared helpers, template body,
        wrapped in a function. Works identically on the ts and rust engines.
    resolve_by_id(id, params, placement, dir)
    resolve_for_document(def, params, placement, document)
        Pins table_id for the linked-chart recipe (see above).
    table_chart_params(document, table_id, chart_type, title) -> Result<Value>
    linked_chart_source(table_id, chart_type, title) -> String
    thumbnail_svg(def) -> Option<&str>
    write_thumbnails(dir, defs) -> Result<Vec<PathBuf>, RecipeError>
    insert_recipe(draft, def, params, placement, host) -> Result<RecipeRun>
        Resolves, runs once through canvas_api::script::run_in with default
        rollback, and reports added ids, revision, engine and any error.
    as_user_recipe(def, new_title) -> RecipeDefinition   editable copy, user source
    save_user_recipe(dir, def) -> Result<String>         atomic; built-in ids refused
    load_user_recipe(dir, id) / list_user_recipes(dir) / delete_user_recipe(dir, id)
    validate_definition(def) -> Result<(), RecipeError>
    user_recipes_dir() -> PathBuf           app data dir / recipes
    slug_of_title(title) -> String

Placement { at: [x, y], prefix: Option<String> } says where the top-left
corner goes; templates uniquify the prefix against canvas ids, so inserting
the same recipe twice never collides.

RecipeRun { code, added_ids, revision, ok, engine, error } is everything a
preview pane needs: show code on request, run it, then report added_ids.

## Command line

    crtalo recipes list [--json] [--dir FOLDER]
    crtalo recipes show <id> [--json] [--dir FOLDER]
    crtalo recipes defaults <id> [--dir FOLDER]
    crtalo recipes validate <id> --params FILE [--dir FOLDER]
    crtalo recipes resolve <id> [--params FILE] [--at X,Y] [--prefix ID] [--dir FOLDER]
    crtalo recipes thumbs <FOLDER> [--dir FOLDER]
    crtalo recipes import <FILE.recipe.json> [--dir FOLDER]

resolve prints the generated program and never runs it. import validates and
saves a user recipe file; try (params as a JSON object file):

    crtalo recipes validate metrics-dashboard --params metrics.json
    crtalo recipes resolve slide-title --at 0,0 > /tmp/title.js
    crtalo recipes thumbs /tmp/recipe-thumbs

## User recipe file format

    {
      "format": "crtalo-recipe/1",
      "id": "my-tiers",
      "title": "My tiers",
      "category": "Architecture",
      "description": "optional one-paragraph summary",
      "params": [
        {"name": "title", "label": "Title", "kind": "text", "default": "My tiers"}
      ],
      "template": "canvas.shapes({shapes: [...]})",
      "thumbnail_svg": "<svg ...>...</svg>"
    }

ParamDef fields: name, label, kind, default, required (default true), help,
options (select), min, max, max_length, max_items, item_fields (object_list).
The template reads P.<name> for every parameter, P._at for the corner, and
may use the shared helpers listed under "Layout contract" above (__pre,
__csv, __num, __tw, __wrap, __lines, __hgap, __vgap, __text). thumbnail_svg
is optional and must parse as an SVG document.

### Script recipes (`"program": true`)

A script recipe saved with `crtalo.recipes.save` (see scripting.md, "Recipes")
is a user recipe in the same folder with `"program": true`. Its `template` is
the whole program, not PsychoScript body code: it reads its parameters from the
global `params` and has no `{{placeholders}}`, so its text is never substituted.
Its `params` may be empty. Running it declares the validated parameters as
`params` on the program's first line, so the program's line numbers are its
own. A build from before this field skips such a file with a warning.

## Using a recipe in the editor

The editor's Automation panel, where recipes can be previewed and applied, is
hidden in this build (see [Automation](automation.md)). Recipes are run by scripts
and the service, and a headless preview can be applied with `crtalo.preview.apply`
(see [preview.md](preview.md)). The linked-chart recipe needs its table to be an
ordinary table with numeric data in the same drawing.

Validation errors name the field to correct. For example, `metrics[1].unit`
means the unit on the second card: convert the values to a common unit
before comparing them on a shared axis.

## Limitations

- Thumbnails are faithful SVG miniatures of each default layout, bundled as
  data; they are not re-rendered from the current parameters. Use the
  preview to check the actual result.
- Recipes without a thumbnail (a user recipe that omits thumbnail_svg) show
  a title tile in the picker.
- Card bodies are single labels kept verbatim; the templates measure them
  to size cards and gaps, and the renderer wraps them inside the box. At
  extreme custom lengths (a 200-character step body in a narrow card) the
  card height is capped and the renderer's own fitting takes over.
- Sizing estimates are per-character averages for the sans renderer font,
  not font metrics; gaps carry padding on top of the estimate, and titles
  get generous explicit boxes, so ordinary wording stays clear.
- The linked-chart recipe links by data_from, so the chart needs its table
  in the same document; deleting the table later is refused by the existing
  document rules for linked charts.
