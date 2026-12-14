//! The monitor the person works on, recorded for the processes that have no window to ask.
//!
//! A new drawing fills its monitor in physical pixels. The window knows its monitor, so it writes
//! the size to `display.json` in the state folder. A headless service, or any process started
//! without a display, reads that record before it asks the platform. Only a running window writes
//! the file: headless, snapshot and canvas-only runs never do, and tests use an explicit folder.

use crate::export::spec::usable_size;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::path::Path;

/// The file name in the state folder.
pub const FILE: &str = "display.json";

/// The monitor as recorded. Width and height are physical pixels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub recorded_at: String,
}

/// Reads a record. None when the text is malformed, or its size is outside the range a default
/// canvas may take, or its scale is not a positive number.
pub fn parse(text: &str) -> Option<Record> {
    let record: Record = serde_json::from_str(text).ok()?;
    let sized = usable_size([record.width as f32, record.height as f32]).is_some();
    let scaled = record.scale.is_finite() && record.scale > 0.0;
    (sized && scaled).then_some(record)
}

/// The file's text for a record: pretty JSON with a final newline.
pub fn render(record: &Record) -> Option<String> {
    let mut text = serde_json::to_string_pretty(record).ok()?;
    text.push('\n');
    Some(text)
}

/// The record in `state_dir`, when there is a valid one.
pub fn load(state_dir: &Path) -> Option<Record> {
    parse(&std::fs::read_to_string(state_dir.join(FILE)).ok()?)
}

/// The recorded monitor's size in physical pixels, when there is a valid record.
pub fn recorded_size(state_dir: &Path) -> Option<[f32; 2]> {
    load(state_dir).map(|record| [record.width as f32, record.height as f32])
}

/// Records a monitor's size and scale. Writes only when they differ from what is recorded, so a
/// monitor that has not changed costs no write. Returns whether the file was written.
pub fn record(state_dir: &Path, width: u32, height: u32, scale: f64) -> Result<bool, String> {
    if let Some(current) = load(state_dir)
        && current.width == width
        && current.height == height
        && current.scale == scale
    {
        return Ok(false);
    }
    let sized = usable_size([width as f32, height as f32]).is_some();
    if !sized || !(scale.is_finite() && scale > 0.0) {
        return Err(format!(
            "{width}x{height} at scale {scale} is not a usable display"
        ));
    }
    let next = Record {
        width,
        height,
        scale,
        recorded_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };
    let text = render(&next).ok_or_else(|| "could not write the display record".to_string())?;
    std::fs::create_dir_all(state_dir)
        .map_err(|e| format!("could not create {}: {e}", state_dir.display()))?;
    crate::install::swap::write_atomic(&state_dir.join(FILE), text.as_bytes())?;
    Ok(true)
}

/// A monitor's size and scale, as the bit patterns used to compare them.
type MonitorKey = (u32, u32, u64);

thread_local! {
    /// The window whose monitor is read. Set by `on_window`, cleared by `on_window_released`.
    static WINDOW: RefCell<Option<rune::WindowHandle>> = const { RefCell::new(None) };
    /// The window scale and size the last look saw, so the system is only asked again when one of
    /// them changes (a drag-resize changes the size every frame, and each look is a cheap query).
    static SEEN: Cell<Option<[u32; 3]>> = const { Cell::new(None) };
    /// The monitor last recorded or found to be recorded, so an unchanged monitor never reads or
    /// writes the file.
    static RECORDED: Cell<Option<MonitorKey>> = const { Cell::new(None) };
}

/// Keeps the window, so the monitor it is on can be read later.
pub fn track_window(window: &rune::WindowHandle) {
    WINDOW.with(|slot| *slot.borrow_mut() = Some(window.clone()));
}

/// Forgets the window when it is released, and what was seen with it.
pub fn release_window() {
    WINDOW.with(|slot| *slot.borrow_mut() = None);
    SEEN.with(|seen| seen.set(None));
    RECORDED.with(|recorded| recorded.set(None));
}

/// The monitor the window is on, as (width, height, scale) in physical pixels. Before the window
/// has a monitor, the primary monitor is used. None when the system reports no monitor.
fn window_monitor() -> Option<(u32, u32, f64)> {
    let window = WINDOW.with(|slot| slot.borrow().clone());
    let display = match window.and_then(|window| window.display()) {
        Some(display) => display,
        None => {
            let all = rune::displays();
            let primary = all.iter().position(|display| display.primary).unwrap_or(0);
            all.into_iter().nth(primary)?
        }
    };
    Some((display.size.0, display.size.1, display.scale))
}

/// Records the monitor the window is on, when the window's scale or size changed since the last
/// look. Called from `poll` on each tick, so the system is only asked when something moved. The
/// state folder is only named when a monitor is actually recorded. A look with no monitor yet is
/// retried on the next tick. A failed write is reported, and not repeated for the same monitor.
pub fn observe(scale: f32, size: [f32; 2], state_dir: impl FnOnce() -> std::path::PathBuf) {
    let key = [scale.to_bits(), size[0].to_bits(), size[1].to_bits()];
    if SEEN.with(Cell::get) == Some(key) {
        return;
    }
    let Some((width, height, factor)) = window_monitor() else {
        return;
    };
    SEEN.with(|seen| seen.set(Some(key)));
    let monitor: MonitorKey = (width, height, factor.to_bits());
    if RECORDED.with(Cell::get) == Some(monitor) {
        return;
    }
    match record(&state_dir(), width, height, factor) {
        Ok(_) => RECORDED.with(|recorded| recorded.set(Some(monitor))),
        Err(message) => eprintln!("Crtalo: could not record the display: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder for one test. Tests never use the real state folder.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crtalo-display-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_record_parses_with_its_size_and_scale() {
        let text =
            r#"{"width":2560,"height":1440,"scale":1.25,"recorded_at":"2026-12-14T08:00:00Z"}"#;
        let record = parse(text).expect("a valid record");
        assert_eq!((record.width, record.height), (2560, 1440));
        assert_eq!(record.scale, 1.25);
        assert_eq!(record.recorded_at, "2026-12-14T08:00:00Z");
    }

    #[test]
    fn a_record_outside_the_default_canvas_range_is_ignored() {
        let at = |w: u32, h: u32, scale: f64| {
            parse(&format!(
                r#"{{"width":{w},"height":{h},"scale":{scale},"recorded_at":"x"}}"#
            ))
        };
        assert!(at(49, 1440, 1.0).is_none());
        assert!(at(2560, 20_001, 1.0).is_none());
        assert!(at(50, 50, 1.0).is_some());
        assert!(at(20_000, 20_000, 2.0).is_some());
    }

    #[test]
    fn a_malformed_record_or_a_bad_scale_is_ignored() {
        assert!(parse("").is_none());
        assert!(parse("not json").is_none());
        assert!(parse(r#"{"width":2560,"height":1440}"#).is_none());
        assert!(parse(r#"{"width":-2560,"height":1440,"scale":1,"recorded_at":"x"}"#).is_none());
        assert!(parse(r#"{"width":2560,"height":1440,"scale":0,"recorded_at":"x"}"#).is_none());
        assert!(parse(r#"{"width":2560,"height":1440,"scale":-1,"recorded_at":"x"}"#).is_none());
    }

    #[test]
    fn recording_writes_once_and_only_when_the_monitor_changes() {
        let dir = scratch("writes");
        assert_eq!(record(&dir, 2560, 1440, 1.0), Ok(true));
        assert_eq!(recorded_size(&dir), Some([2560.0, 1440.0]));
        // The same monitor again: no write, so the timestamp is kept.
        let before = load(&dir).expect("written");
        assert_eq!(record(&dir, 2560, 1440, 1.0), Ok(false));
        assert_eq!(load(&dir), Some(before));
        // Another monitor replaces the record.
        assert_eq!(record(&dir, 1920, 1080, 1.0), Ok(true));
        assert_eq!(recorded_size(&dir), Some([1920.0, 1080.0]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unusable_monitor_is_refused_and_nothing_is_written() {
        let dir = scratch("refused");
        assert!(record(&dir, 10, 10, 1.0).is_err());
        assert!(!dir.join(FILE).exists());
        assert_eq!(recorded_size(&dir), None);
    }
}
