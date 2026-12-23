//! Presentation mode: each scene (or frame) of a drawing is a slide, fitted tightly to the
//! full-screen window and reached with the arrow keys, space, a click or the presenter HUD. A
//! drawing without scenes or frames presents as one slide. The viewport the person was working in
//! is never changed by a presentation, so leaving it restores it exactly.
use super::gesture::laser_point_is_far;
use super::{AppState, Modal};
use crate::camera::{breathing, ease, ease_out_cubic, glide, viewport_for};
use crate::geometry;
use crate::replay::{ReplayPace, ReplayPlan};
use crate::scene::{
    ClickHighlight, Document, EffectTrigger, Element, MAX_TRANSITION_SECS, MIN_TRANSITION_SECS,
    PresentControls, SlideDirection, SlideSettings, Transition, Viewport,
};
use crate::scenes;
use rune::{Drag, Key, KeyEvent, Live, Mods, Phase, Tx};
use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a glide between slides takes.
pub(super) const MOVE: Duration = Duration::from_millis(500);
/// The presenter HUD stays this long after the pointer or a slide change.
const HUD_SHOWN: Duration = Duration::from_millis(2600);
/// It fades out over this long at the end of HUD_SHOWN.
const HUD_FADE: Duration = Duration::from_millis(450);
/// A pointer move smaller than this does not wake the HUD again.
const HUD_POINTER_SLOP: f32 = 4.0;
/// The shortest gap between HUD wakes from pointer movement.
const HUD_POINTER_GAP: Duration = Duration::from_millis(150);
/// A press that travels less than this is a click.
const CLICK_SLOP: f32 = 4.0;
/// Auto-advance waits this long after the last laser point before it resumes.
const LASER_RESUME: Duration = Duration::from_secs(2);
/// Duration of one presentation click-to-pulse animation.
const PULSE_DURATION: Duration = Duration::from_millis(900);
/// Auto-advance waits this long after a click highlight before it resumes.
const HIGHLIGHT_RESUME: Duration = Duration::from_millis(2500);
/// How long the click-mode toast stays visible after cycling with `C`.
const CLICK_TOAST_DURATION: Duration = Duration::from_millis(1800);

/// Whether a click highlight is a brief expanding pulse or a sustained breathing glow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightStyle {
    Pulse,
    Glow,
}

/// One ephemeral highlight placed on an element during a presentation (never saved, never dirties
/// the document).
#[derive(Clone, Debug, PartialEq)]
pub struct PresentationHighlight {
    pub element_id: String,
    pub style: HighlightStyle,
    pub started_at: Instant,
}

/// Short label for the HUD button showing the active click-highlight mode.
pub fn click_highlight_button_label(mode: ClickHighlight) -> &'static str {
    match mode {
        ClickHighlight::Pulse => "Click: Pulse",
        ClickHighlight::Glow => "Click: Glow",
        ClickHighlight::PinGlow => "Click: Pin",
        ClickHighlight::Off => "Click: Off",
    }
}

/// Next mode when cycling with `C` or the HUD button.
pub fn next_click_highlight(mode: ClickHighlight) -> ClickHighlight {
    match mode {
        ClickHighlight::Pulse => ClickHighlight::Glow,
        ClickHighlight::Glow => ClickHighlight::PinGlow,
        ClickHighlight::PinGlow => ClickHighlight::Off,
        ClickHighlight::Off => ClickHighlight::Pulse,
    }
}

/// The distance between two window points, in points.
fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// One slide of a presentation: a scene or frame, or the whole drawing when there is neither.
#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    pub rect: [f32; 4],
    pub order: u32,
    pub label: Option<String>,
    pub transition: Transition,
    /// The scene's own slide time, when it sets one. None means the drawing's default.
    pub show_for: Option<f32>,
    /// The presenter's private speaker notes for this slide, when the scene sets any.
    pub notes: Option<String>,
}

/// The currently running visit of a cached slide intro. The plan itself is built once and cached
/// per slide for the lifetime of the presentation.
pub struct PresentationIntro {
    pub slide: usize,
    pub started: Instant,
}

/// A prebuilt replay of just one slide's assigned content.
pub struct PresentationIntroPlan {
    pub(super) source: Document,
    pub(super) plan: ReplayPlan,
    pub(super) duration: Duration,
    pub(super) show_tip: bool,
}

fn blank_like(document: &Document) -> Document {
    let mut blank = document.clone();
    blank.elements.clear();
    blank
}

/// Select only the content assigned to a slide. Scenes and frames are camera metadata, not content.
fn intro_document(document: &Document, index: usize, rect: [f32; 4]) -> Document {
    let found = scenes::scenes(document);
    let mut out = document.clone();
    if found.is_empty() {
        let index = geometry::Index::new(document);
        out.elements.retain(|e| {
            if matches!(e.kind.as_str(), "scene" | "frame") {
                return false;
            }
            let bounds = geometry::bounds(&index, e);
            let [l, t, r, b] = bounds;
            let (x, y) = ((l + r) * 0.5, (t + b) * 0.5);
            x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
        });
    } else {
        let assigned = scenes::assign(document, &found);
        let mut i = 0;
        out.elements.retain(|e| {
            let keep = !matches!(e.kind.as_str(), "scene" | "frame")
                && assigned.get(i).copied().flatten() == Some(index);
            i += 1;
            keep
        });
    }
    out
}

/// The slides of a drawing in presentation order: its scenes (frames stand in when there are no
/// scene elements), or the whole drawing as one slide when there are neither.
pub fn slide_list(document: &Document) -> Vec<Slide> {
    let found = scenes::scenes(document);
    if !found.is_empty() {
        return found
            .into_iter()
            .map(|s| Slide {
                rect: s.rect,
                order: s.order,
                label: s.label,
                transition: s.transition,
                show_for: s.show_for,
                notes: s.notes.clone(),
            })
            .collect();
    }
    geometry::content_bounds(document, |_| true)
        .map(|rect| Slide {
            rect,
            order: 1,
            label: None,
            transition: Transition::Glide,
            show_for: None,
            notes: None,
        })
        .into_iter()
        .collect()
}

/// The slide rectangles, in presentation order. Kept as a small convenience for callers that only
/// need the geometry.
pub fn slides(document: &Document) -> Vec<[f32; 4]> {
    slide_list(document).into_iter().map(|s| s.rect).collect()
}

fn rect_of(e: &Element) -> [f32; 4] {
    [
        e.x.min(e.x + e.w),
        e.y.min(e.y + e.h),
        e.x.max(e.x + e.w),
        e.y.max(e.y + e.h),
    ]
}

/// Whether the drawing has scenes or frames, so a presentation shows a focus matte. A drawing
/// presented as one whole-drawing slide has nothing outside the slide to dim.
fn has_scenes(document: &Document) -> bool {
    !scenes::scenes(document).is_empty()
}

/// The world rectangle visible through v in a window of size.
fn visible_rect(v: &Viewport, size: [f32; 2]) -> [f32; 4] {
    [
        (0.0 - v.pan_x) / v.zoom,
        (0.0 - v.pan_y) / v.zoom,
        (size[0] - v.pan_x) / v.zoom,
        (size[1] - v.pan_y) / v.zoom,
    ]
}

fn lerp_rect(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

/// A canvas-independent `Slide` or `Fade` transition currently animating between two fitted slides.
#[derive(Clone, Debug)]
pub struct StageTransition {
    pub kind: Transition,
    pub from_slide: usize,
    pub from_rect: [f32; 4],
    /// Direction the outgoing slide exits (forward uses `transition_direction`, backward mirrors it).
    pub direction: SlideDirection,
    pub duration: Duration,
    pub started: Instant,
}

impl StageTransition {
    /// Progress in `0.0..=1.0` at `now`.
    pub fn progress(&self, now: Instant) -> f32 {
        let span = self.duration.as_secs_f32();
        if span <= 0.0 {
            return 1.0;
        }
        (now.saturating_duration_since(self.started).as_secs_f32() / span).clamp(0.0, 1.0)
    }

    pub fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= self.duration
    }
}

/// GPU-driven live offsets and opacities for the outgoing and incoming slide layers during a
/// `Slide` or `Fade` presentation transition.
pub struct StageLive {
    pub from_offset: Live<[f32; 2]>,
    pub to_offset: Live<[f32; 2]>,
    pub from_opacity: Live<f32>,
    pub to_opacity: Live<f32>,
}

impl Default for StageLive {
    fn default() -> Self {
        Self::new()
    }
}

impl StageLive {
    pub fn new() -> Self {
        Self {
            from_offset: Live::new([0.0, 0.0]),
            to_offset: Live::new([0.0, 0.0]),
            from_opacity: Live::new(0.0),
            to_opacity: Live::new(1.0),
        }
    }

    pub fn apply(&self, from_off: [f32; 2], to_off: [f32; 2], from_op: f32, to_op: f32) {
        self.from_offset.set(from_off);
        self.to_offset.set(to_off);
        self.from_opacity.set(from_op);
        self.to_opacity.set(to_op);
    }

    pub fn rest(&self) {
        self.apply([0.0, 0.0], [0.0, 0.0], 0.0, 1.0);
    }
}

/// `(from_offset, to_offset, from_opacity, to_opacity)` at normalized progress `t` in `0..=1`
/// for a stage transition inside a window of `size`.
pub fn stage_transform(
    kind: Transition,
    direction: SlideDirection,
    size: [f32; 2],
    t: f32,
) -> ([f32; 2], [f32; 2], f32, f32) {
    let e = ease_out_cubic(t);
    match kind {
        Transition::Slide => {
            let [dx, dy] = direction.exit_vector();
            let span_x = dx * size[0];
            let span_y = dy * size[1];
            let from_off = [span_x * e, span_y * e];
            let to_off = [-span_x * (1.0 - e), -span_y * (1.0 - e)];
            (from_off, to_off, 1.0, 1.0)
        }
        Transition::Fade => ([0.0, 0.0], [0.0, 0.0], 1.0 - e, e),
        Transition::Glide | Transition::Cut => ([0.0, 0.0], [0.0, 0.0], 0.0, 1.0),
    }
}

/// A viewport fitting an already-expanded world rectangle in the whole window, zoom clamped.
pub fn present_fit(rect: [f32; 4], size: [f32; 2]) -> Viewport {
    let mut v = viewport_for(rect, size);
    let zoom = v.zoom.clamp(0.05, 16.0);
    if zoom != v.zoom {
        let cx = (rect[0] + rect[2]) / 2.0;
        let cy = (rect[1] + rect[3]) / 2.0;
        v = Viewport {
            pan_x: size[0] / 2.0 - cx * zoom,
            pan_y: size[1] / 2.0 - cy * zoom,
            zoom,
        };
    }
    v
}

/// Where a presentation is. The camera is computed from the current slide each frame, so a
/// resized window (including the resize just after entering full screen) still fits the slide.
#[derive(Clone, Debug)]
pub struct Presenting {
    pub slide: usize,
    /// The world rectangle visible when the current move began.
    from_rect: [f32; 4],
    /// The slide rectangle shown before the current move, for the matte's smooth transit.
    from_slide: [f32; 4],
    /// None when the move is a cut (or a deck-stage `Slide`/`Fade`) rather than a glide.
    moved_at: Option<Instant>,
    /// Duration of the current glide move (respects `meta.slides.transition_duration`).
    move_duration: Duration,
    /// Active canvas-independent `Slide` or `Fade` transition between two fitted slides.
    pub stage_transition: Option<StageTransition>,
    /// When the HUD was last shown; it fades from here.
    pub hud_at: Option<Instant>,
    /// Whether the window was already full screen before presenting, so it stays that way.
    pub was_full_screen: bool,
    /// The last pointer position that woke the HUD, and when, for throttling.
    hud_pointer: Option<[f32; 2]>,
    hud_pointer_at: Option<Instant>,
    /// The HUD's screen rectangle from the last view, so a click on it never advances a slide.
    pub hud_rect: Cell<Option<[f32; 4]>>,
    /// When the current slide lands: a cut at once, a glide MOVE after it starts.
    landed: Instant,
    /// When the running clock began its wait, or None while the clock is stopped. It can lie in
    /// the future while a glide is still landing; the wait then has not begun.
    wait_from: Option<Instant>,
    /// The time left in the wait when the clock last stopped, or None for a whole wait. A
    /// resume carries on from it.
    remaining: Option<Duration>,
    /// P or the HUD's play button paused the clock. It keeps the time left.
    paused: bool,
    /// A replay of this slide holds the clock; closing the replay restarts it in full.
    replayed: bool,
    /// The last laser point. The clock stays held until LASER_RESUME after it.
    laser_at: Option<Instant>,
    /// Where the current pointer press began, in window points. None when there is no press or
    /// it began on the HUD.
    press: Option<[f32; 2]>,
    /// The current press has travelled CLICK_SLOP, so it draws a laser stroke rather than a click.
    lasering: bool,
    /// The last slide's time ran out with Loop off, so the presentation stopped there.
    ended: bool,
    /// Which presenter bar this presentation shows. H cycles it for this presentation only; the
    /// drawing's saved mode is only the one it starts with.
    pub controls: PresentControls,
    /// Whether speaker notes are showing in this presentation. Starts from the drawing's saved
    /// default; N or the HUD Notes button flips it for this presentation only (never saved).
    pub show_notes: bool,
    /// When the "Presenter bar hidden" hint last appeared while the bar is hidden. It fades like
    /// the HUD.
    hidden_hint_at: Option<Instant>,
    /// When this presentation began, the zero for its global flow clock.
    pub started: Instant,
    /// `(scene id, start, end)` presentation times for flow scene gating. `end` is infinite while
    /// that slide is the current one.
    pub flow_starts: Vec<(String, f32, f32)>,
    /// Active click-highlight mode for this presentation (starts from `meta.slides.click_highlight`).
    pub click_highlight: ClickHighlight,
    /// Ephemeral pulse and glow highlights currently active on this slide.
    pub highlights: Vec<PresentationHighlight>,
    /// Pre-sampled highlight entries matching `highlights`, borrowed by `FlowFrame`.
    pub highlight_samples: Vec<crate::render::PresentationHighlightSample>,
    /// Element id -> presentation seconds when last clicked (for `EffectTrigger::Click`).
    pub clicked_effects: HashMap<String, f32>,
    /// Connector id -> presentation seconds when last cascaded by clicking its source node.
    pub triggered_flows: HashMap<String, f32>,
    /// When the last click highlight or click effect fired; holds auto-advance like `laser_at`.
    pub highlight_at: Option<Instant>,
    /// Brief toast message shown in the HUD after cycling click mode with `C`.
    pub click_toast: Option<(String, Instant)>,
}

impl Presenting {
    /// Remove finished `Pulse` highlights and refresh `highlight_samples` at `now`.
    pub(super) fn sync_highlights(&mut self, now: Instant) {
        let pulse_secs = PULSE_DURATION.as_secs_f32();
        self.highlights.retain(|h| match h.style {
            HighlightStyle::Pulse => now.saturating_duration_since(h.started_at) < PULSE_DURATION,
            HighlightStyle::Glow => true,
        });
        self.highlight_samples.clear();
        self.highlight_samples.reserve(self.highlights.len());
        for h in &self.highlights {
            let elapsed = now.saturating_duration_since(h.started_at).as_secs_f32();
            match h.style {
                HighlightStyle::Pulse => {
                    let age = (elapsed / pulse_secs).clamp(0.0, 1.0);
                    if age < 1.0 {
                        self.highlight_samples.push(
                            crate::render::PresentationHighlightSample {
                                element_id: h.element_id.clone(),
                                kind: crate::render::PresentationHighlightKind::Pulse,
                                value: age,
                            },
                        );
                    }
                }
                HighlightStyle::Glow => {
                    self.highlight_samples.push(
                        crate::render::PresentationHighlightSample {
                            element_id: h.element_id.clone(),
                            kind: crate::render::PresentationHighlightKind::Glow,
                            value: elapsed.max(0.0),
                        },
                    );
                }
            }
        }
    }

    /// Clear all ephemeral highlights, click-triggered effects, and cascaded flows.
    pub(super) fn clear_ephemeral_highlights(&mut self) {
        self.highlights.clear();
        self.highlight_samples.clear();
        self.clicked_effects.clear();
        self.triggered_flows.clear();
    }
}

/// The id of the scene element presented as slide `index`, when slides are scenes (frames have
/// no scene id).
fn slide_scene_id(document: &Document, index: usize) -> Option<String> {
    let found = scenes::scenes(document);
    found.get(index).map(|s| s.id.clone())
}

/// What the presenter HUD shows of the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudClock {
    pub auto_advance: bool,
    pub paused: bool,
    pub looping: bool,
    pub ended: bool,
    /// The current slide's effective time, in seconds.
    pub seconds: f32,
    /// Whether the current slide sets its own time, rather than using the drawing's default.
    pub own_time: bool,
    /// How much of the current slide's time is left, from 0 to 1. None when no time is running.
    pub progress: Option<f32>,
    /// Whether this presentation is showing speaker notes (N flips it, unsaved).
    pub show_notes: bool,
    /// Whether the current slide has speaker notes to show.
    pub has_notes: bool,
}

/// What one tick of the clock did, and when the next one is due.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PresentTick {
    /// The slide changed, so the frame must be drawn again.
    pub changed: bool,
    /// How long until the clock next needs a tick, or None when nothing is timed.
    pub wake: Option<Duration>,
}

/// One step of the slide time stepper: 0.5 s steps up to 2 s, then 1 s steps, clamped to 0.5–120.
pub fn stepped_show_for(seconds: f32, up: bool) -> f32 {
    let step = match (up, seconds < 2.0) {
        (true, true) | (false, true) => 0.5,
        (true, false) => 1.0,
        (false, false) => {
            if seconds <= 2.0 {
                0.5
            } else {
                1.0
            }
        }
    };
    let next = if up { seconds + step } else { seconds - step };
    (next.clamp(0.5, 120.0) * 10.0).round() / 10.0
}

/// How visible something that fades after being shown is, `shown` after it appeared: full, then
/// fading over HUD_FADE at the end of HUD_SHOWN, then gone (None).
fn fade_after(shown: Duration) -> Option<f32> {
    if shown >= HUD_SHOWN {
        return None;
    }
    let alpha = if shown + HUD_FADE > HUD_SHOWN {
        (HUD_SHOWN - shown).as_secs_f32() / HUD_FADE.as_secs_f32()
    } else {
        1.0
    };
    if alpha <= 0.0 { None } else { Some(alpha) }
}

/// The camera at now for p showing slide in a window of size.
fn camera(p: &Presenting, slide: &Slide, size: [f32; 2], now: Instant) -> Viewport {
    let target = breathing(slide.rect);
    let rect = match p.moved_at {
        Some(started) => {
            let span = p.move_duration.as_secs_f32().max(1e-4);
            let t = now.saturating_duration_since(started).as_secs_f32() / span;
            if t >= 1.0 {
                target
            } else {
                glide(p.from_rect, target, t.clamp(0.0, 1.0))
            }
        }
        None => target,
    };
    present_fit(rect, size)
}

impl AppState {
    pub fn presenting(&self) -> bool {
        self.slideshow.is_some()
    }

    /// Starts a presentation from the first slide. Nothing to show leaves the editor as it was.
    pub fn start_presenting(&mut self, tx: &mut Tx) {
        self.start_presenting_at(0, tx);
    }

    /// Starts a presentation at slide (clamped to the slides there are), asking the window to go
    /// full screen. The drawing and its viewport are never changed, so leaving restores the view.
    pub fn start_presenting_at(&mut self, slide: usize, tx: &mut Tx) {
        if self.gesture.is_some() || self.modal != Modal::None || self.presenting() {
            return;
        }
        let found = slide_list(&self.store.document);
        if found.is_empty() {
            self.status = "Nothing to present yet".into();
            return;
        }
        let now = Instant::now();
        let index = slide.min(found.len() - 1);
        let target = &found[index];
        let controls = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .map(|s| s.controls)
            .unwrap_or_default();
        let show_notes = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.show_notes);
        let click_highlight = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .map_or(ClickHighlight::Pulse, |s| s.click_highlight);
        self.popover = None;
        self.context_menu = None;
        self.selected.clear();
        self.laser_trail.clear();
        tx.set_full_screen(true);
        let slides_meta = self.store.document.meta.slides.as_ref();
        let glide_duration = Duration::from_secs_f32(
            Transition::Glide.duration_secs(slides_meta.and_then(|s| s.transition_duration)),
        );
        let cut = target.transition == Transition::Cut || target.transition.is_deck_stage();
        let landed = if cut { now } else { now + glide_duration };
        let mut flow_starts = Vec::new();
        if let Some(id) = slide_scene_id(&self.store.document, index) {
            flow_starts.push((
                id,
                landed.saturating_duration_since(now).as_secs_f32(),
                f32::INFINITY,
            ));
        }
        self.stage_live.rest();
        self.presentation_stage_from_doc = None;
        self.slideshow = Some(Presenting {
            slide: index,
            from_rect: visible_rect(&self.store.document.viewport, self.canvas_size),
            from_slide: target.rect,
            moved_at: if cut { None } else { Some(now) },
            move_duration: glide_duration,
            stage_transition: None,
            hud_at: Some(now),
            was_full_screen: self.full_screen.get(),
            hud_pointer: None,
            hud_pointer_at: None,
            hud_rect: Cell::new(None),
            landed,
            wait_from: None,
            remaining: None,
            paused: false,
            replayed: false,
            laser_at: None,
            press: None,
            lasering: false,
            ended: false,
            controls,
            show_notes,
            hidden_hint_at: (controls == PresentControls::None).then_some(now),
            started: now,
            flow_starts,
            click_highlight,
            highlights: Vec::new(),
            highlight_samples: Vec::new(),
            clicked_effects: HashMap::new(),
            triggered_flows: HashMap::new(),
            highlight_at: None,
            click_toast: None,
        });
        self.presentation_intro_cache.clear();
        if self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|settings| settings.intro)
        {
            self.presentation_frame = Some(blank_like(&self.store.document));
        }
        let landed = self.slideshow.as_ref().unwrap().landed;
        self.begin_slide_intro(index, landed, now);
        self.sync_clock(now);
        self.status = "Presenting · Esc to stop".into();
    }

    /// Starts presenting from the selected scene when there is one, else from the first slide.
    pub fn start_presenting_from_selection(&mut self, tx: &mut Tx) {
        let index = self.selected.first().and_then(|id| {
            scenes::scenes(&self.store.document)
                .iter()
                .position(|s| &s.id == id)
        });
        self.start_presenting_at(index.unwrap_or(0), tx);
    }

    /// Leaves the presentation. The drawing's own viewport was never changed, so it is back as it
    /// was before the presentation began. Full screen is left only when the presentation entered it.
    pub fn stop_presenting(&mut self, tx: &mut Tx) {
        if let Some(p) = self.slideshow.take() {
            self.presentation_intro = None;
            self.presentation_intro_cache.clear();
            self.presentation_frame = None;
            self.presentation_stage_from_doc = None;
            self.stage_live.rest();
            if !p.was_full_screen {
                tx.set_full_screen(false);
            }
            self.status = "Presentation ended".into();
        }
    }

    /// Shows slide index (clamped to the slides there are). A Cut scene snaps; a Glide scene
    /// moves there smoothly.
    pub fn present_go(&mut self, index: usize) {
        self.present_go_at(index, Instant::now());
    }

    /// present_go at a given time. The slide's clock restarts when its transition lands.
    fn present_go_at(&mut self, index: usize, now: Instant) {
        self.move_to(index, now, false);
    }

    /// Moves to slide index at now. `force_cut` snaps even a glide scene (the loop back to the
    /// first slide does for glide; for `Slide`/`Fade` a loop wrap slides forward).
    fn move_to(&mut self, index: usize, now: Instant, force_cut: bool) {
        self.move_to_dir(index, now, force_cut, false);
    }

    fn move_to_dir(&mut self, index: usize, now: Instant, force_cut: bool, wrap_forward: bool) {
        let size = self.canvas_size;
        let found = slide_list(&self.store.document);
        let Some(current) = self.slideshow.clone() else {
            return;
        };
        if found.is_empty() {
            return;
        }
        let index = index.min(found.len() - 1);
        if index == current.slide {
            return;
        }
        let shown = &found[current.slide.min(found.len() - 1)];
        let target = &found[index];
        let from = camera(&current, shown, size, now);
        let slides_meta = self.store.document.meta.slides.as_ref();
        let intro_enabled = slides_meta.is_some_and(|settings| settings.intro);
        let base_dir = slides_meta.map_or(SlideDirection::Left, |s| s.transition_direction);
        let duration_override = slides_meta.and_then(|s| s.transition_duration);

        let is_cut = force_cut || target.transition == Transition::Cut;
        let is_stage = !is_cut && target.transition.is_deck_stage();
        let is_forward = wrap_forward || index > current.slide;
        let move_duration =
            Duration::from_secs_f32(target.transition.duration_secs(duration_override));

        if is_stage {
            // Retain the outgoing slide's current picture so it can slide/fade out cleanly,
            // while the incoming slide starts blank if intros are enabled.
            if intro_enabled {
                let outgoing = self
                    .presentation_frame
                    .take()
                    .unwrap_or_else(|| {
                        intro_document(&self.store.document, current.slide, shown.rect)
                    });
                self.presentation_stage_from_doc = Some(outgoing);
                self.presentation_frame = Some(blank_like(&self.store.document));
            } else {
                self.presentation_stage_from_doc = None;
                self.presentation_frame = None;
            }
        } else {
            self.presentation_stage_from_doc = None;
            if intro_enabled {
                // During a glide retain what the presenter was just seeing, never the destination's
                // finished elements. An active intro keeps its partial frame; a completed slide uses
                // its assigned finished content.
                if self.presentation_frame.is_none() {
                    self.presentation_frame = Some(intro_document(
                        &self.store.document,
                        current.slide,
                        shown.rect,
                    ));
                }
            } else {
                self.presentation_frame = None;
            }
        }

        self.laser_trail.clear();
        let landed = if is_cut { now } else { now + move_duration };
        let stage_transition = if is_stage {
            let direction = if is_forward {
                base_dir
            } else {
                base_dir.opposite()
            };
            let (from_off, to_off, from_op, to_op) =
                stage_transform(target.transition, direction, size, 0.0);
            self.stage_live.apply(from_off, to_off, from_op, to_op);
            Some(StageTransition {
                kind: target.transition,
                from_slide: current.slide,
                from_rect: shown.rect,
                direction,
                duration: move_duration,
                started: now,
            })
        } else {
            self.stage_live.rest();
            None
        };
        let now_elapsed = now.saturating_duration_since(current.started).as_secs_f32();
        let mut flow_starts = current.flow_starts.clone();
        for entry in flow_starts.iter_mut().rev() {
            if entry.2.is_infinite() {
                entry.2 = now_elapsed.max(entry.1);
                break;
            }
        }
        if let Some(id) = slide_scene_id(&self.store.document, index) {
            flow_starts.push((
                id,
                landed
                    .saturating_duration_since(current.started)
                    .as_secs_f32(),
                f32::INFINITY,
            ));
        }
        self.slideshow = Some(Presenting {
            slide: index,
            from_rect: visible_rect(&from, size),
            from_slide: shown.rect,
            moved_at: if is_cut || is_stage { None } else { Some(now) },
            move_duration,
            stage_transition,
            hud_at: Some(now),
            was_full_screen: current.was_full_screen,
            hud_pointer: current.hud_pointer,
            hud_pointer_at: current.hud_pointer_at,
            hud_rect: Cell::new(None),
            landed,
            wait_from: None,
            remaining: None,
            paused: current.paused,
            replayed: current.replayed,
            laser_at: current.laser_at,
            press: current.press,
            lasering: current.lasering,
            ended: false,
            controls: current.controls,
            show_notes: current.show_notes,
            hidden_hint_at: current.hidden_hint_at,
            started: current.started,
            flow_starts,
            click_highlight: current.click_highlight,
            highlights: Vec::new(),
            highlight_samples: Vec::new(),
            clicked_effects: HashMap::new(),
            triggered_flows: HashMap::new(),
            highlight_at: None,
            click_toast: current.click_toast,
        });
        let landed = self.slideshow.as_ref().unwrap().landed;
        self.begin_slide_intro(index, landed, now);
        self.sync_clock(now);
    }

    /// H: cycles the presenter bar Full, Pages, Hidden for this presentation only. It changes no
    /// drawing setting and makes no undo step.
    pub fn cycle_present_controls(&mut self) {
        self.cycle_present_controls_at(Instant::now());
    }

    fn cycle_present_controls_at(&mut self, now: Instant) {
        let Some(p) = self.slideshow.as_mut() else {
            return;
        };
        p.controls = p.controls.cycled();
        // Showing the bar again (or the hint that it is hidden) wakes the HUD at once.
        p.hud_at = Some(now);
        p.hidden_hint_at = (p.controls == PresentControls::None).then_some(now);
    }

    /// N and the HUD Notes button: show or hide speaker notes for this presentation only.
    /// Notes are private by default, so this is the deliberate act that reveals them; it makes
    /// no undo step and saves nothing. Wakes the HUD so the button can be seen to change.
    pub fn toggle_present_notes(&mut self) {
        let now = Instant::now();
        if let Some(p) = self.slideshow.as_mut() {
            p.show_notes = !p.show_notes;
            p.hud_at = Some(now);
        }
    }

    /// The current slide's speaker notes, when it has any. Shown only while the presenter has
    /// deliberately turned notes on for this presentation (or saved that as the default).
    pub fn current_slide_notes(&self) -> Option<String> {
        let p = self.slideshow.as_ref()?;
        slide_list(&self.store.document)
            .get(p.slide)
            .and_then(|s| s.notes.clone())
            .filter(|n| !n.trim().is_empty())
    }

    /// Whether speaker notes are showing in the running presentation.
    pub fn presenting_notes_shown(&self) -> bool {
        self.slideshow.as_ref().is_some_and(|p| p.show_notes)
    }

    /// Presentation settings: the saved default for showing speaker notes while presenting.
    /// One undo step, like the other slide settings. The running presentation keeps its own
    /// choice until it is restarted.
    pub fn toggle_show_notes(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let on = !self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.show_notes);
        self.edit_slides(|s| s.show_notes = on);
    }

    /// Whether a presentation starts by showing speaker notes (the saved default).
    #[cfg(test)]
    pub fn saved_show_notes(&self) -> bool {
        self.store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.show_notes)
    }

    /// Whether a presentation is running with its presenter bar hidden.
    pub fn presenting_hidden(&self) -> bool {
        self.slideshow
            .as_ref()
            .is_some_and(|p| p.controls == PresentControls::None)
    }

    pub fn present_next(&mut self) {
        if let Some(p) = &self.slideshow {
            let next = p.slide + 1;
            self.present_go(next);
        }
    }

    pub fn present_previous(&mut self) {
        if let Some(p) = &self.slideshow {
            let previous = p.slide.saturating_sub(1);
            self.present_go(previous);
        }
    }

    /// How long the current slide stays on screen: its own time, else the drawing's default.
    fn slide_wait(&self, index: usize) -> Duration {
        let doc = &self.store.document;
        let own = slide_list(doc).get(index).and_then(|s| s.show_for);
        Duration::from_secs_f32(scenes::slide_seconds(own, None, scenes::slide_default(doc)))
    }

    /// Whether the clock should be running at now: auto-advance is on, nobody paused it, no replay
    /// or laser is holding it, and the show has not already run out past its last slide. The last
    /// slide's own time does run; it is when that time ends that the show stops (see advance_at).
    fn clock_wanted(&self, now: Instant) -> bool {
        let Some(p) = self.slideshow.as_ref() else {
            return false;
        };
        let slides = self.store.document.meta.slides.clone().unwrap_or_default();
        if !slides.auto_advance
            || p.paused
            || self.modal == Modal::Replay
            || self.presentation_intro.is_some()
        {
            return false;
        }
        if p.laser_at.is_some_and(|at| now < at + LASER_RESUME) {
            return false;
        }
        if p.highlight_at.is_some_and(|at| now < at + HIGHLIGHT_RESUME) {
            return false;
        }
        !(p.ended && !slides.looping)
    }

    /// Starts, stops or resumes the clock to match what the presentation wants at now. Stopping
    /// keeps the time left, so resuming carries on from it.
    fn sync_clock(&mut self, now: Instant) {
        // Turning Loop on after the show ended lets it run again.
        let looping = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.looping);
        if let Some(p) = self.slideshow.as_mut()
            && looping
        {
            p.ended = false;
        }
        let wanted = self.clock_wanted(now);
        let index = self.slideshow.as_ref().map_or(0, |p| p.slide);
        let budget = self.slide_wait(index);
        let Some(p) = self.slideshow.as_mut() else {
            return;
        };
        match (wanted, p.wait_from) {
            // A glide that is still landing starts its wait when it lands.
            (true, None) => p.wait_from = Some(now.max(p.landed)),
            (false, Some(started)) => {
                let spent = now.saturating_duration_since(started);
                let left = p.remaining.unwrap_or(budget).saturating_sub(spent);
                p.remaining = Some(left);
                p.wait_from = None;
            }
            _ => {}
        }
    }

    /// The instant the current slide's time runs out, while the clock is running.
    fn deadline(&self) -> Option<Instant> {
        let p = self.slideshow.as_ref()?;
        let start = p.wait_from?;
        let budget = p.remaining.unwrap_or_else(|| self.slide_wait(p.slide));
        Some(start + budget)
    }

    /// Moves on when the slide's time has run out: the next slide, the first slide again with a
    /// cut when Loop is on, or a stop on the last slide that shows "End".
    fn advance_at(&mut self, now: Instant) {
        let Some(index) = self.slideshow.as_ref().map(|p| p.slide) else {
            return;
        };
        let count = slide_list(&self.store.document).len();
        let looping = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.looping);
        if index + 1 < count {
            self.move_to(index + 1, now, false);
        } else if looping && index == 0 {
            // One slide with Loop on: it starts again in place.
            if let Some(p) = self.slideshow.as_mut() {
                p.remaining = None;
                p.wait_from = None;
            }
            self.begin_slide_intro(0, now, now);
            self.sync_clock(now);
        } else if looping {
            let wrap_as_stage = slide_list(&self.store.document)
                .first()
                .is_some_and(|s| s.transition.is_deck_stage());
            self.move_to_dir(0, now, !wrap_as_stage, wrap_as_stage);
        } else if let Some(p) = self.slideshow.as_mut() {
            p.wait_from = None;
            p.remaining = None;
            p.ended = true;
            p.hud_at = Some(now);
        }
    }

    /// The clock's work at now, called once a frame. It restarts after a replay, moves on when a
    /// slide's time is up, and says when it next needs a frame. It never asks for a frame while
    /// it only waits, so an idle slide costs nothing.
    pub(super) fn tick_presentation(&mut self, now: Instant) -> PresentTick {
        let mut out = PresentTick {
            changed: false,
            wake: None,
        };
        let Some(p) = self.slideshow.as_mut() else {
            return out;
        };
        let had_highlights = !p.highlights.is_empty();
        p.sync_highlights(now);
        if had_highlights && p.highlights.is_empty() {
            out.changed = true;
        }
        if let Some((_, toast_at)) = &p.click_toast
            && now.saturating_duration_since(*toast_at) >= CLICK_TOAST_DURATION
        {
            p.click_toast = None;
            out.changed = true;
        }
        if p.replayed && self.modal != Modal::Replay {
            // The replay closed: the slide's time starts again in full.
            p.replayed = false;
            p.remaining = None;
            p.wait_from = None;
        }
        if let Some(st) = p.stage_transition.clone() {
            if st.done(now) {
                p.stage_transition = None;
                self.presentation_stage_from_doc = None;
                self.stage_live.rest();
                out.changed = true;
            } else {
                let (from_off, to_off, from_op, to_op) = stage_transform(
                    st.kind,
                    st.direction,
                    self.canvas_size,
                    st.progress(now),
                );
                self.stage_live.apply(from_off, to_off, from_op, to_op);
                out.changed = true;
                out.wake = Some(Duration::from_millis(16));
            }
        }
        if let Some(active) = self.presentation_intro.as_ref() {
            let elapsed = now.saturating_duration_since(active.started);
            if now < active.started {
                out.wake = Some(active.started - now);
            } else if self
                .presentation_intro_cache
                .get(&active.slide)
                .is_none_or(|intro| elapsed >= intro.duration)
            {
                self.presentation_intro = None;
                self.presentation_frame = None;
                out.changed = true;
            } else if let Some(intro) = self.presentation_intro_cache.get(&active.slide) {
                self.presentation_frame = Some(intro.plan.moment(
                    &intro.source,
                    elapsed.as_secs_f32(),
                    intro.show_tip,
                ));
                out.wake = Some(Duration::from_millis(33));
                out.changed = true;
            }
        }
        // An empty slide has no intro plan. Keep the prior frame only until its camera lands,
        // then return to the ordinary full-document presentation.
        if self.presentation_intro.is_none()
            && self.presentation_frame.is_some()
            && self.slideshow.as_ref().is_some_and(|p| now >= p.landed)
        {
            self.presentation_frame = None;
            out.changed = true;
        }
        self.sync_clock(now);
        if self.deadline().is_some_and(|d| now >= d) {
            self.advance_at(now);
            out.changed = true;
        }
        if let Some(deadline) = self.deadline() {
            out.wake = Some(deadline.saturating_duration_since(now));
        }
        // A laser hold ends LASER_RESUME after its last point; wake then to resume the clock.
        if let Some(at) = self.slideshow.as_ref().and_then(|p| p.laser_at) {
            let until = at + LASER_RESUME;
            if now < until {
                let wait = until - now;
                out.wake = Some(out.wake.map_or(wait, |w| w.min(wait)));
            }
        }
        // A click highlight hold ends HIGHLIGHT_RESUME after its last click; wake then to resume.
        if let Some(at) = self.slideshow.as_ref().and_then(|p| p.highlight_at) {
            let until = at + HIGHLIGHT_RESUME;
            if now < until {
                let wait = until - now;
                out.wake = Some(out.wake.map_or(wait, |w| w.min(wait)));
            }
        }
        if self.has_active_highlights(now) {
            let frame = Duration::from_millis(33);
            out.wake = Some(out.wake.map_or(frame, |w| w.min(frame)));
            out.changed = true;
        }
        let (flow_running, flow_wait) = self.presentation_flow_status(now);
        if flow_running {
            let frame = Duration::from_millis(33);
            out.wake = Some(out.wake.map_or(frame, |w| w.min(frame)));
            out.changed = true;
        }
        if let Some(wait) = flow_wait {
            out.wake = Some(out.wake.map_or(wait, |w| w.min(wait)));
        }
        out
    }

    fn begin_slide_intro(&mut self, index: usize, started: Instant, now: Instant) {
        self.presentation_intro = None;
        let settings = self.store.document.meta.slides.clone().unwrap_or_default();
        if !settings.intro {
            return;
        }
        if !self.presentation_intro_cache.contains_key(&index) {
            let Some(intro) = Self::build_slide_intro_plan(
                &self.store.document,
                index,
                &settings,
                self.mine_hand.as_ref(),
                self.dark.get(),
            ) else {
                if now >= started {
                    self.presentation_frame = None;
                }
                return;
            };
            self.presentation_intro_cache.insert(index, intro);
        }
        let Some(intro) = self.presentation_intro_cache.get(&index) else {
            return;
        };
        if now >= started {
            self.presentation_frame = Some(intro.plan.moment(&intro.source, 0.0, intro.show_tip));
        }
        self.presentation_intro = Some(PresentationIntro {
            slide: index,
            started,
        });
    }

    pub(super) fn build_slide_intro_plan(
        document: &Document,
        index: usize,
        settings: &SlideSettings,
        mine: Option<&crate::ink::HandProfile>,
        dark: bool,
    ) -> Option<PresentationIntroPlan> {
        let slide = slide_list(document).get(index)?.clone();
        let source = intro_document(document, index, slide.rect);
        if source.elements.is_empty() {
            return None;
        }
        let speed = if settings.intro_speed.is_finite() {
            settings.intro_speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let base = if settings.intro_duration.is_finite() {
            settings.intro_duration.clamp(0.5, 12.0)
        } else {
            3.0
        };
        let target = (base / speed).clamp(0.35, 12.0);
        let plan =
            ReplayPlan::only_themed_pace(&source, ReplayPace::Duration(target), mine, None, dark);
        let (seconds, _) = plan.schedule()?;
        (seconds.is_finite() && seconds > 0.0).then(|| PresentationIntroPlan {
            source,
            plan,
            duration: Duration::from_secs_f32(seconds),
            show_tip: settings.intro_pencil,
        })
    }

    /// Changes the drawing's slide settings as one undo step, and re-syncs a running presentation.
    /// Returns whether the change was committed.
    fn edit_slides(&mut self, change: impl FnOnce(&mut SlideSettings)) -> bool {
        self.edit_document(|doc| change(doc.meta.slides.get_or_insert_with(Default::default)))
    }

    /// Changes the drawing as one undo step, and re-syncs a running presentation.
    fn edit_document(&mut self, change: impl FnOnce(&mut Document)) -> bool {
        let mut next = self.store.document.clone();
        change(&mut next);
        let committed = self.commit(next);
        if self.presenting() {
            self.sync_clock(Instant::now());
        }
        committed
    }

    /// The id of the current slide's scene when that scene sets its own time, else None.
    fn own_time_scene(&self, index: usize) -> Option<String> {
        scenes::scenes(&self.store.document)
            .get(index)
            .filter(|s| !s.from_frame && s.show_for.is_some())
            .map(|s| s.id.clone())
    }

    /// File > Present > Auto-advance: turns the drawing's auto-advance setting on or off.
    pub fn toggle_auto_advance(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let on = !self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.auto_advance);
        self.edit_slides(|s| s.auto_advance = on);
    }

    /// Saves the presenter bar a presentation starts with. Refused while a gesture or a dialog is
    /// open, like the other presenter settings. One undo step.
    pub fn set_present_controls(&mut self, controls: PresentControls) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.edit_slides(|s| s.controls = controls);
    }

    /// Saves what clicking a content element does during a presentation. One undo step.
    pub fn set_click_highlight(&mut self, mode: ClickHighlight) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if self.edit_slides(|s| s.click_highlight = mode)
            && let Some(p) = self.slideshow.as_mut()
        {
            p.click_highlight = mode;
        }
    }

    /// Cycles the click-highlight mode for this presentation only (unsaved, no undo step).
    pub fn cycle_click_highlight(&mut self) {
        self.cycle_click_highlight_at(Instant::now());
    }

    fn cycle_click_highlight_at(&mut self, now: Instant) {
        let Some(p) = self.slideshow.as_mut() else {
            return;
        };
        let next = next_click_highlight(p.click_highlight);
        p.click_highlight = next;
        p.hud_at = Some(now);
        p.click_toast = Some((click_highlight_button_label(next).to_owned(), now));
    }

    /// Clears all ephemeral presentation highlights and click-triggered effects (`Shift+C`).
    pub fn clear_click_highlights(&mut self) {
        if let Some(p) = self.slideshow.as_mut() {
            p.clear_ephemeral_highlights();
        }
    }

    /// Active click-mode toast text if still within its display window.
    pub fn click_toast(&self, now: Instant) -> Option<&str> {
        let p = self.slideshow.as_ref()?;
        let (label, at) = p.click_toast.as_ref()?;
        (now.saturating_duration_since(*at) < CLICK_TOAST_DURATION).then_some(label.as_str())
    }

    /// The active click-highlight mode for the running presentation, or the saved default.
    pub fn current_click_highlight(&self) -> ClickHighlight {
        self.slideshow.as_ref().map_or_else(
            || {
                self.store
                    .document
                    .meta
                    .slides
                    .as_ref()
                    .map_or(ClickHighlight::Pulse, |s| s.click_highlight)
            },
            |p| p.click_highlight,
        )
    }

    /// The topmost content element at world coordinates `world`, excluding hidden elements and
    /// `"scene"` / `"frame"` metadata containers.
    pub fn present_element_at(&self, world: [f32; 2]) -> Option<&Element> {
        let id = crate::geometry::hit_where(&self.store.document, world[0], world[1], |e| {
            !e.hidden && !matches!(e.kind.as_str(), "scene" | "frame")
        })?;
        self.store.document.elements.iter().find(|e| e.id == id)
    }

    /// Record a one-shot pulse cascade for every outgoing flowing connector bound to `element_id`.
    fn cascade_outgoing_flows(&mut self, element_id: &str, now: Instant) {
        let Some(p) = self.slideshow.as_ref() else {
            return;
        };
        let t = now.saturating_duration_since(p.started).as_secs_f32();
        let outgoing: Vec<String> = self
            .store
            .document
            .elements
            .iter()
            .filter(|e| {
                !e.hidden
                    && geometry::is_connector(e)
                    && e.style.flow.is_some()
                    && e.bindings.as_ref().and_then(|b| b.start_id.as_deref()) == Some(element_id)
            })
            .map(|e| e.id.clone())
            .collect();
        if let Some(p) = self.slideshow.as_mut() {
            for cid in outgoing {
                p.triggered_flows.insert(cid, t);
            }
        }
    }

    /// Whether any ephemeral click highlight, click-triggered effect, or cascaded flow is active.
    fn has_active_highlights(&self, now: Instant) -> bool {
        let Some(p) = self.slideshow.as_ref() else {
            return false;
        };
        if p.highlights.iter().any(|h| match h.style {
            HighlightStyle::Pulse => now.saturating_duration_since(h.started_at) < PULSE_DURATION,
            HighlightStyle::Glow => true,
        }) {
            return true;
        }
        if !p.clicked_effects.is_empty() {
            return true;
        }
        if !p.triggered_flows.is_empty() {
            let t = now.saturating_duration_since(p.started).as_secs_f32();
            let index = geometry::Index::new(&self.store.document);
            for (cid, &start_t) in &p.triggered_flows {
                let elapsed = t - start_t;
                if elapsed < 0.0 {
                    continue;
                }
                if let Some(e) = index.get(cid)
                    && let Some(flow) = e.style.flow.as_ref()
                {
                    let path = crate::render::connector_flow_path(&index, e);
                    let speed = if flow.speed.is_finite() && flow.speed > 0.0 {
                        flow.speed
                    } else {
                        120.0
                    };
                    if elapsed <= path.length / speed + 0.4 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Sets the deck-wide transition style and applies it to every scene in one undo step.
    pub fn set_deck_transition(&mut self, transition: Transition) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.edit_document(|doc| {
            doc.meta
                .slides
                .get_or_insert_with(Default::default)
                .transition = Some(transition);
            for e in &mut doc.elements {
                if e.kind == "scene" {
                    e.scene
                        .get_or_insert_with(Default::default)
                        .transition = transition;
                }
            }
        });
    }

    /// Sets the forward direction for `Slide` transitions, independent of canvas layout.
    pub fn set_slide_transition_direction(&mut self, direction: SlideDirection) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        self.edit_slides(|s| s.transition_direction = direction);
    }

    /// Sets the transition duration in seconds (clamped to `0.15..=1.5`). One undo step.
    pub fn set_slide_transition_duration(&mut self, secs: f32) {
        if self.gesture.is_some() || self.modal != Modal::None || !secs.is_finite() {
            return;
        }
        let clamped = secs.clamp(MIN_TRANSITION_SECS, MAX_TRANSITION_SECS);
        let rounded = (clamped * 20.0).round() / 20.0;
        self.edit_slides(|s| s.transition_duration = Some(rounded));
    }

    /// Toggle automatic slide introductions.
    pub fn toggle_slide_intro(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let on = !self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.intro);
        self.edit_slides(|s| s.intro = on);
    }

    /// Cycle bounded intro durations: 1.5, 3 and 6 seconds.
    pub fn cycle_slide_intro_duration(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let current = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .map_or(3.0, |s| s.intro_duration);
        let next = if current < 2.0 {
            3.0
        } else if current < 4.0 {
            6.0
        } else {
            1.5
        };
        self.edit_slides(|s| s.intro_duration = next);
    }

    /// Cycle bounded intro pace presets; duration is the base target divided by this multiplier.
    pub fn cycle_slide_intro_speed(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let current = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .map_or(1.0, |s| s.intro_speed);
        let next = if current < 0.75 {
            1.0
        } else if current < 1.5 {
            2.0
        } else {
            0.5
        };
        self.edit_slides(|s| s.intro_speed = next);
    }

    /// Toggle the visible intro pencil.
    pub fn toggle_slide_intro_pencil(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let on = !self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_none_or(|s| s.intro_pencil);
        self.edit_slides(|s| s.intro_pencil = on);
    }

    /// The presenter HUD's Loop toggle: whether the show starts again after its last slide.
    pub fn toggle_loop(&mut self) {
        self.edit_slides(|s| s.looping = !s.looping);
    }

    /// The presenter HUD's − and +, one step from the current slide's time. A slide that sets its
    /// own time changes that; otherwise the drawing's default changes, and so does every slide
    /// that uses it. One undo step either way.
    pub fn step_slide_time(&mut self, up: bool) {
        let index = self.slideshow.as_ref().map_or(0, |p| p.slide);
        let next = stepped_show_for(self.slide_wait(index).as_secs_f32(), up);
        match self.own_time_scene(index) {
            Some(id) => {
                self.edit_document(|doc| {
                    if let Some(scene) = doc
                        .elements
                        .iter_mut()
                        .find(|e| e.id == id)
                        .and_then(|e| e.scene.as_mut())
                    {
                        scene.show_for = Some(next);
                    }
                });
            }
            None => {
                self.edit_slides(|s| s.show_for = Some(next));
            }
        }
    }

    /// P and the HUD's play button. With auto-advance off, it turns auto-advance on and plays;
    /// otherwise it pauses or resumes the clock, keeping the time left.
    pub fn toggle_pause(&mut self) {
        self.pause_at(Instant::now());
    }

    fn pause_at(&mut self, now: Instant) {
        if !self.presenting() {
            return;
        }
        let auto = self
            .store
            .document
            .meta
            .slides
            .as_ref()
            .is_some_and(|s| s.auto_advance);
        if auto {
            if let Some(p) = self.slideshow.as_mut() {
                p.paused = !p.paused;
            }
            self.sync_clock(now);
        } else {
            if let Some(p) = self.slideshow.as_mut() {
                p.paused = false;
            }
            self.edit_slides(|s| s.auto_advance = true);
        }
    }

    /// Records a laser point at now, which holds the clock until LASER_RESUME after it.
    fn laser_point(&mut self, now: Instant) {
        if let Some(p) = self.slideshow.as_mut() {
            p.laser_at = Some(now);
        }
        self.sync_clock(now);
    }

    /// What the presenter HUD shows of the clock at now.
    pub fn hud_clock(&self, now: Instant) -> Option<HudClock> {
        let p = self.slideshow.as_ref()?;
        let slides = self.store.document.meta.slides.clone().unwrap_or_default();
        let budget = self.slide_wait(p.slide).as_secs_f32();
        let left = match self.deadline() {
            Some(deadline) => Some(deadline.saturating_duration_since(now)),
            None => p.remaining,
        };
        let progress = if slides.auto_advance {
            left.map(|l| (l.as_secs_f32() / budget).clamp(0.0, 1.0))
        } else {
            None
        };
        Some(HudClock {
            auto_advance: slides.auto_advance,
            paused: p.paused,
            looping: slides.looping,
            ended: p.ended && !slides.looping,
            seconds: budget,
            own_time: self.own_time_scene(p.slide).is_some(),
            progress,
            show_notes: p.show_notes,
            has_notes: self.current_slide_notes().is_some(),
        })
    }

    /// The viewport the canvas uses while presenting, or None when not presenting.
    pub(super) fn presented_viewport(&self, size: [f32; 2], now: Instant) -> Option<Viewport> {
        let p = self.slideshow.as_ref()?;
        let found = slide_list(&self.store.document);
        let slide = found.get(p.slide.min(found.len().checked_sub(1)?))?;
        Some(camera(p, slide, size, now))
    }

    /// Whether the active slide uses a canvas-independent deck stage (`Slide` or `Fade`).
    pub fn presenting_deck_stage(&self) -> bool {
        let Some(p) = self.slideshow.as_ref() else {
            return false;
        };
        if p.stage_transition.is_some() {
            return true;
        }
        if p.moved_at.is_some() {
            return false;
        }
        let found = slide_list(&self.store.document);
        found
            .get(p.slide.min(found.len().saturating_sub(1)))
            .is_some_and(|s| s.transition.is_deck_stage())
    }

    /// The active scene's rectangle in screen points, for the dimming matte around it. None when
    /// presenting a whole drawing that has no scenes or frames, where everything is the slide, or
    /// when a deck-stage `Slide`/`Fade` transition paints each slide's own clipped border.
    pub fn presented_focus_rect(&self, size: [f32; 2], now: Instant) -> Option<[f32; 4]> {
        let p = self.slideshow.as_ref()?;
        if !has_scenes(&self.store.document) {
            return None;
        }
        if p.stage_transition.is_some() || self.presenting_deck_stage() {
            return None;
        }
        let found = slide_list(&self.store.document);
        let slide = found.get(p.slide.min(found.len().checked_sub(1)?))?;
        let rect = match p.moved_at {
            Some(started) => {
                let span = p.move_duration.as_secs_f32().max(1e-4);
                let t = now.saturating_duration_since(started).as_secs_f32() / span;
                if t >= 1.0 {
                    slide.rect
                } else {
                    lerp_rect(p.from_slide, slide.rect, ease(t.max(0.0)))
                }
            }
            None => slide.rect,
        };
        let v = self.presented_viewport(size, now)?;
        Some([
            rect[0] * v.zoom + v.pan_x,
            rect[1] * v.zoom + v.pan_y,
            rect[2] * v.zoom + v.pan_x,
            rect[3] * v.zoom + v.pan_y,
        ])
    }

    /// How visible the presenter HUD is at now, from 0 (gone) to 1 (shown). None when not
    /// presenting or fully faded.
    pub fn hud_alpha(&self, now: Instant) -> Option<f32> {
        let p = self.slideshow.as_ref()?;
        // A hidden presenter bar draws nothing, not even after the end of the show.
        if p.controls == PresentControls::None {
            return None;
        }
        // The end of the show stays on screen until the person leaves it or moves on.
        if p.ended {
            return Some(1.0);
        }
        let shown = p
            .hud_at
            .map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        fade_after(shown)
    }

    /// How visible the "Presenter bar hidden" hint is at now, from 0 to 1, on the HUD's timing.
    /// None unless the bar is hidden and the hint is still fading.
    pub fn hidden_hint_alpha(&self, now: Instant) -> Option<f32> {
        let p = self.slideshow.as_ref()?;
        if p.controls != PresentControls::None {
            return None;
        }
        let at = p.hidden_hint_at?;
        fade_after(now.saturating_duration_since(at))
    }

    /// The slide shown, how many there are, and the slide's label, for the HUD's counter.
    pub fn slide_position(&self) -> Option<(usize, usize, Option<String>)> {
        let p = self.slideshow.as_ref()?;
        let found = slide_list(&self.store.document);
        let slide = found.get(p.slide.min(found.len().checked_sub(1)?))?;
        Some((p.slide, found.len(), slide.label.clone()))
    }

    /// Wakes the HUD when the pointer moves while presenting, ignoring tiny movements and
    /// movements sooner than HUD_POINTER_GAP so it does not request a frame for every pixel.
    pub fn present_pointer_move(&mut self, x: f32, y: f32) {
        self.note_flow_activity();
        let Some(p) = self.slideshow.as_mut() else {
            return;
        };
        // A hidden presenter bar has nothing for the pointer to wake.
        if p.controls == PresentControls::None {
            return;
        }
        let now = Instant::now();
        let moved = p
            .hud_pointer
            .is_none_or(|q| (q[0] - x).hypot(q[1] - y) > HUD_POINTER_SLOP);
        let waited = p
            .hud_pointer_at
            .is_none_or(|at| now.saturating_duration_since(at) > HUD_POINTER_GAP);
        if moved || waited {
            p.hud_at = Some(now);
            p.hud_pointer = Some([x, y]);
            p.hud_pointer_at = Some(now);
        }
    }

    /// The flow clock for the current presentation, or `None` outside one or behind a dialog.
    /// With "Animate connector flow" off the clock is frozen on the current slide's running
    /// flows, so particles stay drawn and still instead of moving.
    pub(super) fn presentation_flow_frame(
        &self,
        now: Instant,
    ) -> Option<crate::render::FlowFrame<'_>> {
        if self.modal != Modal::None {
            return None;
        }
        let presenting = self.slideshow.as_ref()?;
        let seconds = if self.settings.animate_flow {
            now.saturating_duration_since(presenting.started)
                .as_secs_f32()
        } else {
            self.presentation_frozen_flow_seconds(presenting)
        };
        Some(crate::render::FlowFrame {
            seconds,
            clock: crate::flow::FlowClock::Scenes {
                starts: &presenting.flow_starts,
            },
            highlights: &presenting.highlight_samples,
            effect_clock: Some(crate::effects::EffectClock::Scenes {
                starts: &presenting.flow_starts,
                clicked_at: &presenting.clicked_effects,
            }),
            triggered_flows: Some(&presenting.triggered_flows),
        })
    }

    /// A fixed presentation time, just past every flow delay on the current slide, used when
    /// connector flow animation is off: scene gating and delays still apply, but nothing moves.
    fn presentation_frozen_flow_seconds(&self, presenting: &Presenting) -> f32 {
        let base = presenting
            .flow_starts
            .iter()
            .rev()
            .find(|(_, _, end)| end.is_infinite())
            .map_or(0.0, |(_, start, _)| *start);
        let mut max_delay = 0.0_f32;
        for element in &self.store.document.elements {
            if element.hidden || !geometry::is_connector(element) {
                continue;
            }
            if let Some(flow) = element.style.flow.as_ref()
                && flow.delay.is_finite()
            {
                max_delay = max_delay.max(flow.delay.clamp(0.0, 60.0));
            }
        }
        base + max_delay + 0.5
    }

    /// Whether the current slide has a flow running at now, and how long until a delayed flow on
    /// this slide begins (when it has not started yet). With animation off the flow is frozen, so
    /// the presentation never wakes for it.
    fn presentation_flow_status(&self, now: Instant) -> (bool, Option<Duration>) {
        if !self.settings.animate_flow || self.modal != Modal::None {
            return (false, None);
        }
        let Some(presenting) = &self.slideshow else {
            return (false, None);
        };
        if presenting.paused
            || presenting.ended
            || !self.flow.window_focused
            || now.saturating_duration_since(self.flow.last_activity) >= super::FLOW_IDLE
        {
            return (false, None);
        }
        let seconds = now
            .saturating_duration_since(presenting.started)
            .as_secs_f32();
        let starts = &presenting.flow_starts;
        let clock = crate::flow::FlowClock::Scenes { starts };
        let mut running = false;
        let mut wait: Option<Duration> = None;
        for element in &self.store.document.elements {
            if element.hidden || !geometry::is_connector(element) {
                continue;
            }
            let Some(flow) = element.style.flow.as_ref() else {
                continue;
            };
            if crate::flow::flow_time(flow, &clock, seconds).is_some() {
                running = true;
                continue;
            }
            let start = if flow.scenes.is_empty() {
                Some(flow.delay)
            } else {
                starts
                    .iter()
                    .rev()
                    .find(|(id, _, end)| {
                        end.is_infinite() && flow.scenes.iter().any(|scene| scene == id)
                    })
                    .map(|(_, start, _)| *start + flow.delay)
            };
            if let Some(start) = start
                && start > seconds
            {
                let until = Duration::from_secs_f32(start - seconds);
                wait = Some(wait.map_or(until, |current| current.min(until)));
            }
        }
        (running, wait)
    }

    /// Whether a presentation needs another frame: the camera is moving, the HUD is showing, or
    /// the current slide is animating connector flow.
    pub(super) fn presentation_busy(&self, now: Instant) -> bool {
        let Some(p) = &self.slideshow else {
            return false;
        };
        let moving = p
            .moved_at
            .is_some_and(|at| now.saturating_duration_since(at) < p.move_duration)
            || p.stage_transition.as_ref().is_some_and(|st| !st.done(now));
        // A sticky end is drawn once and then waits for input, so it does not keep frames coming.
        let sticky_end = self.slideshow.as_ref().is_some_and(|p| p.ended);
        moving
            || (!sticky_end && self.hud_alpha(now).is_some())
            || self.hidden_hint_alpha(now).is_some()
            || self.presentation_flow_status(now).0
            || self.has_active_highlights(now)
    }

    /// Keys while presenting: they navigate, replay or pause. Other keys, Q included, do nothing,
    /// and the editor's tool is never changed by a presentation.
    pub(super) fn present_key(&mut self, ev: &KeyEvent) -> bool {
        self.note_flow_activity();
        match &ev.key {
            Key::Right | Key::Down | Key::PageDown | Key::Enter => self.present_next(),
            Key::Left | Key::Up | Key::PageUp | Key::Backspace => self.present_previous(),
            Key::Home => self.present_go(0),
            Key::End => {
                let last = slide_list(&self.store.document).len().saturating_sub(1);
                self.present_go(last);
            }
            Key::Text(c) if c == " " => self.present_next(),
            Key::Text(c) if c == "r" => self.replay_slide(),
            Key::Text(c) if c == "p" || c == "P" => self.toggle_pause(),
            Key::Text(c) if c == "h" || c == "H" => self.cycle_present_controls(),
            Key::Text(c) if c == "n" || c == "N" => self.toggle_present_notes(),
            Key::Text(c) if (c == "c" || c == "C") && ev.mods.shift => {
                self.clear_click_highlights();
            }
            Key::Text(c) if c == "c" || c == "C" => self.cycle_click_highlight(),
            Key::Text(c) if c.len() == 1 && c.as_bytes()[0].is_ascii_digit() => {
                let n = c.parse::<usize>().unwrap_or(1);
                if (1..=9).contains(&n) {
                    self.present_go(n - 1);
                }
            }
            Key::Function(5) => self.present_go(0),
            _ => {}
        }
        true
    }

    /// Pointer input while presenting, whatever the editor's tool. A press that travels less than
    /// CLICK_SLOP is a click and advances, unless it ends on the HUD. A press that travels further
    /// draws a laser stroke and never advances. Nothing else (panning, selecting, editing) reaches
    /// the drawing, and a press that starts on the HUD never draws or advances.
    pub(super) fn present_drag(&mut self, drag: &Drag, mods: Mods, tx: &mut rune::Tx) -> bool {
        if !self.presenting() {
            return false;
        }
        self.note_flow_activity();
        let on_hud = self
            .slideshow
            .as_ref()
            .and_then(|p| p.hud_rect.get())
            .is_some_and(|r| drag.x >= r[0] && drag.x <= r[2] && drag.y >= r[1] && drag.y <= r[3]);
        let here = [drag.x, drag.y];
        let (press, lasering) = self
            .slideshow
            .as_ref()
            .map_or((None, false), |p| (p.press, p.lasering));
        match drag.phase {
            Phase::Down => self.set_press((!on_hud).then_some(here), false),
            Phase::Move => {
                let Some(start) = press else {
                    return true;
                };
                if !lasering && dist(start, here) < CLICK_SLOP {
                    return true;
                }
                let now = Instant::now();
                let v = self
                    .presented_viewport(self.canvas_size, now)
                    .unwrap_or_default();
                let to_world = |[x, y]: [f32; 2]| [(x - v.pan_x) / v.zoom, (y - v.pan_y) / v.zoom];
                if !lasering {
                    // The stroke starts where the press did, then follows the pointer.
                    self.set_press(Some(start), true);
                    self.laser_trail.push((to_world(start), now));
                    self.laser_point(now);
                }
                let world = to_world(here);
                let last = self.laser_trail.last().map(|(last, _)| *last);
                if laser_point_is_far(last, world, v.zoom) {
                    self.laser_trail.push((world, now));
                    self.laser_point(now);
                }
            }
            Phase::Up => {
                let was_click = press.is_some_and(|s| !lasering && dist(s, here) < CLICK_SLOP);
                self.set_press(None, false);
                if was_click && !on_hud {
                    let now = Instant::now();
                    if let Some(v) = self.presented_viewport(self.canvas_size, now) {
                        let world = [(here[0] - v.pan_x) / v.zoom, (here[1] - v.pan_y) / v.zoom];
                        // 1. Linked element: trigger link + brief Pulse highlight.
                        if let Some(id) = self.linked_element_at(world).map(|e| e.id.clone()) {
                            self.trigger_element_link(&id, tx);
                            if let Some(p) = self.slideshow.as_mut() {
                                p.highlights.retain(|h| {
                                    !(h.element_id == id && h.style == HighlightStyle::Pulse)
                                });
                                p.highlights.push(PresentationHighlight {
                                    element_id: id.clone(),
                                    style: HighlightStyle::Pulse,
                                    started_at: now,
                                });
                                p.highlight_at = Some(now);
                                p.sync_highlights(now);
                            }
                            self.cascade_outgoing_flows(&id, now);
                            self.sync_clock(now);
                            return true;
                        }
                        // 2. Content element click-effect or click-highlight.
                        if let Some((id, is_click_effect)) = self
                            .present_element_at(world)
                            .map(|e| {
                                let eff = e
                                    .style
                                    .effect
                                    .as_ref()
                                    .is_some_and(|ef| ef.trigger == EffectTrigger::Click);
                                (e.id.clone(), eff)
                            })
                        {
                            if is_click_effect {
                                if let Some(p) = self.slideshow.as_mut() {
                                    let t = now.saturating_duration_since(p.started).as_secs_f32();
                                    p.clicked_effects.insert(id.clone(), t);
                                    p.highlight_at = Some(now);
                                }
                                self.cascade_outgoing_flows(&id, now);
                                self.sync_clock(now);
                                return true;
                            }
                            let mode = self
                                .slideshow
                                .as_ref()
                                .map_or(ClickHighlight::Off, |p| p.click_highlight);
                            if mode != ClickHighlight::Off || mods.shift {
                                let effective_mode = if mode == ClickHighlight::Off && mods.shift {
                                    ClickHighlight::Pulse
                                } else {
                                    mode
                                };
                                if let Some(p) = self.slideshow.as_mut() {
                                    match effective_mode {
                                        ClickHighlight::Pulse => {
                                            p.highlights.retain(|h| {
                                                !(h.element_id == id
                                                    && h.style == HighlightStyle::Pulse)
                                            });
                                            p.highlights.push(PresentationHighlight {
                                                element_id: id.clone(),
                                                style: HighlightStyle::Pulse,
                                                started_at: now,
                                            });
                                        }
                                        ClickHighlight::Glow => {
                                            let already = p.highlights.iter().any(|h| {
                                                h.element_id == id
                                                    && h.style == HighlightStyle::Glow
                                            });
                                            if already {
                                                p.highlights.retain(|h| {
                                                    !(h.element_id == id
                                                        && h.style == HighlightStyle::Glow)
                                                });
                                            } else {
                                                p.highlights
                                                    .retain(|h| h.style != HighlightStyle::Glow);
                                                p.highlights.push(PresentationHighlight {
                                                    element_id: id.clone(),
                                                    style: HighlightStyle::Glow,
                                                    started_at: now,
                                                });
                                                p.highlights.retain(|h| {
                                                    !(h.element_id == id
                                                        && h.style == HighlightStyle::Pulse)
                                                });
                                                p.highlights.push(PresentationHighlight {
                                                    element_id: id.clone(),
                                                    style: HighlightStyle::Pulse,
                                                    started_at: now,
                                                });
                                            }
                                        }
                                        ClickHighlight::PinGlow => {
                                            let already = p.highlights.iter().any(|h| {
                                                h.element_id == id
                                                    && h.style == HighlightStyle::Glow
                                            });
                                            if already {
                                                p.highlights.retain(|h| {
                                                    !(h.element_id == id
                                                        && h.style == HighlightStyle::Glow)
                                                });
                                            } else {
                                                p.highlights.push(PresentationHighlight {
                                                    element_id: id.clone(),
                                                    style: HighlightStyle::Glow,
                                                    started_at: now,
                                                });
                                            }
                                        }
                                        ClickHighlight::Off => {}
                                    }
                                    p.highlight_at = Some(now);
                                    p.sync_highlights(now);
                                }
                                self.cascade_outgoing_flows(&id, now);
                                self.sync_clock(now);
                                return true;
                            }
                        }
                    }
                    self.present_next();
                }
            }
        }
        true
    }

    /// Records where the current press began and whether it has become a laser stroke.
    fn set_press(&mut self, press: Option<[f32; 2]>, lasering: bool) {
        if let Some(p) = self.slideshow.as_mut() {
            p.press = press;
            p.lasering = lasering;
        }
    }

    /// Replays the contents of the current slide: the elements that belong to its scene. A drawing
    /// with no scenes or frames replays the elements whose centres lie in the whole drawing.
    pub fn replay_slide(&mut self) {
        let Some(slide) = self.slideshow.as_ref().map(|p| p.slide) else {
            return;
        };
        let found = scenes::scenes(&self.store.document);
        let mut document = self.store.document.clone();
        if found.is_empty() {
            let rects = slides(&self.store.document);
            let Some(rect) = rects.get(slide).copied() else {
                return;
            };
            document.elements.retain(|e| {
                let r = rect_of(e);
                let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                cx >= rect[0] && cx <= rect[2] && cy >= rect[1] && cy <= rect[3]
            });
        } else {
            if slide >= found.len() {
                return;
            }
            let mut assigned = scenes::assign(&self.store.document, &found)
                .into_iter()
                .map(|scene| scene == Some(slide));
            document
                .elements
                .retain(|_| assigned.next().unwrap_or(false));
        }
        // Manual R takes ownership of the canvas until replay closes. Drop the automatic
        // presentation intro; the existing replay-close path restarts the full slide hold.
        self.presentation_intro = None;
        self.presentation_frame = None;
        let settings = self.store.document.meta.slides.clone().unwrap_or_default();
        let speed = settings.intro_speed;
        self.open_replay_document(document, super::Speed::nearest(speed));
        self.set_replay_show_tip(settings.intro_pencil);
        // The replay holds the clock until it closes, when the slide's time starts again in full.
        if self.modal == Modal::Replay {
            if let Some(p) = self.slideshow.as_mut() {
                p.replayed = true;
            }
            self.sync_clock(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{rect_at, rt_for, state};
    use crate::app::{AppState, Modal, Tool};
    use crate::scene::{
        Document, Element, PresentControls, SceneSettings, SlideSettings, Store, Transition,
    };
    use rune::{Key, KeyEvent, Mods, Tx};
    use std::time::{Duration, Instant};

    fn frame(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("frame", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 300.0;
        e.h = 200.0;
        e
    }

    fn scene(
        id: &str,
        order: u32,
        x: f32,
        y: f32,
        label: Option<&str>,
        transition: Transition,
    ) -> Element {
        let mut e = Element::new("scene", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 300.0;
        e.h = 200.0;
        e.label = label.map(str::to_string);
        e.scene = Some(SceneSettings {
            order,
            hold: None,
            speed: None,
            transition,
            show_for: None,
            notes: None,
            narration: None,
        });
        e
    }

    /// A drawing whose frames sit at the given positions, in that drawing order.
    fn deck(frames: &[(&str, f32, f32)]) -> AppState {
        let mut s = state();
        let doc = Document {
            elements: frames.iter().map(|(id, x, y)| frame(id, *x, *y)).collect(),
            ..Default::default()
        };
        s.store = Store::new(doc).unwrap();
        s.canvas_size = [1200.0, 800.0];
        s
    }

    #[test]
    fn stage_transform_moves_slides_along_configured_direction_and_fades() {
        use super::{SlideDirection, stage_transform};
        let size = [1000.0, 600.0];
        let (f0, t0, fo0, to0) = stage_transform(Transition::Slide, SlideDirection::Left, size, 0.0);
        assert_eq!((f0, t0, fo0, to0), ([0.0, 0.0], [1000.0, 0.0], 1.0, 1.0));
        let (f1, t1, fo1, to1) = stage_transform(Transition::Slide, SlideDirection::Left, size, 1.0);
        assert_eq!((f1, t1, fo1, to1), ([-1000.0, 0.0], [0.0, 0.0], 1.0, 1.0));

        let (f0, t0, _, _) = stage_transform(Transition::Slide, SlideDirection::Right, size, 0.0);
        assert_eq!((f0, t0), ([0.0, 0.0], [-1000.0, 0.0]));

        let (_, t0_up, _, _) = stage_transform(Transition::Slide, SlideDirection::Up, size, 0.0);
        assert_eq!(t0_up, [0.0, 600.0]);
        let (_, t0_dn, _, _) = stage_transform(Transition::Slide, SlideDirection::Down, size, 0.0);
        assert_eq!(t0_dn, [0.0, -600.0]);

        let (ff0, ft0, fop0, top0) =
            stage_transform(Transition::Fade, SlideDirection::Left, size, 0.0);
        assert_eq!((ff0, ft0, fop0, top0), ([0.0, 0.0], [0.0, 0.0], 1.0, 0.0));
        let (ff1, ft1, fop1, top1) =
            stage_transform(Transition::Fade, SlideDirection::Left, size, 1.0);
        assert_eq!((ff1, ft1, fop1, top1), ([0.0, 0.0], [0.0, 0.0], 0.0, 1.0));
    }

    #[test]
    fn slide_transitions_ignore_canvas_position_and_mirror_when_going_back() {
        use super::SlideDirection;
        // Place slide 2 physically to the LEFT and ABOVE slide 1 on the canvas.
        let mut s = scene_deck(vec![
            scene("s1", 1, 2000.0, 1000.0, None, Transition::Slide),
            scene("s2", 2, 0.0, 0.0, None, Transition::Slide),
        ]);
        s.set_slide_transition_direction(SlideDirection::Left);
        s.start_presenting_at(0, &mut Tx::default());
        assert!(s.slideshow.as_ref().unwrap().stage_transition.is_none());
        assert!(s.presenting_deck_stage());

        let t0 = Instant::now();
        s.move_to(1, t0, false);
        let st = s
            .slideshow
            .as_ref()
            .unwrap()
            .stage_transition
            .clone()
            .expect("stage transition active");
        assert_eq!(st.kind, Transition::Slide);
        assert_eq!(
            st.direction,
            SlideDirection::Left,
            "forward uses configured direction regardless of canvas coordinates"
        );
        assert!(s.presentation_busy(t0));

        // Navigating backward mirrors the direction (Right).
        s.move_to(0, t0 + Duration::from_millis(50), false);
        let st_back = s
            .slideshow
            .as_ref()
            .unwrap()
            .stage_transition
            .clone()
            .expect("reverse stage transition active");
        assert_eq!(st_back.direction, SlideDirection::Right);

        // Switching to Right makes forward go Right and backward go Left.
        s.set_slide_transition_direction(SlideDirection::Right);
        s.move_to(1, t0 + Duration::from_millis(100), false);
        let st_right = s
            .slideshow
            .as_ref()
            .unwrap()
            .stage_transition
            .clone()
            .expect("rightward stage transition active");
        assert_eq!(st_right.direction, SlideDirection::Right);

        // After duration elapses, tick clears the transition and restores live state.
        let tick = s.tick_presentation(t0 + Duration::from_millis(100) + st_right.duration);
        assert!(tick.changed);
        assert!(s.slideshow.as_ref().unwrap().stage_transition.is_none());
    }

    #[test]
    fn deck_transition_controls_update_all_scenes_and_record_feature_tag() {
        use super::{SlideDirection, slide_list};
        let mut s = scene_deck(vec![
            scene("a", 1, 0.0, 0.0, None, Transition::Glide),
            scene("b", 2, 400.0, 0.0, None, Transition::Cut),
        ]);
        s.set_deck_transition(Transition::Slide);
        s.set_slide_transition_direction(SlideDirection::Right);
        s.set_slide_transition_duration(0.55);

        let slides = slide_list(&s.store.document);
        assert_eq!(slides[0].transition, Transition::Slide);
        assert_eq!(slides[1].transition, Transition::Slide);
        let meta = s.store.document.meta.slides.as_ref().unwrap();
        assert_eq!(meta.transition, Some(Transition::Slide));
        assert_eq!(meta.transition_direction, SlideDirection::Right);
        assert_eq!(meta.transition_duration, Some(0.55));
        assert!(
            crate::scene::required_features(&s.store.document)
                .contains(crate::scene::SLIDE_TRANSITIONS_FEATURE)
        );
    }

    fn scene_deck(scenes: Vec<Element>) -> AppState {
        let mut s = state();
        s.store = Store::new(Document {
            elements: scenes,
            ..Default::default()
        })
        .unwrap();
        s.canvas_size = [1200.0, 800.0];
        s
    }

    fn key(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods::default(),
        }
    }

    fn index_of(s: &AppState) -> usize {
        s.slideshow.as_ref().expect("presenting").slide
    }

    /// The full-screen request a Tx carries, read from its debug form: Some(true) to enter,
    /// Some(false) to leave, None to leave the window as it is.
    fn full_screen_request(tx: &Tx) -> Option<bool> {
        let text = format!("{tx:?}");
        if text.contains("full_screen: Some(Set(true))") {
            Some(true)
        } else if text.contains("full_screen: Some(Set(false))") {
            Some(false)
        } else {
            None
        }
    }

    #[test]
    fn frames_are_slides_in_drawing_order_and_no_frames_means_one_slide() {
        let s = deck(&[("b", 900.0, 0.0), ("a", 0.0, 0.0), ("c", 0.0, 500.0)]);
        let rects = super::slides(&s.store.document);
        // Drawing order, not position: the Layers panel is what reorders frames.
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[0][0], 900.0);
        assert_eq!(rects[1][0], 0.0);
        let found = super::slide_list(&s.store.document);
        assert_eq!(found[0].order, 1);
        assert_eq!(found[2].order, 3);

        let mut doc = Document::default();
        doc.elements.push(rect_at("box", 10.0, 10.0));
        let whole = super::slides(&doc);
        assert_eq!(whole.len(), 1);
        assert!(whole[0][2] > whole[0][0]);
        let one = super::slide_list(&doc);
        assert_eq!(one[0].order, 1);
        assert_eq!(one[0].label, None);
    }

    #[test]
    fn scenes_take_priority_over_frames_as_slides() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut scene = Element::new("scene", 1200.0, 0.0);
        scene.id = "s".into();
        scene.x = 1200.0;
        scene.y = 0.0;
        scene.w = 300.0;
        scene.h = 200.0;
        scene.scene = Some(SceneSettings {
            order: 1,
            hold: None,
            speed: None,
            transition: Transition::Glide,
            show_for: None,
            notes: None,
            narration: None,
        });
        s.store.document.elements.push(scene);
        assert_eq!(
            super::slides(&s.store.document),
            vec![[1200.0, 0.0, 1500.0, 200.0]]
        );
    }

    #[test]
    fn scenes_are_presented_in_their_numbered_order_and_follow_a_reorder() {
        let mut s = scene_deck(vec![
            scene("two", 2, 900.0, 0.0, Some("Shapes"), Transition::Glide),
            scene("one", 1, 0.0, 0.0, Some("Intro"), Transition::Cut),
        ]);
        let found = super::slide_list(&s.store.document);
        let ids: Vec<u32> = found.iter().map(|s| s.order).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(found[0].label.as_deref(), Some("Intro"));
        assert_eq!(found[0].rect, [0.0, 0.0, 300.0, 200.0]);
        assert_eq!(found[0].transition, Transition::Cut);

        // Reordering in the Scenes panel changes the presentation order.
        for e in &mut s.store.document.elements {
            if let Some(settings) = e.scene.as_mut() {
                settings.order = if e.id == "one" { 2 } else { 1 };
            }
        }
        let found = super::slide_list(&s.store.document);
        let ids: Vec<u32> = found.iter().map(|s| s.order).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(found[0].label.as_deref(), Some("Shapes"));
    }

    #[test]
    fn starting_asks_for_full_screen_and_records_the_prior_state() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut tx = Tx::default();
        s.start_presenting(&mut tx);
        assert!(s.presenting());
        assert_eq!(full_screen_request(&tx), Some(true));
        assert!(!s.slideshow.as_ref().unwrap().was_full_screen);
    }

    #[test]
    fn leaving_full_screen_happens_only_when_the_presentation_entered_it() {
        let mut s = deck(&[("a", 0.0, 0.0)]);
        let mut tx = Tx::default();
        s.start_presenting(&mut tx);
        let mut out = Tx::default();
        s.stop_presenting(&mut out);
        assert_eq!(full_screen_request(&out), Some(false));
        assert!(!s.presenting());

        // Already full screen before presenting: leaving the presentation keeps it.
        let mut s = deck(&[("a", 0.0, 0.0)]);
        s.full_screen.set(true);
        let mut tx = Tx::default();
        s.start_presenting(&mut tx);
        assert!(s.slideshow.as_ref().unwrap().was_full_screen);
        let mut out = Tx::default();
        s.stop_presenting(&mut out);
        assert_eq!(full_screen_request(&out), None);
        assert!(s.full_screen.get());
    }

    #[test]
    fn a_drawing_with_nothing_in_it_does_not_start_a_presentation() {
        let mut s = state();
        s.start_presenting(&mut Tx::default());
        assert!(!s.presenting());
        assert_eq!(s.status, "Nothing to present yet");
    }

    #[test]
    fn start_presenting_at_clamps_to_the_last_slide() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting_at(9, &mut Tx::default());
        assert_eq!(index_of(&s), 1);
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting_at(1, &mut Tx::default());
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn next_and_previous_stop_at_the_ends() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        assert_eq!(index_of(&s), 0);
        s.present_previous();
        assert_eq!(index_of(&s), 0);
        s.present_next();
        assert_eq!(index_of(&s), 1);
        s.present_next();
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn keyboard_navigation_covers_every_direction_and_direct_jump() {
        let mut s = deck(&[
            ("a", 0.0, 0.0),
            ("b", 400.0, 0.0),
            ("c", 800.0, 0.0),
            ("d", 1200.0, 0.0),
        ]);
        s.start_presenting(&mut Tx::default());
        let press = |s: &mut AppState, k: Key| {
            s.present_key(&key(k));
        };
        assert_eq!(index_of(&s), 0);
        press(&mut s, Key::Right);
        assert_eq!(index_of(&s), 1);
        press(&mut s, Key::Text(" ".into()));
        assert_eq!(index_of(&s), 2);
        press(&mut s, Key::Enter);
        assert_eq!(index_of(&s), 3);
        press(&mut s, Key::Right);
        assert_eq!(index_of(&s), 3, "the last slide clamps");
        press(&mut s, Key::Left);
        assert_eq!(index_of(&s), 2);
        press(&mut s, Key::Up);
        assert_eq!(index_of(&s), 1);
        press(&mut s, Key::PageUp);
        assert_eq!(index_of(&s), 0);
        press(&mut s, Key::Backspace);
        assert_eq!(index_of(&s), 0);
        press(&mut s, Key::PageDown);
        assert_eq!(index_of(&s), 1);
        press(&mut s, Key::Down);
        assert_eq!(index_of(&s), 2);
        press(&mut s, Key::End);
        assert_eq!(index_of(&s), 3);
        press(&mut s, Key::Home);
        assert_eq!(index_of(&s), 0);
        press(&mut s, Key::Text("3".into()));
        assert_eq!(index_of(&s), 2);
        press(&mut s, Key::Text("9".into()));
        assert_eq!(index_of(&s), 3, "a digit past the end clamps");
        // F5 while presenting jumps to the first slide.
        press(&mut s, Key::Function(5));
        assert_eq!(index_of(&s), 0);
        // The space key event with text is the one Rune sends.
        press(&mut s, Key::Text(" ".into()));
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn q_leaves_the_tool_alone_and_r_replays_the_slide() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.tool = Tool::Select;
        s.start_presenting(&mut Tx::default());
        s.present_key(&key(Key::Text("q".into())));
        assert_eq!(
            s.tool,
            Tool::Select,
            "Q no longer changes the tool while presenting"
        );
        s.present_key(&key(Key::Text("r".into())));
        assert!(matches!(s.modal, Modal::Replay));
        assert!(s.presenting(), "a replay stays inside the presentation");
    }

    #[test]
    fn shift_f5_starts_from_the_selected_scene_and_plain_f5_from_the_first() {
        let mut s = scene_deck(vec![
            scene("one", 1, 0.0, 0.0, None, Transition::Glide),
            scene("two", 2, 400.0, 0.0, None, Transition::Glide),
        ]);
        s.selected = vec!["two".into()];
        let mut tx = Tx::default();
        assert!(crate::app::on_key(
            &mut s,
            &KeyEvent {
                key: Key::Function(5),
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                },
            },
            &mut tx,
        ));
        assert!(s.presenting());
        assert_eq!(index_of(&s), 1);

        let mut s = scene_deck(vec![
            scene("one", 1, 0.0, 0.0, None, Transition::Glide),
            scene("two", 2, 400.0, 0.0, None, Transition::Glide),
        ]);
        s.selected = vec!["two".into()];
        crate::app::on_key(&mut s, &key(Key::Function(5)), &mut Tx::default());
        assert_eq!(index_of(&s), 0);
    }

    #[test]
    fn escape_leaves_the_presentation_but_closes_a_replay_first() {
        let s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        assert!(rt.state.presenting());
        rt.key(key(Key::Text("r".into())));
        rt.frame(0.016);
        assert!(matches!(rt.state.modal, Modal::Replay));
        rt.key(key(Key::Escape));
        rt.frame(0.016);
        assert!(matches!(rt.state.modal, Modal::None));
        assert!(rt.state.presenting(), "Esc closed only the replay");
        rt.key(key(Key::Escape));
        rt.frame(0.016);
        assert!(!rt.state.presenting());
    }

    #[test]
    fn leaving_restores_the_drawings_own_viewport_and_never_commits() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.store.document.viewport.zoom = 1.7;
        s.store.document.viewport.pan_x = -30.0;
        let before = s.store.document.clone();
        let revision = s.store.revision;
        s.start_presenting(&mut Tx::default());
        s.present_next();
        s.stop_presenting(&mut Tx::default());
        assert!(!s.presenting());
        assert_eq!(s.store.document, before);
        assert_eq!(s.store.revision, revision);
        assert_eq!(s.drawn_viewport([1200.0, 800.0]), before.viewport);
    }

    #[test]
    fn the_camera_fits_each_scene_tightly_with_a_breathing_margin() {
        let mut s = scene_deck(vec![scene("a", 1, 0.0, 0.0, None, Transition::Glide)]);
        s.start_presenting(&mut Tx::default());
        let later = Instant::now() + Duration::from_secs(2);
        let v = s.presented_viewport([1200.0, 800.0], later).unwrap();

        // The 300 wide scene is the limiting side: it takes 1200 / 1.06 points.
        let expected = 1200.0 / (1.0 + 2.0 * crate::camera::PRESENT_MARGIN);
        assert!(
            (300.0 * v.zoom - expected).abs() < 0.01,
            "{}",
            300.0 * v.zoom
        );
        // The 3% breathing room shows as 3% of the scene's own size, on each side.
        let focus = s.presented_focus_rect([1200.0, 800.0], later).unwrap();
        let gap = 300.0 * crate::camera::PRESENT_MARGIN * v.zoom;
        assert!((focus[0] - gap).abs() < 0.01, "{}", focus[0]);
        assert!((1200.0 - focus[2] - gap).abs() < 0.01);
        assert!((focus[2] - focus[0] - 300.0 * v.zoom).abs() < 0.01);
        // It is centred, with an equal margin top and bottom.
        assert!(((focus[1] + focus[3]) / 2.0 - 400.0).abs() < 0.01);
        assert!((focus[1] - (800.0 - focus[3])).abs() < 0.01);
    }

    #[test]
    fn a_whole_drawing_fallback_slide_has_no_matte() {
        let mut s = state();
        s.store.document.elements.push(rect_at("box", 100.0, 100.0));
        s.canvas_size = [1200.0, 800.0];
        s.start_presenting(&mut Tx::default());
        assert_eq!(super::slide_list(&s.store.document).len(), 1);
        assert!(
            s.presented_focus_rect([1200.0, 800.0], Instant::now())
                .is_none()
        );
        assert_eq!(
            s.slide_position().map(|(i, n, l)| (i, n, l.is_none())),
            Some((0, 1, true))
        );
    }

    #[test]
    fn the_transition_cut_snaps_while_glide_animates() {
        // A cut scene is already at its final camera on the first frame.
        let mut s = scene_deck(vec![
            scene("a", 1, 0.0, 0.0, None, Transition::Glide),
            scene("b", 2, 1000.0, 0.0, None, Transition::Cut),
        ]);
        s.start_presenting(&mut Tx::default());
        s.present_go(1);
        let now = Instant::now();
        let immediate = s.presented_viewport([1200.0, 800.0], now).unwrap();
        let settled = s
            .presented_viewport([1200.0, 800.0], now + Duration::from_secs(2))
            .unwrap();
        assert_eq!(immediate, settled);

        // A glide is part way between its endpoints mid-move and settles at the end.
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 1000.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        s.present_next();
        let start = s
            .presented_viewport([1200.0, 800.0], Instant::now())
            .unwrap();
        let mid = s
            .presented_viewport([1200.0, 800.0], Instant::now() + Duration::from_millis(200))
            .unwrap();
        let end = s
            .presented_viewport([1200.0, 800.0], Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert!(mid.pan_x != start.pan_x && mid.pan_x != end.pan_x);
        assert!(s.presentation_busy(Instant::now()));
        assert!(!s.presentation_busy(Instant::now() + Duration::from_secs(5)));
    }

    #[test]
    fn the_focus_rect_moves_with_the_scene_during_a_glide() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 1000.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        let before = s
            .presented_focus_rect([1200.0, 800.0], Instant::now())
            .unwrap();
        s.present_next();
        let mid = s
            .presented_focus_rect([1200.0, 800.0], Instant::now() + Duration::from_millis(200))
            .unwrap();
        let end = s
            .presented_focus_rect([1200.0, 800.0], Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert!(before[0] != end[0]);
        assert!(mid[0] != end[0] && mid[0] != before[0]);
    }

    #[test]
    fn the_hud_shows_then_fades_and_a_pointer_move_wakes_it() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        let now = Instant::now();
        assert!(s.hud_alpha(now).unwrap() > 0.9);
        let fading = s.hud_alpha(now + Duration::from_millis(2400)).unwrap();
        assert!(fading > 0.0 && fading < 1.0);
        assert!(s.hud_alpha(now + Duration::from_secs(4)).is_none());

        // A pointer move wakes it again.
        s.slideshow.as_mut().unwrap().hud_at = Some(now - Duration::from_secs(4));
        assert!(s.hud_alpha(Instant::now()).is_none());
        s.present_pointer_move(100.0, 100.0);
        assert!(s.hud_alpha(Instant::now()).unwrap() > 0.9);

        // A one-pixel twitch within the throttle window does not wake it.
        let stale = Instant::now() - Duration::from_secs(4);
        s.slideshow.as_mut().unwrap().hud_at = Some(stale);
        s.present_pointer_move(101.0, 100.0);
        assert_eq!(s.slideshow.as_ref().unwrap().hud_at, Some(stale));
    }

    #[test]
    fn a_click_advances_and_a_drag_does_not() {
        let s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 0);
        rt.pointer_down(10.0, 10.0);
        rt.frame(0.016);
        rt.pointer_up(10.0, 10.0);
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 1);
        rt.pointer_down(10.0, 10.0);
        rt.frame(0.016);
        rt.pointer_move(200.0, 10.0);
        rt.frame(0.016);
        rt.pointer_up(200.0, 10.0);
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 1);
    }

    #[test]
    fn editing_keys_do_nothing_while_presenting() {
        let s = deck(&[("a", 0.0, 0.0)]);
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        assert!(rt.state.presenting());
        let before = rt.state.store.document.clone();
        rt.key(key(Key::Delete));
        rt.frame(0.016);
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(0.016);
        assert_eq!(rt.state.store.document, before);
        assert!(rt.state.presenting());
    }

    #[test]
    fn q_while_presenting_keeps_the_tool_and_the_presentation_running() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.tool = Tool::Select;
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        rt.key(key(Key::Text("q".into())));
        rt.frame(0.016);
        assert_eq!(rt.state.tool, Tool::Select);
        assert!(rt.state.presenting());
    }

    #[test]
    fn a_click_while_presenting_advances_and_draws_no_laser() {
        let mut rt = rt_for(deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]));
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        rt.pointer_down(600.0, 300.0);
        rt.pointer_up(600.0, 300.0);
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 1);
        assert!(
            rt.state.laser_trail.is_empty(),
            "a click adds no trail points"
        );
    }

    #[test]
    fn a_drag_while_presenting_draws_a_laser_holds_the_clock_and_does_not_advance() {
        let mut rt = rt_for(deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]));
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        rt.pointer_down(300.0, 300.0);
        rt.pointer_move(320.0, 300.0);
        rt.pointer_move(350.0, 300.0);
        rt.pointer_up(350.0, 300.0);
        rt.frame(0.016);
        assert!(rt.state.laser_trail.len() >= 2, "the drag leaves a trail");
        let p = rt.state.slideshow.as_ref().expect("presenting");
        assert!(p.laser_at.is_some(), "the laser holds the clock");
        assert_eq!(index_of(&rt.state), 0, "a laser stroke never advances");
    }

    #[test]
    fn a_drag_while_presenting_ignores_the_editor_tool() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.tool = Tool::Rect;
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        let elements = rt.state.store.document.elements.len();
        rt.pointer_down(300.0, 300.0);
        rt.pointer_move(350.0, 300.0);
        rt.pointer_up(350.0, 300.0);
        rt.frame(0.016);
        assert!(!rt.state.laser_trail.is_empty(), "the drag draws a laser");
        assert_eq!(
            rt.state.store.document.elements.len(),
            elements,
            "no element is created"
        );
        assert_eq!(index_of(&rt.state), 0);
        rt.state.stop_presenting(&mut Tx::default());
        assert_eq!(
            rt.state.tool,
            Tool::Rect,
            "presenting leaves the editor's tool alone"
        );
    }

    #[test]
    fn replay_per_slide_contains_only_what_is_in_the_frame() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let mut inside = rect_at("inside", 50.0, 50.0);
        inside.w = 60.0;
        inside.h = 40.0;
        s.store.document.elements.push(inside);
        s.store
            .document
            .elements
            .push(rect_at("outside", 900.0, 300.0));
        s.start_presenting(&mut Tx::default());
        s.replay_slide();
        assert!(matches!(s.modal, Modal::Replay));
        let shown: Vec<&str> = s
            .replay_bar
            .as_ref()
            .unwrap()
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert!(shown.contains(&"a"));
        assert!(shown.contains(&"inside"));
        assert!(!shown.contains(&"outside"));
        assert!(!shown.contains(&"b"));
    }

    /// Auto-advance on, with the drawing's default slide time and Loop as given.
    fn auto(s: &mut AppState, seconds: f32, looping: bool) {
        s.store.document.meta.slides = Some(crate::scene::SlideSettings {
            show_for: Some(seconds),
            auto_advance: true,
            looping,
            controls: Default::default(),
            ..Default::default()
        });
    }

    /// When the current slide's wait began (its landing), while the clock is running.
    fn landed(s: &AppState) -> Instant {
        s.slideshow
            .as_ref()
            .and_then(|p| p.wait_from)
            .expect("the clock is running")
    }

    /// Whole milliseconds, so the arithmetic on Instants is exact.
    fn secs(n: f32) -> Duration {
        Duration::from_millis((n * 1000.0).round() as u64)
    }

    #[test]
    fn the_clock_advances_exactly_at_landing_plus_wait_and_not_before() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        let land = landed(&s);
        // The first slide glides in, so its wait starts MOVE after the presentation begins.
        let p = s.slideshow.as_ref().unwrap();
        assert_eq!(land.duration_since(p.moved_at.unwrap()), super::MOVE);

        let out = s.tick_presentation(land + secs(2.0) - Duration::from_millis(1));
        assert!(!out.changed);
        assert_eq!(index_of(&s), 0);
        let out = s.tick_presentation(land + secs(2.0));
        assert!(out.changed);
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn a_cut_lands_at_once_and_a_glide_after_its_move() {
        let mut s = scene_deck(vec![
            scene("a", 1, 0.0, 0.0, None, Transition::Glide),
            scene("b", 2, 1000.0, 0.0, None, Transition::Cut),
        ]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        let t = Instant::now();
        s.present_go_at(1, t);
        let p = s.slideshow.as_ref().unwrap();
        assert!(p.moved_at.is_none());
        assert_eq!(p.wait_from, Some(t), "a cut's wait starts at the change");

        s.present_go_at(0, t);
        let p = s.slideshow.as_ref().unwrap();
        assert_eq!(
            p.wait_from,
            Some(t + super::MOVE),
            "a glide waits for its move"
        );
    }

    #[test]
    fn each_scene_uses_its_own_time_and_the_drawing_default_otherwise() {
        let mut s = scene_deck(vec![
            scene("a", 1, 0.0, 0.0, None, Transition::Glide),
            scene("b", 2, 400.0, 0.0, None, Transition::Glide),
        ]);
        s.store.document.elements[0]
            .scene
            .as_mut()
            .unwrap()
            .show_for = Some(3.0);
        auto(&mut s, 6.0, false);
        assert_eq!(s.slide_wait(0), secs(3.0));
        assert_eq!(s.slide_wait(1), secs(6.0));

        // Frames without scene settings, and a whole-drawing slide, take the drawing default.
        let mut frames = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut frames, 6.0, false);
        assert_eq!(frames.slide_wait(1), secs(6.0));
        let mut whole = state();
        whole
            .store
            .document
            .elements
            .push(rect_at("box", 100.0, 100.0));
        auto(&mut whole, 4.0, false);
        assert_eq!(whole.slide_wait(0), secs(4.0));

        // The first slide's own time ends its wait, not the default.
        s.start_presenting(&mut Tx::default());
        let land = landed(&s);
        s.tick_presentation(land + secs(3.0) - Duration::from_millis(1));
        assert_eq!(index_of(&s), 0);
        s.tick_presentation(land + secs(3.0));
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn loop_wraps_to_the_first_slide_with_a_cut() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 1.0, true);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        s.tick_presentation(land0 + secs(1.0));
        assert_eq!(index_of(&s), 1);
        let land1 = landed(&s);
        s.tick_presentation(land1 + secs(1.0));
        assert_eq!(index_of(&s), 0);
        let p = s.slideshow.as_ref().unwrap();
        assert!(p.moved_at.is_none(), "the wrap is a cut, not a glide");
        assert_eq!(p.wait_from, Some(land1 + secs(1.0)));
    }

    #[test]
    fn without_loop_the_last_slide_holds_and_says_so() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 1.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        s.tick_presentation(land0 + secs(1.0));
        let land1 = landed(&s);
        let out = s.tick_presentation(land1 + secs(1.0));
        assert!(out.changed);
        assert_eq!(index_of(&s), 1);
        assert_eq!(out.wake, None, "nothing is timed at the end");
        let hud = s.hud_clock(land1 + secs(1.0)).unwrap();
        assert!(hud.ended);
        // Going back clears the end.
        s.present_go(0);
        assert!(!s.hud_clock(Instant::now()).unwrap().ended);
    }

    #[test]
    fn a_manual_move_restarts_the_clock_on_the_new_slide() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0), ("c", 800.0, 0.0)]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        let moved = land0 + secs(1.5);
        s.present_go_at(1, moved);
        let land1 = landed(&s);
        assert_eq!(land1, moved + super::MOVE);

        // The old slide's deadline passes without moving on.
        s.tick_presentation(land0 + secs(2.0));
        assert_eq!(index_of(&s), 1);
        s.tick_presentation(land1 + secs(2.0) - Duration::from_millis(1));
        assert_eq!(index_of(&s), 1);
        s.tick_presentation(land1 + secs(2.0));
        assert_eq!(index_of(&s), 2);
    }

    #[test]
    fn replay_holds_the_clock_and_closing_it_restarts_the_slide_in_full() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        s.replay_slide();
        assert!(matches!(s.modal, Modal::Replay));
        assert!(s.slideshow.as_ref().unwrap().wait_from.is_none());

        // While the replay is open, time passes without moving on.
        let out = s.tick_presentation(land0 + secs(10.0));
        assert!(!out.changed);
        assert_eq!(index_of(&s), 0);
        assert_eq!(out.wake, None);

        // Closing the replay starts the slide's full time from that moment.
        s.modal = Modal::None;
        let closed = land0 + secs(10.0);
        s.tick_presentation(closed);
        assert_eq!(landed(&s), closed);
        s.tick_presentation(closed + secs(2.0) - Duration::from_millis(1));
        assert_eq!(index_of(&s), 0);
        s.tick_presentation(closed + secs(2.0));
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn the_laser_pauses_the_clock_and_resumes_two_seconds_after_its_last_point() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        let t = land0 + secs(0.5);
        s.laser_point(t);
        assert_eq!(s.slideshow.as_ref().unwrap().remaining, Some(secs(1.5)));
        assert_eq!(s.slideshow.as_ref().unwrap().wait_from, None);

        let out = s.tick_presentation(t + secs(1.9));
        assert_eq!(index_of(&s), 0);
        assert_eq!(out.wake, Some(secs(0.1)), "wakes when the laser lets go");

        // Resumes 2 s after the point, with the 1.5 s that were left.
        s.tick_presentation(t + secs(2.0));
        assert_eq!(landed(&s), t + secs(2.0));
        s.tick_presentation(t + secs(3.5) - Duration::from_millis(1));
        assert_eq!(index_of(&s), 0);
        s.tick_presentation(t + secs(3.5));
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn pausing_keeps_the_time_left_and_resuming_continues_from_it() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        s.pause_at(land0 + secs(0.5));
        assert!(s.slideshow.as_ref().unwrap().paused);
        assert_eq!(s.slideshow.as_ref().unwrap().remaining, Some(secs(1.5)));

        let out = s.tick_presentation(land0 + secs(10.0));
        assert_eq!(index_of(&s), 0);
        assert_eq!(out.wake, None);

        s.pause_at(land0 + secs(10.0));
        assert!(!s.slideshow.as_ref().unwrap().paused);
        s.tick_presentation(land0 + secs(11.5) - Duration::from_millis(1));
        assert_eq!(index_of(&s), 0);
        s.tick_presentation(land0 + secs(11.5));
        assert_eq!(index_of(&s), 1);
    }

    #[test]
    fn p_is_the_pause_key_while_presenting() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        s.present_key(&key(Key::Text("p".into())));
        assert!(s.slideshow.as_ref().unwrap().paused);
        s.present_key(&key(Key::Text("p".into())));
        assert!(!s.slideshow.as_ref().unwrap().paused);
    }

    fn enable_intro(s: &mut AppState, duration: f32, speed: f32) {
        s.store.document.meta.slides = Some(SlideSettings {
            intro: true,
            intro_duration: duration,
            intro_speed: speed,
            auto_advance: true,
            show_for: Some(2.0),
            ..Default::default()
        });
    }

    fn intro_scene_deck() -> AppState {
        let mut a = scene("a", 1, 0.0, 0.0, None, Transition::Cut);
        let mut b = scene("b", 2, 400.0, 0.0, None, Transition::Glide);
        a.scene.as_mut().unwrap().show_for = Some(3.0);
        b.scene.as_mut().unwrap().show_for = Some(4.0);
        let mut s = state();
        let mut outside = rect_at("outside", 900.0, 500.0);
        outside.label = Some("not assigned".into());
        s.store = Store::new(Document {
            elements: vec![
                a,
                rect_at("first-content", 20.0, 20.0),
                b,
                rect_at("second-content", 420.0, 20.0),
                outside,
            ],
            ..Default::default()
        })
        .unwrap();
        s.canvas_size = [1200.0, 800.0];
        s
    }

    #[test]
    fn intro_is_transient_slide_assigned_and_ends_before_full_slide_hold() {
        let mut s = intro_scene_deck();
        enable_intro(&mut s, 1.0, 2.0);
        s.start_presenting(&mut Tx::default());
        let intro = s.presentation_intro.as_ref().unwrap();
        let started = intro.started;
        assert_eq!(s.presentation_intro_cache[&intro.slide].duration, secs(0.5));
        let ids: Vec<_> = s.presentation_intro_cache[&intro.slide]
            .source
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["first-content"],
            "other slide content must not flash"
        );
        assert!(s.presentation_frame.is_some());
        let before = s.store.document.clone();
        assert!(s.tick_presentation(started + secs(0.499)).wake.is_some());
        assert!(s.presentation_intro.is_some());
        assert!(s.presentation_frame.is_some());
        assert_eq!(
            s.store.document, before,
            "animation never mutates the document"
        );
        s.tick_presentation(started + secs(0.5));
        assert!(s.presentation_intro.is_none());
        assert!(s.presentation_frame.is_none());
        assert_eq!(
            s.slideshow.as_ref().unwrap().wait_from,
            Some(started + secs(0.5))
        );
        assert_eq!(
            s.deadline(),
            Some(started + secs(3.5)),
            "full scene-specific three-second hold starts after intro"
        );
        s.tick_presentation(started + secs(3.5));
        assert_eq!(s.slideshow.as_ref().unwrap().slide, 1);
        assert_eq!(
            s.presentation_intro.as_ref().unwrap().started,
            started + secs(3.5) + super::MOVE,
            "the next intro starts at the end of its glide"
        );
        assert!(
            s.presentation_frame
                .as_ref()
                .unwrap()
                .elements
                .iter()
                .any(|e| e.id == "first-content"),
            "the previous slide is held throughout the glide"
        );
        assert!(
            !s.presentation_frame
                .as_ref()
                .unwrap()
                .elements
                .iter()
                .any(|e| e.id == "second-content")
        );
    }

    #[test]
    fn manual_navigation_during_intro_waits_for_glide_then_cut_previous_restarts_at_once() {
        let mut s = intro_scene_deck();
        enable_intro(&mut s, 3.0, 1.0);
        s.start_presenting(&mut Tx::default());
        let first = s.presentation_intro.as_ref().unwrap().started;
        let moved = first + secs(0.2);
        s.tick_presentation(moved);
        let previous_frame = s.presentation_frame.clone().unwrap();
        s.present_go_at(1, moved);
        let next = s.presentation_intro.as_ref().unwrap();
        let landing = moved + super::MOVE;
        assert_eq!(next.started, landing);
        assert_eq!(s.slideshow.as_ref().unwrap().slide, 1);
        assert_eq!(
            s.presentation_frame.as_ref(),
            Some(&previous_frame),
            "a glide keeps the precise current partial frame"
        );
        assert!(
            s.presentation_intro_cache[&next.slide]
                .source
                .elements
                .iter()
                .any(|e| e.id == "second-content")
        );
        assert!(
            !s.presentation_intro_cache[&next.slide]
                .source
                .elements
                .iter()
                .any(|e| e.id == "first-content" || e.id == "outside")
        );
        s.tick_presentation(landing - Duration::from_millis(1));
        assert_eq!(
            s.presentation_frame.as_ref(),
            Some(&previous_frame),
            "the previous partial frame remains until the camera lands"
        );
        s.tick_presentation(landing);
        assert_eq!(s.presentation_intro.as_ref().unwrap().started, landing);
        assert!(
            !s.presentation_frame
                .as_ref()
                .unwrap()
                .elements
                .iter()
                .any(|e| e.id == "first-content" || e.id == "outside")
        );

        // The destination is Glide, but navigating back targets a Cut and starts its intro now.
        let back_at = landing + secs(0.2);
        s.present_go_at(0, back_at);
        assert_eq!(s.presentation_intro.as_ref().unwrap().started, back_at);
        assert_eq!(s.slideshow.as_ref().unwrap().landed, back_at);
        let slide = s.presentation_intro_cache.get(&0).unwrap();
        let expected = slide.plan.moment(&slide.source, 0.0, slide.show_tip);
        assert_eq!(
            s.presentation_frame.as_ref(),
            Some(&expected),
            "a cut starts the first slide's own replay frame immediately"
        );
    }

    #[test]
    fn initial_short_intro_starts_only_after_glide_and_gets_a_full_hold() {
        let mut s = intro_scene_deck();
        s.store.document.elements[0]
            .scene
            .as_mut()
            .unwrap()
            .transition = Transition::Glide;
        enable_intro(&mut s, 0.5, 2.0); // 0.25s target is safely clamped to 0.35s.
        s.start_presenting(&mut Tx::default());
        let active = s.presentation_intro.as_ref().unwrap();
        let landed = s.slideshow.as_ref().unwrap().landed;
        assert_eq!(active.started, landed);
        let duration = s.presentation_intro_cache[&0].duration.as_secs_f32();
        assert!(
            (duration - 0.35).abs() < 1e-6,
            "effective intro duration: {duration}"
        );
        assert!(
            s.presentation_frame.as_ref().unwrap().elements.is_empty(),
            "initial glide must not reveal finished destination content"
        );
        s.tick_presentation(landed - Duration::from_millis(1));
        assert!(s.presentation_intro.is_some());
        assert!(s.presentation_frame.as_ref().unwrap().elements.is_empty());
        s.tick_presentation(landed);
        assert!(s.presentation_intro.is_some());
        s.tick_presentation(landed + secs(0.349));
        assert!(s.presentation_intro.is_some());
        let finished = landed + secs(0.35);
        s.tick_presentation(finished);
        assert!(s.presentation_intro.is_none());
        assert_eq!(s.slideshow.as_ref().unwrap().wait_from, Some(finished));
        assert_eq!(s.deadline(), Some(finished + s.slide_wait(0)));
    }

    #[test]
    fn navigating_during_glide_keeps_the_current_frame_and_resets_the_landing_deadline() {
        let mut s = intro_scene_deck();
        enable_intro(&mut s, 2.0, 1.0);
        s.start_presenting(&mut Tx::default());
        let t = s.presentation_intro.as_ref().unwrap().started + secs(0.1);
        s.present_go_at(1, t);
        let second_landing = s.slideshow.as_ref().unwrap().landed;
        let carried = s.presentation_frame.clone().unwrap();
        let interrupted = t + secs(0.2);
        s.present_go_at(0, interrupted);
        assert_eq!(s.slideshow.as_ref().unwrap().landed, interrupted);
        assert_eq!(s.presentation_intro.as_ref().unwrap().started, interrupted);
        assert_eq!(
            s.presentation_frame.as_ref(),
            Some(&carried),
            "interrupting a glide retains the exact current replay frame"
        );
        assert!(second_landing > interrupted);
    }

    #[test]
    fn a_second_navigation_interrupts_a_glide_and_reschedules_intro_at_the_new_landing() {
        let mut a = scene("a", 1, 0.0, 0.0, None, Transition::Cut);
        let b = scene("b", 2, 400.0, 0.0, None, Transition::Glide);
        let c = scene("c", 3, 800.0, 0.0, None, Transition::Glide);
        a.scene.as_mut().unwrap().show_for = Some(2.0);
        let mut s = state();
        s.store = Store::new(Document {
            elements: vec![
                a,
                rect_at("one", 20.0, 20.0),
                b,
                rect_at("two", 420.0, 20.0),
                c,
                rect_at("three", 820.0, 20.0),
            ],
            ..Default::default()
        })
        .unwrap();
        enable_intro(&mut s, 0.5, 2.0);
        s.start_presenting(&mut Tx::default());
        let t = s.presentation_intro.as_ref().unwrap().started + secs(0.1);
        s.present_go_at(1, t);
        let first_landing = s.slideshow.as_ref().unwrap().landed;
        let carried = s.presentation_frame.clone().unwrap();
        let interrupted = t + secs(0.2);
        s.present_go_at(2, interrupted);
        let second_landing = interrupted + super::MOVE;
        assert_eq!(
            s.presentation_intro.as_ref().unwrap().started,
            second_landing
        );
        s.tick_presentation(first_landing);
        assert_eq!(
            s.presentation_intro.as_ref().unwrap().started,
            second_landing,
            "the cancelled visit cannot start its intro"
        );
        assert_eq!(s.presentation_frame.as_ref(), Some(&carried));
        s.tick_presentation(second_landing);
        assert!(
            !s.presentation_frame
                .as_ref()
                .unwrap()
                .elements
                .iter()
                .any(|e| e.id == "one" || e.id == "two")
        );
        assert!(
            s.presentation_intro_cache[&2]
                .source
                .elements
                .iter()
                .any(|e| e.id == "three")
        );
    }

    #[test]
    fn empty_slides_skip_intro_and_one_slide_loop_replays_intro_each_visit() {
        let mut empty = state();
        empty.store = Store::new(Document {
            elements: vec![scene("empty", 1, 0.0, 0.0, None, Transition::Cut)],
            ..Default::default()
        })
        .unwrap();
        enable_intro(&mut empty, 1.0, 1.0);
        empty.start_presenting(&mut Tx::default());
        assert!(empty.presentation_intro.is_none());
        assert!(empty.presentation_frame.is_none());
        assert!(
            empty.tick_presentation(Instant::now()).wake.is_some(),
            "empty slides retain the ordinary show_for clock"
        );

        let mut looped = intro_scene_deck();
        looped
            .store
            .document
            .elements
            .retain(|e| e.id == "a" || e.id == "first-content");
        enable_intro(&mut looped, 0.5, 1.0);
        looped.store.document.meta.slides.as_mut().unwrap().looping = true;
        looped.start_presenting(&mut Tx::default());
        let started = looped.presentation_intro.as_ref().unwrap().started;
        let cached_plan = &looped.presentation_intro_cache[&0].plan as *const _;
        looped.tick_presentation(started + secs(0.5));
        let hold_started = looped.slideshow.as_ref().unwrap().wait_from.unwrap();
        let hold_duration = looped.slide_wait(0);
        looped.tick_presentation(hold_started + hold_duration);
        assert_eq!(looped.slideshow.as_ref().unwrap().slide, 0);
        assert!(
            looped.presentation_intro.is_some(),
            "loop starts a fresh intro"
        );
        assert_eq!(
            looped.presentation_intro.as_ref().unwrap().started,
            hold_started + hold_duration
        );
        assert_eq!(
            &looped.presentation_intro_cache[&0].plan as *const _, cached_plan,
            "a loop reuses its prebuilt ReplayPlan"
        );
    }

    #[test]
    fn disabled_intro_keeps_the_existing_full_slide_render_and_clock() {
        let mut s = intro_scene_deck();
        s.store.document.meta.slides = Some(SlideSettings {
            auto_advance: true,
            show_for: Some(2.0),
            ..Default::default()
        });
        s.start_presenting(&mut Tx::default());
        assert!(s.presentation_intro.is_none());
        assert!(s.presentation_frame.is_none());
        assert_eq!(s.slideshow.as_ref().unwrap().wait_from, Some(landed(&s)));
    }

    #[test]
    fn exiting_during_intro_discards_the_transient_plan_and_frame() {
        let mut s = intro_scene_deck();
        enable_intro(&mut s, 3.0, 1.0);
        s.start_presenting(&mut Tx::default());
        assert!(s.presentation_intro.is_some());
        assert!(s.presentation_frame.is_some());
        s.stop_presenting(&mut Tx::default());
        assert!(s.presentation_intro.is_none());
        assert!(s.presentation_frame.is_none());
        assert!(!s.presenting());
    }

    #[test]
    fn manual_r_uses_the_saved_intro_speed_and_cancels_the_transient_intro() {
        let mut s = intro_scene_deck();
        let original_view = crate::scene::Viewport {
            pan_x: -321.0,
            pan_y: 87.0,
            zoom: 1.75,
        };
        s.store.document.viewport = original_view.clone();
        enable_intro(&mut s, 3.0, 2.0);
        s.start_presenting(&mut Tx::default());
        assert!(s.presentation_intro.is_some());
        s.replay_slide();
        assert!(s.presentation_intro.is_none());
        assert!(s.presentation_frame.is_none());
        assert_eq!(
            s.replay_bar.as_ref().unwrap().speed,
            super::super::Speed::Two
        );
        assert!(s.replay_bar.as_ref().unwrap().show_tip);
        assert_eq!(s.modal, Modal::Replay);
        s.close_replay();
        assert_eq!(
            s.store.document.viewport, original_view,
            "closing manual R restores the editor camera"
        );
    }

    #[test]
    fn manual_r_honors_saved_hidden_pencil() {
        let mut s = intro_scene_deck();
        enable_intro(&mut s, 3.0, 1.0);
        s.store.document.meta.slides.as_mut().unwrap().intro_pencil = false;
        s.start_presenting(&mut Tx::default());
        s.replay_slide();
        assert!(!s.replay_bar.as_ref().unwrap().show_tip);
    }

    #[test]
    fn default_intro_pencil_toggle_flips_from_its_true_legacy_default() {
        let mut s = state();
        assert!(s.store.document.meta.slides.is_none());
        s.toggle_slide_intro_pencil();
        assert!(!s.store.document.meta.slides.as_ref().unwrap().intro_pencil);
        s.toggle_slide_intro_pencil();
        assert!(s.store.document.meta.slides.as_ref().unwrap().intro_pencil);
    }

    #[test]
    fn presentation_is_not_busy_while_only_waiting() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 10.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        assert!(!s.presentation_busy(land0 + secs(5.0)));
        assert!(s.presentation_busy(land0), "the glide is still moving");
    }

    #[test]
    fn the_tick_asks_to_be_woken_for_the_time_remaining() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 2.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        assert_eq!(s.tick_presentation(land0).wake, Some(secs(2.0)));
        assert_eq!(s.tick_presentation(land0 + secs(0.5)).wake, Some(secs(1.5)));
        let progress = s.hud_clock(land0 + secs(0.5)).unwrap().progress.unwrap();
        assert!((progress - 0.75).abs() < 0.001, "{progress}");

        // A paused clock asks for nothing.
        s.pause_at(land0 + secs(0.5));
        assert_eq!(s.tick_presentation(land0 + secs(1.0)).wake, None);
    }

    #[test]
    fn setting_present_controls_is_one_undo_step_saved_in_the_drawing_and_refused_mid_gesture() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let before = s.store.document.clone();
        let revision = s.store.revision;
        s.set_present_controls(crate::scene::PresentControls::Pages);
        assert_eq!(s.store.revision, revision + 1);
        let saved = serde_json::to_string(&s.store.document).unwrap();
        assert!(saved.contains("\"controls\":\"pages\""), "{saved}");

        assert!(s.store.undo());
        assert_eq!(s.store.document, before);

        let revision = s.store.revision;
        s.modal = Modal::Settings;
        s.set_present_controls(crate::scene::PresentControls::None);
        assert_eq!(s.store.revision, revision, "refused while a dialog is open");
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn toggling_auto_advance_is_one_undo_step_and_saved_in_the_drawing() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let before = s.store.document.clone();
        let revision = s.store.revision;
        s.toggle_auto_advance();
        assert_eq!(s.store.revision, revision + 1);
        assert!(s.store.document.meta.slides.as_ref().unwrap().auto_advance);
        let saved = serde_json::to_string(&s.store.document).unwrap();
        assert!(saved.contains("\"auto_advance\":true"), "{saved}");

        assert!(s.store.undo());
        assert_eq!(s.store.document, before);
        assert!(
            !s.store
                .document
                .meta
                .slides
                .as_ref()
                .is_some_and(|x| x.auto_advance)
        );
    }

    #[test]
    fn play_turns_auto_advance_on_while_presenting_as_one_step() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        assert!(s.slideshow.as_ref().unwrap().wait_from.is_none());
        let revision = s.store.revision;
        s.toggle_pause();
        assert_eq!(s.store.revision, revision + 1);
        assert!(s.store.document.meta.slides.as_ref().unwrap().auto_advance);
        let p = s.slideshow.as_ref().unwrap();
        assert!(p.wait_from.is_some(), "playing starts the clock");
        assert!(!p.paused);
    }

    #[test]
    fn the_slide_time_steps_by_half_seconds_then_whole_seconds() {
        assert_eq!(super::stepped_show_for(5.0, true), 6.0);
        assert_eq!(super::stepped_show_for(6.0, false), 5.0);
        assert_eq!(super::stepped_show_for(2.0, true), 3.0);
        assert_eq!(super::stepped_show_for(2.0, false), 1.5);
        assert_eq!(super::stepped_show_for(1.5, true), 2.0);
        assert_eq!(super::stepped_show_for(1.5, false), 1.0);
        assert_eq!(super::stepped_show_for(0.5, false), 0.5, "clamped at 0.5");
        assert_eq!(
            super::stepped_show_for(120.0, true),
            120.0,
            "clamped at 120"
        );
    }

    #[test]
    fn the_hud_time_follows_the_current_slide_and_steps_its_own_time_or_the_default() {
        let mut s = scene_deck(vec![
            scene("a", 1, 0.0, 0.0, None, Transition::Glide),
            scene("b", 2, 400.0, 0.0, None, Transition::Glide),
        ]);
        s.store.document.elements[0]
            .scene
            .as_mut()
            .unwrap()
            .show_for = Some(8.0);
        auto(&mut s, 5.0, false);
        s.start_presenting(&mut Tx::default());

        // Slide 1 sets its own 8 s: the HUD says so, and − / + change that scene only.
        let hud = s.hud_clock(Instant::now()).unwrap();
        assert_eq!((hud.seconds, hud.own_time), (8.0, true));
        let revision = s.store.revision;
        s.step_slide_time(true);
        assert_eq!(s.store.revision, revision + 1, "one undo step");
        let doc = &s.store.document;
        assert_eq!(doc.elements[0].scene.as_ref().unwrap().show_for, Some(9.0));
        assert_eq!(doc.meta.slides.as_ref().unwrap().show_for, Some(5.0));
        assert_eq!(s.slide_wait(0), secs(9.0), "the clock uses the new time");

        // Slide 2 has no time of its own: the HUD shows the drawing default, and − / + change it.
        s.present_go(1);
        let hud = s.hud_clock(Instant::now()).unwrap();
        assert_eq!((hud.seconds, hud.own_time), (5.0, false));
        s.step_slide_time(false);
        let doc = &s.store.document;
        assert_eq!(doc.meta.slides.as_ref().unwrap().show_for, Some(4.0));
        assert_eq!(doc.elements[1].scene.as_ref().unwrap().show_for, None);
        assert_eq!(doc.elements[0].scene.as_ref().unwrap().show_for, Some(9.0));
    }

    #[test]
    fn speaker_notes_are_private_until_the_presenter_shows_them() {
        let mut a = scene("a", 1, 0.0, 0.0, None, Transition::Glide);
        a.scene.as_mut().unwrap().notes = Some("Tell the funding story".into());
        let mut s = scene_deck(vec![a, scene("b", 2, 400.0, 0.0, None, Transition::Glide)]);
        // Default: hidden, even though the slide has notes and the HUD reports them.
        s.start_presenting(&mut Tx::default());
        assert!(!s.presenting_notes_shown());
        assert_eq!(
            s.current_slide_notes().as_deref(),
            Some("Tell the funding story")
        );
        let hud = s.hud_clock(Instant::now()).unwrap();
        assert!(!hud.show_notes && hud.has_notes);
        // N shows them for this presentation only; nothing is saved or undone.
        let revision = s.store.revision;
        s.present_key(&key(Key::Text("n".into())));
        assert!(s.presenting_notes_shown());
        assert_eq!(s.store.revision, revision);
        assert!(!s.saved_show_notes());
        s.present_key(&key(Key::Text("N".into())));
        assert!(!s.presenting_notes_shown());
        s.stop_presenting(&mut Tx::default());
        // The saved default makes the next presentation start showing them.
        s.toggle_show_notes();
        assert!(s.saved_show_notes());
        s.start_presenting(&mut Tx::default());
        assert!(s.presenting_notes_shown());
        // Slide 2 has no notes: nothing to show, and the HUD says so.
        s.present_next();
        assert_eq!(s.current_slide_notes(), None);
        assert!(!s.hud_clock(Instant::now()).unwrap().has_notes);
    }

    #[test]
    fn the_end_of_the_show_stays_on_screen_until_the_person_moves_on() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 1.0, false);
        s.start_presenting(&mut Tx::default());
        let land0 = landed(&s);
        s.tick_presentation(land0 + secs(1.0));
        let land1 = landed(&s);
        s.tick_presentation(land1 + secs(1.0));
        assert!(s.hud_clock(land1).unwrap().ended);

        // Long after the end the HUD is still fully shown, and nothing keeps frames coming.
        let later = Instant::now() + secs(10.0);
        assert_eq!(s.hud_alpha(later), Some(1.0));
        assert!(!s.presentation_busy(later));

        // Moving on at the last slide changes nothing: the end stays.
        s.present_key(&key(Key::Right));
        s.present_next();
        assert!(s.hud_clock(later).unwrap().ended);
        assert_eq!(s.hud_alpha(later), Some(1.0));

        // Going back to another slide ends the end, and the HUD fades again.
        s.present_key(&key(Key::Left));
        assert_eq!(index_of(&s), 0);
        assert!(!s.hud_clock(later).unwrap().ended);
        assert_eq!(s.hud_alpha(later), None);
    }

    /// Presses H, the presenter bar key.
    fn press_h(s: &mut AppState) {
        s.present_key(&key(Key::Text("h".into())));
    }

    #[test]
    fn h_cycles_the_presenter_bar_for_this_presentation_only() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        let before = s.store.document.clone();
        let revision = s.store.revision;
        let shown = |s: &AppState| s.slideshow.as_ref().unwrap().controls;
        assert_eq!(shown(&s), PresentControls::Full);
        for expected in [
            PresentControls::Pages,
            PresentControls::None,
            PresentControls::Full,
        ] {
            press_h(&mut s);
            assert_eq!(shown(&s), expected);
        }
        s.present_key(&key(Key::Text("H".into())));
        assert_eq!(shown(&s), PresentControls::Pages, "capital H cycles too");
        assert_eq!(s.store.revision, revision, "no undo step");
        assert_eq!(s.store.document, before, "the drawing keeps its saved bar");
    }

    #[test]
    fn a_presentation_starts_in_the_drawings_saved_bar_and_moves_keep_it() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.store.document.meta.slides = Some(SlideSettings {
            controls: PresentControls::Pages,
            ..Default::default()
        });
        s.start_presenting(&mut Tx::default());
        assert_eq!(
            s.slideshow.as_ref().unwrap().controls,
            PresentControls::Pages
        );
        s.present_next();
        assert_eq!(index_of(&s), 1);
        assert_eq!(
            s.slideshow.as_ref().unwrap().controls,
            PresentControls::Pages
        );
    }

    #[test]
    fn a_presentation_saved_hidden_starts_with_the_hint_once() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.store.document.meta.slides = Some(SlideSettings {
            controls: PresentControls::None,
            ..Default::default()
        });
        s.start_presenting(&mut Tx::default());
        let now = Instant::now();
        assert!(s.hud_alpha(now).is_none());
        assert_eq!(s.hidden_hint_alpha(now), Some(1.0));
        assert_eq!(s.hidden_hint_alpha(now + super::HUD_SHOWN), None);
    }

    #[test]
    fn cycling_to_hidden_shows_a_hint_that_fades_and_then_the_presentation_rests() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        assert_eq!(s.hidden_hint_alpha(Instant::now()), None, "shown: no hint");
        press_h(&mut s);
        press_h(&mut s);
        let at = s
            .slideshow
            .as_ref()
            .unwrap()
            .hidden_hint_at
            .expect("the hint starts");
        assert_eq!(s.hidden_hint_alpha(at), Some(1.0));
        assert_eq!(s.hidden_hint_alpha(at + super::HUD_SHOWN), None);
        assert!(
            s.presentation_busy(at + secs(1.0)),
            "the hint fades with frames"
        );
        assert!(
            !s.presentation_busy(at + super::HUD_SHOWN + secs(1.0)),
            "and once it has faded, nothing keeps frames coming"
        );
        // Showing the bar again clears the hint at once.
        press_h(&mut s);
        assert_eq!(s.hidden_hint_alpha(at), None);
    }

    #[test]
    fn hidden_draws_no_hud_and_a_pointer_move_does_not_wake_it() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        s.start_presenting(&mut Tx::default());
        press_h(&mut s);
        press_h(&mut s);
        assert_eq!(
            s.slideshow.as_ref().unwrap().controls,
            PresentControls::None
        );
        assert!(s.hud_alpha(Instant::now()).is_none());

        let stale = Instant::now() - Duration::from_secs(4);
        s.slideshow.as_mut().unwrap().hud_at = Some(stale);
        s.present_pointer_move(100.0, 100.0);
        assert_eq!(s.slideshow.as_ref().unwrap().hud_at, Some(stale));
        assert!(s.hud_alpha(Instant::now()).is_none());
    }

    #[test]
    fn hidden_draws_no_end_card_when_the_show_ends() {
        let mut s = deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        auto(&mut s, 1.0, false);
        s.start_presenting(&mut Tx::default());
        press_h(&mut s);
        press_h(&mut s);
        let land0 = landed(&s);
        s.tick_presentation(land0 + secs(1.0));
        let land1 = landed(&s);
        s.tick_presentation(land1 + secs(1.0));
        assert!(s.hud_clock(land1).unwrap().ended, "the show ended");
        assert_eq!(s.hud_alpha(land1), None, "no end card while hidden");
        assert_eq!(s.hud_alpha(land1 + secs(10.0)), None);
    }

    #[test]
    fn a_click_where_the_hud_would_be_advances_while_hidden() {
        let mut rt = rt_for(deck(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]));
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        rt.key(key(Key::Text("h".into())));
        rt.key(key(Key::Text("h".into())));
        rt.frame(0.016);
        assert!(
            rt.state
                .slideshow
                .as_ref()
                .unwrap()
                .hud_rect
                .get()
                .is_none(),
            "no HUD is laid out to block the click"
        );
        // Bottom centre of the 1200 x 800 window, where the full HUD would sit.
        rt.pointer_down(600.0, 760.0);
        rt.frame(0.016);
        rt.pointer_up(600.0, 760.0);
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 1);
    }
}

#[cfg(test)]
mod flow_tests {
    use super::*;
    use crate::app::tests::{rt_for, state};
    use crate::scene::{
        Document, Element, Flow, FlowLook, PresentControls, SceneSettings, SlideSettings, Store,
        Transition,
    };
    use rune::Tx;

    fn flow_scene(id: &str, order: u32, x: f32) -> Element {
        let mut e = Element::new("scene", x, 0.0);
        e.id = id.into();
        (e.w, e.h) = (400.0, 260.0);
        e.scene = Some(SceneSettings {
            order,
            hold: None,
            speed: None,
            transition: Transition::Cut,
            show_for: None,
            notes: None,
            narration: None,
        });
        e
    }

    fn flowing_deck() -> AppState {
        let mut s = state();
        let mut a = Element::new("rect", 40.0, 80.0);
        a.id = "a".into();
        (a.w, a.h) = (120.0, 70.0);
        let mut b = Element::new("rect", 300.0, 80.0);
        b.id = "b".into();
        (b.w, b.h) = (120.0, 70.0);
        let mut arrow = Element::new("arrow", 160.0, 115.0);
        arrow.id = "flow".into();
        (arrow.w, arrow.h) = (140.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [140.0, 0.0]];
        arrow.style.flow = Some(Flow {
            look: FlowLook::Comet,
            scenes: vec!["s2".into()],
            delay: 0.5,
            ..Flow::default()
        });
        let doc = Document {
            elements: vec![
                flow_scene("s1", 1, 0.0),
                flow_scene("s2", 2, 600.0),
                a,
                b,
                arrow,
            ],
            ..Default::default()
        };
        s.store = Store::new(doc).unwrap();
        s.canvas_size = [1200.0, 800.0];
        s
    }

    #[test]
    fn presentation_flow_waits_for_its_scene_and_delay() {
        let mut s = flowing_deck();
        s.store.document.meta.slides = Some(SlideSettings {
            auto_advance: false,
            controls: PresentControls::None,
            ..Default::default()
        });
        // Start on the second scene, whose id the flow names.
        s.start_presenting_at(1, &mut Tx::default());
        let now = s.slideshow.as_ref().unwrap().started;
        // The HUD is not what this test measures.
        let presenting = s.slideshow.as_mut().unwrap();
        presenting.hud_at = None;
        presenting.hidden_hint_at = None;
        presenting.landed = now;
        let before = s.tick_presentation(now + Duration::from_millis(250));
        assert!(!s.presentation_busy(now + Duration::from_millis(250)));
        let wait = before.wake.expect("the delayed flow wakes when it starts");
        assert!((wait.as_secs_f32() - 0.25).abs() < 0.02, "wake in {wait:?}");
        let during = s.tick_presentation(now + Duration::from_millis(600));
        assert!(
            s.presentation_busy(now + Duration::from_millis(600)),
            "the running flow keeps frames coming"
        );
        assert_eq!(during.wake, Some(Duration::from_millis(33)));
        let frame = s
            .presentation_flow_frame(now + Duration::from_millis(600))
            .expect("a presentation draws on its flow clock");
        let flow = s.store.document.elements[4].style.flow.as_ref().unwrap();
        let local = crate::flow::flow_time(flow, &frame.clock, frame.seconds);
        assert!(
            local.is_some_and(|seconds| (seconds - 0.1).abs() < 0.05),
            "scene 2 started at 0 and delay 0.5 leaves 0.1s: {local:?}"
        );
        // Moving to the first scene stops that flow.
        s.present_go(0);
        let left = s.slideshow.as_ref().unwrap().started;
        s.slideshow.as_mut().unwrap().hud_at = None;
        s.slideshow.as_mut().unwrap().hidden_hint_at = None;
        s.slideshow.as_mut().unwrap().landed = left;
        assert!(
            !s.presentation_busy(left + Duration::from_millis(800)),
            "the flow only runs in its scene"
        );
    }

    #[test]
    fn animate_flow_off_freezes_presentation_flows_and_stops_waking() {
        let mut s = flowing_deck();
        s.settings.animate_flow = false;
        s.store.document.meta.slides = Some(SlideSettings {
            auto_advance: false,
            controls: PresentControls::None,
            ..Default::default()
        });
        s.start_presenting_at(1, &mut Tx::default());
        let now = s.slideshow.as_ref().unwrap().started;
        {
            let presenting = s.slideshow.as_mut().unwrap();
            presenting.hud_at = None;
            presenting.hidden_hint_at = None;
            presenting.landed = now;
        }
        let early = s.tick_presentation(now + Duration::from_millis(250));
        assert_eq!(early.wake, None, "no flow wake while animation is off");
        assert!(!s.presentation_busy(now + Duration::from_millis(250)));
        let frame_at = |t: Instant| {
            let frame = s
                .presentation_flow_frame(t)
                .expect("a frozen presentation still draws its flows");
            let flow = s.store.document.elements[4].style.flow.as_ref().unwrap();
            let local = crate::flow::flow_time(flow, &frame.clock, frame.seconds);
            (frame.seconds, local)
        };
        let a = frame_at(now + Duration::from_millis(600));
        let b = frame_at(now + Duration::from_millis(1600));
        assert_eq!(a.0, b.0, "the presentation flow clock stays frozen");
        assert_eq!(a.1, b.1);
        assert!(
            a.1.is_some_and(|seconds| seconds >= 0.0),
            "the scene's delayed flow is still drawn at a fixed phase: {a:?}"
        );
        let later = s.tick_presentation(now + Duration::from_millis(600));
        assert_eq!(later.wake, None, "a frozen flow never asks for frames");
        assert!(!s.presentation_busy(now + Duration::from_millis(600)));
        // Turning the setting back on resumes the same presentation animation.
        s.set_animate_flow(true);
        assert!(s.presentation_busy(now + Duration::from_millis(600)));
        let running = s.tick_presentation(now + Duration::from_millis(600));
        assert_eq!(running.wake, Some(Duration::from_millis(33)));
    }

    #[test]
    fn animate_flow_off_does_not_stop_live_replay_flow() {
        let mut s = flowing_deck();
        s.settings.animate_flow = false;
        s.open_replay();
        let viewport = s.store.document.viewport.clone();
        let context = s.render_context(&viewport, [1200.0, 800.0], false);
        assert!(
            context.flow.is_some(),
            "the live replay keeps its flow clock even when the editor and presentations are still"
        );
    }

    #[test]
    fn still_window_child_turns_off_the_editor_flow_overlay() {
        let mut editor = flowing_deck();
        editor.snapshot_only = false;
        let viewport = editor.store.document.viewport.clone();
        let context = editor.render_context(&viewport, [1200.0, 800.0], false);
        let frame = context.flow.expect("the editor keeps its flow frame");
        assert!(matches!(frame.clock, crate::flow::FlowClock::Always));
        let rt = rt_for(editor);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("flow-overlay")),
            "the editor still draws its flowing overlay"
        );

        let mut still = flowing_deck();
        still.headless.replay_flow = false;
        let viewport = still.store.document.viewport.clone();
        assert!(
            still
                .render_context(&viewport, [1200.0, 800.0], false)
                .flow
                .is_none(),
            "a still window child has no flow frame"
        );
        let rt = rt_for(still);
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("flow-overlay")),
            "the still window child drew flow particles"
        );
    }

    #[test]
    fn editor_flow_off_stops_waking_and_holds_a_fixed_phase() {
        let mut s = flowing_deck();
        s.settings.animate_flow = false;
        s.flow.last_activity = Instant::now();
        let mut rt = rt_for(s);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("flow-overlay")),
            "the flowing particles stay drawn while still"
        );
        let base = Instant::now();
        let first = rt.state.editor_flow_seconds(base);
        let later = rt.state.editor_flow_seconds(base + Duration::from_secs(5));
        assert_eq!(first, later, "the editor flow phase stays frozen");
        let mut tx = Tx::default();
        assert!(
            !rt.state.tick_editor_flow(Instant::now(), &mut tx),
            "animation off does not schedule editor flow frames"
        );
        rt.frame(0.02);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("flow-overlay")),
            "the overlay is still drawn after a redraw"
        );
        // Turning it on again resumes from the frozen phase instead of jumping.
        rt.state.set_animate_flow(true);
        let now = Instant::now();
        let resumed = rt
            .state
            .editor_flow_seconds(now + Duration::from_millis(100));
        assert!(
            (resumed - (later + 0.1)).abs() < 0.05,
            "resumed from {later} to {resumed}"
        );
        let mut awake = Tx::default();
        assert!(rt.state.tick_editor_flow(Instant::now(), &mut awake));
    }

    #[test]
    fn editor_flow_idle_freezes_at_one_phase_and_resumes_from_it() {
        let mut s = flowing_deck();
        s.settings.animate_flow = true;
        let now = Instant::now();
        s.flow.clock_start = now - Duration::from_secs(10);
        s.flow.last_activity = now - Duration::from_secs(65);
        let frozen = s.editor_flow_seconds(now);
        assert!(
            (frozen - 5.0).abs() < 0.05,
            "frozen where idle began, 5s into the clock: {frozen}"
        );
        assert_eq!(frozen, s.editor_flow_seconds(now + Duration::from_secs(5)));
        s.flow.last_activity = Instant::now() - Duration::from_secs(65);
        s.note_flow_activity();
        let after = s.editor_flow_seconds(Instant::now() + Duration::from_millis(100));
        assert!(
            (after - (frozen + 0.1)).abs() < 0.1,
            "input resumes from the frozen phase: {after} vs {frozen}"
        );
    }

    #[test]
    fn editor_flow_animates_and_freezes_when_idle() {
        let mut s = flowing_deck();
        s.settings.animate_flow = true;
        s.flow.last_activity = Instant::now();
        let mut rt = rt_for(s);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("flow-overlay")),
            "the editor draws the flow overlay"
        );
        let tile_keys = rt.state.tiles.slice_keys();
        let tile_gen = rt.state.tiles.content_gen();
        let mut tx = Tx::default();
        assert!(
            crate::app::poll(&mut rt.state, 0.0, &mut tx),
            "an active flow wakes the poll for a frame"
        );
        rt.frame(1.0 / 30.0);
        assert_eq!(
            rt.state.tiles.slice_keys(),
            tile_keys,
            "animating flow never changes a tile key"
        );
        assert_eq!(rt.state.tiles.content_gen(), tile_gen);
        // Panning and zooming hide the overlay without rebuilding tiles.
        rt.state.space_held = true;
        rt.state.space_pan = Some([0.0, 0.0]);
        let mut pan = Tx::default();
        assert!(crate::app::poll(&mut rt.state, 0.0, &mut pan));
        assert_eq!(rt.state.flow.opacity.get(), 0.0);
        rt.state.space_pan = None;
        rt.state.space_held = false;
        let mut settled = Tx::default();
        assert!(crate::app::poll(&mut rt.state, 0.0, &mut settled));
        assert_eq!(rt.state.flow.opacity.get(), 1.0);
        rt.state.flow.last_activity = Instant::now() - Duration::from_secs(61);
        let mut idle = Tx::default();
        assert!(
            !crate::app::poll(&mut rt.state, 0.0, &mut idle),
            "after a minute of no input the flow stops asking for frames"
        );
        // The cache stays built, and the flow is still in view while idle.
        assert_eq!(rt.state.flow.cache.borrow().items.len(), 1);
        assert!(rt.state.flow_in_view());
        // Input resumes the clock and animation.
        rt.state.note_flow_activity();
        assert!(
            Instant::now().saturating_duration_since(rt.state.flow.last_activity)
                < Duration::from_secs(1)
        );
        let mut awake = Tx::default();
        assert!(crate::app::poll(&mut rt.state, 0.0, &mut awake));
    }
}

#[cfg(test)]
mod click_highlight_tests {
    use super::*;
    use crate::app::tests::{rect_at, rt_for};
    use crate::scene::{Bindings, Element, Flow, SlideSettings};
    use rune::{Key, KeyEvent, Mods};

    fn key(k: Key) -> KeyEvent {
        KeyEvent {
            key: k,
            mods: Mods::default(),
        }
    }

    fn index_of(s: &AppState) -> usize {
        s.slideshow.as_ref().expect("presenting").slide
    }

    fn deck(frames: &[(&str, f32, f32)]) -> AppState {
        let mut s = AppState::new();
        s.canvas_size = [1200.0, 800.0];
        for (id, x, y) in frames {
            let mut e = Element::new("frame", *x, *y);
            e.id = (*id).into();
            e.w = 300.0;
            e.h = 200.0;
            s.store.document.elements.push(e);
        }
        s
    }

    fn screen_of_world(s: &AppState, world: [f32; 2]) -> [f32; 2] {
        let v = s
            .presented_viewport(s.canvas_size, Instant::now())
            .expect("presenting viewport");
        [world[0] * v.zoom + v.pan_x, world[1] * v.zoom + v.pan_y]
    }

    fn click_world(rt: &mut rune::Runtime<AppState>, world: [f32; 2]) {
        let pt = screen_of_world(&rt.state, world);
        rt.pointer_down(pt[0], pt[1]);
        rt.pointer_up(pt[0], pt[1]);
        rt.frame(0.016);
    }

    fn two_slide_deck_with_boxes() -> AppState {
        let mut s = deck(&[("s1", 0.0, 0.0), ("s2", 400.0, 0.0)]);
        let mut b1 = rect_at("b1", 40.0, 40.0);
        b1.w = 100.0;
        b1.h = 60.0;
        b1.style.fill = "#ffffff".into();
        let mut b2 = rect_at("b2", 160.0, 40.0);
        b2.w = 100.0;
        b2.h = 60.0;
        b2.style.fill = "#ffffff".into();
        s.store.document.elements.push(b1);
        s.store.document.elements.push(b2);
        s
    }

    #[test]
    fn clicking_a_content_element_pulses_it_without_advancing() {
        let mut rt = rt_for(two_slide_deck_with_boxes());
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 0);

        // Default click_highlight is Pulse.
        click_world(&mut rt, [90.0, 70.0]);
        assert_eq!(index_of(&rt.state), 0, "clicking a box must not advance");
        let p = rt.state.slideshow.as_ref().unwrap();
        assert_eq!(p.highlights.len(), 1);
        assert_eq!(p.highlights[0].element_id, "b1");
        assert_eq!(p.highlights[0].style, super::HighlightStyle::Pulse);
        assert_eq!(p.highlight_samples.len(), 1);
        assert_eq!(
            p.highlight_samples[0].kind,
            crate::render::PresentationHighlightKind::Pulse
        );
    }

    #[test]
    fn clicking_empty_canvas_or_frame_still_advances() {
        let mut rt = rt_for(two_slide_deck_with_boxes());
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        assert_eq!(index_of(&rt.state), 0);

        // Click inside frame s1 away from both boxes.
        click_world(&mut rt, [10.0, 150.0]);
        assert_eq!(index_of(&rt.state), 1, "clicking frame background advances");
    }

    #[test]
    fn glow_mode_toggles_single_focus_and_pin_glow_keeps_multiple() {
        let mut s = two_slide_deck_with_boxes();
        s.set_click_highlight(crate::scene::ClickHighlight::Glow);
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);

        // Clicking b1 turns on Glow (+ entry Pulse).
        click_world(&mut rt, [90.0, 70.0]);
        let glows = |s: &AppState| -> Vec<String> {
            s.slideshow
                .as_ref()
                .unwrap()
                .highlights
                .iter()
                .filter(|h| h.style == super::HighlightStyle::Glow)
                .map(|h| h.element_id.clone())
                .collect()
        };
        assert_eq!(glows(&rt.state), vec!["b1"]);

        // Clicking b2 replaces b1's glow in Glow mode.
        click_world(&mut rt, [210.0, 70.0]);
        assert_eq!(glows(&rt.state), vec!["b2"]);

        // Clicking b2 again toggles its glow off.
        click_world(&mut rt, [210.0, 70.0]);
        assert!(glows(&rt.state).is_empty());

        // Switch to PinGlow via C key (Glow -> PinGlow).
        rt.key(key(Key::Text("c".into())));
        rt.frame(0.016);
        assert_eq!(
            rt.state.current_click_highlight(),
            crate::scene::ClickHighlight::PinGlow
        );
        click_world(&mut rt, [90.0, 70.0]);
        click_world(&mut rt, [210.0, 70.0]);
        let pinned = glows(&rt.state);
        assert_eq!(pinned, vec!["b1", "b2"], "PinGlow keeps multiple glows");

        // Shift+C clears all highlights.
        rt.key(KeyEvent {
            key: Key::Text("C".into()),
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        });
        rt.frame(0.016);
        assert!(rt.state.slideshow.as_ref().unwrap().highlights.is_empty());
    }

    #[test]
    fn advancing_a_slide_clears_ephemeral_highlights_and_never_dirties_document() {
        let mut rt = rt_for(two_slide_deck_with_boxes());
        let before = rt.state.store.document.clone();
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        click_world(&mut rt, [90.0, 70.0]);
        assert!(!rt.state.slideshow.as_ref().unwrap().highlights.is_empty());

        rt.state.present_next();
        let p = rt.state.slideshow.as_ref().unwrap();
        assert_eq!(p.slide, 1);
        assert!(p.highlights.is_empty());
        assert!(p.highlight_samples.is_empty());
        assert!(p.clicked_effects.is_empty());
        assert!(p.triggered_flows.is_empty());
        assert_eq!(rt.state.store.document, before, "document is never dirtied");
    }

    #[test]
    fn active_pulse_keeps_presentation_busy_until_it_finishes() {
        let mut rt = rt_for(two_slide_deck_with_boxes());
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        let start = Instant::now();
        click_world(&mut rt, [90.0, 70.0]);

        // Past HUD fade so only the pulse can keep it busy.
        let p = rt.state.slideshow.as_mut().unwrap();
        p.hud_at = Some(start - Duration::from_secs(10));
        p.moved_at = None;
        let mid = start + Duration::from_millis(200);
        assert!(rt.state.presentation_busy(mid));

        let done = start + super::PULSE_DURATION + Duration::from_millis(50);
        rt.state.tick_presentation(done);
        assert!(rt.state.slideshow.as_ref().unwrap().highlights.is_empty());
        assert!(!rt.state.presentation_busy(done));
    }

    #[test]
    fn click_highlight_holds_auto_advance_clock_like_laser() {
        let mut s = two_slide_deck_with_boxes();
        s.store.document.meta.slides = Some(SlideSettings {
            auto_advance: true,
            show_for: Some(5.0),
            ..Default::default()
        });
        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        click_world(&mut rt, [90.0, 70.0]);
        let click_at = rt.state.slideshow.as_ref().unwrap().highlight_at.unwrap();
        assert!(
            !rt.state.clock_wanted(click_at + Duration::from_millis(500)),
            "auto-advance clock held shortly after click highlight"
        );
        assert!(
            rt.state
                .clock_wanted(click_at + super::HIGHLIGHT_RESUME + Duration::from_millis(10)),
            "auto-advance clock resumes after HIGHLIGHT_RESUME"
        );
    }

    #[test]
    fn clicking_a_node_cascades_outgoing_flowing_connectors() {
        let mut s = two_slide_deck_with_boxes();
        let mut arrow = Element::new("arrow", 140.0, 70.0);
        arrow.id = "edge1".into();
        arrow.w = 20.0;
        arrow.h = 0.0;
        arrow.bindings = Some(Bindings {
            start_id: Some("b1".into()),
            end_id: Some("b2".into()),
            ..Default::default()
        });
        arrow.style.flow = Some(Flow::default());
        s.store.document.elements.push(arrow);

        let mut rt = rt_for(s);
        rt.key(key(Key::Function(5)));
        rt.frame(0.016);
        click_world(&mut rt, [90.0, 70.0]);
        let p = rt.state.slideshow.as_ref().unwrap();
        assert!(
            p.triggered_flows.contains_key("edge1"),
            "clicking b1 cascades outgoing flowing connector edge1"
        );
    }
}
