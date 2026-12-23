//! Presentation settings: the dedicated home for everything a presentation does, reached from
//! File, from the Scenes panel's Settings button, and from a scene's Speaker notes button.
//! Every control here writes the drawing's saved slide settings (one undo step each, through the
//! same AppState methods the presenter HUD and the Scenes panel use), so the live preview below
//! is simply the current state re-read, drawn by the real renderer at miniature size (see
//! scene_preview.rs) with an inline replay of the slide's transition and intro. Speaker notes
//! are private authoring data: they are edited here, saved on the scene, never painted or
//! exported, and shown during a presentation only when the presenter deliberately turns them
//! on (saved default, or N / the HUD button), and then on the presenting screen, where the
//! audience there can see them too.
use super::scene_preview::{SlidePicture, fit_rect, framed_picture, scene_preview};
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::presentation_motion::MotionFrame;
use crate::scene::{ClickHighlight, PresentControls, SlideDirection, SlideSettings, Transition};
use crate::scenes;
use crate::themes::Chrome;
use rune::{Color, El, Key, col, el, row, text};
use std::time::Instant;

fn heading(p: &Palette, label: &str) -> El {
    small(p, label).key(format!(
        "presentation-section-{}",
        label.to_lowercase().replace(' ', "-")
    ))
}

fn toggle(p: &Palette, key: &'static str, label: &str, help: &'static str, on: bool) -> El {
    button(
        p,
        if on {
            format!("\u{2713} {label}")
        } else {
            label.to_owned()
        },
        on,
    )
    .key(key)
    .label(label)
    .help(help)
}

/// The slide the live preview shows: the remembered preview scene, else the first scene.
fn preview_index(s: &AppState) -> Option<usize> {
    let found = scenes::scenes(&s.store.document);
    if found.is_empty() {
        return None;
    }
    let wanted = s
        .presentation_preview
        .as_ref()
        .and_then(|id| found.iter().position(|sc| &sc.id == id));
    Some(wanted.unwrap_or(0))
}

fn summary_line(
    _s: &AppState,
    settings: &SlideSettings,
    show_for: f32,
    transition: Transition,
    hold: f32,
    speed: Option<f32>,
) -> String {
    let intro = if settings.intro {
        format!(
            "Intro {:.1}s at {:.1}\u{d7}",
            settings.intro_duration, settings.intro_speed
        )
    } else {
        "No intro".to_owned()
    };
    format!(
        "{} \u{b7} {}s per slide \u{b7} hold {:.1}s \u{b7} speed {} \u{b7} {intro}",
        transition.label(),
        show_for,
        hold,
        speed
            .map(|v| format!("{v}\u{d7}"))
            .unwrap_or_else(|| "1\u{d7}".into()),
    )
}

/// The live preview's picture: the motion preview's frame while one runs for this slide,
/// else the slide's finished miniature, rendered by the real canvas renderer either way.
#[allow(clippy::too_many_arguments)]
fn preview_picture(
    s: &AppState,
    scene_id: &str,
    pic: Option<&SlidePicture>,
    motion: Option<&MotionFrame>,
    w: f32,
    h: f32,
    p: &Palette,
    canvas: Option<Chrome>,
) -> El {
    if let Some(frame) = motion {
        if let Some(stage) = frame.stage.as_ref() {
            let from_vp = fit_rect(stage.from_rect, [w, h]);
            let to_vp = fit_rect(frame.rect, [w, h]);
            let from_el = framed_picture(
                &s.store.document,
                s,
                &from_vp,
                w,
                h,
                p,
                canvas,
                Some(&stage.from_only),
                &format!("scene-thumb-from-{scene_id}"),
            )
            .absolute(stage.from_offset_frac[0] * w, stage.from_offset_frac[1] * h)
            .opacity(stage.from_opacity);
            let to_el = framed_picture(
                &s.store.document,
                s,
                &to_vp,
                w,
                h,
                p,
                canvas,
                frame.only.as_ref(),
                &format!("scene-thumb-to-{scene_id}"),
            )
            .absolute(stage.to_offset_frac[0] * w, stage.to_offset_frac[1] * h)
            .opacity(stage.to_opacity);
            return el()
                .key(format!("scene-thumb-{scene_id}"))
                .size(w, h)
                .radius(4.0)
                .clip_soft(0.0)
                .fill(Color::BLACK.alpha(if p.dark { 0.55 } else { 0.42 }))
                .border(1.0, p.border)
                .child(from_el)
                .child(to_el);
        }
        let viewport = fit_rect(frame.rect, [w, h]);
        let doc = frame.document.as_ref().unwrap_or(&s.store.document);
        return framed_picture(
            doc,
            s,
            &viewport,
            w,
            h,
            p,
            canvas,
            frame.only.as_ref(),
            &format!("scene-thumb-{scene_id}"),
        );
    }
    match pic {
        Some(pic) => scene_preview(s, scene_id, pic, w, h, p, canvas),
        None => el().key(format!("scene-thumb-{scene_id}")).w(w).h(h),
    }
}

pub(super) fn popover(s: &AppState, p: &Palette, w: f32, h: f32, canvas: Option<Chrome>) -> El {
    let slides = s.store.document.meta.slides.clone().unwrap_or_default();
    let narration = s.narration_settings();
    let found = scenes::scenes(&s.store.document);
    let default_time = scenes::slide_default(&s.store.document);
    let shown_time = scenes::slide_seconds(None, None, default_time);
    let preview = preview_index(s).and_then(|i| found.get(i));
    // One assignment pass for every miniature in the panel, so rebuilding a thumbnail after an
    // edit never re-walks the document per row.
    let pics = SlidePicture::all(&s.store.document, &found);
    // The motion preview's current frame for the previewed slide, computed once for the picture
    // and its status line; None (the finished miniature) when no preview is running.
    let motion_frame = s.presentation_motion_frame_at(Instant::now()).filter(|_| {
        s.presentation_motion()
            .is_some_and(|m| preview.is_some_and(|sc| m.scene_id == sc.id))
    });

    // Live preview: reads the very state the controls below change, so every press repaints it.
    let mut preview_card = col().key("presentation-live-preview").gap(6.0).w_full();
    if let Some((i, scene)) = preview_index(s).zip(preview) {
        let name = scene
            .label
            .clone()
            .unwrap_or_else(|| format!("Scene {}", i + 1));
        let notes = scene
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        preview_card = preview_card.child(
            row()
                .gap(10.0)
                .items_center()
                .w_full()
                .child(preview_picture(s, &scene.id, pics.get(i), motion_frame.as_ref(), 240.0, 150.0, p, canvas))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(format!("Slide {} \u{b7} {name}", i + 1))
                                .font(p.font_title())
                                .color(p.ink)
                                .truncate(),
                        )
                        .child(super::muted_wrap(
                            p,
                            summary_line(
                                s,
                                &slides,
                                scene.effective_show_for(None, default_time),
                                scene.transition,
                                scene.hold.unwrap_or(scenes::DEFAULT_HOLD),
                                scene.speed,
                            ),
                        ))
                        .child(super::muted_wrap(
                            p,
                            match notes {
                                Some(_) => "Speaker notes saved (never exported)",
                                None => "No speaker notes",
                            },
                        ))
                        .child(super::muted_wrap(
                            p,
                            if slides.show_notes {
                                "Notes will show on this screen while presenting — the audience there can see them too"
                            } else {
                                "Notes hidden while presenting (N shows them on this screen)"
                            },
                        )),
                ),
        );
    } else {
        preview_card = preview_card.child(super::muted_wrap(
            p,
            "No scenes yet. Use the Scene tool or Suggest scenes in the Scenes panel; Present then shows the whole drawing as one slide.",
        ));
    }
    let preview_buttons = row()
        .gap(6.0)
        .items_center()
        .w_full()
        .child(
            button(p, "Preview slide", false)
                .key("presentation-preview-play")
                .label("Present from the previewed slide")
                .help("Present from the previewed slide")
                .opacity(if preview.is_none() { 0.4 } else { 1.0 })
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    if let Some(i) = preview_index(s) {
                        s.start_presenting_at(i, tx);
                    }
                }),
        )
        .child(
            button(p, "Replay motion", false)
                .key("presentation-motion-play")
                .label("Play this slide's transition and intro here")
                .help("Play this slide's transition and intro here, at the saved timings")
                .opacity(if preview.is_none() { 0.4 } else { 1.0 })
                .on_press(|s: &mut AppState| s.start_presentation_motion_preview()),
        )
        .child(
            button(p, "Present (F5)", true)
                .key("presentation-present")
                .label("Present from the first slide")
                .help("Present from the first slide (F5)")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.start_presenting(tx)),
        );
    preview_card = preview_card.child(preview_buttons);
    if let Some(frame) = motion_frame.as_ref() {
        let phase_label = match frame.phase {
            crate::app::presentation_motion::MotionPhase::Glide(_) => frame.transition.label(),
            other => other.label(),
        };
        preview_card = preview_card.child(
            small(
                p,
                format!(
                    "Motion preview · {} · {:.1}s total",
                    phase_label,
                    frame.total.as_secs_f32()
                ),
            )
            .key("presentation-motion-status"),
        );
    }

    // Timing.
    let controls_row = row()
        .gap(4.0)
        .items_center()
        .child(small(
            p,
            format!("Presenter bar: {}", slides.controls.label()),
        ))
        .child(el().grow(1.0))
        .child(
            button(p, "Full", slides.controls == PresentControls::Full)
                .key("presentation-controls-full")
                .label("Full presenter bar")
                .on_press(|s: &mut AppState| s.set_present_controls(PresentControls::Full)),
        )
        .child(
            button(p, "Pages", slides.controls == PresentControls::Pages)
                .key("presentation-controls-pages")
                .label("Slide navigation only")
                .on_press(|s: &mut AppState| s.set_present_controls(PresentControls::Pages)),
        )
        .child(
            button(p, "Hidden", slides.controls == PresentControls::None)
                .key("presentation-controls-none")
                .label("No presenter bar")
                .on_press(|s: &mut AppState| s.set_present_controls(PresentControls::None)),
        );
    let click_highlight_row = row()
        .gap(4.0)
        .items_center()
        .child(small(p, "Click on element"))
        .child(el().grow(1.0))
        .child(
            button(p, "Pulse", slides.click_highlight == ClickHighlight::Pulse)
                .key("presentation-click-pulse")
                .label("Pulse clicked element")
                .help("Clicking a content element pulses it without advancing the slide")
                .on_press(|s: &mut AppState| s.set_click_highlight(ClickHighlight::Pulse)),
        )
        .child(
            button(p, "Glow", slides.click_highlight == ClickHighlight::Glow)
                .key("presentation-click-glow")
                .label("Glow clicked element")
                .help("Clicking a content element highlights it with a single breathing glow")
                .on_press(|s: &mut AppState| s.set_click_highlight(ClickHighlight::Glow)),
        )
        .child(
            button(p, "Pin glow", slides.click_highlight == ClickHighlight::PinGlow)
                .key("presentation-click-pin-glow")
                .label("Pin glow on clicked elements")
                .help("Clicking content elements toggles persistent glows on multiple items")
                .on_press(|s: &mut AppState| s.set_click_highlight(ClickHighlight::PinGlow)),
        )
        .child(
            button(p, "Off", slides.click_highlight == ClickHighlight::Off)
                .key("presentation-click-off")
                .label("Advance on any click")
                .help("Clicking any element advances the slide (Shift+click still pulses)")
                .on_press(|s: &mut AppState| s.set_click_highlight(ClickHighlight::Off)),
        );
    let timing =
        col()
            .gap(6.0)
            .w_full()
            .child(heading(p, "TIMING"))
            .child(
                row()
                    .gap(4.0)
                    .items_center()
                    .child(small(p, "Slide time"))
                    .child(el().grow(1.0))
                    .child(
                        button(p, "\u{2212}", false)
                            .key("presentation-slide-time-less")
                            .label("Shorter slide time")
                            .on_press(|s: &mut AppState| s.step_slide_show_for(-1)),
                    )
                    .child(col().w(52.0).center().child(
                        small(p, format!("{shown_time:.1} s")).key("presentation-slide-time"),
                    ))
                    .child(
                        button(p, "+", false)
                            .key("presentation-slide-time-more")
                            .label("Longer slide time")
                            .on_press(|s: &mut AppState| s.step_slide_show_for(1)),
                    )
                    .child(
                        button(p, "Auto", default_time.is_none())
                            .key("presentation-slide-time-reset")
                            .label("Use the default slide time")
                            .help("Five seconds unless changed")
                            .on_press(|s: &mut AppState| s.reset_slide_show_for()),
                    ),
            )
            .child(
                row()
                    .gap(4.0)
                    .items_center()
                    .child(
                        toggle(
                            p,
                            "presentation-auto-advance",
                            "Auto-advance",
                            "Presentation moves on by itself after each slide's time",
                            slides.auto_advance,
                        )
                        .on_press(|s: &mut AppState| s.toggle_auto_advance()),
                    )
                    .child(
                        toggle(
                            p,
                            "presentation-loop",
                            "Loop",
                            "After the last slide, start again from the first",
                            slides.looping,
                        )
                        .on_press(|s: &mut AppState| s.toggle_loop()),
                    ),
            )
            .child(controls_row)
            .child(click_highlight_row);

    // Intro and transitions.
    let mut intro_section = col()
        .gap(6.0)
        .w_full()
        .child(heading(p, "INTRO AND TRANSITIONS"))
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(
                    toggle(
                        p,
                        "presentation-intro",
                        "Slide intro",
                        "Draw each slide's assigned elements when it is shown",
                        slides.intro,
                    )
                    .on_press(|s: &mut AppState| s.toggle_slide_intro()),
                )
                .child(
                    toggle(
                        p,
                        "presentation-intro-pencil",
                        if slides.intro_pencil {
                            "Intro pencil visible"
                        } else {
                            "Intro pencil hidden"
                        },
                        "Show the animated pencil during slide intros",
                        slides.intro_pencil,
                    )
                    .on_press(|s: &mut AppState| s.toggle_slide_intro_pencil()),
                ),
        )
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(
                    button(
                        p,
                        format!("Intro length: {:.1}s", slides.intro_duration),
                        false,
                    )
                    .key("presentation-intro-duration")
                    .label("Cycle intro length")
                    .help("Cycle intro target length: 1.5s, 3s, 6s")
                    .on_press(|s: &mut AppState| s.cycle_slide_intro_duration()),
                )
                .child(
                    button(
                        p,
                        format!("Intro speed: {:.1}\u{d7}", slides.intro_speed),
                        false,
                    )
                    .key("presentation-intro-speed")
                    .label("Cycle intro speed")
                    .help("Cycle intro pace: 0.5\u{d7}, 1\u{d7}, 2\u{d7}")
                    .on_press(|s: &mut AppState| s.cycle_slide_intro_speed()),
                ),
        );
    let deck_transition = slides.transition.or_else(|| preview.map(|sc| sc.transition));
    let mut deck_row = row()
        .gap(4.0)
        .items_center()
        .child(small(p, "Deck transition"))
        .child(el().grow(1.0));
    for kind in Transition::ALL {
        let active = deck_transition == Some(kind);
        deck_row = deck_row.child(
            button(p, kind.label(), active)
                .key(format!("presentation-transition-{}", kind.as_str()))
                .label(format!("Use {} transition for all slides", kind.label()))
                .help(match kind {
                    Transition::Slide => {
                        "Slide push driven by slide order, irrespective of canvas position"
                    }
                    Transition::Fade => {
                        "Cross-dissolve between fitted slides, irrespective of canvas position"
                    }
                    Transition::Glide => "Smooth 2D camera glide across the canvas",
                    Transition::Cut => "Instant switch between slides",
                })
                .on_press(move |s: &mut AppState| s.set_deck_transition(kind)),
        );
    }
    intro_section = intro_section.child(deck_row);
    if deck_transition == Some(Transition::Slide) {
        let mut dir_row = row()
            .gap(4.0)
            .items_center()
            .child(small(p, "Direction"))
            .child(el().grow(1.0));
        for dir in SlideDirection::ALL {
            let active = slides.transition_direction == dir;
            dir_row = dir_row.child(
                button(p, format!("{} {}", dir.arrow(), dir.label()), active)
                    .key(format!("presentation-direction-{}", dir.as_str()))
                    .label(format!("Forward moves {}", dir.label()))
                    .help("Forward moves this way; going back reverses automatically")
                    .on_press(move |s: &mut AppState| s.set_slide_transition_direction(dir)),
            );
        }
        intro_section = intro_section.child(dir_row).child(small(
            p,
            format!(
                "Forward moves {} · Going back moves {} (ignores canvas layout)",
                slides.transition_direction.label().to_lowercase(),
                slides
                    .transition_direction
                    .opposite()
                    .label()
                    .to_lowercase()
            ),
        ));
    }
    let mut bottom_row = row().gap(4.0).items_center();
    if let Some((_, scene)) = preview_index(s).zip(preview) {
        let id = scene.id.clone();
        bottom_row = bottom_row
            .child(small(p, "This slide"))
            .child(
                button(p, scene.transition.label(), false)
                    .key("presentation-selected-transition")
                    .label("Cycle this slide's transition")
                    .on_press(move |s: &mut AppState| s.toggle_scene_transition(&id)),
            );
    }
    bottom_row = bottom_row.child(el().grow(1.0));
    if deck_transition.is_some_and(|t| t != Transition::Cut) {
        let current_dur = deck_transition
            .unwrap_or(Transition::Slide)
            .duration_secs(slides.transition_duration);
        bottom_row = bottom_row.child(small(p, "Speed"));
        for (label, secs) in [("0.2s", 0.2_f32), ("0.35s", 0.35_f32), ("0.55s", 0.55_f32)] {
            let active = (current_dur - secs).abs() < 0.03;
            bottom_row = bottom_row.child(
                button(p, label, active)
                    .key(format!("presentation-transition-duration-{label}"))
                    .label(format!("Transition duration {label}"))
                    .on_press(move |s: &mut AppState| s.set_slide_transition_duration(secs)),
            );
        }
    }
    intro_section = intro_section.child(bottom_row);

    // Speaker notes for the previewed slide.
    let mut notes_section = col().gap(6.0).w_full()
        .child(heading(p, "SPEAKER NOTES"))
        .child(small(p, "Private presenter notes for each slide. They are saved with the drawing, never painted or exported, and stay hidden while presenting unless you show them deliberately. When shown, they appear on the presenting screen, so the audience there can see them too; they are never in the slide picture.").w_full().wrap())
        .child(row().gap(4.0).items_center()
            .child(toggle(p, "presentation-show-notes", "Show notes on this screen while presenting", "Start presentations with speaker notes showing on the presenting screen, where the audience can see them too (off by default; N toggles them for one presentation, unsaved)", slides.show_notes).on_press(|s: &mut AppState| s.toggle_show_notes())));
    if let Some((i, scene)) = preview_index(s).zip(preview) {
        let id = scene.id.clone();
        let name = scene
            .label
            .clone()
            .unwrap_or_else(|| format!("Scene {}", i + 1));
        notes_section =
            notes_section.child(small(p, format!("Notes for slide {} \u{b7} {name}", i + 1)));
        if let Some((eid, edit)) = s.scene_notes_edit.as_ref().filter(|(eid, _)| eid == &id) {
            let _ = eid;
            notes_section = notes_section.child(
                col()
                    .key("presentation-notes-scroll")
                    .w_full()
                    .min_h(56.0)
                    .max_h(96.0)
                    .radius(7.0)
                    .fill(p.wash)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        rune::text_input(edit, p.font_body())
                            .key("presentation-notes-input")
                            .label("Speaker notes")
                            .on_edit(|s: &mut AppState| {
                                &mut s
                                    .scene_notes_edit
                                    .as_mut()
                                    .expect("notes field only while a slide is previewed")
                                    .1
                            })
                            .on_submit(|s: &mut AppState, _| s.save_scene_notes_edit())
                            .placeholder("What to say on this slide\u{2026}", p.muted)
                            .caret(p.accent, p.accent.alpha(0.3))
                            .color(p.ink)
                            .w_full()
                            .padding(8.0)
                            .reveal_caret_on_focus(true),
                    ),
            );
        }
        notes_section = notes_section.child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    button(p, "Save notes", true)
                        .key("presentation-notes-save")
                        .label("Save speaker notes")
                        .on_press(|s: &mut AppState| s.save_scene_notes_edit()),
                )
                .child(
                    button(p, "Clear notes", false)
                        .key("presentation-notes-clear")
                        .label("Clear speaker notes")
                        .on_press(move |s: &mut AppState| {
                            s.set_scene_notes(&id, "");
                            s.select_presentation_preview(&id);
                        }),
                ),
        );
    }

    // Narration for narrated video exports: drawing-level voice and rate, then the previewed
    // slide's text. Unlike speaker notes, narration is exported.
    let mut narration_section = col()
        .gap(6.0)
        .w_full()
        .child(heading(p, "NARRATION"))
        .child(
            small(p, "Spoken in narrated videos \u{b7} exported")
                .key("presentation-narration-status")
                .w_full()
                .wrap(),
        )
        .child(
            small(
                p,
                "Narration is spoken in narrated video exports and shown as subtitles. Unlike speaker notes (never exported), narration text is saved in the drawing and exported.",
            )
            .w_full()
            .wrap(),
        );
    let default_voice_placeholder = match s
        .settings
        .voice
        .default_voice
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(id) => format!("Default ({id})"),
        None => "Engine default".to_owned(),
    };
    let voice_row = row()
        .gap(4.0)
        .items_center()
        .w_full()
        .child(small(p, "Voice"))
        .child(
            rune::text_input(&s.narration_edits.voice, p.font_body())
                .key("presentation-narration-voice")
                .label("Narration voice")
                .single_line()
                .on_edit(|s: &mut AppState| &mut s.narration_edits.voice)
                .on_submit(|s: &mut AppState, _| s.save_narration_voice_edit())
                .placeholder(default_voice_placeholder, p.muted)
                .caret(p.accent, p.accent.alpha(0.3))
                .color(p.ink)
                .w(170.0)
                .padding(8.0),
        )
        .child(
            button(p, "Save voice", false)
                .key("presentation-narration-voice-save")
                .label("Save narration voice")
                .on_press(|s: &mut AppState| s.save_narration_voice_edit()),
        );
    let mut rate_row = row()
        .gap(4.0)
        .items_center()
        .w_full()
        .child(small(p, "Rate"));
    for (label, rate) in [("0.9", 0.9_f32), ("1.0", 1.0_f32), ("1.15", 1.15_f32)] {
        let active = (narration.rate - rate).abs() < 0.005;
        rate_row = rate_row.child(
            button(p, format!("{label}\u{d7}"), active)
                .key(format!("presentation-narration-rate-{label}"))
                .label(format!("Speaking rate {label}"))
                .on_press(move |s: &mut AppState| s.set_narration_rate(rate)),
        );
    }
    rate_row = rate_row.child(
        button(
            p,
            if s.voice_ui.preview_busy {
                "Speaking\u{2026}"
            } else {
                "Preview voice"
            },
            false,
        )
        .key("presentation-narration-preview")
        .label("Preview voice")
        .help("Speak the first narrated scene with the configured voice engine")
        .on_press(|s: &mut AppState| s.preview_narration_voice()),
    );
    narration_section = narration_section.child(voice_row);
    if let Some(message) = &s.voice_ui.presentation_voices_message {
        narration_section = narration_section.child(
            small(p, message.clone())
                .key("presentation-narration-voice-status")
                .w_full()
                .wrap(),
        );
    } else if s.voice_ui.presentation_voices_loading {
        narration_section = narration_section.child(
            small(p, "Loading voices\u{2026}")
                .key("presentation-narration-voice-status")
                .w_full()
                .wrap(),
        );
    }
    if !s.voice_ui.presentation_voices.is_empty() {
        let current_voice = s.narration_edits.voice.text.trim().to_owned();
        let mut chips = row().w_full().gap(4.0).flex_wrap().items_center();
        for (index, voice) in s.voice_ui.presentation_voices.iter().enumerate() {
            let active = current_voice.eq_ignore_ascii_case(voice.trim());
            let chosen = voice.clone();
            chips = chips.child(
                button(p, voice.clone(), active)
                    .key(format!("presentation-narration-voice-option-{index}"))
                    .label(format!("Use voice {voice}"))
                    .help(format!("Use the voice {voice} for this drawing"))
                    .px(7.0)
                    .py(3.0)
                    .on_press(move |s: &mut AppState| s.set_narration_voice(&chosen)),
            );
        }
        let voice_list = col()
            .key("presentation-narration-voice-list")
            .role("listbox")
            .label("Available voices")
            .w_full()
            .max_h(92.0)
            .radius(7.0)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(chips);
        narration_section = narration_section.child(voice_list);
    }
    narration_section = narration_section.child(rate_row);
    if let Some(status) = &s.voice_ui.preview_status {
        narration_section = narration_section.child(
            small(p, status.clone())
                .key("presentation-narration-preview-status")
                .w_full()
                .wrap(),
        );
    }
    if let Some((i, scene)) = preview_index(s).zip(preview) {
        let id = scene.id.clone();
        let name = scene
            .label
            .clone()
            .unwrap_or_else(|| format!("Scene {}", i + 1));
        let has_notes = scene.notes.as_deref().is_some_and(|n| !n.trim().is_empty());
        narration_section = narration_section.child(small(
            p,
            format!("Narration for slide {} \u{b7} {name}", i + 1),
        ));
        if let Some((eid, edit)) = s
            .narration_edits
            .scene
            .as_ref()
            .filter(|(eid, _)| eid == &id)
        {
            let _ = eid;
            narration_section = narration_section.child(
                col()
                    .key("presentation-narration-scroll")
                    .w_full()
                    .min_h(56.0)
                    .max_h(96.0)
                    .radius(7.0)
                    .fill(p.wash)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        rune::text_input(edit, p.font_body())
                            .key("presentation-narration-input")
                            .label("Scene narration")
                            .on_edit(|s: &mut AppState| {
                                &mut s
                                    .narration_edits
                                    .scene
                                    .as_mut()
                                    .expect("narration field only while a slide is previewed")
                                    .1
                            })
                            .on_submit(|s: &mut AppState, _| s.save_scene_narration_edit())
                            .placeholder("What the voice says on this slide\u{2026}", p.muted)
                            .caret(p.accent, p.accent.alpha(0.3))
                            .color(p.ink)
                            .w_full()
                            .padding(8.0)
                            .reveal_caret_on_focus(true),
                    ),
            );
        }
        let copy_id = id.clone();
        let clear_id = id.clone();
        narration_section = narration_section.child(
            row()
                .gap(6.0)
                .items_center()
                .w_full()
                .child(
                    button(p, "Save narration", true)
                        .key("presentation-narration-save")
                        .label("Save scene narration")
                        .on_press(|s: &mut AppState| s.save_scene_narration_edit()),
                )
                .child(
                    button(p, "Copy from notes", false)
                        .key("presentation-narration-from-notes")
                        .label("Copy speaker notes to narration")
                        .help("Copy this slide's speaker notes into its narration")
                        .opacity(if has_notes { 1.0 } else { 0.4 })
                        .on_press(move |s: &mut AppState| s.copy_notes_to_narration(&copy_id)),
                )
                .child(
                    button(p, "Clear", false)
                        .key("presentation-narration-clear")
                        .label("Clear scene narration")
                        .on_press(move |s: &mut AppState| {
                            s.set_scene_narration(&clear_id, "");
                            s.select_presentation_preview(&clear_id);
                        }),
                ),
        );
    }

    // Every slide, in order.
    let mut slides_list = col()
        .key("presentation-slides")
        .gap(6.0)
        .w_full()
        .child(heading(p, "SLIDES"));
    if found.is_empty() {
        slides_list = slides_list.child(small(p, "No scenes yet."));
    }
    for (i, scene) in found.iter().enumerate() {
        let n = i + 1;
        let id = scene.id.clone();
        let name = scene.label.clone().unwrap_or_else(|| format!("Scene {n}"));
        let has_notes = scene.notes.as_deref().is_some_and(|x| !x.trim().is_empty());
        let author = scene.author.as_deref().unwrap_or("");
        let (sel_id, up_id, down_id, present_id) = (id.clone(), id.clone(), id.clone(), id.clone());
        let selected = preview_index(s) == Some(i);
        slides_list = slides_list.child(
            row()
                .key(format!("presentation-slide-{n}"))
                .gap(8.0)
                .items_center()
                .w_full()
                .px(6.0)
                .py(4.0)
                .radius(6.0)
                .fill(if selected { p.wash } else { Color::TRANSPARENT })
                .child(match pics.get(i) {
                    Some(pic) => scene_preview(s, &id, pic, 64.0, 40.0, p, canvas),
                    None => el().key(format!("scene-thumb-{id}")).w(64.0).h(40.0),
                })
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            text(format!("{n} \u{b7} {name}"))
                                .font(p.font_title())
                                .color(p.ink)
                                .truncate(),
                        )
                        .child(
                            small(
                                p,
                                format!(
                                    "{} \u{b7} {:.1}s \u{b7} {author}{}",
                                    scene.transition.label(),
                                    scene.effective_show_for(None, default_time),
                                    if has_notes { " \u{b7} notes" } else { "" }
                                ),
                            )
                            .truncate(),
                        ),
                )
                .child(
                    button(p, "Preview", selected)
                        .key(format!("presentation-slide-preview-{n}"))
                        .label("Preview this slide")
                        .on_press(move |s: &mut AppState| s.select_presentation_preview(&sel_id)),
                )
                .child(
                    button(p, "\u{2191}", false)
                        .key(format!("presentation-slide-up-{n}"))
                        .label("Move slide up")
                        .on_press(move |s: &mut AppState| s.move_scene(&up_id, -1)),
                )
                .child(
                    button(p, "\u{2193}", false)
                        .key(format!("presentation-slide-down-{n}"))
                        .label("Move slide down")
                        .on_press(move |s: &mut AppState| s.move_scene(&down_id, 1)),
                )
                .child(
                    button(p, "Present", false)
                        .key(format!("presentation-slide-present-{n}"))
                        .label("Present from here")
                        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                            s.start_presenting_at(n - 1, tx)
                        }),
                ),
        );
        let _ = present_id;
    }

    let content = col()
        .gap(12.0)
        .w_full()
        .child(small(p, "PRESENTATION"))
        .child(preview_card)
        .child(el().h(1.0).fill(p.border))
        .child(timing)
        .child(el().h(1.0).fill(p.border))
        .child(intro_section)
        .child(el().h(1.0).fill(p.border))
        .child(notes_section)
        .child(el().h(1.0).fill(p.border))
        .child(narration_section)
        .child(el().h(1.0).fill(p.border))
        .child(slides_list);
    let width = 800.0_f32.min((w - 32.0).max(300.0));
    let card = panel(p)
        .key("presentation-settings-dialog")
        .w(width)
        .max_h((h - 32.0).max(0.0))
        .padding(20.0)
        .gap(10.0)
        .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, _tx| {
            if matches!(ev.key, Key::Escape) {
                s.popover = None;
                true
            } else {
                false
            }
        })
        .child(
            row()
                .gap(8.0)
                .items_center()
                .w_full()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(title(p, "Presentation settings")),
                )
                .child(
                    button(p, "Close", false)
                        .key("presentation-settings-close")
                        .label("Close presentation settings")
                        .on_press(|s: &mut AppState| s.popover = None),
                ),
        )
        .child(scroll_body("presentation-settings-scroll", content));
    let shade = el()
        .key("presentation-settings-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    col()
        .key("presentation-settings")
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(shade)
        .child(centred(w, h, card))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, SceneSettings};

    fn deck() -> AppState {
        let mut s = AppState::new();
        for (id, order, x, notes) in [
            ("a", 1, 0.0, Some("Welcome everyone")),
            ("b", 2, 400.0, None),
        ] {
            let mut e = Element::new("scene", x, 0.0);
            e.id = id.into();
            e.w = 300.0;
            e.h = 200.0;
            e.label = Some(format!("Slide {order}"));
            e.author = Some(crate::scene::Author::Ai);
            e.scene = Some(SceneSettings {
                order,
                notes: notes.map(str::to_owned),
                narration: (id == "a").then(|| "Spoken welcome".to_owned()),
                ..Default::default()
            });
            s.store.document.elements.push(e);
        }
        s.open_presentation_settings();
        s
    }

    #[test]
    fn opening_previews_the_first_slide_and_its_notes() {
        let s = deck();
        assert_eq!(preview_index(&s), Some(0));
        assert_eq!(
            s.scene_notes_edit.as_ref().map(|(id, _)| id.as_str()),
            Some("a")
        );
        assert_eq!(s.scene_notes("a").as_deref(), Some("Welcome everyone"));
        assert_eq!(s.scene_notes("b"), None);
        assert_eq!(s.scene_narration("a").as_deref(), Some("Spoken welcome"));
        assert_eq!(
            s.narration_edits.scene.as_ref().map(|(id, _)| id.as_str()),
            Some("a")
        );
        assert_eq!(
            s.narration_edits.scene.as_ref().unwrap().1.text,
            "Spoken welcome"
        );
    }

    #[test]
    fn selecting_another_slide_moves_the_preview_and_notes_field() {
        let mut s = deck();
        s.select_presentation_preview("b");
        assert_eq!(preview_index(&s), Some(1));
        assert_eq!(
            s.scene_notes_edit.as_ref().map(|(id, _)| id.as_str()),
            Some("b")
        );
        assert_eq!(s.scene_notes_edit.as_ref().unwrap().1.text, "");
        assert_eq!(s.narration_edits.scene.as_ref().unwrap().1.text, "");
    }

    #[test]
    fn notes_hide_by_default_and_save_as_one_undo_step() {
        let mut s = deck();
        assert!(!s.saved_show_notes());
        s.set_scene_notes("b", "  Second point  ");
        assert_eq!(s.scene_notes("b").as_deref(), Some("Second point"));
        s.run(crate::app::Command::Undo, &mut rune::Tx::default());
        assert_eq!(s.scene_notes("b"), None);
        s.run(crate::app::Command::Redo, &mut rune::Tx::default());
        assert_eq!(s.scene_notes("b").as_deref(), Some("Second point"));
        s.set_scene_notes("b", "   ");
        assert_eq!(s.scene_notes("b"), None);
    }
}
