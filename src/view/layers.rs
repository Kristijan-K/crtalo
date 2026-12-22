//! Layers/object list: order, lock, hide, select, rename. Reordering is by keys (the up/down
//! buttons run `Command::BringForward`/`SendBackward`); keyboard navigation is a `focus_group`
//! list, each row's accessible name its label or kind.
use super::toolbar::icon;
use super::{Palette, button, panel, small};
use crate::app::{AppState, Command};
use rune::{Color, El, Tx, col, el, row, text};

const PANEL_W: f32 = 240.0;

pub(super) fn panel_width(scale: f32) -> f32 {
    (PANEL_W * scale).round().max(200.0)
}

/// A row's name: its label if it has one, else the kind's name and its number among elements of
/// that kind ("Stroke 3"), so an unlabelled list still tells rows apart.
fn row_label(kind: &str, label: Option<&str>, number: usize) -> String {
    match label {
        Some(l) if !l.trim().is_empty() => l.trim().to_owned(),
        _ => {
            let title = if let Some(source) = crate::source_element::named(kind) {
                source.title().to_owned()
            } else {
                match kind {
                    "freehand" => "Stroke".to_owned(),
                    "rect" => "Box".to_owned(),
                    "ellipse" => "Ellipse".to_owned(),
                    "diamond" => "Diamond".to_owned(),
                    "triangle" => "Triangle".to_owned(),
                    "line" => "Line".to_owned(),
                    "arrow" => "Arrow".to_owned(),
                    "text" => "Text".to_owned(),
                    "sticky" => "Sticky".to_owned(),
                    "frame" => "Frame".to_owned(),
                    "image" => "Image".to_owned(),
                    "code" => "Code".to_owned(),
                    "markdown" => "Markdown".to_owned(),
                    "table" => "Table".to_owned(),
                    "ui_button" => "Button".to_owned(),
                    "ui_input" => "Input".to_owned(),
                    "ui_card" => "Card".to_owned(),
                    "ui_modal" => "Modal".to_owned(),
                    "ui_navbar" => "Navbar".to_owned(),
                    other => {
                        let spaced = other.replace('_', " ");
                        let mut c = spaced.chars();
                        c.next().map_or_else(String::new, |f| {
                            f.to_uppercase().collect::<String>() + c.as_str()
                        })
                    }
                }
            };
            format!("{title} {number}")
        }
    }
}

fn icon_toggle(key: String, glyph: &str, on: bool, p: &Palette, help: &'static str) -> El {
    row()
        .key(key)
        .center()
        .w(22.0)
        .h(22.0)
        .radius(5.0)
        .fill(if on { p.wash } else { Color::TRANSPARENT })
        .role("button")
        .label(help)
        .focusable(true)
        .help(help)
        .child(icon(glyph, if on { p.accent } else { p.muted }))
}

/// Estimated height of one row, before layout measures the mounted ones.
const ROW_HEIGHT: f32 = 30.0;

/// One listed element: its index in the document and its number among the elements of its kind.
#[derive(Clone, Copy)]
struct RowSlot {
    index: usize,
    number: usize,
}

/// The rows the panel lists, top first: the last element is drawn on top, so it is listed first.
/// Scenes are left out; they have their own section.
fn row_slots_doc(document: &crate::scene::Document) -> Vec<RowSlot> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut slots: Vec<RowSlot> = document
        .elements
        .iter()
        .enumerate()
        .map(|(index, e)| {
            let n = seen.entry(e.kind.as_str()).or_insert(0);
            *n += 1;
            RowSlot { index, number: *n }
        })
        .collect();
    slots.retain(|slot| document.elements[slot.index].kind != "scene");
    slots.reverse();
    slots
}

/// What identifies the cached row order, decidable in O(1) on an unchanged commit.
///
/// The slots are positional (an index and that index's number among its kind), and every
/// structural change to the element list either moves the store cache key (`Store::cache_key`:
/// the store identity mixed with its revision, so a commit, undo, redo or merge moves it, and
/// replacing the whole store -- opening a file, adopting an external document -- mints a new
/// identity even at the same revision), replaces the elements allocation (the new allocation
/// is made while the old one is still alive, so its address differs), or changes the length
/// or capacity (a push during a gesture). The sampled id/kind pairs guard
/// the remaining in-place replacements with the same shape. Name, lock, hide, pin and selection
/// are deliberately not part of the key: they are read fresh for the visible rows on every
/// build (see the memo version in layer_row), so an in-place edit to one of them — a gesture, a
/// draft rename — reuses the slots and still shows fresh.
#[derive(Clone, PartialEq)]
struct RowsKey {
    editor: usize,
    elements: usize,
    len: usize,
    cap: usize,
    cache_key: u64,
    version: u32,
    samples: Vec<(String, String)>,
}

/// Positions sampled into a RowsKey: a constant handful, spread over the list.
fn sample_positions(len: usize) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    let mut out: Vec<usize> = Vec::with_capacity(5);
    for pos in [0, len / 4, len / 2, (3 * len) / 4, len - 1] {
        if !out.contains(&pos) {
            out.push(pos);
        }
    }
    out
}

fn rows_key(editor: usize, document: &crate::scene::Document, cache_key: u64) -> RowsKey {
    RowsKey {
        editor,
        elements: document.elements.as_ptr() as usize,
        len: document.elements.len(),
        cap: document.elements.capacity(),
        cache_key,
        version: document.version,
        samples: sample_positions(document.elements.len())
            .into_iter()
            .map(|i| {
                let e = &document.elements[i];
                (e.id.clone(), e.kind.clone())
            })
            .collect(),
    }
}

fn rows_key_matches(
    key: &RowsKey,
    editor: usize,
    document: &crate::scene::Document,
    cache_key: u64,
) -> bool {
    if key.editor != editor
        || key.elements != document.elements.as_ptr() as usize
        || key.len != document.elements.len()
        || key.cap != document.elements.capacity()
        || key.cache_key != cache_key
        || key.version != document.version
    {
        return false;
    }
    let positions = sample_positions(document.elements.len());
    key.samples.len() == positions.len()
        && key.samples.iter().zip(positions).all(|((id, kind), i)| {
            let e = &document.elements[i];
            *id == e.id && *kind == e.kind
        })
}

/// A stable word for the current key, handed to Rune as the virtual rows' version: while it
/// stays the same, layout skips calling the key closure for every row, so an unchanged commit
/// costs O(1) in the row count however long the list is.
fn rows_version(editor: usize, document: &crate::scene::Document, cache_key: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |value: u64| {
        h = (h ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        h ^= h.rotate_left(27);
    };
    mix(editor as u64);
    mix(document.elements.as_ptr() as u64);
    mix(document.elements.len() as u64);
    mix(document.elements.capacity() as u64);
    mix(cache_key);
    mix(document.version as u64);
    for i in sample_positions(document.elements.len()) {
        let e = &document.elements[i];
        for b in e.id.bytes().chain([0]).chain(e.kind.bytes()).chain([0]) {
            mix(b as u64);
        }
    }
    h
}

struct CachedRows {
    key: RowsKey,
    rows: std::rc::Rc<Vec<RowSlot>>,
}

// Cached row orders, per thread like DocCache: the editor's UI thread serves its windows
// one commit at a time, and a handful of slots covers several editors alternating. An entry
// is reused only on an exact RowsKey match (see its docs for why that is sound).
thread_local! {
    static ROW_CACHE: std::cell::RefCell<Vec<CachedRows>> = const { std::cell::RefCell::new(Vec::new()) };
}

const ROW_CACHE_SLOTS: usize = 4;

/// The rows for this document, reused from the cache when its key is unchanged since the last
/// commit that built them. The second value is the key's word, for virtual_rows_version.
fn cached_rows_for(
    editor: usize,
    document: &crate::scene::Document,
    cache_key: u64,
) -> (std::rc::Rc<Vec<RowSlot>>, u64) {
    let version = rows_version(editor, document, cache_key);
    let hit = ROW_CACHE.with_borrow_mut(|entries| {
        entries
            .iter()
            .position(|entry| rows_key_matches(&entry.key, editor, document, cache_key))
            .map(|at| {
                let entry = entries.remove(at);
                let rows = entry.rows.clone();
                entries.insert(0, entry);
                rows
            })
    });
    if let Some(rows) = hit {
        return (rows, version);
    }
    let rows = std::rc::Rc::new(row_slots_doc(document));
    ROW_CACHE.with_borrow_mut(|entries| {
        if entries.len() >= ROW_CACHE_SLOTS {
            entries.truncate(ROW_CACHE_SLOTS - 1);
        }
        entries.insert(
            0,
            CachedRows {
                key: rows_key(editor, document, cache_key),
                rows: rows.clone(),
            },
        );
    });
    (rows, version)
}

fn cached_rows(s: &AppState) -> (std::rc::Rc<Vec<RowSlot>>, u64) {
    cached_rows_for(
        std::ptr::from_ref(s) as usize,
        &s.store.document,
        s.store.cache_key(),
    )
}

/// A colour as its bits, so a memo version can hash it (`Color` itself isn't `Hash`).
fn color_bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

/// The palette a row is drawn with, as hashable bits.
fn palette_bits(p: &Palette) -> [[u32; 4]; 7] {
    [
        p.ink, p.muted, p.accent, p.border, p.wash, p.shadow, p.panel,
    ]
    .map(color_bits)
}

/// The name a row's text shows: a pin's label with "Pin" in front, else the element's name.
fn name_of(s: &AppState, slot: RowSlot) -> String {
    let e = &s.store.document.elements[slot.index];
    let label = e
        .table
        .as_ref()
        .filter(|t| !t.row_ids.is_empty())
        .and_then(|t| t.rows.first())
        .and_then(|row| row.first())
        .map(String::as_str)
        .or(e.label.as_deref());
    if e.kind == "diagram" && label.map(str::trim).is_none_or(str::is_empty) {
        return crate::app::diagram::layer_name(e);
    }
    match label.map(str::trim) {
        Some(n) if e.pin && !n.is_empty() => format!("Pin {n}"),
        _ => row_label(&e.kind, label, slot.number),
    }
}

/// The name cell of a row: the rename field while this element is being renamed, else its name.
fn name_cell(s: &AppState, p: &Palette, slot: RowSlot, name: &str) -> El {
    let e = &s.store.document.elements[slot.index];
    let id = e.id.as_str();
    let renaming = s.renaming.as_ref().filter(|(rid, _)| rid == id);
    let name_el: El = if let Some((_, edit)) = renaming {
        rune::text_input(edit, p.font_label())
            .key(format!("layer-rename-{id}"))
            .label("Layer name")
            .single_line()
            .color(p.ink)
            .caret(p.accent, p.wash)
            .w_full()
            .h(p.sp(20.0).max(16.0))
            .on_edit(|s: &mut AppState| {
                &mut s.renaming.as_mut().expect("renders only while renaming").1
            })
            .on_submit(move |s: &mut AppState, _| {
                if let Some((rid, edit)) = s.renaming.take() {
                    s.rename_layer(&rid, &edit.text);
                }
            })
            .on_input_key(|s: &mut AppState, key, _tx| {
                if matches!(key.key, rune::Key::Escape) {
                    s.renaming = None;
                    true
                } else {
                    false
                }
            })
    } else {
        text(name.to_owned())
            .key(format!("layer-label-{id}"))
            .font(p.font_label())
            .color(if e.hidden { p.muted } else { p.ink })
            .truncate()
    };
    rune::el()
        .key(format!("layer-name-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .child(name_el)
}

/// One row of the list. Memoised by everything it shows or captures, so a frame that changes
/// nothing about it reuses the row. Its handlers capture the element's id, never its row index.
fn layer_row(s: &AppState, p: &Palette, slot: RowSlot) -> El {
    let e = &s.store.document.elements[slot.index];
    let id = e.id.clone();
    let selected = s.selected.contains(&id);
    let name = name_of(s, slot);
    let renaming = s
        .renaming
        .as_ref()
        .filter(|(rid, _)| rid == &id)
        .map(|(_, edit)| edit);
    let version = (
        name.as_str(),
        selected,
        e.locked,
        e.hidden,
        e.pin,
        renaming,
        palette_bits(p),
        p.dark,
        p.scale.to_bits(),
    );
    rune::memo(format!("layer-row-{id}"), version, || {
        let id_select = id.clone();
        let id_lock = id.clone();
        let id_hide = id.clone();
        let id_up = id.clone();
        let id_down = id.clone();
        let name_el = name_cell(s, p, slot, &name);
        row()
            .key(format!("layer-row-{id}"))
            .gap(6.0)
            .items_center()
            .px(6.0)
            .py(4.0)
            .radius(6.0)
            .fill(if selected { p.wash } else { Color::TRANSPARENT })
            .role("option")
            .label(name.clone())
            .focusable(true)
            .child(icon("grip", p.muted))
            .child(name_el)
            .child(
                icon_toggle(
                    format!("layer-up-{id}"),
                    "chevron-up",
                    false,
                    p,
                    "Bring forward",
                )
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    s.selected = vec![id_up.clone()];
                    s.run(Command::BringForward, tx);
                }),
            )
            .child(
                icon_toggle(
                    format!("layer-down-{id}"),
                    "chevron-down",
                    false,
                    p,
                    "Send backward",
                )
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    s.selected = vec![id_down.clone()];
                    s.run(Command::SendBackward, tx);
                }),
            )
            .child(
                icon_toggle(format!("layer-lock-{id}"), "lock", e.locked, p, "Lock")
                    .on_press(move |s: &mut AppState| s.toggle_lock(&id_lock)),
            )
            .child(
                icon_toggle(
                    format!("layer-hide-{id}"),
                    if e.hidden { "eye-off" } else { "eye" },
                    e.hidden,
                    p,
                    "Hide",
                )
                .on_press(move |s: &mut AppState| s.toggle_hide(&id_hide)),
            )
            .on_press(move |s: &mut AppState| s.selected = vec![id_select.clone()])
            .on_double_press({
                let id = id.clone();
                move |s: &mut AppState| {
                    let name = s
                        .store
                        .document
                        .elements
                        .iter()
                        .find(|e| e.id == id)
                        .map(|e| e.label.clone().unwrap_or_default())
                        .unwrap_or_default();
                    s.renaming = Some((id.clone(), rune::TextEdit::new(name)));
                }
            })
    })
}

/// The floating layers panel, toggled by the chrome's "Layers" button.
pub(super) fn panel_view(
    root: El,
    s: &AppState,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
    canvas: Option<crate::themes::Chrome>,
) -> El {
    if !s.layers_panel {
        return root;
    }
    // Shared by the row keys and builders, which the list calls with the state of this commit.
    // Reused across unchanged commits (see RowsKey), so opening the panel on a long list costs
    // the O(N) build once, not on every frame; the version word below keeps Rune from calling
    // the key closure for every row while the order has not changed.
    let (rows, rows_version) = cached_rows(s);
    let count = rows.len();
    let key_rows = rows.clone();
    let build_rows = rows.clone();
    let palette = *p;
    let list = col()
        .key("layers-list")
        .role("list")
        .label("Layers")
        .focus_group()
        .gap(1.0)
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            count,
            ROW_HEIGHT,
            move |s: &AppState, i: usize| {
                let id = &s.store.document.elements[key_rows[i].index].id;
                std::borrow::Cow::Owned(format!("layer-row-{id}"))
            },
            move |s: &AppState, i: usize| layer_row(s, &palette, build_rows[i]),
        )
        .virtual_rows_version(rows_version);
    let mut body = col()
        .key("layers-body")
        .gap(6.0)
        .w_full()
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(small(p, "LAYERS"))
                .child(el().grow(1.0))
                .child(
                    button(p, "Scenes", s.scenes_layer)
                        .key("scenes-layer-toggle")
                        .label("Show scenes")
                        .help("Show scenes")
                        .on_press(|s: &mut AppState| s.toggle_scenes_layer()),
                )
                .child(small(p, format!("{count}"))),
        )
        .child(list);
    if count == 0 {
        body = body.child(small(p, "No objects yet"));
    }
    if s.scenes_layer {
        body = body.child(super::scenes::section(s, p, canvas));
    }
    let list = body;
    let panel_w = panel_width(p.scale);
    let bottom_reserve = if minimap_shown {
        20.0 + super::minimap::MINIMAP_H + 12.0
    } else {
        76.0
    };
    let max_h = (h - 78.0 - bottom_reserve).max(120.0);
    root.child(
        panel(p)
            .key("layers-panel")
            .pin(None, Some(78.0), Some(20.0), None)
            .w(panel_w)
            .max_h(max_h)
            .padding(p.sp(10.0).max(8.0))
            .child(
                col()
                    .key("layers-scroll")
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(list),
            ),
    )
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use crate::app::tests::{rect_at, rt_for, state};
    use crate::scene::{Document, Element, Store};
    use rune::Runtime;

    fn editor_token() -> usize {
        Box::leak(Box::new(0u8)) as *mut u8 as usize
    }

    fn el(id: &str, kind: &str) -> Element {
        let mut e = Element::new(kind, 0.0, 0.0);
        e.id = id.to_owned();
        e
    }

    fn doc_with(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Default::default()
        }
    }

    fn pairs(rows: &[RowSlot]) -> Vec<(usize, usize)> {
        rows.iter().map(|r| (r.index, r.number)).collect()
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn text_of(rt: &Runtime<AppState>, key: &str) -> Option<String> {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect_of(rt, key);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    fn key(k: rune::Key) -> rune::KeyEvent {
        rune::KeyEvent {
            key: k,
            mods: rune::Mods::default(),
        }
    }

    fn labelled_state() -> AppState {
        let mut s = state();
        let mut a = rect_at("a", 300.0, 300.0);
        a.label = Some("Old".into());
        s.store.document.elements.push(a);
        s.store.document.elements.push(rect_at("b", 500.0, 300.0));
        s.layers_panel = true;
        s
    }

    #[test]
    fn unchanged_document_reuses_the_cached_rows() {
        let editor = editor_token();
        let doc = doc_with(vec![
            el("a", "rect"),
            el("b", "ellipse"),
            el("c", "rect"),
            el("s", "scene"),
        ]);
        let (rows, version) = cached_rows_for(editor, &doc, 7);
        assert_eq!(
            pairs(&rows),
            vec![(2, 2), (1, 1), (0, 1)],
            "top first, scenes out"
        );
        let (again, again_version) = cached_rows_for(editor, &doc, 7);
        assert!(
            std::rc::Rc::ptr_eq(&rows, &again),
            "an unchanged commit reuses the build"
        );
        assert_eq!(
            version, again_version,
            "the virtual-rows version stays put on a reuse"
        );
    }

    #[test]
    fn a_revision_bump_rebuilds_the_rows() {
        // Commit, undo and redo all bump the revision; that bump alone must invalidate.
        let editor = editor_token();
        let doc = doc_with(vec![el("a", "rect"), el("b", "rect")]);
        let (rows, version) = cached_rows_for(editor, &doc, 7);
        let (next, next_version) = cached_rows_for(editor, &doc, 8);
        assert!(!std::rc::Rc::ptr_eq(&rows, &next));
        assert_ne!(version, next_version);
        assert_eq!(pairs(&next), pairs(&rows));
    }

    #[test]
    fn same_revision_replacement_rebuilds_the_rows() {
        // Opening another drawing (or adopting an external document) resets the revision to
        // the same value with the same length: the new elements allocation and the sampled
        // ids are what tell it apart from the drawing it replaced.
        let editor = editor_token();
        let doc = doc_with(vec![el("a", "rect"), el("b", "rect"), el("c", "rect")]);
        let (rows, version) = cached_rows_for(editor, &doc, 0);
        let replacement = doc_with(vec![
            el("x", "ellipse"),
            el("y", "ellipse"),
            el("z", "rect"),
        ]);
        let (next, next_version) = cached_rows_for(editor, &replacement, 0);
        assert!(
            !std::rc::Rc::ptr_eq(&rows, &next),
            "the replacement must not reuse the rows"
        );
        assert_ne!(version, next_version);
        assert_eq!(pairs(&next), vec![(2, 1), (1, 2), (0, 1)]);
    }

    #[test]
    fn reordering_at_the_same_revision_rebuilds_the_rows() {
        let editor = editor_token();
        let doc = doc_with(vec![el("a", "rect"), el("b", "rect"), el("c", "ellipse")]);
        let (rows, _) = cached_rows_for(editor, &doc, 3);
        let reordered = doc_with(vec![el("c", "ellipse"), el("b", "rect"), el("a", "rect")]);
        let (next, _) = cached_rows_for(editor, &reordered, 3);
        assert!(!std::rc::Rc::ptr_eq(&rows, &next));
        assert_eq!(pairs(&rows), vec![(2, 1), (1, 2), (0, 1)]);
        assert_eq!(pairs(&next), vec![(2, 2), (1, 1), (0, 1)]);
    }

    #[test]
    fn pushing_an_element_rebuilds_the_rows() {
        // A shape being drawn is pushed into the document in place: the length change is the
        // invalidation, with no revision bump to lean on.
        let editor = editor_token();
        let mut doc = doc_with(vec![el("a", "rect"), el("b", "rect"), el("c", "ellipse")]);
        let (rows, _) = cached_rows_for(editor, &doc, 1);
        doc.elements.push(el("d", "ellipse"));
        let (next, _) = cached_rows_for(editor, &doc, 1);
        assert!(!std::rc::Rc::ptr_eq(&rows, &next));
        assert_eq!(pairs(&next), vec![(3, 2), (2, 1), (1, 2), (0, 1)]);
    }

    #[test]
    fn in_place_property_edits_reuse_the_rows() {
        // Geometry, label, lock and hide edits made in place (a gesture, a draft rename) do
        // not move rows: the slots are reused and the visible row reads the fresh values.
        let editor = editor_token();
        let mut doc = doc_with(vec![el("a", "rect"), el("b", "rect")]);
        let (rows, _) = cached_rows_for(editor, &doc, 1);
        doc.elements[0].hidden = true;
        doc.elements[0].locked = true;
        doc.elements[1].label = Some("Renamed in place".into());
        doc.elements[1].x += 400.0;
        let (again, _) = cached_rows_for(editor, &doc, 1);
        assert!(std::rc::Rc::ptr_eq(&rows, &again));
    }

    #[test]
    fn multiple_editors_keep_separate_cached_rows() {
        let one = editor_token();
        let two = editor_token();
        let doc_one = doc_with(vec![el("a", "rect"), el("b", "ellipse")]);
        let doc_two = doc_with(vec![
            el("x", "ellipse"),
            el("y", "ellipse"),
            el("z", "rect"),
        ]);
        let (rows_one, _) = cached_rows_for(one, &doc_one, 0);
        let (rows_two, _) = cached_rows_for(two, &doc_two, 0);
        let (again_one, _) = cached_rows_for(one, &doc_one, 0);
        let (again_two, _) = cached_rows_for(two, &doc_two, 0);
        assert!(std::rc::Rc::ptr_eq(&rows_one, &again_one));
        assert!(std::rc::Rc::ptr_eq(&rows_two, &again_two));
        assert!(!std::rc::Rc::ptr_eq(&rows_one, &rows_two));
        assert_eq!(pairs(&rows_one), vec![(1, 1), (0, 1)]);
        assert_eq!(pairs(&rows_two), vec![(2, 1), (1, 2), (0, 1)]);
    }

    #[test]
    fn a_visible_row_stays_fresh_through_in_place_edits_hide_and_undo() {
        let mut rt = rt_for(labelled_state());
        assert_eq!(text_of(&rt, "layer-label-a").as_deref(), Some("Old"));
        // An in-place label edit (no commit) reaches the visible row, slots reused or not.
        rt.state.store.document.elements[0].label = Some("New".into());
        rt.frame(0.02);
        assert_eq!(text_of(&rt, "layer-label-a").as_deref(), Some("New"));
        // Hide through the row toggle, then undo it: the row follows both ways.
        click(&mut rt, "layer-hide-a");
        let hidden = |rt: &Runtime<AppState>| {
            rt.state
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == "a")
                .unwrap()
                .hidden
        };
        assert!(hidden(&rt), "the hide toggle hides its own row");
        rt.state.undo(false);
        rt.frame(0.02);
        assert!(!hidden(&rt), "undo unhides the row");
        assert!(has(&rt, "layer-row-a"));
    }

    #[test]
    fn typing_a_rename_reuses_the_rows_and_submitting_updates_the_label() {
        let mut s = labelled_state();
        s.renaming = Some(("a".into(), rune::TextEdit::new("Old")));
        let mut rt = rt_for(s);
        click(&mut rt, "layer-rename-a");
        rt.key(key(rune::Key::Text("x".into())));
        rt.frame(0.02);
        assert_eq!(rt.state.renaming.as_ref().unwrap().1.text, "Oldx");
        rt.key(key(rune::Key::Enter));
        rt.frame(0.02);
        assert!(rt.state.renaming.is_none(), "Enter closes the rename");
        assert_eq!(
            rt.state.store.document.elements[0].label.as_deref(),
            Some("Oldx"),
        );
        assert_eq!(text_of(&rt, "layer-label-a").as_deref(), Some("Oldx"));
    }

    #[test]
    fn replacing_the_store_at_the_same_revision_shows_the_new_rows() {
        let mut rt = rt_for(labelled_state());
        assert!(has(&rt, "layer-row-a") && has(&rt, "layer-row-b"));
        assert_eq!(rt.state.store.revision, 0);
        let replacement = doc_with(vec![el("x", "rect"), el("y", "rect")]);
        rt.state.store = Store::new(replacement).unwrap();
        rt.state.selected.clear();
        rt.frame(0.02);
        assert_eq!(
            rt.state.store.revision, 0,
            "the trap this test guards: same revision"
        );
        assert!(
            has(&rt, "layer-row-x") && has(&rt, "layer-row-y"),
            "the new drawing is listed"
        );
        assert!(
            !has(&rt, "layer-row-a") && !has(&rt, "layer-row-b"),
            "the old rows are gone"
        );
    }

    #[test]
    fn two_editors_open_at_once_keep_their_own_rows() {
        let mut rt_one = rt_for(labelled_state());
        let mut s_two = state();
        s_two
            .store
            .document
            .elements
            .push(rect_at("x", 300.0, 300.0));
        s_two
            .store
            .document
            .elements
            .push(rect_at("y", 500.0, 300.0));
        s_two
            .store
            .document
            .elements
            .push(rect_at("z", 700.0, 300.0));
        s_two.layers_panel = true;
        let mut rt_two = rt_for(s_two);
        rt_one.frame(0.02);
        rt_two.frame(0.02);
        rt_one.frame(0.02);
        assert!(has(&rt_one, "layer-row-a") && !has(&rt_one, "layer-row-x"));
        assert!(has(&rt_two, "layer-row-x") && has(&rt_two, "layer-row-z"));
        assert!(!has(&rt_two, "layer-row-a"));
    }
}
