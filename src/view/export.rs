//! The Export dialog: one place for every format and every option the renderer supports.
//!
//! Controls that a format cannot use are not shown rather than accepted and thrown away. The app
//! window option renders a window around the drawing; it is not a recording of UI activity.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::{AppState, ExportPaceMode, ExportSizeMode};
use crate::export::spec::{self, Camera, Crop, ExportScope, Format, Orientation, Pages, Theme};
use crate::scene_plan::Style;
use rune::tok::type_;
use rune::{Color, El, col, el, row, text, text_input};

pub(super) fn dialog(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 640.0_f32.min(w - 32.0);
    // The card sizes to its content, up to 640 px and the window. Long content scrolls.
    let max_height = 640.0_f32.min(h - 32.0);
    let shade = el()
        .key("export-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});

    let mut body = col().gap(7.0).child(small(p, "EXPORT")).child(title(
        p,
        if s.export.from_replay {
            "Export replay"
        } else {
            "Export drawing"
        },
    ));

    let mut formats = row().gap(6.0);
    for format in Format::ALL {
        formats = formats.child(
            button(p, format.label(), s.export.format == format)
                .key(format!("export-format-{}", format.extension()))
                .label(format!("Export as {}", format.label()))
                .on_press(move |s: &mut AppState| s.set_export_format(format)),
        );
    }
    body = body.child(small(p, "FORMAT")).child(formats);

    if s.export_offers_pages() {
        body = body.child(small(p, "PAGES")).child(pages_row(s, p));
    }

    if !s.export.chrome {
        body = body.child(small(p, "CONTENT")).child(content_rows(s, p));

        let mut crops = row().gap(6.0);
        for crop in Crop::ALL {
            let active = s.export.crop == crop;
            let mut control = button(p, crop.label(), active)
                .key(format!("export-crop-{}", crop_key(crop)))
                .label(crop_help(crop))
                .on_press(move |s: &mut AppState| s.set_export_crop(crop));
            if crop == Crop::Selection && s.selected.is_empty() {
                control = control.help("Select something on the canvas first");
            }
            crops = crops.child(control);
        }
        body = body
            .child(small(p, "CROP"))
            .child(row().gap(10.0).center_y().child(crops).child(small(
                p,
                if s.selected.is_empty() {
                    "Choose Drawing or Page".into()
                } else {
                    format!("{} selected", s.selected.len())
                },
            )));

        body = body.child(small(p, "SIZE")).child(size_row(s, p));
    }

    let mut themes = row().gap(6.0);
    for theme in [Theme::Light, Theme::Dark] {
        themes = themes.child(
            button(p, theme.label(), s.export.theme == theme)
                .key(format!(
                    "export-theme-{}",
                    if theme.is_dark() { "dark" } else { "light" }
                ))
                .on_press(move |s: &mut AppState| s.set_export_theme(theme)),
        );
    }
    body = body.child(small(p, "THEME")).child(themes);

    if s.export_offers_narration() {
        let mut line = row()
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(small(p, "NARRATION"))
            .child(
                button(
                    p,
                    if s.export.narration { "On" } else { "Off" },
                    s.export.narration,
                )
                .key("export-narration")
                .label(if s.export.narration {
                    "Turn narration off"
                } else {
                    "Turn narration on"
                })
                .help("Speak each scene's narration with the voice configured in Settings > Voice")
                .on_press(|s: &mut AppState| s.toggle_export_narration()),
            );
        if let Some(summary) = s.export_narration_summary() {
            line = line.child(small(p, summary).key("export-narration-summary"));
        }
        body = body.child(line);
        let dim = !s.export.narration;
        let mut subtitles = row()
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(small(p, "SUBTITLES"));
        for (active, label, key, help) in [
            (
                s.export.narration_burned,
                "Burned",
                "export-subtitles-burned",
                "Burn the spoken caption into the picture",
            ),
            (
                s.export.narration_track,
                "Track",
                "export-subtitles-track",
                "Add a mov_text subtitle stream to the MP4",
            ),
            (
                s.export.narration_files,
                ".srt/.vtt",
                "export-subtitles-files",
                "Write .srt and .vtt files beside the MP4",
            ),
        ] {
            let mut control = button(p, label, active).key(key).label(help).help(help);
            control = match key {
                "export-subtitles-burned" => {
                    control.on_press(|s: &mut AppState| s.toggle_export_narration_burned())
                }
                "export-subtitles-track" => {
                    control.on_press(|s: &mut AppState| s.toggle_export_narration_track())
                }
                _ => control.on_press(|s: &mut AppState| s.toggle_export_narration_files()),
            };
            if dim {
                control = control.opacity(0.55);
            }
            subtitles = subtitles.child(control);
        }
        body = body.child(subtitles);
        if let Some(warning) = s.export_narration_warning() {
            body = body.child(
                text(warning)
                    .key("export-narration-warning")
                    .font(type_::LABEL)
                    .color(rune::color::hex("#d1443c").unwrap_or(p.accent))
                    .wrap(),
            );
        }
    }

    if s.export.format.is_video() {
        let style = s.export_style();
        let pace_mode = s.export_pace();
        let mut pace = row().gap(6.0).center_y().flex_wrap();
        match style {
            Style::Draw => {
                pace = pace.child(
                    button(p, "Speed", pace_mode == ExportPaceMode::Speed)
                        .key("export-pace-speed")
                        .label("Pace the drawing by speed")
                        .on_press(|s: &mut AppState| s.set_export_pace(ExportPaceMode::Speed)),
                );
            }
            Style::Slides => {
                pace = pace.child(
                    button(p, "Own times", pace_mode == ExportPaceMode::Natural)
                        .key("export-pace-natural")
                        .label("Each scene stays on screen for its own slide time")
                        .help("The video lasts as long as its slides. Set Slide time to use one time for every scene.")
                        .on_press(|s: &mut AppState| s.set_export_pace(ExportPaceMode::Natural)),
                );
            }
        }
        pace = pace.child(
            button(p, "Length", pace_mode == ExportPaceMode::Length)
                .key("export-pace-length")
                .label("Pace the drawing by total length")
                .on_press(|s: &mut AppState| s.set_export_pace(ExportPaceMode::Length)),
        );
        if style == Style::Slides && pace_mode == ExportPaceMode::Natural {
            pace = pace.child(small(
                p,
                match s.export_preview_seconds() {
                    Some(seconds) => format!("≈ {seconds:.1} s"),
                    None => "The slides' own times".into(),
                },
            ));
        } else if pace_mode == ExportPaceMode::Speed {
            for speed in [0.5_f32, 1.0, 2.0, 4.0] {
                let active = s
                    .export
                    .speed
                    .text
                    .trim()
                    .parse::<f32>()
                    .is_ok_and(|v| (v - speed).abs() < 1e-4);
                pace = pace.child(
                    button(p, format!("{speed}×"), active)
                        .key(format!("export-speed-{speed}"))
                        .label(format!("Draw at {speed} times natural pace"))
                        .on_press(move |s: &mut AppState| s.set_export_speed(speed)),
                );
            }
            pace = pace.child(
                text_input(&s.export.speed, type_::BODY)
                    .key("export-speed")
                    .label("Drawing speed, 1 is natural pace")
                    .single_line()
                    .on_edit(|s: &mut AppState| &mut s.export.speed)
                    .caret(p.accent, p.wash)
                    .color(p.ink)
                    .w(58.0)
                    .h(32.0)
                    .padding(6.0)
                    .radius(6.0)
                    .fill(p.wash),
            );
            pace = pace.child(small(
                p,
                match s.export_preview_seconds() {
                    Some(seconds) => format!("≈ {seconds:.1} s · 0.25 to 10"),
                    None => "0.25 to 10".into(),
                },
            ));
        } else {
            pace = pace
                .child(
                    text_input(&s.export.seconds, type_::BODY)
                        .key("export-seconds")
                        .label("Replay length in seconds")
                        .single_line()
                        .on_edit(|s: &mut AppState| &mut s.export.seconds)
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w(70.0)
                        .h(32.0)
                        .padding(6.0)
                        .radius(6.0)
                        .fill(p.wash),
                )
                .child(small(
                    p,
                    format!("seconds · {} to {}", spec::MIN_SECONDS, s.export_longest()),
                ));
        }
        if style == Style::Slides {
            // Nothing is drawn in Slides, so there is no pen to show; the slide time replaces speed.
            body = body
                .child(small(p, "REPLAY"))
                .child(pace)
                .child(slide_time_row(s, p));
        } else {
            body = body.child(small(p, "REPLAY")).child(
                pace.child(
                    button(p, "Pen tip", s.export.show_tip)
                        .key("export-pen")
                        .label("Show the moving pen")
                        .help("Widen the crop to keep the pen and its travel in the video")
                        .on_press(|s: &mut AppState| s.toggle_export_tip()),
                ),
            );
        }
    }

    if s.export_offers_scenes() {
        body = body.child(small(p, "CAMERA")).child(camera_row(s, p));
        if s.export.camera == Camera::Scenes {
            body = body.child(small(p, "STYLE")).child(style_row(s, p));
        }
    }

    if s.export.format.supports_chrome() {
        body = body.child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    button(p, "App window", s.export.chrome)
                        .key("export-chrome")
                        .label("Show the app window around the drawing")
                        .help(
                            "Renders the window's toolbar and panels around the drawing. This is a drawing, not a screen recording of UI activity.",
                        )
                        .on_press(|s: &mut AppState| s.toggle_export_chrome()),
                )
                .child(
                    super::muted_wrap(
                        p,
                        if s.export.chrome {
                            "1280×800, whole drawing · not a screen recording"
                        } else {
                            "Off: export the drawing alone"
                        },
                    )
                    .grow(1.0),
                ),
        );
    }

    if s.export.chrome {
        body = body.child(super::muted_wrap(
            p,
            "The app window shows the whole drawing. Content, crop, size and orientation do not apply.",
        ));
    }
    if let Some(error) = &s.export.error {
        body = body.child(
            text(error.clone())
                .key("export-error")
                .wrap()
                .font(type_::LABEL)
                .color(rune::color::hex("#ae303c").unwrap()),
        );
    }

    let actions = row()
        .gap(8.0)
        .child(
            button(p, "Cancel", false)
                .key("export-cancel")
                .on_press(|s: &mut AppState| s.close_export()),
        )
        .child(
            button(p, "Export", true)
                .key("export-start")
                .label("Choose a file and export")
                .on_press_tx(|s: &mut AppState, tx: &mut rune::Tx| s.start_export(tx)),
        );
    let card = panel(p)
        .key("export-dialog")
        .w(width)
        .max_h(max_height)
        .padding(20.0)
        .gap(7.0)
        .child(scroll_body("export-scroll", body))
        .child(actions);

    root.child(shade).child(centred(w, h, card))
}

/// Everything, the scenes, one scene or the elements outside them; with the scene scopes, a chip
/// for all scenes and each numbered one.
fn content_rows(s: &AppState, p: &Palette) -> El {
    let choices = s.export_scene_choices();
    let scope = &s.export.scope;
    let mut scopes = row().gap(6.0).flex_wrap();
    let offered = [
        (
            ExportScope::Everything,
            "export-scope-everything",
            "Everything",
            "Draw every element in the drawing",
        ),
        (
            ExportScope::Scenes,
            "export-scope-scenes",
            "Scenes",
            "Only the elements a scene holds, as a presentation shows them",
        ),
        (
            ExportScope::Outside,
            "export-scope-outside",
            "Outside scenes",
            "Only the elements no scene holds, as a presentation's closing overview shows them",
        ),
    ];
    for (candidate, key, label, help) in offered {
        let active = matches!(
            (&candidate, scope),
            (ExportScope::Everything, ExportScope::Everything)
                | (ExportScope::Scenes, ExportScope::Scenes)
                | (ExportScope::Outside, ExportScope::Outside)
        );
        let no_scenes = candidate.needs_scenes() && choices.is_empty();
        let mut control = button(p, label, active)
            .key(key)
            .label(help)
            .on_press(move |s: &mut AppState| s.set_export_scope(candidate.clone()));
        if no_scenes {
            control = control.help("This drawing has no scenes").opacity(0.45);
        }
        scopes = scopes.child(control);
    }
    let hint = match scope {
        ExportScope::Everything => "Every element",
        ExportScope::Scenes => "What a presentation shows",
        ExportScope::Scene(_) => "The scene's own frame",
        ExportScope::Outside => "Elements no scene holds",
    };
    let mut lines = col().w_full().gap(6.0).child(
        row()
            .gap(10.0)
            .center_y()
            .child(scopes)
            .child(small(p, hint)),
    );
    if matches!(scope, ExportScope::Scenes | ExportScope::Scene(_)) {
        let mut scenes = row().w_full().gap(6.0).flex_wrap().child(
            button(p, "All scenes", *scope == ExportScope::Scenes)
                .key("export-scope-all-scenes")
                .label("Every scene")
                .help("All the scenes in order, framed together")
                .on_press(|s: &mut AppState| s.set_export_scope(ExportScope::Scenes)),
        );
        for (i, (id, order, label, members)) in choices.into_iter().enumerate() {
            let text = scene_chip_text(order, &label);
            let help = format!(
                "Scene {order}{}: {members} element{}",
                if label.trim().is_empty() {
                    String::new()
                } else {
                    format!(" · {label}")
                },
                if members == 1 { "" } else { "s" }
            );
            let chosen = scope == &ExportScope::Scene(id.clone());
            scenes = scenes.child(
                button(p, text, chosen)
                    .key(format!("export-scope-scene-{i}"))
                    .label(help.clone())
                    .help(help)
                    .on_press(move |s: &mut AppState| {
                        s.set_export_scope(ExportScope::Scene(id.clone()))
                    }),
            );
        }
        lines = lines.child(
            row()
                .gap(8.0)
                .center_y()
                .child(small(p, "SCENE"))
                .child(scenes),
        );
    }
    lines
}

fn scene_chip_text(order: u32, label: &str) -> String {
    let label = label.trim();
    if label.is_empty() {
        return format!("{order}");
    }
    let mut text = format!("{order} · {label}");
    if text.chars().count() > 30 {
        text = text.chars().take(29).collect::<String>();
        text.push('…');
    }
    text
}

/// One page for the drawing, or one page per scene: a PDF's choice, for a drawing with scenes.
fn pages_row(s: &AppState, p: &Palette) -> El {
    let mut line = row().gap(8.0).center_y();
    for (pages, label, key) in [
        (Pages::One, "One page", "export-pages-one"),
        (Pages::Scenes, "Per scene", "export-pages-scenes"),
    ] {
        line = line.child(
            button(p, label, s.export.pages == pages)
                .key(key)
                .label(if pages.is_scenes() {
                    "One page per scene"
                } else {
                    "One page for the drawing"
                })
                .help(if pages.is_scenes() {
                    "Each scene is one page, drawn as a presentation shows it. The whole drawing; at most 30 scenes."
                } else {
                    "The whole drawing on one page"
                })
                .on_press(move |s: &mut AppState| s.set_export_pages(pages)),
        );
    }
    let scenes = s.export_scene_choices().len();
    line.child(small(
        p,
        if s.export.pages.is_scenes() {
            format!("{scenes} pages, one per scene")
        } else {
            "PDF pages · the drawing on one page".into()
        },
    ))
}

/// Fixed or Scenes, and with Scenes the captions choice.
fn camera_row(s: &AppState, p: &Palette) -> El {
    let mut line = row().gap(8.0).center_y();
    for (camera, label, key) in [
        (Camera::Fixed, "Fixed", "export-camera-fixed"),
        (Camera::Scenes, "Scenes", "export-camera-scenes"),
    ] {
        line = line.child(
            button(p, label, s.export.camera == camera)
                .key(key)
                .label(format!("Camera {}", label.to_lowercase()))
                .help(if camera == Camera::Scenes {
                    "The camera glides from scene to scene, drawing each one in turn."
                } else {
                    "The whole drawing, or the crop, stays in one frame."
                })
                .on_press(move |s: &mut AppState| s.set_export_camera(camera)),
        );
    }
    if s.export.camera == Camera::Scenes {
        line = line.child(
            button(p, "Captions", s.export.captions)
                .key("export-captions")
                .label("Name each scene while it is on screen")
                .help("A small label with the scene's number and name, shown while the camera is on that scene. Off by default.")
                .on_press(|s: &mut AppState| s.toggle_export_captions()),
        );
        // In Slides the same field is the slide time, in the REPLAY section instead.
        if s.export_style() == Style::Draw {
            line = line
                .child(
                    text_input(&s.export.scene_hold, type_::BODY)
                        .key("export-scene-hold")
                        .label("Hold on each scene in seconds; blank keeps each scene's own")
                        .single_line()
                        .on_edit(|s: &mut AppState| &mut s.export.scene_hold)
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w(58.0)
                        .h(32.0)
                        .padding(6.0)
                        .radius(6.0)
                        .fill(p.wash),
                )
                .child(small(p, "hold s · blank = per-scene"));
        }
    }
    line
}

/// Draw or Slides, shown with a camera that follows the scenes. Slides shows the finished drawing
/// on each slide: the camera glides to a scene and waits, and nothing is drawn.
fn style_row(s: &AppState, p: &Palette) -> El {
    let mut line = row().gap(8.0).center_y();
    for (style, label, key) in [
        (Style::Draw, "Draw", "export-style-draw"),
        (Style::Slides, "Slides", "export-style-slides"),
    ] {
        line = line.child(
            button(p, label, s.export.style == style)
                .key(key)
                .label(format!("Style {}", label.to_lowercase()))
                .help(match style {
                    Style::Draw => "The pen draws each scene, then the camera holds on it.",
                    Style::Slides => "Each scene shows its finished drawing and stays on screen for its slide time. Nothing is drawn.",
                })
                .on_press(move |s: &mut AppState| s.set_export_style(style)),
        );
    }
    line
}

/// The Slides time each scene stays on screen. Blank keeps each scene's own slide time.
fn slide_time_row(s: &AppState, p: &Palette) -> El {
    row()
        .gap(8.0)
        .center_y()
        .child(
            text_input(&s.export.scene_hold, type_::BODY)
                .key("export-slide-time")
                .label("Slide time in seconds; blank keeps each scene's own")
                .single_line()
                .on_edit(|s: &mut AppState| &mut s.export.scene_hold)
                .caret(p.accent, p.wash)
                .color(p.ink)
                .w(58.0)
                .h(32.0)
                .padding(6.0)
                .radius(6.0)
                .fill(p.wash),
        )
        .child(
            super::muted_wrap(p, "slide time s · 0.5 to 120 · blank = each scene's own").grow(1.0),
        )
}

fn crop_key(crop: Crop) -> &'static str {
    match crop {
        Crop::Drawing => "drawing",
        Crop::Page => "page",
        Crop::Selection => "selection",
    }
}

fn crop_help(crop: Crop) -> &'static str {
    match crop {
        Crop::Drawing => "Export the ink with a little air around it",
        Crop::Page => "Export the whole page, including empty space",
        Crop::Selection => "Export only the selected elements",
    }
}

fn size_row(s: &AppState, p: &Palette) -> El {
    let parsed = (
        s.export.width.text.trim().parse::<u32>().ok(),
        s.export.height.text.trim().parse::<u32>().ok(),
    );
    let fixed = s.export.size == ExportSizeMode::Fixed;
    let landscape = fixed && matches!(parsed, (Some(w), Some(h)) if w >= h);
    let portrait = fixed && matches!(parsed, (Some(w), Some(h)) if h > w);
    let mut row = row()
        .gap(6.0)
        .center_y()
        .child(
            button(p, "Auto", !fixed)
                .key("export-size-auto")
                .label("Use the drawing's own proportions")
                .on_press(|s: &mut AppState| s.use_auto_export_size()),
        )
        .child(
            button(p, "Landscape", landscape)
                .key("export-size-landscape")
                .label("Landscape output size")
                .on_press(|s: &mut AppState| s.use_export_orientation(Orientation::Landscape)),
        )
        .child(
            button(p, "Portrait", portrait)
                .key("export-size-portrait")
                .label("Portrait output size")
                .on_press(|s: &mut AppState| s.use_export_orientation(Orientation::Portrait)),
        );
    if fixed {
        row = row
            .child(
                text_input(&s.export.width, type_::BODY)
                    .key("export-width")
                    .label("Output width in pixels")
                    .single_line()
                    .on_edit(|s: &mut AppState| {
                        s.export.size = ExportSizeMode::Fixed;
                        &mut s.export.width
                    })
                    .caret(p.accent, p.wash)
                    .color(p.ink)
                    .w(76.0)
                    .h(32.0)
                    .padding(6.0)
                    .radius(6.0)
                    .fill(p.wash),
            )
            .child(small(p, "×"))
            .child(
                text_input(&s.export.height, type_::BODY)
                    .key("export-height")
                    .label("Output height in pixels")
                    .single_line()
                    .on_edit(|s: &mut AppState| {
                        s.export.size = ExportSizeMode::Fixed;
                        &mut s.export.height
                    })
                    .caret(p.accent, p.wash)
                    .color(p.ink)
                    .w(76.0)
                    .h(32.0)
                    .padding(6.0)
                    .radius(6.0)
                    .fill(p.wash),
            )
            .child(small(p, "px"));
    } else {
        row = row.child(
            super::muted_wrap(p, "The drawing's own proportions, longest side 1600 px").grow(1.0),
        );
    }
    row
}
