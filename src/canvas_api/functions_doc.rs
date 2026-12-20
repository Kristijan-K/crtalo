//! The script functions sheet, `skills/crtalo/functions.md`: every JavaScript function a `script`
//! program has (`canvas.*`, `crtalo.*` and `layout.*`), with the registry operation it comes from, the
//! arguments it takes, where it works and a runnable example.
//!
//! The registry is the one source of what exists: [`registry::ENTRIES`] (each tool's bindings, profiles,
//! modes and schema), [`registry::SERVICE_FUNCTIONS`], [`registry::SCRIPT_FUNCTIONS`],
//! [`registry::SCRIPT_EXTRAS`] and the layout helper names. This file adds only what a registry cannot
//! hold: one hand-written example per function, the reason a function cannot run in the test environment,
//! and the reason a registry operation is not bound to a function. The parity test in
//! `headless/functions_tests.rs` checks that every registry operation is bound or explicitly exempt, that
//! every function has a section here and an example, and that every example runs on both engines.
//!
//! Regenerate the committed sheet after a change with `CRTALO_REGEN_DOCS=1 cargo test --locked functions_md`.

use super::Profile;
use super::registry::{
    self, Effect, Entry, MODE_ALL, MODE_ANNOTATE, MODE_DIAGRAM, MODE_DRAW, MODE_TIDY,
    ScriptBinding, ServiceFn,
};
use super::script_checks;
use super::script_layout::NAMES as LAYOUT_NAMES;
use serde_json::Value;

/// The namespace a function lives in, which decides its heading in the sheet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Group {
    /// A drawing tool, `canvas.<tool>(args)`.
    Canvas,
    /// A shorthand read or delete beside the tools, `canvas.<name>(...)`.
    Shorthand,
    /// The validation toolkit, `canvas.<name>(...)`.
    Check,
    /// A service function, `crtalo.<name>(args)`.
    Service,
    /// Geometry helpers, `layout.<name>(...)`: they draw nothing.
    Layout,
}

impl Group {
    /// The heading the sheet gives this group.
    fn heading(self) -> &'static str {
        match self {
            Group::Canvas => "canvas: drawing tools",
            Group::Shorthand => "canvas: shorthands",
            Group::Check => "canvas: checks, corrections and handoff",
            Group::Service => "crtalo: services",
            Group::Layout => "layout: geometry",
        }
    }
}

/// One function of the sheet, as the generated section describes it.
pub(crate) struct Operation {
    /// The name a program calls, with its namespace: `canvas.draw`, `crtalo.workspace.begin`, `layout.row`.
    pub js: String,
    pub group: Group,
    /// One line: the registry's own description for tools, the hand-written line for the rest.
    pub summary: String,
    /// The arguments as a sentence, from the registry's schema.
    pub arguments: String,
    /// Where the function works (headless drawing runs, editor and live runs, service-level runs).
    pub works: String,
    /// `read`, `edit`, `outside`, `pure` or `ends run`.
    pub effect: &'static str,
    /// A short JavaScript program that runs as written. Empty only when `untestable` is set and the
    /// example is still wanted (never: the parity test rejects an empty example).
    pub example: &'static str,
    /// Why the test environment cannot run this function, when it cannot.
    pub untestable: Option<&'static str>,
}

/// Each function's runnable example. A canvas or toolkit example runs on a drawing that already has two
/// boxes, `left` and `right`; a service example is a whole program of its own, and where it needs a
/// drawing it opens one (`<drawing>` stands for a drawing id the test supplies, and `<preview_token>`
/// for the token of a preview made on it).
const EXAMPLES: &[(&str, &str)] = &[
    // Drawing tools.
    ("canvas.get_state", "return canvas.state().canvas.total"),
    (
        "canvas.draw",
        "canvas.draw({ strokes: [{ group: 'tail', points: [[120, 300], [240, 180], [360, 300]], size: 3 }] }); return canvas.ids()",
    ),
    (
        "canvas.fill",
        "canvas.draw({ strokes: [{ group: 'box', points: [[100, 200], [220, 200], [220, 300], [100, 300]], closed: true }] }); canvas.fill({ region: ['box'], color: '#ffe08a' }); return canvas.ids()",
    ),
    (
        "canvas.letter",
        "canvas.letter({ text: 'Hello', at: [60, 260], size: 40, element_id: 'hello' }); return canvas.ids()",
    ),
    (
        "canvas.shapes",
        "canvas.shapes({ shapes: [{ id: 'web', kind: 'rect', at: [40, 200], box: [120, 60], label: 'Web' }, { id: 'api', kind: 'rect', at: [220, 200], box: [120, 60], label: 'API' }, { id: 'db', kind: 'rect', at: [400, 200], box: [120, 60], label: 'DB' }], arrows: [{ id: 'web-api', from: 'web', to: 'api', flow: { look: 'comet' } }, { id: 'api-db', from: 'api', to: 'db', flow: { look: 'comet', scenes: ['s2'] } }] }); canvas.scenes({ set: [{ id: 's2', at: [0, 0], box: [600, 400], label: 'Part 2' }] }); return canvas.ids()",
    ),
    (
        "canvas.stencils",
        "return canvas.stencils({ query: 'gateway', pack: 'bpmn', limit: 5 }).length",
    ),
    (
        "canvas.diagram",
        "canvas.shapes({ shapes: [{ id: 'users', kind: 'erd_table', at: [40, 200], label: 'Users', fields: [{ id: 'pk', name: 'id', type: 'uuid', key: 'PK' }] }] }); canvas.diagram({ tables: [{ id: 'users', title: 'Users', fields: [{ id: 'pk', name: 'id', type: 'uuid', key: 'PK' }, { name: 'email', type: 'text' }] }] }); return canvas.ids()",
    ),
    (
        "canvas.look",
        "canvas.look({ crop: 'drawing' }); return canvas.ids()",
    ),
    (
        "canvas.revise",
        "canvas.revise({ move: [{ ids: ['left'], by: [20, 0] }] }); return canvas.ids()",
    ),
    (
        "canvas.edit_content",
        "canvas.place({ markdown: '# Title', at: [40, 200], box: [300, 160], element_id: 'note' }); canvas.edit_content({ edits: [{ id: 'note', markdown: '# New title' }] }); return canvas.ids()",
    ),
    (
        "canvas.place",
        "canvas.place({ markdown: '# Notes', at: [40, 200], box: [300, 160] }); canvas.place({ uml_sequence: 'sequenceDiagram\\nparticipant A as Alice\\nparticipant B as Bob\\nA->>B: Hello', at: [40, 420] }); return canvas.ids()",
    ),
    (
        "canvas.pins",
        "canvas.pins({ pins: [{ at: [200, 200], note: 'Check this' }] }); return canvas.ids()",
    ),
    (
        "canvas.scenes",
        "canvas.scenes({ set: [{ id: 'overview', at: [0, 0], box: [600, 400], label: 'Overview' }] }); return canvas.ids()",
    ),
    (
        "canvas.picture",
        "const p = canvas.place({ image: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=', at: [40, 200], box: [120, 120] }); canvas.picture({ picture: p.ids[0], action: 'spotlight', rect: [40, 200, 60, 60] }); canvas.picture({ picture: p.ids[0], action: 'pixelate', rect: [40, 200, 30, 30], strength: 'strong' }); return canvas.ids()",
    ),
    (
        "canvas.callouts",
        "canvas.callouts({ callouts: [{ on: 'left', at: [1, 0.5], note: 'Start here' }] }); return canvas.ids()",
    ),
    ("canvas.stamps", "return canvas.stamps({})"),
    (
        "canvas.layout_align",
        "canvas.layout_align({ ids: ['left', 'right'], mode: 'top' }); return canvas.ids()",
    ),
    (
        "canvas.tidy",
        "canvas.tidy({ ids: ['left', 'right'] }); return canvas.ids()",
    ),
    (
        "canvas.inspect",
        "return canvas.inspect({ min_severity: 'blocking' }).summary",
    ),
    (
        "canvas.timeline_edit",
        "const p = canvas.place({ timeline: 'timeline\\nlane work Work\\ntrack ana #e03131 Ana\\n2008 start ana work First job', at: [40, 200] }); canvas.timeline_edit({ element_id: p.ids[0], ops: [{ op: 'add_event', statement: '2012 event ana Promotion' }] }); return canvas.ids()",
    ),
    (
        "canvas.chart_edit",
        "canvas.place({ chart: { type: 'bar', categories: ['A', 'B'], series: [{ name: 'Sales', values: [3, 5] }] }, at: [40, 200], box: [400, 300], element_id: 'chart' }); canvas.chart_edit({ element_id: 'chart', ops: [{ op: 'set_value', series: 'Sales', category: 'A', value: 4 }] }); return canvas.ids()",
    ),
    (
        "canvas.diagram_edit",
        "const p = canvas.place({ diagram: { lang: 'mermaid', text: 'flowchart LR\\n  A[Start] --> B[End]' }, at: [40, 200], box: [400, 240], element_id: 'flow' }); canvas.diagram_edit({ element_id: 'flow', text: 'flowchart LR\\n  A[Start] --> B[End]\\n  B --> C[Done]', direction: 'down' }); return canvas.ids()",
    ),
    (
        "canvas.uml_edit",
        "canvas.shapes({ shapes: [{ id: 'Order', kind: 'uml_class', at: [100, 100], uml: { name: 'Order', kind: 'class', attributes: ['- id: OrderId'], operations: ['+ place(): void'] } }] }); canvas.uml_edit({ element_id: 'Order', add_attribute: '- total: Money' }); return canvas.ids()",
    ),
    (
        "canvas.sequence_edit",
        "canvas.place({ uml_sequence: 'sequenceDiagram\\nparticipant A as Alice\\nparticipant B as Bob\\nA->>B: Hello', at: [600, 200], element_id: 'seq' }); canvas.sequence_edit({ element_id: 'seq', add_message: { from: 'B', to: 'A', label: 'Hi', kind: 'reply' } }); return canvas.ids()",
    ),
    (
        "canvas.diagram_source",
        "return canvas.diagram_source({ ids: ['left', 'right'], lang: 'd2' }).text",
    ),
    (
        "canvas.components",
        "return canvas.components({ op: 'list' })",
    ),
    (
        "canvas.finish",
        "canvas.shapes({ shapes: [{ id: 'title', kind: 'text', at: [40, 40], box: [300, 60], label: 'Title' }] }); return canvas.finish({ summary: 'Title added' })",
    ),
    (
        "canvas.generate_image",
        "return canvas.generate_image({ prompt: 'a cat' })",
    ),
    (
        "canvas.set_mode",
        "return canvas.set_mode({ mode: 'diagram' })",
    ),
    (
        "canvas.auto_layout",
        "canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [120, 60] }, { id: 'b', kind: 'rect', at: [300, 200], box: [120, 60] }], arrows: [{ id: 'ab', from: 'a', to: 'b' }] }); return canvas.auto_layout({ preview: true, kind: 'graph' })",
    ),
    // Shorthands.
    (
        "canvas.erase",
        "canvas.erase({ ids: ['left'] }); return canvas.ids()",
    ),
    ("canvas.state", "return canvas.state().canvas.total"),
    ("canvas.element", "return canvas.element('left') !== null"),
    ("canvas.ids", "return canvas.ids()"),
    (
        "canvas.query",
        "return canvas.query({ kind: 'rect', projection: 'ids' })",
    ),
    // Merges (docs/next/merge-drawings.md section 9).
    (
        "canvas.merge.begin",
        "canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); return canvas.merge.begin({ from: { path: '<import file>' } })",
    ),
    (
        "canvas.merge.look",
        "canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.look({ hunk: 1 })",
    ),
    (
        "canvas.merge.resolve",
        "canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); const pick = await crtalo.ask({ question: 'Keep ours or take theirs for hunk 1?', options: ['ours', 'theirs'] }); canvas.merge.resolve({ hunk: 1, take: pick.action === 'theirs' ? 'theirs' : 'ours' }); return pick",
    ),
    (
        "canvas.merge.status",
        "canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.status()",
    ),
    (
        "canvas.merge.apply",
        "canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.apply({ unresolved: 'ours' })",
    ),
    (
        "canvas.merge.abort",
        "canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.abort()",
    ),
    (
        "crtalo.merge.analyze",
        "return crtalo.merge.analyze({ ours: '<drawing>', theirs: '<drawing>' })",
    ),
    (
        "crtalo.share.create",
        "const d = crtalo.open({ title: 'Share', size: [800, 600] }); return crtalo.share.create({ id: d.id, web: true, tunnel: true, wait_ms: 5000 })",
    ),
    (
        "crtalo.share.list",
        "const d = crtalo.open({ title: 'Share list', size: [800, 600] }); crtalo.share.create({ id: d.id }); return crtalo.share.list({ id: d.id })",
    ),
    (
        "crtalo.share.link",
        "const d = crtalo.open({ title: 'Share link', size: [800, 600] }); const made = crtalo.share.create({ id: d.id, web: true, tunnel: true, wait_ms: 5000 }); return crtalo.share.link({ id: d.id, link: made.link_id, wait_ms: 5000 })",
    ),
    (
        "crtalo.share.pause",
        "const d = crtalo.open({ title: 'Share pause', size: [800, 600] }); crtalo.share.create({ id: d.id }); return crtalo.share.pause({ id: d.id })",
    ),
    (
        "crtalo.share.resume",
        "const d = crtalo.open({ title: 'Share resume', size: [800, 600] }); crtalo.share.create({ id: d.id }); crtalo.share.pause({ id: d.id }); return crtalo.share.resume({ id: d.id })",
    ),
    (
        "crtalo.share.revoke",
        "const d = crtalo.open({ title: 'Share revoke', size: [800, 600] }); const made = crtalo.share.create({ id: d.id }); crtalo.share.revoke({ id: d.id, link: made.link_id }); return crtalo.share.list({ id: d.id })",
    ),
    (
        "crtalo.share.disable_web",
        "const d = crtalo.open({ title: 'Share web off', size: [800, 600] }); crtalo.share.create({ id: d.id, web: true }); return crtalo.share.disable_web({ id: d.id })",
    ),
    // Validation toolkit.
    (
        "canvas.savepoint",
        "const sp = canvas.savepoint(); canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.restore(sp); return canvas.diff(sp)",
    ),
    (
        "canvas.restore",
        "const sp = canvas.savepoint(); canvas.erase({ ids: ['right'] }); canvas.restore(sp); return canvas.ids()",
    ),
    (
        "canvas.diff",
        "const sp = canvas.savepoint(); canvas.shapes({ shapes: [{ id: 'extra', kind: 'rect', at: [40, 200], box: [120, 60] }] }); return canvas.diff(sp)",
    ),
    (
        "canvas.applyFixes",
        "canvas.shapes({ shapes: [{ id: 'tiny', kind: 'rect', at: [40, 200], box: [160, 30], label: 'Quarterly results', font_size: 40 }] }); const r = canvas.inspect({ min_severity: 'blocking' }); return canvas.applyFixes(r.findings, { codes: ['text_clipped'] })",
    ),
    (
        "canvas.score",
        "return canvas.score({ weights: { blocking: 10, warning: 2 } }).score",
    ),
    (
        "canvas.expect",
        "return canvas.expect({ checks: [{ check: 'ids_exist', ids: ['left', 'right'] }] }).passed",
    ),
    (
        "canvas.spec.set",
        "canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['left'] }] }); return canvas.spec.check().passed",
    ),
    (
        "canvas.spec.get",
        "canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['left'] }] }); return canvas.spec.get()",
    ),
    (
        "canvas.spec.check",
        "canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['left'] }] }); return canvas.spec.check().passed",
    ),
    (
        "canvas.graph",
        "const g = canvas.graph(); return { orphans: g.orphans, cycles: g.cycles }",
    ),
    ("canvas.texts", "return canvas.texts().map(t => t.text)"),
    (
        "canvas.pixels",
        "return canvas.pixels({ crop: 'drawing' }).coverage",
    ),
    (
        "canvas.handoff",
        "return canvas.handoff({ question: 'Shrink the labels, or widen the page?', findings: [], tried: ['wrap at three lines'] })",
    ),
    (
        "canvas.validate",
        "return canvas.validate('shapes', { shapes: [{ id: 'probe', kind: 'rect', at: [0, 0], box: [80, 40] }] }).ok",
    ),
    ("canvas.help", "return canvas.help('shapes').name"),
    // Service functions. Each program stands alone; a drawing it needs it opens itself.
    (
        "crtalo.open",
        "return crtalo.open({ title: 'Fox', brief: 'an orange fox with brown socks', size: [800, 600] })",
    ),
    ("crtalo.list", "return crtalo.list({ limit: 5 })"),
    (
        "crtalo.import_copy",
        "return crtalo.import_copy({ path: '<import file>' })",
    ),
    (
        "crtalo.create_drawing",
        "return crtalo.create_drawing({ plan: { title: 'Box', elements: [{ id: 'box', kind: 'rect', x: 40, y: 40, w: 160, h: 90, label: 'Box' }] } })",
    ),
    (
        "crtalo.job",
        "const made = crtalo.create_drawing({ plan: { title: 'Job', elements: [{ id: 'a', kind: 'rect', x: 40, y: 40, w: 160, h: 90, label: 'A' }] } }); return crtalo.job({ job_id: made.id })",
    ),
    (
        "crtalo.wait",
        "const d = crtalo.open({ title: 'Wait' }); return crtalo.wait({ id: d.id, seconds: 1 })",
    ),
    (
        "crtalo.export",
        "const d = crtalo.open({ title: 'Export', size: [800, 600] }); return crtalo.export({ id: d.id, format: 'png', width: 400 })",
    ),
    ("crtalo.voices", "return crtalo.voices()"),
    (
        "crtalo.narration_plan",
        "return crtalo.narration_plan({ id: '<drawing>' })",
    ),
    (
        "crtalo.open_in_editor",
        "const d = crtalo.open({ title: 'Editor' }); return crtalo.open_in_editor({ id: d.id })",
    ),
    (
        "crtalo.preview.apply",
        "return crtalo.preview.apply({ id: '<drawing>', preview_token: '<preview_token>' })",
    ),
    (
        "crtalo.preview.discard",
        "return crtalo.preview.discard({ id: '<drawing>', preview_token: '<preview_token>' })",
    ),
    ("crtalo.stamps", "return crtalo.stamps()"),
    ("crtalo.packs", "return crtalo.packs().packs.length"),
    (
        "crtalo.stamp_add",
        "return crtalo.stamp_add({ id: '<drawing>', ids: ['left'], name: 'Box' })",
    ),
    (
        "crtalo.skill",
        "return crtalo.skill({file: 'hand-drawing.md', section: 'brushes-and-hands'})",
    ),
    ("crtalo.style", "return crtalo.style()"),
    ("crtalo.styles.list", "return crtalo.styles.list()"),
    (
        "crtalo.styles.set_default",
        "return crtalo.styles.set_default({ slug: 'example' })",
    ),
    (
        "crtalo.styles.compile",
        "return crtalo.styles.compile({ slug: 'example', ai: false })",
    ),
    (
        "crtalo.styles.create",
        "return crtalo.styles.create({ name: 'Ink Sketch', from: 'default' })",
    ),
    (
        "crtalo.styles.open",
        "return crtalo.styles.open({ slug: 'example' })",
    ),
    ("crtalo.templates.list", "return crtalo.templates.list()"),
    (
        "crtalo.templates.create",
        "return crtalo.templates.create({ name: 'Sprint Retrospective', summary: 'Columns and action items' })",
    ),
    (
        "crtalo.templates.open",
        "return crtalo.templates.open({ slug: 'example' })",
    ),
    (
        "crtalo.templates.delete",
        "const t = crtalo.templates.create({ name: 'To Delete' }); return crtalo.templates.delete({ slug: t.slug })",
    ),
    (
        "crtalo.documents.discard",
        "return crtalo.documents.discard({ ticket: 'no-such-ticket' })",
    ),
    (
        "crtalo.documents.inspect",
        "return crtalo.documents.inspect({ id: '<drawing>', path: '<import file>' })",
    ),
    (
        "crtalo.documents.status",
        "const t = crtalo.documents.inspect({ id: '<drawing>', path: '<import file>' }); return crtalo.documents.status({ ticket: t.ticket, limit: 10 })",
    ),
    (
        "crtalo.documents.prepare",
        "const t = crtalo.documents.inspect({ id: '<drawing>', path: '<import file>' }); return crtalo.documents.prepare({ ticket: t.ticket, selection: [1, 3], options: { conversion: 'editable', scenes: true } })",
    ),
    (
        "canvas.documents",
        "return canvas.documents({ op: 'import', plan: '<plan id>', columns: 2 })",
    ),
    (
        "crtalo.workspace.begin",
        "const d = crtalo.open({ title: 'Workspace', size: [800, 600] }); return crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] })",
    ),
    (
        "crtalo.workspace.commit",
        "const d = crtalo.open({ title: 'Commit', size: [800, 600] }); const ws = crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.commit(ws.workspace)",
    ),
    (
        "crtalo.workspace.discard",
        "const d = crtalo.open({ title: 'Discard', size: [800, 600] }); const ws = crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.discard(ws.workspace)",
    ),
    (
        "crtalo.workspace.list",
        "const d = crtalo.open({ title: 'List', size: [800, 600] }); crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.list({ id: d.id })",
    ),
    (
        "crtalo.workspace.status",
        "const d = crtalo.open({ title: 'Status', size: [800, 600] }); const ws = crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.status(ws.workspace)",
    ),
    (
        "crtalo.jobs.script",
        "const d = crtalo.open({ title: 'Job', size: [800, 600] }); const job = crtalo.jobs.script({ id: d.id, revision: d.revision, code: \"canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [40, 40], box: [120, 60] }] }); return canvas.ids()\" }); return crtalo.wait({ id: job.job, seconds: 10 })",
    ),
    (
        "crtalo.jobs.cancel",
        "const d = crtalo.open({ title: 'Cancel', size: [800, 600] }); const job = crtalo.jobs.script({ id: d.id, revision: d.revision, max_seconds: 60, code: \"for (let i = 0; i < 100000; i++) canvas.ids()\" }); return crtalo.jobs.cancel(job.job)",
    ),
    (
        "crtalo.jobs.list",
        "const d = crtalo.open({ title: 'Jobs', size: [800, 600] }); return crtalo.jobs.list({ id: d.id })",
    ),
    (
        "crtalo.recipes.save",
        "return crtalo.recipes.save({ name: 'Row of boxes', description: 'Boxes in a row', replace: true, params: { count: { type: 'integer', default: 2, min: 1, max: 5 } }, code: \"for (let i = 0; i < params.count; i++) canvas.shapes({ shapes: [{ id: 'box' + i, kind: 'rect', at: [i * 100, 0], box: [80, 50] }] }); return params.count\" })",
    ),
    (
        "crtalo.recipes.list",
        "crtalo.recipes.save({ name: 'Row of boxes', params: {}, code: 'return 1', replace: true }); return crtalo.recipes.list()",
    ),
    (
        "crtalo.recipes.get",
        "crtalo.recipes.save({ name: 'Row of boxes', params: {}, code: 'return 1', replace: true }); return crtalo.recipes.get('Row of boxes')",
    ),
    (
        "crtalo.recipes.delete",
        "crtalo.recipes.save({ name: 'Row of boxes', params: {}, code: 'return 1', replace: true }); return crtalo.recipes.delete('Row of boxes')",
    ),
    (
        "crtalo.recipes.run",
        "const d = crtalo.open({ title: 'Recipe', size: [800, 600] }); crtalo.recipes.save({ name: 'Row of boxes', replace: true, params: { count: { type: 'integer', default: 2, min: 1, max: 5 } }, code: \"for (let i = 0; i < params.count; i++) canvas.shapes({ shapes: [{ id: 'box' + i, kind: 'rect', at: [i * 100, 0], box: [80, 50] }] }); return params.count\" }); return crtalo.recipes.run({ id: d.id, revision: d.revision, name: 'Row of boxes', params: { count: 3 } })",
    ),
    (
        "crtalo.ask",
        "canvas.shapes({ shapes: [{ id: 'maybe', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Maybe' }] }); const answer = await crtalo.ask({ question: 'Keep the Maybe box?', options: ['keep', 'drop'] }); if (answer.action === 'drop') canvas.erase({ ids: ['maybe'] }); return answer",
    ),
    ("crtalo.runs.list", "return crtalo.runs.list({})"),
    ("crtalo.help", "return crtalo.help('progress').name"),
    (
        "crtalo.progress",
        "return crtalo.progress({ note: 'halfway', look: false })",
    ),
    // Layout helpers.
    (
        "layout.row",
        "return layout.row({ count: 3, at: [40, 40], size: [120, 60], gap: 20 })",
    ),
    (
        "layout.column",
        "return layout.column({ count: 3, at: [40, 40], size: [120, 60], gap: 20 })",
    ),
    (
        "layout.grid",
        "return layout.grid({ count: 6, cols: 3, at: [40, 40], size: [120, 60], gap: [20, 20] })",
    ),
    (
        "layout.center",
        "return layout.center({ box: [120, 60], in: [0, 0, 800, 600] })",
    ),
    (
        "layout.stack",
        "return layout.stack({ sizes: [[120, 60], [120, 80]], at: [40, 40], gap: 16 })",
    ),
    (
        "layout.wrap",
        "return layout.wrap({ sizes: [[120, 60], [120, 60], [120, 60]], at: [0, 0], gap: 16, width: 300 })",
    ),
    (
        "layout.distribute",
        "return layout.distribute({ sizes: [[100, 50], [100, 50], [100, 50]], in: [0, 0, 600, 50], gap: 10 })",
    ),
    (
        "layout.fit",
        "return layout.fit({ box: [200, 100], in: [0, 0, 400, 400], mode: 'contain' })",
    ),
    (
        "layout.flow",
        "return layout.flow({ nodes: ['a', 'b', 'c'], edges: [['a', 'b'], ['b', 'c']], at: [0, 0], gap: 40, direction: 'lr' })",
    ),
    (
        "layout.tree",
        "return layout.tree({ nodes: ['root', 'a', 'b'], edges: [['root', 'a'], ['root', 'b']], root: 'root' })",
    ),
    (
        "layout.graph",
        "return layout.graph({ nodes: ['a', 'b'], edges: [['a', 'b']] })",
    ),
    (
        "layout.radial",
        "return layout.radial({ nodes: ['hub', 'a', 'b', 'c'], edges: [['hub', 'a'], ['hub', 'b'], ['hub', 'c']], root: 'hub' })",
    ),
    (
        "layout.measureText",
        "return layout.measureText({ text: 'Node a label', size: 14, width: 60 })",
    ),
    (
        "layout.avoidCollisions",
        "return layout.avoidCollisions({ rects: [{ at: [0, 0], box: [100, 50] }, { at: [20, 20], box: [100, 50] }], obstacles: [{ at: [0, 0], box: [100, 50] }], gap: 8 })",
    ),
    (
        "layout.routeOrthogonal",
        "return layout.routeOrthogonal({ from: [0, 0], to: [300, 200], obstacles: [{ at: [100, 0], box: [80, 80] }], clearance: 10 })",
    ),
];

/// The functions the test environment cannot run, each with the reason. The parity test asserts the reason
/// is present and non-empty, so nothing is skipped without saying why.
const UNTESTABLE: &[(&str, &str)] = &[
    (
        "canvas.documents",
        "Its plan comes from crtalo.documents.prepare in a service started with --import-root and a source file. The production backend, preview import and reference/import paths are tested end to end with the Smart Import fixture bytes in headless/service_documents_tests.rs.",
    ),
    (
        "crtalo.documents.inspect",
        "It admits a file from the service's --import-root, which this example run does not configure. Admission, probing and the production reader are tested with the Smart Import fixture bytes in headless/service_documents_tests.rs.",
    ),
    (
        "crtalo.documents.status",
        "It reads a probe ticket from a service started with --import-root. The probe and ticket lifecycle are tested with the production backend in headless/service_documents_tests.rs.",
    ),
    (
        "crtalo.documents.prepare",
        "It converts a probed ticket from a service started with --import-root. Preparation with the production reader is tested with the Smart Import fixture bytes in headless/service_documents_tests.rs.",
    ),
    (
        "canvas.merge.look",
        "It renders a picture of three drawings through the service's renderer process, which the test binary cannot be. The merge it looks at is run by the other merge examples; its picture is checked by merge_calls_tests.rs where the renderer is available.",
    ),
    (
        "canvas.generate_image",
        "Only the editor agent's run may generate an image, and a headless drawing refuses it. The test environment has no image model. The editor's scoped runner tests (`scoped_script.rs`) run it with a test picture.",
    ),
    (
        "canvas.set_mode",
        "Only the editor agent's run and live runs may change the working mode, and a headless drawing refuses it. No test runs it yet: the scoped runner's tests cover its gates, not this function.",
    ),
    (
        "crtalo.export",
        "The picture is written by a child of the running binary (`--export`), and this test binary cannot be that child. tests/script_surface.rs runs the export end to end, through the script tool.",
    ),
    (
        "crtalo.open_in_editor",
        "It opens the drawing in the Crtalo app's window, and the test environment has no window to open.",
    ),
];

/// Functions whose picture the service renders in a renderer child process, which the test process cannot
/// provide. The test suite runs these on a drawing draft through the script engine, with the test host
/// answering the picture in place of the renderer. Everything else runs through the service.
pub(crate) const DRAFT_RUN: &[(&str, &str)] = &[
    (
        "canvas.look",
        "Its picture is rendered by the renderer child, so the suite runs it on a draft with the test host's picture.",
    ),
    (
        "canvas.pixels",
        "It measures a rendered picture, so the suite runs it on a draft with the test host's picture.",
    ),
];

/// Functions whose example pauses the run. The test suite answers the pause on each engine: it expects the waiting
/// answer, then resumes the run with a canned answer and asserts the resumed run ends ok with that answer.
pub(crate) const PAUSES: &[(&str, &str)] = &[
    (
        "crtalo.ask",
        "The example waits, and the test suite resumes it with {action: 'keep'}.",
    ),
    (
        "canvas.merge.resolve",
        "The example waits for a choice, and the test suite resumes it with {action: 'keep'}.",
    ),
];

/// The registry operations that are not bound to a script function, each with its reason and, when a
/// function replaces it, that function. A registry operation absent from here must have a binding.
pub(crate) const UNBOUND: &[(&str, &str, Option<&str>)] = &[
    (
        "canvas_get_state",
        "A legacy editor tool, reached only through the editor's own dispatch.",
        Some("canvas.get_state"),
    ),
    (
        "canvas_layout_align",
        "A legacy editor tool, reached only through the editor's own dispatch.",
        Some("canvas.layout_align"),
    ),
    (
        "canvas_apply_patch",
        "A legacy editor tool, reached only through the editor's own dispatch. Scripts edit with canvas.revise and canvas.shapes.",
        Some("canvas.revise"),
    ),
    (
        "tool_reference",
        "Its reference is canvas.help(), which reads the same schemas from inside a program.",
        Some("canvas.help"),
    ),
];

/// The first sentence of a description, as one line.
fn first_sentence(text: &str) -> String {
    text.split(". ")
        .next()
        .unwrap_or(text)
        .trim_end_matches('.')
        .to_owned()
}

/// The example registered for a function, or an empty string when none is (the parity test rejects that).
fn example_for(js: &str) -> &'static str {
    EXAMPLES
        .iter()
        .find(|(name, _)| *name == js)
        .map(|(_, example)| *example)
        .unwrap_or("")
}

/// The reason a function runs on a draft in the test suite instead of through the service, if one is given.
pub(crate) fn draft_reason(js: &str) -> Option<&'static str> {
    DRAFT_RUN
        .iter()
        .find(|(name, _)| *name == js)
        .map(|(_, reason)| *reason)
}

/// The reason a function cannot run in the test environment, if one is given.
fn untestable_reason(js: &str) -> Option<&'static str> {
    UNTESTABLE
        .iter()
        .find(|(name, _)| *name == js)
        .map(|(_, reason)| *reason)
}

/// The mode names in a mode mask.
fn mode_names(bits: u8) -> Vec<&'static str> {
    [
        (MODE_DRAW, "draw"),
        (MODE_ANNOTATE, "annotate"),
        (MODE_DIAGRAM, "diagram"),
        (MODE_TIDY, "tidy"),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .map(|(_, name)| name)
    .collect()
}

/// Where a drawing tool works, from its profiles and its live modes.
fn works_for_tool(entry: &Entry) -> String {
    let mut places = Vec::new();
    if entry.profiles.contains(&Profile::Headless) {
        places.push("headless drawing runs".to_owned());
    }
    if entry.profiles.contains(&Profile::Editor) {
        places.push("editor agent runs".to_owned());
    }
    if entry.profiles.contains(&Profile::Live) {
        let modes = if entry.modes == MODE_ALL || entry.modes == 0 {
            "every mode".to_owned()
        } else {
            mode_names(entry.modes).join(", ")
        };
        places.push(format!("live window runs ({modes})"));
    }
    if places.is_empty() {
        "no run".to_owned()
    } else {
        places.join("; ")
    }
}

/// The service functions an editor or live (scoped) run answers, as `ScopedScriptSession::service` does.
const SCOPED_READS: &[&str] = &[
    "skill",
    "style",
    "styles.list",
    "templates.list",
    "packs",
    "help",
    "progress",
];

/// The one-line summary of `crtalo.skill`, which pages: the registry's own line does not name the paging.
const SKILL_SUMMARY: &str = "Reads one file of the Crtalo skill, or one markdown section of it, as text. Answers file, text, section (its title and level, or null), offset, end, file_bytes, total_bytes, paged and next_offset. A read returns at most 24 KiB: when next_offset is not null, call again with {file, offset: next_offset} (and the same section) until it is null.";

/// Where a service function works: an outside effect only in a service-level run.
fn works_for_service(function: &ServiceFn) -> &'static str {
    if function.js == "ask" {
        return "drawing, workspace and background runs on either engine; an editor or window run, a service-level run, a preview and a stale-revision run refuse it";
    }
    // The four reads an editor or live (scoped) run answers, besides every headless run: `scoped_script.rs` `service`.
    if SCOPED_READS.contains(&function.js) {
        return "service-level runs, headless drawing runs, and editor and live window runs";
    }
    match function.effect {
        Effect::Outside => "service-level runs only: a drawing run refuses it",
        Effect::ReadOnly => "service-level runs and drawing runs",
    }
}

/// The argument names and types of a schema, as one sentence. `skip` leaves out names the JavaScript
/// form does not take (`id` and `revision`, `op`, `discard`).
fn arguments_of(schema: &Value, skip: &[&str]) -> String {
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return "none".to_owned();
    };
    let parts: Vec<String> = properties
        .iter()
        .filter(|(name, _)| !skip.contains(&name.as_str()))
        .map(|(name, spec)| {
            let kind = match spec.get("type") {
                Some(Value::String(one)) => one.clone(),
                Some(Value::Array(many)) => many
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" or "),
                _ => "value".to_owned(),
            };
            let mark = if required.contains(&name.as_str()) {
                ", required"
            } else {
                ""
            };
            format!("`{name}` ({kind}{mark})")
        })
        .collect();
    if parts.is_empty() {
        "none".to_owned()
    } else {
        parts.join(", ")
    }
}

/// The effect of a validation toolkit function, as the sheet names it.
fn check_effect(name: &str) -> &'static str {
    match name {
        "restore" | "applyFixes" | "spec.set" | "merge.begin" | "merge.resolve" | "merge.apply"
        | "merge.abort" | "documents" => "edit",
        "handoff" => "ends run",
        _ => "read",
    }
}

/// One line for a shorthand, which the registry does not describe.
fn shorthand_summary(name: &str) -> &'static str {
    match name {
        "erase" => "Deletes elements by id, by group, or every element inside a rectangle.",
        "state" => "The drawing's state, as canvas.get_state gives it (the summary unless asked).",
        "element" => "One element by id, or null.",
        "ids" => "Every element id.",
        "query" => "Elements matching filters such as kind, group, text or region.",
        _ => "",
    }
}

/// The layout helper's one line.
fn layout_summary(name: &str) -> &'static str {
    match name {
        "row" => "Slots for count boxes in a row, left to right.",
        "column" => "Slots for count boxes in a column, top to bottom.",
        "grid" => "Slots for count boxes in a grid, row by row.",
        "center" => "One slot centred in a rectangle.",
        "stack" => "One slot per size, laid one after another.",
        "wrap" => "Slots packed into rows no wider than a width.",
        "distribute" => "Slots spread first to last with equal gaps inside a rectangle.",
        "fit" => "One slot: a box scaled into a rectangle and centred.",
        "flow" => "Positions for a flow of nodes and edges, left to right or top to bottom.",
        "tree" => "Positions for a tree from a root.",
        "graph" => "Positions for a layered graph of nodes and edges.",
        "radial" => "Positions for nodes around a root.",
        "measureText" => "The renderer's own width and height for a label.",
        "avoidCollisions" => "Rectangles pushed straight down past whatever they overlap.",
        "routeOrthogonal" => "An axis-aligned route between two points around obstacles.",
        _ => "",
    }
}

/// Every function of the sheet, in the order it is written: canvas tools, shorthands, the validation
/// toolkit, service functions, then layout helpers.
pub(crate) fn operations() -> Vec<Operation> {
    let mut out = Vec::new();
    for name in registry::script_names() {
        let entry = registry::find(name).expect("a script name is a registered tool");
        let def = (entry.schema)(Profile::Headless);
        let js = format!("canvas.{name}");
        out.push(Operation {
            example: example_for(&js),
            untestable: untestable_reason(&js),
            js,
            group: Group::Canvas,
            summary: first_sentence(def.description),
            arguments: arguments_of(&def.schema, &["id", "revision"]),
            works: works_for_tool(entry),
            effect: if def.read_only { "read" } else { "edit" },
        });
    }
    for name in registry::SCRIPT_EXTRAS {
        let js = format!("canvas.{name}");
        out.push(Operation {
            example: example_for(&js),
            untestable: untestable_reason(&js),
            js,
            group: Group::Shorthand,
            summary: shorthand_summary(name).to_owned(),
            arguments: "as the tool it names, or none".to_owned(),
            works: "drawing runs (headless, editor and live)".to_owned(),
            effect: if *name == "erase" { "edit" } else { "read" },
        });
    }
    for function in registry::SCRIPT_FUNCTIONS {
        let js = format!("canvas.{}", function.name);
        out.push(Operation {
            example: example_for(&js),
            untestable: untestable_reason(&js),
            js,
            group: Group::Check,
            summary: function.summary.to_owned(),
            arguments: check_arguments(function.name).to_owned(),
            works: "drawing runs (headless, editor and live)".to_owned(),
            effect: check_effect(function.name),
        });
    }
    for function in registry::SERVICE_FUNCTIONS {
        let js = format!("crtalo.{}", function.js);
        let entry = registry::find(function.tool);
        let arguments = match entry {
            // Jobs and recipes answer through the script tool, whose arguments are its own.
            _ if function.js == "ask" => {
                "`question` (string, required), `crops` (as canvas.handoff takes them), `findings`, `options`, `ttl_minutes` (1 to 1440; default 30)".to_owned()
            }
            _ if function.js == "runs.list" => "`id` (a drawing id, or all drawings)".to_owned(),
            _ if function.js == "help" => "an optional tool or function name".to_owned(),
            _ if function.js == "progress" => {
                "`{note}` (string) and `look` (boolean); a no-op in a non-background run".to_owned()
            }
            _ if function.js == "documents.inspect" => "`id` (a drawing id) and `path` (an absolute file in the service's import folder)".to_owned(),
            _ if function.js == "documents.status" => "`ticket`, and optional `offset` and `limit` (1 to 100)".to_owned(),
            _ if function.js == "documents.prepare" => "`ticket`, `selection` (1-based unit ordinals) and optional `options` (`conversion`, `scenes`, `notes`)".to_owned(),
            _ if function.js == "documents.discard" => "`ticket`".to_owned(),
            _ if function.js == "templates.list" => "none".to_owned(),
            _ if function.js == "packs" => "none".to_owned(),
            _ if function.js == "templates.create" => "{name (string, required), from (string), summary (string)}".to_owned(),
            _ if function.js == "templates.open" => "{slug (string, required)}".to_owned(),
            _ if function.js == "templates.delete" => "{slug (string, required)}".to_owned(),
            _ if function.js == "skill" => {
                "`file` (string, required; a path from the skill such as `hand-drawing.md`), or the path as text alone; optional `section` (string: a heading's title or its slug, such as `brushes-and-hands`, read up to the next heading of the same or a higher level, outside code fences) and optional `offset` (integer, a previous `next_offset`, counted inside the section when one is named)".to_owned()
            }
            _ if function.js == "style" => {
                "a slug as text, or `{slug}` (string, optional); none gives the default style".to_owned()
            }
            _ if function.js == "styles.list" => "none".to_owned(),
            _ if function.js == "styles.compile" => {
                "`{slug}` (string, required, as styles.list names it) and optional `ai` (boolean; false skips the AI pass)".to_owned()
            }
            _ if function.js == "styles.create" => {
                "`{name}` (string, required) and optional `from` (string: `default` or another style's slug)".to_owned()
            }
            _ if function.js == "styles.open" => {
                "`{slug}` (string, required); the built-in default cannot be opened".to_owned()
            }
            _ if function.js == "styles.set_default" => "`{slug}` (string, required)".to_owned(),
            _ if function.js == "jobs.script" => {
                "`{id}` (a drawing id, required) and `revision`, with `code` or `recipe` and the other script arguments; the job always runs in the background".to_owned()
            }
            _ if function.js == "jobs.cancel" => {
                "the job id as text, or `{job}` (string, required), as jobs.script or jobs.list answered it".to_owned()
            }
            _ if function.js == "jobs.list" => {
                "optional `id` (a drawing id); none lists every drawing's jobs, newest first, at most 20".to_owned()
            }
            _ if function.js == "recipes.save" => {
                "`name` and `code` (strings, required), and optional `description` (string), `params` (schema), `test` (a drawing id) and `replace` (boolean)".to_owned()
            }
            _ if function.js == "recipes.list" => "none".to_owned(),
            _ if function.js == "recipes.get" || function.js == "recipes.delete" => {
                "the recipe's name as text, or `{name}` (string, required)".to_owned()
            }
            _ if function.js == "recipes.run" => {
                "`{name}` (string, required) and `id` and `revision`, with optional `params` and the other script arguments; the run is a background job".to_owned()
            }
            _ if function.js == "share.create" => {
                "`id` (a drawing id, required) and optional `access` ('view_only' default, or 'can_edit'), `web` and `tunnel` (booleans; tunnel needs web), `lifetime` ('1d', '7d' or '30d'), `label`, `max_guests`, `reuse` (default true) and `wait_ms` (0 to 120000)"
                    .to_owned()
            }
            _ if function.js == "share.list" => {
                "`id` (a drawing id, required)".to_owned()
            }
            _ if function.js == "share.link" => {
                "`id` (a drawing id, required), optional `link` (a link id of that drawing) and `wait_ms` (0 to 120000)".to_owned()
            }
            _ if function.js == "share.pause" || function.js == "share.resume" || function.js == "share.revoke" || function.js == "share.disable_web" => {
                "`id` (a drawing id, required) and optional `link` (a link id of that drawing)".to_owned()
            }
            _ if function.js == "merge.analyze" => {
                "`ours` and `theirs` (required), each a drawing id, or an absolute path to a `.rune-canvas.json` file in the import folder (paths need `--import-root`)".to_owned()
            }
            _ if function.tool == "script" => {
                unreachable!("every script-bound service function names its arguments: {}", function.js)
            }
            Some(entry) => {
                let def = (entry.schema)(Profile::Headless);
                let skip: &[&str] = match function.js.split('.').next() {
                    Some("workspace") => &["op"],
                    _ if function.tool == "apply_preview" => &["discard"],
                    _ => &[],
                };
                arguments_of(&def.schema, skip)
            }
            None => "none".to_owned(),
        };
        let effect = match function.effect {
            _ if function.js == "ask" => "pauses the run; nothing saved",
            Effect::ReadOnly => "read",
            Effect::Outside => "outside",
        };
        out.push(Operation {
            example: example_for(&js),
            untestable: untestable_reason(&js),
            summary: if function.js == "skill" {
                SKILL_SUMMARY.to_owned()
            } else {
                script_checks::service_summary(function)
            },
            js,
            group: Group::Service,
            arguments,
            works: works_for_service(function).to_owned(),
            effect,
        });
    }
    for name in ["row", "column", "grid", "center"]
        .into_iter()
        .chain(LAYOUT_NAMES.iter().copied())
    {
        let js = format!("layout.{name}");
        out.push(Operation {
            example: example_for(&js),
            untestable: untestable_reason(&js),
            js,
            group: Group::Layout,
            summary: layout_summary(name).to_owned(),
            arguments: "one options object (see scripting.md)".to_owned(),
            works: "any run: pure geometry, no revision".to_owned(),
            effect: "pure",
        });
    }
    out
}

/// The arguments of a validation toolkit function, as the sheet names them.
fn check_arguments(name: &str) -> &'static str {
    match name {
        "savepoint" | "diff" | "restore" => "a savepoint id from canvas.savepoint",
        "applyFixes" => "the findings of canvas.inspect, and options `{codes}`",
        "score" => "options `{weights}`",
        "expect" | "spec.set" => "`checks`, a list of checks",
        "spec.get" | "spec.check" | "graph" | "texts" => "none",
        "merge.begin" => {
            "`from` ({path} or {drawing}), `mode` (auto, separate or compare) and `auto_apply` (default true)"
        }
        "merge.look" | "merge.resolve" => "`hunk`, and for resolve `take` or `elements`",
        "merge.apply" => "optional `unresolved`: ours or theirs",
        "merge.status" | "merge.abort" => "none",
        "pixels" => "`crop` (and optional `max_px`)",
        "handoff" => "`question`, and optionally `crops`, `findings` and `tried`",
        "validate" => "a tool name and its arguments",
        "help" => "an optional tool or function name",
        "documents" => {
            "`op`: reference (`plan`, `unit`) or import (`plan`, optional `at`, `columns`, `on_frames`)"
        }
        _ => "see the function",
    }
}

/// The binding names of one registry entry: `canvas.<name>` for a tool that runs in a drawing, and the
/// service functions that answer through it.
pub(crate) fn bindings_of(entry: &Entry) -> Vec<String> {
    let mut names = Vec::new();
    if entry.script == ScriptBinding::Tool && entry.draft.is_some() {
        names.push(format!("canvas.{}", entry.name));
    }
    for function in registry::SERVICE_FUNCTIONS {
        if function.tool == entry.name {
            names.push(format!("crtalo.{}", function.js));
        }
    }
    names
}

/// Every registry operation with its binding, its place and its effect, one row each, in registry order.
/// An operation with no binding reads its reason from [`UNBOUND`].
fn parity_rows() -> Vec<String> {
    let mut rows = Vec::new();
    for entry in registry::ENTRIES {
        let bound = bindings_of(entry);
        let kind = if entry.legacy {
            "legacy editor tool"
        } else if bound.is_empty() {
            "not bound"
        } else if bound.iter().all(|b| b.starts_with("crtalo.")) {
            "service"
        } else {
            "tool"
        };
        if bound.is_empty() {
            let (reason, replaced) = match UNBOUND.iter().find(|(name, _, _)| *name == entry.name) {
                Some((_, reason, replaced)) => (*reason, *replaced),
                None => ("NOT BOUND AND NOT EXEMPT", None),
            };
            let replacement = replaced
                .map(|name| format!(" Replaced by `{name}`."))
                .unwrap_or_default();
            rows.push(format!(
                "| `{}` | {kind} | not bound: {reason}{replacement} | - | - |",
                entry.name
            ));
            continue;
        }
        let names: Vec<String> = bound.iter().map(|name| format!("`{name}`")).collect();
        let (works, effect) = match entry.draft {
            Some(_) if entry.script == ScriptBinding::Tool => {
                let def = (entry.schema)(Profile::Headless);
                (
                    works_for_tool(entry),
                    if def.read_only { "read" } else { "edit" }.to_owned(),
                )
            }
            _ => {
                // Several functions can answer through one tool (the script tool answers jobs, recipes, ask and
                // runs): the row names their effects when they agree, and otherwise says each one is in its section.
                let functions: Vec<&ServiceFn> = registry::SERVICE_FUNCTIONS
                    .iter()
                    .filter(|f| f.tool == entry.name)
                    .collect();
                let effect_of = |f: &ServiceFn| match f.js {
                    "ask" => "pauses the run; nothing saved",
                    _ => match f.effect {
                        Effect::ReadOnly => "read",
                        Effect::Outside => "outside",
                    },
                };
                let works: Vec<&str> = functions.iter().map(|f| works_for_service(f)).collect();
                let effects: Vec<&str> = functions.iter().map(|f| effect_of(f)).collect();
                let same = |list: &[&str]| list.iter().all(|item| *item == list[0]);
                let works = if same(&works) {
                    works[0].to_owned()
                } else {
                    "see each function's section".to_owned()
                };
                let effect = if same(&effects) {
                    effects[0].to_owned()
                } else {
                    "see each function's section".to_owned()
                };
                (works, effect)
            }
        };
        rows.push(format!(
            "| `{}` | {kind} | {} | {works} | {effect} |",
            entry.name,
            names.join(", ")
        ));
    }
    rows
}

/// The committed sheet's text: generated from the registry, so a test can compare it with the file.
pub(crate) fn markdown() -> String {
    let mut out = String::new();
    out.push_str("# Script functions\n\n");
    out.push_str("<!-- Generated from the registry by src/canvas_api/functions_doc.rs. Do not edit by hand: run CRTALO_REGEN_DOCS=1 cargo test --locked functions_md. -->\n\n");
    out.push_str("Every drawing action is a JavaScript function inside a `script` call. `canvas.<name>(args)` takes the arguments of the tool it names (without `id` and `revision`); `crtalo.<name>(args)` opens, exports, lists and reads things outside a drawing; `layout.<name>(...)` does geometry and draws nothing. Each example runs as written on both script engines, except where its section says the test suite runs it another way. Three placeholders stand for values a reader supplies: `<drawing>` is a drawing id, `<preview_token>` is the token of a preview made on that drawing (see scripting.md), and `<import file>` is the path of a drawing file in the import folder.\n\n");
    out.push_str("The sections are grouped as in the program: a drawing run (`canvas.*`) and a service-level run (`crtalo.*`) differ in what they may change, and the **Works in** line of each section says which. Read function-reference.md for each function's arguments in full.\n\n");
    out.push_str("## Registry parity\n\n");
    out.push_str("Each row is one registry operation and the function or functions that call it. A row marked `not bound` names the reason, and the test fails for any operation missing from this table.\n\n");
    out.push_str(
        "| Registry operation | Kind | JavaScript | Works in | Effect |\n|---|---|---|---|---|\n",
    );
    for row in parity_rows() {
        out.push_str(&row);
        out.push('\n');
    }
    out.push('\n');
    let ops = operations();
    let mut current: Option<Group> = None;
    for op in &ops {
        if current != Some(op.group) {
            out.push_str(&format!("## {}\n\n", op.group.heading()));
            current = Some(op.group);
        }
        out.push_str(&format!("### `{}`\n\n", op.js));
        out.push_str(&format!("{}.\n\n", op.summary.trim_end_matches('.')));
        out.push_str(&format!("- Arguments: {}\n", op.arguments));
        out.push_str(&format!("- Works in: {}\n", op.works));
        out.push_str(&format!("- Effect: {}\n\n", op.effect));
        out.push_str("```js\n");
        out.push_str(op.example);
        out.push_str("\n```\n\n");
        if let Some(reason) = op.untestable {
            out.push_str(&format!("_Not run by the test suite: {reason}_\n\n"));
        }
        if let Some((_, reason)) = PAUSES.iter().find(|(name, _)| *name == op.js) {
            out.push_str(&format!(
                "_Run by the test suite with a pause: {reason}_\n\n"
            ));
        }
        if let Some(reason) = draft_reason(&op.js) {
            out.push_str(&format!(
                "_Run on a drawing draft by the test suite: {reason}_\n\n"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_has_a_section_a_summary_and_either_an_example_or_a_reason() {
        for op in operations() {
            assert!(!op.summary.is_empty(), "{} has no summary", op.js);
            assert!(!op.example.is_empty(), "{} has no example", op.js);
            assert!(!op.works.is_empty(), "{} says nowhere it works", op.js);
        }
    }

    #[test]
    fn examples_and_reasons_name_real_functions() {
        let names: Vec<String> = operations().into_iter().map(|op| op.js).collect();
        for (name, _) in EXAMPLES {
            assert!(
                names.iter().any(|n| n == name),
                "example for unknown {name}"
            );
        }
        for (name, reason) in UNTESTABLE {
            assert!(names.iter().any(|n| n == name), "reason for unknown {name}");
            assert!(!reason.is_empty(), "{name} has an empty reason");
        }
        for (name, reason, replaced) in UNBOUND {
            assert!(!reason.is_empty(), "{name} has an empty reason");
            if let Some(target) = replaced {
                assert!(
                    names.iter().any(|n| n == target),
                    "{name} is replaced by unknown {target}"
                );
            }
        }
    }

    #[test]
    fn every_registry_operation_is_bound_or_exempt_with_a_reason() {
        for entry in registry::ENTRIES {
            if bindings_of(entry).is_empty() {
                assert!(
                    UNBOUND
                        .iter()
                        .any(|(name, reason, _)| *name == entry.name && !reason.is_empty()),
                    "{} is neither bound nor exempt",
                    entry.name
                );
            }
        }
    }

    #[test]
    fn the_sheet_is_the_generated_one_when_the_committed_file_is_current() {
        // The committed file is compared with the generator by the headless parity test; here only the
        // generator's own shape is checked, so this test needs no file.
        let text = markdown();
        assert!(text.starts_with("# Script functions"));
        assert!(text.contains("### `canvas.draw`"));
        assert!(text.contains("### `crtalo.open`"));
        assert!(text.contains("### `layout.row`"));
    }
}
