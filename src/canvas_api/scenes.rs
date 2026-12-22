//! The `scenes` tool: the numbered areas that a replay or a presentation visits, in order. A scene
//! is an invisible rectangle. It is never painted, never exported and never counted as content; it
//! only tells the camera where to go, in what order and for how long. The rules for which element
//! belongs to which scene live in `crate::scenes`.
use super::args::{self, Field, Object, Problems};
use super::geometry::{self, Rect};
use super::{Draft, Host, Outcome, ToolResult};
use crate::scene::{
    Author, Document, Element, NarrationSettings, PresentControls, SceneSettings, Transition,
};
use crate::scenes::{self as replay_scenes, Scene};
use serde_json::{Value, json};

/// Most scenes one call may set.
const MAX_SET: usize = 50;
/// Most ids one call may order or delete.
const MAX_IDS: usize = 500;
/// Longest label, in characters.
const MAX_LABEL: usize = 80;
/// Longest hold a scene may ask for, in seconds.
const MAX_HOLD: f32 = crate::scenes::MAX_HOLD;
/// Width over height of a suggested scene when the call names none: 1280 by 800.
const DEFAULT_ASPECT: f32 = 1.6;

const FIELDS: &[Field] = &[
    ("set", &[]),
    ("order", &[]),
    ("delete", &[]),
    ("suggest", &[]),
    ("aspect", &[]),
    ("slides", &[]),
];
const SET_FIELDS: &[Field] = &[
    ("id", &[]),
    ("at", &["position", "pos", "xy"]),
    ("box", &["size", "wh", "dimensions"]),
    ("label", &["title", "text"]),
    ("hold", &["pause"]),
    ("speed", &["pace"]),
    ("transition", &[]),
    ("order", &["number"]),
    ("show_for", &[]),
    ("notes", &["note", "speaker_notes"]),
    ("narration", &["voiceover", "voice_over"]),
];
const SLIDES_FIELDS: &[Field] = &[
    ("show_for", &[]),
    ("auto_advance", &[]),
    ("loop", &[]),
    ("controls", &[]),
    ("intro", &[]),
    ("intro_speed", &[]),
    ("intro_pencil", &[]),
    ("intro_duration", &[]),
    ("show_notes", &[]),
    ("transition", &[]),
    ("transition_direction", &["direction"]),
    ("transition_duration", &[]),
    ("narration", &[]),
];
const NARRATION_FIELDS: &[Field] = &[
    ("voice", &[]),
    ("rate", &[]),
    ("lead_in", &[]),
    ("tail", &[]),
];

/// What `suggest` asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Suggest {
    /// Propose areas without changing the drawing.
    Preview,
    /// Add the proposed areas after the existing scenes.
    Apply,
}

/// One entry of `set`, checked. `path` names it in problems.
struct Wanted {
    path: String,
    id: Option<String>,
    at: Option<[f32; 2]>,
    size: Option<[f32; 2]>,
    label: Option<String>,
    hold: Option<f32>,
    speed: Option<f32>,
    transition: Option<Transition>,
    order: Option<u32>,
    show_for: Option<f32>,
    /// Speaker notes as given: Some("") clears them, None leaves them alone.
    notes: Option<String>,
    /// Spoken narration as given: Some("") clears it, None leaves it alone.
    narration: Option<String>,
}

/// Runs the `scenes` tool: creates, updates, orders and deletes scenes, and suggests new ones.
/// One call is one revision and one undo step.
pub(super) fn scenes(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let items = call.list("set", MAX_SET, &mut problems);
    let order = call.strings("order", MAX_IDS, &mut problems);
    let delete = call.strings("delete", MAX_IDS, &mut problems);
    let suggest = call.one_of(
        "suggest",
        &["preview", "apply"],
        |word| match word {
            "preview" => Some(Suggest::Preview),
            "apply" => Some(Suggest::Apply),
            _ => None,
        },
        &[],
        &mut problems,
    );
    let aspect = call
        .number("aspect", 0.1..=10.0, &mut problems)
        .unwrap_or(DEFAULT_ASPECT);
    let slides_value = call.get("slides").cloned().unwrap_or(Value::Null);
    let slides = Object::read(&slides_value, "slides", SLIDES_FIELDS, &mut problems);
    let slide_settings = SlideWanted {
        show_for: slides.number(
            "show_for",
            replay_scenes::MIN_SHOW_FOR..=replay_scenes::MAX_SHOW_FOR,
            &mut problems,
        ),
        auto_advance: slides.flag("auto_advance", &mut problems),
        looping: slides.flag("loop", &mut problems),
        controls: slides.one_of(
            "controls",
            &["full", "pages", "none"],
            controls_named,
            &[],
            &mut problems,
        ),
        intro: slides.flag("intro", &mut problems),
        intro_speed: slides.number("intro_speed", 0.25..=4.0, &mut problems),
        intro_pencil: slides.flag("intro_pencil", &mut problems),
        intro_duration: slides.number("intro_duration", 0.5..=12.0, &mut problems),
        show_notes: slides.flag("show_notes", &mut problems),
        transition: slides.one_of(
            "transition",
            &["slide", "fade", "glide", "cut"],
            transition_named,
            &[],
            &mut problems,
        ),
        transition_direction: slides.one_of(
            "transition_direction",
            &["left", "right", "up", "down"],
            crate::scene::SlideDirection::parse,
            &[],
            &mut problems,
        ),
        transition_duration: slides.number(
            "transition_duration",
            crate::scene::MIN_TRANSITION_SECS..=crate::scene::MAX_TRANSITION_SECS,
            &mut problems,
        ),
    };
    let narration_value = slides.get("narration").cloned().unwrap_or(Value::Null);
    let narration_object = Object::read(
        &narration_value,
        "slides.narration",
        NARRATION_FIELDS,
        &mut problems,
    );
    let narration_settings = NarrationWanted {
        voice: narration_object
            .text("voice", crate::scene::MAX_SCENE_NARRATION, &mut problems)
            .map(|text| {
                let trimmed = text.trim();
                (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("default"))
                    .then(|| trimmed.to_owned())
            }),
        rate: narration_object.number(
            "rate",
            crate::scene::MIN_NARRATION_RATE..=crate::scene::MAX_NARRATION_RATE,
            &mut problems,
        ),
        lead_in: narration_object.number(
            "lead_in",
            0.0..=crate::scene::MAX_NARRATION_PAD,
            &mut problems,
        ),
        tail: narration_object.number("tail", 0.0..=crate::scene::MAX_NARRATION_PAD, &mut problems),
    };
    let has_slides = slide_settings.show_for.is_some()
        || slide_settings.auto_advance.is_some()
        || slide_settings.looping.is_some()
        || slide_settings.controls.is_some();
    let has_slides = has_slides
        || slide_settings.intro.is_some()
        || slide_settings.intro_speed.is_some()
        || slide_settings.intro_pencil.is_some()
        || slide_settings.intro_duration.is_some()
        || slide_settings.show_notes.is_some()
        || slide_settings.transition.is_some()
        || slide_settings.transition_direction.is_some()
        || slide_settings.transition_duration.is_some()
        || !narration_settings.is_empty();
    let mut wanted = Vec::new();
    for (i, item) in items.iter().enumerate() {
        wanted.extend(read_scene(item, i, &mut problems));
    }
    if wanted.is_empty()
        && order.is_empty()
        && delete.is_empty()
        && suggest.is_none()
        && !has_slides
    {
        problems.add("arguments", "give set, order, delete, suggest or slides");
    }
    problems.check()?;

    let mut next = draft.stage();
    if has_slides {
        apply_slides(&mut next, &slide_settings, &narration_settings);
    }
    for item in &wanted {
        apply_set(draft, &mut next, item, &mut problems);
    }
    for id in unique(&delete) {
        delete_scene(draft, &mut next, &id, &mut problems);
    }
    if !order.is_empty() {
        apply_order(&mut next, &unique(&order), &mut problems);
    }
    let mut proposals = Vec::new();
    if let Some(suggest) = suggest {
        let rects = replay_scenes::suggest(&next, aspect);
        match suggest {
            Suggest::Preview => proposals = rects,
            Suggest::Apply => append_suggested(draft, &mut next, &rects),
        }
    }
    problems.check()?;
    replay_scenes::renumber(&mut next);
    draft.accept(next, None, host)?;

    let mut value = json!({"revision": draft.revision, "scenes": listing(&draft.document)});
    value["slides"] = slides_json(&draft.document);
    if suggest == Some(Suggest::Preview) {
        value["proposals"] = proposal_list(&proposals);
    }
    let warnings = warnings(&draft.document);
    if !warnings.is_empty() {
        value["warnings"] = json!(warnings);
    }
    Ok(ToolResult::ok(value))
}

/// One entry of the set list, checked. None when it has a problem, which is already recorded.
fn read_scene(item: &Value, i: usize, problems: &mut Problems) -> Option<Wanted> {
    let path = args::at("set", i);
    let object = Object::read(item, &path, SET_FIELDS, problems);
    let before = problems.len();
    let mut ok = true;
    let id = object.id("id", problems);
    let at = object.point("at", problems);
    let size = object.pair("box", 1e-3..=1e6, problems);
    let label = match object.text("label", 4 * MAX_LABEL, problems) {
        Some(text) if text.trim().chars().count() > MAX_LABEL => {
            problems.add(
                object.path("label"),
                format!("must be at most {MAX_LABEL} characters"),
            );
            ok = false;
            None
        }
        Some(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        _ => None,
    };
    let hold = object.number("hold", 0.0..=MAX_HOLD, problems);
    let speed = object.number(
        "speed",
        crate::scenes::MIN_SPEED..=crate::scenes::MAX_SPEED,
        problems,
    );
    let transition = object.one_of(
        "transition",
        &["glide", "cut", "slide", "fade"],
        transition_named,
        &[],
        problems,
    );
    let order = object.number("order", 1.0..=10_000.0, problems);
    let show_for = object.number(
        "show_for",
        replay_scenes::MIN_SHOW_FOR..=replay_scenes::MAX_SHOW_FOR,
        problems,
    );
    let notes = match object.text("notes", crate::scene::MAX_SCENE_NOTES, problems) {
        Some(text) => {
            if text.chars().count() > crate::scene::MAX_SCENE_NOTES {
                problems.add(
                    object.path("notes"),
                    format!(
                        "must be at most {} characters",
                        crate::scene::MAX_SCENE_NOTES
                    ),
                );
                ok = false;
                None
            } else {
                Some(text.trim().to_owned())
            }
        }
        None => None,
    };
    let narration = match object.text("narration", crate::scene::MAX_SCENE_NARRATION, problems) {
        Some(text) => {
            if text.chars().count() > crate::scene::MAX_SCENE_NARRATION {
                problems.add(
                    object.path("narration"),
                    format!(
                        "must be at most {} characters",
                        crate::scene::MAX_SCENE_NARRATION
                    ),
                );
                ok = false;
                None
            } else {
                Some(text.trim().to_owned())
            }
        }
        None => None,
    };
    (ok && problems.len() == before).then_some(Wanted {
        show_for,
        path,
        id,
        at,
        size,
        label,
        hold,
        speed,
        transition,
        order: order.map(|n| n.round() as u32),
        notes,
        narration,
    })
}

/// The drawing's slide settings as the call gave them. Each is left alone when it is not given.
struct SlideWanted {
    show_for: Option<f32>,
    auto_advance: Option<bool>,
    looping: Option<bool>,
    controls: Option<PresentControls>,
    intro: Option<bool>,
    intro_speed: Option<f32>,
    intro_pencil: Option<bool>,
    intro_duration: Option<f32>,
    show_notes: Option<bool>,
    transition: Option<Transition>,
    transition_direction: Option<crate::scene::SlideDirection>,
    transition_duration: Option<f32>,
}

/// The presenter bar a `controls` value names: "full", "pages" or "none".
fn controls_named(word: &str) -> Option<PresentControls> {
    match word {
        "full" => Some(PresentControls::Full),
        "pages" => Some(PresentControls::Pages),
        "none" => Some(PresentControls::None),
        _ => None,
    }
}

/// The name a `controls` value is written and read as.
fn controls_name(controls: PresentControls) -> &'static str {
    match controls {
        PresentControls::Full => "full",
        PresentControls::Pages => "pages",
        PresentControls::None => "none",
    }
}

struct NarrationWanted {
    /// None leaves the voice alone; Some(None) clears it; Some(Some(v)) sets it.
    voice: Option<Option<String>>,
    rate: Option<f32>,
    lead_in: Option<f32>,
    tail: Option<f32>,
}

impl NarrationWanted {
    fn is_empty(&self) -> bool {
        self.voice.is_none() && self.rate.is_none() && self.lead_in.is_none() && self.tail.is_none()
    }
}

/// Writes the drawing's slide settings to `meta.slides`.
fn apply_slides(next: &mut Document, wanted: &SlideWanted, narration: &NarrationWanted) {
    let slides = next.meta.slides.get_or_insert_with(Default::default);
    if let Some(show_for) = wanted.show_for {
        slides.show_for = Some(show_for);
    }
    if let Some(auto_advance) = wanted.auto_advance {
        slides.auto_advance = auto_advance;
    }
    if let Some(looping) = wanted.looping {
        slides.looping = looping;
    }
    if let Some(controls) = wanted.controls {
        slides.controls = controls;
    }
    if let Some(intro) = wanted.intro {
        slides.intro = intro;
    }
    if let Some(speed) = wanted.intro_speed {
        slides.intro_speed = speed;
    }
    if let Some(pencil) = wanted.intro_pencil {
        slides.intro_pencil = pencil;
    }
    if let Some(duration) = wanted.intro_duration {
        slides.intro_duration = duration;
    }
    if let Some(show_notes) = wanted.show_notes {
        slides.show_notes = show_notes;
    }
    if let Some(transition) = wanted.transition {
        slides.transition = Some(transition);
        for e in &mut next.elements {
            if e.kind == "scene" {
                e.scene
                    .get_or_insert_with(SceneSettings::default)
                    .transition = transition;
            }
        }
    }
    if let Some(direction) = wanted.transition_direction {
        next.meta
            .slides
            .get_or_insert_with(Default::default)
            .transition_direction = direction;
    }
    if let Some(duration) = wanted.transition_duration {
        next.meta
            .slides
            .get_or_insert_with(Default::default)
            .transition_duration = Some(duration);
    }
    if !narration.is_empty() {
        let current = next.meta.narration.clone().unwrap_or_default();
        let mut updated = current.clone();
        if let Some(voice) = &narration.voice {
            updated.voice = voice.clone();
        }
        if let Some(rate) = narration.rate {
            updated.rate = rate;
        }
        if let Some(lead_in) = narration.lead_in {
            updated.lead_in = lead_in;
        }
        if let Some(tail) = narration.tail {
            updated.tail = tail;
        }
        if updated != current {
            next.meta.narration = (updated != NarrationSettings::default()).then_some(updated);
        }
    }
}

/// Creates the scene an entry names, or updates the scene with its id.
fn apply_set(draft: &mut Draft, next: &mut Document, item: &Wanted, problems: &mut Problems) {
    let existing = item
        .id
        .as_ref()
        .and_then(|id| next.elements.iter().position(|e| &e.id == id));
    if let Some(index) = existing {
        let id = next.elements[index].id.clone();
        if next.elements[index].kind != "scene" {
            let kind = next.elements[index].kind.clone();
            problems.add(
                format!("{}.id", item.path),
                format!("{id:?} is a {kind}, not a scene"),
            );
            return;
        }
        if !draft.may_edit(&id) {
            problems.add(
                &item.path,
                format!("{id:?} may not be changed in this request"),
            );
            return;
        }
        let e = &mut next.elements[index];
        if let Some([x, y]) = item.at {
            (e.x, e.y) = (x, y);
        }
        if let Some([w, h]) = item.size {
            (e.w, e.h) = (w, h);
        }
        if let Some(label) = &item.label {
            e.label = Some(label.clone());
        }
        let settings = e.scene.get_or_insert_with(SceneSettings::default);
        if let Some(order) = item.order {
            settings.order = order;
        }
        if let Some(hold) = item.hold {
            settings.hold = Some(hold);
        }
        if let Some(speed) = item.speed {
            settings.speed = Some(speed);
        }
        if let Some(transition) = item.transition {
            settings.transition = transition;
        }
        if let Some(show_for) = item.show_for {
            settings.show_for = Some(show_for);
        }
        if let Some(notes) = &item.notes {
            settings.notes = (!notes.trim().is_empty()).then(|| notes.trim().to_owned());
        }
        if let Some(narration) = &item.narration {
            settings.narration =
                (!narration.trim().is_empty()).then(|| narration.trim().to_owned());
        }
        return;
    }
    let (Some([x, y]), Some([w, h])) = (item.at, item.size) else {
        problems.add(&item.path, "a new scene needs at and box");
        return;
    };
    let order = item.order.unwrap_or_else(|| top_order(next) + 1);
    let id = item.id.clone().unwrap_or_else(|| draft.new_id());
    let mut e = Element::new("scene", 0.0, 0.0);
    e.id = id;
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(
        item.label
            .clone()
            .unwrap_or_else(|| format!("Scene {order}")),
    );
    e.author = Some(Author::Ai);
    e.scene = Some(SceneSettings {
        order,
        hold: item.hold,
        speed: item.speed,
        transition: item.transition.unwrap_or_else(|| {
            next.meta
                .slides
                .as_ref()
                .and_then(|s| s.transition)
                .unwrap_or_default()
        }),
        show_for: item.show_for,
        notes: item.notes.clone().filter(|n| !n.trim().is_empty()),
        narration: item.narration.clone().filter(|n| !n.trim().is_empty()),
    });
    next.elements.push(e);
}

/// Removes a scene. Only scene elements can be deleted this way.
fn delete_scene(draft: &Draft, next: &mut Document, id: &str, problems: &mut Problems) {
    match next.elements.iter().position(|e| e.id == id) {
        Some(index) if next.elements[index].kind != "scene" => {
            problems.add(
                "delete",
                format!("{id:?} is not a scene; revise deletes other elements"),
            );
        }
        Some(_) if !draft.may_edit(id) => {
            problems.add(
                "delete",
                format!("{id:?} may not be changed in this request"),
            );
        }
        Some(index) => {
            next.elements.remove(index);
        }
        None => problems.add("delete", format!("no scene {id:?}")),
    }
}

/// Gives the listed scenes numbers 1 to k in that order. The other scenes follow in their current
/// order.
fn apply_order(next: &mut Document, ids: &[String], problems: &mut Problems) {
    for (i, id) in ids.iter().enumerate() {
        if !next
            .elements
            .iter()
            .any(|e| &e.id == id && e.kind == "scene")
        {
            problems.add(args::at("order", i), format!("no scene {id:?}"));
        }
    }
    if !problems.is_empty() {
        return;
    }
    let mut current: Vec<(u32, usize, String)> = next
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == "scene")
        .map(|(i, e)| (e.scene.as_ref().map_or(0, |s| s.order), i, e.id.clone()))
        .collect();
    current.sort();
    let mut sequence: Vec<String> = ids.to_vec();
    sequence.extend(
        current
            .into_iter()
            .map(|(_, _, id)| id)
            .filter(|id| !ids.contains(id)),
    );
    for (rank, id) in sequence.iter().enumerate() {
        if let Some(e) = next.elements.iter_mut().find(|e| &e.id == id) {
            e.scene.get_or_insert_with(SceneSettings::default).order = rank as u32 + 1;
        }
    }
}

/// Appends a scene for each suggested rectangle, after the scenes already there.
fn append_suggested(draft: &mut Draft, next: &mut Document, rects: &[Rect]) {
    let mut top = top_order(next);
    let default_transition = next
        .meta
        .slides
        .as_ref()
        .and_then(|s| s.transition)
        .unwrap_or_default();
    for rect in rects {
        top += 1;
        let mut e = Element::new("scene", 0.0, 0.0);
        e.id = draft.new_id();
        (e.x, e.y) = (rect[0], rect[1]);
        (e.w, e.h) = (rect[2] - rect[0], rect[3] - rect[1]);
        e.label = Some(format!("Scene {top}"));
        e.author = Some(Author::Ai);
        e.scene = Some(SceneSettings {
            order: top,
            hold: None,
            speed: None,
            transition: default_transition,
            show_for: None,
            notes: None,
            narration: None,
        });
        next.elements.push(e);
    }
}

/// The highest scene number in the drawing, or 0 when it has none.
pub(super) fn top_order(document: &Document) -> u32 {
    document
        .elements
        .iter()
        .filter_map(|e| e.scene.as_ref())
        .map(|s| s.order)
        .max()
        .unwrap_or(0)
}

/// The ids without repeats, in the order they were first given.
fn unique(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// The scene elements of a drawing in replay order, with the number of elements each one holds
/// and how many elements lie outside every scene. A drawing with no scene elements has none
/// here: its frames are only a fallback for replays.
struct Placed {
    scenes: Vec<Scene>,
    members: Vec<usize>,
    outside: usize,
}

fn place(document: &Document) -> Placed {
    if !document.elements.iter().any(|e| e.kind == "scene") {
        return Placed {
            scenes: Vec::new(),
            members: Vec::new(),
            outside: 0,
        };
    }
    let scenes = replay_scenes::scenes(document);
    let assigned = replay_scenes::assign(document, &scenes);
    let mut members = vec![0; scenes.len()];
    let mut outside = 0;
    for (e, scene) in document.elements.iter().zip(&assigned) {
        match scene {
            Some(index) => members[*index] += 1,
            None if e.kind != "scene" => outside += 1,
            None => {}
        }
    }
    Placed {
        scenes,
        members,
        outside,
    }
}

/// The scenes of a drawing as the tools list them: number, id, label, `at`, `box`, hold, transition,
/// show_for (the time each stays on screen as a slide, after the drawing's default) and members.
/// Empty when the drawing has no scene elements.
pub fn listing(document: &Document) -> Vec<Value> {
    let placed = place(document);
    let default = replay_scenes::slide_default(document);
    placed
        .scenes
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let [l, t, r, b] = s.rect;
            json!({
                "n": i + 1,
                "id": s.id,
                "label": s.label,
                "at": [geometry::round(l), geometry::round(t)],
                "box": [geometry::round(r - l), geometry::round(b - t)],
                "hold": geometry::round(s.hold.unwrap_or(crate::scenes::DEFAULT_HOLD)),
                "speed": s.speed.map(geometry::round),
                "transition": transition_name(s.transition),
                "show_for": geometry::round(s.effective_show_for(None, default)),
                "notes": s.notes,
                "narration": s.narration,
                "author": s.author,
                "members": placed.members[i],
            })
        })
        .collect()
}

/// The drawing's slide settings as the tools report them, with the defaults filled in.
pub(super) fn slides_json(document: &Document) -> Value {
    let slides = document.meta.slides.clone().unwrap_or_default();
    let narration = document.meta.narration.clone().unwrap_or_default();
    json!({
        "show_for": geometry::round(replay_scenes::slide_seconds(None, None, slides.show_for)),
        "auto_advance": slides.auto_advance,
        "loop": slides.looping,
        "controls": controls_name(slides.controls),
        "intro": slides.intro,
        "intro_speed": slides.intro_speed,
        "intro_pencil": slides.intro_pencil,
        "intro_duration": slides.intro_duration,
        "show_notes": slides.show_notes,
        "transition": slides.transition.map(transition_name),
        "transition_direction": slides.transition_direction.as_str(),
        "transition_duration": slides.transition_duration.map(geometry::round),
        "narration": {
            "voice": narration.voice,
            "rate": geometry::round(narration.rate),
            "lead_in": geometry::round(narration.lead_in),
            "tail": geometry::round(narration.tail),
        },
    })
}

fn transition_name(transition: Transition) -> &'static str {
    transition.as_str()
}

fn transition_named(word: &str) -> Option<Transition> {
    match word {
        "glide" => Some(Transition::Glide),
        "cut" => Some(Transition::Cut),
        "slide" => Some(Transition::Slide),
        "fade" => Some(Transition::Fade),
        _ => None,
    }
}

/// Warnings about the scenes: one that holds no elements, and elements that no scene holds.
fn warnings(document: &Document) -> Vec<Value> {
    let placed = place(document);
    let mut out = Vec::new();
    for (i, s) in placed.scenes.iter().enumerate() {
        if placed.members[i] == 0 {
            out.push(json!({
                "code": "camera_only",
                "id": s.id,
                "say": format!("Scene {} holds no elements: the camera moves there and draws nothing. Keep it for a closing shot, or move elements into it.", i + 1),
            }));
        }
    }
    if placed.outside > 0 {
        out.push(json!({
            "code": "outside_scenes",
            "count": placed.outside,
            "say": format!("{} elements are outside every scene, so they are drawn in the closing overview. Move them into a scene, or leave them there on purpose.", placed.outside),
        }));
    }
    out
}

fn proposal_list(rects: &[Rect]) -> Value {
    let list: Vec<Value> = rects
        .iter()
        .enumerate()
        .map(|(i, r)| {
            json!({
                "n": i + 1,
                "at": [geometry::round(r[0]), geometry::round(r[1])],
                "box": [geometry::round(r[2] - r[0]), geometry::round(r[3] - r[1])],
            })
        })
        .collect();
    json!(list)
}

/// The rectangle of the scene an id names, as `[x, y, w, h]` like every other canvas_api rect,
/// exactly as drawn. None when the id names anything else. A scene has no ink, so crops use this
/// rather than the ink in it.
pub fn frame_of(document: &Document, id: &str) -> Option<Rect> {
    let e = document
        .elements
        .iter()
        .find(|e| e.id == id && e.kind == "scene")?;
    Some([e.x.min(e.x + e.w), e.y.min(e.y + e.h), e.w.abs(), e.h.abs()])
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Recorder, fails, run};
    use super::super::{Draft, Mode, Profile, call};
    use super::*;
    use crate::scene::Document;

    fn draft() -> Draft {
        Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw)
    }

    /// The scene with this id, as its number and label.
    fn scene(d: &Draft, id: &str) -> (u32, Option<String>) {
        let e = d.element(id).expect("the scene exists");
        (e.scene.as_ref().unwrap().order, e.label.clone())
    }

    fn order_of(d: &Draft, id: &str) -> u32 {
        d.element(id).unwrap().scene.as_ref().unwrap().order
    }

    /// Two boxes of content, one inside each of two scenes, and one box outside them both.
    fn tour() -> Draft {
        let mut d = draft();
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "inside_a", "kind": "rect", "at": [20, 20], "box": [60, 40]},
                {"id": "inside_b", "kind": "rect", "at": [420, 20], "box": [60, 40]},
                {"id": "loose", "kind": "rect", "at": [900, 600], "box": [60, 40]},
            ]}),
        );
        run(
            &mut d,
            "scenes",
            json!({"set": [
                {"id": "a", "at": [0, 0], "box": [300, 200], "label": "Ink"},
                {"id": "b", "at": [400, 0], "box": [300, 200], "label": "Shapes"},
            ]}),
        );
        d
    }

    #[test]
    fn new_scenes_are_numbered_in_order_with_default_labels() {
        let mut d = draft();
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [
                {"at": [0, 0], "box": [300, 200]},
                {"at": [400, 0], "box": [300, 200], "label": "Shapes", "hold": 1.5, "speed": 2, "transition": "cut"},
            ]}),
        );
        let list = value["scenes"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["n"], 1);
        assert_eq!(list[0]["label"], "Scene 1");
        assert_eq!(list[0]["at"], json!([0.0, 0.0]));
        assert_eq!(list[0]["box"], json!([300.0, 200.0]));
        assert_eq!(list[0]["transition"], "glide");
        assert_eq!(list[1]["label"], "Shapes");
        assert_eq!(list[1]["hold"], 1.5);
        assert_eq!(list[1]["speed"], 2.0);
        assert_eq!(list[0]["speed"], serde_json::Value::Null);
        assert_eq!(list[1]["transition"], "cut");
        assert_eq!(value["revision"], 1);
        assert!(d.document.elements.iter().all(|e| e.kind == "scene"));
    }

    #[test]
    fn an_existing_scene_is_updated_in_place_and_keeps_its_number() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({"set": [
                {"id": "b", "box": [500, 260], "label": "Shapes again", "hold": 2},
            ]}),
        );
        let b = d.element("b").unwrap();
        assert_eq!((b.w, b.h), (500.0, 260.0));
        assert_eq!(scene(&d, "b"), (2, Some("Shapes again".into())));
        assert_eq!(b.scene.as_ref().unwrap().hold, Some(2.0));
        assert_eq!(
            d.document
                .elements
                .iter()
                .filter(|e| e.kind == "scene")
                .count(),
            2
        );
    }

    #[test]
    fn a_scene_speed_and_a_thirty_second_hold_are_kept() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "hold": 30, "speed": 0.5}]}),
        );
        let settings = d.element("a").unwrap().scene.clone().unwrap();
        assert_eq!(settings.hold, Some(30.0));
        assert_eq!(settings.speed, Some(0.5));
        let listed = listing(&d.document);
        assert_eq!(listed[0]["hold"], 30.0);
        assert_eq!(listed[0]["speed"], 0.5);
    }

    #[test]
    fn speaker_notes_are_set_listed_and_cleared() {
        let mut d = tour();
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "notes": "  Opening line  "}]}),
        );
        assert_eq!(value["scenes"][0]["notes"], "Opening line");
        assert_eq!(value["scenes"][0]["author"], "ai");
        assert_eq!(
            d.element("a")
                .unwrap()
                .scene
                .as_ref()
                .unwrap()
                .notes
                .as_deref(),
            Some("Opening line")
        );
        // Empty clears; leaving notes out keeps them.
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "label": "Ink"}]}),
        );
        assert_eq!(
            d.element("a")
                .unwrap()
                .scene
                .as_ref()
                .unwrap()
                .notes
                .as_deref(),
            Some("Opening line")
        );
        let value = run(&mut d, "scenes", json!({"set": [{"id": "a", "notes": ""}]}));
        assert_eq!(value["scenes"][0]["notes"], serde_json::Value::Null);
        // slides.show_notes round-trips through the listing.
        let value = run(&mut d, "scenes", json!({"slides": {"show_notes": true}}));
        assert_eq!(value["slides"]["show_notes"], true);
        fails(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "notes": "x".repeat(4001)}]}),
        );
    }

    #[test]
    fn narration_is_set_listed_aliased_and_cleared() {
        let mut d = tour();
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "narration": "  Hello there  "}]}),
        );
        assert_eq!(value["scenes"][0]["narration"], "Hello there");
        assert_eq!(
            d.element("a")
                .unwrap()
                .scene
                .as_ref()
                .unwrap()
                .narration
                .as_deref(),
            Some("Hello there")
        );
        // Changing another field keeps the narration.
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "label": "Ink"}]}),
        );
        assert_eq!(
            d.element("a")
                .unwrap()
                .scene
                .as_ref()
                .unwrap()
                .narration
                .as_deref(),
            Some("Hello there")
        );
        // Both aliases set it.
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "b", "voiceover": "Second voice"}]}),
        );
        assert_eq!(value["scenes"][1]["narration"], "Second voice");
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "b", "voice_over": "Renamed voice"}]}),
        );
        assert_eq!(value["scenes"][1]["narration"], "Renamed voice");
        // Empty clears; leaving it out keeps it.
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "narration": ""}]}),
        );
        assert_eq!(value["scenes"][0]["narration"], serde_json::Value::Null);
        assert_eq!(
            d.element("a").unwrap().scene.as_ref().unwrap().narration,
            None
        );
        assert!(
            !fails(
                &mut d,
                "scenes",
                json!({"set": [{"id": "a", "narration": "x".repeat(4001)}]}),
            )
            .is_empty()
        );
        // A new scene accepts narration too.
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"at": [0, 300], "box": [100, 80], "narration": "Fresh"}]}),
        );
        assert_eq!(value["scenes"][2]["narration"], "Fresh");
    }

    #[test]
    fn slide_narration_settings_are_set_listed_and_refused_out_of_range() {
        let mut d = tour();
        let close = |value: &Value, want: f64| (value.as_f64().unwrap() - want).abs() < 1e-4;
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "label": "Ink"}]}),
        );
        assert_eq!(
            value["slides"]["narration"]["voice"],
            serde_json::Value::Null
        );
        assert!(close(&value["slides"]["narration"]["rate"], 1.0));
        assert!(close(&value["slides"]["narration"]["lead_in"], 0.4));
        assert!(close(&value["slides"]["narration"]["tail"], 0.6));

        let value = run(
            &mut d,
            "scenes",
            json!({"slides": {"narration": {
                "voice": "af_heart", "rate": 1.15, "lead_in": 0.5, "tail": 0.7
            }}}),
        );
        assert_eq!(value["slides"]["narration"]["voice"], "af_heart");
        assert!(close(&value["slides"]["narration"]["rate"], 1.15));
        assert!(close(&value["slides"]["narration"]["lead_in"], 0.5));
        assert!(close(&value["slides"]["narration"]["tail"], 0.7));
        let saved = d.document.meta.narration.clone().unwrap();
        assert_eq!(saved.voice.as_deref(), Some("af_heart"));
        assert!((saved.rate - 1.15).abs() < 1e-4);
        assert!((saved.lead_in - 0.5).abs() < 1e-4);
        assert!((saved.tail - 0.7).abs() < 1e-4);

        // Partial update keeps the other values; empty voice clears it.
        let value = run(
            &mut d,
            "scenes",
            json!({"slides": {"narration": {"rate": 0.9}}}),
        );
        assert_eq!(value["slides"]["narration"]["voice"], "af_heart");
        assert!(close(&value["slides"]["narration"]["rate"], 0.9));
        assert!(close(&value["slides"]["narration"]["lead_in"], 0.5));
        let value = run(
            &mut d,
            "scenes",
            json!({"slides": {"narration": {"voice": ""}}}),
        );
        assert_eq!(
            value["slides"]["narration"]["voice"],
            serde_json::Value::Null
        );
        assert_eq!(d.document.meta.narration.as_ref().unwrap().voice, None);

        // "default" (case-insensitive) also clears the drawing's voice back to None.
        run(
            &mut d,
            "scenes",
            json!({"slides": {"narration": {"voice": "af_heart"}}}),
        );
        assert_eq!(
            d.document.meta.narration.as_ref().unwrap().voice.as_deref(),
            Some("af_heart")
        );
        let value = run(
            &mut d,
            "scenes",
            json!({"slides": {"narration": {"voice": "default"}}}),
        );
        assert_eq!(
            value["slides"]["narration"]["voice"],
            serde_json::Value::Null
        );
        assert_eq!(d.document.meta.narration.as_ref().unwrap().voice, None);
        run(
            &mut d,
            "scenes",
            json!({"slides": {"narration": {"voice": "am_echo"}}}),
        );
        let value = run(
            &mut d,
            "scenes",
            json!({"slides": {"narration": {"voice": "DEFAULT"}}}),
        );
        assert_eq!(
            value["slides"]["narration"]["voice"],
            serde_json::Value::Null
        );
        assert_eq!(d.document.meta.narration.as_ref().unwrap().voice, None);

        let before = d.document.clone();
        for args in [
            json!({"slides": {"narration": {"rate": 0.4}}}),
            json!({"slides": {"narration": {"rate": 2.1}}}),
            json!({"slides": {"narration": {"lead_in": -0.1}}}),
            json!({"slides": {"narration": {"tail": 5.1}}}),
            json!({"slides": {"narration": {"bogus": 1}}}),
        ] {
            assert!(!fails(&mut d, "scenes", args).is_empty());
        }
        assert_eq!(d.document, before);
    }

    #[test]
    fn bad_scenes_are_refused_and_change_nothing() {
        let mut d = tour();
        let before = d.document.clone();
        let long = "x".repeat(MAX_LABEL + 1);
        for args in [
            json!({"set": [{"at": [0, 0], "box": [0, 100]}]}),
            json!({"set": [{"at": [0, 0], "box": [100, 100], "hold": 31}]}),
            json!({"set": [{"at": [0, 0], "box": [100, 100], "speed": 0.1}]}),
            json!({"set": [{"at": [0, 0], "box": [100, 100], "label": long}]}),
            json!({"set": [{"id": "inside_a", "box": [100, 100]}]}),
            json!({"set": [{"at": [0, 0]}]}),
            json!({"set": [{"at": [0, 0], "box": [100, 100], "transition": "jump"}]}),
            json!({"delete": ["inside_a"]}),
            json!({"order": ["ghost"]}),
        ] {
            assert!(!fails(&mut d, "scenes", args).is_empty());
        }
        assert_eq!(d.document, before);
        assert!(fails(&mut d, "scenes", json!({})).contains("give set"));
        let message = fails(
            &mut d,
            "scenes",
            json!({"set": [{"id": "inside_a", "box": [100, 100]}]}),
        );
        assert!(message.contains("not a scene"), "{message}");
    }

    #[test]
    fn order_puts_the_named_scenes_first_and_keeps_the_rest_in_their_order() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "c", "at": [800, 0], "box": [300, 200], "label": "ERD"}]}),
        );
        run(&mut d, "scenes", json!({"order": ["c", "a"]}));
        assert_eq!(order_of(&d, "c"), 1);
        assert_eq!(order_of(&d, "a"), 2);
        assert_eq!(order_of(&d, "b"), 3);
    }

    #[test]
    fn delete_removes_scenes_and_renumbers_the_rest() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "c", "at": [800, 0], "box": [300, 200]}]}),
        );
        let value = run(&mut d, "scenes", json!({"delete": ["a"]}));
        assert!(d.element("a").is_none());
        assert_eq!(order_of(&d, "b"), 1);
        assert_eq!(order_of(&d, "c"), 2);
        assert_eq!(value["scenes"][0]["id"], "b");
        assert!(
            d.element("inside_a").is_some(),
            "content is never deleted with a scene"
        );
    }

    #[test]
    fn suggest_preview_proposes_areas_and_changes_nothing() {
        let mut d = draft();
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"kind": "rect", "at": [0, 0], "box": [100, 60]},
                {"kind": "rect", "at": [2000, 0], "box": [100, 60]},
                {"kind": "rect", "at": [4000, 0], "box": [100, 60]},
            ]}),
        );
        let revision = d.revision;
        let before = d.document.clone();
        let value = run(&mut d, "scenes", json!({"suggest": "preview"}));
        assert_eq!(value["proposals"].as_array().unwrap().len(), 3);
        assert_eq!(d.document, before);
        assert_eq!(d.revision, revision);
        assert_eq!(value["scenes"], json!([]));
    }

    #[test]
    fn suggest_apply_appends_after_the_existing_scenes() {
        let mut d = tour();
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"kind": "rect", "at": [2000, 0], "box": [100, 60]}]}),
        );
        let value = run(&mut d, "scenes", json!({"suggest": "apply", "aspect": 1.6}));
        let list = value["scenes"].as_array().unwrap();
        // The two scenes stay first; each suggested area follows with the next number.
        assert!(list.len() >= 3, "{list:?}");
        assert_eq!(list[0]["id"], "a");
        assert_eq!(list[1]["id"], "b");
        assert_eq!(list[2]["n"], 3);
        assert_eq!(list[2]["label"], "Scene 3");
        let (w, h) = (
            list[2]["box"][0].as_f64().unwrap(),
            list[2]["box"][1].as_f64().unwrap(),
        );
        assert!((w / h - 1.6).abs() < 0.01, "{w} by {h}");
    }

    #[test]
    fn members_count_the_elements_each_scene_holds_and_warn_about_the_rest() {
        let mut d = tour();
        let value = run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "empty", "at": [1200, 0], "box": [100, 100]}]}),
        );
        let list = value["scenes"].as_array().unwrap();
        assert_eq!(list[0]["members"], 1);
        assert_eq!(list[1]["members"], 1);
        assert_eq!(list[2]["members"], 0);
        let codes: Vec<&str> = value["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["code"].as_str().unwrap())
            .collect();
        assert!(codes.contains(&"camera_only"), "{codes:?}");
        assert!(codes.contains(&"outside_scenes"), "{codes:?}");
        // A drawing without scenes has nothing to warn about.
        let value = run(&mut draft(), "scenes", json!({"suggest": "preview"}));
        assert!(value.get("warnings").is_none());
    }

    #[test]
    fn get_state_lists_the_scenes_with_their_members() {
        let mut d = tour();
        let value = run(&mut d, "get_state", json!({}));
        let list = value["canvas"]["scenes"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], "a");
        assert_eq!(list[0]["members"], 1);
        assert!(
            run(&mut draft(), "get_state", json!({}))["canvas"]
                .get("scenes")
                .is_none()
        );
    }

    #[test]
    fn revise_delete_renumbers_the_scenes_that_remain() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "c", "at": [800, 0], "box": [300, 200]}]}),
        );
        run(&mut d, "revise", json!({"delete": ["a"]}));
        assert_eq!(order_of(&d, "b"), 1);
        assert_eq!(order_of(&d, "c"), 2);
    }

    #[test]
    fn duplicating_a_scene_gives_the_copy_the_next_number() {
        let mut d = tour();
        run(
            &mut d,
            "revise",
            json!({"duplicate": [{"ids": ["a"], "by": [0, 400]}]}),
        );
        let copy = d
            .document
            .elements
            .iter()
            .rfind(|e| e.kind == "scene")
            .unwrap();
        assert_eq!(copy.scene.as_ref().unwrap().order, 3);
    }

    /// A scene away from the origin, with ink inside it, so a crop that drops the offset shows.
    fn off_origin() -> Draft {
        let mut d = draft();
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "inner", "kind": "rect", "at": [420, 320], "box": [60, 40]}]}),
        );
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "c", "at": [400, 300], "box": [300, 200], "label": "Off"}]}),
        );
        d
    }

    #[test]
    fn look_crop_by_scene_id_frames_exactly_that_scene() {
        let mut d = off_origin();
        let mut host = Recorder::default();
        call(&mut d, "look", &json!({"crop": "c"}), &mut host);
        let shown = *host.looks.last().unwrap();
        // The scene is [x, y, w, h] = [400, 300, 300, 200]; its view is that rectangle, no more.
        assert_eq!(
            frame_of(&d.document, "c"),
            Some([400.0, 300.0, 300.0, 200.0])
        );
        assert!(
            geometry::inside([400.0, 300.0, 300.0, 200.0], shown, 0.5),
            "shows {shown:?}"
        );
        assert!(
            (shown[0] - 400.0).abs() < 0.5 && (shown[1] - 300.0).abs() < 0.5,
            "the view starts at the scene's corner: {shown:?}"
        );
        assert!(shown[2] < 320.0 && shown[3] < 240.0, "{shown:?}");
    }

    #[test]
    fn frame_of_names_only_scenes() {
        let d = tour();
        assert_eq!(frame_of(&d.document, "a"), Some([0.0, 0.0, 300.0, 200.0]));
        assert_eq!(frame_of(&d.document, "b"), Some([400.0, 0.0, 300.0, 200.0]));
        assert_eq!(frame_of(&d.document, "inside_a"), None);
        assert_eq!(frame_of(&d.document, "ghost"), None);
    }

    #[test]
    fn frame_of_is_xywh_wherever_the_scene_sits() {
        let d = off_origin();
        assert_eq!(
            frame_of(&d.document, "c"),
            Some([400.0, 300.0, 300.0, 200.0])
        );
    }

    #[test]
    fn shapes_refuse_a_scene_and_point_to_the_scenes_tool() {
        let mut d = draft();
        let message = fails(
            &mut d,
            "shapes",
            json!({"shapes": [{"kind": "scene", "at": [0, 0]}]}),
        );
        assert!(message.contains("scenes tool"), "{message}");
        assert!(d.document.elements.is_empty());
    }

    #[test]
    fn the_scenes_tool_sets_each_scenes_slide_time_and_the_drawings_slide_settings() {
        let mut d = tour();
        let value = run(
            &mut d,
            "scenes",
            json!({
                "set": [{"id": "a", "show_for": 7.5}],
                "slides": {"show_for": 4, "auto_advance": true, "loop": true},
            }),
        );
        assert_eq!(
            d.element("a").unwrap().scene.as_ref().unwrap().show_for,
            Some(7.5)
        );
        assert_eq!(
            d.element("b").unwrap().scene.as_ref().unwrap().show_for,
            None
        );
        let slides = d
            .document
            .meta
            .slides
            .clone()
            .expect("meta.slides is written");
        assert_eq!(slides.show_for, Some(4.0));
        assert!(slides.auto_advance && slides.looping);
        // Each scene reports the time it stays on screen: its own, or the drawing's.
        let listed = value["scenes"].as_array().unwrap();
        assert_eq!(listed[0]["show_for"], 7.5);
        assert_eq!(listed[1]["show_for"], 4.0);
        assert_eq!(value["slides"]["show_for"], 4.0);
        assert_eq!(value["slides"]["auto_advance"], true);
        assert_eq!(value["slides"]["loop"], true);
        // A later call changes only the fields it gives.
        let again = run(&mut d, "scenes", json!({"slides": {"auto_advance": false}}));
        assert_eq!(again["slides"]["show_for"], 4.0);
        assert_eq!(again["slides"]["auto_advance"], false);
        assert!(d.document.meta.slides.as_ref().unwrap().looping);
    }

    #[test]
    fn scenes_tool_round_trips_intro_settings_and_validates_bounds() {
        let mut d = tour();
        let value = run(
            &mut d,
            "scenes",
            json!({"slides": {
                "intro": true, "intro_speed": 2.5, "intro_pencil": false, "intro_duration": 6
            }}),
        );
        assert_eq!(value["slides"]["intro"], true);
        assert_eq!(value["slides"]["intro_speed"], 2.5);
        assert_eq!(value["slides"]["intro_pencil"], false);
        assert_eq!(value["slides"]["intro_duration"], 6.0);
        assert!(d.document.meta.slides.as_ref().unwrap().intro);
        let error = fails(&mut d, "scenes", json!({"slides": {"intro_speed": 99}}));
        assert!(error.contains("intro_speed"), "{error}");
    }

    #[test]
    fn the_scenes_tool_sets_the_presenter_bar_a_presentation_starts_with() {
        let mut d = tour();
        let value = run(&mut d, "scenes", json!({"slides": {"controls": "none"}}));
        assert_eq!(value["slides"]["controls"], "none");
        assert_eq!(
            d.document.meta.slides.as_ref().unwrap().controls,
            PresentControls::None
        );
        // A later call that sets other slide fields leaves the presenter bar alone.
        let again = run(&mut d, "scenes", json!({"slides": {"auto_advance": true}}));
        assert_eq!(again["slides"]["controls"], "none");
        assert_eq!(
            d.document.meta.slides.as_ref().unwrap().controls,
            PresentControls::None
        );
        let pages = run(&mut d, "scenes", json!({"slides": {"controls": "pages"}}));
        assert_eq!(pages["slides"]["controls"], "pages");
    }

    #[test]
    fn a_bad_presenter_bar_value_is_refused_and_changes_nothing() {
        let mut d = tour();
        run(&mut d, "scenes", json!({"slides": {"controls": "pages"}}));
        let before = d.document.clone();
        let message = fails(&mut d, "scenes", json!({"slides": {"controls": "hidden"}}));
        assert!(message.contains("controls"), "{message}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn a_slide_time_outside_half_a_second_to_two_minutes_is_refused() {
        let mut d = tour();
        let message = fails(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "show_for": 0.2}]}),
        );
        assert!(message.contains("show_for"), "{message}");
        let message = fails(&mut d, "scenes", json!({"slides": {"show_for": 121}}));
        assert!(message.contains("show_for"), "{message}");
    }

    #[test]
    fn scene_set_accepts_slide_and_fade_transitions() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "a", "transition": "slide"}, {"id": "b", "transition": "fade"}]}),
        );
        assert_eq!(
            d.element("a").unwrap().scene.as_ref().unwrap().transition,
            Transition::Slide
        );
        assert_eq!(
            d.element("b").unwrap().scene.as_ref().unwrap().transition,
            Transition::Fade
        );
    }

    #[test]
    fn slides_transition_updates_deck_and_existing_scenes_including_direction_alias() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({"slides": {
                "transition": "slide",
                "transition_direction": "up",
                "transition_duration": 0.45
            }}),
        );
        let slides = d.document.meta.slides.as_ref().unwrap();
        assert_eq!(slides.transition, Some(Transition::Slide));
        assert_eq!(slides.transition_direction, crate::scene::SlideDirection::Up);
        assert_eq!(slides.transition_duration, Some(0.45));
        assert_eq!(
            d.element("a").unwrap().scene.as_ref().unwrap().transition,
            Transition::Slide
        );
        assert_eq!(
            d.element("b").unwrap().scene.as_ref().unwrap().transition,
            Transition::Slide
        );

        run(&mut d, "scenes", json!({"slides": {"direction": "down"}}));
        assert_eq!(
            d.document.meta.slides.as_ref().unwrap().transition_direction,
            crate::scene::SlideDirection::Down
        );
    }

    #[test]
    fn combined_slides_and_set_preserves_explicit_scene_transition() {
        let mut d = tour();
        run(
            &mut d,
            "scenes",
            json!({
                "slides": {"transition": "slide"},
                "set": [{"id": "a", "transition": "cut"}]
            }),
        );
        assert_eq!(
            d.document.meta.slides.as_ref().unwrap().transition,
            Some(Transition::Slide)
        );
        assert_eq!(
            d.element("a").unwrap().scene.as_ref().unwrap().transition,
            Transition::Cut
        );
        assert_eq!(
            d.element("b").unwrap().scene.as_ref().unwrap().transition,
            Transition::Slide
        );
    }

    #[test]
    fn new_scenes_and_suggest_apply_inherit_deck_transition() {
        let mut d = tour();
        run(&mut d, "scenes", json!({"slides": {"transition": "fade"}}));
        run(
            &mut d,
            "scenes",
            json!({"set": [{"id": "c", "at": [400, 0], "box": [160, 100]}]}),
        );
        assert_eq!(
            d.element("c").unwrap().scene.as_ref().unwrap().transition,
            Transition::Fade
        );
        // Add an uncovered element far away so suggest: "apply" creates a new scene for it.
        run(
            &mut d,
            "shapes",
            json!({"shapes": [{"id": "far", "kind": "rect", "at": [1200, 900], "box": [120, 80]}]}),
        );
        let before: Vec<String> = d
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "scene")
            .map(|e| e.id.clone())
            .collect();
        run(&mut d, "scenes", json!({"suggest": "apply"}));
        let added: Vec<_> = d
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "scene" && !before.contains(&e.id))
            .collect();
        assert!(!added.is_empty(), "suggest apply should add a scene");
        for scene in added {
            assert_eq!(
                scene.scene.as_ref().unwrap().transition,
                Transition::Fade
            );
        }
    }
}
