//! Marks: the milestones of a timeline and the data points of a chart, each named by its id. Callouts,
//! arrows and shapes may start or end on a mark, and a pin may sit on one. A mark must be shown in its
//! host's box, and a chart linked to a table is read with the table's rows first.
use super::args;
use crate::chart;
use crate::scene::Element;
use crate::timeline;

/// Most mark ids an error lists. A larger chart says how many more there are.
const MAX_LISTED: usize = 20;

/// One mark of a host as the host draws it: its id, where it is in world coordinates, and whether it
/// is shown in the host's box.
struct Listed {
    id: String,
    point: [f32; 2],
    shown: bool,
}

/// Checks that `id` names a mark of `host` that is shown in its box, and returns where it is. A
/// problem names the host and the marks it has, or the reason a linked chart cannot be read.
pub(super) fn check<'a>(
    host: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
    id: &str,
) -> Result<[f32; 2], String> {
    let (noun, marks) = list(host, find)?;
    match marks.iter().find(|m| m.id == id) {
        None => Err(missing(host, noun, id, &marks)),
        Some(m) if !m.shown => Err(format!(
            "{noun} {id:?} lies outside the {}'s box",
            host.kind
        )),
        Some(m) => Ok(m.point),
    }
}

/// Where a mark of `host` is, in world coordinates, when it is shown. A milestone is where it sits in the
/// finished timeline; a data point is where it is drawn in the chart.
pub(super) fn point<'a>(
    host: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
    id: &str,
) -> Option<[f32; 2]> {
    match host.kind.as_str() {
        "timeline" => timeline::final_mark_point(host, id),
        "chart" => chart::shown_mark_point(host, find, id),
        _ => None,
    }
}

/// The noun a host's marks go by in messages, and every mark it has. A host that is neither a timeline
/// nor a chart has none, and a chart whose link does not resolve says why.
fn list<'a>(
    host: &Element,
    find: &dyn Fn(&str) -> Option<&'a Element>,
) -> Result<(&'static str, Vec<Listed>), String> {
    match host.kind.as_str() {
        "timeline" => Ok((
            "milestone",
            timeline::final_marks(host)
                .into_iter()
                .map(|m| Listed {
                    id: m.id,
                    point: m.point,
                    shown: m.shown,
                })
                .collect(),
        )),
        "chart" => {
            chart::linked(host, find)?;
            Ok((
                "data point",
                chart::shown_marks(host, find)
                    .into_iter()
                    .map(|m| Listed {
                        id: m.id,
                        point: m.point,
                        shown: m.shown,
                    })
                    .collect(),
            ))
        }
        other => Err(format!(
            "mark needs a timeline or a chart, and {:?} is a {other}",
            host.id
        )),
    }
}

/// The message for a mark the host does not have: the marks it has, up to `MAX_LISTED`, and a close
/// match when there is one.
fn missing(host: &Element, noun: &str, id: &str, marks: &[Listed]) -> String {
    let ids: Vec<&str> = marks.iter().map(|m| m.id.as_str()).collect();
    let listed = if ids.is_empty() {
        format!("the {} has no {noun}s", host.kind)
    } else {
        let shown = ids.iter().take(MAX_LISTED).copied().collect::<Vec<_>>();
        let more = ids.len().saturating_sub(MAX_LISTED);
        let rest = if more > 0 {
            format!(", and {more} more")
        } else {
            String::new()
        };
        format!("its {noun}s are {}{rest}", shown.join(", "))
    };
    let hint = args::closest(id, ids.iter().copied())
        .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
    format!("no {noun} {id:?} on {:?}; {listed}{hint}", host.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ChartData;

    fn chart(text: &str) -> Element {
        let mut e = Element::new("chart", 0.0, 0.0);
        // A fixed id: messages name the host, and a random id could contain an id a test looks for.
        e.id = "host".into();
        e.w = 640.0;
        e.h = 420.0;
        e.chart = Some(ChartData {
            text: text.into(),
            reveal: None,
        });
        e
    }

    fn none<'a>(_: &str) -> Option<&'a Element> {
        None
    }

    #[test]
    fn a_chart_mark_is_a_data_point_and_an_unknown_one_lists_the_ids() {
        let e = chart("chart bar\ndata\nQ,A\nq1,10\nq2,20\n");
        let error = check(&e, &none, "q9").unwrap_err();
        assert!(error.starts_with("no data point \"q9\""), "{error}");
        assert!(error.contains("its data points are q1, q2"), "{error}");
        assert!(check(&e, &none, "q2").is_ok());
    }

    #[test]
    fn a_long_list_of_marks_names_twenty_and_how_many_more() {
        let mut text = String::from("chart bar\ndata\nQ,A\n");
        for k in 1..=30 {
            text.push_str(&format!("c{k},{k}\n"));
        }
        let error = check(&chart(&text), &none, "zz").unwrap_err();
        assert!(error.contains("c1, c2, c3"), "{error}");
        assert!(error.contains("c20, and 10 more"), "{error}");
        assert!(!error.contains("c21"), "{error}");
    }

    #[test]
    fn a_broken_link_is_the_problem_not_an_empty_chart() {
        let e = chart("chart bar\ndata_from nowhere\n");
        let error = check(&e, &none, "q1").unwrap_err();
        assert!(error.contains("nowhere"), "{error}");
        assert!(!error.contains("has no data points"), "{error}");
    }

    #[test]
    fn a_host_that_is_neither_a_timeline_nor_a_chart_has_no_marks() {
        let e = Element::new("rect", 0.0, 0.0);
        let error = check(&e, &none, "q1").unwrap_err();
        assert!(
            error.contains("mark needs a timeline or a chart"),
            "{error}"
        );
    }
}
