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
    use rune::tok::{self, type_};
    use rune::{
        App, AppHandle, AppSpec, ClipboardContent, Cursor, Cx, Drag, El, FileHandle, Live,
        MagnifyEvent, Phase, Tx, WheelEvent, col, el, row, text,
    };
    use std::sync::OnceLock;

    /// Padding around the fitted content, matching the native headless `--fit` default.
    const FIT_PADDING: f32 = 24.0;
    /// The same magnification cap as the native `--fit`.
    const FIT_MAX_ZOOM: f32 = 8.0;
    /// How long a gesture may rest before the built layer snaps to the live camera
    /// (the editor's zoom settle is 150 ms in `crate::camera`).
    const SNAP_AFTER: std::time::Duration = std::time::Duration::from_millis(150);

    static HANDLE: OnceLock<AppHandle<State>> = OnceLock::new();

    pub struct State {
        document: Document,
        assets: Assets,
        viewport: Viewport,
        /// The canvas area's size from its last layout; `[0, 0]` until the first one.
        size: [f32; 2],
        fitted: bool,
        name: String,
        error: Option<String>,
        gpu_note: Option<String>,
        drag_start: Option<Viewport>,
        /// The camera the built document layer was rendered at: gestures move it with
        /// `live_pan`/`live_scale` (the editor's live camera, minus its tiles) and a
        /// settle rebuilds it here, so a pan frame never relayouts the drawing.
        built_viewport: Viewport,
        live_pan: Live<[f32; 2]>,
        live_scale: Live<f32>,
        snap_at: Option<rune::time::Instant>,
        seq: u64,
        handle: AppHandle<State>,
    }

    impl State {
        fn new(handle: AppHandle<State>) -> Self {
            let (document, images) = smoke_document();
            let assets = Assets::in_memory();
            for (name, bytes) in images {
                assets.put_memory(&name, bytes);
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
                drag_start: None,
                built_viewport: Viewport::default(),
                live_pan: Live::new([0.0, 0.0]),
                live_scale: Live::new(1.0),
                snap_at: None,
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
                    for (image_name, image_bytes) in images {
                        assets.put_memory(&image_name, image_bytes);
                    }
                    self.assets = assets;
                    self.document = document;
                    self.name = name.to_string();
                    self.error = None;
                    self.drag_start = None;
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
            let scale = self.viewport.zoom / self.built_viewport.zoom.max(1e-9);
            self.live_scale.set(scale);
            self.live_pan.set([
                self.viewport.pan_x - self.built_viewport.pan_x * scale,
                self.viewport.pan_y - self.built_viewport.pan_y * scale,
            ]);
        }

        /// Rebuild the layer at the current viewport (the next committed frame does
        /// the building) and reset the live camera to identity over it.
        fn snap_tiles(&mut self) {
            self.built_viewport = self.viewport.clone();
            self.snap_at = None;
            self.live_pan.set([0.0, 0.0]);
            self.live_scale.set(1.0);
        }

        /// Whether the built layer no longer covers the view well enough to move live:
        /// the live offset travelled past the overscan margin, or the live scale
        /// stretched past the editor's crisp range.
        fn needs_snap(&self) -> bool {
            let scale = self.viewport.zoom / self.built_viewport.zoom.max(1e-9);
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
            match drag.phase {
                Phase::Down => self.drag_start = Some(self.viewport.clone()),
                Phase::Move => {
                    if let Some(start) = &self.drag_start {
                        self.viewport.pan_x = start.pan_x + drag.dx;
                        self.viewport.pan_y = start.pan_y + drag.dy;
                        if self.needs_snap() {
                            self.snap_tiles();
                        } else {
                            self.apply_live();
                            tx.live_only();
                        }
                    }
                }
                Phase::Up => {
                    // A cancelled gesture (focus loss, second finger taken by a pinch,
                    // Escape) puts the camera back where the press found it.
                    if drag.cancelled()
                        && let Some(start) = self.drag_start.take()
                    {
                        self.viewport = start;
                        self.apply_live();
                        tx.live_only();
                    } else {
                        self.drag_start = None;
                        self.arm_snap(tx);
                    }
                }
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

        /// A gesture step: move the built layer live when it still covers the view,
        /// else rebuild it (a committed frame), and arm the settle either way.
        fn after_gesture(&mut self, tx: &mut Tx) {
            if self.needs_snap() {
                self.snap_tiles();
            } else {
                self.apply_live();
                tx.live_only();
            }
            self.arm_snap(tx);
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
        export function recordFrame(zoom, elements, name) {
            window.__crtaloWeb = { frames: (window.__crtaloWeb?.frames || 0) + 1, zoom, elements, name };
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
        fn record_frame(zoom: f32, elements: usize, name: &str);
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
        label: &str,
        color: rune::Color,
        on_press: impl Fn(&mut State) + 'static,
    ) -> El {
        el().key(key)
            .role("button")
            .label(label.to_string())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .h(44.0)
            .px(14.0)
            .center()
            .radius(10.0)
            .child(text(label.to_string()).font(type_::LABEL).color(color))
            .on_press(on_press)
    }

    fn view(state: &State, cx: &mut Cx<State>) -> El {
        let dark = cx.system_dark();
        let theme = tok::theme(dark);
        let [top, right, bottom, left] = cx.safe_area();
        let size = if state.size[0] > 0.0 {
            state.size
        } else {
            [800.0, 600.0]
        };
        state.assets.begin_frame();
        let mut context = RenderContext::new(&state.built_viewport, size, dark, &state.assets);
        // The layer is built wider than the window so a live pan has margin to move in
        // before the settle rebuilds it centred on the view.
        context.overscan = true;
        let built = crate::render::document(
            el().key("document-layer")
                .absolute(0.0, 0.0)
                .size(size[0], size[1]),
            &state.document,
            &context,
        );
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
                    .child(built),
            );
        let canvas = el()
            .key("canvas")
            .w_full()
            .grow(1.0)
            .shrink()
            .cursor(if state.drag_start.is_some() {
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
                        // A new canvas size rebuilds the layer at this size.
                        s.snap_tiles();
                    }
                }
            })
            .on_drag(|s: &mut State, d, tx| s.drag(d, tx))
            .on_wheel(|s: &mut State, e, tx| s.wheel(e, tx))
            .on_magnify(|s: &mut State, e, tx| s.magnify(e, tx))
            .on_drop_file_handles(|s: &mut State, files, _| {
                if let Some(file) = files.first() {
                    s.load_handle(file);
                }
            })
            .on_paste_content(|s: &mut State, content, _| s.load_web_file(content))
            .child(camera);

        let zoom_label = format!("{:.0}%", state.viewport.zoom * 100.0);
        let mut status = state.name.clone();
        if let Some(error) = &state.error {
            status = error.clone();
        } else if let Some(note) = &state.gpu_note {
            status = format!("{} · {note}", state.name);
        }
        let toolbar = col()
            .key("toolbar")
            .w_full()
            .px(12.0 + left)
            .pr(12.0 + right)
            .pb(10.0 + bottom)
            .pt(8.0)
            .gap(6.0)
            .fill(theme.card)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(button("open", "Open…", theme.text, |_: &mut State| {
                        pick_file()
                    }))
                    .child(button("fit", "Fit", theme.text, |s: &mut State| s.fit()))
                    .child(button("zoom-out", "−", theme.text, |s: &mut State| {
                        s.zoom_centre(1.0 / 1.25)
                    }))
                    .child(text(zoom_label).font(type_::LABEL).color(theme.text))
                    .child(button("zoom-in", "+", theme.text, |s: &mut State| {
                        s.zoom_centre(1.25)
                    })),
            )
            .child(
                text(status)
                    .font(type_::LABEL)
                    .color(if state.error.is_some() {
                        rune::Color {
                            r: 0.85,
                            g: 0.25,
                            b: 0.2,
                            a: 1.0,
                        }
                    } else {
                        theme.text_secondary
                    })
                    .w_full(),
            );

        col()
            .key("web-root")
            .w_full()
            .h_full()
            .pt(top)
            .pl(left)
            .pr(right)
            .gap(0.0)
            .fill(theme.bg)
            .child(canvas)
            .child(toolbar)
    }

    #[wasm_bindgen::prelude::wasm_bindgen(start)]
    pub fn start() {
        let mut spec = AppSpec::new("Crtalo", (1024.0, 768.0), || unreachable!(), view);
        // Decode finishes on Rune's task pool; the waker is how a ready picture
        // reaches the screen (otherwise the placeholder stays until the next input).
        spec.setup = Some(|s: &mut State, waker| s.assets.set_waker(waker));
        spec.poll = Some(|s: &mut State, _, tx| {
            if s.settle_if_due() {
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
        app.init(move || State::new(init_handle.clone()))
            .on_ready(move |_| {
                handle.update(|s, tx| {
                    tx.instant();
                    s.load_fixture();
                })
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
