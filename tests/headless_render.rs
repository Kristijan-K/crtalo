//! The background service draws pictures and replay videos in a child process of this same binary.
//! It removes DISPLAY and WAYLAND_DISPLAY from that child on purpose, so a render never touches the
//! user's desktop (src/service.rs `render`, src/canvas_api/render.rs `run`). These tests run the
//! child that way with the same flags and check what it wrote. A Rune pin that needs a display to
//! take a `--snap` or a `--video` fails here, not later in the MCP tools.
//! Debug builds always take Rune's agent flags, so a release-only break shows only in a release run:
//! `cargo test --release --locked --test headless_render` is the build `bin/install` ships.
use reqwest::blocking::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// A new folder with its own HOME and XDG directories and a copy of the showcase document.
fn workspace() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "crtalo-headless-render-{}",
        Uuid::new_v4().simple()
    ));
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let assets = root.join("showcase.assets");
    fs::create_dir_all(&assets).unwrap();
    fs::copy(fixtures.join("showcase.json"), root.join("showcase.json")).unwrap();
    for entry in fs::read_dir(fixtures.join("showcase.assets")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), assets.join(entry.file_name())).unwrap();
    }
    root
}

/// Runs the binary as the service runs its render child: the showcase first, then the flags, with
/// no display in the environment.
fn render_child(root: &Path, flags: &[&str]) -> Output {
    render_document(root, &root.join("showcase.json"), flags)
}

/// `render_child` for the document at `document`.
fn render_document(root: &Path, document: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_crtalo"))
        .arg("--headless-document")
        .arg(document)
        .args(flags)
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap()
}

fn assert_succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "the render child failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A PNG of the given size with something drawn on it: more than 1% of pixels differ from the corner.
fn assert_drawn_png(path: &Path, width: u32, height: u32) {
    let picture = image::open(path)
        .unwrap_or_else(|e| panic!("{} is not a PNG: {e}", path.display()))
        .to_rgba8();
    assert_eq!(picture.dimensions(), (width, height), "{}", path.display());
    let corner = *picture.get_pixel(0, 0);
    let differing = picture.pixels().filter(|pixel| **pixel != corner).count();
    assert!(
        differing * 100 > picture.pixels().len(),
        "{} is blank: {differing} pixels differ from its corner",
        path.display()
    );
}

/// A small document with a red dotted flow along an arrow, for checking that replays animate
/// connectors and that stills and `--replay-flow off` do not draw particles.
fn flow_document(root: &Path) -> PathBuf {
    let document = serde_json::json!({
        "version": 2,
        "meta": {"title": "flow"},
        "viewport": {"pan_x": 0.0, "pan_y": 0.0, "zoom": 1.0},
        "elements": [
            {
                "id": "a",
                "kind": "rect",
                "x": 30.0,
                "y": 80.0,
                "w": 60.0,
                "h": 60.0,
                "style": {"stroke": "#112233", "fill": "#e0e0e0", "stroke_width": 2.0}
            },
            {
                "id": "b",
                "kind": "rect",
                "x": 230.0,
                "y": 80.0,
                "w": 60.0,
                "h": 60.0,
                "style": {"stroke": "#112233", "fill": "#e0e0e0", "stroke_width": 2.0}
            },
            {
                "id": "rel",
                "kind": "arrow",
                "x": 90.0,
                "y": 110.0,
                "w": 140.0,
                "h": 0.0,
                "points": [[0.0, 0.0], [140.0, 0.0]],
                "style": {
                    "stroke": "#112233",
                    "stroke_width": 3.0,
                    "arrow_end": "arrow",
                    "flow": {
                        "look": "dots",
                        "speed": 160.0,
                        "spacing": 28.0,
                        "color": "#ff0000",
                        "size": 4.0,
                        "delay": 0.0
                    }
                }
            }
        ]
    });
    let path = root.join("flow.json");
    fs::write(&path, document.to_string()).unwrap();
    path
}

/// Pixels of the flow's bright red particle colour.
fn red_pixels(image: &image::RgbaImage) -> usize {
    image
        .pixels()
        .filter(|p| p[0] > 180 && p[1] < 90 && p[2] < 90 && p[3] > 128)
        .count()
}

fn red_difference(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    let is_red = |p: &image::Rgba<u8>| p[0] > 180 && p[1] < 90 && p[2] < 90;
    a.pixels()
        .zip(b.pixels())
        .filter(|(p, q)| is_red(p) && p != q)
        .count()
        + a.pixels()
            .zip(b.pixels())
            .filter(|(p, q)| is_red(q) && p != q)
            .count()
}

#[test]
fn the_service_child_draws_a_document_png_without_a_display() {
    let root = workspace();
    let png = root.join("page.png");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--fit",
            "--plain",
            "--size",
            "1200x800",
            "--scale",
            "1",
            "--snap",
            png.to_str().unwrap(),
            "--frames",
            "1",
        ],
    );
    assert_succeeded(&output);
    assert_drawn_png(&png, 1200, 800);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_picture_path_draws_at_its_own_size_without_a_display() {
    let root = workspace();
    let png = root.join("picture.png");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--size",
            "600x400",
            "--scale",
            "1",
            "--snap",
            png.to_str().unwrap(),
            "--frames",
            "1",
        ],
    );
    assert_succeeded(&output);
    assert_drawn_png(&png, 600, 400);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_portrait_export_keeps_its_exact_size_and_chosen_theme() {
    // The Export dialog's portrait output uses --size and --theme; the renderer must keep both
    // rather than fitting the page back to the window's landscape shape.
    let root = workspace();
    let png = root.join("portrait.png");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "dark",
            "--view",
            "0,0,540,960",
            "--size",
            "540x960",
            "--scale",
            "1",
            "--snap",
            png.to_str().unwrap(),
            "--frames",
            "1",
        ],
    );
    assert_succeeded(&output);
    assert_drawn_png(&png, 540, 960);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_export_child_writes_a_pdf_without_a_display() {
    // The service's PDF export is this child with --export: the same SVG, written as a PDF.
    let root = workspace();
    let pdf = root.join("drawing.pdf");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--fit",
            "--size",
            "1200x800",
            "--scale",
            "1",
            "--export",
            pdf.to_str().unwrap(),
        ],
    );
    assert_succeeded(&output);
    let bytes = fs::read(&pdf).unwrap();
    assert!(
        bytes.starts_with(b"%PDF-"),
        "not a PDF: {:?}",
        &bytes[..8.min(bytes.len())]
    );
    assert!(
        bytes.windows(5).any(|w| w == b"%%EOF"),
        "the PDF has no end marker"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_service_child_renders_a_short_replay_video_without_a_display() {
    // The service's replay for a 1.5 s video: 1 s of replay, 45 frames at 30 fps, with the tip.
    let root = workspace();
    let mp4 = root.join("replay.mp4");
    let output = render_child(
        &root,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--fit",
            "--plain",
            "--size",
            "1200x800",
            "--scale",
            "1",
            "--replay",
            "--replay-duration",
            "1",
            "--video",
            mp4.to_str().unwrap(),
            "--fps",
            "30",
            "--frames",
            "45",
            "--replay-tip",
        ],
    );
    assert_succeeded(&output);
    let bytes = fs::read(&mp4).unwrap();
    assert!(
        bytes.len() > 1024 && &bytes[4..8] == b"ftyp",
        "the replay is not an MP4 ({} bytes)",
        bytes.len()
    );
    let _ = fs::remove_dir_all(&root);
}

/// The flags of a short replay at 320x240, 30 frames a second, with `extra` added.
fn replay_args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec![
        "--canvas-only",
        "--theme",
        "light",
        "--fit",
        "--plain",
        "--size",
        "320x240",
        "--scale",
        "1",
        "--replay",
        "--replay-duration",
        "1",
        "--fps",
        "30",
    ];
    args.extend_from_slice(extra);
    args
}

/// A document every run draws the same way: the legacy plan fox, with ellipses, strokes and text
/// and no picture or translucent element. It is copied to the folder as `plain.json`.
fn plain_document(root: &Path) -> PathBuf {
    let path = root.join("plain.json");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy-plan-fox.json");
    fs::copy(fixture, &path).unwrap();
    path
}

/// The plain document with its first element made translucent: a document drawn in one run.
fn translucent_document(root: &Path) -> PathBuf {
    let mut document: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(plain_document(root)).unwrap()).unwrap();
    document["elements"][0]["hidden"] = serde_json::json!(false);
    document["elements"][0]["style"]["opacity"] = serde_json::json!(0.5);
    let path = root.join("translucent.json");
    fs::write(&path, document.to_string()).unwrap();
    path
}

/// The RGBA pixels of a PNG frame the child drew.
fn frame_pixels(dir: &Path, index: usize) -> image::RgbaImage {
    let path = dir.join(format!("frame_{index:04}.png"));
    image::open(&path)
        .unwrap_or_else(|e| panic!("{} is not a PNG: {e}", path.display()))
        .to_rgba8()
}

#[test]
fn a_replay_segment_draws_the_frames_a_single_replay_draws() {
    // `--video-jobs` draws each segment in its own child from the segment's first frame, and the
    // frames must match the single run's: the same pixels, within a small tolerance for drivers.
    const TOLERANCE: u8 = 2;
    let root = workspace();
    let document = plain_document(&root);
    let whole = root.join("whole");
    let first = root.join("first");
    let second = root.join("second");
    let (whole_s, first_s, second_s) = (
        whole.to_str().unwrap(),
        first.to_str().unwrap(),
        second.to_str().unwrap(),
    );
    let output = render_document(
        &root,
        &document,
        &replay_args(&["--out", whole_s, "--frames", "30"]),
    );
    assert_succeeded(&output);
    let output = render_document(
        &root,
        &document,
        &replay_args(&[
            "--out",
            first_s,
            "--frames",
            "15",
            "--start",
            "0",
            "--replay-from",
            "0",
        ]),
    );
    assert_succeeded(&output);
    let output = render_document(
        &root,
        &document,
        &replay_args(&[
            "--out",
            second_s,
            "--frames",
            "15",
            "--start",
            "0.5",
            "--replay-from",
            "0.5",
        ]),
    );
    assert_succeeded(&output);
    for frame in 0..30 {
        let (dir, index) = if frame < 15 {
            (&first, frame)
        } else {
            (&second, frame - 15)
        };
        let single = frame_pixels(&whole, frame);
        let segment = frame_pixels(dir, index);
        assert_eq!(single.dimensions(), segment.dimensions(), "frame {frame}");
        let worst = single
            .as_raw()
            .iter()
            .zip(segment.as_raw())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            worst <= TOLERANCE,
            "frame {frame} differs by {worst} levels"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

/// Every frame of an MP4, as RGB24 bytes, decoded by ffmpeg.
fn decoded_frames(path: &Path, width: usize, height: usize) -> Vec<Vec<u8>> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
        .stdout
        .chunks_exact(width * height * 3)
        .map(<[u8]>::to_vec)
        .collect()
}

fn mean_difference(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| f64::from(x.abs_diff(*y)))
        .sum::<f64>()
        / a.len() as f64
}

#[test]
fn a_video_joined_from_segments_has_every_frame_in_order_and_the_look_of_one_run() {
    // Sixty frames are two segments of thirty. The joined file is encoded per segment, so its bits
    // differ from one run's. Two encodes of the same frames differ by under a level a pixel on
    // average (the encoder's noise), so each frame is checked against that, and the whole video is
    // checked for order: shifted by a frame, it would sit nearer the neighbours' frames.
    let root = workspace();
    let document = plain_document(&root);
    let single = root.join("single.mp4");
    let joined = root.join("joined.mp4");
    let output = render_document(
        &root,
        &document,
        &replay_args(&["--video", single.to_str().unwrap(), "--frames", "60"]),
    );
    assert_succeeded(&output);
    let output = render_document(
        &root,
        &document,
        &replay_args(&[
            "--video",
            joined.to_str().unwrap(),
            "--frames",
            "60",
            "--video-jobs",
            "2",
        ]),
    );
    assert_succeeded(&output);
    let one = decoded_frames(&single, 320, 240);
    let two = decoded_frames(&joined, 320, 240);
    assert_eq!(one.len(), 60, "the single run");
    assert_eq!(two.len(), 60, "the joined video");
    let mut own_total = 0.0;
    let mut next_total = 0.0;
    let mut previous_total = 0.0;
    for frame in 0..60 {
        let own = mean_difference(&two[frame], &one[frame]);
        assert!(
            own < 3.0,
            "frame {frame}: {own:.2} levels a pixel from the single run's"
        );
        own_total += own;
        if frame + 1 < 60 {
            next_total += mean_difference(&two[frame], &one[frame + 1]);
        }
        if frame > 0 {
            previous_total += mean_difference(&two[frame], &one[frame - 1]);
        }
    }
    assert!(
        own_total < next_total && own_total < previous_total,
        "the joined frames are out of order: own {own_total:.1}, one frame later {next_total:.1}, one earlier {previous_total:.1}"
    );
    let _ = fs::remove_dir_all(&root);
}

/// 'bytes' with the digits of its one x264 'threads=N' SEI token replaced by 'x'.
/// Rune spawns ffmpeg with fixed libx264 arguments and no '-threads' option (and Crtalo exposes
/// none), so x264 chooses its thread count when the encoder starts -- two encodes of the same
/// frames in one test run have stamped 'threads=6' and 'threads=7'. That digit is encoder
/// metadata in the SEI, not a frame, so it is the one token a byte comparison may not hold fixed.
fn without_x264_thread_count(bytes: &[u8], path: &Path) -> Vec<u8> {
    let needle = b" threads=";
    let mut tokens = Vec::new();
    for start in bytes
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == needle)
        .map(|(start, _)| start)
    {
        let first = start + needle.len();
        let mut last = first;
        while last < bytes.len() && bytes[last].is_ascii_digit() {
            last += 1;
        }
        if last > first && bytes[last..].starts_with(b" lookahead_threads=") {
            tokens.push((first, last));
        }
    }
    assert_eq!(
        tokens.len(),
        1,
        "{}: expected exactly one x264 SEI thread count, found {}",
        path.display(),
        tokens.len()
    );
    let (first, last) = tokens[0];
    let mut normalized = Vec::with_capacity(bytes.len());
    normalized.extend_from_slice(&bytes[..first]);
    normalized.push(b'x');
    normalized.extend_from_slice(&bytes[last..]);
    normalized
}

/// The video stream's ffprobe fields (codec, size, frame rate, frame count, duration) and every
/// frame's 'pts_time', as ffprobe prints them.
fn video_shape_and_frame_times(
    path: &Path,
) -> (std::collections::BTreeMap<String, String>, Vec<f64>) {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0"])
        .args([
            "-show_entries",
            "stream=codec_name,width,height,avg_frame_rate,nb_frames,duration",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let shape: std::collections::BTreeMap<String, String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0"])
        .args(["-show_entries", "frame=pts_time", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let times: Vec<f64> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| {
            line.trim()
                .parse()
                .unwrap_or_else(|e| panic!("{}: bad frame time {line:?}: {e}", path.display()))
        })
        .collect();
    (shape, times)
}

#[test]
fn a_document_that_cannot_be_split_is_the_same_video_in_one_run() {
    // A translucent element keeps its document in one run, so asking for segments changes nothing:
    // the encoder gets the same frames and writes the same video. The segmenter tests in
    // src/canvas_api/segments.rs prove the refusal itself (the predicate test, and
    // the_translucent_plan_fox_document_asked_for_segments_stays_in_one_run for this document);
    // this test proves the result end to end.
    //
    // Raw bytes are compared apart from the x264 SEI thread count alone (see
    // without_x264_thread_count): Rune's ffmpeg arguments carry no -threads option to pin, and
    // two one-run encodes stamp a different count. Everything else is exact -- the remaining
    // bytes, every decoded frame's pixels and every frame's timestamp -- so a split cannot hide:
    // a video joined from separately encoded segments differs in bytes far beyond that token,
    // and a translucent document drawn from a segment's first frame would decode differently.
    let root = workspace();
    let document = translucent_document(&root);
    let single = root.join("single.mp4");
    let asked = root.join("asked.mp4");
    let output = render_document(
        &root,
        &document,
        &replay_args(&["--video", single.to_str().unwrap(), "--frames", "60"]),
    );
    assert_succeeded(&output);
    let output = render_document(
        &root,
        &document,
        &replay_args(&[
            "--video",
            asked.to_str().unwrap(),
            "--frames",
            "60",
            "--video-jobs",
            "2",
        ]),
    );
    assert_succeeded(&output);
    assert_eq!(
        without_x264_thread_count(&fs::read(&single).unwrap(), &single),
        without_x264_thread_count(&fs::read(&asked).unwrap(), &asked),
        "asking for segments changed the one-run video beyond the encoder's SEI thread count"
    );
    let one = decoded_frames(&single, 320, 240);
    let two = decoded_frames(&asked, 320, 240);
    assert_eq!(one.len(), 60, "the single run");
    assert_eq!(two.len(), 60, "asking for segments");
    for (frame, (single_frame, asked_frame)) in one.iter().zip(&two).enumerate() {
        assert_eq!(
            single_frame, asked_frame,
            "frame {frame} of the segment-asked video differs from the single run's"
        );
    }
    let (single_shape, single_times) = video_shape_and_frame_times(&single);
    let (asked_shape, asked_times) = video_shape_and_frame_times(&asked);
    assert_eq!(single_shape, asked_shape, "the videos' streams differ");
    for (key, expected) in [
        ("codec_name", "h264"),
        ("width", "320"),
        ("height", "240"),
        ("avg_frame_rate", "30/1"),
        ("nb_frames", "60"),
    ] {
        assert_eq!(
            single_shape.get(key).map(String::as_str),
            Some(expected),
            "single run stream {key}"
        );
    }
    let duration: f64 = single_shape["duration"].parse().unwrap();
    assert!(
        (duration - 2.0).abs() < 1e-6,
        "single run duration is {duration}s, not 60 frames at 30 fps"
    );
    assert_eq!(single_times, asked_times, "the videos' frame times differ");
    assert_eq!(single_times.len(), 60, "the single run's frame times");
    for (frame, time) in single_times.iter().enumerate() {
        let expected = frame as f64 / 30.0;
        assert!(
            (time - expected).abs() < 1e-6,
            "frame {frame} is at {time}s, not {expected}s"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

/// A document with one 400 by 200 picture, solid marker green and redacted on its left half, with
/// the picture beside it in `redacted.assets`.
fn redacted_picture_document(root: &Path) -> PathBuf {
    // An asset is named by its content's SHA-256, as the app names the files it stores.
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(200, 100, image::Rgba([18, 200, 40, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let bytes = png.into_inner();
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let asset = format!("sha256-{digest}.png");
    let folder = root.join("redacted.assets");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(&asset), &bytes).unwrap();
    let document = serde_json::json!({
        "version": 2,
        "meta": {"title": "redaction"},
        "viewport": {"pan_x": 0, "pan_y": 0, "zoom": 1},
        "elements": [{
            "id": "picture",
            "kind": "image",
            "x": 100,
            "y": 100,
            "w": 400,
            "h": 200,
            "style": {"stroke": "transparent", "fill": "transparent"},
            "image": {"asset": asset, "natural": [200, 100], "redact": [[0.0, 0.0, 0.5, 1.0]]}
        }]
    });
    let path = root.join("redacted.json");
    fs::write(&path, document.to_string()).unwrap();
    path
}

#[test]
fn a_redacted_picture_is_drawn_black_in_the_png_export() {
    let root = workspace();
    let document = redacted_picture_document(&root);
    let png = root.join("redacted.png");
    let output = render_document(
        &root,
        &document,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--fit",
            "--size",
            "600x400",
            "--scale",
            "1",
            "--snap",
            png.to_str().unwrap(),
            "--frames",
            "1",
        ],
    );
    assert_succeeded(&output);
    let picture = image::open(&png).unwrap().to_rgba8();
    assert_eq!(picture.dimensions(), (600, 400));
    // The picture is the only thing drawn, so its redacted half is the black share of its pixels.
    let (mut black, mut green) = (0usize, 0usize);
    for pixel in picture.pixels() {
        let [r, g, b, _] = pixel.0;
        if r < 40 && g < 40 && b < 40 {
            black += 1;
        } else if r.abs_diff(18) < 40 && g.abs_diff(200) < 40 && b.abs_diff(40) < 40 {
            green += 1;
        }
    }
    assert!(
        green > 0,
        "the picture is not drawn: no green pixels in {png:?}"
    );
    let share = black as f64 / (black + green) as f64;
    assert!(
        (0.45..=0.55).contains(&share),
        "the redaction is {share:.3} of the picture's pixels, not its left half ({black} black, {green} green)"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_redacted_picture_is_black_in_the_replay_video() {
    let root = workspace();
    let document = redacted_picture_document(&root);
    let mp4 = root.join("redacted.mp4");
    let output = render_document(
        &root,
        &document,
        &replay_args(&["--video", mp4.to_str().unwrap(), "--frames", "45"]),
    );
    assert_succeeded(&output);
    let frames = decoded_frames(&mp4, 320, 240);
    let last = frames.last().expect("the replay has a frame");
    let (mut black, mut green) = (0usize, 0usize);
    for pixel in last.as_chunks::<3>().0 {
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]];
        if r < 60 && g < 60 && b < 60 {
            black += 1;
        } else if r.abs_diff(18) < 60 && g.abs_diff(200) < 60 && b.abs_diff(40) < 60 {
            green += 1;
        }
    }
    assert!(green > 0, "the picture is not in the video");
    let share = black as f64 / (black + green) as f64;
    assert!(
        (0.40..=0.60).contains(&share),
        "the redaction is {share:.3} of the picture in the video, not its left half ({black} black, {green} green)"
    );
    let _ = fs::remove_dir_all(&root);
}

/// A 200 by 100 checkerboard picture, pixelated over its left half, with the picture beside it
/// in `obscured.assets`. The checkerboard has high variance so pixelation is unmistakable.
fn obscured_picture_document(root: &Path) -> (PathBuf, image::RgbaImage) {
    let mut source = image::RgbaImage::from_pixel(200, 100, image::Rgba([255, 255, 255, 255]));
    for y in 0..100u32 {
        for x in 0..200u32 {
            if (x / 4 + y / 4) % 2 == 0 {
                source.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    source.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let bytes = png.into_inner();
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let asset = format!("sha256-{digest}.png");
    let folder = root.join("obscured.assets");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(&asset), &bytes).unwrap();
    let document = serde_json::json!({
        "version": 2,
        "meta": {"title": "obscure"},
        "viewport": {"pan_x": 0, "pan_y": 0, "zoom": 1},
        "elements": [{
            "id": "picture",
            "kind": "image",
            "x": 0,
            "y": 0,
            "w": 200,
            "h": 100,
            "style": {"stroke": "transparent", "fill": "transparent", "corner_radius": 0},
            "image": {
                "asset": asset,
                "natural": [200, 100],
                "obscure": [{
                    "rect": [0.0, 0.0, 0.5, 1.0],
                    "kind": "pixelate",
                    "strength": 0.08
                }]
            }
        }]
    });
    let path = root.join("obscured.json");
    fs::write(&path, document.to_string()).unwrap();
    (path, source)
}

/// The CPU engine's pixelate result for an opaque source, as the picture is drawn at its own
/// natural size.
fn pixelated(source: &image::RgbaImage, rect: [f32; 4], strength: f32) -> image::RgbaImage {
    let (w, h) = source.dimensions();
    let span = |start: f32, length: f32, side: u32| -> (u32, u32) {
        let side = side as f32;
        let from = (start * side).floor().max(0.0).min(side);
        let to = ((start + length) * side).ceil().max(from).min(side);
        (from as u32, to as u32)
    };
    let (x0, x1) = span(rect[0], rect[2], w);
    let (y0, y1) = span(rect[1], rect[3], h);
    let block = (strength * w.max(h) as f32).round().max(2.0) as u32;
    let mut out = source.clone();
    let mut y = y0;
    while y < y1 {
        let by = (y + block).min(y1);
        let mut x = x0;
        while x < x1 {
            let bx = (x + block).min(x1);
            let (mut alpha_sum, mut sums) = (0u64, [0u64; 3]);
            for py in y..by {
                for px in x..bx {
                    let pixel = source.get_pixel(px, py).0;
                    let alpha = pixel[3] as u64;
                    alpha_sum += alpha;
                    for channel in 0..3 {
                        sums[channel] += pixel[channel] as u64 * alpha;
                    }
                }
            }
            let count = u64::from(bx - x) * u64::from(by - y);
            let alpha = ((alpha_sum + count / 2) / count) as u8;
            let mut colour = [0u8; 4];
            for channel in 0..3 {
                colour[channel] = (sums[channel] + alpha_sum / 2)
                    .checked_div(alpha_sum)
                    .unwrap_or(0) as u8;
            }
            colour[3] = alpha;
            for py in y..by {
                for px in x..bx {
                    out.put_pixel(px, py, image::Rgba(colour));
                }
            }
            x = bx;
        }
        y = by;
    }
    out
}

/// Luma variance over a box of a picture.
fn luma_variance(picture: &image::RgbaImage, [x0, y0, x1, y1]: [u32; 4]) -> f64 {
    let mut values = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let p = picture.get_pixel(x, y).0;
            values.push(0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64);
        }
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64
}

#[test]
fn an_obscured_picture_is_pixelated_in_the_png_export() {
    let root = workspace();
    let (document, source) = obscured_picture_document(&root);
    let png = root.join("obscured.png");
    let output = render_document(
        &root,
        &document,
        &[
            "--canvas-only",
            "--theme",
            "light",
            "--plain",
            "--view",
            "0,0,200,100",
            "--size",
            "200x100",
            "--scale",
            "1",
            "--snap",
            png.to_str().unwrap(),
            "--frames",
            "1",
        ],
    );
    assert_succeeded(&output);
    let picture = image::open(&png).unwrap().to_rgba8();
    assert_eq!(picture.dimensions(), (200, 100));
    let expected = pixelated(&source, [0.0, 0.0, 0.5, 1.0], 0.08);
    let region = [0u32, 0, 100, 100];
    assert!(
        luma_variance(&picture, region) * 20.0 < luma_variance(&source, region),
        "the pixelated half still has the original variance"
    );
    for y in region[1]..region[3] {
        for x in region[0]..region[2] {
            let got = picture.get_pixel(x, y).0;
            let want = expected.get_pixel(x, y).0;
            for channel in 0..4 {
                assert!(
                    got[channel].abs_diff(want[channel]) <= 3,
                    "({x}, {y}) channel {channel}: got {got:?}, want {want:?}"
                );
            }
        }
    }
    // The unobscured half is untouched.
    for y in 0..100u32 {
        for x in 100..200u32 {
            let got = picture.get_pixel(x, y).0;
            let want = source.get_pixel(x, y).0;
            for channel in 0..4 {
                assert!(
                    got[channel].abs_diff(want[channel]) <= 3,
                    "outside ({x}, {y}) channel {channel}: got {got:?}, want {want:?}"
                );
            }
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_obscured_picture_is_pixelated_in_the_replay_video() {
    let root = workspace();
    let (document, source) = obscured_picture_document(&root);
    let mp4 = root.join("obscured.mp4");
    let output = render_document(
        &root,
        &document,
        &replay_args(&[
            "--view",
            "0,0,320,240",
            "--video",
            mp4.to_str().unwrap(),
            "--frames",
            "45",
        ]),
    );
    assert_succeeded(&output);
    let frames = decoded_frames(&mp4, 320, 240);
    let last = frames.last().expect("the replay has a frame");
    assert_eq!(last.len(), 320 * 240 * 3);
    let frame = image::RgbImage::from_raw(320, 240, last.clone()).unwrap();
    let expected = pixelated(&source, [0.0, 0.0, 0.5, 1.0], 0.08);
    let to_rgba = |p: &image::Rgb<u8>| image::Rgba([p.0[0], p.0[1], p.0[2], 255]);
    let mut decoded_region = image::RgbaImage::new(100, 100);
    for y in 0..100u32 {
        for x in 0..100u32 {
            let pixel = frame.get_pixel(x, y);
            decoded_region.put_pixel(x, y, to_rgba(pixel));
            let want = expected.get_pixel(x, y).0;
            for channel in 0..3 {
                assert!(
                    pixel.0[channel].abs_diff(want[channel]) <= 12,
                    "video ({x}, {y}) channel {channel}: got {:?}, want {want:?}",
                    pixel.0
                );
            }
        }
    }
    let source_region = image::imageops::crop_imm(&source, 0, 0, 100, 100).to_image();
    assert!(
        luma_variance(&decoded_region, [0, 0, 100, 100]) * 10.0
            < luma_variance(&source_region, [0, 0, 100, 100]),
        "the pixelated region of the video still has the original variance"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn flow_particles_animate_in_replay_frames_and_stop_with_replay_flow_off() {
    let root = workspace();
    let document = flow_document(&root);
    let on = root.join("flow-on");
    let off = root.join("flow-off");
    let (on_s, off_s) = (on.to_str().unwrap(), off.to_str().unwrap());
    let output = render_document(
        &root,
        &document,
        &replay_args(&["--out", on_s, "--frames", "30", "--replay-speed", "10"]),
    );
    assert_succeeded(&output);
    let output = render_document(
        &root,
        &document,
        &replay_args(&[
            "--out",
            off_s,
            "--frames",
            "30",
            "--replay-speed",
            "10",
            "--replay-flow",
            "off",
        ]),
    );
    assert_succeeded(&output);

    let frames: Vec<image::RgbaImage> = (0..30).map(|i| frame_pixels(&on, i)).collect();
    let red: Vec<usize> = frames.iter().map(red_pixels).collect();
    assert!(
        red.iter().any(|&n| n > 0),
        "the flowing connector never drew its red particles: {red:?}"
    );
    let moved = frames
        .windows(2)
        .filter(|pair| red_difference(&pair[0], &pair[1]) > 8)
        .count();
    assert!(
        moved >= 5,
        "the flow particles did not move across frames: only {moved} frame pairs changed red pixels"
    );
    for i in 0..30 {
        let still = frame_pixels(&off, i);
        assert_eq!(
            red_pixels(&still),
            0,
            "frame {i} drew flow particles with --replay-flow off"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

/// A running headless service on its own port, data folders and token, for end-to-end tests.
struct RunningService {
    child: Child,
    port: u16,
    token: String,
    root: PathBuf,
}

impl Drop for RunningService {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[cfg(unix)]
fn owner_only(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[cfg(not(unix))]
fn owner_only(_path: &Path) {}

#[cfg(unix)]
fn private_folder(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(not(unix))]
fn private_folder(path: &Path) {
    fs::create_dir_all(path).unwrap();
}

fn spawn_service(label: &str, settings: &Value) -> RunningService {
    let root = std::env::temp_dir().join(format!(
        "crtalo-narrated-{label}-{}",
        Uuid::new_v4().simple()
    ));
    let data = root.join("data");
    private_folder(&data);
    for dir in [
        root.join("home"),
        root.join("config"),
        root.join("state"),
        root.join("data-home"),
        root.join("cache"),
    ] {
        fs::create_dir_all(&dir).unwrap();
    }
    let config = root.join("config/crtalo");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("settings.json"),
        serde_json::to_vec(settings).unwrap(),
    )
    .unwrap();
    let token = Uuid::new_v4().simple().to_string() + &Uuid::new_v4().simple().to_string();
    let token_file = root.join("service-token");
    fs::write(&token_file, &token).unwrap();
    owner_only(&token_file);
    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_crtalo"))
        .arg("--serve")
        .arg("--token-file")
        .arg(&token_file)
        .arg("--port")
        .arg(port.to_string())
        .arg("--data-dir")
        .arg(&data)
        .env("HOME", root.join("home"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data-home"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the crtalo service starts");
    RunningService {
        child,
        port,
        token,
        root,
    }
}

/// Starts a service and waits until its MCP endpoint actually answers `tools/list`; a port picked
/// just before spawning can be taken by a parallel test, so a failed attempt is retried.
fn start_service(label: &str, settings: &Value) -> RunningService {
    for _ in 0..4 {
        let mut service = spawn_service(label, settings);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            if service.child.try_wait().ok().flatten().is_some() {
                break;
            }
            if TcpStream::connect(("127.0.0.1", service.port)).is_ok() {
                let ready = Client::new()
                    .post(format!("http://127.0.0.1:{}/mcp", service.port))
                    .header("authorization", format!("Bearer {}", service.token))
                    .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}))
                    .send()
                    .is_ok_and(|reply| reply.status().is_success());
                if ready {
                    return service;
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    panic!("the crtalo service did not start");
}

fn rpc(service: &RunningService, method: &str, params: Value) -> Value {
    let client = Client::new();
    let reply: Value = client
        .post(format!("http://127.0.0.1:{}/mcp", service.port))
        .header("authorization", format!("Bearer {}", service.token))
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .send()
        .expect("the service answers")
        .json()
        .expect("a JSON reply");
    reply.get("result").cloned().unwrap_or(reply)
}

fn script_call(service: &RunningService, arguments: Value) -> Value {
    let result = rpc(
        service,
        "tools/call",
        json!({"name": "script", "arguments": arguments}),
    );
    let text = result["content"][0]["text"].as_str().unwrap_or("null");
    let value: Value = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
    assert!(
        !(result["isError"] == true) && value["ok"] == true,
        "{arguments}: {value}"
    );
    value
}

/// First non-silent sample (absolute amplitude above `threshold`) decoded from an MP4's audio.
fn audio_onsets(path: &Path, threshold: i16) -> Vec<f64> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-map", "0:a", "-ac", "1", "-ar", "48000", "-f", "s16le", "-",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<i16> = output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes(*p))
        .collect();
    let mut onsets = Vec::new();
    let (mut sounding, mut quiet_since) = (false, 0.0f64);
    for (i, sample) in samples.into_iter().enumerate() {
        let loud = sample.unsigned_abs() > threshold as u16;
        if loud {
            if !sounding {
                onsets.push(i as f64 / 48_000.0);
                sounding = true;
            }
            quiet_since = i as f64 / 48_000.0;
        } else if sounding && i as f64 / 48_000.0 - quiet_since > 0.15 {
            sounding = false;
        }
    }
    onsets
}

#[test]
fn a_narrated_mp4_has_an_audio_stream_aligned_to_its_scenes() {
    // A fake engine: ffmpeg speaks 0.4 s of a 440 Hz tone (the text itself does not matter for
    // timing). Each scene's clip starts at scene arrival + lead-in (0.4 s), so with two 3 s
    // slides and a cut between them the onsets are at 0.4 s and 3.4 s.
    let settings = json!({
        "voice": {
            "engine": "command",
            "command": {
                "program": "ffmpeg",
                "args": [
                    "-v", "error", "-nostdin", "-f", "lavfi", "-i",
                    "sine=frequency=440:duration=0.4", "-y", "{out}"
                ]
            }
        }
    });
    let service = start_service("audio", &settings);
    let opened = script_call(
        &service,
        json!({"code": "return crtalo.open({title: 'Narrated tour', mode: 'diagram'})"}),
    )["value"]
        .clone();
    let id = opened["id"].as_str().expect("drawing id").to_owned();
    let revision = opened["revision"].clone();
    let edit = json!({
        "id": id,
        "revision": revision,
        "code": "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[50,50],box:[180,100],label:'One'},{id:'b',kind:'rect',at:[550,50],box:[180,100],label:'Two'}]}); canvas.scenes({set:[{id:'s1',at:[0,0],box:[320,220],label:'One',show_for:3.0,narration:'Open the first door and look inside.'},{id:'s2',at:[480,0],box:[320,220],label:'Two',show_for:3.0,transition:'cut',narration:'Then close it gently behind you.'}],slides:{narration:{lead_in:0.4,tail:0.4,rate:1.0}}}); return canvas.finish({summary:'two narrated scenes'});"
    });
    let edited = script_call(&service, edit);
    assert_eq!(edited["ok"], true, "{edited}");
    let started = script_call(
        &service,
        json!({"code": format!("return crtalo.export({})", json!({
            "id": id,
            "format": "mp4",
            "camera": "scenes",
            "style": "slides",
            "rest": "skip",
            "seconds": 6,
            "width": 320,
            "height": 240,
            "narration": true,
            "subtitles": ["burned", "track", "files"]
        }))}),
    )["value"]
        .clone();
    assert_eq!(started["status"], "running", "{started}");
    let waited = script_call(
        &service,
        json!({"code": format!("return crtalo.wait({})", json!({"id": id, "seconds": 60}))}),
    )["value"]
        .clone();
    assert_eq!(waited["status"], "succeeded", "{waited}");
    let mp4 = PathBuf::from(waited["mp4_path"].as_str().expect("the mp4 path"));
    assert!(mp4.is_file(), "{}", mp4.display());
    let narration = &waited["narration"];
    assert_eq!(narration["scenes"], 2, "{waited}");
    assert!(
        narration["seconds"]
            .as_f64()
            .is_some_and(|seconds| seconds > 0.0),
        "{waited}"
    );
    assert_eq!(narration["engine"], "command", "{waited}");
    assert!(narration["leaves_machine"].is_null(), "{waited}");
    assert_eq!(
        waited["srt_path"].as_str().map(str::to_owned),
        Some(mp4.with_extension("srt").to_string_lossy().into_owned()),
        "{waited}"
    );
    assert_eq!(
        waited["vtt_path"].as_str().map(str::to_owned),
        Some(mp4.with_extension("vtt").to_string_lossy().into_owned()),
        "{waited}"
    );
    assert!(
        waited.get("progress").is_none(),
        "progress clears when done: {waited}"
    );
    // The decoded audio starts with the two clips at 0.4 s and 3.4 s, within one 30 fps frame.
    let onsets = audio_onsets(&mp4, 800);
    assert!(onsets.len() >= 2, "audio onsets {onsets:?}");
    for (found, expected) in onsets.iter().zip([0.4f64, 3.4]) {
        assert!(
            (found - expected).abs() <= 1.0 / 30.0 + 0.03,
            "audio starts at {found:.3}s, expected {expected:.3}s (all {onsets:?})"
        );
    }
    // Subtitle files sit beside the MP4 named for it.
    let srt = mp4.with_extension("srt");
    let vtt = mp4.with_extension("vtt");
    let srt_text = fs::read_to_string(&srt).unwrap_or_else(|e| panic!("{}: {e}", srt.display()));
    assert!(srt_text.contains("Open the first door"), "{srt_text}");
    assert!(srt_text.contains("Then close it gently"), "{srt_text}");
    let vtt_text = fs::read_to_string(&vtt).unwrap_or_else(|e| panic!("{}: {e}", vtt.display()));
    assert!(vtt_text.starts_with("WEBVTT"), "{vtt_text}");
    // The MP4 carries an AAC audio stream and a mov_text subtitle track.
    let streams = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(&mp4)
        .output()
        .unwrap();
    let streams = String::from_utf8_lossy(&streams.stdout);
    assert!(streams.contains("aac"), "{streams}");
    assert!(streams.contains("mov_text"), "{streams}");
    // Burned captions: the lower middle has the dark caption backdrop while the cue is active,
    // and not after it ends.
    let dark_center_bottom = |frame: &[u8]| {
        let mut dark = 0;
        for y in 150..230 {
            for x in 80..240 {
                let i = (y * 320 + x) * 3;
                if frame[i] < 90 && frame[i + 1] < 90 && frame[i + 2] < 90 {
                    dark += 1;
                }
            }
        }
        dark
    };
    let frames = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&mp4)
        .args([
            "-vf",
            "select=eq(n\\,18)+eq(n\\,45)",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        frames.status.success(),
        "{}",
        String::from_utf8_lossy(&frames.stderr)
    );
    let bytes = frames.stdout;
    assert!(
        bytes.len() >= 320 * 240 * 3 * 2,
        "two frames decoded: {}",
        bytes.len()
    );
    let during = dark_center_bottom(&bytes[..320 * 240 * 3]);
    let after = dark_center_bottom(&bytes[320 * 240 * 3..]);
    assert!(
        during > after + 2000,
        "burned caption not visible: dark pixels during {during}, after {after}"
    );
}

#[cfg(unix)]
#[test]
fn a_fixed_camera_narration_export_is_refused_before_the_voice_program_runs() {
    let root =
        std::env::temp_dir().join(format!("crtalo-fixed-camera-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&root).unwrap();
    let marker = root.join("voice-ran");
    let settings = json!({
        "voice": {
            "engine": "command",
            "command": {
                "program": "touch",
                "args": [marker.to_string_lossy(), "{out}"]
            }
        }
    });
    let service = start_service("fixed-camera-command", &settings);
    let opened = script_call(
        &service,
        json!({"code": "return crtalo.open({title: 'Fixed camera narration', mode: 'diagram'})"}),
    )["value"]
        .clone();
    let id = opened["id"].as_str().expect("drawing id").to_owned();
    let revision = opened["revision"].clone();
    let edit = json!({
        "id": id,
        "revision": revision,
        "code": "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[50,50],box:[180,100],label:'One'}]}); canvas.scenes({set:[{id:'s1',at:[0,0],box:[320,220],label:'One',show_for:3.0,narration:'Words for the fixed camera.'}]}); return canvas.ids()"
    });
    let edited = script_call(&service, edit);
    assert_eq!(edited["ok"], true, "{edited}");
    let refused = script_call(
        &service,
        json!({"code": format!(
            "try {{ crtalo.export({{ id: '{id}', format: 'mp4', camera: 'fixed', narration: true, seconds: 2 }}); return 'exported' }} catch (e) {{ return String(e.message ?? e) }}"
        )}),
    )["value"]
        .clone();
    let message = refused.as_str().unwrap_or_default();
    assert!(
        message.contains("Narration needs the camera on the scenes")
            && message.contains("Choose camera Scenes"),
        "{refused}"
    );
    assert!(
        !marker.exists(),
        "the voice program ran despite the refusal: {}",
        marker.display()
    );
    let cache = service.root.join("data-home/crtalo/voice-cache");
    if cache.is_dir() {
        let wavs: Vec<_> = fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "wav"))
            .collect();
        assert!(wavs.is_empty(), "a voice clip was synthesized: {wavs:?}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_fixed_camera_narration_export_does_not_contact_the_speech_server() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let settings = json!({
        "voice": {
            "engine": "http",
            "http": {
                "base_url": format!("http://127.0.0.1:{port}/v1"),
                "model": "test-voice"
            }
        }
    });
    let service = start_service("fixed-camera-http", &settings);
    let opened = script_call(
        &service,
        json!({"code": "return crtalo.open({title: 'Fixed camera narration', mode: 'diagram'})"}),
    )["value"]
        .clone();
    let id = opened["id"].as_str().expect("drawing id").to_owned();
    let revision = opened["revision"].clone();
    let edit = json!({
        "id": id,
        "revision": revision,
        "code": "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[50,50],box:[180,100],label:'One'}]}); canvas.scenes({set:[{id:'s1',at:[0,0],box:[320,220],label:'One',show_for:3.0,narration:'Words for the fixed camera.'}]}); return canvas.ids()"
    });
    let edited = script_call(&service, edit);
    assert_eq!(edited["ok"], true, "{edited}");
    let refused = script_call(
        &service,
        json!({"code": format!(
            "try {{ crtalo.export({{ id: '{id}', format: 'mp4', camera: 'fixed', narration: true, seconds: 2 }}); return 'exported' }} catch (e) {{ return String(e.message ?? e) }}"
        )}),
    )["value"]
        .clone();
    let message = refused.as_str().unwrap_or_default();
    assert!(
        message.contains("Narration needs the camera on the scenes"),
        "{refused}"
    );
    match listener.accept() {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
        Ok(_) => panic!("the service contacted the speech server despite the refusal"),
        Err(error) => panic!("checking the speech server listener: {error}"),
    }
}

#[test]
fn a_narrated_export_longer_than_seconds_says_so_in_the_job_answer() {
    let settings = json!({
        "voice": {
            "engine": "command",
            "command": {
                "program": "ffmpeg",
                "args": [
                    "-v", "error", "-nostdin", "-f", "lavfi", "-i",
                    "sine=frequency=440:duration=2.0", "-y", "{out}"
                ]
            }
        }
    });
    let service = start_service("audio-minimum-note", &settings);
    let opened = script_call(
        &service,
        json!({"code": "return crtalo.open({title: 'Long narration', mode: 'diagram'})"}),
    )["value"]
        .clone();
    let id = opened["id"].as_str().expect("drawing id").to_owned();
    let revision = opened["revision"].clone();
    let edit = json!({
        "id": id,
        "revision": revision,
        "code": "canvas.shapes({shapes:[{id:'a',kind:'rect',at:[50,50],box:[180,100],label:'One'}]}); canvas.scenes({set:[{id:'s1',at:[0,0],box:[320,220],label:'One',show_for:0.5,narration:'This narration runs longer than the requested length.'}],slides:{narration:{lead_in:0.4,tail:0.4,rate:1.0}}}); return canvas.ids()"
    });
    let edited = script_call(&service, edit);
    assert_eq!(edited["ok"], true, "{edited}");
    let started = script_call(
        &service,
        json!({"code": format!("return crtalo.export({})", json!({
            "id": id,
            "format": "mp4",
            "camera": "scenes",
            "style": "slides",
            "rest": "skip",
            "seconds": 2,
            "width": 160,
            "height": 120,
            "narration": true,
            "subtitles": []
        }))}),
    )["value"]
        .clone();
    assert_eq!(started["status"], "running", "{started}");
    let waited = script_call(
        &service,
        json!({"code": format!("return crtalo.wait({})", json!({"id": id, "seconds": 60}))}),
    )["value"]
        .clone();
    assert_eq!(waited["status"], "succeeded", "{waited}");
    let notes = waited["notes"]
        .as_array()
        .unwrap_or_else(|| panic!("{waited}"));
    assert!(
        notes.iter().any(|note| {
            note.as_str()
                .is_some_and(|text| text == "Narration needs 3 s; the video is 3 s, not 2 s.")
        }),
        "the job answer should explain the longer video: {waited}"
    );
}

#[test]
fn a_flowing_video_segment_matches_the_whole_replay_across_the_boundary() {
    const TOLERANCE: u8 = 2;
    let root = workspace();
    let document = flow_document(&root);
    let whole = root.join("whole");
    let second = root.join("second");
    let (whole_s, second_s) = (whole.to_str().unwrap(), second.to_str().unwrap());
    let output = render_document(
        &root,
        &document,
        &replay_args(&["--out", whole_s, "--frames", "30", "--replay-speed", "10"]),
    );
    assert_succeeded(&output);
    let output = render_document(
        &root,
        &document,
        &replay_args(&[
            "--out",
            second_s,
            "--frames",
            "6",
            "--start",
            "0.8",
            "--replay-from",
            "0.8",
            "--replay-speed",
            "10",
        ]),
    );
    assert_succeeded(&output);
    let before = frame_pixels(&whole, 23);
    let boundary = frame_pixels(&whole, 24);
    assert!(
        red_difference(&before, &boundary) > 8,
        "the flow did not move across the segment boundary"
    );
    for frame in 24..30 {
        let single = frame_pixels(&whole, frame);
        let segment = frame_pixels(&second, frame - 24);
        assert_eq!(single.dimensions(), segment.dimensions(), "frame {frame}");
        let worst = single
            .as_raw()
            .iter()
            .zip(segment.as_raw())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            worst <= TOLERANCE,
            "frame {frame} differs by {worst} levels between the whole replay and its second segment"
        );
    }
    let _ = fs::remove_dir_all(&root);
}
