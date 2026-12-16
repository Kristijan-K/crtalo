//! Spatial tiles for interactive canvases.
//!
//! A canvas with a thousand elements does not need a thousand retained nodes, nor a rebuild for
//! every pan frame. It needs the screen split into a handful of squares, each square drawn once
//! into Rune's offscreen cache, and the whole set moved by a `Live` offset that costs nothing
//! per frame.
//!
//! `TileSource` builds that set from the document's spatial index. Tiles that contain nothing
//! are skipped, elements that paint the same way are merged into one vector canvas per tile, and
//! each tile's slices are keyed by a hash of everything they draw. While the hash is unchanged the
//! key is unchanged, so Rune keeps the mounted subtree, its `El::cache_key` texture, and never
//! calls `build` again. A pan inside one tile bumps no version at all; crossing a tile boundary
//! mounts only the entering tiles.
//!
//! Two rules shape the tile layout:
//!
//! * Tiles are disjoint rectangles clipped hard to their own square, so they never overlap a
//!   pixel. Painting them in any order is pixel-exact, while the paint order inside each clip
//!   rectangle is the document's exact `paint_order`.
//! * A subtree containing an image (`El::pixels`) disables `El::cache` for every ancestor, so an
//!   image is never part of a cached slice. It gets a slice of its own, uncached, and the vector
//!   slices on either side of it keep their textures.

use super::{
    RenderContext, Theme, append_batched_vector_clipped, can_batch_vector, element_fingerprint,
    is_pixels_element, paint_order, picture_pixels, picture_slot, render_element_into_tile,
    render_element_into_tile_clipped,
};
use crate::assets::{Assets, Picture};
use crate::geometry::{self, Index, Point};
use crate::scene::{Document, Element, Viewport};
use crate::spatial::DocCache;
use rune::{Color, El, Live, Pixels, Shape, VirtualItems, canvas, el};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Side of one tile in device pixels. At 1x that is 508 points, so even with `+1px` floor/ceil
/// expansion on a fractional pan (`509 <= 512`) it stays inside Rune's 64px texture bucket
/// (`512×512`, 1 MiB at 4 B/px on SDR or 2 MiB on HDR). Rune's 32 MiB SDR cache budget then
/// holds 32 tiles instead of spilling into the 576px bucket while keeping tile count and
/// cross-tile element duplication low.
pub const TILE_PX: f32 = 508.0;

/// A defensive cap on how many tiles one axis may cover. An ordinary viewport needs a handful;
/// past this a corrupted viewport would ask for millions of tiles.
const MAX_TILE_SPAN: i32 = 64;

/// The most tiles a live zoom gesture may mount.
///
/// A 508-device-pixel tile sits in the `512×512` bucket (1 MiB at 4 B/px on SDR), and Rune's
/// default cache budget is 32 MiB (32 tiles), so zooming out while the tiles still carry the old
/// tile zoom stays safely inside the budget instead of evicting cached slices and mounting a
/// screenful in one frame. The live range keeps the tiles nearest the window up to this many;
/// the settle rebuilds at the new tile zoom, where the same window needs a handful.
const MAX_LIVE_ZOOM_TILES: usize = 30;

/// The side of one tile in window points, for a window at `display_scale` (2 on a HiDPI screen).
///
/// Tiles are sized in device pixels so every cached texture costs the same memory: 508 points at
/// 1x, 254 points at 2x, and ~169.3 points at 3x are all ~508 device pixels and stay inside the
/// `512×512` bucket even with fractional pan rounding.
pub fn tile_points(display_scale: f32) -> f32 {
    let scale = if display_scale.is_finite() {
        display_scale.max(1.0)
    } else {
        1.0
    };
    (TILE_PX / scale).clamp(127.0, TILE_PX)
}

/// A zoom usable for rasterization: finite, positive, and inside the range the document format
/// allows. A corrupted or not-yet-known zoom falls back to 1x rather than poisoning geometry.
fn sanitize_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0.0 {
        zoom.clamp(1e-4, 64.0)
    } else {
        1.0
    }
}

/// One slice of a tile: a run of elements that share one cache texture.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub struct TileSliceInfo {
    /// The `VirtualItems` key. It carries the slice's content hash, so it changes exactly when
    /// something the slice draws changes.
    pub key: String,
    /// Whether this slice renders through `El::cache_key`.
    pub cached: bool,
    /// The number of document elements in the slice.
    pub elements: usize,
    /// The content hash in the key.
    pub hash: u64,
}

/// One element resolved for drawing, shared by every tile it touches in this snapshot.
struct Prepared {
    /// The element with its pin resolved and, for a chart, its linked table resolved.
    element: Element,
    /// The element's own paths in world units.
    strokes: Vec<Vec<Point>>,
    /// The image to draw, for the one kind that paints pixels.
    picture: Option<Picture>,
    /// The Markdown card's scroll, when the live window asked for one.
    scroll: Option<f32>,
    /// Why a linked chart cannot resolve, so it draws its error card.
    link_error: Option<String>,
    /// The same value the full renderer memoizes this element's drawing under.
    fingerprint: u64,
}

/// A document snapshot every tile of one content generation is built from.
///
/// It is replaced only when the document, theme, zoom at which tiles are rasterized, scroll,
/// filter or assets change: never for a pan. A tile that enters later is built from it without
/// touching the editor's live state.
struct Snapshot {
    document: Rc<Document>,
    doc_cache: Rc<DocCache>,
    theme: Theme,
    mine: Option<crate::ink::HandProfile>,
    scroll: HashMap<String, f32>,
    only: Option<HashSet<String>>,
    exclude: HashSet<String>,
    /// Every image the document refers to, looked up once per snapshot.
    pictures: HashMap<String, Picture>,
    /// The zoom tiles are rasterized at. The camera scales them live from here.
    tile_zoom: f32,
    /// The side of one tile in that rasterized space, in points.
    tile_px: f32,
    /// The side of one tile in world units: `tile_px / tile_zoom`.
    world_tile: f32,
    /// For each document element, its rank in `paint_order`.
    paint_rank: Rc<Vec<usize>>,
    /// Everything this snapshot draws, without the filter or the visible range: a snapshot with
    /// the same word can share every element the previous one prepared.
    content_key: u64,
}

/// One slice of a tile, ready to build.
struct TileEntry {
    tx: i32,
    ty: i32,
    /// The slice's top-left in the camera's rasterized space.
    origin: Point,
    hash: u64,
    cached: bool,
    elements: Vec<Rc<Prepared>>,
}

struct TileState {
    tile_px: f32,
    tile_zoom: f32,
    world_tile: f32,
    /// The centre of the viewport in world units, for mount priority.
    viewport_center: [f32; 2],
    /// Slice key to slice.
    tiles: HashMap<String, TileEntry>,
    /// Tile coordinate to its slice keys, in draw order inside the tile.
    by_tile: HashMap<(i32, i32), Vec<String>>,
    /// Every slice key in deterministic back-to-front order.
    keys: Vec<String>,
    snapshot: Option<Snapshot>,
    /// Every element resolved for `snapshot`, shared by the tiles that draw it and kept across a
    /// filter or range change that leaves the content alone.
    prepared: HashMap<usize, Rc<Prepared>>,
    /// The inputs of the last `sync_content`, as one word. A commit that sends the same inputs
    /// again returns before rebuilding anything.
    last_sync_key: Option<u64>,
    /// The `content_key` for which all eligible `INK_SHAPES` entries have been pre-warmed.
    prewarm_done_key: Option<u64>,
    visible_range: [i32; 4],
    has_range: bool,
    content_gen: u64,
    panning: bool,
    overview: bool,
    /// Element-instances the last sync_viewport_only built for entering tiles. The gesture
    /// layer measures pan/zoom pressure from this plus its own timing.
    nav_entering_elements: usize,
    /// Content generation the nav memos below belong to. Any snapshot replacement bumps
    /// content_gen (both sync paths), which invalidates both memos at once.
    nav_memo_gen: u64,
    /// Tile coords proven empty for nav_memo_gen. Empty tiles have no by_tile entry, so
    /// without this memo every boundary crossing re-queries and re-sorts them.
    nav_empty: HashSet<(i32, i32)>,
    /// Tile coords whose elements were already prepared by directional prefetch for
    /// nav_memo_gen, so a continuing pan does not re-prepare the same ring every event.
    nav_prefetched: HashSet<(i32, i32)>,
}

impl Default for TileState {
    fn default() -> Self {
        Self {
            tile_px: TILE_PX,
            tile_zoom: 1.0,
            world_tile: TILE_PX,
            viewport_center: [0.0, 0.0],
            tiles: HashMap::new(),
            by_tile: HashMap::new(),
            keys: Vec::new(),
            snapshot: None,
            prepared: HashMap::new(),
            last_sync_key: None,
            prewarm_done_key: None,
            visible_range: [0; 4],
            has_range: false,
            content_gen: 0,
            panning: false,
            overview: false,
            nav_entering_elements: 0,
            nav_memo_gen: 0,
            nav_empty: HashSet::new(),
            nav_prefetched: HashSet::new(),
        }
    }
}

/// The spatial source of tiles for `El::virtual_items`.
///
/// Hold one per canvas in the app state and hand it to the camera element:
///
/// ```text
/// viewport (clipped, fixed)
///   camera (origin top-left, live offset = pan, live scale = zoom / tile_zoom)
///     virtual_items(source)
/// ```
///
/// `sync_content` snapshots what to draw; `sync_viewport_only` shifts the mounted window while a
/// pan crosses a tile boundary. Between those calls a pan is a `Live` offset on the camera and
/// rebuilds nothing.
///
/// The camera's origin must be its top-left corner and its live scale must be `zoom / tile_zoom`:
/// tile positions are in the rasterized space, so scaling that space by the ratio and offsetting
/// it by the pan puts every tile exactly where the full renderer would draw its elements.
pub struct TileSource {
    version: Cell<u64>,
    state: RefCell<TileState>,
}

impl TileSource {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            version: Cell::new(1),
            state: RefCell::new(TileState::default()),
        })
    }

    /// The version Rune polls for changes. It moves only when mounted keys change.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn version(&self) -> u64 {
        self.version.get()
    }

    /// The zoom tiles are currently rasterized at.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn tile_zoom(&self) -> f32 {
        self.state.borrow().tile_zoom
    }

    /// The side of one tile in window points at that zoom.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn tile_px(&self) -> f32 {
        self.state.borrow().tile_px
    }

    /// The side of one tile in world units.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn world_tile(&self) -> f32 {
        self.state.borrow().world_tile
    }

    /// How many content snapshots have been taken. A caller can watch this to know when the
    /// document, theme, zoom, scroll, filter or images it passes actually changed.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn content_gen(&self) -> u64 {
        self.state.borrow().content_gen
    }

    /// The visible tile range `[min_tx, min_ty, max_tx, max_ty]`, once a snapshot exists.
    pub fn visible_range(&self) -> Option<[i32; 4]> {
        let state = self.state.borrow();
        state.has_range.then_some(state.visible_range)
    }

    /// Whether `viewport`/`size` would change the mounted tile range, without modifying state.
    pub fn would_cross_range(&self, viewport: &Viewport, size: [f32; 2]) -> bool {
        let state = self.state.borrow();
        if !state.has_range {
            return false;
        }
        range_for_state(
            state.overview,
            viewport,
            size,
            state.world_tile,
            state.tile_zoom,
        ) != state.visible_range
    }

    /// Pre-build cold `INK_SHAPES` entries nearest the current viewport centre for the active
    /// snapshot within `budget`. Returns `true` while more cold entries remain (so an idle poll
    /// can schedule another tick), and returns `false` in O(1) once the snapshot is warm.
    #[allow(dead_code)]
    pub fn prewarm_ink(&self, budget: std::time::Duration) -> bool {
        let (doc, center, theme, mine, tile_zoom, content_key) = {
            let state = self.state.borrow();
            let Some(snapshot) = state.snapshot.as_ref() else {
                return false;
            };
            if state.prewarm_done_key == Some(snapshot.content_key) {
                return false;
            }
            (
                Rc::clone(&snapshot.document),
                state.viewport_center,
                snapshot.theme,
                snapshot.mine,
                snapshot.tile_zoom,
                snapshot.content_key,
            )
        };
        let more =
            super::prewarm_ink_step_at_zoom(&doc, center, &theme, mine.as_ref(), tile_zoom, budget);
        if !more {
            let mut state = self.state.borrow_mut();
            if state
                .snapshot
                .as_ref()
                .is_some_and(|s| s.content_key == content_key)
            {
                state.prewarm_done_key = Some(content_key);
            }
        }
        more
    }

    /// The number of elements in the current snapshot, or zero before the first sync.
    pub fn element_count(&self) -> usize {
        self.state
            .borrow()
            .snapshot
            .as_ref()
            .map_or(0, |s| s.document.elements.len())
    }

    /// Element-instances in the currently mounted slices (summed over slice element lists;
    /// the slice map is bounded by the visible range, so this stays cheap per pan event).
    /// This is the measured size of the set a pan crossing has to rasterize.
    pub fn mounted_element_count(&self) -> usize {
        self.state
            .borrow()
            .tiles
            .values()
            .map(|entry| entry.elements.len())
            .sum()
    }

    /// Element-instances the most recent sync_viewport_only built for entering tiles.
    pub fn last_entering_elements(&self) -> usize {
        self.state.borrow().nav_entering_elements
    }

    /// Tell the tile source whether an interactive pan gesture is in flight. While panning,
    /// recently exited tiles stay mounted inside a one-tile hysteresis band so back-and-forth pans
    /// avoid redundant `VirtualItems` remounts; when the pan ends, off-range tiles are pruned.
    pub fn set_panning(&self, panning: bool) {
        let mut guard = self.state.borrow_mut();
        let state = &mut *guard;
        let was_panning = state.panning;
        state.panning = panning;
        if was_panning && !panning && state.has_range {
            let [x0, y0, x1, y1] = state.visible_range;
            let leaving: Vec<(i32, i32)> = state
                .by_tile
                .keys()
                .copied()
                .filter(|&(tx, ty)| tx < x0 || tx > x1 || ty < y0 || ty > y1)
                .collect();
            if !leaving.is_empty() {
                for coord in leaving {
                    if let Some(keys) = state.by_tile.remove(&coord) {
                        for key in keys {
                            state.tiles.remove(&key);
                        }
                    }
                }
                let keys = ordered_keys(&state.by_tile);
                let changed = state.keys != keys;
                state.keys = keys;
                drop(guard);
                if changed {
                    self.version.set(self.version.get().wrapping_add(1));
                }
            }
        }
    }

    /// Drop all mounted tiles and snapshot state, bumping the version if any keys were mounted.
    pub fn clear(&self) {
        let mut guard = self.state.borrow_mut();
        let state = &mut *guard;
        let had_keys = !state.keys.is_empty();
        state.tiles.clear();
        state.by_tile.clear();
        state.keys.clear();
        state.prepared.clear();
        state.snapshot = None;
        state.visible_range = [0; 4];
        state.has_range = false;
        state.last_sync_key = None;
        state.prewarm_done_key = None;
        state.overview = false;
        drop(guard);
        if had_keys {
            self.version.set(self.version.get().wrapping_add(1));
        }
    }

    /// Every slice key in the order Rune mounts them.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn slice_keys(&self) -> Vec<String> {
        self.state.borrow().keys.clone()
    }

    /// The built tiles, with the slices each holds, for diagnostics and tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn tile_slices(&self) -> Vec<(i32, i32, Vec<TileSliceInfo>)> {
        let state = self.state.borrow();
        let mut out: Vec<(i32, i32, Vec<TileSliceInfo>)> = state
            .by_tile
            .iter()
            .map(|(&(tx, ty), keys)| {
                let slices = keys
                    .iter()
                    .filter_map(|key| {
                        let entry = state.tiles.get(key)?;
                        Some(TileSliceInfo {
                            key: key.clone(),
                            cached: entry.cached,
                            elements: entry.elements.len(),
                            hash: entry.hash,
                        })
                    })
                    .collect();
                (tx, ty, slices)
            })
            .collect();
        out.sort_unstable_by_key(|(tx, ty, _)| (*ty, *tx));
        out
    }

    /// Snapshot `document` and rebuild every visible tile.
    ///
    /// `tile_zoom` is the zoom the tiles are rasterized at, which the camera will scale live to
    /// the viewport's current zoom; `display_scale` is the window's device scale, so tiles stay a
    /// constant size in device pixels. `exclude` holds the ids the editor draws itself, such as
    /// the element being dragged, and `viewport`/`size` locate the camera the tiles hang under.
    ///
    /// The mounted keys change only where the drawing changed, so an edit remounts the one to four
    /// tiles it touches and leaves every other texture resident.
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn sync_content(
        &self,
        document: &Document,
        context: &RenderContext,
        tile_zoom: f32,
        display_scale: f32,
        exclude: &HashSet<String>,
        viewport: &Viewport,
        size: [f32; 2],
    ) {
        self.sync_content_with_key(
            document,
            context,
            tile_zoom,
            display_scale,
            exclude,
            viewport,
            size,
            None,
        );
    }

    /// Like [`Self::sync_content`], with an optional immutable snapshot `doc_key` forwarded to
    /// [`DocCache::cached_for_key`] so unchanged committed or frozen documents skip O(total points)
    /// structural hashing.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_content_with_key(
        &self,
        document: &Document,
        context: &RenderContext,
        tile_zoom: f32,
        display_scale: f32,
        exclude: &HashSet<String>,
        viewport: &Viewport,
        size: [f32; 2],
        doc_key: Option<u64>,
    ) {
        let tile_px = tile_points(display_scale);
        let tile_zoom = sanitize_zoom(tile_zoom);
        let world_tile = tile_px / tile_zoom;
        let range = live_range(viewport, size, world_tile, tile_zoom);
        let theme = Theme::new(document, context);
        // The images this document draws, looked up once: their load state is part of what the
        // tiles show, so a picture that finishes decoding rebuilds the tiles that hold it.
        let mut pictures = HashMap::new();
        for element in &document.elements {
            if element.kind != "image" {
                continue;
            }
            if let Some(image) = &element.image {
                let px = picture_pixels(element, tile_zoom);
                pictures
                    .entry(picture_slot(image, px))
                    .or_insert_with(|| context.assets.picture_as(&image.asset, &image.colors, px));
            }
        }
        // The gate. Most commits during a gesture re-send exactly what the last one did: a rigid
        // drag keeps the drag-start document and the same excluded ids, a snap-guide frame only
        // adds a line to the overlay, and a click elsewhere leaves the drawing alone. Comparing
        // one word for all of it returns before any of the work below: no document clone, no
        // element resolved, and no mounted key touched.
        let doc_cache = DocCache::cached_for_key(document, doc_key);
        let content = content_key(
            doc_cache.fingerprint(),
            context,
            &theme,
            tile_zoom,
            tile_px,
            &pictures,
        );
        let key = sync_key(content, exclude, range);
        {
            let mut state = self.state.borrow_mut();
            if state.last_sync_key == Some(key) {
                // The mount priority follows the viewport even when nothing is rebuilt.
                state.viewport_center = viewport_center(viewport, size);
                return;
            }
        }
        let paint_rank = Rc::new(paint_ranks(document));
        let snapshot = Snapshot {
            document: Rc::new(document.clone()),
            doc_cache,
            theme,
            mine: context.mine.copied(),
            scroll: context.scroll.cloned().unwrap_or_default(),
            only: context.only.cloned(),
            exclude: exclude.clone(),
            pictures,
            tile_zoom,
            tile_px,
            world_tile,
            paint_rank,
            content_key: content,
        };
        let coords = tile_coords(range);

        let mut guard = self.state.borrow_mut();
        let state = &mut *guard;
        // A filter or a visible range alone changed: every element is prepared exactly as it was,
        // so reuse the resolved elements instead of resolving pins, charts and paths again.
        let mut prepared = if state
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.content_key == content)
        {
            std::mem::take(&mut state.prepared)
        } else {
            HashMap::new()
        };
        prepared.retain(|&index, _| index < document.elements.len());
        let (tiles, by_tile) = build_tiles(&snapshot, &coords, &mut prepared);
        let keys = ordered_keys(&by_tile);

        let first = state.snapshot.is_none();
        let changed = state.keys != keys;
        state.tile_px = tile_px;
        state.tile_zoom = tile_zoom;
        state.world_tile = world_tile;
        state.viewport_center = viewport_center(viewport, size);
        state.tiles = tiles;
        state.by_tile = by_tile;
        state.keys = keys;
        state.snapshot = Some(snapshot);
        state.prepared = prepared;
        state.visible_range = range;
        state.has_range = true;
        state.last_sync_key = Some(key);
        state.overview = false;
        state.content_gen = state.content_gen.wrapping_add(1);
        drop(guard);
        if first || changed {
            self.version.set(self.version.get().wrapping_add(1));
        }
    }

    /// Populate coarse overview tiles by sharing `crisp`'s snapshot (`Rc<Document>`,
    /// `Rc<DocCache>`, `Rc<Vec<usize>>`) without cloning the document or rebuilding the spatial
    /// index.
    pub fn sync_overview_from(
        &self,
        crisp: &TileSource,
        overview_zoom: f32,
        viewport: &Viewport,
        size: [f32; 2],
    ) {
        if std::ptr::eq(self, crisp) {
            return;
        }
        let overview_zoom = sanitize_zoom(overview_zoom);
        let (snapshot, range, overview_content, overview_key) = {
            let crisp_guard = crisp.state.borrow();
            let Some(crisp_snap) = crisp_guard.snapshot.as_ref() else {
                drop(crisp_guard);
                self.clear();
                return;
            };
            let tile_px = crisp_snap.tile_px;
            let world_tile = tile_px / overview_zoom;
            let range = overview_range(viewport, size, world_tile);
            let overview_content = overview_content_key(crisp_snap.content_key, overview_zoom);
            let overview_key = sync_key(overview_content, &crisp_snap.exclude, range);
            {
                let mut state = self.state.borrow_mut();
                if state.last_sync_key == Some(overview_key) {
                    state.viewport_center = viewport_center(viewport, size);
                    return;
                }
            }
            let snapshot = Snapshot {
                document: Rc::clone(&crisp_snap.document),
                doc_cache: Rc::clone(&crisp_snap.doc_cache),
                theme: crisp_snap.theme,
                mine: crisp_snap.mine,
                scroll: crisp_snap.scroll.clone(),
                only: crisp_snap.only.clone(),
                exclude: crisp_snap.exclude.clone(),
                pictures: crisp_snap.pictures.clone(),
                tile_zoom: overview_zoom,
                tile_px,
                world_tile,
                paint_rank: Rc::clone(&crisp_snap.paint_rank),
                content_key: overview_content,
            };
            (snapshot, range, overview_content, overview_key)
        };
        let coords = tile_coords(range);
        let tile_px = snapshot.tile_px;
        let world_tile = snapshot.world_tile;
        let doc_len = snapshot.document.elements.len();

        let mut guard = self.state.borrow_mut();
        let state = &mut *guard;
        let mut prepared = if state
            .snapshot
            .as_ref()
            .is_some_and(|s| s.content_key == overview_content)
        {
            std::mem::take(&mut state.prepared)
        } else {
            HashMap::new()
        };
        prepared.retain(|&index, _| index < doc_len);
        let (tiles, by_tile) = build_tiles(&snapshot, &coords, &mut prepared);
        let keys = ordered_keys(&by_tile);

        let changed = state.keys != keys;
        state.tile_px = tile_px;
        state.tile_zoom = overview_zoom;
        state.world_tile = world_tile;
        state.viewport_center = viewport_center(viewport, size);
        state.tiles = tiles;
        state.by_tile = by_tile;
        state.keys = keys;
        state.snapshot = Some(snapshot);
        state.prepared = prepared;
        state.visible_range = range;
        state.has_range = true;
        state.last_sync_key = Some(overview_key);
        state.overview = true;
        state.content_gen = state.content_gen.wrapping_add(1);
        drop(guard);
        if changed {
            self.version.set(self.version.get().wrapping_add(1));
        }
    }

    /// Move the mounted window after a pan, without rebuilding any tile that stays.
    ///
    /// This is the fast path for a pan handler: if the visible tile range is unchanged (most
    /// frames) it reads a few numbers and returns `false`. Only when the pan crosses a tile
    /// boundary does it build the entering tiles from the cached snapshot and bump the version.
    /// Returns whether the range changed.
    pub fn sync_viewport_only(&self, viewport: &Viewport, size: [f32; 2]) -> bool {
        let mut guard = self.state.borrow_mut();
        let state = &mut *guard;
        if !state.has_range {
            return false;
        }
        let range = range_for_state(
            state.overview,
            viewport,
            size,
            state.world_tile,
            state.tile_zoom,
        );
        let center = viewport_center(viewport, size);
        if range == state.visible_range {
            state.viewport_center = center;
            // No crossing, no work: report 0 entering elements rather than the last
            // crossing value, or repeated cheap frames would re-record a heavy sample.
            state.nav_entering_elements = 0;
            return false;
        }
        let [x0, y0, x1, y1] = range;
        let Some(snapshot) = state.snapshot.as_ref() else {
            // No snapshot (never synced, or cleared): no entering work to report.
            state.nav_entering_elements = 0;
            return false;
        };
        let next_sync_key = sync_key(snapshot.content_key, &snapshot.exclude, range);
        // Invalidate the nav memos when the snapshot generation moved (checked here and in
        // prefetch_direction, the only two readers).
        if state.nav_memo_gen != state.content_gen {
            state.nav_memo_gen = state.content_gen;
            state.nav_empty.clear();
            state.nav_prefetched.clear();
        }
        let entering: Vec<(i32, i32)> = tile_coords(range)
            .into_iter()
            .filter(|coord| !state.by_tile.contains_key(coord) && !state.nav_empty.contains(coord))
            .collect();
        // Entering work is reset every crossing, so a stale heavy value cannot budget the
        // next settle's mounts; it is set again below when this call actually builds.
        state.nav_entering_elements = 0;
        if !entering.is_empty() {
            // Elements already resolved for this content generation are shared, so entering tiles
            // do not resolve every pin, chart link and path in them again.
            let attempted = entering.clone();
            let prepared = &mut state.prepared;
            let (tiles, by_tile) = build_tiles(snapshot, &entering, prepared);
            state.nav_entering_elements = tiles.values().map(|entry| entry.elements.len()).sum();
            // Coords that built nothing are empty for this snapshot: memoise them so a
            // pan oscillating over sparse space does not re-query them on every crossing.
            // The memo is capped so a sweep across a huge empty document cannot grow it
            // without bound; clearing it only costs the queries it saved.
            if state.nav_empty.len() < 4096 {
                for coord in attempted {
                    if !by_tile.contains_key(&coord) {
                        state.nav_empty.insert(coord);
                    }
                }
            }
            for (key, entry) in tiles {
                state.tiles.insert(key, entry);
            }
            for (coord, keys) in by_tile {
                state.by_tile.insert(coord, keys);
            }
        }
        let pad = i32::from(state.panning && !state.overview);
        let [kx0, ky0, kx1, ky1] = [
            x0.saturating_sub(pad),
            y0.saturating_sub(pad),
            x1.saturating_add(pad),
            y1.saturating_add(pad),
        ];
        let leaving: Vec<(i32, i32)> = state
            .by_tile
            .keys()
            .copied()
            .filter(|&(tx, ty)| tx < kx0 || tx > kx1 || ty < ky0 || ty > ky1)
            .collect();
        for coord in leaving {
            if let Some(keys) = state.by_tile.remove(&coord) {
                for key in keys {
                    state.tiles.remove(&key);
                }
            }
        }
        let keys = ordered_keys(&state.by_tile);
        let changed = state.keys != keys;
        state.keys = keys;
        state.visible_range = range;
        state.viewport_center = center;
        // Keep the sync gate aligned with the mounted range so a subsequent `sync_content` with
        // unchanged content and range early-outs without cloning or rebuilding.
        state.last_sync_key = Some(next_sync_key);
        drop(guard);
        if changed {
            self.version.set(self.version.get().wrapping_add(1));
        }
        true
    }

    /// Prepare (resolve) the elements of the tiles just past the leading edge of the
    /// visible range, in the direction the window centre is travelling in world units,
    /// without mounting anything: no keys change, no version bumps, and Rune rasterizes
    /// nothing. The expensive half of entering a tile — resolving pins, chart links and
    /// stroke paths for elements the prepared cache has never seen — is spread over the
    /// frames before the crossing; mounting the tile at the crossing then only groups and
    /// hashes already-resolved elements. Bounded by max_tiles attempted coords and a soft
    /// budget of newly prepared elements; empty coords are memoised (see nav_empty) and
    /// already-prepared coords are skipped, so a reversing or oscillating pan neither
    /// re-prepares the same ring nor mounts tiles it may never reach. Returns how many
    /// elements were newly prepared.
    pub fn prefetch_direction(
        &self,
        viewport: &Viewport,
        size: [f32; 2],
        world_direction: [f32; 2],
        max_tiles: usize,
        budget_elements: usize,
    ) -> usize {
        let len = (world_direction[0] * world_direction[0]
            + world_direction[1] * world_direction[1])
            .sqrt();
        if !len.is_finite() || len <= 0.0 || max_tiles == 0 {
            return 0;
        }
        let nx = world_direction[0] / len;
        let ny = world_direction[1] / len;
        let mut guard = self.state.borrow_mut();
        // Through a &mut TileState (not the RefMut deref) the disjoint snapshot/prepared
        // field borrows below are accepted, as in sync_viewport_only.
        let state = &mut *guard;
        if !state.has_range || state.snapshot.is_none() {
            return 0;
        }
        if state.nav_memo_gen != state.content_gen {
            state.nav_memo_gen = state.content_gen;
            state.nav_empty.clear();
            state.nav_prefetched.clear();
        }
        let range = range_for_state(
            state.overview,
            viewport,
            size,
            state.world_tile,
            state.tile_zoom,
        );
        let [x0, y0, x1, y1] = range;
        // Leading edge: the ring just outside the range on the side the window moves
        // toward. A component under a quarter of the direction is treated as no travel
        // on that axis, so a near-axis pan prefetches one column/row, not diagonals.
        let lead_col = if nx > 0.25 {
            Some(x1 + 1)
        } else if nx < -0.25 {
            Some(x0 - 1)
        } else {
            None
        };
        let lead_row = if ny > 0.25 {
            Some(y1 + 1)
        } else if ny < -0.25 {
            Some(y0 - 1)
        } else {
            None
        };
        if lead_col.is_none() && lead_row.is_none() {
            return 0;
        }
        let centre = ((x0 + x1) / 2, (y0 + y1) / 2);
        let mut coords: Vec<(i32, i32)> = Vec::new();
        if let Some(tx) = lead_col {
            for ty in y0..=y1 {
                coords.push((tx, ty));
            }
        }
        if let Some(ty) = lead_row {
            for tx in x0..=x1 {
                coords.push((tx, ty));
            }
        }
        if let (Some(tx), Some(ty)) = (lead_col, lead_row) {
            coords.push((tx, ty));
        }
        // Centre-out, so a tight budget is spent on the tiles the eye reaches first.
        coords.sort_unstable_by_key(|&(tx, ty)| {
            let dx = tx - centre.0;
            let dy = ty - centre.1;
            dx * dx + dy * dy
        });
        coords.dedup();
        let snapshot = state.snapshot.as_ref().expect("snapshot checked above");
        let cache: &DocCache = &snapshot.doc_cache;
        let mut index: Option<Index<'_>> = None;
        let mut attempted = 0usize;
        let mut prepared_new = 0usize;
        for (tx, ty) in coords {
            if attempted >= max_tiles || (attempted > 0 && prepared_new >= budget_elements) {
                break;
            }
            let coord = (tx, ty);
            if state.by_tile.contains_key(&coord)
                || state.nav_empty.contains(&coord)
                || state.nav_prefetched.contains(&coord)
            {
                continue;
            }
            attempted += 1;
            let before = state.prepared.len();
            match build_tile(snapshot, &mut index, &mut state.prepared, cache, tx, ty) {
                None => {
                    state.nav_empty.insert(coord);
                }
                Some(_) => {
                    // Entries are deliberately dropped: prefetch warms the shared prepared
                    // cache only. The crossing rebuilds this tile from it and mounts it.
                    state.nav_prefetched.insert(coord);
                    prepared_new += state.prepared.len().saturating_sub(before);
                }
            }
        }
        prepared_new
    }
}

impl VirtualItems for TileSource {
    fn version(&self) -> u64 {
        self.version.get()
    }

    fn keys(&self) -> Vec<String> {
        self.state.borrow().keys.clone()
    }

    fn build(&self, key: &str) -> El {
        let guard = self.state.borrow();
        let state = &*guard;
        let Some(entry) = state.tiles.get(key) else {
            return el().absolute(0.0, 0.0);
        };
        let Some(snapshot) = state.snapshot.as_ref() else {
            return el().absolute(0.0, 0.0);
        };
        build_slice(state, snapshot, entry)
    }

    /// Mount every tile of an ordinary viewport (including its 1-tile margin) in one commit, so a
    /// pan crossing bumps Rune's `commit_gen` once instead of defeating `RasterPass::Elide` across
    /// consecutive frames and leaving entering corner tiles blank. Coarse overview tiles (each
    /// covering 4x world area) and very wide sweeps beyond `MAX_LIVE_ZOOM_TILES` are still budgeted.
    fn mount_budget(&self) -> Option<usize> {
        let state = self.state.borrow();
        let keys = state.keys.len();
        if state.overview && keys > 4 {
            return Some(4);
        }
        // A crisp crossing that just built a heavy entering set spreads its raster over
        // frames instead of mounting every entering tile in the crossing frame. Light
        // crossings (the overwhelmingly common case) keep the mount-everything fast path.
        if !state.overview && state.nav_entering_elements >= 800 && keys > 4 {
            return Some(4);
        }
        (keys > MAX_LIVE_ZOOM_TILES).then_some(12)
    }

    fn mount_priority(&self, key: &str) -> f32 {
        let guard = self.state.borrow();
        let state = &*guard;
        let Some(entry) = state.tiles.get(key) else {
            return f32::INFINITY;
        };
        let centre = [
            entry.origin[0] + state.world_tile / 2.0,
            entry.origin[1] + state.world_tile / 2.0,
        ];
        let dx = centre[0] - state.viewport_center[0];
        let dy = centre[1] - state.viewport_center[1];
        (dx * dx + dy * dy).max(0.0)
    }
}

/// Build the dot pattern for a canvas grid.
///
/// A 24-point dot grid is thousands of fills, and rebuilding it on every pan frame is exactly the
/// work tiles exist to avoid. This draws one dot into a tiny repeating `Pixels` texture and
/// caches the texture per `(spacing, colour)`, so a pan moves one clipped quad and allocates
/// nothing.
pub struct DotGrid {
    /// A short LRU of cells, keyed by spacing in pixels and packed RGBA colour.
    cells: RefCell<Vec<(u32, u32, Pixels)>>,
    /// The pattern's live offset. Updating it moves the tiled quad without a rebuild.
    offset: Live<[f32; 2]>,
}

impl Default for DotGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl DotGrid {
    pub fn new() -> Self {
        Self {
            cells: RefCell::new(Vec::new()),
            offset: Live::new([0.0, 0.0]),
        }
    }

    /// The number of cached cells. Diagnostics and tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn cached(&self) -> usize {
        self.cells.borrow().len()
    }

    /// The repeating dot cell for `spacing` pixels in `color`. The same pair returns the same
    /// handle, so a pan frame uploads and allocates nothing.
    pub fn pixels(&self, spacing: u32, color: Color) -> Pixels {
        let spacing = spacing.max(1);
        let packed = rgba(color);
        let mut cells = self.cells.borrow_mut();
        if let Some(at) = cells
            .iter()
            .position(|(cell, colour, _)| *cell == spacing && *colour == packed)
        {
            let cell = cells.remove(at);
            let pixels = cell.2.clone();
            cells.insert(0, cell);
            return pixels;
        }
        let pixels = Pixels::new();
        pixels.set(spacing, spacing, dot_cell(spacing, color));
        if cells.len() >= 8 {
            cells.pop();
        }
        cells.insert(0, (spacing, packed, pixels.clone()));
        pixels
    }

    /// The grid layer for `viewport`, `size` points of window, with dots in `color`.
    ///
    /// The tiled quad is bigger than the window and moved by a `Live` offset, so it can slide under
    /// the camera for as long as the window lives. Below 0.35x the dots are denser than they are
    /// useful, so the layer is empty. Kept for callers that have a viewport rather than a camera;
    /// the editor uses [`Self::view`] with the camera's own live offset.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn el(&self, viewport: &Viewport, size: [f32; 2], color: Color) -> El {
        let [w, h] = size;
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            return el().key("canvas-grid");
        }
        if viewport.zoom < 0.35 {
            // Keep the layer's box so passing the threshold never starts a layout animation.
            return el().key("canvas-grid").absolute(0.0, 0.0).size(w, h);
        }
        self.offset
            .set(grid_offset(viewport.pan_x, viewport.pan_y, viewport.zoom));
        self.view(w, h, viewport.zoom, color, &self.offset)
    }

    /// The grid layer for the interactive editor: `w` by `h` points of window, dots spaced for
    /// the zoom the tiles were rasterized at, moved by the camera's `offset`. One cached pixel
    /// cell and one live quad, so a pan or a zoom gesture rebuilds nothing.
    pub fn view(&self, w: f32, h: f32, zoom: f32, color: Color, offset: &Live<[f32; 2]>) -> El {
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            return el().key("canvas-grid");
        }
        if zoom < 0.35 {
            // Keep the layer's box so passing the threshold never starts a layout animation.
            return el().key("canvas-grid").absolute(0.0, 0.0).size(w, h);
        }
        let spacing = grid_spacing(zoom);
        let pixels = self.pixels(spacing as u32, color);
        el().key("canvas-grid")
            .absolute(0.0, 0.0)
            .size(w, h)
            .clip_soft(0.0)
            .child(
                el().key("canvas-grid-pattern")
                    .absolute(0.0, 0.0)
                    .size(w + 2.0 * spacing, h + 2.0 * spacing)
                    .live_offset(offset)
                    .pixels_tile(&pixels, [spacing, spacing]),
            )
    }
}

/// The grid's dot spacing in points at `zoom`, rounded to whole pixels so the texture repeats
/// exactly. The minimum keeps the dots usable when a drawing is zoomed far out.
fn grid_spacing(zoom: f32) -> f32 {
    (24.0 * zoom).max(10.0).round().max(1.0)
}

/// The offset of a panning, repeating grid, always in `[-spacing, 0)` so the quad covers the
/// window even as it moves. Zero when the grid is not drawn.
pub fn grid_offset(pan_x: f32, pan_y: f32, zoom: f32) -> [f32; 2] {
    if zoom < 0.35 || !pan_x.is_finite() || !pan_y.is_finite() {
        return [0.0, 0.0];
    }
    let spacing = grid_spacing(zoom);
    [
        pan_x.rem_euclid(spacing) - spacing,
        pan_y.rem_euclid(spacing) - spacing,
    ]
}

/// A grid cell's one-dot picture: a 1.35-point square at the top-left, transparent everywhere
/// else, matching the dots the vector grid drew. Pixels are straight-alpha RGBA, sampled 4x4 per
/// pixel so the fractional square stays crisp.
fn dot_cell(spacing: u32, color: Color) -> Vec<u8> {
    let side = spacing as usize;
    let mut rgba = vec![0u8; side * side * 4];
    let alpha = color.a.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return rgba;
    }
    let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    const DOT: f32 = 1.35;
    const SAMPLES: u32 = 4;
    let reach = DOT.min(spacing as f32);
    let across = reach.ceil().max(1.0) as u32;
    for y in 0..across {
        for x in 0..across {
            let mut covered = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let fx = x as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    if fx < reach && fy < reach {
                        covered += 1;
                    }
                }
            }
            if covered == 0 {
                continue;
            }
            let cover = covered as f32 / (SAMPLES * SAMPLES) as f32;
            let at = (y as usize * side + x as usize) * 4;
            rgba[at] = r;
            rgba[at + 1] = g;
            rgba[at + 2] = b;
            rgba[at + 3] = (alpha * cover * 255.0).round() as u8;
        }
    }
    rgba
}

fn rgba(color: Color) -> u32 {
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    channel(color.r) | channel(color.g) << 8 | channel(color.b) << 16 | channel(color.a) << 24
}

/// The layer for the elements the editor is moving, drawing or holding, drawn by itself so a drag
/// moves it by a `Live` offset instead of rebuilding the tiles beneath it.
///
/// `active_ids` are drawn in their exact paint order at `zoom` in the camera's rasterized space;
/// any connector bound to one of them comes with it, since its route changes as they move, and
/// so does any pin sitting on one. The
/// caller hands the same `drag_offset` to the camera each frame, so a drag costs no rebuild.
pub fn active_layer(
    document: &Document,
    context: &RenderContext,
    zoom: f32,
    active_ids: &HashSet<String>,
    drag_offset: &Live<[f32; 2]>,
) -> El {
    let theme = Theme::new(document, context);
    let index = Index::new(document);
    let zoom = sanitize_zoom(zoom);
    let mut children = Vec::new();
    for i in paint_order(document) {
        let stored = &document.elements[i];
        if stored.hidden || stored.kind == "scene" {
            continue;
        }
        let bound = geometry::is_connector(stored)
            && stored.bindings.as_ref().is_some_and(|bindings| {
                bindings
                    .start_id
                    .as_ref()
                    .is_some_and(|id| active_ids.contains(id))
                    || bindings
                        .end_id
                        .as_ref()
                        .is_some_and(|id| active_ids.contains(id))
            });
        // A pin sits on its host's mark, so it moves with the host too.
        let pinned = stored.pin
            && stored
                .bindings
                .as_ref()
                .and_then(|bindings| bindings.start_id.as_ref())
                .is_some_and(|id| active_ids.contains(id));
        if !active_ids.contains(&stored.id) && !bound && !pinned {
            continue;
        }
        let (element, link_error) = resolve(&index, stored);
        let strokes = if geometry::is_path(&element) {
            geometry::paths(&index, &element)
        } else {
            Vec::new()
        };
        let scroll = context
            .scroll
            .and_then(|scrolls| scrolls.get(&element.id).copied());
        let picture = drawable_picture(&element, zoom, context.assets);
        let fingerprint = element_fingerprint(
            &element,
            &theme,
            zoom,
            scroll,
            &strokes,
            picture.as_ref(),
            document.version,
            context.mine,
        );
        children.push(render_element_into_tile(
            &element,
            &strokes,
            [0.0, 0.0],
            zoom,
            &theme,
            picture.as_ref(),
            document.version,
            context.mine,
            scroll,
            link_error,
            fingerprint,
            "active",
        ));
    }
    el().key("active-layer")
        .absolute(0.0, 0.0)
        .live_offset(drag_offset)
        .children(children)
}

/// Whether resolving an element or its path requires looking up other elements by id.
#[cfg_attr(not(test), allow(dead_code))]
fn needs_index(element: &Element) -> bool {
    element.kind == "chart" || element.pin || geometry::is_connector(element)
}

/// One resolved element for an active drag layer, borrowing from `document` whenever no chart
/// link or pin resolution had to materialize a new copy.
#[cfg_attr(not(test), allow(dead_code))]
struct ActiveItem<'a> {
    element: Cow<'a, Element>,
    strokes: Vec<Vec<Point>>,
    picture: Option<Picture>,
    scroll: Option<f32>,
    link_error: Option<String>,
    fingerprint: u64,
}

#[cfg_attr(not(test), allow(dead_code))]
fn prepare_active_item<'a>(
    document: &'a Document,
    stored: &'a Element,
    index: &mut Option<Index<'a>>,
    empty_index: &Index<'_>,
    context: &RenderContext,
    theme: &Theme,
    zoom: f32,
) -> ActiveItem<'a> {
    let (element, link_error, strokes) = if needs_index(stored) {
        let idx = index.get_or_insert_with(|| Index::new(document));
        let (element, link_error) = resolve(idx, stored);
        let strokes = if geometry::is_path(&element) {
            geometry::paths(idx, &element)
        } else {
            Vec::new()
        };
        (Cow::Owned(element), link_error, strokes)
    } else {
        let strokes = if geometry::is_path(stored) {
            geometry::paths(empty_index, stored)
        } else {
            Vec::new()
        };
        (Cow::Borrowed(stored), None, strokes)
    };
    let scroll = context
        .scroll
        .and_then(|scrolls| scrolls.get(&element.id).copied());
    let picture = drawable_picture(element.as_ref(), zoom, context.assets);
    let fingerprint = element_fingerprint(
        element.as_ref(),
        theme,
        zoom,
        scroll,
        &strokes,
        picture.as_ref(),
        document.version,
        context.mine,
    );
    ActiveItem {
        element,
        strokes,
        picture,
        scroll,
        link_error,
        fingerprint,
    }
}

/// The layer for rigidly translating moving elements during a drag.
///
/// Unlike [`active_layer`], `moving_indices` are handed in paint order directly — avoiding a
/// full-document `paint_order` scan and skipping `Index::new(document)` whenever none of the
/// moving elements is a chart, pin or connector. When none of the moving elements is an image and
/// the union bounds fit within a `2048×2048` device-pixel texture, the moving group is wrapped in
/// a cached container positioned at its union top-left so every drag frame blits one texture under
/// `drag_offset`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn active_rigid_layer(
    document: &Document,
    context: &RenderContext,
    zoom: f32,
    display_scale: f32,
    moving_indices: &[usize],
    drag_offset: &Live<[f32; 2]>,
) -> El {
    if moving_indices.is_empty() {
        return el()
            .key("active-rigid-layer")
            .absolute(0.0, 0.0)
            .live_offset(drag_offset);
    }
    let theme = Theme::new(document, context);
    let zoom = sanitize_zoom(zoom);
    let scale = if display_scale.is_finite() {
        display_scale.max(1.0)
    } else {
        1.0
    };
    let reach = 2.0 / zoom.max(1e-9);
    let empty_doc = Document::default();
    let empty_index = Index::new(&empty_doc);
    let mut index: Option<Index<'_>> = None;

    let mut items = Vec::with_capacity(moving_indices.len());
    let mut has_pixels = false;
    let mut finite_bounds = true;
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for &i in moving_indices {
        let Some(stored) = document.elements.get(i) else {
            continue;
        };
        if stored.hidden || stored.kind == "scene" {
            continue;
        }
        let item = prepare_active_item(
            document,
            stored,
            &mut index,
            &empty_index,
            context,
            &theme,
            zoom,
        );
        if is_pixels_element(item.element.as_ref()) {
            has_pixels = true;
        }
        let pb = geometry::painted_bounds(item.element.as_ref(), &item.strokes);
        let b = [pb[0] - reach, pb[1] - reach, pb[2] + reach, pb[3] + reach];
        if b.iter().all(|v| v.is_finite()) {
            let live_w = ((b[2] - b[0]) * zoom).max(1.0);
            let live_h = ((b[3] - b[1]) * zoom).max(1.0);
            min_x = min_x.min(b[0]);
            min_y = min_y.min(b[1]);
            max_x = max_x.max(b[0] + live_w / zoom);
            max_y = max_y.max(b[1] + live_h / zoom);
        } else {
            finite_bounds = false;
        }
        items.push(item);
    }

    let box_w = ((max_x - min_x) * zoom).max(1.0);
    let box_h = ((max_y - min_y) * zoom).max(1.0);
    let can_cache = !items.is_empty()
        && !has_pixels
        && finite_bounds
        && min_x.is_finite()
        && min_y.is_finite()
        && box_w.is_finite()
        && box_h.is_finite()
        && box_w * scale <= 2048.0
        && box_h * scale <= 2048.0;

    if can_cache {
        let tile_origin = [min_x, min_y];
        let mut rigid_hash = DefaultHasher::new();
        zoom.to_bits().hash(&mut rigid_hash);
        min_x.to_bits().hash(&mut rigid_hash);
        min_y.to_bits().hash(&mut rigid_hash);
        box_w.to_bits().hash(&mut rigid_hash);
        box_h.to_bits().hash(&mut rigid_hash);
        items.len().hash(&mut rigid_hash);
        let mut children = Vec::with_capacity(items.len());
        for item in items {
            item.fingerprint.hash(&mut rigid_hash);
            item.element.x.to_bits().hash(&mut rigid_hash);
            item.element.y.to_bits().hash(&mut rigid_hash);
            item.element.style.opacity.to_bits().hash(&mut rigid_hash);
            children.push(render_element_into_tile(
                item.element.as_ref(),
                &item.strokes,
                tile_origin,
                zoom,
                &theme,
                item.picture.as_ref(),
                document.version,
                context.mine,
                item.scroll,
                item.link_error,
                item.fingerprint,
                "active-rigid",
            ));
        }
        let cached = el()
            .key("active-rigid-cache")
            .absolute(min_x * zoom, min_y * zoom)
            .size(box_w, box_h)
            .clip_soft(0.0)
            .cache_key(rigid_hash.finish())
            .children(children);
        return el()
            .key("active-rigid-layer")
            .absolute(0.0, 0.0)
            .live_offset(drag_offset)
            .child(cached);
    }

    let mut children = Vec::with_capacity(items.len());
    for item in items {
        children.push(render_element_into_tile(
            item.element.as_ref(),
            &item.strokes,
            [0.0, 0.0],
            zoom,
            &theme,
            item.picture.as_ref(),
            document.version,
            context.mine,
            item.scroll,
            item.link_error,
            item.fingerprint,
            "active-rigid",
        ));
    }
    el().key("active-rigid-layer")
        .absolute(0.0, 0.0)
        .live_offset(drag_offset)
        .children(children)
}

/// The layer for dependent elements (such as connectors or pins bound to moving shapes) that
/// reshape during a drag and are drawn directly from the live `document` with no `drag_offset`.
///
/// `dependent_indices` are handed in paint order directly so the layer never scans the full
/// document for paint order.
#[cfg_attr(not(test), allow(dead_code))]
pub fn active_dependents_layer(
    document: &Document,
    context: &RenderContext,
    zoom: f32,
    dependent_indices: &[usize],
) -> El {
    if dependent_indices.is_empty() {
        return el().key("active-dependents-layer").absolute(0.0, 0.0);
    }
    let theme = Theme::new(document, context);
    let zoom = sanitize_zoom(zoom);
    let empty_doc = Document::default();
    let empty_index = Index::new(&empty_doc);
    let mut index: Option<Index<'_>> = None;
    let mut children = Vec::with_capacity(dependent_indices.len());
    for &i in dependent_indices {
        let Some(stored) = document.elements.get(i) else {
            continue;
        };
        if stored.hidden || stored.kind == "scene" {
            continue;
        }
        let item = prepare_active_item(
            document,
            stored,
            &mut index,
            &empty_index,
            context,
            &theme,
            zoom,
        );
        children.push(render_element_into_tile(
            item.element.as_ref(),
            &item.strokes,
            [0.0, 0.0],
            zoom,
            &theme,
            item.picture.as_ref(),
            document.version,
            context.mine,
            item.scroll,
            item.link_error,
            item.fingerprint,
            "active-dep",
        ));
    }
    el().key("active-dependents-layer")
        .absolute(0.0, 0.0)
        .children(children)
}

/// The picture an element draws, for the one kind that paints one.
fn drawable_picture(element: &Element, zoom: f32, assets: &Assets) -> Option<Picture> {
    element
        .image
        .as_ref()
        .filter(|_| element.kind == "image")
        .map(|image| assets.picture_as(&image.asset, &image.colors, picture_pixels(element, zoom)))
}

/// An element with its linked chart (or its error) and its pin resolved.
fn resolve(index: &Index, stored: &Element) -> (Element, Option<String>) {
    let (linked, error) = if stored.kind == "chart" {
        match crate::chart::linked(stored, &|id| index.get(id)) {
            Ok(linked) => (linked, None),
            Err(message) => (None, Some(message)),
        }
    } else {
        (None, None)
    };
    let element = linked.as_ref().unwrap_or(stored);
    (geometry::resolved_pin(index, element).into_owned(), error)
}

/// Whether an element is drawn in the window at all: visible, not a scene, and inside the
/// caller's filter. Mirrors `render::document` exactly, including replay cursors.
fn shown(element: &Element, only: Option<&HashSet<String>>) -> bool {
    if element.hidden || element.kind == "scene" {
        return false;
    }
    let Some(only) = only else {
        return true;
    };
    let cursor = element
        .source
        .as_ref()
        .is_some_and(|source| source.format == "crtalo-replay-cursor");
    let replay = element
        .source
        .as_ref()
        .filter(|source| source.format == "crtalo-replay");
    only.contains(&element.id) || cursor || replay.is_some_and(|source| only.contains(&source.text))
}

fn paint_ranks(document: &Document) -> Vec<usize> {
    let mut ranks = vec![0usize; document.elements.len()];
    for (rank, &i) in paint_order(document).iter().enumerate() {
        ranks[i] = rank;
    }
    ranks
}

/// Every visible tile coordinate, in back-to-front (row, then column) order.
fn tile_coords(range: [i32; 4]) -> Vec<(i32, i32)> {
    let [x0, y0, x1, y1] = range;
    let mut coords = Vec::new();
    for ty in y0..=y1 {
        for tx in x0..=x1 {
            coords.push((tx, ty));
        }
    }
    coords
}

fn ordered_keys(by_tile: &HashMap<(i32, i32), Vec<String>>) -> Vec<String> {
    let mut coords: Vec<(i32, i32)> = by_tile.keys().copied().collect();
    coords.sort_unstable_by_key(|&(tx, ty)| (ty, tx));
    coords
        .into_iter()
        .flat_map(|coord| by_tile[&coord].iter().cloned())
        .collect()
}

/// The world tile range the viewport shows, plus one tile of margin so content entering from an
/// edge is already mounted.
fn tile_range(viewport: &Viewport, size: [f32; 2], world_tile: f32) -> [i32; 4] {
    tile_range_margin(viewport, size, world_tile, 1)
}

/// The world tile range the viewport shows, grown by `margin` tiles on every side.
fn tile_range_margin(
    viewport: &Viewport,
    size: [f32; 2],
    world_tile: f32,
    margin: i32,
) -> [i32; 4] {
    let zoom = if viewport.zoom.is_finite() && viewport.zoom > 0.0 {
        viewport.zoom
    } else {
        1.0
    };
    let world_tile = if world_tile.is_finite() && world_tile > 0.0 {
        world_tile
    } else {
        TILE_PX
    };
    let x0 = -viewport.pan_x / zoom / world_tile;
    let y0 = -viewport.pan_y / zoom / world_tile;
    let x1 = (size[0] - viewport.pan_x) / zoom / world_tile;
    let y1 = (size[1] - viewport.pan_y) / zoom / world_tile;
    let (min_tx, max_tx) = span(x0, x1, margin);
    let (min_ty, max_ty) = span(y0, y1, margin);
    [min_tx, min_ty, max_tx, max_ty]
}

/// The tile columns (or rows) a pair of world edges covers, with `margin` extra tiles and a
/// defensive cap.
fn span(a: f32, b: f32, margin: i32) -> (i32, i32) {
    let margin = margin.max(0);
    let low = tile_index(a.min(b)) - margin;
    let high = tile_index(a.max(b)) + margin;
    let (low, high) = if high.saturating_sub(low) > MAX_TILE_SPAN {
        let centre = low + (high - low) / 2;
        (centre - MAX_TILE_SPAN / 2, centre + MAX_TILE_SPAN / 2)
    } else {
        (low, high)
    };
    (low.max(-1_000_000), high.min(1_000_000))
}

/// The tile range a viewport covers at the tiles' own zoom.
///
/// While a zoom gesture stretches the cache, the visible world covers more tiles than the zoom
/// the tiles were built at. Leave the one-tile margin out then, and keep the ring to the tiles
/// nearest the window: a long zoom-out must never mount dozens of tiles, and certainly must not
/// overflow Rune's cache budget in one frame. The settle rebuilds the margin at the new tile zoom.
fn live_range(viewport: &Viewport, size: [f32; 2], world_tile: f32, tile_zoom: f32) -> [i32; 4] {
    let zoom = sanitize_zoom(viewport.zoom);
    let tile_zoom = sanitize_zoom(tile_zoom);
    if (zoom - tile_zoom).abs() > 1e-5 * tile_zoom.max(1.0) {
        clamp_live_range(tile_range_margin(viewport, size, world_tile, 0))
    } else {
        tile_range(viewport, size, world_tile)
    }
}

/// The tile range coarse overview tiles cover while panning: each overview tile already spans
/// 2× the world width and height of a crisp tile, so covering the viewport with no extra margin
/// ring avoids building and rasterizing 4× the visible area on draft entry.
fn overview_range(viewport: &Viewport, size: [f32; 2], world_tile: f32) -> [i32; 4] {
    clamp_live_range(tile_range_margin(viewport, size, world_tile, 0))
}

fn range_for_state(
    overview: bool,
    viewport: &Viewport,
    size: [f32; 2],
    world_tile: f32,
    tile_zoom: f32,
) -> [i32; 4] {
    if overview {
        overview_range(viewport, size, world_tile)
    } else {
        live_range(viewport, size, world_tile, tile_zoom)
    }
}

fn tile_index(value: f32) -> i32 {
    if value.is_finite() {
        value.floor().clamp(-1_000_000.0, 1_000_000.0) as i32
    } else {
        0
    }
}

/// Keep at most [`MAX_LIVE_ZOOM_TILES`] tiles, dropping rings from the edges of the range while a
/// zoom gesture is in flight.
fn clamp_live_range([mut x0, mut y0, mut x1, mut y1]: [i32; 4]) -> [i32; 4] {
    let limit = MAX_LIVE_ZOOM_TILES as i64;
    let count = |x0: i32, y0: i32, x1: i32, y1: i32| {
        i64::from(x1 - x0 + 1).max(1) * i64::from(y1 - y0 + 1).max(1)
    };
    while count(x0, y0, x1, y1) > limit {
        // Shrink the longer side first, one ring at a time, keeping the range centred.
        let (cols, rows) = (x1 - x0, y1 - y0);
        if rows >= cols && y1 > y0 {
            y0 += 1;
            if count(x0, y0, x1, y1) > limit && y1 > y0 {
                y1 -= 1;
            }
        } else if x1 > x0 {
            x0 += 1;
            if count(x0, y0, x1, y1) > limit && x1 > x0 {
                x1 -= 1;
            }
        } else {
            break;
        }
    }
    [x0, y0, x1, y1]
}

/// What a content snapshot draws, as one word: the document's geometry, the theme, the zoom and
/// tile size it is rasterized at, the card scrolls, the caller's filter, the taught hand and the
/// images' load states. It leaves out what only changes which tiles are mounted, `exclude` and the
/// visible range, which [`sync_key`] folds in.
#[allow(clippy::too_many_arguments)]
fn content_key(
    doc_fingerprint: u64,
    context: &RenderContext,
    theme: &Theme,
    tile_zoom: f32,
    tile_px: f32,
    pictures: &HashMap<String, Picture>,
) -> u64 {
    let mut key = DefaultHasher::new();
    doc_fingerprint.hash(&mut key);
    theme.hash(&mut key);
    (tile_zoom.to_bits(), tile_px.to_bits()).hash(&mut key);
    match context.only {
        Some(only) => {
            1u8.hash(&mut key);
            hash_names(only, &mut key);
        }
        None => 0u8.hash(&mut key),
    }
    match context.scroll {
        Some(scroll) => {
            1u8.hash(&mut key);
            let mut scrolled: Vec<(&str, u32)> = scroll
                .iter()
                .map(|(id, value)| (id.as_str(), value.to_bits()))
                .collect();
            scrolled.sort_unstable();
            scrolled.hash(&mut key);
        }
        None => 0u8.hash(&mut key),
    }
    super::hand_bits(context.mine, &mut key);
    let mut loaded: Vec<(&str, u64)> = pictures
        .iter()
        .map(|(asset, picture)| (asset.as_str(), picture_word(picture)))
        .collect();
    loaded.sort_unstable();
    loaded.hash(&mut key);
    key.finish()
}

/// What a coarse overview snapshot draws, combining the crisp source's content word with the
/// overview rasterization zoom.
#[cfg_attr(not(test), allow(dead_code))]
fn overview_content_key(crisp_content_key: u64, overview_zoom: f32) -> u64 {
    let mut key = DefaultHasher::new();
    0x4f56_5256_u32.hash(&mut key);
    crisp_content_key.hash(&mut key);
    overview_zoom.to_bits().hash(&mut key);
    key.finish()
}

/// Everything one `sync_content` call hands the tiles, as one word: the content, the ids the
/// editor draws itself and the visible range. Equal keys mean the mounted tiles are already what
/// this call would build.
fn sync_key(content: u64, exclude: &HashSet<String>, range: [i32; 4]) -> u64 {
    let mut key = DefaultHasher::new();
    content.hash(&mut key);
    hash_names(exclude, &mut key);
    range.hash(&mut key);
    key.finish()
}

/// Hash a set of names in sorted order, so a set's iteration order cannot change the word.
fn hash_names(names: &HashSet<String>, state: &mut impl Hasher) {
    let mut sorted: Vec<&str> = names.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    sorted.hash(state);
}

/// One image's load state as a word.
fn picture_word(picture: &Picture) -> u64 {
    let mut word = DefaultHasher::new();
    match picture {
        Picture::Loading => 1u8.hash(&mut word),
        Picture::Ready(image) => {
            2u8.hash(&mut word);
            image.id().hash(&mut word);
        }
        Picture::Broken(why) => {
            3u8.hash(&mut word);
            why.hash(&mut word);
        }
    }
    word.finish()
}

fn viewport_center(viewport: &Viewport, size: [f32; 2]) -> [f32; 2] {
    let zoom = if viewport.zoom.is_finite() && viewport.zoom > 0.0 {
        viewport.zoom
    } else {
        1.0
    };
    [
        (size[0] / 2.0 - viewport.pan_x) / zoom,
        (size[1] / 2.0 - viewport.pan_y) / zoom,
    ]
}

/// A tile's entries by cache key, and the keys each tile coordinate draws.
type TileEntries = HashMap<String, TileEntry>;
type TileKeys = HashMap<(i32, i32), Vec<String>>;
/// One tile's cache keys and entries, as `build_tile` returns them.
type TileSlices = Vec<(String, TileEntry)>;

/// Build the tiles for `coords`, reusing one resolved copy of an element across every tile it
/// touches and the snapshot's shared `DocCache`.
fn build_tiles(
    snapshot: &Snapshot,
    coords: &[(i32, i32)],
    prepared: &mut HashMap<usize, Rc<Prepared>>,
) -> (TileEntries, TileKeys) {
    let mut index: Option<Index<'_>> = None;
    let cache = &snapshot.doc_cache;
    let mut tiles = HashMap::new();
    let mut by_tile = HashMap::new();
    for &(tx, ty) in coords {
        let Some((keys, entries)) = build_tile(snapshot, &mut index, prepared, cache, tx, ty)
        else {
            continue;
        };
        by_tile.insert((tx, ty), keys);
        for (key, entry) in entries {
            tiles.insert(key, entry);
        }
    }
    (tiles, by_tile)
}

/// Build one tile's slices: contiguous non-image elements in a cached slice, each image alone in
/// an uncached one, so a pixel never disables the cache of the vectors beside it.
fn build_tile<'a>(
    snapshot: &'a Snapshot,
    index: &mut Option<Index<'a>>,
    prepared: &mut HashMap<usize, Rc<Prepared>>,
    cache: &DocCache,
    tx: i32,
    ty: i32,
) -> Option<(Vec<String>, TileSlices)> {
    let fringe = 2.0 / snapshot.tile_zoom.max(1e-4);
    let x = tx as f32 * snapshot.world_tile;
    let y = ty as f32 * snapshot.world_tile;
    let rect = [
        x - fringe,
        y - fringe,
        x + snapshot.world_tile + fringe,
        y + snapshot.world_tile + fringe,
    ];
    let mut candidates = Vec::new();
    cache.query_rect(rect, &mut candidates);
    candidates.retain(|&i| {
        let element = &snapshot.document.elements[i];
        shown(element, snapshot.only.as_ref()) && !snapshot.exclude.contains(&element.id)
    });
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_unstable_by_key(|&i| snapshot.paint_rank[i]);

    let mut runs: Vec<(bool, Vec<Rc<Prepared>>)> = Vec::new();
    for i in candidates {
        let element = prepared.entry(i).or_insert_with(|| {
            let idx = index.get_or_insert_with(|| Index::new(&snapshot.document));
            Rc::new(prepare_element(snapshot, idx, i))
        });
        if is_pixels_element(&element.element) {
            runs.push((false, vec![Rc::clone(element)]));
        } else if let Some((true, list)) = runs.last_mut() {
            list.push(Rc::clone(element));
        } else {
            runs.push((true, vec![Rc::clone(element)]));
        }
    }

    let origin = [x, y];
    let mut keys = Vec::new();
    let mut entries = Vec::new();
    for (run, (cached, elements)) in runs.into_iter().enumerate() {
        let hash = slice_hash(snapshot.tile_px, snapshot.tile_zoom, &elements);
        let prefix = if cached { "tile" } else { "img" };
        let key = format!("{prefix}:{tx}:{ty}:r{run}:{hash:016x}");
        keys.push(key.clone());
        entries.push((
            key,
            TileEntry {
                tx,
                ty,
                origin,
                hash,
                cached,
                elements,
            },
        ));
    }
    Some((keys, entries))
}

fn prepare_element(snapshot: &Snapshot, index: &Index, i: usize) -> Prepared {
    let stored = &snapshot.document.elements[i];
    let (element, link_error) = resolve(index, stored);
    let strokes = if geometry::is_path(&element) {
        geometry::paths(index, &element)
    } else {
        Vec::new()
    };
    let scroll = snapshot.scroll.get(&element.id).copied();
    let picture = element
        .image
        .as_ref()
        .filter(|_| element.kind == "image")
        .and_then(|image| {
            let px = picture_pixels(&element, snapshot.tile_zoom);
            snapshot.pictures.get(&picture_slot(image, px)).cloned()
        });
    let fingerprint = element_fingerprint(
        &element,
        &snapshot.theme,
        snapshot.tile_zoom,
        scroll,
        &strokes,
        picture.as_ref(),
        snapshot.document.version,
        snapshot.mine.as_ref(),
    );
    Prepared {
        element,
        strokes,
        picture,
        scroll,
        link_error,
        fingerprint,
    }
}

/// Everything a slice paints, in order: the elements' own drawings, where each one sits, the
/// theme, the zoom, the fade applied by the wrapper, and the card scroll. Moving any element
/// changes its tile's key; moving nothing leaves every key alone.
fn slice_hash(tile_px: f32, zoom: f32, elements: &[Rc<Prepared>]) -> u64 {
    let mut hash = DefaultHasher::new();
    tile_px.to_bits().hash(&mut hash);
    zoom.to_bits().hash(&mut hash);
    elements.len().hash(&mut hash);
    for prepared in elements {
        prepared.fingerprint.hash(&mut hash);
        prepared.element.x.to_bits().hash(&mut hash);
        prepared.element.y.to_bits().hash(&mut hash);
        prepared.element.style.opacity.to_bits().hash(&mut hash);
    }
    hash.finish()
}

/// One tile slice's element: a clipped container at the tile's place in the camera, caching its
/// subtree when it holds no pixels.
fn build_slice(state: &TileState, snapshot: &Snapshot, entry: &TileEntry) -> El {
    let mut container = el()
        .absolute(
            entry.tx as f32 * state.tile_px,
            entry.ty as f32 * state.tile_px,
        )
        .size(state.tile_px, state.tile_px)
        .clip_soft(0.0);
    if entry.cached {
        container = container.cache_key(entry.hash);
    }
    let fringe = 2.0 / state.tile_zoom.max(1e-4);
    let tile_world = [
        entry.origin[0] - fringe,
        entry.origin[1] - fringe,
        entry.origin[0] + state.world_tile + fringe,
        entry.origin[1] + state.world_tile + fringe,
    ];
    let tile_clip = [-2.0, -2.0, state.tile_px + 2.0, state.tile_px + 2.0];
    let mut children = Vec::new();
    let mut batch = Shape::new();
    for prepared in &entry.elements {
        if can_batch_vector(&prepared.element) {
            batch = append_batched_vector_clipped(
                batch,
                &prepared.element,
                &prepared.strokes,
                entry.origin,
                state.tile_zoom,
                &snapshot.theme,
                snapshot.document.version,
                Some(tile_clip),
            );
            continue;
        }
        if !batch.is_empty() {
            children.push(
                canvas(std::mem::take(&mut batch))
                    .absolute(0.0, 0.0)
                    .size(state.tile_px, state.tile_px)
                    .pixel_snap(false),
            );
        }
        let scope_prefix = if state.overview { "overview" } else { "tile" };
        children.push(render_element_into_tile_clipped(
            &prepared.element,
            &prepared.strokes,
            entry.origin,
            state.tile_zoom,
            &snapshot.theme,
            prepared.picture.as_ref(),
            snapshot.document.version,
            snapshot.mine.as_ref(),
            prepared.scroll,
            prepared.link_error.clone(),
            prepared.fingerprint,
            &format!("{scope_prefix}-{}-{}", entry.tx, entry.ty),
            Some(tile_world),
        ));
    }
    if !batch.is_empty() {
        children.push(
            canvas(batch)
                .absolute(0.0, 0.0)
                .size(state.tile_px, state.tile_px)
                .pixel_snap(false),
        );
    }
    container.children(children)
}

#[cfg(test)]
mod nav_tests {
    use super::*;
    use crate::assets::Assets;
    use crate::render::RenderContext;

    fn nav_rect(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.w = 18.0;
        e.h = 14.0;
        e.id = id.to_string();
        e
    }

    fn sync(source: &TileSource, doc: &Document, viewport: &Viewport, size: [f32; 2]) {
        let assets = Assets::at("/nonexistent/crtalo.assets".into()).blocking();
        let context = RenderContext::new(viewport, size, false, &assets);
        source.sync_content(doc, &context, 1.0, 1.0, &HashSet::new(), viewport, size);
    }

    #[test]
    fn entering_work_is_measured_and_empty_tiles_are_memoised() {
        // Ten rects in tile (0,0) only; the rest of the window is empty space.
        let mut doc = Document::default();
        for i in 0..10 {
            doc.elements
                .push(nav_rect(&format!("a{i}"), 20.0 + i as f32 * 40.0, 20.0));
        }
        let size = [900.0, 900.0];
        let source = TileSource::new();
        let viewport = Viewport::default();
        sync(&source, &doc, &viewport, size);
        assert_eq!(source.mounted_element_count(), 10);

        // Cross into empty space: every entering tile builds nothing, and those coords
        // are memoised so oscillating over sparse space does not re-query them.
        let away = Viewport {
            pan_x: -1100.0,
            ..viewport.clone()
        };
        assert!(source.sync_viewport_only(&away, size));
        assert_eq!(source.last_entering_elements(), 0);
        assert_eq!(source.mounted_element_count(), 0);
        assert!(source.state.borrow().nav_empty.contains(&(2, 0)));

        // Crossing back rebuilds the real tile (10 element-instances) and skips every
        // memoised empty coord.
        assert!(source.sync_viewport_only(&viewport, size));
        assert_eq!(source.last_entering_elements(), 10);
        assert_eq!(source.mounted_element_count(), 10);

        // A sync inside the same range reports no entering work (not the stale value).
        let nudged = Viewport {
            pan_x: -5.0,
            ..viewport.clone()
        };
        assert!(!source.sync_viewport_only(&nudged, size));
        assert_eq!(source.last_entering_elements(), 0);
    }

    #[test]
    fn directional_prefetch_prepares_without_mounting_and_skips_seen_tiles() {
        // 5 rects in tile (0,0), 7 in (2,0) (in range), 6 in (3,0) (just past the
        // leading edge for +x travel).
        let mut doc = Document::default();
        for i in 0..5 {
            doc.elements
                .push(nav_rect(&format!("a{i}"), 20.0 + i as f32 * 40.0, 20.0));
        }
        for i in 0..7 {
            doc.elements
                .push(nav_rect(&format!("b{i}"), 1020.0 + i as f32 * 40.0, 20.0));
        }
        for i in 0..6 {
            doc.elements
                .push(nav_rect(&format!("c{i}"), 1530.0 + i as f32 * 30.0, 20.0));
        }
        let size = [900.0, 900.0];
        let source = TileSource::new();
        let viewport = Viewport::default();
        sync(&source, &doc, &viewport, size);
        assert_eq!(source.mounted_element_count(), 12);
        let version = source.version();
        let keys = source.slice_keys();
        assert_eq!(source.state.borrow().prepared.len(), 12);

        // Prefetch toward +x: prepares tile (3,0) centre-out, mounts nothing.
        assert_eq!(
            source.prefetch_direction(&viewport, size, [1.0, 0.0], 4, 800),
            6
        );
        assert_eq!(source.version(), version, "prefetch mounts nothing");
        assert_eq!(source.slice_keys(), keys);
        assert_eq!(source.mounted_element_count(), 12);
        assert_eq!(source.state.borrow().prepared.len(), 18);
        assert!(source.state.borrow().nav_prefetched.contains(&(3, 0)));

        // Repeating the same prefetch is a no-op (prepared and empty coords skipped).
        assert_eq!(
            source.prefetch_direction(&viewport, size, [1.0, 0.0], 4, 800),
            0
        );
        // The trailing edge is empty space: memoised, never prepared repeatedly.
        assert_eq!(
            source.prefetch_direction(&viewport, size, [-1.0, 0.0], 4, 800),
            0
        );
        assert!(source.state.borrow().nav_empty.contains(&(-2, 0)));
        // No direction, no work.
        assert_eq!(
            source.prefetch_direction(&viewport, size, [0.0, 0.0], 4, 800),
            0
        );

        // Crossing into tile (3,0) mounts exactly its six prepared elements.
        let crossed = Viewport {
            pan_x: -1600.0,
            ..viewport.clone()
        };
        assert!(source.sync_viewport_only(&crossed, size));
        assert_eq!(source.last_entering_elements(), 6);
        assert_eq!(source.mounted_element_count(), 13);
        assert!(source.slice_keys().iter().any(|k| k.contains(":3:0:")));
    }

    #[test]
    fn heavy_crisp_crossings_spread_mounts_and_light_ones_do_not() {
        // 900 rects packed in tile (0,0), plus one each in five neighbouring tiles.
        let mut doc = Document::default();
        for row in 0..30 {
            for col in 0..30 {
                let mut e = nav_rect(
                    &format!("bulk-{row}-{col}"),
                    8.0 + col as f32 * 16.0,
                    8.0 + row as f32 * 16.0,
                );
                e.w = 8.0;
                e.h = 8.0;
                doc.elements.push(e);
            }
        }
        doc.elements.push(nav_rect("east", 520.0, 20.0));
        doc.elements.push(nav_rect("south", 20.0, 520.0));
        doc.elements.push(nav_rect("north", 20.0, -100.0));
        doc.elements.push(nav_rect("west", -100.0, 20.0));
        doc.elements.push(nav_rect("s-east", 520.0, 520.0));
        let size = [900.0, 900.0];
        let source = TileSource::new();
        // Start looking at the sparse east tiles (2 mounted slices, light budget).
        let away = Viewport {
            pan_x: -1100.0,
            ..Viewport::default()
        };
        sync(&source, &doc, &away, size);
        assert_eq!(source.mount_budget(), None);
        // Cross into the dense tile: 903 entering element-instances over 6 slices, so
        // Rune mounts a few per frame instead of rasterizing the bulk in one frame.
        let home = Viewport::default();
        assert!(source.sync_viewport_only(&home, size));
        assert_eq!(source.last_entering_elements(), 903);
        assert_eq!(source.mount_budget(), Some(4));
        // Back to sparse space the entering work is 0 and mounting is immediate again.
        assert!(source.sync_viewport_only(&away, size));
        assert_eq!(source.last_entering_elements(), 0);
        assert_eq!(source.mount_budget(), None);
    }
}
