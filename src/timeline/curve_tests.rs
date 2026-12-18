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

/// Where a line leaves the lane at \`from_x\` (its last point there) and where it reaches \`to_x\`.
fn curve_ends(points: &[Point], from_x: f32, to_x: f32) -> (Point, Point) {
    let near = |p: &Point, x: f32| (p[0] - x).abs() < 1e-3;
    let from = *points
        .iter()
        .rev()
        .find(|p| near(p, from_x))
        .expect("leaves its lane");
    let to = *points
        .iter()
        .find(|p| near(p, to_x))
        .expect("reaches its lane");
    (from, to)
}

/// The height a curve takes for a gap, by the rule: 60% of the gap, within 24 and 120, and
/// never more than 90% of the gap.
fn expected_height(gap: f32) -> f32 {
    (0.6 * gap).clamp(24.0, 120.0).min(0.9 * gap)
}

/// The height of the one move in a two-lane timeline, whose first and last events are its
/// neighbours in time.
fn move_height(lay: &Layout) -> f32 {
    let old_x = mark_at(lay, lay.marks[0].t).at[0];
    let new_x = lay.marks.last().expect("a mark").at[0];
    let (from, to) = curve_ends(&line_of(lay, 0), old_x, new_x);
    (to[1] - from[1]).abs()
}

#[test]
fn a_move_arrives_in_its_lane_at_its_time_and_leaves_its_old_lane_a_height_in_the_past() {
    for (direction, sign) in [("", -1.0), ("direction down\n", 1.0)] {
        let text = format!(
            "{direction}lane a A\nlane b B\ntrack x X\n1990 start x a\n2000 move x b\n2025 event x"
        );
        let lay = layout(&parse(&text).expect("parses"), 760.0, 520.0);
        let y = lay.scale.y(2000.0);
        let old_x = mark_at(&lay, 1990.0).at[0];
        let new_x = mark_at(&lay, 2025.0).at[0];
        assert_eq!(
            mark_at(&lay, 2000.0).at,
            [new_x, y],
            "the dot is in the new lane"
        );
        let (from, to) = curve_ends(&line_of(&lay, 0), old_x, new_x);
        assert_eq!(to, [new_x, y]);
        let gap = (y - lay.scale.y(1990.0)).abs();
        let height = sign * (y - from[1]);
        assert!(
            (height - expected_height(gap)).abs() < 1e-3,
            "{height} for a gap of {gap}"
        );
        assert!((from[1] - (y - sign * height)).abs() < 1e-3, "{from:?}");
    }
}

#[test]
fn a_transition_is_never_taller_than_nine_tenths_of_its_gap_nor_than_120() {
    // The move from 2 to 100 is the only transition, and its gap is the distance from 1 to 2.
    let short = layout(
        &parse(
            "lane a A
lane b B
track x X
1 start x a
2 move x b
100 event x",
        )
        .expect("parses"),
        760.0,
        520.0,
    );
    let gap = (short.scale.y(1.0) - short.scale.y(2.0)).abs();
    let height = move_height(&short);
    assert!(
        (height - 0.9 * gap).abs() < 1e-3,
        "{height} for a gap of {gap}"
    );
    let long = layout(
        &parse(
            "lane a A
lane b B
track x X
0 start x a
50 move x b
100 event x",
        )
        .expect("parses"),
        760.0,
        520.0,
    );
    assert_eq!(move_height(&long), 120.0);
}

#[test]
fn a_split_leaves_the_parent_at_the_event_and_reaches_its_lane_a_height_in_the_future() {
    let text = "lane a A\nlane b B\ntrack x X\ntrack y Y\n1990 start x a\n2000 split x y b Breaks off\n2025 event y";
    let lay = layout(&parse(text).expect("parses"), 760.0, 520.0);
    let s = lay.scale.sign();
    let y = lay.scale.y(2000.0);
    let parent_x = mark_at(&lay, 1990.0).at[0];
    let new_x = mark_at(&lay, 2025.0).at[0];
    assert_eq!(mark_at(&lay, 2000.0).at, [parent_x, y]);
    let line = line_of(&lay, 1);
    assert_eq!(line[0], [parent_x, y]);
    let (_, to) = curve_ends(&line, parent_x, new_x);
    let gap = (lay.scale.y(2025.0) - y).abs();
    let height = (to[1] - y) * s;
    assert!(
        (height - expected_height(gap)).abs() < 1e-3,
        "{height} for a gap of {gap}"
    );
    assert!((to[1] - (y + s * height)).abs() < 1e-3, "{to:?}");
}

#[test]
fn a_split_then_a_move_stays_between_the_lane_centres_and_never_folds_back() {
    // Ivo splits off Ana in Work and then moves to Home, which is to the left of Work.
    for (direction, sign) in [("", -1.0), ("direction down\n", 1.0)] {
        let text = format!(
            "{direction}lane home Home\nlane school School\nlane work Work\ntrack ana X Ana\ntrack ivo Y Ivo\n1990 start ana home Born\n2008 move ana work First job\n2012 split ana ivo work Ivo joins\n2019 move ivo home Leaves\n2024 end ivo Retires\n2025 event ana Promotion"
        );
        let lay = layout(&parse(&text).expect("parses"), 760.0, 520.0);
        let home = mark_at(&lay, 1990.0).at[0];
        let work = mark_at(&lay, 2008.0).at[0];
        let line = line_of(&lay, 1);
        let tol = 1e-3;
        let (lo, hi) = (home.min(work) - tol, home.max(work) + tol);
        assert!(
            line.iter().all(|p| p[0] >= lo && p[0] <= hi),
            "a point is outside the span from {home} to {work}"
        );
        let step_x: Vec<f32> = line.windows(2).map(|w| w[1][0] - w[0][0]).collect();
        let towards_home = (home - work).signum();
        assert!(
            step_x.iter().all(|dx| dx * towards_home >= -tol),
            "the line reverses in x"
        );
        let step_y: Vec<f32> = line.windows(2).map(|w| w[1][1] - w[0][1]).collect();
        assert!(
            step_y.iter().all(|dy| dy * sign >= -tol),
            "the line folds back in time"
        );
    }
}

#[test]
fn a_merge_leaves_its_lane_a_height_in_the_past_and_arrives_at_the_target_at_the_event() {
    let text = "lane a A\nlane b B\ntrack x X\ntrack y Y\n1990 start x a\n1995 start y b\n2000 merge x y\n2025 event y";
    let lay = layout(&parse(text).expect("parses"), 760.0, 520.0);
    let y = lay.scale.y(2000.0);
    let x_a = mark_at(&lay, 1990.0).at[0];
    let target = mark_at(&lay, 1995.0).at[0];
    assert_eq!(mark_at(&lay, 2000.0).at, [target, y]);
    let (from, to) = curve_ends(&line_of(&lay, 0), x_a, target);
    assert_eq!(to, [target, y]);
    let gap = (y - lay.scale.y(1990.0)).abs();
    let height = lay.scale.sign() * (y - from[1]);
    assert!(
        (height - expected_height(gap)).abs() < 1e-3,
        "{height} for a gap of {gap}"
    );
}

#[test]
fn a_move_then_a_merge_on_one_track_never_goes_back_in_time() {
    for (direction, sign) in [("", -1.0), ("direction down\n", 1.0)] {
        // Mia moves at 2014 and merges into Ivo at 2016: two transitions two years apart.
        let text = format!(
            "{direction}lane a A\nlane b B\ntrack x X\ntrack y Y\n1990 start y b\n2001 start x a\n2014 move x b\n2016 merge x y\n2025 event y"
        );
        let lay = layout(&parse(&text).expect("parses"), 760.0, 520.0);
        let line = line_of(&lay, 0);
        for pair in line.windows(2) {
            assert!(
                (pair[1][1] - pair[0][1]) * sign >= -1e-3,
                "{:?} then {:?} goes back in time",
                pair[0],
                pair[1]
            );
        }
        // The line reaches the height the move arrives at, before the merge begins.
        let arrived = lay.scale.y(2014.0);
        assert!(
            line.iter().any(|p| (p[1] - arrived).abs() < 1e-3),
            "{arrived}"
        );
    }
}

#[test]
fn a_move_at_the_last_time_stays_inside_the_box() {
    let text = "lane a A\nlane b B\ntrack x X\n1990 start x a\n2000 move x b";
    let lay = layout(&parse(text).expect("parses"), 760.0, 520.0);
    for point in line_of(&lay, 0) {
        assert!(point[1] >= 0.0 && point[1] <= 520.0, "{point:?}");
    }
}

/// Every piece of text that is a label (not a number on the axis) is preceded by its background,
/// which is opaque and takes the fill of the lane band it sits in.
#[test]
fn every_label_has_an_opaque_background_just_behind_it_in_its_lane_band() {
    for until in [None, Some(2010.0)] {
        let children = expand(&source(EXAMPLE), until);
        assert!(children.iter().all(|c| c.style.opacity == 1.0));
        let mut labels = 0;
        for (i, child) in children.iter().enumerate() {
            let text = child.label.as_deref().unwrap_or("");
            if child.kind != "text"
                || text.parse::<f32>().is_ok()
                || child.style.text_color.is_some()
            {
                continue;
            }
            labels += 1;
            let backing = &children[i - 1];
            assert_eq!(backing.kind, "rect", "{text} has no background");
            assert_eq!(backing.style.corner_radius, 3.0);
            assert!(
                ["#8a93b214", "#8a93b20a", "auto"].contains(&backing.style.fill.as_str()),
                "{text} background is {}",
                backing.style.fill
            );
        }
        assert!(labels > 0);
    }
    let children = expand(&source(EXAMPLE), None);
    let born = children
        .iter()
        .position(|c| c.label.as_deref() == Some("Born"))
        .expect("Born");
    assert_eq!(
        children[born - 1].style.fill,
        "#8a93b214",
        "Born sits in the Home lane"
    );
    // A cut that hides a label hides its background with it.
    let cut = expand(&source(EXAMPLE), Some(2010.0));
    assert!(!cut.iter().any(|c| c.label.as_deref() == Some("Leaves")));
    assert_eq!(
        cut.iter()
            .filter(|c| c.label.as_deref() == Some("Born"))
            .count(),
        1
    );
}
