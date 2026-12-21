//! The read-only browser viewer (milestone A, `docs/next/web-share.md`).
//!
//! The same `crate::render::document` the desktop editor and exports use, driven by a
//! Rune app whose only state is a document, its in-memory images and a camera viewport.
//! Navigation (drag pan, wheel pan/zoom, pinch magnify) moves the viewport only; it
//! never touches the document, and there is no editing, saving or network code here.
//! Local `.rune-canvas.json` / `.crtalo.json` files load three ways, mirroring how a
//! guest will eventually receive a drawing: a file dropped or pasted onto the page, the
//! Open… button's file picker, and `?fixture=<name>` fetching `fixtures/<name>.crtalo.json`
//! next to the page (the local milestone-A test path). The embedded smoke drawing shows
//! when nothing was loaded.
//!
//! The pure parts (loading, the smoke drawing) compile into the native binary too and
//! are unit-tested there; everything Rune/wasm is behind `cfg(target_arch = "wasm32")`.

use crate::assets::matches_name;
use crate::scene::{Bindings, Document, Element, ImageData, Style};
use base64::{Engine, engine::general_purpose::STANDARD};

/// The largest drawing file the viewer reads, through any of its three load paths.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Parse one drawing file's bytes: the shared [`crate::scene::parse_document`], a
/// `validate`, and the base64 decoding of any embedded images (checked against their
/// content-hash names by [`Assets`] when a picture is first decoded). Returns the
/// document and its embedded images by asset name.
/// A parsed drawing and its embedded images by asset name.
pub type LoadedDrawing = (Document, Vec<(String, Vec<u8>)>);

pub fn load_document(bytes: &[u8]) -> Result<LoadedDrawing, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!(
            "The drawing is larger than {} MiB; the web viewer cannot open it",
            MAX_FILE_BYTES / 1024 / 1024
        ));
    }
    let document =
        crate::scene::parse_document(bytes).map_err(|e| format!("Not a Crtalo drawing: {e}"))?;
    document
        .validate()
        .map_err(|e| format!("Not a Crtalo drawing: {e}"))?;
    let mut images = Vec::with_capacity(document.embedded_assets.len());
    for (name, text) in &document.embedded_assets {
        let decoded = STANDARD
            .decode(text.as_bytes())
            .map_err(|e| format!("The embedded image {name} is damaged: {e}"))?;
        if !matches_name(name, &decoded) {
            return Err(format!("The embedded image {name} does not match its name"));
        }
        images.push((name.clone(), decoded));
    }
    Ok((document, images))
}

/// A 1×1 fully transparent PNG (the smallest valid image), for the smoke drawing's
/// picture element: its corners must show whatever is behind it.
const TRANSPARENT_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=";

fn rect(id: &str, x: f32, y: f32, w: f32, h: f32, label: &str, style: Style) -> Element {
    let mut e = Element::new("rect", x, y);
    e.id = id.to_string();
    e.w = w;
    e.h = h;
    e.label = Some(label.to_string());
    e.style = style;
    e
}

fn filled(fill: &str, stroke: &str) -> Style {
    Style {
        fill: fill.to_string(),
        stroke: stroke.to_string(),
        stroke_width: 2.0,
        corner_radius: 8.0,
        ..Default::default()
    }
}

/// The embedded drawing the viewer opens on: a bound arrow between two labelled
/// shapes, wrapped text, a rotated shape, a freehand stroke and a transparent image
/// over a backdrop, so a first load exercises the render features milestone A compares
/// against native. The two synthetic fixtures in `tests/web-fixtures` cover components
/// and density; this one keeps the page meaningful with no file at all.
pub fn smoke_document() -> LoadedDrawing {
    let png = STANDARD
        .decode(TRANSPARENT_PNG.as_bytes())
        .expect("valid PNG");
    let image_name = crate::assets::name_for(&png, "png");

    let mut source = rect(
        "smoke-a",
        20.0,
        20.0,
        140.0,
        70.0,
        "Source A",
        filled("#e5dbff", "#5541bf"),
    );
    let mut target = Element::new("ellipse", 320.0, 20.0);
    target.id = "smoke-b".to_string();
    target.w = 140.0;
    target.h = 80.0;
    target.label = Some("Target B".to_string());
    target.style = filled("#d0ebff", "#1971c2");

    let mut arrow = Element::new("arrow", 160.0, 55.0);
    arrow.id = "smoke-arrow".to_string();
    arrow.w = 160.0;
    arrow.h = 0.0;
    arrow.points = vec![[0.0, 0.0], [160.0, 0.0]];
    arrow.label = Some("bound arrow".to_string());
    arrow.bindings = Some(Bindings {
        start_id: Some("smoke-a".to_string()),
        end_id: Some("smoke-b".to_string()),
        ..Default::default()
    });
    arrow.style = filled("transparent", "#112233");

    let wrapped = rect(
        "smoke-wrapped",
        20.0,
        120.0,
        220.0,
        84.0,
        "Wrapped text wraps inside its box and clips at the edge of the shape",
        filled("#fff3bf", "#f08c00"),
    );
    let mut rotated = rect(
        "smoke-rotated",
        310.0,
        135.0,
        120.0,
        70.0,
        "Rotated",
        filled("#ffe3e3", "#e03131"),
    );
    rotated.rotation = 24.0;

    let mut stroke = Element::new("freehand", 40.0, 235.0);
    stroke.id = "smoke-stroke".to_string();
    stroke.points = vec![
        [0.0, 30.0],
        [40.0, 2.0],
        [80.0, 26.0],
        [130.0, 6.0],
        [185.0, 22.0],
    ];
    stroke.style = filled("transparent", "#2f9e44");
    stroke.style.stroke_width = 3.0;

    let backdrop = rect(
        "smoke-backdrop",
        290.0,
        225.0,
        90.0,
        70.0,
        "backdrop",
        filled("#d3f9d8", "#2f9e44"),
    );
    let mut image = Element::new("image", 303.0, 236.0);
    image.id = "smoke-image".to_string();
    image.w = 64.0;
    image.h = 48.0;
    image.image = Some(ImageData {
        asset: image_name.clone(),
        natural: [1.0, 1.0],
        ..Default::default()
    });

    let mut caption = Element::new("text", 20.0, 320.0);
    caption.id = "smoke-caption".to_string();
    caption.w = 440.0;
    caption.h = 36.0;
    caption.label = Some("Crtalo web viewer - embedded smoke drawing".to_string());
    source.style.corner_radius = 8.0;

    let document = Document {
        elements: vec![
            backdrop, source, target, arrow, wrapped, rotated, stroke, image, caption,
        ],
        ..Default::default()
    };
    (document, vec![(image_name, png)])
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;
    use crate::assets::Assets;
    use crate::camera::{fitted_viewport, zoom_about};
    use crate::geometry;
    use crate::render::RenderContext;
    use crate::scene::Viewport;
    use crate::web_protocol::{LiveClient, LiveStatus, WebMsg, parse_invitation};
    use rune::tok::type_;
    use rune::{
        App, AppHandle, AppSpec, ClipboardContent, Cursor, Cx, Drag, El, FileHandle, LineCap, Live,
        MagnifyEvent, Phase, Shape, Tx, WheelEvent, canvas, col, el, row, text,
    };
    use std::collections::{HashMap, HashSet};
    use std::sync::OnceLock;

    /// Canvas-local point to world at a viewport (presence only; pan uses drag deltas).
    fn screen_to_world(viewport: &Viewport, point: [f32; 2]) -> [f32; 2] {
        let zoom = viewport.zoom.max(1e-9);
        [
            (point[0] - viewport.pan_x) / zoom,
            (point[1] - viewport.pan_y) / zoom,
        ]
    }

    /// How long before a silent remote peer's cursor and selection expire.
    const PEER_STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

    /// Accessible error text colour on `Chrome::crtalo(dark).panel` (>= 4.5:1 contrast).
    fn danger_color(dark: bool) -> rune::Color {
        let hex = if dark {
            "#ff8787" // ~6.5:1 on #282530
        } else {
            "#c92a2a" // ~5.4:1 on #ffffff
        };
        rune::color::hex(hex).unwrap_or(if dark {
            rune::Color::WHITE
        } else {
            rune::Color::BLACK
        })
    }

    /// Padding around the fitted content, matching the native headless `--fit` default.
    const FIT_PADDING: f32 = 24.0;
    /// The same magnification cap as the native `--fit`.
    const FIT_MAX_ZOOM: f32 = 8.0;
    /// How long a gesture may rest before the built layer snaps to the live camera
    /// (the editor's zoom settle is 150 ms in `crate::camera`).
    const SNAP_AFTER: std::time::Duration = std::time::Duration::from_millis(150);

    static HANDLE: OnceLock<AppHandle<State>> = OnceLock::new();

    /// The one pointer gesture: a pan. (The viewer is read-only; there is no
    /// edit-drag state to preview or cancel.)
    enum DragState {
        Pan { start: Viewport },
    }

    pub struct State {
        /// The visible document: the local file in local mode, the live fold otherwise.
        document: Document,
        assets: Assets,
        viewport: Viewport,
        /// The canvas area's size from its last layout; `[0, 0]` until the first one.
        size: [f32; 2],
        fitted: bool,
        name: String,
        error: Option<String>,
        gpu_note: Option<String>,
        live: LiveClient,
        was_live: bool,
        /// The layer is built at this viewport; gestures move it with the live camera
        /// and a settle rebuilds it at the live viewport. (Measured on the dense
        /// fixture: a whole-document layer pans cheaper in the browser than tile
        /// virtual items, which rebuild their element trees per live frame despite
        /// the editor's tile cache path — see web/README.md.)
        tile_zoom: f32,
        built_viewport: Viewport,
        live_pan: Live<[f32; 2]>,
        live_scale: Live<f32>,
        snap_at: Option<rune::time::Instant>,
        drag: Option<DragState>,
        last_presence_at: Option<rune::time::Instant>,
        view_runs: std::cell::Cell<u64>,
        /// Bumped whenever the visible document or an in-memory live asset changes;
        /// passed to the memoized layer so a pan frame never re-fingerprints the drawing.
        doc_version: u64,
        /// Optional user override for light/dark polarity (`None` follows the browser).
        theme_override: Option<bool>,
        /// Content-addressed embedded asset names already decoded and verified in `assets`.
        loaded_embedded: HashSet<String>,
        /// Remote guests' latest presence by peer id, with receipt time for staleness.
        remote: HashMap<String, (Option<[f32; 2]>, Vec<String>, rune::time::Instant)>,
        seq: u64,
        handle: AppHandle<State>,
    }

    impl State {
        fn new(
            handle: AppHandle<State>,
            invitation: Option<crate::web_protocol::Invitation>,
            guest_name: &str,
        ) -> Self {
            let (document, images) = smoke_document();
            let assets = Assets::in_memory();
            let mut loaded_embedded = HashSet::new();
            for (name, bytes) in images {
                assets.put_memory(&name, bytes);
                loaded_embedded.insert(name);
            }
            Self {
                document,
                assets,
                viewport: Viewport::default(),
                size: [0.0, 0.0],
                fitted: false,
                name: "Embedded smoke drawing".to_string(),
                error: None,
                gpu_note: None,
                live: LiveClient::new(invitation, guest_name),
                was_live: false,
                tile_zoom: 1.0,
                built_viewport: Viewport::default(),
                live_pan: Live::new([0.0, 0.0]),
                live_scale: Live::new(1.0),
                snap_at: None,
                drag: None,
                last_presence_at: None,
                remote: HashMap::new(),
                view_runs: std::cell::Cell::new(0),
                doc_version: 1,
                theme_override: None,
                loaded_embedded,
                seq: 0,
                handle,
            }
        }

        fn load(&mut self, name: &str, bytes: &[u8]) {
            match load_document(bytes) {
                Ok((document, images)) => {
                    // Keep the window waker the setup hook installed, so a picture
                    // that finishes decoding wakes a redraw with the real image.
                    let assets = Assets::in_memory().with_waker_of(&self.assets);
                    let mut loaded_embedded = HashSet::new();
                    for (image_name, image_bytes) in images {
                        assets.put_memory(&image_name, image_bytes);
                        loaded_embedded.insert(image_name);
                    }
                    self.assets = assets;
                    self.loaded_embedded = loaded_embedded;
                    self.document = document;
                    self.name = name.to_string();
                    self.error = None;
                    self.drag = None;
                    self.doc_version += 1;
                    self.fitted = false;
                    if self.size[0] > 0.0 {
                        self.fit();
                    }
                }
                Err(error) => self.error = Some(error),
            }
        }

        fn fit(&mut self) {
            self.fitted = true;
            if self.size[0] <= 0.0 || self.size[1] <= 0.0 {
                return;
            }
            if let Some(bounds) = geometry::content_bounds(&self.document, |_| true) {
                let padded = [
                    bounds[0] - FIT_PADDING,
                    bounds[1] - FIT_PADDING,
                    bounds[2] + FIT_PADDING,
                    bounds[3] + FIT_PADDING,
                ];
                self.viewport = fitted_viewport(padded, self.size, FIT_MAX_ZOOM);
                self.snap_tiles();
            }
        }

        /// Push the live camera to the current viewport: the built layer (rendered at
        /// `built_viewport`) lands exactly where `viewport` puts the world.
        fn apply_live(&mut self) {
            let scale = self.viewport.zoom / self.tile_zoom.max(1e-9);
            self.live_scale.set(scale);
            self.live_pan.set([
                self.viewport.pan_x - self.built_viewport.pan_x * scale,
                self.viewport.pan_y - self.built_viewport.pan_y * scale,
            ]);
        }

        /// Rebuild the layer at the current viewport on the next committed frame.
        fn snap_tiles(&mut self) {
            self.tile_zoom = self.viewport.zoom.max(1e-9);
            self.built_viewport = self.viewport.clone();
            self.snap_at = None;
            self.live_pan.set([0.0, 0.0]);
            self.live_scale.set(1.0);
        }

        /// Whether the built layer no longer covers the view well enough to move
        /// live: scale stretched past the crisp range, or the live travel passed
        /// the overscan margin the layer was built with.
        fn needs_snap(&self) -> bool {
            let scale = self.viewport.zoom / self.tile_zoom.max(1e-9);
            if !(0.7..=1.4).contains(&scale) {
                return true;
            }
            let travel_x = (self.viewport.pan_x - self.built_viewport.pan_x * scale).abs();
            let travel_y = (self.viewport.pan_y - self.built_viewport.pan_y * scale).abs();
            travel_x > self.size[0] * 0.35 * scale.max(1.0)
                || travel_y > self.size[1] * 0.35 * scale.max(1.0)
        }

        fn arm_snap(&mut self, tx: &mut Tx) {
            self.snap_at = Some(rune::time::Instant::now() + SNAP_AFTER);
            tx.wake_after(SNAP_AFTER);
        }

        /// The poll hook's settle: snap once the gesture has rested.
        fn settle_if_due(&mut self) -> bool {
            let due = self
                .snap_at
                .is_some_and(|at| rune::time::Instant::now() >= at);
            if due || self.needs_snap() {
                self.snap_tiles();
                true
            } else {
                false
            }
        }

        fn zoom_centre(&mut self, factor: f32) {
            let at = [self.size[0] / 2.0, self.size[1] / 2.0];
            self.viewport = zoom_about(&self.viewport, at, factor);
            self.snap_tiles();
        }

        fn drag(&mut self, drag: &mut Drag, tx: &mut Tx) {
            let screen = [drag.x, drag.y];
            match drag.phase {
                Phase::Down => self.drag_down(screen),
                Phase::Move => self.drag_move(screen, drag, tx),
                Phase::Up => self.drag_up(drag, tx),
            }
        }

        fn drag_down(&mut self, _screen: [f32; 2]) {
            self.drag = Some(DragState::Pan {
                start: self.viewport.clone(),
            });
        }

        fn drag_move(&mut self, _screen: [f32; 2], drag: &mut Drag, tx: &mut Tx) {
            if let Some(DragState::Pan { start }) = &self.drag {
                self.viewport.pan_x = start.pan_x + drag.dx;
                self.viewport.pan_y = start.pan_y + drag.dy;
                self.after_gesture(tx);
            }
        }

        fn drag_up(&mut self, drag: &mut Drag, tx: &mut Tx) {
            let Some(DragState::Pan { start }) = self.drag.take() else {
                return;
            };
            // A cancelled gesture (focus loss, second finger taken by a pinch,
            // Escape) puts the camera back where the press found it.
            if drag.cancelled() {
                self.viewport = start;
                self.apply_live();
                tx.live_only();
            } else {
                self.arm_snap(tx);
            }
        }

        fn wheel(&mut self, event: WheelEvent, tx: &mut Tx) -> bool {
            if event.mods.ctrl || event.mods.cmd {
                let factor = (1.0 + event.dy * 0.003).max(0.05);
                self.viewport = zoom_about(&self.viewport, [event.x, event.y], factor);
            } else {
                self.viewport.pan_x += event.dx;
                self.viewport.pan_y += event.dy;
            }
            self.after_gesture(tx);
            true
        }

        fn magnify(&mut self, event: MagnifyEvent, tx: &mut Tx) -> bool {
            self.viewport = zoom_about(&self.viewport, [event.x, event.y], 1.0 + event.delta);
            self.after_gesture(tx);
            true
        }

        /// A navigation step: move the tiles live and arm the settle either way.
        /// The mounted tile range is NOT synced here: on a dense drawing a range
        /// remount per step cost a full tile rebuild inside the gesture (measured
        /// 50-100 ms long tasks per pan step). The settle's committed frame re-syncs
        /// the range via `sync_content`, so a long pan can show paper at the far
        /// edge until it rests — the editor's trade, minus its incremental remount.
        fn after_gesture(&mut self, tx: &mut Tx) {
            if self.needs_snap() {
                self.snap_tiles();
            } else {
                self.apply_live();
                tx.live_only();
            }
            self.arm_snap(tx);
        }

        /// Drop remote peers silent for `PEER_STALE_AFTER`; returns whether any were removed.
        fn prune_stale_peers(&mut self) -> bool {
            let now = rune::time::Instant::now();
            let before = self.remote.len();
            self.remote
                .retain(|_, (_, _, at)| now.duration_since(*at) < PEER_STALE_AFTER);
            let removed = self.remote.len() != before;
            if removed {
                let fresh: HashSet<String> = self.remote.keys().cloned().collect();
                self.live.prune_peers(&fresh);
            }
            removed
        }

        /// Recompute the visible document from the live fold (a no-op locally) and
        /// register any embedded images it carries that were not already loaded.
        fn refresh_document(&mut self) {
            if let Some(visible) = self.live.visible_document() {
                self.document = visible;
                self.doc_version += 1;
            }
            let pending: Vec<(String, String)> = self
                .document
                .embedded_assets
                .iter()
                .filter(|(k, _)| !self.loaded_embedded.contains(k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for (name, data) in pending {
                if let Ok(bytes) = STANDARD.decode(data.as_bytes())
                    && crate::assets::matches_name(&name, &bytes)
                {
                    self.assets.put_memory(&name, bytes);
                    self.loaded_embedded.insert(name.clone());
                    self.live.note_asset(&name);
                }
            }
        }

        fn asset_has_fx(document: &Document, name: &str) -> bool {
            document
                .elements
                .iter()
                .chain(document.components.iter().flat_map(|c| c.elements.iter()))
                .filter_map(|e| e.image.as_ref())
                .any(|img| {
                    img.asset == name && (!img.obscure.is_empty() || !img.redact.is_empty())
                })
        }

        fn on_live_text(&mut self, text: &str, tx: &mut Tx) {
            let parsed = WebMsg::parse(text);
            let _ = self.prune_stale_peers();
            match parsed {
                Ok(Some(WebMsg::Asset { name, data })) => match STANDARD.decode(data.as_bytes()) {
                    Ok(bytes) if crate::assets::matches_name(&name, &bytes) => {
                        self.assets.put_memory(&name, bytes);
                        self.loaded_embedded.insert(name.clone());
                        self.live.note_asset(&name);
                        self.doc_version += 1;
                    }
                    Ok(bytes)
                        if Self::asset_has_fx(&self.document, &name)
                            && crate::assets::sniff(&bytes)
                                .is_ok_and(|(ext, _)| ext == "png") =>
                    {
                        self.assets.put_baked_memory(&name, bytes);
                        self.loaded_embedded.insert(name.clone());
                        self.live.note_asset(&name);
                        self.doc_version += 1;
                    }
                    Ok(_) => self.error = Some(format!("Image {name} does not match its name")),
                    Err(e) => self.error = Some(format!("Image {name} is damaged: {e}")),
                },
                Ok(Some(msg)) => {
                    let terminal = matches!(msg, WebMsg::Ended { .. } | WebMsg::Rejected { .. });
                    let doc_changed = matches!(msg, WebMsg::Welcome { .. } | WebMsg::Commit { .. });
                    let was_live = self.live.is_live();
                    if let WebMsg::Presence {
                        peer_id: Some(ref peer),
                        cursor,
                        ref selected,
                    } = msg
                    {
                        self.remote.insert(
                            peer.clone(),
                            (cursor, selected.clone(), rune::time::Instant::now()),
                        );
                        tx.wake_after(PEER_STALE_AFTER);
                    }
                    // Handle one live frame; resync if the client signals a gap or invalid delta.
                    let sends = self.live.on_message(msg);
                    for text in sends {
                        if text == "\u{1}resync" {
                            self.error =
                                Some("Out of sync — reconnecting for a fresh snapshot".to_string());
                            restart_live();
                        } else {
                            send_live_text(&text);
                        }
                    }
                    if terminal {
                        close_live();
                    }
                    if doc_changed {
                        self.refresh_document();
                        if self.live.is_live() && !self.document.meta.title.is_empty() {
                            self.name = self.document.meta.title.clone();
                        }
                        if self.live.is_live() && !was_live {
                            self.was_live = true;
                            self.fitted = false;
                            if self.size[0] > 0.0 {
                                self.fit();
                            }
                        }
                        self.request_assets();
                    }
                }
                Ok(None) => {}
                Err(error) => self.error = Some(error),
            }
        }

        fn request_assets(&mut self) {
            for text in self.live.asset_requests() {
                send_live_text(&text);
            }
        }

        fn send_presence(&mut self, cursor_world: Option<[f32; 2]>) {
            if !self.live.is_live() {
                return;
            }
            send_live_text(&LiveClient::presence_text(cursor_world, Vec::new()));
        }

        /// Load `?fixture=<name>` from `fixtures/<name>.crtalo.json` beside the page,
        /// when the URL asks for one (the local test path; see `web/README.md`).
        fn load_fixture(&mut self) {
            let name = fixture_name();
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return;
            }
            self.seq = self.seq.wrapping_add(1);
            let seq = self.seq;
            let handle = self.handle.clone();
            let url = format!("fixtures/{name}.crtalo.json");
            wasm_bindgen_futures::spawn_local(async move {
                let result = fetch_bytes(&url).await;
                handle.update_if(move |s, tx| {
                    if s.seq != seq {
                        return false;
                    }
                    match result {
                        Ok(bytes) => s.load(&format!("{name}.crtalo.json"), &bytes),
                        Err(error) => s.error = Some(error),
                    }
                    tx.instant();
                    true
                });
            });
        }

        fn load_handle(&mut self, file: &FileHandle) {
            self.seq = self.seq.wrapping_add(1);
            let seq = self.seq;
            let handle = self.handle.clone();
            let file = file.clone();
            let name = file.name().to_string();
            wasm_bindgen_futures::spawn_local(async move {
                let result = file.read().await;
                handle.update_if(move |s, tx| {
                    if s.seq != seq {
                        return false;
                    }
                    match result {
                        Ok(bytes) => s.load(&name, &bytes),
                        Err(error) => s.error = Some(format!("Could not read {name}: {error}")),
                    }
                    tx.instant();
                    true
                });
            });
        }

        fn load_web_file(&mut self, content: &ClipboardContent) {
            let Some(file) = content.web_files().first().cloned() else {
                return;
            };
            self.seq = self.seq.wrapping_add(1);
            let seq = self.seq;
            let handle = self.handle.clone();
            let name = file.name().to_string();
            wasm_bindgen_futures::spawn_local(async move {
                let result = file.read(MAX_FILE_BYTES).await;
                handle.update_if(move |s, tx| {
                    if s.seq != seq {
                        return false;
                    }
                    match result {
                        Some(bytes) => s.load(&name, &bytes),
                        None => s.error = Some(format!("Could not read {name} as a drawing")),
                    }
                    tx.instant();
                    true
                });
            });
        }
    }

    #[wasm_bindgen::prelude::wasm_bindgen(inline_js = "
        export function fixtureName() {
            return new URLSearchParams(location.search).get('fixture') || '';
        }
        export async function fetchBytes(url) {
            const response = await fetch(url, { cache: 'no-store' });
            if (!response.ok) throw new Error('HTTP ' + response.status + ' loading ' + url);
            return new Uint8Array(await response.arrayBuffer());
        }
        export function pickFile() {
            const input = document.createElement('input');
            input.type = 'file';
            input.accept = '.rune-canvas.json,.crtalo.json,.json';
            input.onchange = async () => {
                const file = input.files && input.files[0];
                if (!file) return;
                const bytes = new Uint8Array(await file.arrayBuffer());
                if (typeof window.webLoadFile === 'function') window.webLoadFile(file.name, bytes);
            };
            input.click();
        }
        export function recordFrame(zoom, elements, name, views) {
            window.__crtaloWeb = { frames: (window.__crtaloWeb?.frames || 0) + 1, zoom, elements, name, views };
        }
        export function invitationFragment() { return location.hash || ''; }
        export function queryName() { return new URLSearchParams(location.search).get('name') || ''; }
        export function clearFragment() {
            if (location.hash) history.replaceState(null, '', location.pathname + location.search);
        }
        export function liveSocketUrl() {
            const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
            return scheme + '//' + location.host + '/v1/live';
        }
        const liveState = { ws: null, attempt: 0, stop: false, queue: [], url: '' };
        function openLive() {
            const ws = new WebSocket(liveState.url);
            liveState.ws = ws;
            ws.onopen = () => {
                liveState.attempt = 0;
                for (const text of liveState.queue.splice(0)) ws.send(text);
                window.__crtaloLiveHandlers?.open?.();
            };
            ws.onmessage = (event) => { if (typeof event.data === 'string') window.__crtaloLiveHandlers?.message?.(event.data); };
            ws.onerror = () => { try { ws.close(); } catch {} };
            ws.onclose = () => {
                if (liveState.ws === ws) liveState.ws = null;
                window.__crtaloLiveHandlers?.close?.();
                if (!liveState.stop) {
                    const delay = Math.min(10000, 500 * Math.pow(2, liveState.attempt)) + Math.random() * 250;
                    liveState.attempt++;
                    setTimeout(() => { if (!liveState.stop) openLive(); }, delay);
                }
            };
        }
        export function connectLive(url) {
            liveState.stop = false;
            liveState.url = url;
            if (liveState.ws) { try { liveState.ws.close(); } catch {} }
            openLive();
        }
        export function sendLive(text) {
            if (liveState.ws && liveState.ws.readyState === 1) liveState.ws.send(text);
            else liveState.queue.push(text);
        }
        export function closeLive() {
            liveState.stop = true;
            liveState.queue.length = 0;
            if (liveState.ws) { try { liveState.ws.close(); } catch {} liveState.ws = null; }
        }
        export function restartLive() {
            if (liveState.ws) { try { liveState.ws.close(); } catch {} }
        }
    ")]
    extern "C" {
        #[wasm_bindgen(js_name = fixtureName)]
        fn fixture_name() -> String;
        #[wasm_bindgen(js_name = fetchBytes)]
        fn fetch_bytes_promise(url: &str) -> js_sys::Promise;
        #[wasm_bindgen(js_name = pickFile)]
        fn pick_file();
        #[wasm_bindgen(js_name = recordFrame)]
        fn record_frame(zoom: f32, elements: usize, name: &str, views: u64);
        #[wasm_bindgen(js_name = invitationFragment)]
        fn invitation_fragment() -> String;
        #[wasm_bindgen(js_name = queryName)]
        fn query_name() -> String;
        #[wasm_bindgen(js_name = clearFragment)]
        fn clear_fragment();
        #[wasm_bindgen(js_name = liveSocketUrl)]
        fn live_socket_url() -> String;
        #[wasm_bindgen(js_name = connectLive)]
        fn connect_live(url: &str);
        #[wasm_bindgen(js_name = sendLive)]
        fn send_live_text(text: &str);
        #[wasm_bindgen(js_name = closeLive)]
        fn close_live();
        #[wasm_bindgen(js_name = restartLive)]
        fn restart_live();
    }

    /// The socket opened: tell the client machine, which sends its Join frame.
    #[wasm_bindgen::prelude::wasm_bindgen]
    pub fn live_open() {
        if let Some(handle) = HANDLE.get().cloned() {
            handle.update(|s, tx| {
                s.live.on_connected();
                if let Some(join) = s.live.join_text() {
                    send_live_text(&join);
                }
                tx.instant();
            });
        }
    }

    /// One text frame from the room.
    #[wasm_bindgen::prelude::wasm_bindgen]
    pub fn live_message(text: String) {
        if let Some(handle) = HANDLE.get().cloned() {
            handle.update(move |s, tx| {
                s.on_live_text(&text, tx);
                tx.instant();
            });
        }
    }

    /// The socket closed: the client machine decides whether to reconnect (the JS
    /// bridge owns the backoff timer and stops for good once `closeLive` was called).
    #[wasm_bindgen::prelude::wasm_bindgen]
    pub fn live_close() {
        if let Some(handle) = HANDLE.get().cloned() {
            handle.update(|s, tx| {
                s.live.on_disconnected();
                tx.instant();
            });
        }
    }

    /// `fixtures/<name>.crtalo.json` fetched as bytes; the JS helper throws on HTTP errors.
    async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
        use wasm_bindgen::JsCast;
        let promise = fetch_bytes_promise(url);
        let value = wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .map_err(|e| format!("Could not load {url}: {e:?}"))?;
        let bytes = value
            .dyn_into::<js_sys::Uint8Array>()
            .map_err(|_| format!("Could not read {url}"))?;
        Ok(bytes.to_vec())
    }

    /// Called by the page's file picker (`web/index.html` wires `window.webLoadFile`).
    #[wasm_bindgen::prelude::wasm_bindgen]
    pub fn web_load_file(name: String, bytes: js_sys::Uint8Array) {
        let Some(handle) = HANDLE.get().cloned() else {
            return;
        };
        let bytes = bytes.to_vec();
        handle.update_if(move |s, tx| {
            s.load(&name, &bytes);
            tx.instant();
            true
        });
    }

    fn button(
        key: &'static str,
        label: impl Into<String>,
        color: rune::Color,
        on_press: impl Fn(&mut State) + 'static,
    ) -> El {
        let label = label.into();
        el().key(key)
            .role("button")
            .label(label.clone())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(44.0)
            .px(14.0)
            .center()
            .radius(10.0)
            .child(text(label).font(type_::LABEL).color(color))
            .on_press(on_press)
    }

    fn view(state: &State, cx: &mut Cx<State>) -> El {
        state.view_runs.set(state.view_runs.get() + 1);
        let dark = state.theme_override.unwrap_or_else(|| cx.system_dark());
        let chrome = crate::themes::Chrome::crtalo(dark);
        let [top, right, bottom, left] = cx.safe_area();
        let size = if state.size[0] > 0.0 {
            state.size
        } else {
            [800.0, 600.0]
        };
        state.assets.begin_frame();
        let context = RenderContext::new(&state.built_viewport, size, dark, &state.assets);
        let render_theme = crate::render::Theme::new(&state.document, &context);
        let paper_bg = if render_theme.paper.a > 0.0 {
            render_theme.paper
        } else {
            chrome.paper.color()
        };
        let mut world_children = vec![built_layer(state, &context, size)];
        if let Some(overlay) = overlay_shape(state) {
            world_children.push(
                canvas(overlay)
                    .key("overlay")
                    .size(size[0], size[1])
                    .absolute(0.0, 0.0),
            );
        }
        let camera = el()
            .key("camera-viewport")
            .absolute(0.0, 0.0)
            .size(size[0], size[1])
            .clip_soft(0.0)
            .child(
                el().key("camera-world")
                    .absolute(0.0, 0.0)
                    .size(size[0], size[1])
                    .origin(0.0, 0.0)
                    .live_offset(&state.live_pan)
                    .live_scale(&state.live_scale)
                    .children(world_children),
            );
        let canvas_el = el()
            .key("canvas")
            .w_full()
            .grow(1.0)
            .shrink()
            .cursor(if state.drag.is_some() {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .touch_drags_at_once()
            .on_layout(|s: &mut State, r| {
                let size = [r[2], r[3]];
                if size != s.size && size[0] > 0.0 && size[1] > 0.0 {
                    s.size = size;
                    if !s.fitted {
                        s.fit();
                    } else {
                        s.snap_tiles();
                    }
                }
            })
            .on_drag(|s: &mut State, d, tx| s.drag(d, tx))
            .on_wheel(|s: &mut State, e, tx| s.wheel(e, tx))
            .on_magnify(|s: &mut State, e, tx| s.magnify(e, tx))
            .on_pointer_move_local(|s: &mut State, p, tx| {
                let now = rune::time::Instant::now();
                let due = s
                    .last_presence_at
                    .is_none_or(|at| now >= at + std::time::Duration::from_millis(120));
                if due {
                    s.last_presence_at = Some(now);
                    let world = screen_to_world(&s.viewport, [p.x, p.y]);
                    s.send_presence(Some(world));
                }
                // Hover only feeds presence: never recommit a frame for it (a committed
                // frame re-syncs tiles — the dense-pan long tasks came from here).
                tx.live_only();
            })
            .on_drop_file_handles(|s: &mut State, files, _| {
                if let Some(file) = files.first() {
                    s.load_handle(file);
                }
            })
            .on_paste_content(|s: &mut State, content, _| s.load_web_file(content))
            .child(camera);
        let canvas_el = canvas_el.clip_soft(0.0);

        let zoom_label = format!("{:.0}%", state.viewport.zoom * 100.0);
        let mut status = state.name.clone();
        if let Some(error) = &state.error {
            status = error.clone();
        } else if let Some(note) = &state.gpu_note {
            status = format!("{} \u{00b7} {note}", state.name);
        } else {
            status = match &state.live.status {
                LiveStatus::Local => status,
                LiveStatus::Connecting => "Connecting\u{2026}".to_string(),
                LiveStatus::Live => {
                    format!("Live \u{00b7} view only \u{00b7} seq {}", state.live.seq())
                }
                LiveStatus::Reconnecting { attempt } => {
                    format!("Reconnecting (attempt {attempt})\u{2026}")
                }
                LiveStatus::Ended { reason } => format!("Room ended: {reason}"),
                LiveStatus::Rejected { reason } => format!("Not admitted: {reason}"),
            };
        }

        let ink = chrome.ink.color();
        let muted = chrome.muted.color();
        let toolbar = col()
            .key("toolbar")
            .w_full()
            .px(10.0 + left)
            .pr(10.0 + right)
            .pb(8.0 + bottom)
            .pt(6.0)
            .gap(6.0)
            .fill(chrome.panel.color());
        let mut nav = row().key("nav").w_full().gap(6.0).center_y();
        if !state.live.is_live() && matches!(state.live.status, LiveStatus::Local) {
            nav = nav.child(button("open", "Open\u{2026}", ink, |_: &mut State| {
                pick_file()
            }));
        }
        nav = nav
            .child(button("fit", "Fit", ink, |s: &mut State| s.fit()))
            .child(button("zoom-out", "\u{2212}", ink, |s: &mut State| {
                s.zoom_centre(1.0 / 1.25)
            }))
            .child(text(zoom_label).font(type_::LABEL).color(ink))
            .child(button("zoom-in", "+", ink, |s: &mut State| {
                s.zoom_centre(1.25)
            }))
            .child(button(
                "theme-toggle",
                if dark { "Light" } else { "Dark" },
                ink,
                move |s: &mut State| s.theme_override = Some(!dark),
            ));
        let toolbar = toolbar.child(nav).child(
            text(status)
                .font(type_::LABEL)
                .color(if state.error.is_some() {
                    danger_color(dark)
                } else {
                    muted
                })
                .w_full(),
        );

        let root = col()
            .key("web-root")
            .w_full()
            .h_full()
            .pt(top)
            .pl(left)
            .pr(right)
            .gap(0.0)
            .fill(paper_bg)
            .child(canvas_el);
        root.child(toolbar)
    }

    /// A cheap, read-only fingerprint of picture readiness for the memo key: when a
    /// decode finishes or new in-memory bytes arrive, the word changes and the memoized
    /// layer rebuilds with the image — without starting any decodes here.
    fn pictures_word(state: &State) -> u64 {
        let mut names: Vec<&str> = Vec::new();
        for e in &state.document.elements {
            if let Some(image) = &e.image {
                names.push(image.asset.as_str());
            }
        }
        for master in &state.document.components {
            for e in &master.elements {
                if let Some(image) = &e.image {
                    names.push(image.asset.as_str());
                }
            }
        }
        names.sort_unstable();
        names.dedup();
        state.assets.ready_fingerprint(&names)
    }

    /// The static document layer at the built viewport, memoized: a pan frame runs
    /// `view()` again but reuses this tree until the document, built camera, size
    /// or a picture's readiness actually changes.
    fn built_layer(state: &State, context: &RenderContext, size: [f32; 2]) -> El {
        let version = (
            state.doc_version,
            state.built_viewport.pan_x.to_bits(),
            state.built_viewport.pan_y.to_bits(),
            state.built_viewport.zoom.to_bits(),
            size[0].to_bits(),
            size[1].to_bits(),
            context.dark,
            pictures_word(state),
        );
        rune::memo("web-document-layer", version, move || {
            let mut ctx =
                RenderContext::new(&state.built_viewport, size, context.dark, context.assets);
            ctx.overscan = true;
            crate::render::document(
                el().key("document-layer")
                    .absolute(0.0, 0.0)
                    .size(size[0], size[1]),
                &state.document,
                &ctx,
            )
        })
    }

    fn peer_color(peer: &str) -> rune::Color {
        const PALETTE: [(f32, f32, f32); 5] = [
            (0.92, 0.45, 0.12),
            (0.05, 0.6, 0.55),
            (0.8, 0.25, 0.6),
            (0.25, 0.65, 0.3),
            (0.5, 0.35, 0.9),
        ];
        let slot: usize = peer.bytes().map(|b| b as usize).sum();
        let (r, g, b) = PALETTE[slot % PALETTE.len()];
        rune::Color { r, g, b, a: 1.0 }
    }

    fn district_peer_colors(state: &State, mut shape: Shape, tz: f32) -> (Shape, bool) {
        let now = rune::time::Instant::now();
        let pan_x = state.built_viewport.pan_x;
        let pan_y = state.built_viewport.pan_y;
        let mut drew = false;
        let needs_index = state
            .remote
            .values()
            .any(|(_, selected, at)| now.duration_since(*at) < PEER_STALE_AFTER && !selected.is_empty());
        let index_and_elements = needs_index.then(|| {
            let index = geometry::Index::new(&state.document);
            let by_id: HashMap<&str, &Element> = state
                .document
                .elements
                .iter()
                .map(|e| (e.id.as_str(), e))
                .collect();
            (index, by_id)
        });
        for (peer, (cursor, selected, at)) in &state.remote {
            if now.duration_since(*at) >= PEER_STALE_AFTER {
                continue;
            }
            let color = peer_color(peer);
            if let Some(world) = cursor {
                let x = world[0] * tz + pan_x;
                let y = world[1] * tz + pan_y;
                shape = shape.line([x - 7.0, y], [x + 7.0, y], 2.0, LineCap::Round, color);
                shape = shape.line([x, y - 7.0], [x, y + 7.0], 2.0, LineCap::Round, color);
                shape = shape.rect([x - 2.0, y - 2.0, 4.0, 4.0], color);
                drew = true;
            }
            if let Some((index, by_id)) = &index_and_elements {
                for id in selected {
                    if let Some(element) = by_id.get(id.as_str()) {
                        let b = geometry::bounds(index, element);
                        let rect = [
                            b[0] * tz + pan_x,
                            b[1] * tz + pan_y,
                            (b[2] - b[0]) * tz,
                            (b[3] - b[1]) * tz,
                        ];
                        for segment in [
                            ([rect[0], rect[1]], [rect[0] + rect[2], rect[1]]),
                            (
                                [rect[0] + rect[2], rect[1]],
                                [rect[0] + rect[2], rect[1] + rect[3]],
                            ),
                            (
                                [rect[0] + rect[2], rect[1] + rect[3]],
                                [rect[0], rect[1] + rect[3]],
                            ),
                            ([rect[0], rect[1] + rect[3]], [rect[0], rect[1]]),
                        ] {
                            shape = shape.line(
                                segment.0,
                                segment.1,
                                1.5,
                                LineCap::Butt,
                                color.alpha(0.8),
                            );
                        }
                        drew = true;
                    }
                }
            }
        }
        (shape, drew)
    }

    /// Camera-local overlay shapes for remote guests' cursors and selection outlines.
    /// Coordinates are `world * tile_zoom + built_viewport.pan`, matching the
    /// `camera-world` layer they sit in.
    fn overlay_shape(state: &State) -> Option<Shape> {
        let tz = state.tile_zoom;
        let (shape, drew) = district_peer_colors(state, Shape::new(), tz);
        drew.then_some(shape)
    }

    #[wasm_bindgen::prelude::wasm_bindgen(start)]
    pub fn start() {
        // The invitation fragment is read once, then cleared from the URL so the
        // secret never reaches logs, history or a reload.
        let invitation = parse_invitation(&invitation_fragment());
        let invited = invitation.is_some();
        if invited {
            clear_fragment();
        }
        let guest_name = {
            let name = query_name();
            let trimmed = name.trim();
            if trimmed.is_empty() {
                "Web guest".to_string()
            } else {
                trimmed.chars().take(32).collect()
            }
        };
        let mut spec = AppSpec::new("Crtalo", (1024.0, 768.0), || unreachable!(), view);
        // Decode finishes on Rune's task pool; the waker is how a ready picture
        // reaches the screen (otherwise the placeholder stays until the next input).
        spec.setup = Some(|s: &mut State, waker| s.assets.set_waker(waker));
        spec.poll = Some(|s: &mut State, _, tx| {
            let settled = s.settle_if_due();
            let pruned = s.prune_stale_peers();
            if let Some(next_expiry) = s
                .remote
                .values()
                .map(|(_, _, at)| {
                    PEER_STALE_AFTER.saturating_sub(rune::time::Instant::now().duration_since(*at))
                })
                .min()
                && !next_expiry.is_zero()
            {
                tx.wake_after(next_expiry);
            }
            if settled || pruned {
                tx.instant();
                true
            } else {
                false
            }
        });
        let app = App::new(spec);
        let handle = app.handle();
        let _ = HANDLE.set(handle.clone());
        let init_handle = handle.clone();
        let gpu_handle = handle.clone();
        app.init(move || State::new(init_handle.clone(), invitation.clone(), &guest_name))
            .on_ready(move |_| {
                if invited {
                    connect_live(&live_socket_url());
                } else {
                    handle.update(|s, tx| {
                        tx.instant();
                        s.load_fixture();
                    });
                }
            })
            .on_gpu_fallback(move |fallback| {
                let message = format!(
                    "GPU unavailable ({:?}: {}); showing the CPU renderer",
                    fallback.stage(),
                    fallback.reason()
                );
                let note = message;
                gpu_handle.update(move |s, tx| {
                    s.gpu_note = Some(note);
                    tx.instant();
                });
            })
            .on_frame_drawn(|rt| {
                record_frame(
                    rt.state.viewport.zoom,
                    rt.state.document.elements.len(),
                    &rt.state.name,
                    rt.state.view_runs.get(),
                );
            })
            .run();
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm::start;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_drawing_is_valid_and_loadable() {
        let (document, images) = smoke_document();
        document.validate().expect("smoke drawing validates");
        assert_eq!(document.elements.len(), 9);
        assert_eq!(images.len(), 1);
        let name = &images[0].0;
        assert!(document.elements.iter().all(|e| {
            e.image.as_ref().is_none_or(|i| &i.asset != name)
                || document
                    .elements
                    .iter()
                    .any(|other| other.id == "smoke-image")
        }));
        // Serialized with its image embedded, it reloads through the viewer loader.
        let mut stored = document.clone();
        stored.embed_assets = true;
        stored
            .embedded_assets
            .insert(name.clone(), STANDARD.encode(&images[0].1));
        let bytes = serde_json::to_vec(&stored).expect("serializes");
        let (loaded, loaded_images) = load_document(&bytes).expect("loads");
        // Loading retires the old default fill (the shared `parse_document` behaviour),
        // so compare against the expected document with that migration applied.
        let mut expected = document.clone();
        crate::scene::retire_default_fills(&mut expected);
        assert_eq!(loaded.elements, expected.elements);
        assert_eq!(loaded_images, images);
    }

    #[test]
    fn loader_refuses_garbage_and_oversized_files() {
        assert!(load_document(b"not json").is_err());
        assert!(load_document(b"{}").is_err());
        let big = vec![b' '; MAX_FILE_BYTES + 1];
        assert!(load_document(&big).is_err());
    }
}
