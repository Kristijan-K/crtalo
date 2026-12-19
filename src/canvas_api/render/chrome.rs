//! Pictures and videos of the app window frame, with its toolbar and panels around the drawing.
//!
//! This is a demo option and it is off unless asked for: every other render here is the canvas
//! alone. The window is drawn by this same program in a child process, as with the other
//! renders; it is a reconstructed frame, not a screen or window capture. A video either replays
//! the drawing inside the frame, or plays a checked script of clicks, drags and keys
//! (`ui_script`) on a copy of the app so that the viewer sees how an option is chosen: the
//! pointer ripples where it presses and key presses show as keycaps. A script is a scripted
//! demo, not a recording of a person; nothing is captured from the display, the pointer, the
//! keyboard or the desktop.
//!
//! A script is checked here before it goes anywhere. Only the events below are accepted and each is
//! rebuilt from its checked fields, so a script cannot reach files, dialogs, the clipboard or the
//! network. The window child never starts the AI client.
use super::*;
use serde_json::{Map, Value, json};

/// The window the renders use, in points. Panels need at least about 900 by 600.
pub const WINDOW: [u32; 2] = [1280, 800];
/// The most events a script may hold.
pub const MAX_EVENTS: usize = 300;
/// The longest a scripted video may run, in seconds.
pub const MAX_SECONDS: f64 = 60.0;

/// A frame whose viewport puts the drawing in the part of the window the panels leave free: clear
/// of the toolbar, the title box and the bottom bars.
pub fn frame(document: &Document, size: [u32; 2]) -> Frame {
    let [w, h] = size.map(|n| n as f32);
    let (left, top, right, bottom) = (48.0, 100.0, w - 48.0, h - 92.0);
    let (free_w, free_h) = ((right - left).max(1.0), (bottom - top).max(1.0));
    let (zoom, pan_x, pan_y) = match look::ink_bounds(document) {
        Some([x, y, bw, bh]) => {
            let zoom = (free_w / bw.max(1.0))
                .min(free_h / bh.max(1.0))
                .clamp(0.05, 1.5);
            (
                zoom,
                left + free_w / 2.0 - (x + bw / 2.0) * zoom,
                top + free_h / 2.0 - (y + bh / 2.0) * zoom,
            )
        }
        None => (1.0, 0.0, 0.0),
    };
    Frame {
        world: [-pan_x / zoom, -pan_y / zoom, w / zoom, h / zoom],
        px: size,
        scale: zoom,
    }
}

/// Where a drawing element is in the window, as `[left, top, right, bottom]` window points, for
/// the frame the window is drawn with. Hidden elements have no place.
pub fn place_in_window<'a>(
    document: &'a Document,
    frame: &'a Frame,
) -> impl Fn(&str) -> Option<[f32; 4]> + 'a {
    move |id| {
        let e = document.elements.iter().find(|e| e.id == id && !e.hidden)?;
        let [x, y, w, h] = geometry::element_bounds(document, e);
        let to = |wx: f32, wy: f32| {
            (
                (wx - frame.world[0]) * frame.scale,
                (wy - frame.world[1]) * frame.scale,
            )
        };
        let (left, top) = to(x, y);
        let (right, bottom) = to(x + w, y + h);
        Some([left, top, right, bottom])
    }
}

fn window_arguments(shot: &Shot, scene: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> =
        ["--headless-document".into(), scene.as_os_str().to_owned()].into();
    let mut add = |text: &str| args.push(text.into());
    add("--size");
    add(&format!("{}x{}", shot.frame.px[0], shot.frame.px[1]));
    add("--scale");
    add("1");
    add("--theme");
    add(if shot.dark { "dark" } else { "light" });
    if let Some(hand) = shot.mine {
        add("--hand-json");
        add(&serde_json::to_string(hand).unwrap_or_default());
    }
    args
}

/// The script as a private file, with its length in seconds.
fn script_file(events: &[Value], directory: &Path) -> Result<(PathBuf, f64), String> {
    let seconds = length(events);
    let path = directory.join(format!("script-{}.json", Uuid::new_v4().simple()));
    write_private(
        &path,
        &serde_json::to_vec(events).map_err(|e| e.to_string())?,
    )?;
    Ok((path, seconds))
}

/// A PNG of the window: the drawing at rest, or what the script has done by its end.
pub fn picture(shot: &Shot, events: &[Value], directory: &Path) -> Result<Vec<u8>, String> {
    let _slot = Slot::take(PICTURE_TIMEOUT)?;
    let scene = Scene::write(shot, directory)?;
    let out = scene.path.with_extension("png");
    let mut command = program()?;
    command.args(window_arguments(shot, &scene.path));
    // A still picture is an export like any other: no connector-flow particles in the window.
    command.args(["--replay-flow", "off"]);
    let script = if events.is_empty() {
        command.arg("--snap").arg(&out).args(["--frames", "1"]);
        None
    } else {
        let (path, seconds) = script_file(events, directory)?;
        command
            .arg("--script")
            .arg(&path)
            .arg("--snap")
            .arg(&out)
            .args(["--at", &seconds.to_string()]);
        Some(path)
    };
    let result = run(command, &out, PICTURE_TIMEOUT)
        .and_then(|()| fs::read(&out).map_err(|e| e.to_string()));
    let _ = fs::remove_file(&out);
    if let Some(path) = script {
        let _ = fs::remove_file(path);
    }
    result
}

/// An H.264 video of the window: the replay of the drawing, or the script's clicks and keys.
/// With a script, `seconds` is ignored and the video is as long as the script.
#[allow(clippy::too_many_arguments)] // It mirrors the plain renderer's video call with the frame.
pub fn video(
    shot: &Shot,
    seconds: f64,
    speed: Option<f32>,
    show_tip: bool,
    motion: crate::export::spec::Motion,
    flow: bool,
    events: &[Value],
    out: &Path,
    directory: &Path,
    narration: Option<&super::Narration>,
    with_audio: bool,
) -> Result<(), String> {
    let _slot = Slot::take(VIDEO_TIMEOUT)?;
    let scene = Scene::write(shot, directory)?;
    let part = scene.path.with_extension("mp4");
    let mut command = program()?;
    command.args(window_arguments(shot, &scene.path));
    let mut prepared = None;
    let script = if events.is_empty() {
        let document = super::staged(shot);
        let (timing, actual_seconds) =
            super::prepare_narration(shot, &document, motion, speed, seconds, narration, &part)?;
        prepared = timing;
        let frames = (f64::from(actual_seconds) * f64::from(FPS)).ceil() as usize;
        command.args(["--replay"]);
        match speed {
            Some(speed) => {
                command.arg("--replay-speed").arg(speed.to_string());
            }
            None => {
                let duration = if motion.scenes {
                    seconds
                } else {
                    (seconds - 0.5).max(1.0)
                };
                command
                    .args(["--replay-duration"])
                    .arg(duration.to_string());
            }
        }
        command
            .arg("--video")
            .arg(&part)
            .args(["--fps", &FPS.to_string(), "--frames", &frames.to_string()])
            .args(motion.arguments());
        if let Some(prepared) = &prepared {
            command.arg("--replay-narration").arg(&prepared.timing_path);
        }
        if show_tip {
            command.arg("--replay-tip");
        }
        if !flow {
            command.args(["--replay-flow", "off"]);
        }
        None
    } else {
        let (path, length) = script_file(events, directory)?;
        command
            .arg("--script")
            .arg(&path)
            .arg("--video")
            .arg(&part)
            .args(["--fps", &FPS.to_string(), "--duration", &length.to_string()])
            .args(["--keys", "bottom", "--pointer"]);
        Some(path)
    };
    let rendered = run(command, &part, VIDEO_TIMEOUT);
    let result = rendered.and_then(|()| {
        super::finish_narration(&part, out, prepared.as_ref(), with_audio)
            .and_then(|()| fs::rename(&part, out).map_err(|e| e.to_string()))
    });
    if let Some(prepared) = &prepared {
        let _ = fs::remove_file(&prepared.timing_path);
    }
    let _ = fs::remove_file(&part);
    if let Some(path) = script {
        let _ = fs::remove_file(path);
    }
    result
}

/// How long a checked script runs: its last event, a drag's length, and a second to rest.
pub fn length(events: &[Value]) -> f64 {
    let end = events
        .iter()
        .map(|e| {
            let t = e["t"].as_f64().unwrap_or(0.0);
            let drag = if e["type"] == "drag" {
                e["dur"].as_f64().unwrap_or(0.4)
            } else {
                0.0
            };
            let typed = if e["type"] == "type" {
                e["text"].as_str().map_or(0, |s| s.chars().count()) as f64
                    * e["every"].as_f64().unwrap_or(0.035)
            } else {
                0.0
            };
            t + drag + typed
        })
        .fold(0.0, f64::max);
    (end + 1.0).max(2.0)
}

fn name_ok(text: &str, most: usize, extra: &str) -> bool {
    !text.is_empty()
        && text.chars().count() <= most
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

/// Key names a script may press. Letters and digits are one character each.
const KEYS: &[&str] = &[
    "Escape",
    "Enter",
    "Tab",
    "Space",
    "Backspace",
    "Delete",
    "Left",
    "Right",
    "Up",
    "Down",
    "Home",
    "End",
];

fn number(
    event: &Map<String, Value>,
    name: &str,
    low: f64,
    high: f64,
) -> Result<Option<f64>, String> {
    match event.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() && (low..=high).contains(&n) => Ok(Some(n)),
            _ => Err(format!("{name} must be a number from {low} to {high}")),
        },
    }
}

/// Checks a script and returns it rebuilt from the fields it understands. Errors name the event.
///
/// Each event is an object with `t` (seconds from the start) and `type`:
/// - `mark`: `name`. A named moment, with no effect.
/// - `click`, `double-click`, `secondary-click`, `move`: where, as `key` (a control of the app, such as
///   `tool-region`), or `x` and `y` (window points), or `element` (the id of a drawing element), with
///   `anchor` (center, top-left, top-right, bottom-left, bottom-right; default center) and `pad` (points
///   outward from a corner anchor, 0 to 200).
/// - `drag`: where, then either `dx` and `dy` or `to_element` with `to_anchor` and `to_pad`; `dur`
///   is seconds, default 0.4. Marking a region around two boxes is a drag from `a`'s top-left (pad 20)
///   to `b`'s bottom-right (pad 20).
/// - `key`: `name` (one letter or digit, or Escape, Enter, Tab, Space, Backspace, Delete, Left, Right,
///   Up, Down, Home, End) and the flags `shift`, `ctrl`, `alt`, `cmd`.
/// - `type`: `text` (up to 200 characters) and `every` (seconds per character, default 0.05).
pub fn script(
    value: &Value,
    place: &dyn Fn(&str) -> Option<[f32; 4]>,
) -> Result<Vec<Value>, String> {
    let list = value
        .as_array()
        .ok_or("ui_script must be a list of events")?;
    if list.len() > MAX_EVENTS {
        return Err(format!("ui_script may hold {MAX_EVENTS} events"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let at = |why: String| format!("ui_script[{i}]: {why}");
        let event = item
            .as_object()
            .ok_or_else(|| at("expected an object".into()))?;
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| at("type is required".into()))?;
        let allowed: &[&str] = match kind {
            "mark" => &["name"],
            "click" | "double-click" | "secondary-click" | "move" => {
                &["key", "x", "y", "element", "anchor", "pad"]
            }
            "drag" => &[
                "key",
                "x",
                "y",
                "element",
                "anchor",
                "pad",
                "dx",
                "dy",
                "dur",
                "to_element",
                "to_anchor",
                "to_pad",
            ],
            "key" => &["name", "shift", "ctrl", "alt", "cmd"],
            "type" => &["text", "every"],
            other => return Err(at(format!("unknown type {other:?}"))),
        };
        if let Some(extra) = event
            .keys()
            .find(|k| !matches!(k.as_str(), "t" | "type") && !allowed.contains(&k.as_str()))
        {
            return Err(at(format!("{kind} does not take {extra:?}")));
        }
        let t = number(event, "t", 0.0, MAX_SECONDS)
            .and_then(|t| t.ok_or_else(|| "t is required (seconds from the start)".to_owned()))
            .map_err(at)?;
        let mut clean = Map::new();
        clean.insert("t".into(), json!(t));
        clean.insert("type".into(), json!(kind));
        match kind {
            "mark" => {
                let name = event.get("name").and_then(Value::as_str).unwrap_or("");
                if !name_ok(name, 40, "_- ") {
                    return Err(at("name must be 1 to 40 letters, digits, _ or -".into()));
                }
                clean.insert("name".into(), json!(name));
            }
            "key" => {
                let name = event.get("name").and_then(Value::as_str).unwrap_or("");
                let one =
                    name.chars().count() == 1 && name.chars().all(|c| c.is_ascii_alphanumeric());
                if !one && !KEYS.contains(&name) {
                    return Err(at(format!("key name {name:?} is not allowed")));
                }
                clean.insert("name".into(), json!(name));
                for flag in ["shift", "ctrl", "alt", "cmd"] {
                    match event.get(flag) {
                        None => {}
                        Some(Value::Bool(b)) => {
                            clean.insert(flag.into(), json!(b));
                        }
                        Some(_) => return Err(at(format!("{flag} must be true or false"))),
                    }
                }
            }
            "type" => {
                let text = event.get("text").and_then(Value::as_str).unwrap_or("");
                if text.is_empty()
                    || text.chars().count() > 200
                    || text.chars().any(char::is_control)
                {
                    return Err(at("text must be 1 to 200 printable characters".into()));
                }
                clean.insert("text".into(), json!(text));
                let every = number(event, "every", 0.01, 1.0)
                    .map_err(at)?
                    .unwrap_or(0.05);
                clean.insert("every".into(), json!(every));
            }
            _ => {
                let anchor = |prefix: &str| -> Result<(String, f32), String> {
                    let name = if prefix.is_empty() {
                        "anchor".to_owned()
                    } else {
                        format!("{prefix}anchor")
                    };
                    let pad = if prefix.is_empty() {
                        "pad".to_owned()
                    } else {
                        format!("{prefix}pad")
                    };
                    let which = match event.get(&name) {
                        None => "center".to_owned(),
                        Some(Value::String(s)) => s.clone(),
                        Some(_) => return Err(format!("{name} must be text")),
                    };
                    if ![
                        "center",
                        "top-left",
                        "top-right",
                        "bottom-left",
                        "bottom-right",
                    ]
                    .contains(&which.as_str())
                    {
                        return Err(format!(
                            "{name} {which:?} is not center, top-left, top-right, bottom-left or bottom-right"
                        ));
                    }
                    let pad = number(event, &pad, 0.0, 200.0)?.unwrap_or(0.0) as f32;
                    Ok((which, pad))
                };
                let point = |id: &str, (which, pad): (String, f32)| -> Result<[f32; 2], String> {
                    let [l, t, r, b] = place(id)
                        .ok_or_else(|| format!("{id:?} is not an element of this drawing"))?;
                    Ok(match which.as_str() {
                        "top-left" => [l - pad, t - pad],
                        "top-right" => [r + pad, t - pad],
                        "bottom-left" => [l - pad, b + pad],
                        "bottom-right" => [r + pad, b + pad],
                        _ => [(l + r) / 2.0, (t + b) / 2.0],
                    })
                };
                let mut start = None;
                match (
                    event.get("key"),
                    event.get("x"),
                    event.get("y"),
                    event.get("element"),
                ) {
                    (Some(Value::String(key)), None, None, None) => {
                        if !name_ok(key, 80, "_-:.") {
                            return Err(at("key is not a control of the app".into()));
                        }
                        clean.insert("key".into(), json!(key));
                    }
                    (None, Some(_), Some(_), None) => {
                        let x = number(event, "x", -20_000.0, 20_000.0)
                            .map_err(at)?
                            .unwrap_or(0.0);
                        let y = number(event, "y", -20_000.0, 20_000.0)
                            .map_err(at)?
                            .unwrap_or(0.0);
                        start = Some([x as f32, y as f32]);
                    }
                    (None, None, None, Some(Value::String(id))) => {
                        start = Some(point(id, anchor("").map_err(at)?).map_err(at)?);
                    }
                    _ => {
                        return Err(at("give one of key, x and y, or element".into()));
                    }
                }
                if let Some([x, y]) = start {
                    clean.insert("x".into(), json!(x));
                    clean.insert("y".into(), json!(y));
                }
                if kind == "drag" {
                    let to = event.get("to_element");
                    let moved = event.contains_key("dx") || event.contains_key("dy");
                    let (dx, dy) = match (to, moved) {
                        (Some(Value::String(id)), false) => {
                            let from = start.ok_or_else(|| at("a drag to an element starts at a point or an element, not a control".into()))?;
                            let end = point(id, anchor("to_").map_err(at)?).map_err(at)?;
                            (f64::from(end[0] - from[0]), f64::from(end[1] - from[1]))
                        }
                        (None, _) => (
                            number(event, "dx", -20_000.0, 20_000.0)
                                .map_err(at)?
                                .unwrap_or(0.0),
                            number(event, "dy", -20_000.0, 20_000.0)
                                .map_err(at)?
                                .unwrap_or(0.0),
                        ),
                        _ => return Err(at("give dx and dy, or to_element, not both".into())),
                    };
                    clean.insert("dx".into(), json!(dx));
                    clean.insert("dy".into(), json!(dy));
                    let dur = number(event, "dur", 0.05, 20.0).map_err(at)?.unwrap_or(0.4);
                    clean.insert("dur".into(), json!(dur));
                }
            }
        }
        out.push(Value::Object(clean));
    }
    if length(&out) > MAX_SECONDS {
        return Err(format!("ui_script runs longer than {MAX_SECONDS} seconds"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drawing with one element, "a", at window points [100, 100, 200, 150].
    fn check(value: &Value) -> Result<Vec<Value>, String> {
        script(value, &|id| {
            (id == "a").then_some([100.0, 100.0, 200.0, 150.0])
        })
    }

    #[test]
    fn a_script_keeps_only_what_it_understands() {
        let events = check(&json!([
            {"t":0.5,"type":"click","key":"tool-region"},
            {"t":1.0,"type":"drag","x":100,"y":120,"dx":300,"dy":160,"dur":1.2},
            {"t":3.0,"type":"key","name":"z","cmd":true},
            {"t":4.0,"type":"type","text":"hello"},
            {"t":5.0,"type":"mark","name":"end"}
        ]))
        .unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events[2]["cmd"], true);
        assert_eq!(events[3]["every"], 0.05, "a default is filled in");
        assert!(length(&events) > 5.0);
    }

    #[test]
    fn a_script_cannot_reach_files_dialogs_or_odd_keys() {
        for bad in [
            json!([{"t":0,"type":"file-dialog","path":"/etc/passwd"}]),
            json!([{"t":0,"type":"paste","text":"x"}]),
            json!([{"t":0,"type":"click","key":"x","paths":["/etc"]}]),
            json!([{"t":0,"type":"click","key":"../x"}]),
            json!([{"t":0,"type":"click"}]),
            json!([{"t":0,"type":"click","key":"a","x":1,"y":2}]),
            json!([{"t":0,"type":"key","name":"F13"}]),
            json!([{"t":0,"type":"key","name":"ab"}]),
            json!([{"t":-1,"type":"mark","name":"a"}]),
            json!([{"type":"mark","name":"a"}]),
            json!([{"t":0,"type":"type","text":"line\nbreak"}]),
            json!([{"t":61,"type":"mark","name":"a"}]),
            json!({"t":0}),
        ] {
            assert!(check(&bad).is_err(), "{bad}");
        }
        let many: Vec<Value> = (0..MAX_EVENTS + 1)
            .map(|i| json!({"t": i as f64 * 0.01, "type":"mark","name":"m"}))
            .collect();
        assert!(check(&Value::Array(many)).is_err());
    }

    #[test]
    fn events_can_name_drawing_elements_and_are_resolved_to_window_points() {
        let events = check(&json!([
            {"t":1,"type":"click","element":"a"},
            {"t":2,"type":"drag","element":"a","anchor":"top-left","pad":20,"to_element":"a","to_anchor":"bottom-right","to_pad":20}
        ]))
        .unwrap();
        assert_eq!(
            (events[0]["x"].as_f64(), events[0]["y"].as_f64()),
            (Some(150.0), Some(125.0))
        );
        assert_eq!(
            (events[1]["x"].as_f64(), events[1]["y"].as_f64()),
            (Some(80.0), Some(80.0))
        );
        assert_eq!(
            (events[1]["dx"].as_f64(), events[1]["dy"].as_f64()),
            (Some(140.0), Some(90.0))
        );
        for bad in [
            json!([{"t":0,"type":"click","element":"nope"}]),
            json!([{"t":0,"type":"click","element":"a","key":"tool-region"}]),
            json!([{"t":0,"type":"click","element":"a","anchor":"middle"}]),
            json!([{"t":0,"type":"drag","element":"a","to_element":"a","dx":3}]),
            json!([{"t":0,"type":"drag","key":"tool-region","to_element":"a"}]),
            json!([{"t":0,"type":"drag","element":"a","pad":500,"anchor":"top-left","dx":1,"dy":1}]),
        ] {
            assert!(check(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_frame_keeps_the_drawing_clear_of_the_panels() {
        let mut document = Document::default();
        let mut e = crate::scene::Element::new("rect", 300.0, 300.0);
        (e.x, e.y, e.w, e.h) = (300.0, 300.0, 2000.0, 1000.0);
        document.elements.push(e);
        let f = frame(&document, WINDOW);
        let screen = |x: f32, y: f32| ((x - f.world[0]) * f.scale, (y - f.world[1]) * f.scale);
        let (left, top) = screen(300.0, 300.0);
        let (right, bottom) = screen(2300.0, 1300.0);
        assert!(left >= 40.0 && top >= 90.0, "{left} {top}");
        assert!(right <= 1240.0 && bottom <= 720.0, "{right} {bottom}");
    }
}
