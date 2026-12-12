use super::*;
use crate::scene::TimelineData;

/// The example in the documentation.
const THREADS: &str = "timeline
style threads
track grandma #8ea2ff Grandma
track mom #ff7aa8 Mom
track me #d4ff5e Me
track dad #7ab8ff Dad
track grandpa #e6e9f2 Grandpa
0 start grandma
0 start mom
0 start dad
0 start grandpa
30 start me Born
62 end grandpa
71 end grandma
80 event mom Retires
";

/// A threads element at its short size.
fn threads_at(text: &str, until: Option<f32>) -> (Element, Vec<Element>) {
    let mut e = Element::new("timeline", 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (0.0, 0.0, 540.0, 960.0);
    e.timeline = Some(TimelineData {
        text: text.into(),
        until,
    });
    let children = expand(&e, until);
    (e, children)
}

fn heads(children: &[Element]) -> Vec<&Element> {
    children
        .iter()
        .filter(|c| c.kind == "ellipse" && (c.w - 10.0).abs() < 1e-3)
        .collect()
}

fn centre(e: &Element) -> Point {
    [e.x + e.w / 2.0, e.y + e.h / 2.0]
}

#[test]
fn the_style_is_chart_by_default_and_threads_when_asked() {
    assert_eq!(parse(EXAMPLE).expect("parses").look, Look::Chart);
    assert_eq!(parse(THREADS).expect("parses").look, Look::Threads);
    assert_eq!(
        parse("style sideways").expect_err("refused"),
        "line 1: style must be chart or threads"
    );
}

#[test]
fn threads_starts_need_no_lane_and_each_track_gets_a_column() {
    let tl =
        parse("style threads\ntrack a A\ntrack b B\n0 start a\n5 start b Born").expect("parses");
    assert!(!tl.lanes_declared);
    assert_eq!(tl.lanes.len(), 2);
    assert_eq!(tl.events[0].action, Action::Start { track: 0, lane: 0 });
    assert_eq!(tl.events[1].action, Action::Start { track: 1, lane: 1 });
    assert_eq!(tl.events[1].label, "Born");
}

#[test]
fn chart_starts_still_need_a_lane() {
    assert_eq!(
        parse("track a A\n0 start a").expect_err("refused"),
        "line 2: start needs a lane"
    );
    assert_eq!(
        parse("style threads\nlane a A\ntrack x X\n0 start x").expect_err("refused"),
        "line 4: start needs a lane"
    );
}

#[test]
fn colours_mix_and_lighten() {
    assert_eq!(mix("#ff0000", "#000000", 0.5), "#800000");
    assert_eq!(lighten("#000000", 1.0), "#ffffff");
    assert_eq!(lighten("#102030", 0.0), "#102030");
}

#[test]
fn the_waves_fade_to_nothing_at_a_bend() {
    assert_eq!(wave_offset("me", 150.0, &[(100.0, 150.0)]), 0.0);
    assert_eq!(wave_offset("me", 100.0, &[(100.0, 150.0)]), 0.0);
}

#[test]
fn a_threads_timeline_has_a_night_background_and_opaque_parts() {
    let (_, children) = threads_at(THREADS, None);
    let first = &children[0];
    assert_eq!(
        (first.kind.as_str(), first.style.fill.as_str()),
        ("rect", "#0b1020")
    );
    assert_eq!((first.w, first.h), (540.0, 960.0));
    assert!(children.iter().all(|c| c.style.opacity == 1.0));
    let threads = children.iter().filter(|c| c.kind == "freehand").count();
    assert_eq!(threads, 2 * 5, "an underlay and a thread per track");
}

#[test]
fn every_track_has_one_head_with_its_name_above_it() {
    let (_, children) = threads_at(THREADS, None);
    assert_eq!(heads(&children).len(), 5);
    for name in ["Grandma", "Mom", "Me", "Dad", "Grandpa"] {
        let label = children
            .iter()
            .find(|c| c.label.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{name} is not drawn"));
        let [nx, ny] = centre(label);
        let head = heads(&children)
            .into_iter()
            .find(|h| (centre(h)[0] - nx).abs() < 1e-3)
            .unwrap_or_else(|| panic!("{name} has no head"));
        assert!(
            (ny - (centre(head)[1] - NAME_OFFSET)).abs() < 1e-3,
            "{name} is not above its head"
        );
    }
}

#[test]
fn the_ended_heads_are_dim_and_the_others_are_white() {
    let (_, children) = threads_at(THREADS, None);
    let dim = heads(&children)
        .iter()
        .filter(|h| h.style.fill != "#ffffff")
        .count();
    assert_eq!(dim, 2, "grandpa and grandma have ended");
}

#[test]
fn a_replay_puts_each_head_at_its_track_tip_and_names_only_started_tracks() {
    let (_, early) = threads_at(THREADS, Some(10.0));
    assert_eq!(heads(&early).len(), 4, "me has not started");
    assert!(!early.iter().any(|c| c.label.as_deref() == Some("Me")));
    let (e, _) = threads_at(THREADS, Some(10.0));
    let lay = layout(&parse(THREADS).expect("parses"), e.w, e.h);
    // Early on the present is below the follow line, so the heads rise without scrolling.
    for head in heads(&early) {
        assert!(
            (centre(head)[1] - lay.scale.y(10.0)).abs() < 1e-2,
            "{:?}",
            centre(head)
        );
    }
}

#[test]
fn once_the_present_passes_the_follow_line_the_drawing_scrolls_so_it_stays_there() {
    let (e, children) = threads_at(THREADS, Some(60.0));
    let lay = layout(&parse(THREADS).expect("parses"), e.w, e.h);
    let [_, top, _, bottom] = lay.plot;
    let line = top + FOLLOW_SHARE * (bottom - top);
    let heads = heads(&children);
    assert_eq!(heads.len(), 5);
    for head in heads {
        assert!(
            (centre(head)[1] - line).abs() < 1e-2,
            "{:?} is not on {line}",
            centre(head)
        );
    }
}

#[test]
fn nothing_threads_draws_lies_outside_the_box() {
    for until in [None, Some(10.0), Some(60.0), Some(79.0)] {
        let (e, children) = threads_at(THREADS, until);
        for child in children.iter().skip(1) {
            let (left, top) = (child.x - e.x, child.y - e.y);
            assert!(
                left >= -0.5
                    && top >= -0.5
                    && left + child.w <= e.w + 0.5
                    && top + child.h <= e.h + 0.5,
                "{} at {until:?} lies outside: {:?}",
                child.id,
                (left, top, child.w, child.h)
            );
        }
    }
}

#[test]
fn a_chart_timeline_draws_as_before() {
    let mut e = Element::new("timeline", 380.0, 260.0);
    e.timeline = Some(TimelineData {
        text: EXAMPLE.into(),
        until: None,
    });
    let children = expand(&e, None);
    assert!(
        children
            .iter()
            .all(|c| c.kind != "ellipse" || (c.w - 6.0 * 2.0).abs() < 1e-3)
    );
    assert_eq!(children.iter().filter(|c| c.kind == "ellipse").count(), 6);
}

/// The threads example that the threads tests read: people move between lanes, one shares a lane
/// with another, and one walks beside another for a while.
const MOVES_EXAMPLE: &str = "timeline
style threads
lane west Split
lane home Zagreb
lane east Vienna
track me #d4ff5e Me
track ana #ff7aa8 Ana
track ivo #7ab8ff Ivo
track kid #ffd166 Kid
0 start me home
0 start ivo home
2 start ana west
18 move ivo east Studies abroad
22 move ana home Moves in
24 move ivo home Comes back
28 move me east Job in Vienna
29 move ana east Follows
33 start kid east Born
40 move ivo west Moves to the coast
45 move me home
45 move ana home
45 move kid home
60 end ivo
";

/// The walking example from the documentation.
const TOGETHER_EXAMPLE: &str = "timeline
style threads
lane west Split
lane home Zagreb
lane east Vienna
track me #d4ff5e Me
track ana #ff7aa8 Ana
track ivo #7ab8ff Ivo
track kid #ffd166 Kid
0 start me home
0 start ivo home
2 start ana west
16-18 move ivo east Studies abroad
22 join ana me Meets Me
24 move ivo home Comes back
27-28 move me east Job in Vienna
33 start kid east Born
36 join kid me
40 move ivo west Moves to the coast
44-45 move me home Back home
50 leave kid Own way
60 end ivo
";

fn track_index(tl: &Timeline, id: &str) -> usize {
    tl.tracks
        .iter()
        .position(|t| t.id == id)
        .expect("a declared track")
}

/// The name texts of the threads style: its text at the name size.
fn names_of(children: &[Element]) -> Vec<&Element> {
    children
        .iter()
        .filter(|c| c.kind == "text" && c.style.font_size == Some(NAME_TEXT))
        .collect()
}

fn mark_at(lay: &Layout, t: f32) -> Mark {
    lay.marks
        .iter()
        .find(|m| m.t == t)
        .cloned()
        .expect("a mark at that time")
}

fn line_of(lay: &Layout, track: usize) -> Vec<Point> {
    lay.runs
        .iter()
        .find(|r| r.track == track)
        .map(|r| r.points.clone())
        .expect("a line for that track")
}

fn overlaps(a: &Element, b: &Element) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// The error a source gives, which must be one.
fn refused(text: &str) -> String {
    parse(text).expect_err("refused")
}

#[test]
fn a_range_is_two_times_and_a_negative_time_is_still_one_time() {
    let tl =
        parse("lane a A\nlane b B\ntrack x X\n-10 start x a\n-10--5 move x b Moves\n-5 event x")
            .expect("parses");
    assert_eq!(tl.events[0].from, None);
    assert_eq!(tl.events[0].t, -10.0);
    assert_eq!(tl.events[1].from, Some(-10.0));
    assert_eq!(tl.events[1].t, -5.0);
    let tl = parse(
        "lane a A\nlane b B\ntrack x X\n1990 start x a\n1996-1998 move x b Moves\n2025 event x",
    )
    .expect("parses");
    assert_eq!((tl.events[1].from, tl.events[1].t), (Some(1996.0), 1998.0));
}

#[test]
fn every_range_error_names_its_line() {
    assert_eq!(
        refused("lane a A\nlane b B\ntrack x X\n1990 start x a\n1995-1990 move x b"),
        "line 5: a range must go forward in time"
    );
    assert_eq!(
        refused("lane a A\ntrack x X\n1990-1995 start x a"),
        "line 3: only move, join, leave and merge take a time range"
    );
    assert_eq!(
        refused("lane a A\ntrack x X\n1990 start x a\n1995-2000 event x"),
        "line 4: only move, join, leave and merge take a time range"
    );
    assert_eq!(
        refused("lane a A\ntrack x X\n1990-x start x a"),
        "line 3: a range needs two finite times, such as 16-18"
    );
    assert_eq!(
        refused("lane a A\nlane b B\ntrack x X\n1990 start x a\n1980-1995 move x b"),
        "line 5: the range starts before x's previous event at 1990"
    );
}

#[test]
fn join_and_leave_read_and_remember_whom_they_walk_with() {
    let tl = parse("lane a A\nlane b B\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 join x y\n3 leave x b Own way")
            .expect("parses");
    assert!(
        tl.events
            .iter()
            .any(|e| e.action == Action::Join { track: 0, with: 1 })
    );
    let leave = tl
        .events
        .iter()
        .find(|e| matches!(e.action, Action::Leave { .. }))
        .expect("a leave");
    assert_eq!(
        leave.action,
        Action::Leave {
            track: 0,
            with: 1,
            lane: Some(1)
        }
    );
    assert_eq!(leave.label, "Own way");
}

#[test]
fn every_walk_error_names_its_line() {
    let three = "lane a A\ntrack x X\ntrack y Y\ntrack z Z\n1 start x a\n1 start y a\n1 start z a\n2 join x y\n";
    assert_eq!(
        refused("lane a A\ntrack x X\n1 start x a\n2 join x x"),
        "line 4: track x cannot walk with itself"
    );
    assert_eq!(
        refused(&format!("{three}3 join x z")),
        "line 9: x is already walking with y; leave first"
    );
    assert_eq!(
        refused(&format!("{three}3 join z x")),
        "line 9: x is walking with y; join y instead"
    );
    assert_eq!(
        refused(&format!("{three}3 join y z")),
        "line 9: y has someone walking with it; they must leave first"
    );
    assert_eq!(
        refused("lane a A\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 leave x"),
        "line 6: x is not walking with anyone"
    );
    assert_eq!(
        refused("lane a A\ntrack x X\n1 start x a\n2 join x w"),
        "line 4: track w is not declared"
    );
    assert_eq!(
        refused("lane a A\ntrack x X\ntrack y Y\n1 start x a\n2 join x y"),
        "line 5: track y has not started"
    );
    assert_eq!(
        refused(
            "lane a A\nlane b B\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 join x y\n3 move x b\n4 leave x"
        ),
        "line 9: x is not walking with anyone"
    );
    assert_eq!(
        refused(
            "lane a A\ntrack x X\ntrack y Y\n1 start x a\n1 start y a\n2 join x y\n3 end y\n4 leave x"
        ),
        "line 8: x is not walking with anyone"
    );
}

#[test]
fn threads_moves_are_at_most_forty_units_tall() {
    let tl = parse(MOVES_EXAMPLE).expect("parses");
    let scale = Scale::new(&tl, 36.0, 900.0);
    let heights = transition_heights(&tl, &scale);
    assert!(heights.iter().any(|h| *h > 0.0));
    assert!(
        heights.iter().all(|h| h.abs() <= THREAD_MAX_SHIFT + 1e-3),
        "{heights:?}"
    );
}

#[test]
fn a_range_curve_spans_exactly_its_times() {
    let tl = parse(TOGETHER_EXAMPLE).expect("parses");
    let lay = layout(&tl, 540.0, 960.0);
    let (lo, hi) = span(lay.scale.y(16.0), lay.scale.y(18.0));
    let ivo = track_index(&tl, "ivo");
    assert!(
        lay.bends[ivo]
            .iter()
            .any(|&(a, b)| (a - lo).abs() < 1e-3 && (b - hi).abs() < 1e-3),
        "{:?}",
        lay.bends[ivo]
    );
}

#[test]
fn a_walker_keeps_its_gap_through_every_move_of_its_partner() {
    let tl = parse(TOGETHER_EXAMPLE).expect("parses");
    let lay = layout(&tl, 540.0, 960.0);
    let (me, ana, kid, ivo) = (
        track_index(&tl, "me"),
        track_index(&tl, "ana"),
        track_index(&tl, "kid"),
        track_index(&tl, "ivo"),
    );
    let (me_line, ana_line) = (line_of(&lay, me), line_of(&lay, ana));
    let mut t = 23.0;
    while t <= 44.0 {
        let y = lay.scale.y(t);
        let (a, m) = (x_at(&ana_line, y), x_at(&me_line, y));
        let gap = (a.expect("ana is walking") - m.expect("me is there")).abs();
        assert!(gap <= 7.5, "at {t}: {gap} apart");
        t += 0.25;
    }
    let sign = lay.scale.sign();
    let ivo_line = line_of(&lay, ivo);
    assert!(
        ivo_line
            .windows(2)
            .all(|w| (w[1][1] - w[0][1]) * sign >= -1e-3)
    );
    let kid_line = line_of(&lay, kid);
    let y40 = lay.scale.y(40.0);
    let beside = x_at(&kid_line, y40).expect("kid") - x_at(&me_line, y40).expect("me");
    assert!(
        (beside - JOIN_GAP).abs() < 1e-3,
        "kid walks {beside} from me"
    );
    let back_home = mark_at(&lay, 50.0).at;
    let kid_end = *kid_line.last().expect("kid has a line");
    assert!(
        (kid_end[0] - back_home[0]).abs() < 1e-3,
        "kid ends at its own slot, not at {}",
        kid_end[0]
    );
}

#[test]
fn no_two_names_overprint_in_the_moves_example() {
    let (_, children) = threads_at(MOVES_EXAMPLE, None);
    let names = names_of(&children);
    assert!(names.len() >= 4, "{} names", names.len());
    for (i, a) in names.iter().enumerate() {
        for b in names.iter().skip(i + 1) {
            assert!(!overlaps(a, b), "{:?} and {:?} overprint", a.label, b.label);
        }
    }
}

#[test]
fn a_raised_name_has_a_leader_back_to_its_head() {
    let (_, children) = threads_at(MOVES_EXAMPLE, None);
    let mut raised = 0;
    for name in names_of(&children) {
        let [nx, ny] = centre(name);
        let Some(head) = heads(&children)
            .into_iter()
            .find(|h| (centre(h)[0] - nx).abs() < 1e-3)
        else {
            continue;
        };
        if (ny - centre(head)[1]).abs() > NAME_OFFSET + 1e-3 {
            raised += 1;
            assert!(
                children
                    .iter()
                    .any(|c| c.kind == "line" && (c.x - nx).abs() < 1e-3),
                "{:?} is raised without a leader",
                name.label
            );
        }
    }
    assert!(raised >= 1, "the example raises a name");
}

#[test]
fn walking_heads_share_one_name_over_their_midpoint() {
    let (_, children) = threads_at(TOGETHER_EXAMPLE, None);
    let shown: Vec<&str> = children.iter().filter_map(|c| c.label.as_deref()).collect();
    assert!(shown.contains(&"Me & Ana"), "{shown:?}");
    assert!(
        !shown.contains(&"Ana") && !shown.contains(&"Me"),
        "{shown:?}"
    );
    let name = names_of(&children)
        .into_iter()
        .find(|c| c.label.as_deref() == Some("Me & Ana"))
        .expect("the shared name");
    let [nx, _] = centre(name);
    let pair = heads(&children).into_iter().map(centre).find(|a| {
        heads(&children).iter().any(|b| {
            let [bx, _] = centre(b);
            ((bx - a[0]).abs() - JOIN_GAP).abs() < 1e-3 && ((bx + a[0]) / 2.0 - nx).abs() < 1e-3
        })
    });
    assert!(
        pair.is_some(),
        "the shared name sits between two heads {JOIN_GAP} apart"
    );
}

#[test]
fn during_a_replay_names_do_not_overprint_and_everything_stays_in_the_box() {
    for t in [
        5.0, 20.0, 23.0, 26.0, 30.0, 34.0, 41.0, 46.0, 51.0, 55.0, 60.0,
    ] {
        let (e, children) = threads_at(TOGETHER_EXAMPLE, Some(t));
        let names = names_of(&children);
        for (i, a) in names.iter().enumerate() {
            for b in names.iter().skip(i + 1) {
                assert!(
                    !overlaps(a, b),
                    "at {t}: {:?} and {:?} overprint",
                    a.label,
                    b.label
                );
            }
        }
        for child in children.iter().skip(1) {
            let (left, top) = (child.x - e.x, child.y - e.y);
            assert!(
                left >= -0.5
                    && top >= -0.5
                    && left + child.w <= e.w + 0.5
                    && top + child.h <= e.h + 0.5,
                "{} at {t} lies outside",
                child.id
            );
        }
    }
}
