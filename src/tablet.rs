//! Verified, window-scoped stylus input: coherent position, pressure, tilt, tool and contact from a
//! single XInput2 device event.
//!
//! Why this replaced the previous reader: it selected **raw** motion on the X root (every device,
//! every window), picked the first device with a pressure axis — which on XWayland is the virtual
//! master pointer, not the physical `xwayland-tablet stylus` — and matched samples to stroke points
//! by ±40&nbsp;ms arrival-time proximity. Any pen movement near any window could be recorded and
//! mis-attached. None of that was coherent: a stroke point's position and its pressure came from two
//! unrelated event streams joined by guessing.
//!
//! This backend instead, once Rune creates the native window:
//!
//! * learns that window's X11 id from [`rune::WindowHandle::with_raw_handle`] (inert on Wayland and
//!   everywhere else — no X window, no backend),
//! * verifies devices by identity, never by order: a physical (slave/floating) pointer device that
//!   is enabled, named as a pen/stylus (or a pen eraser), and reports absolute X, Y and pressure
//!   valuators. Masters — including the virtual master a first-match scan used to pick — touchpads
//!   and mice never verify. Every verified device is kept; there is no first-device selection,
//! * selects XI2 `Motion`/`ButtonPress`/`ButtonRelease`/`Enter`/`Leave` **on that window only** for
//!   those device ids on its own X connection, and
//! * turns each source event into one [`StylusEvent`] carrying that event's own window-local
//!   position, server timestamp, pressure/tilt valuators, button state and modifiers, queued in
//!   server order for the gesture layer to consume. No root-wide recording, no arrival-time
//!   matching, no invented values: a missing valuator in an event's mask stays `None`.
//!
//! Auto-enable: the backend attaches when the window is created and activates only if at least one
//! device verifies (see [`attach`]); otherwise it is inert and mouse/touch routing is exactly as
//! before. `CRTALO_PRESSURE=0` (also `false`/`no`/`off`) is the kill switch; any other value, or
//! none, means automatic.
//!
//! Integration contract for the gesture layer (the owner of `src/app/gesture.rs`):
//!
//! * The gesture layer drains [`take_events`] on the UI thread: `drag_with` in `src/app/gesture.rs`
//!   calls `drain_stylus_events` first, before Rune's emulated `Drag` is handled. Events drain in
//!   source order; `seq` is monotonic across drains and `time_ms` is the X server timestamp of the
//!   source event.
//! * `x`/`y` are window-local **physical pixels**, exactly the `event_x`/`event_y` of the source
//!   XI2 event. Divide by the window scale (the same conversion Rune applies to reach `Drag`
//!   coordinates) and then through the camera, as the existing `Drag` path does.
//! * A pen stroke is driven coherently from this stream alone: `Press{button:1}` (tip) starts it
//!   with that event's pressure, `Motion` continues it, `Release{button:1}` ends it; an eraser-tool
//!   press starts an erase. Do not also record points from the emulated pointer `Drag` Rune delivers
//!   for the same stylus — that duplicate is the false stroke this design exists to avoid. While a
//!   stylus stroke from this stream is active, ignore `Drag` points; non-stylus drags (mouse,
//!   touch) never appear here and keep today's routing untouched.
//! * `contact` is true when the tip is down in that event; for `Press`/`Release` of button 1 the
//!   transition itself is authoritative (XI2 masks carry pre-event state), otherwise primary
//!   button held or pressure above zero.
//! * Current status: the gesture layer consumes the queued events in `drain_stylus_events`
//!   (`src/app/gesture.rs`): a tip press starts a pen stroke, motion continues it and release ends
//!   it, each point taking that event's own pressure and tilt when pen pressure is on
//!   (`pen_pressure`). The eraser end works through `eraser_down()` and starts an erase. Nothing
//!   guesses pressure or tilt from arrival times: the old timestamp-matching shim is gone.
//!
//! The queue is bounded (`QUEUE_CAPACITY`, oldest dropped and counted): an undrained backend
//! never grows without bound; `dropped_events()` reports how many stale hover events were shed.
//!
//! Native Wayland's tablet protocol remains a future goal (Rune's Wayland seat has no tablet
//! support); until then the XWayland path in `linux_backend` is the bridge, and this backend rides
//! on it unchanged.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// How many queued stylus events are kept when nobody drains them (e.g. no canvas gesture active).
/// Past this the oldest are dropped and counted in [`dropped_events`]; a stroke in progress drains
/// every frame, so the bound only eats stale hover motion.
const QUEUE_CAPACITY: usize = 2048;

// ---------- preferences -----------------------------------------------------

/// Whether the stylus backend may attach. Automatic unless the environment opts out with
/// `CRTALO_PRESSURE=0` (`false`/`no`/`off`, case-insensitive); activation still requires a verified
/// device on an X11 window. Always false off Linux, where no XInput2 reader exists.
pub fn enabled() -> bool {
    #[cfg(target_os = "linux")]
    {
        pressure_pref(std::env::var("CRTALO_PRESSURE").ok().as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pressure_pref;
        false
    }
}

/// The automatic rule, pure for testing: only an explicit opt-out disables.
fn pressure_pref(value: Option<&str>) -> bool {
    let value = value.map(str::trim).map(str::to_ascii_lowercase);
    !matches!(value.as_deref(), Some("0" | "false" | "no" | "off"))
}

// ---------- the coherent event ----------------------------------------------

/// Which end of the pen a verified device is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    /// The writing tip.
    Tip,
    /// The eraser end, its own physical device.
    Eraser,
}

/// What one source XI2 event says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StylusKind {
    /// The tool moved within the window (hover or contact, see `contact`).
    Motion,
    /// A button went down; `button` is the X11 button number (1 is the tip switch).
    Press { button: u32 },
    /// A button came up.
    Release { button: u32 },
    /// The tool entered the window.
    Enter,
    /// The tool left the window.
    Leave,
}

/// One verified stylus event, whole: position, pressure, tilt, tool and contact all read from the
/// same source XI2 event. `x`/`y` are window-local physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StylusEvent {
    /// Backend sequence number, assigned in source order; monotonic across drains.
    pub seq: u64,
    /// X server timestamp (milliseconds) of the source event.
    pub time_ms: u32,
    /// Physical source device id (`sourceid` of the XI2 event), never the virtual master.
    pub device_id: u16,
    /// Which end of the pen reported it.
    pub tool: ToolKind,
    /// What happened.
    pub kind: StylusKind,
    /// Window-local physical pixels (`event_x`/`event_y` of the source event).
    pub x: f64,
    pub y: f64,
    /// Normalised pressure 0..1 from this event's valuators, or `None` when its mask has none.
    pub pressure: Option<f32>,
    /// Normalised tilt −1..1 per axis from this event, only when both tilt axes are present.
    pub tilt: Option<[f32; 2]>,
    /// Whether the tip is touching in this event: primary button held, or pressure above zero.
    pub contact: bool,
    /// Effective modifier state of the source event (X11 keymask bits: Shift=1, Control=4, Mod1=8).
    pub mods: u32,
}

// ---------- queue -------------------------------------------------------------

static QUEUE: Mutex<VecDeque<StylusEvent>> = Mutex::new(VecDeque::new());
static DROPPED: AtomicU64 = AtomicU64::new(0);
static WAKER: Mutex<Option<crate::ai::SharedWake>> = Mutex::new(None);

/// Registers the UI waker so incoming XI2 events wake the window loop immediately.
pub fn set_waker(waker: crate::ai::SharedWake) {
    if let Ok(mut slot) = WAKER.lock() {
        *slot = Some(waker);
    }
}

#[cfg(target_os = "linux")]
fn wake_ui() {
    if let Ok(slot) = WAKER.try_lock()
        && let Some(waker) = slot.as_ref()
    {
        crate::ai::wake(waker);
    }
}
/// Whether the backend thread is running with at least one verified device selected.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Stop signal for the reader thread, set by [`detach`].
static STOP: AtomicBool = AtomicBool::new(false);
/// The X window the live reader is scoped to, or 0.
static WINDOW_ID: AtomicU32 = AtomicU32::new(0);
/// Reader generation: incremented on every detach/attach so a stale reader that wakes
/// late can never clobber the next generation's ACTIVE/WINDOW_ID/ERASER_DOWN, and its
/// late events are dropped instead of emitted.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Appends `event`, dropping the oldest queued events past the bound (counted, never silent).
fn push_event(queue: &mut VecDeque<StylusEvent>, mut dropped: u64, event: StylusEvent) -> u64 {
    queue.push_back(event);
    while queue.len() > QUEUE_CAPACITY {
        queue.pop_front();
        dropped += 1;
    }
    dropped
}

#[cfg(test)]
thread_local! {
    /// Per-test-thread stylus event queue so parallel tests never steal or inject events into each other.
    static TEST_QUEUE: std::cell::RefCell<VecDeque<StylusEvent>> = const { std::cell::RefCell::new(VecDeque::new()) };
}

/// Drains every queued stylus event in source order. Cheap and empty when the backend is inert;
/// call it from the UI thread each frame/poll.
pub fn take_events() -> Vec<StylusEvent> {
    #[cfg(test)]
    {
        let local: Vec<StylusEvent> = TEST_QUEUE.with(|q| q.borrow_mut().drain(..).collect());
        if !local.is_empty() {
            return local;
        }
    }
    match QUEUE.lock() {
        Ok(mut queue) => queue.drain(..).collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
pub fn push_event_for_test(event: StylusEvent) {
    TEST_QUEUE.with(|q| q.borrow_mut().push_back(event));
}

/// How many events were dropped because nobody drained the queue. Diagnostics only.
#[allow(dead_code)]
pub fn dropped_events() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

/// Whether a verified stylus backend is live (X11 window + at least one verified device).
/// Mouse and touch routing must not change based on this alone; it only tells the gesture layer
/// that [`take_events`] can carry real pen strokes.
#[allow(dead_code)]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

// ---------- eraser state (legacy gesture entry point) -------------------------

/// Whether the eraser end's tip is down, as its last verified event said.
static ERASER_DOWN: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// Lets one test say the eraser is down without changing the state that other tests share.
    static ERASER_FOR_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the eraser end of a pen is touching the tablet. Always false without a verified eraser
/// device; the test override exists for the gesture tests that drive strokes without hardware.
pub fn eraser_down() -> bool {
    #[cfg(test)]
    if let Some(down) = ERASER_FOR_TEST.with(std::cell::Cell::get) {
        return down;
    }
    ERASER_DOWN.load(Ordering::Relaxed)
}

#[cfg(test)]
pub fn set_eraser_for_test(down: Option<bool>) {
    ERASER_FOR_TEST.with(|c| c.set(down));
}

// ---------- valuator arithmetic (pure) -----------------------------------------

/// Where a valuator reads from the device's values, given the valuator mask (one bit per axis, 32 to
/// a word) and the values present, in axis order.
#[cfg(any(target_os = "linux", test))]
pub fn axis_value(mask: &[u32], values: &[f64], axis: u32) -> Option<f64> {
    let word = *mask.get(axis as usize / 32)?;
    let bit = axis % 32;
    if word & (1 << bit) == 0 {
        return None;
    }
    let before: u32 = mask
        .iter()
        .take(axis as usize / 32)
        .map(|w| w.count_ones())
        .sum();
    let within = (word & ((1u32 << bit) - 1)).count_ones();
    values.get((before + within) as usize).copied()
}

/// A device value scaled to 0 to 1 between its range.
#[cfg(any(target_os = "linux", test))]
pub fn normalise(value: f64, min: f64, max: f64) -> Option<f32> {
    if max.partial_cmp(&min) != Some(std::cmp::Ordering::Greater) || !value.is_finite() {
        return None;
    }
    Some(((value - min) / (max - min)).clamp(0.0, 1.0) as f32)
}

/// A tilt value scaled to −1 to 1, where 0 is upright.
#[cfg(any(target_os = "linux", test))]
pub fn normalise_tilt(value: f64, min: f64, max: f64) -> Option<f32> {
    normalise(value, min, max).map(|t| t * 2.0 - 1.0)
}

/// The pressure a report keeps: clamped to 0 to 1. A value that is not finite keeps nothing.
#[cfg(any(target_os = "linux", test))]
fn pressure_value(pressure: f32) -> Option<f32> {
    pressure.is_finite().then(|| pressure.clamp(0.0, 1.0))
}

/// The tilt a report keeps: each axis clamped to −1 to 1. Any value that is not finite keeps nothing.
#[cfg(any(target_os = "linux", test))]
fn tilt_value(tilt: [f32; 2]) -> Option<[f32; 2]> {
    tilt.iter()
        .all(|c| c.is_finite())
        .then(|| tilt.map(|c| c.clamp(-1.0, 1.0)))
}

/// Whether an XI2 button mask has the primary (button 1) down. XI2 BUTTONMASK is
/// `(1 << button number)`, so button 1 is bit 1 (`0b10`), not bit 0.
#[cfg(any(target_os = "linux", test))]
fn primary_down(button_mask: &[u32]) -> bool {
    button_mask.first().is_some_and(|w| w & (1 << 1) != 0)
}

/// Whether the tip is touching: primary button held, or pressure above zero in this same event.
#[cfg(any(target_os = "linux", test))]
fn contact(pressure: Option<f32>, button_mask: &[u32]) -> bool {
    primary_down(button_mask) || pressure.is_some_and(|p| p > 0.0)
}

/// Contact for a button transition. XI2 button masks carry the state *before* the
/// event, so the mask alone misreads both edges once the bit index is fixed: a
/// `Press{button:1}` with 0 pressure would read as no contact, and a
/// `Release{button:1}` would still read as contact until the next hover. The
/// transition itself is authoritative for button 1; other buttons leave tip
/// contact to the mask/pressure of the same event.
#[cfg(any(target_os = "linux", test))]
fn contact_for_button(
    pressed: bool,
    button: u32,
    pressure: Option<f32>,
    button_mask: &[u32],
) -> bool {
    if button == 1 {
        pressed
    } else {
        contact(pressure, button_mask)
    }
}

// ---------- device verification (pure) ------------------------------------------

#[cfg(any(target_os = "linux", test))]
/// One axis of an XInput2 device: its number in an event's axis order, and its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub number: u16,
    pub min: f64,
    pub max: f64,
}

#[cfg(any(target_os = "linux", test))]
/// One valuator of an XInput2 device, named by its label atom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Valuator {
    pub label: u32,
    pub axis: Axis,
}

#[cfg(any(target_os = "linux", test))]
/// Physical role of an XInput2 device. Masters aggregate slaves and report a mirror of their axes;
/// only slave and floating devices are ever physical sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceRole {
    Master,
    Slave,
    Floating,
    Other,
}

#[cfg(any(target_os = "linux", test))]
/// An XInput2 device as verification needs it: id, name, role, enabled state and valuators.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u16,
    pub name: String,
    pub role: DeviceRole,
    pub enabled: bool,
    pub valuators: Vec<Valuator>,
}

#[cfg(any(target_os = "linux", test))]
/// The label atoms of the valuators a tablet reports. Atom 0 means the server has no such label.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Labels {
    pub x: u32,
    pub y: u32,
    pub pressure: u32,
    pub tilt_x: u32,
    pub tilt_y: u32,
}

#[cfg(any(target_os = "linux", test))]
/// A verified stylus device: the physical source events are accepted from, with the axes its
/// reports are scaled by. Tilt is carried only when both axes exist.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StylusDevice {
    pub id: u16,
    pub tool: ToolKind,
    pub pressure: Axis,
    pub tilt: Option<[Axis; 2]>,
}

#[cfg(any(target_os = "linux", test))]
/// Whether an XInput2 device name identifies the eraser end of a pen. The Wacom driver names it
/// "… Pen eraser" and XWayland its tool likewise; the name is also what separates the eraser
/// device from the tip device on the same tablet.
pub fn is_eraser(name: &str) -> bool {
    name.to_ascii_lowercase().contains("eraser")
}

#[cfg(any(target_os = "linux", test))]
/// Whether an XInput2 device name identifies a pen/stylus tool at all (tip or eraser). A tablet
/// digitizer's mouse or touchpad cousin carries pressure on some drivers, but it is not a pen and
/// must not verify. Note the XWayland eraser tool is named "<tablet> eraser" with no
/// "pen"/"stylus" in it, so `verify_devices` also accepts `is_eraser` names (see below).
fn is_pen_tool(name: &str) -> bool {
    let lowered = name.to_ascii_lowercase();
    lowered.contains("stylus") || lowered.contains("pen")
}

#[cfg(any(target_os = "linux", test))]
/// The axis a device has for a label, when the label exists and the range is not empty.
fn axis(device: &Device, label: u32) -> Option<Axis> {
    if label == 0 {
        return None;
    }
    device
        .valuators
        .iter()
        .find(|v| v.label == label && v.axis.max > v.axis.min)
        .map(|v| v.axis)
}

/// Every device that verifies as a stylus source, in server order. Verification is identity, never
/// order: the device must be enabled, physical (slave or floating — never a master, which is how
/// the virtual master with its mirrored pressure axis used to win), named as a pen tool, and
/// reporting absolute X, Y and pressure axes. All verified devices are returned; the caller selects
/// events for each rather than picking a first.
#[cfg(any(target_os = "linux", test))]
pub fn verify_devices(devices: &[Device], labels: Labels) -> Vec<StylusDevice> {
    devices
        .iter()
        .filter(|d| d.enabled)
        .filter(|d| matches!(d.role, DeviceRole::Slave | DeviceRole::Floating))
        .filter(|d| is_pen_tool(&d.name) || is_eraser(&d.name))
        .filter_map(|d| {
            let pressure = axis(d, labels.pressure)?;
            // Absolute X/Y are part of the identity of a tablet tool, even though the coherent
            // event takes its position from event_x/event_y: without them this is not a digitizer.
            axis(d, labels.x)?;
            axis(d, labels.y)?;
            let tilt = match (axis(d, labels.tilt_x), axis(d, labels.tilt_y)) {
                (Some(x), Some(y)) => Some([x, y]),
                _ => None,
            };
            Some(StylusDevice {
                id: d.id,
                tool: if is_eraser(&d.name) {
                    ToolKind::Eraser
                } else {
                    ToolKind::Tip
                },
                pressure,
                tilt,
            })
        })
        .collect()
}

// ---------- event construction (pure) --------------------------------------------

#[cfg(any(target_os = "linux", test))]
fn scaled(mask: &[u32], values: &[f64], axis: Axis) -> Option<f32> {
    let raw = axis_value(mask, values, u32::from(axis.number))?;
    normalise(raw, axis.min, axis.max)
}

#[cfg(any(target_os = "linux", test))]
fn signed(mask: &[u32], values: &[f64], axis: Axis) -> Option<f32> {
    let raw = axis_value(mask, values, u32::from(axis.number))?;
    normalise_tilt(raw, axis.min, axis.max)
}

#[cfg(any(target_os = "linux", test))]
/// Pressure and tilt from one device event's valuator mask and values. Tilt is reported only when
/// both of its axes are in the mask; a partial tilt is dropped, never half-invented.
fn read_axes(
    device: &StylusDevice,
    mask: &[u32],
    values: &[f64],
) -> (Option<f32>, Option<[f32; 2]>) {
    let pressure = scaled(mask, values, device.pressure).and_then(pressure_value);
    let tilt = device.tilt.and_then(|[x, y]| {
        let tilt_x = signed(mask, values, x)?;
        let tilt_y = signed(mask, values, y)?;
        tilt_value([tilt_x, tilt_y])
    });
    (pressure, tilt)
}

#[cfg(any(target_os = "linux", test))]
/// The event one source motion reports, whole. Pure: every field comes from this call's arguments,
/// which the reader takes from a single XI2 event.
#[allow(clippy::too_many_arguments)] // one argument per XI2 event field, kept explicit
fn motion_event(
    device: &StylusDevice,
    seq: u64,
    time_ms: u32,
    x: f64,
    y: f64,
    valuator_mask: &[u32],
    values: &[f64],
    button_mask: &[u32],
    mods: u32,
) -> StylusEvent {
    let (pressure, tilt) = read_axes(device, valuator_mask, values);
    StylusEvent {
        seq,
        time_ms,
        device_id: device.id,
        tool: device.tool,
        kind: StylusKind::Motion,
        x,
        y,
        pressure,
        tilt,
        contact: contact(pressure, button_mask),
        mods,
    }
}

#[cfg(any(target_os = "linux", test))]
/// The event one source button transition reports, with the same event's own position and axes.
#[allow(clippy::too_many_arguments)] // one argument per XI2 event field, kept explicit
fn button_event(
    device: &StylusDevice,
    seq: u64,
    pressed: bool,
    button: u32,
    time_ms: u32,
    x: f64,
    y: f64,
    valuator_mask: &[u32],
    values: &[f64],
    button_mask: &[u32],
    mods: u32,
) -> StylusEvent {
    let (pressure, tilt) = read_axes(device, valuator_mask, values);
    StylusEvent {
        seq,
        time_ms,
        device_id: device.id,
        tool: device.tool,
        kind: if pressed {
            StylusKind::Press { button }
        } else {
            StylusKind::Release { button }
        },
        x,
        y,
        pressure,
        tilt,
        contact: contact_for_button(pressed, button, pressure, button_mask),
        mods,
    }
}

#[cfg(any(target_os = "linux", test))]
/// The event a tool entering/leaving the window reports. Leaving always ends contact.
#[allow(clippy::too_many_arguments)] // one argument per XI2 event field, kept explicit
fn boundary_event(
    device: &StylusDevice,
    seq: u64,
    entering: bool,
    time_ms: u32,
    x: f64,
    y: f64,
    button_mask: &[u32],
    mods: u32,
) -> StylusEvent {
    StylusEvent {
        seq,
        time_ms,
        device_id: device.id,
        tool: device.tool,
        kind: if entering {
            StylusKind::Enter
        } else {
            StylusKind::Leave
        },
        x,
        y,
        pressure: None,
        tilt: None,
        contact: entering && primary_down(button_mask),
        mods,
    }
}

// ---------- attaching to Rune's window -------------------------------------------

/// Attaches the stylus backend to Rune's native window, called from `App::on_window` in `main`.
/// On Linux with an X11 window this learns the window id and starts the reader thread; the reader
/// activates only if a device verifies (see module docs). Everywhere else — Wayland, headless,
/// opted out, no window handle — it does nothing and input routing is unchanged.
pub fn attach(window: &rune::WindowHandle) {
    #[cfg(target_os = "linux")]
    attach_linux(window);
    #[cfg(not(target_os = "linux"))]
    let _ = window;
}

/// Detaches the backend (on_window_released): the reader stops at its next poll,
/// the eraser state clears, and queued events are dropped rather than delivered
/// stale after the window is gone.
pub fn detach() {
    // Bump the generation so a still-blocked old reader can never clobber the next
    // attach's ACTIVE/WINDOW_ID/ERASER_DOWN when it finally wakes.
    GENERATION.fetch_add(1, Ordering::Relaxed);
    STOP.store(true, Ordering::Relaxed);
    ACTIVE.store(false, Ordering::Relaxed);
    WINDOW_ID.store(0, Ordering::Relaxed);
    ERASER_DOWN.store(false, Ordering::Relaxed);
    if let Ok(mut queue) = QUEUE.lock() {
        queue.clear();
    }
}

#[cfg(target_os = "linux")]
fn attach_linux(window: &rune::WindowHandle) {
    use rune::raw_window_handle::RawWindowHandle;

    if !enabled() {
        return;
    }
    let window_id = window
        .with_raw_handle(|handle| match handle.as_raw() {
            RawWindowHandle::Xcb(xcb) => xcb.window.get(),
            RawWindowHandle::Xlib(xlib) => u32::try_from(xlib.window).unwrap_or(0),
            _ => 0,
        })
        .unwrap_or(0);
    if window_id == 0 {
        // Wayland (or headless/web): there is no X window to scope to, so no backend. Native
        // Wayland tablet support is future work; the XWayland bridge is what makes this reachable.
        return;
    }
    if WINDOW_ID.load(Ordering::Relaxed) == window_id && ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    // A previous reader may still be blocked in its poll loop: retire it by generation
    // before starting the next one, so only the newest thread may publish state/events.
    GENERATION.fetch_add(1, Ordering::Relaxed);
    let generation = GENERATION.load(Ordering::Relaxed);
    STOP.store(false, Ordering::Relaxed);
    WINDOW_ID.store(window_id, Ordering::Relaxed);
    std::thread::spawn(move || read_window(window_id, generation));
}

/// The reader thread: own X connection, verified devices, events selected on the one window.
/// Exits inert (no selection, `ACTIVE` false) unless at least one device verifies.
#[cfg(target_os = "linux")]
fn read_window(window_id: u32, generation: u64) {
    use std::os::unix::io::AsRawFd;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xinput::{self, ConnectionExt as _};

    let is_current = || {
        GENERATION.load(Ordering::Relaxed) == generation
            && !STOP.load(Ordering::Relaxed)
            && WINDOW_ID.load(Ordering::Relaxed) == window_id
    };
    let clear_if_current = || {
        if GENERATION.load(Ordering::Relaxed) == generation {
            ACTIVE.store(false, Ordering::Relaxed);
            ERASER_DOWN.store(false, Ordering::Relaxed);
            if WINDOW_ID.load(Ordering::Relaxed) == window_id {
                WINDOW_ID.store(0, Ordering::Relaxed);
            }
        }
    };

    let Ok((conn, _screen)) = x11rb::connect(None) else {
        eprintln!("Crtalo: stylus backend needs an X server; continuing without it");
        clear_if_current();
        return;
    };
    // XI2 servers only deliver XI2 events after the client negotiates a 2.x version.
    let version_ok = conn
        .xinput_xi_query_version(2, 0)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some_and(|r| r.major_version >= 2);
    if !version_ok {
        eprintln!("Crtalo: X server refused XInput2 2.0; pen pressure stays off");
        clear_if_current();
        return;
    }
    let labels = Labels {
        x: atom(&conn, b"Abs X"),
        y: atom(&conn, b"Abs Y"),
        pressure: atom(&conn, b"Abs Pressure"),
        tilt_x: atom(&conn, b"Abs Tilt X"),
        tilt_y: atom(&conn, b"Abs Tilt Y"),
    };
    let Ok(Ok(reply)) = conn
        .xinput_xi_query_device(xinput::Device::ALL)
        .map(|c| c.reply())
    else {
        eprintln!("Crtalo: stylus backend could not query XInput2 devices; continuing without it");
        clear_if_current();
        return;
    };
    let devices: Vec<Device> = reply
        .infos
        .iter()
        .map(|info| Device {
            id: info.deviceid,
            name: String::from_utf8_lossy(&info.name).into_owned(),
            role: if info.type_ == xinput::DeviceType::MASTER_POINTER
                || info.type_ == xinput::DeviceType::MASTER_KEYBOARD
            {
                DeviceRole::Master
            } else if info.type_ == xinput::DeviceType::SLAVE_POINTER
                || info.type_ == xinput::DeviceType::SLAVE_KEYBOARD
            {
                DeviceRole::Slave
            } else if info.type_ == xinput::DeviceType::FLOATING_SLAVE {
                DeviceRole::Floating
            } else {
                DeviceRole::Other
            },
            enabled: info.enabled,
            valuators: info
                .classes
                .iter()
                .filter_map(|class| match &class.data {
                    xinput::DeviceClassData::Valuator(v) => Some(Valuator {
                        label: v.label,
                        axis: Axis {
                            number: v.number,
                            min: fixed(&v.min),
                            max: fixed(&v.max),
                        },
                    }),
                    _ => None,
                })
                .collect(),
        })
        .collect();
    let verified = verify_devices(&devices, labels);
    if verified.is_empty() {
        // Not verified, not enabled: mouse and touch keep exactly today's routing.
        eprintln!("Crtalo: no verified stylus device on this X server; pen pressure stays off");
        clear_if_current();
        return;
    }
    // Window-scoped, device-scoped selection on Crtalo's own window. No raw masks, no root.
    let wanted = xinput::XIEventMask::MOTION
        | xinput::XIEventMask::BUTTON_PRESS
        | xinput::XIEventMask::BUTTON_RELEASE
        | xinput::XIEventMask::ENTER
        | xinput::XIEventMask::LEAVE;
    let masks: Vec<xinput::EventMask> = verified
        .iter()
        .map(|d| xinput::EventMask {
            deviceid: d.id,
            mask: vec![wanted],
        })
        .collect();
    if conn
        .xinput_xi_select_events(window_id, &masks)
        .map(|c| c.check())
        .ok()
        .and_then(Result::ok)
        .is_none()
    {
        eprintln!(
            "Crtalo: could not select stylus events on the Crtalo window; continuing without them"
        );
        clear_if_current();
        return;
    }
    let _ = conn.flush();
    if !is_current() {
        // Retired while selecting (detach/attach raced us): leave the new generation alone.
        return;
    }
    eprintln!(
        "Crtalo: stylus backend active for {} verified device(s)",
        verified.len()
    );
    ACTIVE.store(true, Ordering::Relaxed);

    let mut seq: u64 = 0;
    let emit = |event: StylusEvent| {
        // A retired generation drops its late events rather than waking the new window.
        if GENERATION.load(Ordering::Relaxed) != generation {
            return;
        }
        if event.tool == ToolKind::Eraser {
            ERASER_DOWN.store(event.contact, Ordering::Relaxed);
        }
        if let Ok(mut queue) = QUEUE.lock() {
            let dropped = DROPPED.load(Ordering::Relaxed);
            DROPPED.store(push_event(&mut queue, dropped, event), Ordering::Relaxed);
        }
        wake_ui();
    };
    // Wait on the X11 socket with a short timeout so incoming stylus events wake immediately
    // while detach/attach retirement remains prompt without leaking a blocked thread.
    loop {
        if !is_current() {
            break;
        }
        let event = match conn.poll_for_event() {
            Ok(Some(event)) => event,
            Ok(None) => {
                wait_readable(conn.stream().as_raw_fd(), 50);
                continue;
            }
            Err(_) => break,
        };
        let next = |seq: &mut u64| {
            *seq += 1;
            *seq
        };
        match event {
            Event::XinputMotion(motion)
                if motion.event == window_id
                    && let Some(device) = verified.iter().find(|d| d.id == motion.sourceid) =>
            {
                let values: Vec<f64> = motion.axisvalues.iter().map(fixed).collect();
                emit(motion_event(
                    device,
                    next(&mut seq),
                    motion.time,
                    fixed1616(motion.event_x),
                    fixed1616(motion.event_y),
                    &motion.valuator_mask,
                    &values,
                    &motion.button_mask,
                    motion.mods.effective,
                ));
            }
            Event::XinputButtonPress(button)
                if button.event == window_id
                    && let Some(device) = verified.iter().find(|d| d.id == button.sourceid) =>
            {
                let values: Vec<f64> = button.axisvalues.iter().map(fixed).collect();
                emit(button_event(
                    device,
                    next(&mut seq),
                    true,
                    button.detail,
                    button.time,
                    fixed1616(button.event_x),
                    fixed1616(button.event_y),
                    &button.valuator_mask,
                    &values,
                    &button.button_mask,
                    button.mods.effective,
                ));
            }
            Event::XinputButtonRelease(button)
                if button.event == window_id
                    && let Some(device) = verified.iter().find(|d| d.id == button.sourceid) =>
            {
                let values: Vec<f64> = button.axisvalues.iter().map(fixed).collect();
                emit(button_event(
                    device,
                    next(&mut seq),
                    false,
                    button.detail,
                    button.time,
                    fixed1616(button.event_x),
                    fixed1616(button.event_y),
                    &button.valuator_mask,
                    &values,
                    &button.button_mask,
                    button.mods.effective,
                ));
            }
            Event::XinputEnter(enter)
                if enter.event == window_id
                    && let Some(device) = verified.iter().find(|d| d.id == enter.sourceid) =>
            {
                emit(boundary_event(
                    device,
                    next(&mut seq),
                    true,
                    enter.time,
                    fixed1616(enter.event_x),
                    fixed1616(enter.event_y),
                    &enter.buttons,
                    enter.mods.effective,
                ));
            }
            Event::XinputLeave(leave)
                if leave.event == window_id
                    && let Some(device) = verified.iter().find(|d| d.id == leave.sourceid) =>
            {
                emit(boundary_event(
                    device,
                    next(&mut seq),
                    false,
                    leave.time,
                    fixed1616(leave.event_x),
                    fixed1616(leave.event_y),
                    &leave.buttons,
                    leave.mods.effective,
                ));
            }
            _ => {}
        }
    }
    // The window or connection is gone: no release will come, so nothing is down any more.
    // Only the current generation clears shared state; a retired reader leaves the next one alone.
    clear_if_current();
}

/// Blocks up to `timeout_ms` until `fd` is readable.
#[cfg(target_os = "linux")]
fn wait_readable(fd: std::os::unix::io::RawFd, timeout_ms: i32) {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` points to a valid stack-allocated `pollfd` for 1 descriptor.
    unsafe {
        libc::poll(&mut pfd, 1, timeout_ms);
    }
}

/// The server's id for an atom name, or 0 when it cannot be had.
#[cfg(target_os = "linux")]
fn atom(conn: &x11rb::rust_connection::RustConnection, name: &[u8]) -> u32 {
    use x11rb::protocol::xproto::ConnectionExt as _;
    conn.intern_atom(false, name)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map_or(0, |reply| reply.atom)
}

/// An Fp3232 valuator value as a plain float.
#[cfg(target_os = "linux")]
fn fixed(value: &x11rb::protocol::xinput::Fp3232) -> f64 {
    f64::from(value.integral) + f64::from(value.frac) / 4_294_967_296.0
}

/// An Fp1616 window coordinate (`event_x`/`event_y`) in physical pixels.
#[cfg(target_os = "linux")]
fn fixed1616(value: x11rb::protocol::xinput::Fp1616) -> f64 {
    f64::from(value) / 65_536.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(number: u16, min: f64, max: f64) -> Axis {
        Axis { number, min, max }
    }

    fn valuator(label: u32, number: u16, min: f64, max: f64) -> Valuator {
        Valuator {
            label,
            axis: axis(number, min, max),
        }
    }

    const LABELS: Labels = Labels {
        x: 1,
        y: 2,
        pressure: 10,
        tilt_x: 11,
        tilt_y: 12,
    };

    /// A verified slave stylus: X/Y/pressure/tilt, plus an eraser slave, a virtual master with a
    /// mirrored pressure axis (the device the old first-match scan picked), a mouse and a pad.
    fn devices() -> Vec<Device> {
        vec![
            Device {
                id: 2,
                name: "xwayland-tablet".into(),
                role: DeviceRole::Master,
                enabled: true,
                valuators: vec![
                    valuator(1, 0, 0.0, 1000.0),
                    valuator(2, 1, 0.0, 1000.0),
                    valuator(10, 2, 0.0, 2047.0),
                ],
            },
            Device {
                id: 3,
                name: "xwayland-tablet stylus".into(),
                role: DeviceRole::Slave,
                enabled: true,
                valuators: vec![
                    valuator(1, 0, 0.0, 1000.0),
                    valuator(2, 1, 0.0, 1000.0),
                    valuator(10, 2, 0.0, 2047.0),
                    valuator(11, 3, -90.0, 90.0),
                    valuator(12, 4, -90.0, 90.0),
                ],
            },
            Device {
                id: 4,
                name: "xwayland-tablet eraser".into(),
                role: DeviceRole::Slave,
                enabled: true,
                valuators: vec![
                    valuator(1, 0, 0.0, 1000.0),
                    valuator(2, 1, 0.0, 1000.0),
                    valuator(10, 2, 0.0, 2047.0),
                ],
            },
            Device {
                id: 5,
                name: "Logitech Mouse".into(),
                role: DeviceRole::Slave,
                enabled: true,
                valuators: vec![valuator(1, 0, 0.0, 1000.0), valuator(2, 1, 0.0, 1000.0)],
            },
            Device {
                id: 6,
                name: "Wacom Intuos Pro Pen stylus".into(),
                role: DeviceRole::Slave,
                enabled: true,
                valuators: vec![
                    valuator(1, 0, 0.0, 1000.0),
                    valuator(2, 1, 0.0, 1000.0),
                    valuator(10, 2, 0.0, 2047.0),
                ],
            },
        ]
    }

    #[test]
    fn verification_takes_physical_pens_and_never_the_virtual_master() {
        let verified = verify_devices(&devices(), LABELS);
        let ids: Vec<u16> = verified.iter().map(|d| d.id).collect();
        assert_eq!(
            ids,
            vec![3, 4, 6],
            "both pens and the eraser, no master, no mouse"
        );
        let tip = verified.iter().find(|d| d.id == 3).expect("stylus");
        assert_eq!(tip.tool, ToolKind::Tip);
        assert_eq!(tip.pressure, axis(2, 0.0, 2047.0));
        assert_eq!(tip.tilt, Some([axis(3, -90.0, 90.0), axis(4, -90.0, 90.0)]));
        let eraser = verified.iter().find(|d| d.id == 4).expect("eraser");
        assert_eq!(eraser.tool, ToolKind::Eraser);
        assert_eq!(eraser.tilt, None, "this eraser reports no tilt");
    }

    #[test]
    fn a_pen_without_the_full_axis_set_does_not_verify() {
        let mut devs = devices();
        // No absolute Y: not a digitizer tool.
        devs[1].valuators.retain(|v| v.label != LABELS.y);
        assert!(!verify_devices(&devs, LABELS).iter().any(|d| d.id == 3));
        // No pressure: nothing coherent to report, falls back to plain pointer routing.
        let mut devs = devices();
        devs[1].valuators.retain(|v| v.label != LABELS.pressure);
        assert!(!verify_devices(&devs, LABELS).iter().any(|d| d.id == 3));
        // Disabled, floating is fine but a master keyboard role is not physical pointer input.
        let mut devs = devices();
        devs[1].enabled = false;
        assert!(!verify_devices(&devs, LABELS).iter().any(|d| d.id == 3));
        let mut devs = devices();
        devs[1].role = DeviceRole::Floating;
        assert!(verify_devices(&devs, LABELS).iter().any(|d| d.id == 3));
        let mut devs = devices();
        devs[1].role = DeviceRole::Other;
        assert!(!verify_devices(&devs, LABELS).iter().any(|d| d.id == 3));
        // Atom 0 labels mean the server names no such axis: nothing verifies.
        assert!(
            verify_devices(
                &devices(),
                Labels {
                    pressure: 0,
                    ..LABELS
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn tool_names_classify_tip_and_eraser() {
        assert!(is_eraser("Wacom Intuos Pro Pen eraser"));
        assert!(is_eraser("xwayland-tablet eraser"));
        assert!(!is_eraser("Wacom Intuos Pro Pen stylus"));
        assert!(is_pen_tool("xwayland-tablet stylus"));
        assert!(is_pen_tool("Wacom One by Wacom S Pen"));
        assert!(!is_pen_tool("Logitech Mouse"));
        assert!(!is_pen_tool("SynPS/2 Synaptics TouchPad"));
        assert!(!is_pen_tool(""));
    }

    #[test]
    fn tilt_is_taken_only_when_both_axes_exist() {
        let mut devs = devices();
        devs[1].valuators.retain(|v| v.label != LABELS.tilt_y);
        let tip = verify_devices(&devs, LABELS)
            .into_iter()
            .find(|d| d.id == 3)
            .expect("pressure is there");
        assert_eq!(tip.tilt, None, "one tilt axis is no tilt");
    }

    fn tip() -> StylusDevice {
        verify_devices(&devices(), LABELS)
            .into_iter()
            .find(|d| d.id == 3)
            .expect("verified tip")
    }

    #[test]
    fn one_motion_event_carries_position_pressure_tilt_and_contact_together() {
        // Axes 2 (pressure), 3 and 4 (tilt) present; values in mask order. Position, time and
        // sequence come from the same source event the reader read them from.
        let mask = [0b11100];
        let values = [1023.5, 45.0, -90.0];
        let event = motion_event(&tip(), 7, 12345, 640.5, 480.25, &mask, &values, &[0], 5);
        assert_eq!(event.seq, 7);
        assert_eq!(event.time_ms, 12345);
        assert_eq!(event.device_id, 3);
        assert_eq!(event.tool, ToolKind::Tip);
        assert_eq!(event.kind, StylusKind::Motion);
        assert_eq!((event.x, event.y), (640.5, 480.25));
        assert!((event.pressure.expect("pressure") - 0.5).abs() < 1e-3);
        assert_eq!(event.tilt, Some([0.5, -1.0]));
        assert!(event.contact, "pressure above zero is contact");
        assert_eq!(event.mods, 5);
    }

    #[test]
    fn hover_is_not_contact_and_a_missing_axis_stays_missing() {
        // Pressure axis present at zero, primary button up: proximity, not contact.
        let event = motion_event(&tip(), 1, 10, 1.0, 2.0, &[0b100], &[0.0], &[0], 0);
        assert_eq!(event.pressure, Some(0.0));
        assert_eq!(
            event.tilt, None,
            "tilt axes absent from the mask stay absent"
        );
        assert!(!event.contact);
        // No valuators at all in the mask: no pressure invented.
        let event = motion_event(&tip(), 2, 11, 1.0, 2.0, &[0], &[], &[0], 0);
        assert_eq!(event.pressure, None);
        assert!(!event.contact);
    }

    #[test]
    fn contact_follows_the_primary_button_or_pressure_in_the_same_event() {
        // Button 1 held (XI2 BUTTONMASK bit 1 = 0b10), pressure reporting zero: still contact.
        let event = motion_event(&tip(), 1, 10, 0.0, 0.0, &[0b100], &[0.0], &[0b10], 0);
        assert!(event.contact);
        // A different button (button 2 = bit 2) alone is not tip contact.
        let event = motion_event(&tip(), 2, 11, 0.0, 0.0, &[0b100], &[0.0], &[0b100], 0);
        assert!(!event.contact);
        assert!(primary_down(&[0b10]));
        assert!(!primary_down(&[0b100]));
        assert!(
            !primary_down(&[1]),
            "bit 0 is no button (BUTTONMASK is 1 << n)"
        );
        assert!(!primary_down(&[]));
    }

    #[test]
    fn a_partial_tilt_in_one_event_is_dropped_not_halved() {
        // Only tilt X (axis 3) alongside pressure (axis 2).
        let event = motion_event(
            &tip(),
            1,
            10,
            0.0,
            0.0,
            &[0b01100],
            &[2047.0, 90.0],
            &[0b10],
            0,
        );
        assert_eq!(event.pressure, Some(1.0));
        assert_eq!(event.tilt, None);
    }

    #[test]
    fn button_transitions_carry_their_button_and_the_same_events_axes() {
        let mask = [0b11100];
        let values = [2047.0, 0.0, 0.0];
        // Pre-event mask: nothing held before a tip press, even with pressure present.
        let down = button_event(&tip(), 3, true, 1, 99, 10.0, 20.0, &mask, &values, &[0], 1);
        assert_eq!(down.kind, StylusKind::Press { button: 1 });
        assert_eq!(down.pressure, Some(1.0));
        assert!(down.contact);
        assert_eq!((down.x, down.y), (10.0, 20.0));
        // A tip press with zero pressure is still contact: the transition is authoritative.
        let down_dry = button_event(
            &tip(),
            6,
            true,
            1,
            99,
            10.0,
            20.0,
            &[0b100],
            &[0.0],
            &[0],
            1,
        );
        assert!(down_dry.contact);
        // Pre-event mask still shows button 1 held before its release: the release ends contact.
        let up = button_event(
            &tip(),
            4,
            false,
            1,
            120,
            10.0,
            20.0,
            &mask,
            &values,
            &[0b10],
            1,
        );
        assert_eq!(up.kind, StylusKind::Release { button: 1 });
        assert!(
            !up.contact,
            "release ends contact despite the pre-event mask"
        );
        // A barrel button transition is reported as itself, not as tip contact.
        let barrel = button_event(&tip(), 5, true, 2, 130, 10.0, 20.0, &[0], &[], &[0b100], 0);
        assert_eq!(barrel.kind, StylusKind::Press { button: 2 });
        assert!(!barrel.contact);
        // A barrel release while the tip is held leaves tip contact alone.
        let barrel_up_while_down =
            button_event(&tip(), 7, false, 2, 131, 10.0, 20.0, &[0], &[], &[0b110], 0);
        assert!(barrel_up_while_down.contact);
    }

    #[test]
    fn leaving_ends_contact_and_entering_preserves_a_held_button() {
        let device = tip();
        let left = boundary_event(&device, 1, false, 10, 5.0, 6.0, &[0b10], 0);
        assert_eq!(left.kind, StylusKind::Leave);
        assert!(!left.contact);
        assert_eq!(left.pressure, None);
        let entered = boundary_event(&device, 2, true, 11, 5.0, 6.0, &[0b10], 0);
        assert_eq!(entered.kind, StylusKind::Enter);
        assert!(entered.contact);
    }

    #[test]
    fn valuator_values_follow_the_mask_and_scale_to_the_range() {
        let mask = [0b101];
        let values = [10.0, 77.0];
        assert_eq!(axis_value(&mask, &values, 0), Some(10.0));
        assert_eq!(axis_value(&mask, &values, 2), Some(77.0));
        assert_eq!(axis_value(&mask, &values, 1), None);
        assert_eq!(
            axis_value(&[0, 1 << 4], &[3.0], 36),
            Some(3.0),
            "second word"
        );
        assert_eq!(normalise(5.0, 0.0, 10.0), Some(0.5));
        assert_eq!(normalise(20.0, 0.0, 10.0), Some(1.0));
        assert_eq!(normalise(1.0, 4.0, 4.0), None, "an empty range");
        assert_eq!(normalise_tilt(0.0, -90.0, 90.0), Some(0.0));
        assert_eq!(normalise_tilt(f64::NAN, -90.0, 90.0), None);
        assert_eq!(pressure_value(f32::NAN), None);
        assert_eq!(tilt_value([2.0, -3.0]), Some([1.0, -1.0]));
    }

    #[test]
    fn the_queue_drains_in_order_and_drops_oldest_past_its_bound() {
        let mut queue = VecDeque::new();
        let mut dropped = 0;
        let mk = |seq| StylusEvent {
            seq,
            time_ms: seq as u32,
            device_id: 3,
            tool: ToolKind::Tip,
            kind: StylusKind::Motion,
            x: 0.0,
            y: 0.0,
            pressure: None,
            tilt: None,
            contact: false,
            mods: 0,
        };
        for seq in 0..(QUEUE_CAPACITY as u64 + 3) {
            dropped = push_event(&mut queue, dropped, mk(seq));
        }
        assert_eq!(dropped, 3);
        assert_eq!(
            queue.front().expect("kept").seq,
            3,
            "the oldest were dropped"
        );
        assert_eq!(queue.back().expect("kept").seq, QUEUE_CAPACITY as u64 + 2);
        let drained: Vec<u64> = queue.drain(..).map(|e| e.seq).collect();
        assert!(
            drained.windows(2).all(|w| w[1] == w[0] + 1),
            "still in source order"
        );
        assert!(queue.is_empty());
    }

    #[test]
    fn the_automatic_rule_is_on_unless_explicitly_opted_out() {
        assert!(pressure_pref(None));
        assert!(pressure_pref(Some("")));
        assert!(pressure_pref(Some("1")));
        assert!(pressure_pref(Some("yes")));
        assert!(!pressure_pref(Some("0")));
        assert!(!pressure_pref(Some(" false ")));
        assert!(!pressure_pref(Some("OFF")));
        assert!(!pressure_pref(Some("no")));
    }

    #[test]
    fn queue_and_eraser_override_start_empty() {
        assert!(
            take_events().is_empty() || active(),
            "inert or draining, never stale"
        );
        assert!(!eraser_down(), "nothing has pressed the eraser");
        set_eraser_for_test(Some(true));
        assert!(eraser_down());
        set_eraser_for_test(None);
        assert!(!eraser_down());
    }
}
