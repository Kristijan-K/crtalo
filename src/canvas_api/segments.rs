//! Replay videos in parallel. `--video OUT --frames N --video-jobs K` draws the video as segments:
//! child processes of this same program each draw a run of consecutive frames, and ffmpeg joins the
//! encoded runs with the concat demuxer, which copies the frames without re-encoding them.
//!
//! A segment's child starts the replay at its first frame (`--replay-from`) and draws nothing before
//! it, since those frames are never written. That draws the same pixels as one whole run only for a
//! document that draws the same frames in every run (see `drawn_the_same_in_every_run`). Any other
//! document is drawn in one run, as it always was. Each segment is encoded on its own, so the joined
//! file has the frames of one run but not its exact bits.
use crate::canvas_api::render::render_error;
use crate::scene::Document;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// The fewest frames a segment has. A child takes about 0.3 s to start, so shorter runs are not split.
pub const MIN_FRAMES: usize = 30;
/// Segments per process: a worker takes the next one when it finishes, so a late and heavier
/// segment does not leave the others idle.
const SEGMENTS_PER_JOB: usize = 2;
/// Below the service's own limits for a video (600 s for a diagram's replay, 900 s for an export),
/// so a child never outlives the process that is waiting for it.
const SEGMENT_TIMEOUT: Duration = Duration::from_secs(540);
const JOIN_TIMEOUT: Duration = Duration::from_secs(120);

/// The flags that name the whole video. Each segment is given its own.
const WHOLE_VIDEO: [&str; 5] = [
    "--video",
    "--video-jobs",
    "--frames",
    "--start",
    "--replay-from",
];

/// How many video processes run at once: a quarter of the cores, from 1 to 4.
pub fn default_jobs() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).clamp(1, 4))
}

/// Splits `frames` into `parts` runs of consecutive frames, as `(first, count)`. The counts differ by
/// at most one, and every frame is in exactly one run.
pub fn split(frames: usize, parts: usize) -> Vec<(usize, usize)> {
    let parts = parts.clamp(1, frames.max(1));
    (0..parts)
        .map(|k| {
            let first = k * frames / parts;
            (first, (k + 1) * frames / parts - first)
        })
        .collect()
}

/// The value of `flag` in `args`, if present.
fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

/// `args` without the flags that name the whole video, and their values.
fn shared_arguments(args: &[String]) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut skip_value = false;
    for arg in args {
        if skip_value {
            skip_value = false;
        } else if WHOLE_VIDEO.contains(&arg.as_str()) {
            skip_value = true;
        } else {
            kept.push(arg.clone());
        }
    }
    kept
}

/// Renders `--video OUT --frames N --video-jobs K` as segments, when it is a video run that
/// can be split. `None` means it is not, or it is too short to split, and the caller renders
/// it in one process.
pub fn run(args: &[String]) -> Option<Result<(), String>> {
    let jobs: usize = value(args, "--video-jobs")?.parse().ok()?;
    let out = PathBuf::from(value(args, "--video")?);
    let frames: usize = value(args, "--frames")?.parse().ok()?;
    let fps: f64 = value(args, "--fps").map_or(Some(60.0), |v| v.parse().ok())?;
    let start: f64 = value(args, "--start").map_or(Some(0.0), |v| v.parse().ok())?;
    if jobs < 2 || !fps.is_finite() || fps <= 0.0 || !start.is_finite() || start < 0.0 {
        return None;
    }
    let segments = split(frames, (frames / MIN_FRAMES).min(SEGMENTS_PER_JOB * jobs));
    if segments.len() < 2 {
        return None;
    }
    let source = PathBuf::from(value(args, "--headless-document")?);
    let (document, _) = crate::persistence::load(&source).ok()?;
    if !drawn_the_same_in_every_run(&document) {
        return None;
    }
    let first_frame = (start * fps).round() as usize;
    Some(join(
        &out,
        &shared_arguments(args),
        &segments,
        first_frame,
        fps,
        jobs,
    ))
}

/// The time of frame `frame` in seconds. It reads back as the same frame at `fps`.
fn frame_seconds(frame: usize, fps: f64) -> f64 {
    frame as f64 / fps
}

/// Whether every run draws the same frames of `document`'s replay, so that segments can draw it. Two
/// things break that. A semi-transparent element is composited through an offscreen layer that keeps
/// the pixels of an earlier frame, and a picture is decoded asynchronously; either makes a frame
/// depend on the frames drawn before it. Such a document is drawn in one run, as before.
fn drawn_the_same_in_every_run(document: &Document) -> bool {
    document
        .elements
        .iter()
        .filter(|e| !e.hidden)
        .all(|e| e.style.opacity >= 1.0 && e.kind != "image")
}

/// The file one segment is written to, beside the output.
fn part_path(out: &Path, index: usize) -> PathBuf {
    out.with_extension(format!("segment{index}.mp4"))
}

fn join(
    out: &Path,
    shared: &[String],
    segments: &[(usize, usize)],
    first_frame: usize,
    fps: f64,
    jobs: usize,
) -> Result<(), String> {
    let exe = crate::process::this_program().map_err(|e| e.to_string())?;
    let parts: Vec<PathBuf> = (0..segments.len()).map(|k| part_path(out, k)).collect();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let failure: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(segments.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&(first, count)) = segments.get(index) else {
                        break;
                    };
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let segment = Segment {
                        exe: &exe,
                        shared,
                        part: &parts[index],
                        first: first_frame + first,
                        count,
                        fps,
                    };
                    if let Err(error) = segment.render() {
                        stop.store(true, Ordering::SeqCst);
                        failure
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .get_or_insert(error);
                    }
                }
            });
        }
    });
    let failed = failure
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let result = match failed {
        Some(error) => Err(error),
        None => concat(out, &parts),
    };
    for part in &parts {
        let _ = fs::remove_file(part);
    }
    result
}

/// One run of frames, drawn by one child process of this program.
struct Segment<'a> {
    exe: &'a Path,
    shared: &'a [String],
    part: &'a Path,
    /// The absolute index of the first frame.
    first: usize,
    count: usize,
    fps: f64,
}

impl Segment<'_> {
    fn render(&self) -> Result<(), String> {
        // The frame's time is what Rune's `--start` (an f64) and the app's `--replay-from` (an f32)
        // read back: Rust prints each value so that it parses to the same number.
        let start = frame_seconds(self.first, self.fps);
        let mut command = Command::new(self.exe);
        command
            .args(self.shared)
            .arg("--video")
            .arg(self.part)
            .args(["--frames", &self.count.to_string()])
            .args(["--start", &start.to_string()])
            .args(["--replay-from", &(start as f32).to_string()])
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY");
        let result =
            crate::ai::output_with_timeout(&mut command, SEGMENT_TIMEOUT).map_err(|e| {
                eprintln!("crtalo: a video segment did not run: {e}");
                "A video segment did not run (code start). The details are in the service log."
                    .to_owned()
            })?;
        if !result.status.success() || !self.part.is_file() {
            return Err(render_error(
                "Rendering a video segment",
                result.status.code(),
                &result.stderr,
            ));
        }
        Ok(())
    }
}

/// Joins the segments into `out`, copying their frames.
fn concat(out: &Path, parts: &[PathBuf]) -> Result<(), String> {
    let list = out.with_extension("segments.txt");
    let text: String = parts
        .iter()
        .map(|part| {
            format!(
                "file '{}'\n",
                part.display().to_string().replace('\'', "'\\''")
            )
        })
        .collect();
    fs::write(&list, text).map_err(|e| e.to_string())?;
    let mut command = Command::new("ffmpeg");
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(["-f", "concat", "-safe", "0", "-i"])
        .arg(&list)
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(out);
    let result = crate::ai::output_with_timeout(&mut command, JOIN_TIMEOUT);
    let _ = fs::remove_file(&list);
    let result = result.map_err(|e| {
        eprintln!("crtalo: ffmpeg did not run to join the video: {e}");
        "Joining the video segments did not run. The details are in the service log.".to_owned()
    })?;
    if !result.status.success() || !out.is_file() {
        return Err(render_error(
            "Joining the video segments",
            result.status.code(),
            &result.stderr,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Element;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn every_frame_is_in_exactly_one_run_and_the_runs_are_even() {
        for frames in 1..=400 {
            for parts in 1..=12 {
                let runs = split(frames, parts);
                let mut next = 0;
                for &(first, count) in &runs {
                    assert_eq!(first, next, "{frames} frames in {parts} parts: {runs:?}");
                    assert!(count >= 1, "{frames} frames in {parts} parts: {runs:?}");
                    next = first + count;
                }
                assert_eq!(next, frames, "{frames} frames in {parts} parts");
                let counts: Vec<usize> = runs.iter().map(|run| run.1).collect();
                let (least, most) = (counts.iter().min().unwrap(), counts.iter().max().unwrap());
                assert!(
                    most - least <= 1,
                    "{frames} frames in {parts} parts: {runs:?}"
                );
            }
        }
        assert_eq!(split(360, 8)[3], (135, 45));
    }

    #[test]
    fn a_segments_frame_time_reads_back_as_the_same_frame() {
        for fps in [24.0, 30.0, 60.0] {
            for frame in 0..5_000 {
                let seconds = frame_seconds(frame, fps);
                assert_eq!((seconds * fps).round() as usize, frame);
                // The text each child is given, read back the way Rune and the app read it.
                let text: f64 = seconds.to_string().parse().unwrap();
                assert_eq!(text, seconds);
            }
        }
    }

    #[test]
    fn a_segment_drops_the_flags_that_name_the_whole_video_and_keeps_the_rest() {
        let args = words(
            "--headless-document d.json --replay --video out.mp4 --frames 360 --start 1 --replay-from 1 --video-jobs 4 --fps 30 --replay-tip --replay-flow off --replay-narration /tmp/narration-timing.json",
        );
        assert_eq!(
            shared_arguments(&args),
            words(
                "--headless-document d.json --replay --fps 30 --replay-tip --replay-flow off --replay-narration /tmp/narration-timing.json"
            )
        );
    }

    #[test]
    fn only_a_long_enough_video_with_jobs_and_frames_is_split() {
        let with = |extra: &str| {
            let mut args = words("--headless-document d.json --replay --video out.mp4 --fps 30");
            args.extend(words(extra));
            args
        };
        // These return without starting a process: each is rendered in one run, as before.
        assert!(run(&with("--frames 360")).is_none(), "no --video-jobs");
        assert!(
            run(&with("--frames 360 --video-jobs 1")).is_none(),
            "one job"
        );
        assert!(run(&with("--video-jobs 4")).is_none(), "no --frames");
        assert!(
            run(&with("--frames 40 --video-jobs 4")).is_none(),
            "too short to split"
        );
        assert!(run(&with("--frames 360 --video-jobs 4 --start mark:end")).is_none());
    }

    #[test]
    fn a_picture_or_a_translucent_element_keeps_a_document_in_one_run() {
        let mut plain = Document::default();
        plain.elements.push(Element::new("freehand", 0.0, 0.0));
        assert!(drawn_the_same_in_every_run(&plain));
        let mut translucent = plain.clone();
        translucent.elements[0].style.opacity = 0.5;
        assert!(!drawn_the_same_in_every_run(&translucent));
        let mut hidden = translucent.clone();
        hidden.elements[0].hidden = true;
        assert!(
            drawn_the_same_in_every_run(&hidden),
            "a hidden element is not drawn"
        );
        let mut picture = plain.clone();
        picture.elements[0].kind = "image".into();
        assert!(!drawn_the_same_in_every_run(&picture));
    }

    #[test]
    fn the_default_jobs_are_between_one_and_four() {
        assert!((1..=4).contains(&default_jobs()));
    }

    #[test]
    fn a_slideshow_segment_keeps_its_style_flag() {
        let args = words(
            "--headless-document d.json --replay --replay-style slides --video out.mp4 --frames 360 --video-jobs 4 --fps 30",
        );
        assert_eq!(
            shared_arguments(&args),
            words("--headless-document d.json --replay --replay-style slides --fps 30")
        );
    }

    #[test]
    fn the_translucent_plan_fox_document_asked_for_segments_stays_in_one_run() {
        // The exact document tests/headless_render.rs renders with --video-jobs 2: the legacy
        // plan fox with its first element made translucent. run must refuse it, so its caller
        // in main.rs falls through and draws the whole video in one run.
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy-plan-fox.json");
        let (plain, _) = crate::persistence::load(&fixture).expect("the fixture loads");
        assert!(
            drawn_the_same_in_every_run(&plain),
            "the plain fixture is splittable, so only its translucency can refuse the copy below"
        );
        let mut document: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&fixture).unwrap()).unwrap();
        document["elements"][0]["hidden"] = serde_json::json!(false);
        document["elements"][0]["style"]["opacity"] = serde_json::json!(0.5);
        let root = std::env::temp_dir().join(format!(
            "crtalo-translucent-plan-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("translucent.json");
        fs::write(&source, document.to_string()).unwrap();
        let (translucent, _) = crate::persistence::load(&source).expect("the copy loads");
        assert!(
            !drawn_the_same_in_every_run(&translucent),
            "the translucent copy is not drawn the same in every run"
        );
        let out = root.join("asked.mp4");
        let args = words(&format!(
            "--headless-document {} --replay --video {} --frames 60 --video-jobs 2 --fps 30",
            source.display(),
            out.display()
        ));
        assert!(
            run(&args).is_none(),
            "asking for segments must not split the translucent document"
        );
        assert!(!out.exists(), "a refused split writes no video");
        let _ = fs::remove_dir_all(&root);
    }
}
