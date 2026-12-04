//! Paste of timeline source: one timeline element holding the text, so it stays editable.
use super::build::Canvas;
use crate::scene::{Element, Hand, TimelineData};
use crate::timeline::Look;

/// Size of a pasted timeline, in local units.
const WIDTH: f32 = 760.0;
const HEIGHT: f32 = 520.0;
/// Times beyond this many need more height, one row per extra time.
const ROOMY: usize = 30;
const ROW: f32 = 12.0;
/// A threads timeline is sized for a vertical, 9:16 video.
const THREADS_WIDTH: f32 = 540.0;
const THREADS_HEIGHT: f32 = 960.0;

/// One timeline element with the source as its text. Source that does not parse still becomes
/// the element, so its error shows in the box and the text can be fixed by editing it.
pub fn import(source: &str, hand: Hand) -> Result<Canvas, String> {
    let mut canvas = Canvas::new(hand);
    let mut times: Vec<f32> = crate::timeline::parse(source)
        .map(|tl| tl.events.iter().map(|e| e.t).collect())
        .unwrap_or_default();
    times.sort_by(f32::total_cmp);
    times.dedup();
    let threads = crate::timeline::parse(source).is_ok_and(|tl| tl.look == Look::Threads);
    let mut element = Element::new("timeline", 0.0, 0.0);
    element.x = 0.0;
    element.y = 0.0;
    if threads {
        element.w = THREADS_WIDTH;
        element.h = THREADS_HEIGHT;
    } else {
        element.w = WIDTH;
        element.h = HEIGHT + ROW * times.len().saturating_sub(ROOMY) as f32;
    }
    element.timeline = Some(TimelineData {
        text: source.to_owned(),
        until: None,
    });
    canvas.elements.push(element);
    Ok(canvas)
}

#[cfg(test)]
mod tests {
    use crate::import::{Format, Options, detect, import};

    #[test]
    fn a_timeline_first_line_is_detected_and_imports_as_one_element() {
        let source = crate::timeline::EXAMPLE;
        let candidates = detect(source, None);
        assert_eq!(candidates[0].format, Format::Timeline, "{candidates:?}");
        let imported = import(Format::Timeline, source, &Options::default()).expect("imports");
        assert_eq!(imported.elements.len(), 1);
        let e = &imported.elements[0];
        assert_eq!(e.kind, "timeline");
        assert_eq!((e.w, e.h), (760.0, 520.0));
        assert_eq!(e.timeline.as_ref().map(|t| t.text.as_str()), Some(source));
    }

    #[test]
    fn crowded_timelines_grow_by_a_row_per_extra_time() {
        let mut source = String::from("lane a A\ntrack x X\n1 start x a\n");
        for t in 2..=40 {
            source.push_str(&format!("{t} event x\n"));
        }
        let imported = import(Format::Timeline, &source, &Options::default()).expect("imports");
        assert_eq!(imported.elements[0].h, 520.0 + 12.0 * 10.0);
    }

    #[test]
    fn source_that_does_not_parse_still_becomes_the_element_to_fix() {
        let imported = import(
            Format::Timeline,
            "timeline\nlane a A\nnonsense",
            &Options::default(),
        )
        .expect("imports");
        let e = &imported.elements[0];
        assert!(
            e.timeline
                .as_ref()
                .is_some_and(|t| t.text.contains("nonsense"))
        );
    }
}
