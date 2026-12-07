//! The camera for the interactive canvas.
//!
//! During a zoom gesture every element keeps the drawing it was made at, and the camera scales
//! those drawings to the live zoom, so a wheel step moves no drawing. The drawings are rebuilt at
//! the live zoom once the zoom has stayed put for a moment. Pan needs no camera: positions are
//! live already and drawings do not depend on them.
use rune::Live;
use std::cell::Cell;
use std::time::{Duration, Instant};

/// How long the zoom must stay put before the drawings are rebuilt at it.
pub const SETTLE: Duration = Duration::from_millis(150);

/// How many views in a row the zoom must be unchanged before the drawings are rebuilt. Counted in
/// views as well as time: a frame can take longer than `SETTLE` on a slow machine, and a time limit
/// alone would then rebuild the drawings on every step of a gesture.
const SETTLE_VIEWS: u32 = 2;

/// A zoom this many times away from the drawings' zoom rebuilds them at once, so a long gesture
/// never stretches a drawing far beyond the size it was made at.
const MAX_RATIO: f32 = 4.0;

/// The zoom the element drawings are made at, and the scale that takes them to the live zoom.
pub struct Camera {
    scale: Live<f32>,
    /// The zoom the element drawings are built at.
    draw_zoom: Cell<f32>,
    /// The zoom the window showed last.
    seen: Cell<f32>,
    /// When the zoom last changed.
    changed_at: Cell<Instant>,
    /// How many views in a row the zoom has been unchanged.
    still_views: Cell<u32>,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

impl Camera {
    pub fn new() -> Self {
        Self {
            scale: Live::new(1.0),
            draw_zoom: Cell::new(1.0),
            seen: Cell::new(1.0),
            changed_at: Cell::new(Instant::now()),
            still_views: Cell::new(0),
        }
    }

    /// Records the zoom the window shows. The drawings move to it once it has stayed put for
    /// `SETTLE_VIEWS` views and `SETTLE`, or at once when it has moved far; until then the
    /// drawings are scaled.
    pub fn sync(&self, zoom: f32, now: Instant) {
        let zoom = if zoom.is_finite() && zoom > 0.0 {
            zoom
        } else {
            1.0
        };
        if zoom != self.seen.get() {
            self.seen.set(zoom);
            self.changed_at.set(now);
            self.still_views.set(0);
        } else {
            self.still_views
                .set(self.still_views.get().saturating_add(1));
        }
        let drawn = self.draw_zoom.get();
        let still = self.still_views.get() >= SETTLE_VIEWS
            && now.saturating_duration_since(self.changed_at.get()) >= SETTLE;
        let far = zoom > drawn * MAX_RATIO || zoom < drawn / MAX_RATIO;
        if zoom != drawn && (still || far) {
            self.draw_zoom.set(zoom);
        }
        let _ = self.scale.set(zoom / self.draw_zoom.get());
    }

    /// Whether the drawings are being scaled to the live zoom, because the zoom has not settled
    /// yet.
    pub fn scaling(&self) -> bool {
        self.seen.get() != self.draw_zoom.get()
    }

    /// Whether the zoom has been still for `SETTLE` while the drawings are still scaled, so the
    /// window should draw again to settle them. Asked by the app's poll: a frame it wakes for is
    /// not a change of zoom, so it must not count as one.
    pub fn settle_due(&self, now: Instant) -> bool {
        self.scaling() && now.saturating_duration_since(self.changed_at.get()) >= SETTLE
    }

    /// The zoom the element drawings are built at.
    pub fn draw_zoom(&self) -> f32 {
        self.draw_zoom.get()
    }

    /// The scale the drawings are shown at: the live zoom over the drawing zoom.
    pub fn scale(&self) -> &Live<f32> {
        &self.scale
    }
}
