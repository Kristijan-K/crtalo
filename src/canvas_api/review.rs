//! Warnings a model can act on. None of them stop a call.
use super::geometry::{self, Rect};
use super::inspect::InspectOptions;
use super::{Draft, Mode, Profile, colour};
use crate::scene::{Element, FillStyle, Hand, Stage};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

fn freehand(e: &Element) -> bool {
    e.kind == "freehand" && e.style.stroke != "transparent"
}

fn listed(ids: &[String]) -> Vec<&String> {
    ids.iter().take(12).collect()
}

/// Everything worth saying after strokes were drawn.
pub fn strokes(draft: &Draft, ids: &[String]) -> Vec<Value> {
    let mut out = off_canvas(draft, ids);
    let diagonal = geometry::diagonal(draft.canvas).max(100.0);
    let mut straight = Vec::new();
    let mut sparse = Vec::new();
    let mut open = Vec::new();
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    for e in draft
        .document
        .elements
        .iter()
        .filter(|e| wanted.contains(e.id.as_str()) && freehand(e))
    {
        if e.style.fill_style != FillStyle::None && e.style.fill != "transparent" && !e.closed {
            open.push(e.id.clone());
        }
        // Clean geometry, construction lines and curves given as paths are meant to look this way.
        if e.d.is_some()
            || e.hand == Some(Hand::Clean)
            || e.stage == Some(Stage::Construct)
            || draft.mode == Mode::Diagram
        {
            continue;
        }
        for line in geometry::lines(&draft.document, e) {
            let m = geometry::measure(&line);
            let turn = if m.points > 2 {
                m.turning / (m.points - 2) as f32
            } else {
                0.0
            };
            if m.points == 2 && m.length > diagonal * 0.25 {
                straight.push(e.id.clone());
            } else if m.points > 2 && m.longest > (diagonal * 0.05).max(40.0) && turn > 12.0 {
                // A long curve from a handful of points is the worse of the two.
                if m.length / m.points as f32 > diagonal * 0.05 && m.turning > 60.0 {
                    sparse.push(e.id.clone());
                } else {
                    straight.push(e.id.clone());
                }
            }
        }
    }
    if !sparse.is_empty() {
        out.push(json!({"code":"few_points","ids":listed(&sparse),"say":"Very few points for a long curve, so it will look angular. Use d with C or Q curves, or a point every 15–30 units."}));
    }
    if !straight.is_empty() {
        out.push(json!({"code":"straight_lines","ids":listed(&straight),"say":"Long dead-straight runs. Natural outlines bend: use d with curves, or add points where the form changes."}));
    }
    if !open.is_empty() {
        out.push(json!({"code":"open_region","ids":listed(&open),"say":"Filled, but the outline is not closed. End where it starts, add Z, or set closed."}));
    }
    out.extend(hidden_lines(draft));
    out.extend(general(draft));
    out
}

pub fn off_canvas(draft: &Draft, ids: &[String]) -> Vec<Value> {
    if draft.mode == Mode::Tidy {
        return Vec::new();
    }
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let index = crate::geometry::Index::new(&draft.document);
    let out: Vec<String> = draft
        .document
        .elements
        .iter()
        .filter(|e| wanted.contains(e.id.as_str()))
        .filter(|e| {
            let b = draft.bounds_with(&index, e);
            !geometry::inside(b, draft.canvas, 2.0)
        })
        .map(|e| e.id.clone())
        .collect();
    if out.is_empty() {
        return Vec::new();
    }
    let place = if draft.profile == Profile::Headless {
        "the page"
    } else {
        "what the person can see"
    };
    let say = format!(
        "Partly outside {place} {:?}. Move or scale it with revise, unless it is meant to run off the edge.",
        geometry::report(draft.canvas)
    );
    vec![json!({"code":"off_canvas","ids":listed(&out),"say":say})]
}

/// Colours the request named that nothing in the drawing has.
pub fn missing_colours(draft: &Draft) -> Vec<&'static str> {
    let used: Vec<&str> = draft
        .document
        .elements
        .iter()
        .flat_map(|e| {
            let fill = (e.style.fill_style != FillStyle::None).then_some(e.style.fill.as_str());
            [
                Some(e.style.stroke.as_str()),
                fill,
                e.style.text_color.as_deref(),
            ]
        })
        .flatten()
        .collect();
    colour::asked(&draft.brief)
        .into_iter()
        .filter(|family| !used.iter().any(|c| colour::belongs(c, family)))
        .collect()
}

pub fn colour_missing(draft: &Draft) -> Option<Value> {
    let asked = colour::asked(&draft.brief);
    (!asked.is_empty()).then(|| {
        json!({"code":"default_colour","say":format!("No colour was given, so this is in the default ink, but the request names {}. Set color.", asked.join(", "))})
    })
}

/// Outlines of two different objects that cross where one should hide the other.
fn hidden_lines(draft: &Draft) -> Option<Value> {
    if draft.mode != Mode::Draw {
        return None;
    }
    let mut groups: BTreeMap<&str, Vec<&Element>> = BTreeMap::new();
    for e in draft
        .added()
        .filter(|e| freehand(e) && e.stage == Some(Stage::Contour))
    {
        if let Some(group) = e.group.as_deref() {
            groups.entry(group).or_default().push(e);
        }
    }
    if groups.len() < 2 || groups.len() > 40 {
        return None;
    }
    let solid = |group: &str| {
        draft.added().any(|e| {
            e.group.as_deref() == Some(group)
                && e.style.fill != "transparent"
                && e.style.fill_style != FillStyle::None
                && e.style.fill_style != FillStyle::Hatch
        })
    };
    let order = |group: &str| {
        draft
            .document
            .elements
            .iter()
            .position(|e| e.group.as_deref() == Some(group))
    };
    let parts: Vec<(&str, Vec<Vec<geometry::Point>>, Rect)> = groups
        .iter()
        .filter_map(|(name, list)| {
            let lines: Vec<_> = list
                .iter()
                .flat_map(|e| geometry::lines(&draft.document, e))
                .collect();
            let b = geometry::union_all(lines.iter().filter_map(|l| geometry::bounds(l)))?;
            Some((*name, lines, b))
        })
        .collect();
    let mut budget = 400_000;
    let mut found = Vec::new();
    for (i, a) in parts.iter().enumerate() {
        for b in &parts[i + 1..] {
            let smaller = geometry::area(a.2).min(geometry::area(b.2));
            if smaller <= 0.0 || geometry::overlap_area(a.2, b.2) < smaller * 0.15 {
                continue;
            }
            let nearer = if order(a.0) > order(b.0) { a.0 } else { b.0 };
            if solid(nearer) {
                continue;
            }
            let count = geometry::crossings(&a.1, &b.1, &mut budget);
            if count >= 2 {
                let mut spare = budget;
                let at = geometry::first_crossing(&a.1, &b.1, &mut spare);
                found.push((
                    format!("{} and {}", draft.group_name(a.0), draft.group_name(b.0)),
                    at,
                ));
            }
        }
    }
    (!found.is_empty()).then(|| {
        let spots: Vec<String> = found
            .iter()
            .take(4)
            .map(|(label, at)| match at {
                Some(p) => format!("{label} near ({}, {})", p[0].round(), p[1].round()),
                None => label.clone(),
            })
            .collect();
        json!({"code":"overlapping_outlines","groups":found.iter().take(4).map(|(label, _)| label).collect::<Vec<_>>(),"at":found.iter().take(4).filter_map(|(_, at)| at.map(|p| [p[0].round(), p[1].round()])).collect::<Vec<_>>(),"say":format!("Outlines of different things cross, so both show through: {}. Draw far to near, stop the far lines where the near thing covers them, or fill the near thing solid.", spots.join("; "))})
    })
}

/// Below this share of the canvas (width or height) a drawing reads as small.
const SMALL: f32 = 0.55;

/// Warnings about the drawing as a whole.
pub fn general(draft: &Draft) -> Vec<Value> {
    let mut out = Vec::new();
    let total = draft.added().count();
    if draft.vision && total > 0 {
        let unseen = draft.strokes_since_look;
        if draft.looks == 0 && unseen >= 8 {
            out.push(json!({"code":"no_look","say":"You have not looked at the drawing yet. Call look now and fix the shape before adding detail."}));
        } else if unseen >= 40 {
            out.push(json!({"code":"no_look","say":format!("{unseen} changes since you last looked. Call look.")}));
        }
    }
    if draft.mode == Mode::Draw
        && total >= 6
        && (draft.profile == Profile::Headless || draft.base.elements.is_empty())
        && let Some(coverage) = draft.coverage()
        && coverage < SMALL
    {
        // Scaling about the centre keeps the drawing where it is; revise does that by default.
        let factor = ((0.75 / coverage.max(0.01)) * 10.0)
            .round()
            .clamp(11.0, 30.0)
            / 10.0;
        out.push(json!({"code":"small","coverage":(coverage * 100.0).round(),"say":format!("The drawing spans {}% of the canvas at its widest (width or height). Aim for 60–90%: scale it about its centre with revise, e.g. {{\"scale\":[{{\"ids\":[\"the strokes to grow\"],\"by\":{factor}}}]}}. Scaling about the centre is the default.", (coverage * 100.0).round())}));
    }
    out
}

/// Marker fills too intricate for the clipping budget. Each is painted as one solid wash instead
/// of its passes, which the person may not expect, so the warning names the element.
pub fn marker_budget(draft: &Draft, ids: &[String]) -> Vec<Value> {
    let marked: Vec<&Element> = draft
        .document
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id) && e.style.fill_style == FillStyle::Marker)
        .collect();
    if marked.is_empty() {
        return Vec::new();
    }
    let index = crate::geometry::Index::new(&draft.document);
    marked
        .into_iter()
        .filter(|e| {
            let strokes = crate::geometry::paths(&index, e);
            let mine = (e.hand == Some(crate::scene::Hand::Mine))
                .then(crate::app::hand::saved)
                .flatten();
            crate::render::marker_overflows(e, &strokes, draft.document.version, mine.as_ref())
        })
        .map(|e| {
            json!({"code":"marker_clip_budget","ids":[e.id],"say":format!("The marker colour of {} is too intricate to clip to its outline, so it is painted as one solid wash of the whole region instead of marker passes. Give the region a simpler outline (fewer points or fewer tight turns) to keep the marker passes.", e.id)})
        })
        .collect()
}

/// The inspector's blocking findings on the actual document, kept to what this run
/// owns: every element in a headless drawing, and in an editor or live run the
/// elements it added or changed, so pre-existing faults elsewhere do not block
/// unrelated work. A blank result counts when the run changed anything (or always,
/// headless). Unresolved text_clipped, meaningful overlaps and off-page content are
/// blocking; the caller may keep a code on purpose through finish accept. When the
/// inspection itself could not cover every element (report truncated), that is
/// disclosed as a blocking inspection_incomplete finding rather than a clean bill:
/// per-element blocking checks always cover everything, but pair checks are
/// capped, so an overlap among the rest cannot be ruled out.
fn blocking_findings(draft: &Draft) -> Vec<Value> {
    use std::collections::{HashMap, HashSet};
    let report = super::inspect::inspect_draft(draft, &InspectOptions::default());
    let base: HashMap<&str, &Element> = draft
        .base
        .elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let scope: HashSet<&str> = if draft.profile == Profile::Headless {
        draft
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect()
    } else {
        draft
            .document
            .elements
            .iter()
            .filter(|e| base.get(e.id.as_str()).is_none_or(|old| *old != *e))
            .map(|e| e.id.as_str())
            .collect()
    };
    let mut findings: Vec<Value> = report
        .findings
        .iter()
        .filter(|f| {
            f.severity == super::inspect::Severity::Blocking
                || matches!(
                    f.code.as_str(),
                    "timeline_label_overlap"
                        | "arrow_label_overlap"
                        | "opposite_arrows"
                        | "duplicate_arrows"
                        | "callout_covers_label"
                )
        })
        .filter(|f| {
            (!f.ids.is_empty() && f.ids.iter().any(|id| scope.contains(id.as_str())))
                || (f.code == "blank_result"
                    && (draft.profile == Profile::Headless || draft.changed()))
        })
        .map(|f| f.to_warning())
        .collect();
    if report.truncated && (draft.profile == Profile::Headless || draft.changed()) {
        findings.push(json!({
            "code": "inspection_incomplete",
            "severity": "blocking",
            "ids": [],
            "say": format!("The quality inspection could not check every element: pair checks cover {} of {} elements, so some overlaps cannot be ruled out. Call inspect to see what was checked, or finish with accept [\"inspection_incomplete\"] to accept the unchecked rest.", report.elements_checked, draft.document.elements.len()),
            "fix": {"action": "Narrow the drawing or your scope so inspection covers everything, or accept inspection_incomplete at finish."},
            "details": {"elements_checked": report.elements_checked, "elements": draft.document.elements.len()},
        }));
    }
    findings
}

/// What a careful artist would still fix before stopping.
pub fn final_check(draft: &Draft) -> Vec<Value> {
    let mut out = general(draft);
    let all: Vec<String> = draft.added().map(|e| e.id.clone()).collect();
    out.extend(blocking_findings(draft));
    out.extend(marker_budget(draft, &all));
    let missing = missing_colours(draft);
    if !missing.is_empty() && !all.is_empty() {
        out.push(json!({"code":"missing_colour","say":format!("The request names {} and nothing in the drawing has that colour.", missing.join(", "))}));
    }
    out.extend(hidden_lines(draft));
    out
}

#[cfg(test)]
mod tests {
    use super::super::testing::run;
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::Document;

    fn draft(brief: &str) -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        // These tests measure against a fixed page, not the ambient default.
        d.canvas = [0.0, 0.0, 1200.0, 800.0];
        d.brief = brief.into();
        d
    }

    fn codes(value: &Value) -> Vec<String> {
        value["warnings"]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|w| w["code"].as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn stroke_problems_are_named() {
        let mut d = draft("an orange fox");
        let value = run(
            &mut d,
            "draw",
            json!({"strokes":[
                {"id":"out","points":[[1100,700],[1150,750],[1180,900]]},
                {"id":"curve","points":[[100,400],[250,150],[500,160],[600,420],[350,600]]},
                {"id":"line","points":[[0,0],[1000,700]]},
                {"id":"open","points":[[100,100],[130,120],[160,100]],"fill":"#ffaa00"},
                {"id":"fine","d":"M100 100 Q400 100 500 400"}
            ]}),
        );
        let found = codes(&value);
        for code in ["off_canvas", "few_points", "straight_lines", "open_region"] {
            assert!(
                found.contains(&code.to_owned()),
                "{code} missing from {value}"
            );
        }
        assert!(found.contains(&"default_colour".to_owned()), "{value}");
        assert!(!value["warnings"].to_string().contains("fine"));
        let value = run(
            &mut d,
            "draw",
            json!({"strokes":[{"points":[[1,1],[20,20]],"color":"#e8833a"}]}),
        );
        assert!(!codes(&value).contains(&"default_colour".to_owned()));
    }

    #[test]
    fn small_unseen_and_uncoloured_drawings_are_called_out() {
        let mut d = draft("a brown and white dog");
        let strokes: Vec<Value> = (0..10)
            .map(|i| json!({"points":[[500+i,400],[520+i,420]]}))
            .collect();
        let value = run(&mut d, "draw", json!({"strokes":strokes}));
        assert!(
            codes(&value).contains(&"small".to_owned())
                && codes(&value).contains(&"no_look".to_owned()),
            "{value}"
        );
        assert_eq!(missing_colours(&d), ["brown", "white"]);
        run(
            &mut d,
            "fill",
            json!({"region":"M0 0 L1200 0 L1200 800 Z","color":"#8b5a2b"}),
        );
        assert_eq!(missing_colours(&d), ["white"]);
        d.vision = false;
        assert!(
            !final_check(&d).iter().any(|w| w["code"] == "no_look"),
            "a model without vision cannot look"
        );
    }

    #[test]
    fn a_long_low_animal_is_not_small_and_a_tiny_one_is_scaled_about_its_centre() {
        // Spans 90% of the width but only 20% of the height: large enough.
        let mut d = draft("");
        let long: Vec<Value> = (0..8)
            .map(|i| json!({"points":[[100+i*120,380],[160+i*120,300],[220+i*120,380]]}))
            .collect();
        let value = run(&mut d, "draw", json!({"strokes":long}));
        assert!(!codes(&value).contains(&"small".to_owned()), "{value}");
        assert!(d.coverage().unwrap() >= 0.75, "{:?}", d.coverage());

        // A small drawing in the middle of the canvas is called out with a scale to try.
        let mut d = draft("");
        let tiny: Vec<Value> = (0..8)
            .map(|i| json!({"points":[[500+i*5,400],[520+i*5,420]]}))
            .collect();
        let value = run(&mut d, "draw", json!({"strokes":tiny}));
        let small = value["warnings"]
            .as_array()
            .and_then(|w| w.iter().find(|w| w["code"] == "small"))
            .cloned()
            .unwrap_or_else(|| panic!("no small warning: {value}"));
        let say = small["say"].as_str().unwrap();
        assert!(
            say.contains("% of the canvas") && say.contains("revise") && say.contains("scale"),
            "{say}"
        );
        assert!(say.contains("\"by\":"), "{say}");
    }

    #[test]
    fn crossing_outlines_warn_until_the_near_one_hides_the_far_one() {
        let mut d = draft("");
        run(
            &mut d,
            "draw",
            json!({"stage":"contour","group":"tail","strokes":[{"d":"M200 300 C400 200 500 500 700 300"}]}),
        );
        let value = run(
            &mut d,
            "draw",
            json!({"stage":"contour","group":"body","strokes":[{"d":"M400 200 L600 200 L600 500 L400 500 Z"}]}),
        );
        assert!(
            codes(&value).contains(&"overlapping_outlines".to_owned()),
            "{value}"
        );
        // The warning says where the outlines cross, in world units.
        let say = value["warnings"]
            .as_array()
            .and_then(|w| w.iter().find(|w| w["code"] == "overlapping_outlines"))
            .and_then(|w| w["say"].as_str())
            .unwrap_or_default()
            .to_owned();
        assert!(say.contains("near ("), "{say}");
        let value = run(&mut d, "fill", json!({"region":["body"],"color":"#f0a050"}));
        assert!(!codes(&value).contains(&"overlapping_outlines".to_owned()));
        assert!(
            !final_check(&d)
                .iter()
                .any(|w| w["code"] == "overlapping_outlines")
        );
    }
}
