use super::*;
use crate::scene::TimelineData;

/// Text is drawn only in a box at least one line tall (see \`render::text::place\`), so every text
/// child of a timeline must be, or it silently disappears.
#[test]
fn every_text_child_is_tall_enough_to_draw_a_line() {
    let threads = "timeline\nstyle threads\ntrack a A\ntrack b B\n0 start a\n30 start b\n62 end a\n80 event b Retires\n";
    for (text, w, h) in [
        (EXAMPLE, 760.0, 520.0),
        (threads, 540.0, 960.0),
        (MILESTONE_EXAMPLE, 700.0, 479.0),
    ] {
        for until in [None, Some(40.0)] {
            let mut e = Element::new("timeline", 0.0, 0.0);
            (e.x, e.y, e.w, e.h) = (0.0, 0.0, w, h);
            e.timeline = Some(TimelineData {
                text: text.into(),
                until,
            });
            for child in expand(&e, until).iter().filter(|c| c.kind == "text") {
                let size = child.style.font_size.unwrap_or(14.0);
                assert!(
                    child.h >= size * 1.3 - 1e-3,
                    "{:?} at size {size} is {} tall",
                    child.label,
                    child.h
                );
            }
        }
    }
}
