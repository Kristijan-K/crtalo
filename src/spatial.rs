//! A fast spatial index over one document's painted geometry.
//!
//! Every query in the editor starts with "which elements can this rectangle possibly touch?".
//! Answering that by scanning every element is what makes a 1,000-element drawing slow, and
//! rebuilding a hash map of ids for every such scan makes it slower still. A DocCache is built
//! once per document shape: it remembers each element's world box, its painted box (stroke width,
//! arrowheads, shadows and ink included), a uniform grid of those boxes, and the document's paint
//! order. Queries then look at a handful of cells instead of the whole document.
//!
//! The cache is kept per thread and bounded, keyed by a structural fingerprint of the document,
//! so the renderer, hit-testing, selection, snapping and the wheel can share one build per frame.
use crate::geometry::{self, Index};
use crate::scene::{
    Anchor, ChartData, CodeData, DiagramData, Document, Element, ImageData, LaneData, MarkdownData,
    Style, TableData, TimelineData,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Side of one square grid cell, in world units.
pub const CELL_SIZE: f32 = 256.0;

/// An element may occupy at most this many cells before it goes to the fallback list. Giant
/// frames, lanes and long arrows would otherwise be copied into thousands of cell buckets.
const MAX_CELLS: i64 = 32;

/// Caches kept at once per thread. A handful covers the editor's live document plus the one or
/// two documents a hover preview or an undo comparison may touch.
const CACHE_SLOTS: usize = 4;

/// A structural fingerprint of everything in a document that can change its painted geometry.
///
/// It is two independent 64-bit hashes over every element's id, kind, box, rotation, parent,
/// visibility, bindings, anchors, path data, ink settings and geometry-bearing data. Comparing it
/// costs a few microseconds for a thousand simple elements, and any added, removed, moved,
/// resized, rotated, hidden, re-bound or reordered element changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fingerprint {
    len: usize,
    version: u32,
    hash: u128,
}

/// A small, fast hash. Two lanes keep accidental collisions negligible while every word costs a
/// single multiply, so hashing a whole document stays far below the cost of rebuilding the grid.
struct Fp {
    a: u64,
    b: u64,
}

impl Fp {
    fn new() -> Self {
        Self {
            a: 0xcbf2_9ce4_8422_2325,
            b: 0x9e37_79b9_7f4a_7c15,
        }
    }

    fn word(&mut self, value: u64) {
        self.a = (self.a ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        self.b = (self.b ^ value.rotate_left(29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn u32(&mut self, value: u32) {
        self.word(value as u64);
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn opt_f32(&mut self, value: Option<f32>) {
        match value {
            Some(value) => {
                self.word(1);
                self.f32(value);
            }
            None => self.word(0),
        }
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.word(bytes.len() as u64);
        let (words, rest) = bytes.as_chunks::<8>();
        for chunk in words {
            self.word(u64::from_le_bytes(*chunk));
        }
        if !rest.is_empty() {
            let mut word = [0u8; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.word(u64::from_le_bytes(word) ^ (rest.len() as u64) << 56);
        }
    }

    fn string(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }

    fn opt_string(&mut self, text: Option<&str>) {
        match text {
            Some(text) => {
                self.word(1);
                self.string(text);
            }
            None => self.word(0),
        }
    }

    fn bool(&mut self, value: bool) {
        self.word(value as u64);
    }
}

/// The fingerprint of a document. Cheap to recompute and certain to change for every edit that
/// moves, sizes, reorders or re-binds what is drawn.
fn fingerprint(document: &Document) -> Fingerprint {
    #[cfg(test)]
    FINGERPRINTS.with(|n| n.set(n.get() + 1));
    let mut f = Fp::new();
    f.u32(document.version);
    f.word(document.elements.len() as u64);
    for e in &document.elements {
        hash_element(&mut f, e);
    }
    Fingerprint {
        len: document.elements.len(),
        version: document.version,
        hash: ((f.a as u128) << 64) | f.b as u128,
    }
}

fn hash_element(f: &mut Fp, e: &Element) {
    let Element {
        id,
        kind,
        x,
        y,
        w,
        h,
        label,
        style,
        points,
        bindings,
        connector,
        rotation,
        group: _,
        parent,
        pin,
        locked: _,
        hidden,
        author: _,
        stage: _,
        scene: _,
        component: _,
        style_ref: _,
        palette: _,
        brush,
        hand,
        smooth,
        closed,
        d,
        pressure,
        time_ms,
        tilt,
        image,
        code,
        table,
        markdown,
        lane,
        source: _,
        timeline,
        chart,
        diagram,
        shape,
        uml_class,
        uml_sequence,
        stencil,
        ports,
        link: _,
    } = e;
    f.string(id);
    f.string(kind);
    for value in [*x, *y, *w, *h, *rotation] {
        f.f32(value);
    }
    f.opt_string(label.as_deref());
    f.opt_string(parent.as_deref());
    f.bool(*hidden);
    f.bool(*pin);

    // Paths and ink: the exact points, the SVG source and the ink settings all shape what is
    // painted, so each is part of the fingerprint. Length plus endpoints is not enough: a point
    // dragged in the middle of a stroke moves paint without moving the box or the endpoints.
    f.word(points.len() as u64);
    for p in points {
        f.word((p[0].to_bits() as u64) | ((p[1].to_bits() as u64) << 32));
    }
    f.word(pressure.len() as u64);
    for v in pressure {
        f.f32(*v);
    }
    f.word(tilt.len() as u64);
    for t in tilt {
        f.f32(t[0]);
        f.f32(t[1]);
    }
    f.word(time_ms.len() as u64);
    for t in time_ms {
        f.u32(*t);
    }
    f.opt_string(d.as_deref());
    f.bool(*closed);
    f.opt_string(brush.map(|b| b.name()));
    f.opt_string(hand.map(|h| h.name()));
    f.bool(smooth.unwrap_or(true));

    let Style {
        stroke,
        fill,
        stroke_width,
        corner_radius,
        roughness,
        opacity,
        fill_style,
        fill_angle,
        dash,
        route,
        arrow_start,
        arrow_end,
        arrow_size,
        font,
        bold,
        italic,
        font_size,
        align,
        text_color,
        flow,
        effect,
        smart_grid,
        grid_step,
        line_spacing,
        clearance,
        avoid_crossings,
        pinned_segment,
        line_jump,
    } = style;
    f.f32(*stroke_width);
    f.string(stroke);
    f.string(fill);
    f.string(fill_style.name());
    f.opt_f32(*fill_angle);
    f.f32(*corner_radius);
    f.f32(*roughness);
    f.f32(*opacity);
    f.string(dash.name());
    f.string(route.name());
    f.bool(*smart_grid);
    f.f32(*grid_step);
    f.f32(*line_spacing);
    f.f32(*clearance);
    f.bool(*avoid_crossings);
    match pinned_segment {
        Some(segment) => {
            f.word(1);
            for point in segment {
                f.f32(point[0]);
                f.f32(point[1]);
            }
        }
        None => f.word(0),
    }
    f.string(line_jump.name());
    f.opt_string(arrow_start.map(|a| a.name()));
    f.opt_string(arrow_end.map(|a| a.name()));
    f.opt_f32(*arrow_size);
    f.opt_string(font.map(|font| font.name()));
    f.bool(*bold);
    f.bool(*italic);
    f.opt_f32(*font_size);
    f.opt_string(align.map(|align| align.name()));
    f.opt_string(text_color.as_deref());
    match flow {
        Some(flow) => {
            f.word(1);
            f.string(flow.look.name());
            f.f32(flow.speed);
            f.f32(flow.spacing);
            f.string(flow.direction.name());
            f.opt_string(flow.color.as_deref());
            f.opt_string(flow.end_color.as_deref());
            f.f32(flow.width_pulse);
            f.f32(flow.size);
            f.word(flow.scenes.len() as u64);
            for scene in &flow.scenes {
                f.string(scene);
            }
            f.f32(flow.delay);
        }
        None => f.word(0),
    }
    match effect {
        Some(effect) => {
            f.word(1);
            f.string(effect.kind.name());
            f.string(effect.trigger.name());
            f.f32(effect.speed);
            f.f32(effect.intensity);
            f.opt_string(effect.color.as_deref());
            f.opt_string(effect.end_color.as_deref());
            f.word(effect.scenes.len() as u64);
            for scene in &effect.scenes {
                f.string(scene);
            }
            f.f32(effect.delay);
        }
        None => f.word(0),
    }

    match bindings {
        Some(bindings) => {
            f.word(1);
            f.opt_string(bindings.start_id.as_deref());
            f.opt_string(bindings.end_id.as_deref());
            hash_anchor(f, bindings.start_anchor.as_ref());
            hash_anchor(f, bindings.end_anchor.as_ref());
        }
        None => f.word(0),
    }
    match connector {
        Some(extras) => {
            f.word(1);
            f.opt_string(extras.relation.map(|r| r.name()));
            f.opt_string(extras.start_label.as_deref());
            f.opt_string(extras.end_label.as_deref());
        }
        None => f.word(0),
    }

    if let Some(image) = image {
        let ImageData {
            asset,
            natural,
            crop,
            redact,
            obscure,
            alt,
            source: _,
            spotlight,
            trace: _,
            colors,
        } = image;
        f.word(1);
        f.string(asset);
        // A recoloured SVG draws differently, so its swaps are part of what the element is.
        f.word(colors.len() as u64);
        for swap in colors {
            f.string(&swap.from);
            f.string(&swap.to);
        }
        f.f32(natural[0]);
        f.f32(natural[1]);
        f.opt_string(alt.as_deref());
        match crop {
            Some(crop) => {
                f.word(1);
                for v in crop {
                    f.f32(*v);
                }
            }
            None => f.word(0),
        }
        f.word(redact.len() as u64);
        for rect in redact {
            for v in rect {
                f.f32(*v);
            }
        }
        f.word(obscure.len() as u64);
        for region in obscure {
            f.string(region.kind.name());
            for v in region.rect {
                f.f32(v);
            }
            f.f32(region.strength);
        }
        match spotlight {
            Some(spotlight) => {
                f.word(1);
                for v in spotlight {
                    f.f32(*v);
                }
            }
            None => f.word(0),
        }
    }
    if let Some(code) = code {
        let CodeData {
            text,
            lang,
            title,
            line_numbers,
            start_line,
            highlight,
            link,
            theme,
        } = code;
        f.word(1);
        f.string(text);
        f.opt_string(lang.as_deref());
        f.opt_string(title.as_deref());
        f.bool(*line_numbers);
        f.u32(*start_line);
        f.word(highlight.len() as u64);
        for line in highlight {
            f.u32(*line);
        }
        f.opt_string(link.as_deref());
        f.opt_string(theme.as_deref());
    }
    if let Some(table) = table {
        let TableData {
            rows,
            header,
            row_ids: _,
        } = table;
        f.word(1);
        f.bool(*header);
        f.word(rows.len() as u64);
        for row in rows {
            f.word(row.len() as u64);
            for cell in row {
                f.string(cell);
            }
        }
    }
    if let Some(markdown) = markdown {
        let MarkdownData { text, plain } = markdown;
        f.word(1);
        f.string(text);
        f.bool(*plain);
    }
    if let Some(lane) = lane {
        let LaneData { orientation } = lane;
        f.word(1);
        f.string(orientation.name());
    }
    if let Some(timeline) = timeline {
        let TimelineData { text, until } = timeline;
        f.word(1);
        f.string(text);
        f.opt_f32(*until);
    }
    if let Some(chart) = chart {
        let ChartData { text, reveal } = chart;
        f.word(1);
        f.string(text);
        f.opt_f32(*reveal);
    }
    if let Some(DiagramData {
        lang,
        text,
        placed,
        direction,
        reveal,
    }) = diagram
    {
        f.word(1);
        f.string(lang.name());
        f.string(text);
        f.word(placed.len() as u64);
        for (id, at) in placed {
            f.string(id);
            f.f32(at[0]);
            f.f32(at[1]);
        }
        match direction {
            Some(direction) => {
                f.word(1);
                f.string(direction.name());
            }
            None => f.word(0),
        }
        f.opt_f32(*reveal);
    } else {
        f.word(0);
    }
    if let Some(shape) = shape {
        f.word(1);
        f.bool(shape.keep_aspect);
        f.string(match shape.label_at {
            crate::packs::format::LabelAt::Inside => "inside",
            crate::packs::format::LabelAt::Below => "below",
            crate::packs::format::LabelAt::Above => "above",
            crate::packs::format::LabelAt::Right => "right",
            crate::packs::format::LabelAt::None => "none",
        });
        match shape.label_box {
            Some(box_) => {
                f.word(1);
                for v in box_ {
                    f.f32(v);
                }
            }
            None => f.word(0),
        }
        f.word(shape.parts.len() as u64);
        for part in &shape.parts {
            f.string(&part.d);
            f.word(part.paint as u64);
            match part.dash {
                Some(dash) => {
                    f.word(1);
                    f.word(dash as u64);
                }
                None => f.word(0),
            }
            f.opt_f32(part.width);
            f.word(part.fill_rule as u64);
        }
    } else {
        f.word(0);
    }
    if let Some(class) = uml_class {
        f.word(1);
        f.string(&class.name);
        f.string(class.kind.name());
        f.bool(class.hide_empty);
        f.word(class.stereotypes.len() as u64);
        for stereo in &class.stereotypes {
            f.string(stereo);
        }
        let mut hash_members = |members: &[crate::scene::Member]| {
            f.word(members.len() as u64);
            for member in members {
                f.string(&member.id);
                f.string(&member.text);
                f.bool(member.is_static);
                f.bool(member.is_abstract);
            }
        };
        hash_members(&class.attributes);
        hash_members(&class.operations);
        hash_members(&class.literals);
    } else {
        f.word(0);
    }
    if let Some(sequence) = uml_sequence {
        f.word(1);
        f.string(&sequence.text);
    } else {
        f.word(0);
    }
    match stencil {
        Some(stencil) => {
            f.word(1);
            f.string(&stencil.pack);
            f.string(&stencil.id);
            f.string(&stencil.version);
        }
        None => f.word(0),
    }
    f.word(ports.len() as u64);
    for port in ports {
        f.string(&port.name);
        f.f32(port.at[0]);
        f.f32(port.at[1]);
    }
}

fn hash_anchor(f: &mut Fp, anchor: Option<&Anchor>) {
    match anchor {
        None => f.word(0),
        Some(Anchor::At([x, y])) => {
            f.word(1);
            f.f32(*x);
            f.f32(*y);
        }
        Some(Anchor::Line(line)) => {
            f.word(2);
            f.u32(*line);
        }
        Some(Anchor::Row(row)) => {
            f.word(3);
            f.u32(*row);
        }
        Some(Anchor::Mark(mark)) => {
            f.word(4);
            f.string(mark);
        }
        Some(Anchor::Spot([x, y])) => {
            f.word(5);
            f.f32(*x);
            f.f32(*y);
        }
    }
}

/// One document's spatial index and cached geometry.
///
/// Some accessors and the `build` constructor are the wider API the renderer, selection and
/// snapping will use; hit-testing and connectors use the rest today.
#[allow(dead_code)]
pub struct DocCache {
    fingerprint: Fingerprint,
    id_to_index: HashMap<String, usize>,
    /// Element indices in geometry::draw_order, the order hit-testing walks backwards.
    draw_order: Vec<usize>,
    /// For each element index, its position in draw_order.
    paint_rank: Vec<usize>,
    /// World AABB from geometry::bounds, per element index.
    bounds: Vec<[f32; 4]>,
    /// The stored (unresolved) rotated box per element, which is what connector targets use.
    stored_bounds: Vec<[f32; 4]>,
    /// World AABB including everything painted, per element index.
    painted_bounds: Vec<[f32; 4]>,
    /// Grid cells holding the indices of elements whose painted box intersects the cell.
    cells: HashMap<(i32, i32), Vec<usize>>,
    /// Elements too large for the cell grid, or with non-finite bounds.
    large: Vec<usize>,
    /// Grid cells holding the stored (unresolved) boxes of connector targets.
    bindable_cells: HashMap<(i32, i32), Vec<usize>>,
    /// Bindable elements too large for the grid.
    bindable_large: Vec<usize>,
    /// Visible Markdown cards, so a wheel event need not scan the document.
    markdown_indices: Vec<usize>,
}

#[allow(dead_code)]
impl DocCache {
    /// Build the index for document.
    pub fn build(document: &Document) -> Self {
        Self::build_with(document, fingerprint(document))
    }

    fn build_with(document: &Document, fingerprint: Fingerprint) -> Self {
        let elements = &document.elements;
        let count = elements.len();
        let index = Index::new(document);
        let draw_order = geometry::draw_order(document);
        let mut paint_rank = vec![0usize; count];
        for (rank, &i) in draw_order.iter().enumerate() {
            paint_rank[i] = rank;
        }
        let mut id_to_index = HashMap::with_capacity(count);
        let mut bounds = Vec::with_capacity(count);
        let mut stored_bounds = Vec::with_capacity(count);
        let mut painted_bounds = Vec::with_capacity(count);
        let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        let mut large = Vec::new();
        let mut bindable_cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        let mut bindable_large = Vec::new();
        let mut markdown_indices = Vec::new();
        for (i, stored) in elements.iter().enumerate() {
            id_to_index.insert(stored.id.clone(), i);
            // Pins bound to a mark paint where the mark is, and connectors paint along their
            // resolved route, so both boxes must be measured from the resolved element.
            let e = geometry::resolved_pin(&index, stored);
            let strokes = if geometry::is_path(&e) {
                geometry::paths(&index, &e)
            } else {
                Vec::new()
            };
            let painted = geometry::painted_bounds(&e, &strokes);
            bounds.push(geometry::bounds_with(&e, &strokes));
            let stored_rect = stored_box(stored);
            stored_bounds.push(stored_rect);
            painted_bounds.push(painted);
            insert(&mut cells, &mut large, i, painted);
            if !stored.hidden && stored.kind == "markdown" {
                markdown_indices.push(i);
            }
            if !stored.hidden && is_bindable(stored) {
                insert(&mut bindable_cells, &mut bindable_large, i, stored_rect);
            }
        }
        Self {
            fingerprint,
            id_to_index,
            draw_order,
            paint_rank,
            bounds,
            stored_bounds,
            painted_bounds,
            cells,
            large,
            bindable_cells,
            bindable_large,
            markdown_indices,
        }
    }

    /// The document's structural fingerprint as one word, for callers that skip work when
    /// nothing they draw has changed. Two documents that paint the same geometry give the same
    /// word; any edit that moves, sizes, reorders or re-binds an element changes it.
    pub fn fingerprint(&self) -> u64 {
        let f = self.fingerprint;
        let lanes = (f.hash as u64) ^ ((f.hash >> 64) as u64);
        lanes.rotate_left(17)
            ^ (f.len as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (f.version as u64)
    }

    /// Return a shared handle to the index for `document`, reusing a cached build when the
    /// document has not changed since the last call on this thread.
    pub fn cached(document: &Document) -> Rc<DocCache> {
        let wanted = fingerprint(document);
        let cached = CACHED.with_borrow_mut(|entries| {
            entries
                .iter()
                .position(|entry| entry.fingerprint == wanted)
                .map(|at| {
                    let entry = entries.remove(at);
                    let cache = Rc::clone(&entry.cache);
                    entries.insert(0, entry);
                    cache
                })
        });
        match cached {
            Some(cache) => cache,
            None => {
                let cache = Rc::new(Self::build_with(document, wanted));
                CACHED.with_borrow_mut(|entries| {
                    if entries.len() >= CACHE_SLOTS {
                        entries.truncate(CACHE_SLOTS - 1);
                    }
                    entries.insert(
                        0,
                        Cached {
                            fingerprint: wanted,
                            cache: Rc::clone(&cache),
                        },
                    );
                });
                cache
            }
        }
    }

    /// Return a shared handle to the index for `document`, skipping the O(total points) document
    /// fingerprint when `doc_key` matches a cached snapshot on this thread.
    ///
    /// Callers MUST only pass `Some(doc_key)` when `doc_key` uniquely identifies an immutable
    /// snapshot (for example, a committed `Store::revision` when no in-place gesture mutation is
    /// active, or a unique drag-start snapshot id). Passing a reused key for a mutated document
    /// with the same element count and version would return stale geometry. Pass `None` whenever
    /// the document may have been mutated in place.
    pub fn cached_for_key(document: &Document, doc_key: Option<u64>) -> Rc<DocCache> {
        let Some(key) = doc_key else {
            return Self::cached(document);
        };
        let len = document.elements.len();
        let version = document.version;
        // The elements buffer identity is part of the hit: a document swapped in at the same
        // key, length and version (a direct assignment, which no revision bump announces) was
        // allocated while the old buffer was still alive, so its pointer differs and misses.
        // An in-place push that reallocates misses on capacity; one that does not is the
        // caller's contract to exclude by passing None (see above).
        let elements_ptr = document.elements.as_ptr() as usize;
        let elements_cap = document.elements.capacity();
        let hit = KEY_CACHED.with_borrow_mut(|entries| {
            entries
                .iter()
                .position(|entry| {
                    entry.key == key
                        && entry.len == len
                        && entry.version == version
                        && entry.elements_ptr == elements_ptr
                        && entry.elements_cap == elements_cap
                })
                .map(|at| {
                    let entry = entries.remove(at);
                    let cache = Rc::clone(&entry.cache);
                    entries.insert(0, entry);
                    cache
                })
        });
        if let Some(cache) = hit {
            return cache;
        }
        let cache = Self::cached(document);
        KEY_CACHED.with_borrow_mut(|entries| {
            if entries.len() >= CACHE_SLOTS {
                entries.truncate(CACHE_SLOTS - 1);
            }
            entries.insert(
                0,
                KeyCached {
                    key,
                    len,
                    version,
                    elements_ptr,
                    elements_cap,
                    cache: Rc::clone(&cache),
                },
            );
        });
        cache
    }

    /// How many structural fingerprints this thread has computed (tests only): a keyed hit
    /// must not move this count.
    #[cfg(test)]
    pub(crate) fn fingerprint_builds() -> usize {
        FINGERPRINTS.with(|n| n.get())
    }

    /// Run f with the index for document, reusing a cached build when the document has not
    /// changed since the last call on this thread. The answer is not tied to the borrow of the
    /// document, so callers may use it for several queries in one frame.
    pub fn with_cached<R>(document: &Document, f: impl FnOnce(&DocCache) -> R) -> R {
        let cache = Self::cached(document);
        f(&cache)
    }

    /// The element index for an id, if the document has it.
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.id_to_index.get(id).copied()
    }

    /// Element indices in painting order.
    pub fn draw_order(&self) -> &[usize] {
        &self.draw_order
    }

    /// The world AABB of an element, without stroke width or decorations.
    pub fn bounds_of(&self, index: usize) -> [f32; 4] {
        self.bounds[index]
    }

    /// The world AABB of an element including everything it paints.
    pub fn painted_bounds_of(&self, index: usize) -> [f32; 4] {
        self.painted_bounds[index]
    }

    /// Indices of the visible Markdown cards, in document order.
    pub fn markdown_indices(&self) -> &[usize] {
        &self.markdown_indices
    }

    /// Whether an element went to the large-element fallback list instead of the grid.
    pub fn is_large(&self, index: usize) -> bool {
        self.large.contains(&index)
    }

    /// Whether the painted grid holds an element. A large element is not copied into it.
    pub fn is_gridded(&self, index: usize) -> bool {
        self.cells.values().any(|bucket| bucket.contains(&index))
    }

    /// Element indices whose painted box intersects rect, deduplicated and in draw_order.
    pub fn query_rect(&self, rect: [f32; 4], out: &mut Vec<usize>) {
        out.clear();
        gather(&self.cells, &self.large, rect, out);
        out.retain(|&i| intersects(self.painted_bounds[i], rect));
        self.order(out, false);
    }

    /// Element indices whose painted box, grown by slack, contains p. They are deduplicated
    /// and in reverse draw_order, matching the order geometry::hit_where inspects elements.
    pub fn query_point(&self, p: [f32; 2], slack: f32, out: &mut Vec<usize>) {
        let slack = slack.max(0.0);
        let rect = [p[0] - slack, p[1] - slack, p[0] + slack, p[1] + slack];
        out.clear();
        gather(&self.cells, &self.large, rect, out);
        out.retain(|&i| intersects(self.painted_bounds[i], rect));
        self.order(out, true);
    }

    /// Element indices a connector could attach to near p, deduplicated and in reverse
    /// draw_order. This is a superset of geometry::bindable_near's answer: the caller applies
    /// the exact shape test.
    pub fn query_bindable_point(&self, p: [f32; 2], radius: f32, out: &mut Vec<usize>) {
        let radius = radius.max(0.0);
        let rect = [p[0] - radius, p[1] - radius, p[0] + radius, p[1] + radius];
        out.clear();
        gather(&self.bindable_cells, &self.bindable_large, rect, out);
        out.retain(|&i| intersects(self.stored_bounds[i], rect));
        self.order(out, true);
    }

    fn order(&self, out: &mut Vec<usize>, reverse: bool) {
        out.sort_unstable();
        out.dedup();
        if reverse {
            out.sort_unstable_by_key(|&i| std::cmp::Reverse(self.paint_rank[i]));
        } else {
            out.sort_unstable_by_key(|&i| self.paint_rank[i]);
        }
    }
}

struct Cached {
    fingerprint: Fingerprint,
    cache: Rc<DocCache>,
}

struct KeyCached {
    key: u64,
    len: usize,
    version: u32,
    elements_ptr: usize,
    elements_cap: usize,
    cache: Rc<DocCache>,
}

thread_local! {
    static CACHED: RefCell<Vec<Cached>> = const { RefCell::new(Vec::new()) };
    static KEY_CACHED: RefCell<Vec<KeyCached>> = const { RefCell::new(Vec::new()) };
    #[cfg(test)]
    static FINGERPRINTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn is_bindable(e: &Element) -> bool {
    !geometry::is_path(e) && e.kind != "text" && e.kind != "scene"
}

/// The element's own box, rotated, without resolving any pin binding. bindable_near tests the
/// stored element, not where a bound pin happens to paint.
fn stored_box(e: &Element) -> [f32; 4] {
    let about = geometry::centre(e);
    let corners = [
        [e.x, e.y],
        [e.x + e.w, e.y],
        [e.x + e.w, e.y + e.h],
        [e.x, e.y + e.h],
    ];
    let mut b = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for p in corners {
        let p = geometry::rotate(p, about, e.rotation);
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    b
}

/// The cells an AABB overlaps. None when the box is not finite or lies too far out to be
/// trusted (a corrupted document): such an element goes to the fallback list.
fn cell_span(b: [f32; 4]) -> Option<(i32, i32, i32, i32)> {
    if b.iter().any(|v| !v.is_finite()) {
        return None;
    }
    // Keep the world inside a range where an f32 cell index still means something and where a
    // corrupted box cannot make us walk millions of buckets.
    const LIMIT: f64 = 1_000_000.0;
    let (x0, x1) = (b[0].min(b[2]) as f64, b[0].max(b[2]) as f64);
    let (y0, y1) = (b[1].min(b[3]) as f64, b[1].max(b[3]) as f64);
    let span = [
        (x0 / CELL_SIZE as f64).floor(),
        (y0 / CELL_SIZE as f64).floor(),
        (x1 / CELL_SIZE as f64).floor(),
        (y1 / CELL_SIZE as f64).floor(),
    ];
    if span
        .iter()
        .any(|v| !v.is_finite() || *v < -LIMIT || *v > LIMIT)
    {
        return None;
    }
    Some((
        span[0] as i32,
        span[1] as i32,
        span[2] as i32,
        span[3] as i32,
    ))
}

fn cell_count(span: (i32, i32, i32, i32)) -> i64 {
    let (x0, y0, x1, y1) = span;
    (x1 as i64 - x0 as i64 + 1) * (y1 as i64 - y0 as i64 + 1)
}

/// Put an element in every cell its box overlaps, or in the fallback list when it would flood
/// thousands of buckets.
fn insert(
    cells: &mut HashMap<(i32, i32), Vec<usize>>,
    large: &mut Vec<usize>,
    index: usize,
    bounds: [f32; 4],
) {
    match cell_span(bounds) {
        Some(span) if cell_count(span) <= MAX_CELLS => {
            let (x0, y0, x1, y1) = span;
            for cy in y0..=y1 {
                for cx in x0..=x1 {
                    cells.entry((cx, cy)).or_default().push(index);
                }
            }
        }
        _ => large.push(index),
    }
}

/// Collect every element in a cell overlapping rect, plus the fallback list. It is a superset:
/// callers filter by the precise box before returning.
fn gather(
    cells: &HashMap<(i32, i32), Vec<usize>>,
    large: &[usize],
    rect: [f32; 4],
    out: &mut Vec<usize>,
) {
    match cell_span(rect) {
        Some(span) => {
            let count = cell_count(span);
            // Walking the occupied buckets is cheaper than walking an enormous empty range (a
            // zoomed-far viewport can span millions of cells).
            if count <= 65_536 && count <= (cells.len() as i64).max(8) * 2 {
                let (x0, y0, x1, y1) = span;
                for cy in y0..=y1 {
                    for cx in x0..=x1 {
                        if let Some(bucket) = cells.get(&(cx, cy)) {
                            out.extend_from_slice(bucket);
                        }
                    }
                }
            } else {
                let (x0, y0, x1, y1) = span;
                for (&(cx, cy), bucket) in cells {
                    if cx >= x0 && cx <= x1 && cy >= y0 && cy <= y1 {
                        out.extend_from_slice(bucket);
                    }
                }
            }
        }
        None => {
            for bucket in cells.values() {
                out.extend_from_slice(bucket);
            }
        }
    }
    out.extend_from_slice(large);
}

fn intersects(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_returns_shared_rc_and_with_cached_reuses_it() {
        let mut doc = Document::default();
        doc.elements.push(Element::new("rect", 10.0, 20.0));
        let first = DocCache::cached(&doc);
        let second = DocCache::cached(&doc);
        assert!(Rc::ptr_eq(&first, &second));
        let fp = DocCache::with_cached(&doc, |c| c.fingerprint());
        assert_eq!(fp, first.fingerprint());
    }

    #[test]
    fn cached_for_key_skips_fingerprint_on_hit_and_respects_len_version_and_lru() {
        let mut doc = Document::default();
        let mut stroke = Element::new("freehand", 0.0, 0.0);
        stroke.points = (0..200).map(|i| [i as f32, i as f32 * 0.5]).collect();
        doc.elements.push(stroke);

        let before = FINGERPRINTS.with(|n| n.get());
        let first = DocCache::cached_for_key(&doc, Some(42));
        assert_eq!(FINGERPRINTS.with(|n| n.get()), before + 1);

        // Repeat lookup with the same snapshot key hits in O(1) without hashing the document.
        let hit = DocCache::cached_for_key(&doc, Some(42));
        assert!(Rc::ptr_eq(&first, &hit));
        assert_eq!(FINGERPRINTS.with(|n| n.get()), before + 1);

        // Passing None always hashes via `cached` and shares the same Rc from `CACHED`.
        let unkeyed = DocCache::cached_for_key(&doc, None);
        assert!(Rc::ptr_eq(&first, &unkeyed));
        assert_eq!(FINGERPRINTS.with(|n| n.get()), before + 2);

        // A changed element count or document version misses the key slot even with the same key.
        doc.elements.push(Element::new("ellipse", 50.0, 50.0));
        let grown = DocCache::cached_for_key(&doc, Some(42));
        assert!(!Rc::ptr_eq(&first, &grown));
        assert_eq!(FINGERPRINTS.with(|n| n.get()), before + 3);

        doc.version += 1;
        let bumped = DocCache::cached_for_key(&doc, Some(42));
        assert!(!Rc::ptr_eq(&grown, &bumped));
        assert_eq!(FINGERPRINTS.with(|n| n.get()), before + 4);

        // Key cache stays bounded to CACHE_SLOTS entries.
        for k in 100..100 + (CACHE_SLOTS as u64) + 3 {
            let _ = DocCache::cached_for_key(&doc, Some(k));
        }
        KEY_CACHED.with_borrow(|entries| assert_eq!(entries.len(), CACHE_SLOTS));
    }

    #[test]
    fn fingerprint_changes_for_non_geometric_style_and_card_fields() {
        use crate::scene::{Align, Dash, Font, MarkdownData};

        let mut base = Document::default();
        let mut rect = Element::new("rect", 10.0, 20.0);
        rect.id = "r".into();
        rect.label = Some("hello".into());
        let mut md = Element::new("markdown", 200.0, 20.0);
        md.id = "m".into();
        md.markdown = Some(MarkdownData {
            text: "# Title".into(),
            plain: false,
        });
        base.elements = vec![rect, md];
        let base_fp = DocCache::cached(&base).fingerprint();

        let mutated = |change: fn(&mut Document)| {
            let mut doc = base.clone();
            change(&mut doc);
            DocCache::cached(&doc).fingerprint()
        };

        assert_ne!(
            mutated(|d| d.elements[0].style.dash = Dash::Dashed),
            base_fp
        );
        assert_ne!(
            mutated(|d| d.elements[0].style.dash = Dash::Dotted),
            base_fp
        );
        assert_ne!(
            mutated(|d| d.elements[0].style.font = Some(Font::Mono)),
            base_fp
        );
        assert_ne!(
            mutated(|d| d.elements[0].style.align = Some(Align::Left)),
            base_fp
        );
        assert_ne!(
            mutated(|d| d.elements[0].style.text_color = Some("#e03131".into())),
            base_fp
        );
        assert_ne!(mutated(|d| d.elements[0].style.opacity = 0.5), base_fp);
        assert_ne!(
            mutated(|d| d.elements[0].style.fill_angle = Some(45.0)),
            base_fp
        );
        assert_ne!(mutated(|d| d.elements[0].style.roughness = 1.5), base_fp);
        assert_ne!(
            mutated(|d| d.elements[1].markdown.as_mut().unwrap().text = "# Updated".into()),
            base_fp
        );
        assert_ne!(
            mutated(|d| d.elements[1].markdown.as_mut().unwrap().plain = true),
            base_fp
        );
    }

    #[test]
    fn cached_for_key_misses_a_same_key_document_swapped_at_same_len_and_version() {
        // Two different documents with the same element count and version, built while both
        // are alive: a direct assignment swap at the same cache key must not be served the
        // first document's geometry.
        let mut a = Document::default();
        let mut ra = Element::new("rect", 0.0, 0.0);
        (ra.x, ra.y, ra.w, ra.h) = (10.0, 20.0, 100.0, 50.0);
        a.elements.push(ra);
        let mut b = Document::default();
        let mut moved = Element::new("rect", 0.0, 0.0);
        (moved.x, moved.y, moved.w, moved.h) = (999.0, 20.0, 100.0, 50.0);
        b.elements.push(moved);

        let ca = DocCache::cached_for_key(&a, Some(4242));
        let cb = DocCache::cached_for_key(&b, Some(4242));
        assert!(
            !Rc::ptr_eq(&ca, &cb),
            "swapped document must miss the key cache"
        );
        assert_eq!(ca.bounds_of(0)[0], 10.0);
        assert_eq!(cb.bounds_of(0)[0], 999.0);

        // And the first document still hits its own entry afterwards.
        let ca2 = DocCache::cached_for_key(&a, Some(4242));
        assert!(Rc::ptr_eq(&ca, &ca2));
    }
}
