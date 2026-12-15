//! "My hand": teaching Crtalo a person's own handwriting from six short strokes.
use super::{AppState, Modal};
use crate::ink::{HandProfile, Recorded, calibrate};
use rune::{Drag, Phase};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// What the person is asked to draw, in order.
pub const PROMPTS: [&str; 6] = [
    "a straight line",
    "a circle",
    "a wavy line",
    "a zig-zag",
    "the word hello, in handwriting",
    "a spiral",
];

/// Points kept per stroke. A stroke longer than this is cut short.
const MAX_POINTS: usize = 5_000;

/// The strokes recorded so far, and the profile measured from them once all six are drawn.
#[derive(Default)]
pub struct Calibration {
    /// How many strokes have been accepted; the prompt is `PROMPTS[step]`.
    pub step: usize,
    pub strokes: Vec<Recorded>,
    /// The stroke under the pen, in window points.
    current: Option<Recorded>,
    started: Option<Instant>,
    pub profile: Option<HandProfile>,
}

impl Calibration {
    pub fn prompt(&self) -> Option<&'static str> {
        PROMPTS.get(self.step).copied()
    }

    /// The stroke under the pen, if one is being drawn.
    pub fn current(&self) -> Option<&Recorded> {
        self.current.as_ref()
    }

    /// The pen went down: a new stroke starts here.
    pub fn begin(&mut self, at: [f32; 2]) {
        self.begin_with_pressure(at, None);
    }

    /// The pen went down with an optional stylus pressure sample.
    pub fn begin_with_pressure(&mut self, at: [f32; 2], pressure: Option<f32>) {
        if self.profile.is_some() || self.step >= PROMPTS.len() {
            return;
        }
        self.started = Some(Instant::now());
        self.current = Some(Recorded::default());
        self.add_with_pressure(at, pressure);
    }

    /// The pen moved while down.
    pub fn extend(&mut self, at: [f32; 2]) {
        self.extend_with_pressure(at, None);
    }

    /// The pen moved while down with an optional stylus pressure sample.
    pub fn extend_with_pressure(&mut self, at: [f32; 2], pressure: Option<f32>) {
        self.add_with_pressure(at, pressure);
    }

    fn add_with_pressure(&mut self, at: [f32; 2], pressure: Option<f32>) {
        let Some(stroke) = self.current.as_mut() else {
            return;
        };
        if !at[0].is_finite() || !at[1].is_finite() || stroke.points.len() >= MAX_POINTS {
            return;
        }
        let far = stroke
            .points
            .last()
            .is_none_or(|p| (p[0] - at[0]).abs() + (p[1] - at[1]).abs() > 1.0);
        if far {
            let ms = self.started.map_or(0, |t| {
                t.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
            });
            stroke.points.push(at);
            stroke.time_ms.push(ms);
            if let Some(p) = pressure.filter(|p| p.is_finite()) {
                let clamped = p.clamp(0.0, 1.0);
                if stroke.pressure.len() + 1 == stroke.points.len() {
                    stroke.pressure.push(clamped);
                } else if stroke.pressure.is_empty() && stroke.points.len() > 1 {
                    stroke.pressure.resize(stroke.points.len(), clamped);
                }
            } else if !stroke.pressure.is_empty()
                && let Some(&last) = stroke.pressure.last()
            {
                stroke.pressure.push(last);
            }
        }
    }

    /// The pen went up. A stroke with at least two points is accepted; the sixth one measures
    /// the hand. Returns whether a stroke was accepted.
    pub fn end(&mut self) -> bool {
        let Some(stroke) = self.current.take() else {
            return false;
        };
        self.started = None;
        if stroke.points.len() < 2 || self.step >= PROMPTS.len() || self.profile.is_some() {
            return false;
        }
        self.strokes.push(stroke);
        self.step += 1;
        if self.step == PROMPTS.len() {
            self.profile = Some(calibrate(&self.strokes));
        }
        true
    }
}

/// The `hand.json` file in Crtalo's config folder, or `None` when no home folder can be found.
pub fn default_path() -> Option<PathBuf> {
    crate::paths::try_current()
        .ok()
        .map(|dirs| dirs.config.join("hand.json"))
}

/// Writes the profile as JSON. The file is private to the person (0600 on Unix).
pub fn save(path: &Path, profile: &HandProfile) -> Result<(), String> {
    crate::migrate::write_allowed()?;
    let text = serde_json::to_string_pretty(profile).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&temp);
    write_private(&temp, text.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

/// The profile saved in the config folder, if there is one.
pub fn saved() -> Option<HandProfile> {
    default_path().as_deref().and_then(load)
}

/// The saved profile, if there is a readable one.
pub fn load(path: &Path) -> Option<HandProfile> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

impl AppState {
    /// Opens the calibration view over the canvas.
    pub fn start_calibration(&mut self) {
        self.calibration = Calibration::default();
        self.modal = Modal::Calibrate;
    }

    pub fn close_calibration(&mut self) {
        self.modal = Modal::None;
        self.calibration = Calibration::default();
    }

    pub fn retry_calibration(&mut self) {
        self.calibration = Calibration::default();
    }

    /// Pen input while the calibration view is open. Window points, not document points.
    pub(super) fn calibrate_drag(&mut self, drag: &Drag) {
        let at = [drag.x, drag.y];
        match drag.phase {
            Phase::Down => self.calibration.begin(at),
            Phase::Move => self.calibration.extend(at),
            Phase::Up => {
                self.calibration.extend(at);
                self.calibration.end();
            }
        }
    }

    /// Saves the measured hand where the app loads it from, and uses it from now on.
    pub fn save_calibration(&mut self) {
        let Some(profile) = self.calibration.profile else {
            return;
        };
        let Some(path) = self.hand_path.clone().or_else(default_path) else {
            self.error = Some("No config folder to save your hand in".into());
            return;
        };
        match save(&path, &profile) {
            Ok(()) => {
                self.mine_hand = Some(profile);
                self.status = "Saved your hand".into();
                self.close_calibration();
            }
            Err(e) => self.error = Some(format!("Could not save your hand: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::HandProfile;

    /// A stroke as a person draws it: points every 16 ms along a path.
    fn stroke(points: impl Iterator<Item = [f32; 2]>) -> Recorded {
        let points: Vec<[f32; 2]> = points.collect();
        let time_ms = (0..points.len()).map(|i| i as u32 * 16).collect();
        Recorded {
            points,
            pressure: Vec::new(),
            time_ms,
        }
    }

    /// The six prompts, drawn on a plausible line-by-line basis.
    fn six_strokes() -> Vec<Recorded> {
        let line = stroke((0..40).map(|i| [i as f32 * 8.0, 40.0 + (i % 3) as f32 * 0.4]));
        let circle = stroke((0..48).map(|i| {
            let a = i as f32 / 47.0 * std::f32::consts::TAU;
            [200.0 + 80.0 * a.cos(), 200.0 + 80.0 * a.sin()]
        }));
        let wave = stroke((0..60).map(|i| {
            let t = i as f32;
            [t * 5.0, 300.0 + 18.0 * (t * 0.3).sin()]
        }));
        let zigzag =
            stroke((0..30).map(|i| [i as f32 * 10.0, if i % 2 == 0 { 60.0 } else { 120.0 }]));
        let hello = stroke((0..50).map(|i| [i as f32 * 4.0, 240.0 + ((i % 7) as f32) * 2.0]));
        let spiral = stroke((0..80).map(|i| {
            let a = i as f32 * 0.25;
            let r = 4.0 + a * 3.0;
            [400.0 + r * a.cos(), 400.0 + r * a.sin()]
        }));
        vec![line, circle, wave, zigzag, hello, spiral]
    }

    fn drive(calibration: &mut Calibration, strokes: &[Recorded]) {
        for s in strokes {
            let mut points = s.points.iter();
            if let Some(first) = points.next() {
                calibration.begin(*first);
            }
            for p in points {
                calibration.extend(*p);
            }
            assert!(calibration.end(), "a drawn stroke is accepted");
        }
    }

    #[test]
    fn six_strokes_measure_a_profile_and_a_short_mark_is_refused() {
        let mut calibration = Calibration::default();
        assert_eq!(calibration.prompt(), Some(PROMPTS[0]));
        // A tap with one point is not a stroke.
        calibration.begin([10.0, 10.0]);
        assert!(!calibration.end());
        assert_eq!(calibration.step, 0);

        let strokes = six_strokes();
        drive(&mut calibration, &strokes);
        assert_eq!(calibration.step, 6);
        assert_eq!(calibration.prompt(), None);
        let measured = calibration.profile.expect("six strokes measure a hand");
        // Timing comes from the clock while drawing, so measure what was recorded.
        assert_eq!(measured, crate::ink::calibrate(&calibration.strokes));

        // Nothing more is recorded once measured.
        calibration.begin([0.0, 0.0]);
        calibration.extend([50.0, 50.0]);
        assert!(!calibration.end());
        assert_eq!(calibration.strokes.len(), 6);
    }

    #[test]
    fn a_taught_hand_round_trips_through_the_file() {
        let dir = std::env::temp_dir().join(format!("crtalo-hand-{}", std::process::id()));
        let path = dir.join("crtalo").join("hand.json");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(load(&path), None, "no file, no hand");
        let mut calibration = Calibration::default();
        drive(&mut calibration, &six_strokes());
        let taught = calibration.profile.expect("measured");
        save(&path, &taught).expect("saves");
        assert_eq!(load(&path), Some(taught));

        // The file is the profile as JSON, nothing else.
        let text = std::fs::read_to_string(&path).expect("readable");
        let parsed: HandProfile = serde_json::from_str(&text).expect("JSON profile");
        assert_eq!(parsed, taught);

        // Garbage is not a hand.
        std::fs::write(&path, "{not json").expect("writes");
        assert_eq!(load(&path), None);

        // Saving again replaces the file.
        save(&path, &HandProfile::default()).expect("saves again");
        assert_eq!(load(&path), Some(HandProfile::default()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "private to the person");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
