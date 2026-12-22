//! The Presentation settings panel's inline motion preview: play the previewed slide's real
//! transition and slide intro inside the panel's live preview box, at the saved timings, without
//! leaving the editor or entering a presentation.
//!
//! It reuses the presentation's own machinery verbatim, so what plays here is what presenting
//! plays: a glide is the camera's 500 ms move from the previous slide's framing to this one's,
//! the intro is the same per-slide replay plan the presentation builds (same target length,
//! pace and pencil), and a cut lands at once. When the motion ends the panel falls back to the
//! finished-slide miniature, which is the picture the presentation settles on.
//!
//! The plan is built once, when the preview starts, from the slide's assigned content only, and
//! each frame asks it for that moment: bounded to one slide, never a full-canvas rerender. An
//! edit, a slide change or closing the panel cancels the preview; it is window state only,
//! never saved and never undoable, and it never shows speaker notes (the plan's source holds
//! no scene elements, and notes are never painted).
use super::present::{PresentTick, PresentationIntroPlan, slide_list, stage_transform};
use super::{AppState, Popover};
use crate::camera::{breathing, glide};
use crate::scene::{Document, SlideDirection, Transition};
use crate::scenes;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// How long the finished slide rests in the preview after a transition when the drawing has
/// slide intros off (or the slide is empty): long enough to read the landing, then it stops.
const HOLD: Duration = Duration::from_millis(600);
/// How often a running motion preview asks for the next frame.
const FRAME: Duration = Duration::from_millis(33);

/// One phase of a motion preview, with its 0 to 1 progress.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotionPhase {
    /// The camera gliding from the previous slide (a cut skips this phase).
    Glide(f32),
    /// The slide's intro drawing its elements on, at the saved intro length and pace.
    Intro(f32),
    /// The finished slide resting after a transition with no intro to play.
    Hold(f32),
}

impl MotionPhase {
    /// The phase's name for the panel's status line.
    pub fn label(self) -> &'static str {
        match self {
            MotionPhase::Glide(_) => "Glide",
            MotionPhase::Intro(_) => "Intro",
            MotionPhase::Hold(_) => "Hold",
        }
    }
}

/// Which phase a motion preview is in at elapsed, and its progress: the glide first (when the
/// slide glides from a previous one), then the intro for its real duration, or a short hold of
/// the finished slide when there is no intro. None once the whole preview is over.
pub fn motion_phase(
    elapsed: Duration,
    glide: Duration,
    intro: Option<Duration>,
) -> Option<MotionPhase> {
    if elapsed < glide {
        return Some(MotionPhase::Glide(progress(elapsed, glide)));
    }
    let rest = elapsed - glide;
    match intro {
        Some(duration) if rest < duration => Some(MotionPhase::Intro(progress(rest, duration))),
        Some(_) => None,
        None if rest < HOLD => Some(MotionPhase::Hold(progress(rest, HOLD))),
        None => None,
    }
}

/// The whole motion preview's length: its glide plus its intro (or the settling hold).
pub fn motion_total(glide: Duration, intro: Option<Duration>) -> Duration {
    glide + intro.unwrap_or(HOLD)
}

fn progress(elapsed: Duration, span: Duration) -> f32 {
    if span.is_zero() {
        return 1.0;
    }
    (elapsed.as_secs_f32() / span.as_secs_f32()).clamp(0.0, 1.0)
}

/// The motion preview running in the panel, if any. Everything it needs is decided when it
/// starts, so a frame is only a lookup and (during the intro) one plan moment.
pub struct PresentationMotion {
    /// The previewed slide, as presentation order counts it.
    pub slide: usize,
    /// The slide's scene id, so a reorder or a deletion is noticed instead of playing the
    /// wrong slide.
    pub scene_id: String,
    /// When the preview started.
    pub started: Instant,
    /// The store revision the preview was built from; any later edit cancels it.
    pub revision: u64,
    /// The previous slide's rectangle when this slide glides in from it, and the glide length.
    pub glide_from: Option<[f32; 4]>,
    pub glide: Duration,
    /// The slide's intro plan, built once, when slide intros are on and the slide has content.
    pub intro: Option<PresentationIntroPlan>,
    /// The ids the glide shows (both slides' content) and the ids the finished slide shows.
    pub from_only: Option<HashSet<String>>,
    pub to_only: HashSet<String>,
    /// This slide's rectangle, for the framing.
    pub rect: [f32; 4],
    /// Transition kind and direction for the preview.
    pub transition: Transition,
    pub direction: SlideDirection,
}

impl PresentationMotion {
    /// The intro's real duration, when it has one.
    fn intro_duration(&self) -> Option<Duration> {
        self.intro.as_ref().map(|plan| plan.duration)
    }

    /// The phase at now, or None when the preview is over.
    fn phase_at(&self, now: Instant) -> Option<MotionPhase> {
        motion_phase(
            now.saturating_duration_since(self.started),
            self.glide,
            self.intro_duration(),
        )
    }
}

/// Stage-layer overlay data for a `Slide` or `Fade` inline motion preview frame.
pub struct MotionStage {
    pub from_rect: [f32; 4],
    pub from_only: HashSet<String>,
    /// Offset in fractions of preview box width/height (`-1..=1`).
    pub from_offset_frac: [f32; 2],
    pub to_offset_frac: [f32; 2],
    pub from_opacity: f32,
    pub to_opacity: f32,
}

/// One frame of the motion preview: the document to draw (the intro's moment document during
/// the intro, None to draw the live document through the filter), the element filter, the
/// already-expanded world rectangle to frame exactly in the box, and where the preview is.
pub struct MotionFrame {
    pub document: Option<Document>,
    pub only: Option<HashSet<String>>,
    pub rect: [f32; 4],
    pub phase: MotionPhase,
    /// Optional dual-layer stage state during a `Slide` or `Fade` transition.
    pub stage: Option<MotionStage>,
    /// The transition style being previewed (used for the status line).
    pub transition: Transition,
    /// The whole preview's length, for the status line.
    pub total: Duration,
}

impl AppState {
    /// Starts the inline motion preview of the slide the Presentation settings panel is
    /// previewing: its transition (glide from the previous slide, or cut) and then its intro at
    /// the saved timings. Restarting it mid-play starts it again. With no slides it does
    /// nothing. Window state only.
    pub fn start_presentation_motion_preview(&mut self) {
        self.start_presentation_motion_preview_at(Instant::now());
    }

    /// Starts a motion preview at a given time.
    pub fn start_presentation_motion_preview_at(&mut self, now: Instant) {
        if self.presenting() {
            return;
        }
        let doc = &self.store.document;
        let found = scenes::scenes(doc);
        if found.is_empty() {
            return;
        }
        let index = self
            .presentation_preview
            .as_ref()
            .and_then(|id| found.iter().position(|sc| &sc.id == id))
            .unwrap_or(0);
        let slides = slide_list(doc);
        let Some(slide) = slides.get(index) else {
            return;
        };
        let settings = doc.meta.slides.clone().unwrap_or_default();
        let intro = if settings.intro {
            Self::build_slide_intro_plan(
                doc,
                index,
                &settings,
                self.mine_hand.as_ref(),
                self.dark.get(),
            )
        } else {
            None
        };
        let assigned = scenes::assign(doc, &found);
        let owned = |i: usize| -> HashSet<String> {
            doc.elements
                .iter()
                .zip(&assigned)
                .filter(|(_, owner)| **owner == Some(i))
                .map(|(e, _)| e.id.clone())
                .collect()
        };
        let animates = slide.transition != Transition::Cut && index > 0;
        let is_stage = slide.transition.is_deck_stage();
        let move_duration = if animates {
            Duration::from_secs_f32(slide.transition.duration_secs(settings.transition_duration))
        } else {
            Duration::ZERO
        };
        // Mid-glide the presentation shows the previous slide's finished content while intros
        // are on (the destination is still blank, ready for its intro); with intros off it
        // shows the drawing the camera is crossing, here the two slides' content.
        let has_intro = intro.is_some();
        let scene_id = found.get(index).map(|sc| sc.id.clone()).unwrap_or_default();
        self.presentation_motion = Some(PresentationMotion {
            slide: index,
            scene_id,
            started: now,
            revision: self.store.revision,
            glide_from: animates.then(|| slides[index - 1].rect),
            glide: move_duration,
            intro,
            from_only: animates.then(|| {
                if has_intro || is_stage {
                    owned(index - 1)
                } else {
                    let mut both = owned(index - 1);
                    both.extend(owned(index));
                    both
                }
            }),
            to_only: owned(index),
            rect: slide.rect,
            transition: slide.transition,
            direction: settings.transition_direction,
        });
    }

    /// Cancels the motion preview, if one is running. The panel falls back to the finished
    /// slide's miniature at once.
    pub fn cancel_presentation_motion(&mut self) {
        self.presentation_motion = None;
    }

    /// The running motion preview, if it is still this slide at this revision.
    pub fn presentation_motion(&self) -> Option<&PresentationMotion> {
        let motion = self.presentation_motion.as_ref()?;
        let found = scenes::scenes(&self.store.document);
        let scene = found.get(motion.slide)?;
        if scene.id == motion.scene_id && motion.revision == self.store.revision {
            Some(motion)
        } else {
            None
        }
    }

    /// The frame the motion preview shows at now: its phase, the document and framing for it.
    /// None when no preview is running (or it has ended or been invalidated).
    pub fn presentation_motion_frame_at(&self, now: Instant) -> Option<MotionFrame> {
        let motion = self.presentation_motion()?;
        let phase = motion.phase_at(now)?;
        let total = motion_total(motion.glide, motion.intro_duration());
        match phase {
            MotionPhase::Glide(t) => {
                if motion.transition.is_deck_stage() {
                    let (from_off, to_off, from_op, to_op) =
                        stage_transform(motion.transition, motion.direction, [1.0, 1.0], t);
                    Some(MotionFrame {
                        document: None,
                        only: Some(motion.to_only.clone()),
                        rect: breathing(motion.rect),
                        phase,
                        stage: Some(MotionStage {
                            from_rect: breathing(motion.glide_from?),
                            from_only: motion.from_only.clone().unwrap_or_default(),
                            from_offset_frac: from_off,
                            to_offset_frac: to_off,
                            from_opacity: from_op,
                            to_opacity: to_op,
                        }),
                        transition: motion.transition,
                        total,
                    })
                } else {
                    let from = breathing(motion.glide_from?);
                    let to = breathing(motion.rect);
                    Some(MotionFrame {
                        document: None,
                        only: motion.from_only.clone(),
                        rect: glide(from, to, t.clamp(0.0, 1.0)),
                        phase,
                        stage: None,
                        transition: motion.transition,
                        total,
                    })
                }
            }
            MotionPhase::Intro(_) => {
                let plan = motion.intro.as_ref()?;
                let since = motion.glide;
                let seconds = now
                    .saturating_duration_since(motion.started + since)
                    .as_secs_f32();
                Some(MotionFrame {
                    document: Some(plan.plan.moment(&plan.source, seconds, plan.show_tip)),
                    only: None,
                    rect: breathing(motion.rect),
                    phase,
                    stage: None,
                    transition: motion.transition,
                    total,
                })
            }
            MotionPhase::Hold(_) => Some(MotionFrame {
                document: None,
                only: Some(motion.to_only.clone()),
                rect: breathing(motion.rect),
                phase,
                stage: None,
                transition: motion.transition,
                total,
            }),
        }
    }

    /// One tick of the motion preview's clock, called once a frame from poll: while a preview
    /// runs it asks for the next frame at FRAME and the view repaints; when it ends (or an edit,
    /// a slide change or closing the panel invalidates it) it clears itself and repaints once
    /// back to the finished miniature. An idle panel costs no frames.
    pub(super) fn tick_presentation_motion(&mut self, now: Instant) -> PresentTick {
        let mut out = PresentTick {
            changed: false,
            wake: None,
        };
        if self.presentation_motion.is_none() {
            return out;
        }
        let stale = self.popover != Some(Popover::PresentationSettings)
            || self.presentation_motion().is_none()
            || self
                .presentation_motion
                .as_ref()
                .is_some_and(|m| m.phase_at(now).is_none());
        if stale {
            self.cancel_presentation_motion();
            out.changed = true;
            return out;
        }
        out.wake = Some(FRAME);
        out.changed = true;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, SceneSettings, SlideSettings};

    fn secs(v: f32) -> Duration {
        Duration::from_secs_f32(v)
    }

    #[test]
    fn the_timeline_glides_then_intros_then_ends() {
        let glide = secs(0.5);
        let intro = Some(secs(2.0));
        assert_eq!(
            motion_phase(Duration::ZERO, glide, intro),
            Some(MotionPhase::Glide(0.0))
        );
        assert_eq!(
            motion_phase(secs(0.25), glide, intro),
            Some(MotionPhase::Glide(0.5))
        );
        // The intro starts exactly when the glide lands, at its real duration.
        assert_eq!(
            motion_phase(secs(0.5), glide, intro),
            Some(MotionPhase::Intro(0.0))
        );
        assert_eq!(
            motion_phase(secs(1.5), glide, intro),
            Some(MotionPhase::Intro(0.5))
        );
        assert_eq!(motion_phase(secs(2.5), glide, intro), None);
        assert_eq!(motion_total(glide, intro), secs(2.5));
    }

    #[test]
    fn a_cut_with_no_intro_is_a_short_hold_of_the_finished_slide() {
        assert_eq!(
            motion_phase(Duration::ZERO, Duration::ZERO, None),
            Some(MotionPhase::Hold(0.0))
        );
        assert_eq!(
            motion_phase(secs(0.3), Duration::ZERO, None),
            Some(MotionPhase::Hold(0.5))
        );
        assert_eq!(motion_phase(secs(0.6), Duration::ZERO, None), None);
        assert_eq!(
            motion_total(Duration::ZERO, None),
            Duration::from_millis(600)
        );
        // A glide with intros off glides, then holds: no intro phase appears.
        assert_eq!(
            motion_phase(secs(0.8), secs(0.5), None),
            Some(MotionPhase::Hold(0.5))
        );
    }

    /// A two-slide deck with intros on: slide 2 glides in from slide 1.
    fn motion_deck() -> AppState {
        let mut s = AppState::new();
        for (id, order, x) in [("s1", 1, 0.0), ("s2", 2, 400.0)] {
            let mut e = Element::new("scene", x, 0.0);
            e.id = id.into();
            e.w = 300.0;
            e.h = 200.0;
            // Element::new takes a centre; these decks speak in top-left corners.
            e.x = x;
            e.y = 0.0;
            e.label = Some(format!("Slide {order}"));
            e.scene = Some(SceneSettings {
                order,
                ..Default::default()
            });
            s.store.document.elements.push(e);
        }
        for (id, x) in [("a", 10.0), ("b", 410.0)] {
            let mut e = Element::new("rect", x, 10.0);
            e.id = id.into();
            e.w = 100.0;
            e.h = 50.0;
            e.x = x;
            e.y = 10.0;
            e.label = Some(id.into());
            s.store.document.elements.push(e);
        }
        let mut ink = Element::new("freehand", 420.0, 100.0);
        ink.id = "stroke".into();
        ink.w = 80.0;
        ink.h = 20.0;
        ink.x = 420.0;
        ink.y = 100.0;
        ink.d = Some("M0 10 C20 -5 40 25 80 10".into());
        ink.brush = Some(crate::scene::Brush::Ink);
        s.store.document.elements.push(ink);
        s.store.document.meta.slides = Some(SlideSettings {
            intro: true,
            intro_duration: 1.0,
            intro_speed: 1.0,
            intro_pencil: false,
            ..Default::default()
        });
        s.presentation_preview = Some("s2".into());
        s
    }

    #[test]
    fn starting_the_preview_plans_the_glide_and_the_intro_of_the_previewed_slide() {
        let mut s = motion_deck();
        let now = Instant::now();
        s.start_presentation_motion_preview_at(now);
        let motion = s.presentation_motion().expect("preview running");
        assert_eq!(motion.slide, 1);
        assert_eq!(motion.scene_id, "s2");
        assert_eq!(motion.glide, super::super::present::MOVE);
        assert_eq!(motion.glide_from, Some([0.0, 0.0, 300.0, 200.0]));
        let intro = motion.intro.as_ref().expect("intro plan built");
        assert!(
            intro.duration > Duration::ZERO,
            "the intro has its real duration"
        );
        // The glide shows both slides' content, the landing only slide 2's.
        assert!(motion.from_only.as_ref().unwrap().contains("a"));
        assert!(motion.to_only.contains("b") && motion.to_only.contains("stroke"));
        assert!(!motion.to_only.contains("a"));
        // Frames: glide at the start, intro just after the glide lands, done at the total.
        let glide_frame = s.presentation_motion_frame_at(now).unwrap();
        assert!(matches!(glide_frame.phase, MotionPhase::Glide(_)));
        assert!(glide_frame.document.is_none());
        let mid = now + motion.glide + intro.duration / 2;
        let intro_frame = s.presentation_motion_frame_at(mid).unwrap();
        assert!(matches!(intro_frame.phase, MotionPhase::Intro(_)));
        let frame_doc = intro_frame
            .document
            .expect("the intro draws a moment document");
        // Mid-intro pieces carry generated ids tagged with the element they are drawn from, so
        // an element's origin is its id or, for a tagged piece, its source's id.
        let origins: Vec<&str> = frame_doc
            .elements
            .iter()
            .map(|e| match e.source.as_ref() {
                Some(source) if source.format == "crtalo-replay" => source.text.as_str(),
                _ => e.id.as_str(),
            })
            .collect();
        assert!(
            origins.contains(&"b") || origins.contains(&"stroke"),
            "slide 2 content is in the intro frame: {origins:?}"
        );
        assert!(
            !origins.contains(&"a"),
            "slide 1 content is not: {origins:?}"
        );
        let total = motion_total(motion.glide, Some(intro.duration));
        assert!(s.presentation_motion_frame_at(now + total).is_none());
    }

    #[test]
    fn an_edit_or_leaving_the_panel_cancels_the_preview() {
        let mut s = motion_deck();
        s.popover = Some(Popover::PresentationSettings);
        let now = Instant::now();
        s.start_presentation_motion_preview_at(now);
        assert!(s.presentation_motion().is_some());
        // A committed edit invalidates the built plan; the tick clears it once.
        let mut next = s.store.document.clone();
        next.elements[0].x += 1.0;
        assert!(s.store.commit(next).unwrap());
        assert!(s.presentation_motion().is_none());
        let tick = s.tick_presentation_motion(now);
        assert!(tick.changed && s.presentation_motion.is_none());

        // Restarting then closing the panel cancels at the next tick.
        s.start_presentation_motion_preview_at(now);
        assert!(s.presentation_motion.is_some());
        s.popover = None;
        let tick = s.tick_presentation_motion(now);
        assert!(tick.changed && s.presentation_motion.is_none());

        // And a tick past the total ends it by itself, then asks for no more frames.
        s.popover = Some(Popover::PresentationSettings);
        s.start_presentation_motion_preview_at(now);
        let total = {
            let m = s.presentation_motion.as_ref().unwrap();
            motion_total(m.glide, m.intro_duration())
        };
        let tick = s.tick_presentation_motion(now + total);
        assert!(tick.changed && s.presentation_motion.is_none());
        let tick = s.tick_presentation_motion(now + total);
        assert!(!tick.changed && tick.wake.is_none());
    }

    #[test]
    fn a_first_slide_cut_preview_has_no_glide_and_no_previous_content() {
        let mut s = motion_deck();
        s.presentation_preview = Some("s1".into());
        s.store.document.meta.slides = Some(SlideSettings {
            intro: false,
            ..Default::default()
        });
        let now = Instant::now();
        s.start_presentation_motion_preview_at(now);
        let motion = s.presentation_motion().expect("preview running");
        assert_eq!(motion.glide, Duration::ZERO);
        assert!(motion.glide_from.is_none() && motion.from_only.is_none());
        assert!(motion.intro.is_none());
        let frame = s.presentation_motion_frame_at(now).unwrap();
        assert!(matches!(frame.phase, MotionPhase::Hold(0.0)));
        assert_eq!(frame.only.as_ref().unwrap(), &motion.to_only);
    }
}
