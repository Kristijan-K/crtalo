# Canvas query and get_state paging

Filtered, paginated reads of a drawing, for `canvas.get_state` and for scripts
(`canvas.query`). They replace the old behaviour where a full listing silently
stopped at 120 KB: every match is always reachable, and a page that cannot
carry everything says so and names where the rest starts.

## Where they live

- `canvas.get_state` (headless and editor scripts): the query, offset, limit and
  projection arguments, plus the slides object described below.
- canvas.query(filters) in a script (both the TypeScript and Rust engines):
  the same filters, matched directly against the draft the script is editing,
  with no response cap in between.
- canvas.element(id) in a script: one element, fetched straight from the
  draft (it no longer runs a whole get_state to get it). ids stays as it was.
- canvas.state() is get_state, so it pages and reports slides too.

## Filters

A query is an object. Every field present must match (AND); absent fields
match anything. Order is always document order. Unknown fields and bad
values are problems with paths (for example query.kind[0]), and nothing
changes. A filter that names an element, group or scene which does not exist
matches nothing instead of failing: a query is a question, and "nothing" is
an answer a script can act on. Kind names are the exception: an unknown kind
is a problem, with the closest kind suggested.

| Field | Type | Matches |
| --- | --- | --- |
| kind (aliases: type, kinds) | string or list of strings | element kind is one of these |
| group | string, or null | group is this (stored or displayed name), or null: no group |
| scene | scene id string, 1-based scene number, "none"/"outside"/"unassigned", or null | assigned scene is that one; "none" and null: no scene (scene elements themselves never match "none") |
| parent (aliases: children_of, childrenOf) | id string, or null | parent is that element, or null: a root element |
| style | object, see below | every style field given matches (effective values, see below) |
| stroke, fill | colour | shorthand for style.stroke, style.fill |
| text | string | label, code text, markdown text, table cells, source, timeline or chart text contains it, case-insensitively |
| label_prefix (aliases: labelPrefix, label_starts_with) | string | label starts with it, exactly as written |
| hidden, locked | boolean | equals |
| visible | boolean | shorthand for the opposite of hidden; giving both inconsistently is a problem |
| region (aliases: bounds, area, rect) | [x, y, w, h] | element bounds overlap it (half a unit of slack, as before) |
| inside (alias: within) | [x, y, w, h] | element bounds lie wholly inside it |
| bound | boolean | has a connector binding (a start or end element) |
| bound_to (aliases: boundTo, attached_to) | element id | a connector bound to that element at either end |
| related_to (aliases: relatedTo, related) | element id | directly related: its child, its parent, or a connector bound to it at either end |
| offset | integer 0 or more | page into the matches (see Paging) |
| limit (aliases: count, page_size) | integer 1 to 1000 | most matches in one page (see Paging) |
| projection (alias: format) | ids, brief or full | how much of each match is returned (see Projections) |

Scene membership is the definition the scenes tool already uses: an element
belongs to the lowest-numbered scene containing the centre of its bounds, and
a connector belongs to the latest of its own scene and its ends scenes. When
a drawing has no scene elements, frames are the scenes, in document order,
so a frame id works as a scene filter there.

### Style fields

style takes any of: stroke, fill, text_color (aliases textColor,
label_color), stroke_width (width), corner_radius (radius), opacity,
font_size (fontSize), fill_style (fillStyle), dash, route, font, align.
Colours compare by value, spelling aside (#f00 is #ff0000, red is its hex).
Values that a style leaves unset compare as the canvas draws them: font
defaults to sans, align to centre (left for tables and code), font_size to
the kind default, and text_color to auto. Numbers compare within 0.001.

## Projections

- ids: just the element id (a string). The cheapest answer, and what a bulk
  edit needs.
- brief (the query default): id, kind, box, style stroke and fill, plus
  label (at most 60 characters), group (displayed name), parent, scene_id,
  bindings, locked and hidden when those are present.
- full: the element exactly as stored, plus scene_id when it belongs to a
  scene and chart_summary for a chart. When asked by id, or in a full query,
  it also carries world: the element lines in canvas units.

get_state defaults: a query with no projection asks for brief; the older
paths (ids, region, detail full with no query) ask for full, with world
lines only when ids were given, as before.

## get_state paging

detail full, ids, region, a query, or any of offset/limit/projection asks
for one page of elements instead of the summary. The page comes back as
full_elements plus a page object:

    page: {
      offset, limit, returned, total,      // total = matches for ids+region+query
      next_offset,                          // null at the end
      has_more, bytes, byte_limit,          // byte_limit is 120000
      projection, oversized: [{id, bytes}]
    }

A page carries at most limit elements and at most byte_limit serialized
bytes, except that it always carries at least one: a single element bigger
than the budget comes whole on its own page, marked oversized both in the
page object and on the element itself, and paging continues after it. While
matches remain, full_elements_not_shown counts them and hint names the next
offset. So this loop reaches every match, with no repeats:

    offset = 0
    loop:
        state = canvas.get_state({query: {kind: "rect", label_prefix: "Pending",
                                         projection: "ids"},
                                  offset: offset, limit: 250})
        take state.full_elements
        if state.page.next_offset is null: stop
        offset = state.page.next_offset

The default limit is 200, or the number of ids asked for when ids are given.
offset and limit (and projection) may sit on the call or inside the query
object; the top level wins, and copies that disagree are a problem. detail
summary combined with a query, offset, limit or projection is a problem too.
Asking past the end is an empty page with has_more false, not an error.

Paging is by offset into the document-order match list of one frozen draft,
so it is exact within a call. In a script, the draft changes as the script
runs: a query always matches the draft as it is at that moment, so each
query call is a fresh snapshot, never a cursor into a changing list.

## canvas.query in scripts

    canvas.query({kind: "rect", label_prefix: "Pending", projection: "ids"})

Without limit or offset, a query returns every match as one list, in
document order. Internally it pages through the matches in bounded chunks
(250 matches and 64 KB at a time, against the draft), so a match set far
larger than any single response cap still arrives complete, in one call,
counted as one script call. A single full element larger than 100 KB cannot
ride along in an unbounded answer, so it comes trimmed and marked, never
dropped: its brief facts, oversized: true, bytes (its full size), omitted
(the field names left out), points_count and text_chars where they apply.
Fetching it whole is one canvas.element(id) away; that call always returns
the whole element, unmarked.

With limit or offset, a query returns one page object instead of a list:
elements, total, offset, limit, returned, next_offset, has_more, bytes,
byte_limit (120000), projection and oversized. There an oversized element
comes whole on its own page, marked, exactly as in get_state.

Bad filters throw a catchable Error naming each problem (query.kind[0] and
so on), and the call counts once, like any other.

## Bulk edit example: every pending rect

A drawing holds 600 rects labelled "Pending ..." with the default fill.
This script finds them all (the full set is over the old 120 KB cap) and
restyles them in chunked revise calls, then proves none is left. Each
chunked `revise` is one mutating inner call, so six chunks advance the
revision by six - budget revision arithmetic by inner call, not by program:

    const pending = canvas.query({
      kind: "rect", label_prefix: "Pending", projection: "ids",
    });
    for (let i = 0; i < pending.length; i += 100) {
      canvas.revise({
        style: [{ ids: pending.slice(i, i + 100), fill: "#112233" }],
      });
    }
    const after = canvas.query({
      kind: "rect", style: { fill: "#112233" }, projection: "ids",
    });
    const still = canvas.query({
      kind: "rect", style: { fill: "#eeebff" }, projection: "ids",
    });
    return [pending.length, after.length, still.length];
    // [600, 600, 0]

## Slide preferences in get_state

Every `canvas.get_state` answer now carries a
slides object: the drawing presentation preferences with defaults filled
in, the same shape the scenes tool answers with. show_for is the effective
drawing default slide time in seconds (5 when the drawing sets none);
auto_advance, loop, controls (full, pages or none), intro, intro_speed,
intro_pencil and intro_duration report the stored settings or their
defaults. Each scene in the scenes listing already carries its own
effective show_for, which is its scene time if set, else this default.

## Limits

- One page is at most 1000 elements when the caller names a limit; the
  unbounded script form has no such cap, and get_state with ids pages by
  the same rule if the byte budget stops it first.
- A query default projection is brief in get_state and in scripts; full is
  always one projection word away.
- canvas.element(id) serializes only that element. It is a plain scan for
  the id (elements are not kept in an index), but it no longer summarizes
  or serializes the rest of the canvas to fetch one element.
