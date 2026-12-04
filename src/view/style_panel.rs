//! The style panel (left): edits the selection, or the active tool's Defaults when nothing is
//! selected. One commit per change; width/opacity/corner-radius/angle sliders coalesce their
//! drag into a single commit.
use super::toolbar::icon;
use super::{Palette, panel, small};
use crate::app::style::Mixed;
use crate::app::{AppState, Popover};
use crate::scene::{Align, Arrowhead, Brush, Dash, FillStyle, Font, Hand, Route};
use rune::tok::type_;
use rune::{Color, El, Phase, canvas, col, el, row, text, text_input};

const PANEL_W: f32 = 224.0;
const TRACK_W: f32 = 196.0;
const DANGER: &str = "#d1443c";

const AREA_KINDS: &[&str] = &[
    "rect",
    "ellipse",
    "diamond",
    "sticky",
    "frame",
    "table",
    "code",
    "ui_button",
    "ui_input",
    "ui_card",
    "ui_modal",
    "ui_navbar",
];
const RADIUS_KINDS: &[&str] = &[
    "rect",
    "sticky",
    "frame",
    "image",
    "table",
    "code",
    "ui_button",
    "ui_input",
    "ui_card",
    "ui_modal",
    "ui_navbar",
];
const LINE_KINDS: &[&str] = &["line", "arrow"];
const TEXT_KINDS: &[&str] = &["text"];

fn selected_kinds(s: &AppState) -> Vec<String> {
    s.store
        .document
        .elements
        .iter()
        .filter(|e| s.selected.contains(&e.id))
        .map(|e| e.kind.clone())
        .collect()
}

/// Whether a control group tied to `kinds` applies: nothing selected (editing Defaults, which
/// every tool shares) or at least one selected element is one of `kinds`.
fn applies(kinds: &[String], of: &[&str]) -> bool {
    kinds.is_empty() || kinds.iter().any(|k| of.contains(&k.as_str()))
}

fn section(p: &Palette, label: &str, body: El) -> El {
    col()
        .key(format!("style-section-{label}"))
        .gap(6.0)
        .w_full()
        .child(small(p, label))
        .child(body)
}

fn swatch(key: String, color: Color, active: bool, p: &Palette) -> El {
    el().key(key)
        .w(22.0)
        .h(22.0)
        .radius(6.0)
        .fill(color)
        .border(
            if active { 2.0 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .focusable(true)
        .role("button")
}

fn auto_swatch(key: &str, active: bool, p: &Palette) -> El {
    let shape = rune::Shape::new()
        .view_box(20.0, 20.0)
        .fill(vec![[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]], Color::BLACK)
        .fill(vec![[20.0, 0.0], [20.0, 20.0], [0.0, 20.0]], Color::WHITE);
    el().key(key.to_owned())
        .w(22.0)
        .h(22.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .border(
            if active { 2.0 } else { 1.0 },
            if active { p.accent } else { p.border },
        )
        .focusable(true)
        .role("button")
        .label("Auto")
        .help("Auto — follows the theme")
        .child(canvas(shape).size(20.0, 20.0))
}

fn swatch_row(
    key: &'static str,
    colors: &[&str],
    current: Mixed<String>,
    p: &Palette,
    on: impl Fn(&mut AppState, &str) + Clone + 'static,
) -> El {
    let mut r = row().key(key).gap(5.0).flex_wrap();
    let on_auto = on.clone();
    r = r.child(
        auto_swatch("", current == Mixed::Value("auto".into()), p)
            .key(format!("{key}-auto"))
            .on_press(move |s: &mut AppState| on_auto(s, "auto")),
    );
    for color in colors {
        let active = current == Mixed::Value((*color).into());
        let on = on.clone();
        let c = (*color).to_owned();
        r = r.child(
            swatch(format!("{key}-{color}"), p_color(color), active, p)
                .label(color.to_string())
                .on_press(move |s: &mut AppState| on(s, &c)),
        );
    }
    r
}

fn p_color(hex: &str) -> Color {
    rune::color::hex(hex).unwrap_or(Color::BLACK)
}

/// A row of small text buttons for a document enum (`Brush::ALL`, `Hand::ALL`, ...).
fn choice_row<T: Copy + PartialEq + 'static>(
    key: &'static str,
    options: &'static [T],
    label: impl Fn(T) -> &'static str,
    current: Mixed<T>,
    p: &Palette,
    on: impl Fn(&mut AppState, T) + Clone + 'static,
) -> El {
    let mut r = row().key(key).gap(3.0).flex_wrap();
    for &opt in options {
        let active = current == Mixed::Value(opt);
        let on = on.clone();
        let text_label = label(opt);
        r = r.child(
            row()
                .key(format!("{key}-{text_label}"))
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(text_label)
                .focusable(true)
                .child(text(text_label).font(type_::LABEL).color(if active {
                    p.accent
                } else {
                    p.ink
                }))
                .on_press(move |s: &mut AppState| on(s, opt)),
        );
    }
    r
}

/// A row of icon buttons (brush, fill style).
fn icon_choice_row<T: Copy + PartialEq + 'static>(
    key: &'static str,
    options: &'static [(T, &'static str, &'static str)],
    current: Mixed<T>,
    p: &Palette,
    on: impl Fn(&mut AppState, T) + Clone + 'static,
) -> El {
    let mut r = row().key(key).gap(4.0);
    for (opt, glyph, name) in options {
        let active = current == Mixed::Value(*opt);
        let on = on.clone();
        let opt = *opt;
        r = r.child(
            col()
                .key(format!("{key}-{name}"))
                .center()
                .w(32.0)
                .h(30.0)
                .radius(6.0)
                .fill(if active { p.wash } else { Color::TRANSPARENT })
                .role("button")
                .label(*name)
                .focusable(true)
                .help(*name)
                .child(icon(glyph, if active { p.accent } else { p.ink }))
                .on_press(move |s: &mut AppState| on(s, opt)),
        );
    }
    r
}

/// A track the user can click or drag anywhere along; `Phase::Up` is where the caller commits.
fn slider(
    key: &'static str,
    frac: f32,
    p: &Palette,
    on: impl Fn(&mut AppState, Phase, f32) + 'static,
) -> El {
    let frac = frac.clamp(0.0, 1.0);
    let thumb_x = frac * (TRACK_W - 14.0);
    el().key(key)
        .w(TRACK_W)
        .h(18.0)
        .focusable(true)
        .role("slider")
        .child(
            el().key(format!("{key}-rail"))
                .absolute(0.0, 7.0)
                .w(TRACK_W)
                .h(4.0)
                .radius(2.0)
                .fill(p.border),
        )
        .child(
            el().key(format!("{key}-fill"))
                .absolute(0.0, 7.0)
                .w(thumb_x + 7.0)
                .h(4.0)
                .radius(2.0)
                .fill(p.accent),
        )
        .child(
            el().key(format!("{key}-thumb"))
                .absolute(thumb_x, 2.0)
                .w(14.0)
                .h(14.0)
                .radius(7.0)
                .fill(p.panel)
                .border(2.0, p.accent),
        )
        .on_drag(move |s: &mut AppState, d: &mut rune::Drag, _tx| {
            let frac = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
            on(s, d.phase, frac);
        })
}

fn hex_field(key: &'static str, edit: &rune::TextEdit, p: &Palette, valid: bool) -> El {
    row()
        .key(key)
        .gap(4.0)
        .items_center()
        .child(text("#").font(type_::LABEL).color(p.muted))
        .child(
            text_input(edit, type_::LABEL)
                .key(format!("{key}-input"))
                .label("Hex colour")
                .single_line()
                .color(if valid { p.ink } else { p_color(DANGER) })
                .caret(p.accent, p.wash)
                .w(96.0)
                .h(26.0)
                .padding(6.0)
                .radius(6.0)
                .fill(p.wash)
                .border(1.0, if valid { p.border } else { p_color(DANGER) }),
        )
}

/// The style panel. Returns the panel element (its own `.absolute`); the caller also mounts any
/// open popover (palette-set menu) via `popover`.
pub(super) fn panel_view(root: El, s: &AppState, h: f32, p: &Palette) -> El {
    let kinds = selected_kinds(s);
    let stroke_valid = crate::scene::valid_color(&format!(
        "#{}",
        s.stroke_hex.borrow().text.trim().to_lowercase()
    ));
    let fill_valid = crate::scene::valid_color(&format!(
        "#{}",
        s.fill_hex.borrow().text.trim().to_lowercase()
    ));
    let palette_colors = s.active_palette();

    let mut body = col().key("style-body").gap(14.0).w_full();

    body = body.child(section(
        p,
        "STROKE",
        swatch_row(
            "stroke-swatches",
            palette_colors,
            s.style_value(|st| st.stroke.clone(), s.defaults.stroke.clone()),
            p,
            |s: &mut AppState, c: &str| s.set_stroke(c),
        ),
    ));

    if applies(&kinds, AREA_KINDS) || applies(&kinds, TEXT_KINDS) || kinds.is_empty() {
        body = body.child(section(
            p,
            "FILL",
            swatch_row(
                "fill-swatches",
                palette_colors,
                s.style_value(|st| st.fill.clone(), s.defaults.fill.clone()),
                p,
                |s: &mut AppState, c: &str| s.set_fill(c),
            ),
        ));
    }

    body = body.child(
        row()
            .key("hex-row")
            .gap(10.0)
            .items_center()
            .child(
                hex_field("stroke-hex", &s.stroke_hex.borrow(), p, stroke_valid)
                    .on_submit(|s: &mut AppState, _| s.apply_stroke_hex())
                    .on_edit(|s: &mut AppState| s.stroke_hex.get_mut()),
            )
            .child(
                row()
                    .key("add-palette")
                    .w(22.0)
                    .h(22.0)
                    .center()
                    .radius(6.0)
                    .border(1.0, p.border)
                    .role("button")
                    .label("Add to document palette")
                    .focusable(true)
                    .help("Add stroke colour to the document palette")
                    .child(text("+").font(type_::LABEL).color(p.ink))
                    .on_press(|s: &mut AppState| {
                        if let Mixed::Value(c) =
                            s.style_value(|st| st.stroke.clone(), s.defaults.stroke.clone())
                        {
                            s.add_document_color(&c);
                        }
                    }),
            ),
    );
    if applies(&kinds, AREA_KINDS) || applies(&kinds, TEXT_KINDS) || kinds.is_empty() {
        body = body.child(
            row().key("fill-hex-row").gap(10.0).items_center().child(
                hex_field("fill-hex", &s.fill_hex.borrow(), p, fill_valid)
                    .on_submit(|s: &mut AppState, _| s.apply_fill_hex())
                    .on_edit(|s: &mut AppState| s.fill_hex.get_mut()),
            ),
        );
    }

    if !s.recent_colors.is_empty() {
        let mut recent = row().key("recent-colors").gap(5.0).flex_wrap();
        for color in &s.recent_colors {
            let c = color.clone();
            recent = recent.child(
                swatch(format!("recent-{color}"), p_color(color), false, p)
                    .label(color.clone())
                    .on_press(move |s: &mut AppState| s.set_stroke(&c)),
            );
        }
        body = body.child(section(p, "RECENT", recent));
    }

    body = body.child(
        row()
            .key("palette-set-trigger")
            .px(8.0)
            .py(5.0)
            .radius(6.0)
            .fill(if s.popover == Some(Popover::PaletteSets) {
                p.wash
            } else {
                Color::TRANSPARENT
            })
            .role("button")
            .label("Palette")
            .focusable(true)
            .child(small(
                p,
                format!("Palette: {}", crate::app::palette::SETS[s.palette_set].name),
            ))
            .on_press(|s: &mut AppState| {
                s.popover = if s.popover == Some(Popover::PaletteSets) {
                    None
                } else {
                    Some(Popover::PaletteSets)
                };
            }),
    );

    body = body.child(section(
        p,
        "BRUSH",
        icon_choice_row(
            "brush-choice",
            &[
                (Brush::Pencil, "pen", "Pencil"),
                (Brush::Ink, "pen", "Ink"),
                (Brush::Brush, "pen", "Brush"),
                (Brush::Marker, "highlighter", "Marker"),
            ],
            s.brush_value(),
            p,
            |s: &mut AppState, b: Brush| s.set_brush(b),
        ),
    ));

    body = body.child(section(
        p,
        "HAND",
        choice_row(
            "hand-choice",
            Hand::ALL,
            Hand::name,
            s.hand_value(),
            p,
            |s: &mut AppState, h: Hand| s.set_hand(h),
        ),
    ));

    let show_area = applies(&kinds, AREA_KINDS);
    if show_area {
        let fill_style = s.style_value(|st| st.fill_style, s.defaults.fill_style);
        body = body.child(section(
            p,
            "FILL STYLE",
            icon_choice_row(
                "fill-style-choice",
                &[
                    (FillStyle::None, "fill-none", "None"),
                    (FillStyle::Solid, "fill-solid", "Solid"),
                    (FillStyle::Hatch, "fill-hatch", "Hatch"),
                    (FillStyle::Marker, "fill-marker", "Marker"),
                ],
                fill_style,
                p,
                |s: &mut AppState, f: FillStyle| s.set_fill_style(f),
            ),
        ));
        if matches!(
            fill_style,
            Mixed::Value(FillStyle::Hatch | FillStyle::Marker)
        ) {
            let angle = match s.style_value(|st| st.fill_angle.map(|a| a.to_bits()), None) {
                Mixed::Value(Some(bits)) => f32::from_bits(bits),
                _ => 0.0,
            };
            body = body.child(section(
                p,
                "HATCH ANGLE",
                slider("fill-angle-slider", angle / 180.0, p, |s, phase, frac| {
                    let degrees = frac * 180.0;
                    s.style_slider(phase, move |st| st.fill_angle = Some(degrees), |_| {});
                }),
            ));
        }
    }

    if applies(&kinds, LINE_KINDS) {
        body = body.child(section(
            p,
            "DASH",
            choice_row(
                "dash-choice",
                Dash::ALL,
                Dash::name,
                s.style_value(|st| st.dash, s.defaults.dash),
                p,
                |s, d| s.set_dash(d),
            ),
        ));
        body = body.child(section(
            p,
            "ROUTE",
            choice_row(
                "route-choice",
                Route::ALL,
                Route::name,
                s.style_value(|st| st.route, s.defaults.route),
                p,
                |s, r| s.set_route(r),
            ),
        ));
        let heads: &'static [Option<Arrowhead>] = &[
            None,
            Some(Arrowhead::Arrow),
            Some(Arrowhead::Triangle),
            Some(Arrowhead::Dot),
            Some(Arrowhead::Bar),
        ];
        let head_name = |h: Option<Arrowhead>| h.map_or("None", Arrowhead::name);
        body = body.child(section(
            p,
            "ARROW START",
            choice_row(
                "arrow-start-choice",
                heads,
                head_name,
                s.style_value(|st| st.arrow_start, s.defaults.arrow_start),
                p,
                |s, h| s.set_arrow_start(h),
            ),
        ));
        body = body.child(section(
            p,
            "ARROW END",
            choice_row(
                "arrow-end-choice",
                heads,
                head_name,
                s.style_value(|st| st.arrow_end, s.defaults.arrow_end),
                p,
                |s, h| s.set_arrow_end(h),
            ),
        ));
    }

    if show_area && applies(&kinds, AREA_KINDS) && !kinds.is_empty() {
        body = body.child(section(
            p,
            "LABEL COLOUR",
            swatch_row(
                "label-color-swatches",
                palette_colors,
                s.style_value(
                    |st| st.text_color.clone().unwrap_or_default(),
                    String::new(),
                ),
                p,
                |s: &mut AppState, c: &str| s.set_text_color(c),
            ),
        ));
    }

    if applies(&kinds, RADIUS_KINDS) {
        let radius = match s.style_value(|st| st.corner_radius.to_bits(), 12.0_f32.to_bits()) {
            Mixed::Value(bits) => f32::from_bits(bits),
            Mixed::Mixed => 0.0,
        };
        body = body.child(section(
            p,
            "CORNER RADIUS",
            slider("radius-slider", radius / 48.0, p, |s, phase, frac| {
                let radius = frac * 48.0;
                s.style_slider(phase, move |st| st.corner_radius = radius, |_| {});
            }),
        ));
    }

    if applies(&kinds, TEXT_KINDS) {
        body = body.child(section(
            p,
            "FONT",
            choice_row(
                "font-choice",
                Font::ALL,
                Font::name,
                s.style_value(|st| st.font.unwrap_or_default(), s.defaults.font),
                p,
                |s, f| s.set_font(f),
            ),
        ));
        let size = match s.style_value(
            |st| st.font_size.map(|v| v.to_bits()),
            Some(s.defaults.font_size.to_bits()),
        ) {
            Mixed::Value(Some(bits)) => f32::from_bits(bits),
            _ => 20.0,
        };
        body = body.child(section(
            p,
            "SIZE",
            slider(
                "font-size-slider",
                (size - 8.0) / 112.0,
                p,
                |s, phase, frac| {
                    let size = 8.0 + frac * 112.0;
                    s.style_slider(
                        phase,
                        move |st| st.font_size = Some(size),
                        move |d| d.font_size = size,
                    );
                },
            ),
        ));
        body = body.child(section(
            p,
            "ALIGN",
            choice_row(
                "align-choice",
                Align::ALL,
                Align::name,
                s.style_value(|st| st.align.unwrap_or_default(), s.defaults.align),
                p,
                |s, a| s.set_align(a),
            ),
        ));
        // Text colour is its stroke (see render::Theme::label); the STROKE section above
        // already edits it, so no separate control is shown here.
    }

    let opacity = match s.style_value(|st| st.opacity.to_bits(), s.defaults.opacity.to_bits()) {
        Mixed::Value(bits) => f32::from_bits(bits),
        Mixed::Mixed => 1.0,
    };
    let width = match s.style_value(|st| st.stroke_width.to_bits(), s.defaults.width.to_bits()) {
        Mixed::Value(bits) => f32::from_bits(bits),
        Mixed::Mixed => 2.0,
    };
    body = body.child(section(
        p,
        "WIDTH",
        slider("width-slider", width / 40.0, p, |s, phase, frac| {
            let width = (frac * 40.0).max(0.5);
            s.style_slider(
                phase,
                move |st| st.stroke_width = width,
                move |d| d.width = width,
            );
        }),
    ));
    body = body.child(section(
        p,
        "OPACITY",
        slider("opacity-slider", opacity, p, |s, phase, frac| {
            s.style_slider(
                phase,
                move |st| st.opacity = frac,
                move |d| d.opacity = frac,
            );
        }),
    ));

    if kinds.is_empty() {
        let paper = s.store.document.meta.paper.clone();
        let paper_colors = palette_colors;
        body = body.child(section(
            p,
            "PAPER",
            swatch_row(
                "paper-swatches",
                paper_colors,
                Mixed::Value(paper.unwrap_or_else(|| "auto".into())),
                p,
                |s: &mut AppState, c: &str| s.set_paper(Some(c)),
            ),
        ));
    }

    root.child(
        panel(p)
            .key("style-panel")
            .absolute(20.0, 130.0)
            .w(PANEL_W)
            .max_h((h - 160.0).max(260.0))
            .padding(14.0)
            .child(
                col()
                    .key("style-scroll")
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(body),
            ),
    )
}

/// The palette-set picker popover.
pub(super) fn palette_set_popover(p: &Palette) -> El {
    let mut body = col().key("palette-set-list").padding(6.0).gap(1.0);
    for (i, set) in crate::app::palette::SETS.iter().enumerate() {
        body = body.child(
            row()
                .key(format!("palette-set-{i}"))
                .px(10.0)
                .py(7.0)
                .radius(6.0)
                .role("menuitemradio")
                .label(set.name)
                .focusable(true)
                .child(text(set.name).font(type_::BODY).color(p.ink))
                .on_press(move |s: &mut AppState| {
                    s.set_palette_set(i);
                    s.popover = None;
                }),
        );
    }
    panel(p)
        .key("palette-set-popover")
        .child(body)
        .absolute(20.0, 400.0)
        .w(180.0)
}
