//! The timeline's visible editor: a bar over the selected timeline and the structured panel for
//! adding, renaming and removing lanes, tracks and events. The whole source stays available.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::app::timeline::Target;
use crate::timeline;
use crate::timeline_source;
use rune::tok::type_;
use rune::{Color, El, col, el, row, text, text_input};

const DANGER: &str = "#ae303c";
/// Room the bar takes above the timeline's top-left corner, in screen points.
const CLEARANCE: f32 = 52.0;
/// The top of the window the title bar and tools take up; the bar stays clear of it.
const ABOVE_CHROME: f32 = 120.0;
const BAR_WIDTH: f32 = 360.0;

fn danger() -> Color {
    rune::color::hex(DANGER).unwrap()
}

fn section_label(p: &Palette, label: &str) -> El {
    small(p, label.to_uppercase())
}

/// A one-line label field with the panel's input styling.
pub(super) fn field(
    edit: &rune::TextEdit,
    key: &'static str,
    label: &'static str,
    p: &Palette,
    width: f32,
) -> El {
    text_input(edit, type_::LABEL)
        .key(key)
        .label(label)
        .single_line()
        .placeholder(label, p.muted)
        .caret(p.accent, p.wash)
        .color(p.ink)
        .w(width)
        .h(28.0)
        .padding(6.0)
        .radius(6.0)
        .fill(p.wash)
        .border(1.0, p.border)
}

fn action_row(p: &Palette, key: &'static str, save: &'static str, cancel: bool) -> El {
    let mut r = row().gap(6.0).items_center();
    if cancel {
        r = r.child(
            button(p, "Cancel", false)
                .key(format!("{key}-cancel"))
                .on_press(|s: &mut AppState| s.timeline_form_cancel()),
        );
    }
    r.child(
        button(p, save, true).key(format!("{key}-save")).on_press(
            move |s: &mut AppState| match key {
                "timeline-lane" => s.timeline_lane_save(),
                "timeline-track" => s.timeline_track_save(),
                _ => s.timeline_event_save(),
            },
        ),
    )
}

/// The bar shown above the one selected timeline, with the way into both editors.
pub(super) fn bar(s: &AppState, w: f32, p: &Palette) -> Option<El> {
    if s.versions.preview.is_some() {
        return None;
    }
    let timeline = s.selected_timeline()?;
    if timeline.locked {
        return None;
    }
    let anchor = s.world_to_screen(timeline.x, timeline.y);
    let x = anchor[0].min(w - BAR_WIDTH - 8.0).max(8.0);
    let bottom = s.world_to_screen(timeline.x, timeline.y + timeline.h)[1];
    let y = if anchor[1] - CLEARANCE >= ABOVE_CHROME {
        anchor[1] - CLEARANCE
    } else {
        bottom + 10.0
    };
    let body = row()
        .key("timeline-bar-list")
        .padding(6.0)
        .gap(4.0)
        .items_center()
        .child(
            button(p, "Edit timeline", s.modal == crate::app::Modal::Timeline)
                .key("timeline-edit")
                .on_press(|s: &mut AppState| s.open_timeline_edit()),
        )
        .child(
            button(p, "Edit source", false)
                .key("timeline-source")
                .on_press(|s: &mut AppState| s.edit_timeline_source()),
        );
    Some(panel(p).key("timeline-bar").absolute(x, y).child(body))
}

/// The structured editor, shown while `Modal::Timeline` is open.
pub(super) fn editor(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 680.0_f32.min((w - 32.0).max(320.0));
    // A short window shrinks the panel rather than running its last controls off the bottom.
    let height = (h - 100.0).clamp(340.0, 800.0).min((h - 24.0).max(240.0));
    let x = (w - width) / 2.0;
    let y = ((h - height) / 2.0).max(12.0);
    let scrim = el()
        .key("timeline-editor-scrim")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.28))
        .on_press(|s: &mut AppState| s.close_timeline_edit());

    let source = s
        .selected_timeline()
        .and_then(|e| e.timeline.as_ref())
        .map(|t| t.text.clone())
        .unwrap_or_default();
    let parsed = timeline::parse(&source);
    let form = &s.timeline_edit;
    let editing_lane = matches!(&form.target, Some(Target::Lane(_)));
    let editing_track = matches!(&form.target, Some(Target::Track(_)));
    let editing_event = matches!(&form.target, Some(Target::Event { .. }));

    let mut body = col().key("timeline-editor-body").gap(9.0).w_full();
    body = body
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(title(p, "Edit timeline"))
                .child(
                    button(p, "Edit source", false)
                        .key("timeline-editor-source")
                        .on_press(|s: &mut AppState| s.edit_timeline_source()),
                )
                .child(
                    button(p, "Close", false)
                        .key("timeline-close")
                        .on_press(|s: &mut AppState| s.close_timeline_edit()),
                ),
        )
        .child(small(
            p,
            "Lanes are columns, tracks are lines, and events are statements. Changes keep the timeline's place and its milestone arrows.",
        )
            .key("timeline-editor-intro")
            .w_full()
            .wrap());
    if let Some(message) = &form.message {
        body = body.child(text(message.clone()).font(type_::LABEL).color(p.accent));
    }
    if let Some(error) = &form.error {
        body = body.child(
            text(error.clone())
                .font(type_::LABEL)
                .color(danger())
                .w_full()
                .wrap(),
        );
    }
    if let Err(error) = &parsed {
        body = body.child(
            text(format!(
                "The source has an error: {error}. Use Edit source to fix it."
            ))
            .font(type_::LABEL)
            .color(danger())
            .w_full()
            .wrap(),
        );
    }

    // Lanes: each row can rename its label or remove the lane, and the form adds one.
    body = body.child(section_label(p, "Lanes"));
    if let Ok(timeline) = &parsed {
        if timeline.lanes.is_empty() {
            body = body.child(small(p, "No lanes yet."));
        }
        for lane in &timeline.lanes {
            let id = lane.id.clone();
            let for_edit = lane.id.clone();
            let for_remove = lane.id.clone();
            body = body.child(
                row()
                    .key(format!("timeline-lane-{id}"))
                    .gap(6.0)
                    .items_center()
                    .child(
                        small(p, format!("{} · {}", lane.id, lane.label))
                            .w(300.0)
                            .wrap(),
                    )
                    .child(
                        button(p, "Rename", false)
                            .key(format!("timeline-lane-edit-{id}"))
                            .on_press(move |s: &mut AppState| s.timeline_edit_lane(&for_edit)),
                    )
                    .child(
                        button(p, "Remove", false)
                            .key(format!("timeline-lane-remove-{id}"))
                            .on_press(move |s: &mut AppState| s.timeline_lane_remove(&for_remove)),
                    ),
            );
        }
    }
    body = if editing_lane {
        let target = match &form.target {
            Some(Target::Lane(id)) => id.clone(),
            _ => String::new(),
        };
        body.child(
            col()
                .key("timeline-lane-form")
                .gap(5.0)
                .child(super::muted_wrap(
                    p,
                    format!("Editing lane {target} · its id stays fixed"),
                ))
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(
                            field(&form.lane_label, "timeline-lane-label", "Label", p, 280.0)
                                .on_edit(|s: &mut AppState| &mut s.timeline_edit.lane_label),
                        )
                        .child(action_row(p, "timeline-lane", "Save lane", true)),
                ),
        )
    } else {
        body.child(
            row()
                .key("timeline-lane-add-row")
                .gap(6.0)
                .items_center()
                .child(
                    field(&form.lane_id, "timeline-lane-id", "Lane id", p, 130.0)
                        .on_edit(|s: &mut AppState| &mut s.timeline_edit.lane_id),
                )
                .child(
                    field(&form.lane_label, "timeline-lane-label", "Label", p, 240.0)
                        .on_edit(|s: &mut AppState| &mut s.timeline_edit.lane_label),
                )
                .child(action_row(p, "timeline-lane", "Add lane", false)),
        )
    };

    // Tracks: a rename can also change the colour; a blank colour keeps the current one.
    body = body.child(section_label(p, "Tracks"));
    if let Ok(timeline) = &parsed {
        if timeline.tracks.is_empty() {
            body = body.child(small(p, "No tracks yet."));
        }
        for track in &timeline.tracks {
            let id = track.id.clone();
            let for_edit = track.id.clone();
            let for_remove = track.id.clone();
            let colour = rune::color::hex(&track.colour).unwrap_or(p.ink);
            body = body.child(
                row()
                    .key(format!("timeline-track-{id}"))
                    .gap(6.0)
                    .items_center()
                    .child(el().w(12.0).h(12.0).radius(3.0).fill(colour))
                    .child(
                        small(p, format!("{} · {}", track.id, track.label))
                            .w(288.0)
                            .wrap(),
                    )
                    .child(
                        button(p, "Rename", false)
                            .key(format!("timeline-track-edit-{id}"))
                            .on_press(move |s: &mut AppState| s.timeline_edit_track(&for_edit)),
                    )
                    .child(
                        button(p, "Remove", false)
                            .key(format!("timeline-track-remove-{id}"))
                            .on_press(move |s: &mut AppState| s.timeline_track_remove(&for_remove)),
                    ),
            );
        }
    }
    body = if editing_track {
        let target = match &form.target {
            Some(Target::Track(id)) => id.clone(),
            _ => String::new(),
        };
        body.child(
            col()
                .key("timeline-track-form")
                .gap(5.0)
                .child(super::muted_wrap(
                    p,
                    format!("Editing track {target} · its id stays fixed"),
                ))
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(
                            field(&form.track_label, "timeline-track-label", "Label", p, 220.0)
                                .on_edit(|s: &mut AppState| &mut s.timeline_edit.track_label),
                        )
                        .child(
                            field(
                                &form.track_colour,
                                "timeline-track-colour",
                                "#rrggbb",
                                p,
                                100.0,
                            )
                            .on_edit(|s: &mut AppState| &mut s.timeline_edit.track_colour),
                        )
                        .child(action_row(p, "timeline-track", "Save track", true)),
                ),
        )
    } else {
        body.child(
            row()
                .key("timeline-track-add-row")
                .gap(6.0)
                .items_center()
                .child(
                    field(&form.track_id, "timeline-track-id", "Track id", p, 120.0)
                        .on_edit(|s: &mut AppState| &mut s.timeline_edit.track_id),
                )
                .child(
                    field(&form.track_label, "timeline-track-label", "Label", p, 200.0)
                        .on_edit(|s: &mut AppState| &mut s.timeline_edit.track_label),
                )
                .child(
                    field(
                        &form.track_colour,
                        "timeline-track-colour",
                        "#rrggbb",
                        p,
                        100.0,
                    )
                    .on_edit(|s: &mut AppState| &mut s.timeline_edit.track_colour),
                )
                .child(action_row(p, "timeline-track", "Add track", false)),
        )
    };

    // Events: the list shows each statement with its current source line.
    body = body.child(section_label(p, "Events"));
    let events = timeline_source::event_lines(&source);
    if events.is_empty() {
        body = body.child(small(p, "No events yet."));
    }
    for (line, statement) in events {
        let for_edit = line;
        let for_remove = line;
        body = body.child(
            row()
                .key(format!("timeline-event-{line}"))
                .gap(6.0)
                .items_center()
                .child(small(p, format!("{line} · {statement}")).w(360.0).wrap())
                .child(
                    button(p, "Edit", false)
                        .key(format!("timeline-event-edit-{line}"))
                        .on_press(move |s: &mut AppState| s.timeline_edit_event(for_edit)),
                )
                .child(
                    button(p, "Remove", false)
                        .key(format!("timeline-event-remove-{line}"))
                        .on_press(move |s: &mut AppState| s.timeline_event_remove(for_remove)),
                ),
        );
    }
    body = if editing_event {
        let line = match &form.target {
            Some(Target::Event { line }) => *line,
            _ => 0,
        };
        body.child(
            col()
                .key("timeline-event-form")
                .gap(5.0)
                .child(small(p, format!("Editing the event on line {line}")))
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(
                            field(
                                &form.statement,
                                "timeline-event-statement",
                                "Statement",
                                p,
                                440.0,
                            )
                            .on_edit(|s: &mut AppState| &mut s.timeline_edit.statement),
                        )
                        .child(action_row(p, "timeline-event", "Save event", true)),
                )
                .child(
                    small(
                        p,
                        "Start with the time, such as 2008 move ana work First job.",
                    )
                    .w_full()
                    .wrap(),
                ),
        )
    } else {
        body.child(
            col()
                .key("timeline-event-add")
                .gap(5.0)
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(
                            field(
                                &form.statement,
                                "timeline-event-statement",
                                "Statement",
                                p,
                                500.0,
                            )
                            .on_edit(|s: &mut AppState| &mut s.timeline_edit.statement),
                        )
                        .child(action_row(p, "timeline-event", "Add event", false)),
                )
                .child(
                    small(
                        p,
                        "Start with the time, such as 2008 move ana work First job.",
                    )
                    .w_full()
                    .wrap(),
                ),
        )
    };

    let scroll = col()
        .key("timeline-editor-scroll")
        .w_full()
        .max_h((height - 36.0).max(120.0))
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    root.child(scrim).child(
        panel(p)
            .key("timeline-editor")
            .absolute(x, y)
            .size(width, height)
            .padding(18.0)
            .child(scroll),
    )
}
