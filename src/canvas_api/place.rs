//! Putting existing content on the canvas. Text formats go through crate::import. `at` is the top-left
//! corner for every kind, and `box` sizes every kind (see stamp::fit).
use super::args::{Field, Object, Problems};
use super::draw::{check_id, receipt};
use super::{Draft, Host, Outcome, ToolResult, geometry, look, review};
use crate::scene::{
    Author, CodeData, DiagramData, DiagramLang, Document, Element, Hand, ImageData, MarkdownData,
    SequenceData,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Characters of Markdown source one card may hold (the same limit the document enforces).
const MAX_MARKDOWN: usize = 200_000;
/// The size a chart takes when no box is given.
const CHART_DEFAULT: [f32; 2] = [640.0, 420.0];

/// Ids listed in a reply; a larger placement reports how many more it made.
const REPORTED_IDS: usize = 200;

/// Formats handed to the import module, by the name models use.
const TEXT_FORMATS: &[&str] = &[
    "mermaid",
    "svg",
    "sql",
    "compose",
    "openapi",
    "excalidraw",
    "table",
    "timeline",
];

/// The key a chart argument comes under. It is not a text format: it takes source text or a JSON object.
const CHART_KEY: &[&str] = &["chart"];
/// The key a diagram block comes under: `{lang, text}` (or the text string as Mermaid).
const DIAGRAM_KEY: &[&str] = &["diagram"];

/// The language and source a `diagram` argument names.
fn diagram_argument(call: &Object, problems: &mut Problems) -> Option<(DiagramLang, String)> {
    let value = call.get("diagram")?;
    if let Value::String(text) = value {
        if text.trim().is_empty() {
            problems.add("diagram", "is empty");
            return None;
        }
        return Some((DiagramLang::Mermaid, text.clone()));
    }
    let object = Object::read(
        value,
        "diagram",
        &[("lang", &["language"]), ("text", &["source"])],
        problems,
    );
    let lang = object
        .one_of(
            "lang",
            DiagramLang::NAMES,
            DiagramLang::parse,
            &[],
            problems,
        )
        .unwrap_or(DiagramLang::Mermaid);
    object.require("text", "diagram source text", problems);
    let text = object.text("text", crate::diagram::MAX_CHARS * 4, problems)?;
    if text.trim().is_empty() {
        problems.add(object.path("text"), "is empty");
        return None;
    }
    Some((lang, text))
}

/// The source a chart argument gives: text as it is, or a JSON object (or that object encoded as
/// a string) converted to source text.
fn chart_argument(call: &Object) -> Result<String, Problems> {
    let value = call.get("chart").cloned().unwrap_or(Value::Null);
    crate::chart::from_value(&value).map_err(|e| Problems::one("chart", e))
}

/// The one place that calls crate::import: the format names models use, mapped to the importer's.
fn import_text(
    format: &str,
    text: &str,
    at: [f32; 2],
    hand: Hand,
    dark: bool,
) -> Result<(Vec<Element>, Vec<String>), String> {
    use crate::import::{Format, Options};
    let kind = match format {
        "mermaid" => Format::Mermaid,
        "svg" => Format::Svg,
        "sql" => Format::Sql,
        "compose" => Format::Compose,
        "openapi" => Format::OpenApi,
        "excalidraw" => Format::Excalidraw,
        "table" => Format::Table,
        // The source is read first, so a bad line is reported with its number.
        "timeline" => {
            crate::timeline::parse(text)?;
            Format::Timeline
        }
        other => return Err(format!("Placing {other} is not supported.")),
    };
    let imported = crate::import::import(
        kind,
        text,
        &Options {
            at,
            hand,
            dark,
            theme: None,
        },
    )?;
    Ok((imported.elements, imported.warnings))
}

const FIELDS: &[Field] = &[
    ("image", &["picture"]),
    ("code", &[]),
    ("markdown", &[]),
    ("plain", &[]),
    ("stamp", &[]),
    ("template", &[]),
    ("colors", &["colours"]),
    ("mermaid", &[]),
    ("svg", &[]),
    ("sql", &["ddl"]),
    ("compose", &["docker_compose"]),
    ("openapi", &[]),
    ("excalidraw", &[]),
    ("table", &["csv"]),
    ("timeline", &[]),
    ("chart", &[]),
    ("diagram", &[]),
    ("uml_sequence", &[]),
    ("keep", &[]),
    ("at", &["position", "pos"]),
    ("box", &["size", "wh"]),
    ("lang", &["language"]),
    ("title", &[]),
    ("highlight", &[]),
    ("alt", &[]),
    ("hand", &[]),
    ("id", &["element_id"]),
    ("group", &[]),
];

/// The `colors` of a stamp placement: palette entry names and the `#rrggbb` colours they take.
fn palette_colours(call: &Object, problems: &mut Problems) -> HashMap<String, String> {
    let mut colours = HashMap::new();
    let Some(value) = call.get("colors") else {
        return colours;
    };
    let Some(map) = value.as_object() else {
        problems.add(
            "colors",
            "expected an object of palette name to #rrggbb colour",
        );
        return colours;
    };
    for (name, colour) in map {
        match colour.as_str() {
            Some(colour) => {
                colours.insert(name.clone(), colour.to_owned());
            }
            None => problems.add(
                super::args::join("colors", name),
                "expected a #rrggbb colour",
            ),
        }
    }
    colours
}

pub(super) fn place(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let given: Vec<&str> = ["image", "code", "markdown", "stamp", "template"]
        .iter()
        .chain(TEXT_FORMATS)
        .chain(CHART_KEY)
        .chain(DIAGRAM_KEY)
        .chain(&["uml_sequence"])
        .copied()
        .filter(|f| call.has(f))
        .collect();
    let at = call.point("at", &mut problems);
    let size = call.pair("box", 4.0..=20_000.0, &mut problems);
    let width_only = call.get("box").is_some_and(|value| {
        super::args::number(value).is_some()
            || value.as_array().is_some_and(|a| a.len() == 1)
            || value.as_str().is_some_and(|s| {
                serde_json::from_str::<Value>(s)
                    .ok()
                    .and_then(|v| v.as_array().map(Vec::len))
                    == Some(1)
            })
    });
    let hand = call.hand(&mut problems).unwrap_or(draft.mode.hand());
    let group = call.id("group", &mut problems);
    let id = call.id("id", &mut problems);
    if let Some(id) = &id {
        check_id(draft, id, "id".into(), &mut HashSet::new(), &mut problems);
    }
    let [what] = given.as_slice() else {
        problems.add(
            "arguments",
            if given.is_empty() {
                "give one of image, code, markdown, stamp, template, mermaid, diagram, svg, sql, compose, openapi, excalidraw, table, timeline, chart or uml_sequence"
                    .to_owned()
            } else {
                format!("give only one of {}", given.join(", "))
            },
        );
        return Err(problems);
    };
    // Colours recolour a stamp's palette entries in this placed copy only; the stamp is not changed.
    let colors = palette_colours(&call, &mut problems);
    if call.has("colors") && *what != "stamp" {
        problems.add("colors", "only applies to a stamp");
    }
    let source = (*what == "image")
        .then(|| look::source(draft, &call, "image", &mut problems))
        .flatten();
    let text = (*what != "image" && *what != "chart" && *what != "diagram")
        .then(|| call.text(what, 800_000, &mut problems))
        .flatten();
    let chart_text = if *what == "chart" {
        Some(chart_argument(&call)?)
    } else {
        None
    };
    let diagram_source = if *what == "diagram" {
        diagram_argument(&call, &mut problems)
    } else {
        None
    };
    let keep = call.flag("keep", &mut problems);
    if call.has("keep") && *what != "mermaid" {
        problems.add("keep", "only applies to mermaid");
    }
    let plain = call.flag("plain", &mut problems).unwrap_or(false);
    if *what == "markdown"
        && text
            .as_ref()
            .is_some_and(|t| t.chars().count() > MAX_MARKDOWN)
    {
        problems.add(
            "markdown",
            format!("must be at most {MAX_MARKDOWN} characters"),
        );
    }
    if *what != "markdown" && call.has("plain") {
        problems.add("plain", "only applies to markdown");
    }
    if text.as_ref().is_some_and(|t| t.trim().is_empty()) {
        problems.add(*what, "is empty");
    }
    let block_source: Option<(DiagramLang, String)> = if *what == "mermaid" && keep == Some(true) {
        let source = text.clone().unwrap_or_default();
        if source.trim().is_empty() {
            problems.add("mermaid", "is empty");
        }
        Some((DiagramLang::Mermaid, source))
    } else {
        diagram_source
    };
    let lang = call.text("lang", 64, &mut problems);
    let title = call.text("title", 500, &mut problems);
    let alt = call.text("alt", 2_000, &mut problems);
    let mut highlight = Vec::new();
    for (i, v) in call
        .list("highlight", 1_000, &mut problems)
        .iter()
        .enumerate()
    {
        match super::args::number(v) {
            Some(n) if n >= 1.0 && n.fract() == 0.0 && n < 1e6 => highlight.push(n as u32),
            _ => problems.add(
                super::args::at("highlight", i),
                "expected a line number from 1",
            ),
        }
    }
    problems.check()?;
    if *what == "image" {
        let Some(source) = source else {
            return Ok(ToolResult::error("image is required"));
        };
        let placed = host.read_image(&source).and_then(|bytes| {
            let (decoded, format) = look::decode(&bytes)?;
            let asset = host.place_image(&bytes, look::extension(format))?;
            Ok((asset, [decoded.width() as f32, decoded.height() as f32]))
        });
        let (asset, natural) = match placed {
            Ok(v) => v,
            Err(e) => return Err(Problems::one("image", e)),
        };
        return place_image_asset(draft, host, asset, natural, at, size, id, group, title, alt);
    }
    let centre = [
        draft.canvas[0] + draft.canvas[2] / 2.0,
        draft.canvas[1] + draft.canvas[3] / 2.0,
    ];
    let mut warnings = Vec::new();
    let mut elements = if let Some((lang, source)) = block_source.as_ref() {
        let mut e = Element::new("diagram", 0.0, 0.0);
        e.hand = Some(hand);
        e.diagram = Some(DiagramData {
            lang: *lang,
            text: source.clone(),
            ..DiagramData::default()
        });
        if width_only && let Some([w, _]) = size {
            e.w = w;
        }
        let kind = crate::source_element::of(&e).expect("the diagram kind is registered");
        let notes = kind.set_source(&mut e, source.clone()).map_err(|err| {
            Problems::one(
                if *what == "diagram" {
                    "diagram"
                } else {
                    "mermaid"
                },
                err.full(),
            )
        })?;
        warnings.extend(
            notes
                .into_iter()
                .take(10)
                .map(|say| json!({"code":"diagram","say":say})),
        );
        if let Some(size) = size
            && !width_only
        {
            (e.w, e.h) = (size[0], size[1]);
        }
        vec![e]
    } else {
        match *what {
            "stamp" => {
                let mut elements = match super::stamp::elements(
                    draft,
                    host,
                    &text.unwrap_or_default(),
                    size,
                    width_only,
                    at,
                ) {
                    Ok(elements) => elements,
                    Err(e) => return Err(Problems::one("stamp", e)),
                };
                if let Err(e) = crate::stamps::recolor(&mut elements, &colors) {
                    return Err(Problems::one("colors", e));
                }
                elements
            }
            "template" => place_template(
                draft,
                host,
                &text.unwrap_or_default(),
                size,
                width_only,
                at,
                centre,
            )?,
            "markdown" => {
                let text = text.unwrap_or_default();
                let [natural_w, natural_h] = crate::import::markdown_note_size(&text, plain);
                let [w, h] = match size {
                    // A single number is the width; the height is the text's own.
                    Some([w, _]) if width_only => [w, natural_h],
                    Some(size) => size,
                    None => [natural_w, natural_h],
                };
                let mut e = Element::new("markdown", 0.0, 0.0);
                (e.w, e.h) = (w, h);
                e.markdown = Some(MarkdownData { text, plain });
                vec![e]
            }
            "chart" => {
                let source = chart_text.unwrap_or_default();
                crate::chart::parse(&source).map_err(|e| Problems::one("chart", e))?;
                let mut e = Element::new("chart", 0.0, 0.0);
                [e.w, e.h] = match size {
                    // A single number is the width; the height keeps the default chart's shape.
                    Some([w, _]) if width_only => [w, w * CHART_DEFAULT[1] / CHART_DEFAULT[0]],
                    Some(size) => size,
                    None => CHART_DEFAULT,
                };
                e.chart = Some(crate::scene::ChartData {
                    text: source,
                    reveal: None,
                });
                vec![e]
            }
            "uml_sequence" => {
                let source = text.unwrap_or_default();
                let (_, notes) = crate::uml::sequence::parse_text(&source)
                    .map_err(|err| Problems::one("uml_sequence", err.full()))?;
                warnings.extend(
                    notes
                        .into_iter()
                        .take(10)
                        .map(|say| json!({"code":"import","say":say})),
                );
                let mut e = Element::new("uml_sequence", 0.0, 0.0);
                e.hand = Some(hand);
                e.uml_sequence = Some(SequenceData {
                    text: source,
                    reveal: None,
                });
                crate::uml::sequence::sync_size(&mut e);
                [e.w, e.h] = match size {
                    // A single number is the width; the height keeps the natural diagram shape.
                    Some([w, _]) if width_only => [w, e.h * w / e.w.max(1.0)],
                    Some(box_size) => box_size,
                    None => [e.w, e.h],
                };
                vec![e]
            }
            "code" => {
                let text = text.unwrap_or_default();
                let columns = text
                    .lines()
                    .map(|l| l.chars().count())
                    .max()
                    .unwrap_or(0)
                    .clamp(20, 100) as f32;
                let lines = text.lines().count().max(1) as f32;
                let natural = [columns * 8.4 + 72.0, lines * 20.0 + 40.0];
                let mut e = Element::new("code", 0.0, 0.0);
                [e.w, e.h] = match size {
                    // A single number is the width; the height is the code's own, one row per line.
                    Some([w, _]) if width_only => [w, natural[1]],
                    Some(size) => size,
                    None => natural,
                };
                e.code = Some(CodeData {
                    text,
                    lang,
                    title,
                    line_numbers: true,
                    start_line: 1,
                    highlight,
                    ..CodeData::default()
                });
                vec![e]
            }
            format => match import_text(
                format,
                &text.unwrap_or_default(),
                [0.0, 0.0],
                hand,
                draft.dark,
            ) {
                Ok((elements, notes)) => {
                    warnings.extend(
                        notes
                            .into_iter()
                            .take(10)
                            .map(|say| json!({"code":"import","say":say})),
                    );
                    // An import is sized and placed as a stamp is: box scales it, at is its corner.
                    let document = Document {
                        elements,
                        ..Document::default()
                    };
                    let (mut elements, bounds) =
                        super::stamp::fit(&document, size, width_only, super::stamp::boxes)
                            .map_err(|e| Problems::one(format, e))?;
                    super::stamp::position(&mut elements, bounds, at, centre);
                    elements
                }
                Err(e) => return Err(Problems::one(format, e)),
            },
        }
    };
    if elements.is_empty() {
        return Err(Problems::one(*what, "contains nothing to place"));
    }
    if matches!(
        *what,
        "code" | "markdown" | "chart" | "diagram" | "uml_sequence"
    ) || block_source.is_some()
    {
        let e = &mut elements[0];
        [e.x, e.y] = at.unwrap_or([centre[0] - e.w / 2.0, centre[1] - e.h / 2.0]);
        e.id = match &id {
            Some(id) => id.clone(),
            None => draft.new_id(),
        };
        e.author = Some(Author::Ai);
    } else if let Some(id) = &id {
        // An import keeps the ids it was given unless exactly one element came out, which takes the requested id.
        match elements.as_mut_slice() {
            [only] => only.id = id.clone(),
            many => warnings.push(json!({"code":"element_id","say":format!("{} elements were placed, so their ids were generated; see ids", many.len())})),
        }
    }
    finish_placed(draft, host, what, elements, group, warnings)
}

/// Resolves a saved template by slug or case-insensitive name, materialises its images into the
/// target drawing, remaps IDs/bindings/groups, and fits/positions its elements like a stamp.
fn place_template(
    draft: &mut Draft,
    host: &mut dyn Host,
    query: &str,
    size: Option<[f32; 2]>,
    width_only: bool,
    at: Option<[f32; 2]>,
    centre: [f32; 2],
) -> Result<Vec<Element>, Problems> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let list = crate::templates::list();
    let trimmed = query.trim();
    let slug = list
        .iter()
        .find(|t| t.slug == trimmed)
        .or_else(|| list.iter().find(|t| t.name.eq_ignore_ascii_case(trimmed)))
        .map(|t| t.slug.clone())
        .ok_or_else(|| {
            if list.is_empty() {
                Problems::one(
                    "template",
                    format!("No template '{trimmed}'. There are no saved templates yet."),
                )
            } else {
                let slugs: Vec<&str> = list.iter().map(|t| t.slug.as_str()).collect();
                Problems::one(
                    "template",
                    format!(
                        "No template '{trimmed}'. The templates are: {}",
                        slugs.join(", ")
                    ),
                )
            }
        })?;
    let (doc, _, legacy_assets) =
        crate::templates::load_document(&slug).map_err(|e| Problems::one("template", e))?;
    if doc.elements.is_empty() {
        return Err(Problems::one(
            "template",
            format!("Template '{slug}' is blank; add elements to its board first"),
        ));
    }

    let (mut elements, bounds) = super::stamp::fit(&doc, size, width_only, |d| {
        crate::geometry::content_bounds(d, |_| true)
    })
    .map_err(|e| Problems::one("template", e))?;

    let legacy_folder = legacy_assets
        .filter(|p| p.is_dir())
        .map(crate::assets::Assets::at);
    let mut images = HashMap::new();
    for name in crate::assets::referenced(&doc) {
        let bytes = if let Some(encoded) = doc.embedded_assets.get(name) {
            let bytes = STANDARD.decode(encoded).map_err(|e| {
                Problems::one(
                    "template",
                    format!("The picture {name} in this template cannot be used: {e}"),
                )
            })?;
            if bytes.len() as u64 > crate::assets::MAX_BYTES
                || !crate::assets::matches_name(name, &bytes)
            {
                return Err(Problems::one(
                    "template",
                    format!("The picture {name} in this template cannot be used"),
                ));
            }
            bytes
        } else if let Some(folder) = &legacy_folder {
            folder.load(name).map_err(|e| {
                Problems::one(
                    "template",
                    format!("A picture in this template ({name}) cannot be used: {e}"),
                )
            })?
        } else {
            return Err(Problems::one(
                "template",
                format!("A picture in this template ({name}) is missing"),
            ));
        };
        let extension = name.rsplit('.').next().unwrap_or("png");
        let placed_asset = host
            .place_image(&bytes, extension)
            .map_err(|e| Problems::one("template", e))?;
        images.insert(name.to_owned(), placed_asset);
    }

    crate::stamps::make_independent(&mut elements);
    let ids: HashMap<String, String> = elements
        .iter()
        .map(|e| (e.id.clone(), draft.new_id()))
        .collect();
    let mut groups: HashMap<String, String> = HashMap::new();
    for e in &mut elements {
        e.id = ids[&e.id].clone();
        e.parent = e.parent.as_ref().and_then(|p| ids.get(p).cloned());
        if let Some(bindings) = &mut e.bindings {
            bindings.start_id = bindings
                .start_id
                .as_ref()
                .and_then(|id| ids.get(id).cloned());
            bindings.end_id = bindings.end_id.as_ref().and_then(|id| ids.get(id).cloned());
        }
        e.group = e.group.as_ref().map(|g| {
            groups
                .entry(g.clone())
                .or_insert_with(|| format!("grp_{}", uuid::Uuid::new_v4().simple()))
                .clone()
        });
        if let Some(image) = &mut e.image
            && let Some(asset) = images.get(&image.asset)
        {
            image.asset = asset.clone();
        }
        e.author = Some(Author::Ai);
    }
    super::stamp::position(&mut elements, bounds, at, centre);
    Ok(elements)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn place_image_asset(
    draft: &mut Draft,
    host: &mut dyn Host,
    asset: String,
    natural: [f32; 2],
    at: Option<[f32; 2]>,
    size: Option<[f32; 2]>,
    id: Option<String>,
    group: Option<String>,
    title: Option<String>,
    alt: Option<String>,
) -> Outcome {
    let (centre, room) = match draft.scope.region {
        Some([l, t, r, b]) if size.is_none() => (
            [(l + r) / 2.0, (t + b) / 2.0],
            [(r - l) * 0.9, (b - t) * 0.9],
        ),
        _ => (
            [
                draft.canvas[0] + draft.canvas[2] / 2.0,
                draft.canvas[1] + draft.canvas[3] / 2.0,
            ],
            [draft.canvas[2] * 0.8, draft.canvas[3] * 0.8],
        ),
    };
    let fit = (room[0] / natural[0]).min(room[1] / natural[1]).min(1.0);
    let mut e = Element::new("image", 0.0, 0.0);
    [e.w, e.h] = match size {
        // One number for both sides means the width; pictures keep their shape.
        Some([w, h]) if (w - h).abs() < 0.01 => [w, w * natural[1] / natural[0]],
        Some(size) => size,
        None => [natural[0] * fit, natural[1] * fit],
    };
    e.image = Some(ImageData {
        asset,
        natural,
        alt,
        ..ImageData::default()
    });
    e.style.fill = "transparent".into();
    e.label = title;
    [e.x, e.y] = at.unwrap_or([centre[0] - e.w / 2.0, centre[1] - e.h / 2.0]);
    e.id = id.unwrap_or_else(|| draft.new_id());
    e.author = Some(Author::Ai);
    finish_placed(draft, host, "image", vec![e], group, Vec::new())
}

fn finish_placed(
    draft: &mut Draft,
    host: &mut dyn Host,
    what: &str,
    mut elements: Vec<Element>,
    group: Option<String>,
    mut warnings: Vec<Value>,
) -> Outcome {
    if let Some(g) = group {
        let group = draft.group(&g);
        for e in elements.iter_mut() {
            e.group = Some(group.clone());
        }
    }
    let ids: Vec<String> = elements.iter().map(|e| e.id.clone()).collect();
    let mut next = draft.stage();
    draft.insert(&mut next, elements, None);
    draft.accept(next, None, host)?;
    warnings.extend(review::off_canvas(draft, &ids));
    let mut result = receipt(draft, &ids, warnings);
    result.value["placed"] = json!(what);
    result.value["ids"] = json!(ids.iter().take(REPORTED_IDS).collect::<Vec<_>>());
    if ids.len() > REPORTED_IDS {
        result.value["ids_omitted"] = json!(ids.len() - REPORTED_IDS);
    }
    if let Some(b) = geometry::union_all(
        draft
            .document
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .map(|e| [e.x, e.y, e.w, e.h]),
    ) {
        result.value["bounds"] = json!(geometry::report(b));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, png, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::Document;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    #[test]
    fn images_keep_their_shape_and_code_becomes_a_card() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Annotate);
        run(
            &mut d,
            "place",
            json!({"image":format!("data:image/png;base64,{}", STANDARD.encode(png(400, 200))),"at":[50,60],"box":300,"id":"shot"}),
        );
        let e = d.element("shot").unwrap();
        assert_eq!([e.x, e.y, e.w, e.h], [50.0, 60.0, 300.0, 150.0]);
        assert_eq!(e.image.as_ref().unwrap().natural, [400.0, 200.0]);
        run(
            &mut d,
            "place",
            json!({"code":"fn main() {}\n// hi","lang":"rust","highlight":[2],"id":"card"}),
        );
        let card = d.element("card").unwrap();
        assert_eq!(card.code.as_ref().unwrap().highlight, [2]);
        assert!(card.h > 60.0);
    }

    #[test]
    fn a_mermaid_flowchart_places_labelled_nodes_and_bound_arrows() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "place",
            json!({"mermaid":"flowchart LR\n  A[Start] --> B{Ready?}\n  B -->|yes| C[Go]","at":[100,100]}),
        );
        let labels: Vec<&str> = d
            .document
            .elements
            .iter()
            .filter_map(|e| e.label.as_deref())
            .collect();
        for word in ["Start", "Ready?", "Go"] {
            assert!(labels.contains(&word), "{labels:?}");
        }
        let arrows: Vec<_> = d
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "arrow")
            .collect();
        assert!(arrows.len() >= 2, "{} arrows", arrows.len());
        for arrow in arrows {
            let b = arrow.bindings.as_ref().expect("bound arrow");
            assert!(b.start_id.is_some() && b.end_id.is_some());
            assert!(d.element(b.start_id.as_deref().unwrap()).is_some());
        }
    }

    #[test]
    fn an_import_starts_at_at_and_box_sizes_it_like_a_stamp() {
        const FLOW: &str = "flowchart LR\n  A[Start] --> B{Ready?}\n  B -->|yes| C[Go]";
        // The element boxes are what the answer reports as bounds.
        let boxed = |d: &Draft| {
            d.document
                .elements
                .iter()
                .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, e| {
                    [
                        b[0].min(e.x),
                        b[1].min(e.y),
                        b[2].max(e.x + e.w),
                        b[3].max(e.y + e.h),
                    ]
                })
        };
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(&mut d, "place", json!({"mermaid": FLOW, "at": [100, 120]}));
        let b = boxed(&d);
        assert!(
            (b[0] - 100.0).abs() < 0.01 && (b[1] - 120.0).abs() < 0.01,
            "top-left {b:?}"
        );

        // A number is the width: the import keeps its shape and fits that width.
        let mut wide = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut wide,
            "place",
            json!({"mermaid": FLOW, "box": 300, "at": [10, 10]}),
        );
        let w = boxed(&wide);
        assert!((w[2] - w[0] - 300.0).abs() < 0.01, "width {}", w[2] - w[0]);

        // A box limits both sides, and this flow is wider than it is tall, so the width reaches 200.
        let mut boxed_in = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut boxed_in,
            "place",
            json!({"mermaid": FLOW, "box": [200, 60], "at": [10, 10]}),
        );
        let x = boxed(&boxed_in);
        assert!(x[2] - x[0] <= 200.01 && x[3] - x[1] <= 60.01, "{x:?}");
        assert!((x[2] - x[0] - 200.0).abs() < 0.01, "{x:?}");

        // Without at, an import is centred on the canvas.
        let mut centred = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut centred,
            "place",
            json!({"sql": "CREATE TABLE a (id INT PRIMARY KEY);\nCREATE TABLE b (a_id INT REFERENCES a(id));"}),
        );
        let c = boxed(&centred);
        let [cx, cy] = [
            centred.canvas[0] + centred.canvas[2] / 2.0,
            centred.canvas[1] + centred.canvas[3] / 2.0,
        ];
        assert!(
            ((c[0] + c[2]) / 2.0 - cx).abs() < 0.01 && ((c[1] + c[3]) / 2.0 - cy).abs() < 0.01,
            "{c:?}"
        );
    }

    #[test]
    fn bad_content_is_explained() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        assert!(fails(&mut d, "place", json!({})).contains("give one of"));
        assert!(
            fails(&mut d, "place", json!({"code":"x","mermaid":"y"})).contains("give only one")
        );
        assert!(
            fails(
                &mut d,
                "place",
                json!({"image":STANDARD.encode(b"GIF89a nope")})
            )
            .contains("Not a PNG")
        );
        assert!(fails(&mut d, "place", json!({"excalidraw":"{not json"})).contains("excalidraw"));
        assert!(
            fails(&mut d, "place", json!({"code":"x","highlight":[0]})).contains("line number")
        );
        assert!(d.document.elements.is_empty());
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        assert!(
            fails(&mut d, "place", json!({"image":{"path":"/etc/hostname"}}))
                .contains("cannot be read here")
        );
    }

    #[test]
    fn markdown_places_one_card_in_its_box_and_refuses_too_much_text() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "place",
            json!({"markdown":"# Title\n\nWrite **markdown**.","at":[40,50],"box":[400,200],"id":"note"}),
        );
        let note = d.element("note").unwrap();
        assert_eq!(note.kind, "markdown");
        assert_eq!([note.x, note.y, note.w, note.h], [40.0, 50.0, 400.0, 200.0]);
        assert!(!note.markdown.as_ref().unwrap().plain);
        run(
            &mut d,
            "place",
            json!({"markdown":"*kept* as written","plain":true,"id":"raw"}),
        );
        let raw = d.element("raw").unwrap();
        assert!(raw.markdown.as_ref().unwrap().plain);
        assert_eq!(raw.w, 520.0, "the default width is 520");
        assert!((120.0..=640.0).contains(&raw.h), "{}", raw.h);
        assert_eq!(d.document.elements.len(), 2);
        let long = "a".repeat(200_001);
        assert!(fails(&mut d, "place", json!({"markdown": long})).contains("200000"));
        assert!(
            fails(&mut d, "place", json!({"markdown":"x","code":"y"})).contains("give only one")
        );
        assert_eq!(d.document.elements.len(), 2, "a refused card adds nothing");
    }
}

#[cfg(test)]
mod timeline_tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::Document;

    #[test]
    fn a_timeline_argument_places_one_timeline_element() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "place",
            json!({"timeline": crate::timeline::EXAMPLE, "at": [100, 100]}),
        );
        let timelines: Vec<_> = d
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "timeline")
            .collect();
        assert_eq!(timelines.len(), 1);
        let text = timelines[0].timeline.as_ref().map(|t| t.text.as_str());
        assert!(text.is_some_and(|t| t.contains("1990 start ana home Born")));
    }

    #[test]
    fn a_threads_timeline_places_at_the_short_size_when_no_box_is_given() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "place",
            json!({"timeline": "style threads\ntrack a A\n0 start a\n5 end a", "at": [0, 0]}),
        );
        let e = d
            .document
            .elements
            .iter()
            .find(|e| e.kind == "timeline")
            .expect("a timeline is placed");
        assert_eq!((e.w, e.h), (540.0, 960.0));
    }

    #[test]
    fn a_bad_timeline_is_refused_with_its_line_number() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let message = fails(
            &mut d,
            "place",
            json!({"timeline": "lane a A\ntrack x X\n1990 start x zz", "at": [0, 0]}),
        );
        assert!(
            message.contains("line 3: lane zz is not declared"),
            "{message}"
        );
        assert!(d.document.elements.is_empty());
    }
}

#[cfg(test)]
mod element_id_tests {
    use super::super::testing::{Recorder, run};
    use super::super::{Draft, Mode, Profile};
    use crate::scene::Document;
    use serde_json::json;

    #[test]
    fn a_timeline_takes_the_requested_element_id_and_reports_it() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let value = run(
            &mut d,
            "place",
            json!({"timeline": crate::timeline::EXAMPLE, "at": [100, 100], "element_id": "life", "group": "story"}),
        );
        assert_eq!(value["ids"], json!(["life"]));
        assert!(value.get("ids_omitted").is_none());
        let e = d.element("life").expect("the timeline keeps the id");
        assert_eq!(e.kind, "timeline");
        let group = e.group.clone().expect("group is applied to imports too");
        assert_eq!(d.group_name(&group), "story");
    }

    #[test]
    fn a_multi_element_import_keeps_generated_ids_and_says_so() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        let mut host = Recorder::default();
        let result = super::super::call(
            &mut d,
            "place",
            &json!({"mermaid": "flowchart LR\n  A[Start] --> B{Ready?}", "at": [80, 80], "element_id": "flow"}),
            &mut host,
        );
        assert!(!result.error, "{}", result.value);
        let ids: Vec<&str> = result.value["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(ids.len() > 1, "{ids:?}");
        assert!(!ids.contains(&"flow"));
        assert!(result.value.to_string().contains("element_id"));
        for id in ids {
            assert!(d.element(id).is_some(), "{id}");
        }
    }
}

#[cfg(test)]
mod chart_place_tests {
    use crate::canvas_api::testing::{fails, run};
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::Document;
    use serde_json::json;

    #[test]
    fn a_chart_places_from_source_text_or_json_and_a_bad_one_says_why() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "place",
            json!({"chart": "chart bar\ndata\nQ,A\nq1,3\n", "at": [10, 10], "box": [500, 300], "id": "c1"}),
        );
        let c = d.element("c1").unwrap();
        assert_eq!(c.kind, "chart");
        assert_eq!([c.x, c.y, c.w, c.h], [10.0, 10.0, 500.0, 300.0]);
        run(
            &mut d,
            "place",
            json!({"chart": {"type":"line","title":"Latency","categories":["Mon","Tue"],"series":[{"name":"p50","values":[12,null]},{"name":"p99","values":[80,95],"colour":"#e03131","dash":"dashed"}]}, "at": [0, 0], "id": "c2"}),
        );
        let text = &d.element("c2").unwrap().chart.as_ref().unwrap().text;
        assert!(
            text.starts_with("chart line") && text.contains("series p99 #e03131 dashed"),
            "{text}"
        );
        assert!(crate::chart::parse(text).is_ok());
        let error = fails(&mut d, "place", json!({"chart": "chart bar\nseries\n"}));
        assert!(error.contains("line 2"), "{error}");
        let error = fails(&mut d, "place", json!({"chart": {"type": "ring"}}));
        assert!(error.contains("ring"), "{error}");
    }

    #[test]
    fn a_single_number_box_sets_the_width_of_a_code_card_and_a_chart_and_keeps_their_shape() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "place",
            json!({"code": "fn a() {\n}\n", "box": 300, "at": [0, 0], "id": "k1"}),
        );
        let k = d.element("k1").unwrap();
        // Two lines of code: the height is the code's own, not a square.
        assert_eq!([k.w, k.h], [300.0, 2.0 * 20.0 + 40.0]);
        run(
            &mut d,
            "place",
            json!({"chart": "chart bar\ndata\nQ,A\nq1,3\n", "box": 320, "at": [0, 0], "id": "c9"}),
        );
        let c = d.element("c9").unwrap();
        // The default chart is 640 x 420; one number keeps that shape.
        assert_eq!([c.w, c.h], [320.0, 320.0 * 420.0 / 640.0]);
        // Two numbers still give the box exactly.
        run(
            &mut d,
            "place",
            json!({"code": "x", "box": [200, 150], "at": [0, 0], "id": "k2"}),
        );
        let k2 = d.element("k2").unwrap();
        assert_eq!([k2.w, k2.h], [200.0, 150.0]);
    }

    #[test]
    fn a_chart_object_sent_as_a_json_string_places_like_the_object() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        // MCP clients often encode the object as a string: it must not reach the source parser.
        let encoded = r#"{"type":"line","title":"Latency","categories":["Mon","Tue"],"series":[{"name":"p50","values":[12,null]}]}"#;
        run(
            &mut d,
            "place",
            json!({"chart": encoded, "at": [0, 0], "id": "c3"}),
        );
        let text = &d.element("c3").unwrap().chart.as_ref().unwrap().text;
        assert!(
            text.starts_with("chart line") && text.contains("p50"),
            "{text}"
        );
        assert!(crate::chart::parse(text).is_ok());
        let error = fails(&mut d, "place", json!({"chart": r#"{"type": "bar""#}));
        assert!(error.contains("not valid JSON"), "{error}");
    }
}

#[cfg(test)]
mod template_place_tests {
    use crate::canvas_api::testing::{fails, png, run};
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::{Bindings, Document, Element, ImageData};
    use serde_json::json;

    fn sample_doc_with_image() -> (Document, crate::assets::Assets) {
        let mut doc = Document::default();
        doc.embed_assets = true;
        let assets = crate::assets::Assets::untitled();
        let added = assets.add_bytes(&png(120, 80)).unwrap();

        let mut rect = Element::new("rect", 10.0, 20.0);
        rect.id = "r1".into();
        rect.w = 160.0;
        rect.h = 80.0;
        rect.label = Some("Card".into());
        rect.group = Some("grp_orig".into());
        rect.style_ref = Some("foreign-style".into());
        rect.component = Some(crate::components::ComponentLink {
            master_id: "foreign-master".into(),
            template_id: "foreign-tmpl".into(),
            root: true,
            params: Default::default(),
            last_derived: None,
            overrides: Default::default(),
        });

        let mut rect2 = Element::new("rect", 220.0, 20.0);
        rect2.id = "r2".into();
        rect2.w = 100.0;
        rect2.h = 80.0;
        rect2.group = Some("grp_orig".into());

        let mut arrow = Element::new("arrow", 170.0, 60.0);
        arrow.id = "a1".into();
        arrow.w = 50.0;
        arrow.h = 1.0;
        arrow.bindings = Some(Bindings {
            start_id: Some("r1".into()),
            end_id: Some("r2".into()),
            ..Bindings::default()
        });

        let mut img = Element::new("image", 10.0, 120.0);
        img.id = "img1".into();
        img.w = 120.0;
        img.h = 80.0;
        img.image = Some(ImageData {
            asset: added.name,
            natural: [120.0, 80.0],
            alt: Some("Logo".into()),
            ..ImageData::default()
        });

        doc.elements = vec![rect, rect2, arrow, img];
        let embedded = crate::persistence::embedded(&doc, &assets.folders()).unwrap();
        (embedded, assets)
    }

    #[test]
    fn template_paste_positions_scales_remaps_ids_and_materialises_images() {
        let _folder = crate::templates::test_folder("place-template");
        let (doc, _assets) = sample_doc_with_image();
        crate::templates::create_from_document("Board One", doc, Some("Sample")).unwrap();

        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);

        // Normal paste by case-insensitive name
        let res1 = run(&mut d, "place", json!({"template": "board one"}));
        assert_eq!(res1["placed"], "template");
        let ids1: Vec<String> = res1["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids1.len(), 4);
        assert!(
            ids1.iter()
                .all(|id| !matches!(id.as_str(), "r1" | "r2" | "a1" | "img1"))
        );

        // Foreign links detached, image materialised into target draft assets, bindings remapped
        let arrow1 = d
            .document
            .elements
            .iter()
            .find(|e| e.kind == "arrow")
            .unwrap();
        let b = arrow1.bindings.as_ref().unwrap();
        assert!(ids1.contains(b.start_id.as_ref().unwrap()));
        assert!(ids1.contains(b.end_id.as_ref().unwrap()));
        for id in &ids1 {
            let el = d.element(id).unwrap();
            assert!(el.style_ref.is_none());
            assert!(el.component.is_none());
        }
        let img1 = d
            .document
            .elements
            .iter()
            .find(|e| e.kind == "image")
            .unwrap();
        let asset_name = &img1.image.as_ref().unwrap().asset;
        assert_eq!(asset_name, &format!("sha256-{}.png", "a".repeat(64)));

        // Repeated paste with `at` & `box` produces distinct IDs and respects group override
        let res2 = run(
            &mut d,
            "place",
            json!({"template": "board-one", "at": [400, 300], "box": 200, "group": "custom-grp"}),
        );
        let ids2: Vec<String> = res2["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids2.len(), 4);
        for id in &ids2 {
            assert!(!ids1.contains(id), "duplicate id {id}");
            assert_eq!(
                d.element(id)
                    .unwrap()
                    .group
                    .as_deref()
                    .map(|g| d.group_name(g)),
                Some("custom-grp")
            );
        }
        let bounds = res2["bounds"].as_array().unwrap();
        assert!(
            (bounds[0].as_f64().unwrap() - 400.0).abs() <= 4.0,
            "{bounds:?}"
        );
        assert!(
            (bounds[1].as_f64().unwrap() - 300.0).abs() <= 4.0,
            "{bounds:?}"
        );
        assert!(bounds[2].as_f64().unwrap() <= 205.0, "{bounds:?}");
    }

    #[test]
    fn template_paste_refuses_blank_and_unknown_templates() {
        let _folder = crate::templates::test_folder("place-template-errors");
        crate::templates::create("Empty Board", None, None).unwrap();
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);

        let blank_err = fails(&mut d, "place", json!({"template": "empty-board"}));
        assert!(
            blank_err.contains("is blank; add elements to its board first"),
            "{blank_err}"
        );

        let unknown_err = fails(&mut d, "place", json!({"template": "no-such-template"}));
        assert!(
            unknown_err.contains("No template 'no-such-template'"),
            "{unknown_err}"
        );
    }
}

#[cfg(test)]
mod diagram_place_tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use crate::scene::{DiagramLang, Document};
    use serde_json::json;

    #[test]
    fn place_makes_mermaid_and_d2_diagram_blocks_with_the_requested_box() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let value = run(
            &mut d,
            "place",
            json!({
                "diagram": {"lang": "mermaid", "text": "flowchart LR\n  A[Start] --> B[End]\n"},
                "at": [40, 60],
                "box": [500, 260],
                "element_id": "flow"
            }),
        );
        assert_eq!(value["ids"], json!(["flow"]));
        let e = d.element("flow").unwrap();
        assert_eq!(e.kind, "diagram");
        assert_eq!([e.x, e.y, e.w, e.h], [40.0, 60.0, 500.0, 260.0]);
        let data = e.diagram.as_ref().unwrap();
        assert_eq!(data.lang, DiagramLang::Mermaid);
        assert!(data.text.contains("A[Start]"));
        let ctx = crate::source_element::Ctx::new(Some(&d.document), false);
        let children = crate::source_element::of(e)
            .unwrap()
            .expand(e, &ctx, None)
            .unwrap();
        assert!(!children.is_empty());

        // D2 with a single number keeps its natural aspect under the width.
        run(
            &mut d,
            "place",
            json!({
                "diagram": {"lang": "d2", "text": "api -> db: query\ndb: Database\n"},
                "at": [100, 100],
                "box": 600,
                "element_id": "d2"
            }),
        );
        let d2 = d.element("d2").unwrap();
        assert_eq!(d2.diagram.as_ref().unwrap().lang, DiagramLang::D2);
        assert_eq!(d2.w, 600.0);
        assert!(d2.h > 0.0 && d2.h != 600.0, "natural aspect: {}", d2.h);

        // Without box the block keeps the default width and takes its natural height.
        run(
            &mut d,
            "place",
            json!({
                "diagram": {"text": "flowchart LR\n  X --> Y\n"},
                "element_id": "plain"
            }),
        );
        let plain = d.element("plain").unwrap();
        assert_eq!(plain.diagram.as_ref().unwrap().lang, DiagramLang::Mermaid);
        assert_eq!(plain.w, 640.0);
        assert!(plain.h > 0.0 && plain.h != 420.0);
    }

    #[test]
    fn mermaid_keep_true_makes_a_block_and_default_mermaid_stays_loose() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "place",
            json!({"mermaid": "flowchart LR\n  A[Start] --> B[End]\n", "keep": true, "at": [0, 0], "element_id": "kept"}),
        );
        let kept = d.element("kept").unwrap();
        assert_eq!(kept.kind, "diagram");
        assert_eq!(kept.diagram.as_ref().unwrap().lang, DiagramLang::Mermaid);
        run(
            &mut d,
            "place",
            json!({"mermaid": "flowchart LR\n  A[Start] --> B[End]\n", "at": [0, 0]}),
        );
        assert!(
            d.document
                .elements
                .iter()
                .any(|e| e.kind != "diagram" && e.kind != "arrow"),
            "a plain mermaid import is still loose shapes"
        );
        let error = fails(&mut d, "place", json!({"code": "x", "keep": true}));
        assert!(error.contains("only applies to mermaid"), "{error}");
    }

    #[test]
    fn a_bad_diagram_block_names_the_line_or_reason_and_changes_nothing() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let error = fails(
            &mut d,
            "place",
            json!({"diagram": {"lang": "d2", "text": "a: {\n  b\n"}}),
        );
        assert!(
            error.contains("line 1") || error.contains("not closed"),
            "{error}"
        );
        let error = fails(
            &mut d,
            "place",
            json!({"diagram": {"lang": "mermaid", "text": "gantt\n  title A\n"}}),
        );
        assert!(error.contains("not supported as a block"), "{error}");
        assert!(d.document.elements.is_empty());
        let error = fails(
            &mut d,
            "place",
            json!({"diagram": {"lang": "plantuml", "text": "a -> b"}}),
        );
        assert!(error.contains("plantuml"), "{error}");
    }
}

#[cfg(test)]
mod uml_sequence_place_tests {
    use crate::canvas_api::testing::{fails, run};
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::Document;
    use serde_json::json;

    const SRC: &str = "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello\nalt ok\nB-->>A: Hi\nend\n";

    #[test]
    fn a_uml_sequence_places_at_natural_size_and_scales_uniformly_from_one_width() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let value = run(
            &mut d,
            "place",
            json!({"uml_sequence": SRC, "at": [60, 80], "element_id": "seq", "hand": "clean"}),
        );
        assert_eq!(value["ids"], json!(["seq"]));
        assert_eq!(value["placed"], "uml_sequence");
        let e = d.element("seq").unwrap();
        let natural = crate::uml::sequence::natural_size(e).unwrap();
        assert_eq!([e.x, e.y], [60.0, 80.0]);
        assert!((e.w - natural[0]).abs() < 0.01 && (e.h - natural[1]).abs() < 0.01);
        assert_eq!(e.uml_sequence.as_ref().unwrap().text, SRC);
        // One box number is the width and keeps the diagram's shape.
        let mut w = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut w,
            "place",
            json!({"uml_sequence": SRC, "at": [0, 0], "box": 400, "element_id": "seq"}),
        );
        let e = w.element("seq").unwrap();
        assert!((e.w - 400.0).abs() < 0.01);
        assert!((e.h / e.w - natural[1] / natural[0]).abs() < 0.01);
        // Two numbers give the box exactly.
        let mut boxed = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut boxed,
            "place",
            json!({"uml_sequence": SRC, "at": [0, 0], "box": [500, 240], "element_id": "seq"}),
        );
        let e = boxed.element("seq").unwrap();
        assert_eq!([e.w, e.h], [500.0, 240.0]);
    }

    #[test]
    fn a_bad_uml_sequence_source_is_refused_without_adding_anything() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let error = fails(
            &mut d,
            "place",
            json!({"uml_sequence": "flowchart LR\nA-->B\n", "at": [0, 0]}),
        );
        assert!(error.contains("not a Mermaid sequence"), "{error}");
        assert!(d.document.elements.is_empty());
        // A sequence with an unsupported line reports it as an import warning.
        let value = run(
            &mut d,
            "place",
            json!({"uml_sequence": "sequenceDiagram\nA->>B: hi\nnonsense here\n", "at": [0, 0]}),
        );
        assert!(
            value["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["code"] == "import"),
            "{value}"
        );
    }
}
