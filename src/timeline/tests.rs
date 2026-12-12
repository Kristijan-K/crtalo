use super::*;
use crate::scene::TimelineData;

fn source(text: &str) -> Element {
    let mut e = Element::new("timeline", 380.0, 260.0);
    e.timeline = Some(TimelineData {
        text: text.into(),
        until: None,
    });
    e
}

fn labels(children: &[Element]) -> Vec<&str> {
    children
        .iter()
        .filter(|c| c.kind == "text")
        .filter_map(|c| c.label.as_deref())
        .collect()
}

#[test]
fn the_example_parses_into_sorted_events() {
    let tl = parse(EXAMPLE).expect("the example parses");
    assert_eq!(tl.lanes.len(), 3);
    assert_eq!(tl.tracks.len(), 2);
    assert_eq!(tl.tracks[0].colour, "#e03131");
    assert_eq!(tl.tracks[1].colour, "#1971c2");
    assert_eq!(tl.events.len(), 7);
    assert!(tl.events.windows(2).all(|w| w[0].t <= w[1].t));
    assert_eq!((tl.t_min, tl.t_max), (1990.0, 2025.0));
    assert_eq!(tl.direction, Direction::Up);
    assert_eq!(tl.events[3].label, "Ivo joins");
}

#[test]
fn tracks_without_a_colour_take_the_palette_in_turn() {
    let tl = parse("lane a A\ntrack x X\ntrack y Y").expect("parses");
    assert_eq!(tl.tracks[0].colour, PALETTE[0]);
    assert_eq!(tl.tracks[1].colour, PALETTE[1]);
}

#[test]
fn every_error_names_its_line() {
    let cases = [
        (
            "lane a A\ntrack x X\n1990 start y a",
            "line 3: track y is not declared",
        ),
        (
            "lane a A\ntrack x X\n1990 start x zz",
            "line 3: lane zz is not declared",
        ),
        (
            "lane a A\ntrack x X\n1990 event x",
            "line 3: track x has not started",
        ),
        (
            "lane a A\ntrack x X\n1990 start x a\n1991 start x a",
            "line 4: track x has already started",
        ),
        (
            "lane a A\ntrack x X\n1990 start x a\n1991 end x\n1992 event x",
            "line 5: track x has ended",
        ),
        (
            "lane a A\ntrack x X\n1990 start x a\n1995 merge x x",
            "line 4: track x cannot merge into itself",
        ),
        (
            "lane a A\ntrack x X\ntrack y Y\n1990 start x a\n1991 merge x y",
            "line 5: track y has not started",
        ),
        (
            "lane a A\ntrack x X\n1990 start x a\n1995 split x x a",
            "line 4: track x has already started",
        ),
        (
            "lane a A\ntrack x X\n1990 jump x",
            "line 3: unknown keyword 'jump'",
        ),
        (
            "lane a A\ntrack x X\nsoon start x a",
            "line 3: unknown keyword 'soon'",
        ),
        ("lane a A\nfoo", "line 2: unknown keyword 'foo'"),
        (
            "lane a A\ntrack x X\n1990",
            "line 3: missing action after the time",
        ),
        (
            "lane a A\ntrack x X\n1990 start x",
            "line 3: start needs a lane",
        ),
        ("direction sideways", "line 1: direction must be up or down"),
        ("lane a A\nlane a B", "line 2: lane a is already declared"),
        ("track a #zzz A", "line 1: colour must look like #rrggbb"),
    ];
    for (text, message) in cases {
        assert_eq!(parse(text).expect_err(text), message, "{text}");
    }
}

#[test]
fn limits_are_enforced_with_the_line_that_breaks_them() {
    let mut lanes = String::new();
    for i in 0..31 {
        lanes.push_str(&format!("lane l{i} L{i}\n"));
    }
    assert_eq!(
        parse(&lanes).expect_err("lanes"),
        "line 31: more than 30 lanes"
    );

    let mut events = String::from("lane a A\ntrack x X\n1 start x a\n");
    for i in 0..1000 {
        events.push_str(&format!("{} event x\n", i + 2));
    }
    assert_eq!(
        parse(&events).expect_err("events"),
        "line 1003: more than 1000 events"
    );
}

#[test]
fn comments_blank_lines_and_unsorted_events_are_read() {
    let text = "// a note\n\ntimeline\nlane a A\n\ntrack x X\n2000 event x later\n// between\n1990 start x a first\n";
    let tl = parse(text).expect("parses");
    assert_eq!(tl.events[0].label, "first");
    assert_eq!(tl.events[0].t, 1990.0);
    assert_eq!(tl.events[1].label, "later");
}

#[test]
fn split_takes_a_lane_token_only_when_it_names_a_lane() {
    let text = "lane a A\nlane b B\ntrack x X\ntrack y Y\ntrack z Z\n1990 start x a\n1995 split x y b Breaks off\n1996 split x z Ivo joins\n";
    let tl = parse(text).expect("parses");
    assert_eq!(
        tl.events[1].action,
        Action::Split {
            track: 0,
            new: 1,
            lane: Some(1)
        }
    );
    assert_eq!(tl.events[1].label, "Breaks off");
    assert_eq!(
        tl.events[2].action,
        Action::Split {
            track: 0,
            new: 2,
            lane: None
        }
    );
    assert_eq!(tl.events[2].label, "Ivo joins");
}

#[test]
fn a_track_keeps_its_x_while_it_stays_in_one_lane() {
    let tl = parse("lane a A\ntrack x X\n1990 start x a\n2000 event x\n2010 event x\n2020 end x")
        .expect("parses");
    let lay = layout(&tl, 760.0, 520.0);
    let x = lay.marks[0].at[0];
    assert_eq!(lay.marks.len(), 4);
    assert!(lay.marks.iter().all(|m| (m.at[0] - x).abs() < 1e-3));
    assert!(lay.runs[0].points.iter().all(|p| (p[0] - x).abs() < 1e-3));
}

#[test]
fn up_puts_the_earliest_time_lowest_and_down_reverses_it() {
    let text = "lane a A\ntrack x X\n1990 start x a\n2000 event x";
    let up = layout(&parse(text).expect("parses"), 760.0, 520.0);
    assert!(up.scale.y(1990.0) > up.scale.y(2000.0));
    let down_text = format!("direction down\n{text}");
    let down = layout(&parse(&down_text).expect("parses"), 760.0, 520.0);
    assert!(down.scale.y(1990.0) < down.scale.y(2000.0));
}

#[test]
fn a_single_time_still_has_a_place_on_the_page() {
    let tl = parse("lane a A\ntrack x X\n1990 start x a").expect("parses");
    let lay = layout(&tl, 760.0, 520.0);
    assert!(lay.scale.y(1990.0).is_finite());
    assert!(lay.marks[0].at[1] >= 0.0 && lay.marks[0].at[1] <= 520.0);
}

#[test]
fn everything_drawn_lies_inside_the_box() {
    let e = source(EXAMPLE);
    for child in expand(&e, None) {
        let (left, top) = (child.x - e.x, child.y - e.y);
        assert!(
            left >= -0.5
                && top >= -0.5
                && left + child.w <= e.w + 0.5
                && top + child.h <= e.h + 0.5,
            "{} lies outside the box at {:?}",
            child.id,
            (left, top, child.w, child.h)
        );
    }
}

#[test]
fn the_example_expands_to_its_dots_bars_and_labels() {
    let e = source(EXAMPLE);
    let children = expand(&e, None);
    let dots = children.iter().filter(|c| c.kind == "ellipse").count();
    let bars = children
        .iter()
        .filter(|c| c.kind == "line" && (c.w - 14.0).abs() < 0.01)
        .count();
    assert_eq!(dots, 6);
    assert_eq!(bars, 1);
    let texts = labels(&children);
    for word in [
        "Home",
        "School",
        "Work",
        "Born",
        "School",
        "First job",
        "Ivo joins",
        "Leaves",
        "Retires",
        "Promotion",
    ] {
        assert!(texts.contains(&word), "missing {word}");
    }
    let mut ids: Vec<&str> = children.iter().map(|c| c.id.as_str()).collect();
    assert!(
        ids.iter()
            .all(|id| id.starts_with(&format!("{}::tl", e.id)))
    );
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), children.len());
}

#[test]
fn a_replay_cut_hides_the_future_and_stops_the_lines_at_the_now_line() {
    let e = source(EXAMPLE);
    let cut = 2010.0;
    let lay = layout(&parse(EXAMPLE).expect("parses"), e.w, e.h);
    let now = e.y + lay.scale.y(cut);
    let children = expand(&e, Some(cut));
    let texts = labels(&children);
    assert!(texts.contains(&"Born"));
    assert!(!texts.contains(&"Leaves"));
    assert!(!texts.contains(&"Retires"));
    assert!(!texts.contains(&"Promotion"));
    let lines: Vec<&Element> = children.iter().filter(|c| c.kind == "freehand").collect();
    assert!(!lines.is_empty());
    for line in lines {
        for p in &line.points {
            let y = line.y + p[1];
            assert!(
                (y - now) * lay.scale.sign() <= 0.01,
                "{y} is beyond the now line {now}"
            );
        }
    }
    assert!(
        children
            .iter()
            .any(|c| c.kind == "line" && c.style.dash == Dash::Dashed)
    );
}

#[test]
fn a_bad_source_draws_its_error_inside_the_box() {
    let children = expand(&source("lane a A\nfoo"), None);
    assert!(
        children
            .iter()
            .any(|c| c.label.as_deref() == Some("Timeline error: line 2: unknown keyword 'foo'"))
    );
}

#[test]
fn times_read_as_whole_numbers_or_two_places() {
    assert_eq!(format_time(1990.0), "1990");
    assert_eq!(format_time(2.25), "2.25");
    assert_eq!(format_time(2.1), "2.1");
    assert_eq!(format_time(0.0), "0");
}

#[test]
fn the_clock_runs_the_axis_from_the_earliest_to_the_latest_time() {
    let e = source(EXAMPLE);
    let clock = clock(&e).expect("the example has a clock");
    assert_eq!((clock.t_min, clock.t_max, clock.times), (1990.0, 2025.0, 7));
    assert!(clock.from[1] > clock.to[1]);
    assert_eq!(clock.from[0], e.x + AXIS_X);
}
