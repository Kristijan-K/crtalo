//! The tutorial library: a searchable wall of visual cards, each opening the tutorial's steps.
//!
//! The library owns no state. The search text, the chosen tutorial and every action live in the
//! app, which hands them in as a TextEdit and the callbacks below. That keeps the view free to
//! be built before the app has a tutorial field, and lets the tests drive it with any state.
//!
//! Layout: one centered panel, with a header, a search field, a filmstrip of category chips and a
//! scrolling card grid. A chosen tutorial replaces the grid with its steps and shortcut. Columns
//! are chosen from the panel's width (one at 420 px), and the panel itself always fits inside the
//! window with a margin.
//!
//! Each tutorial's detail page also shows a live, looping demonstration built from a real
//! Crtalo document and played back with the app's own replay engine. The demonstration is the
//! one authored for the tutorial in `tutorial_demo`; it is never replaced by the reader's own
//! canvas. Everything works offline.

use super::{Palette, button, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::tutorial_state::TutorialDemoPlayer;
use crate::assets::Assets;
use crate::geometry;
use crate::render::{self, RenderContext};
use crate::scene::Viewport;
use crate::shortcut_text::{keycap_label, shortcut_label};
use crate::tutorials::{self, Tutorial};
use rune::tok::{self, type_};
use rune::{Color, El, LineCap, Shape, TextEdit, canvas, col, el, row, text, text_input};

/// Where the browser reads and writes its search text.
pub(super) type QueryEdit = for<'a> fn(&'a mut AppState) -> &'a mut TextEdit;
/// A card was picked: remember the tutorial's stable id.
pub(super) type TutorialSelect = fn(&mut AppState, &'static str);
/// Leave a tutorial's steps for the card grid.
pub(super) type TutorialBack = fn(&mut AppState);
/// Close the library.
pub(super) type TutorialClose = fn(&mut AppState);
/// Pick a category chip, or `None` for every category.
pub(super) type TutorialCategory = fn(&mut AppState, Option<&'static str>);
/// Play or pause the selected tutorial's demonstration.
pub(super) type TutorialDemoToggle = fn(&mut AppState);
/// Start the demonstration again.
pub(super) type TutorialDemoRestart = fn(&mut AppState);

/// The looping demonstration shown beside a tutorial's steps, and the buttons that control it.
#[derive(Clone, Copy)]
pub(super) struct Demo<'a> {
    /// The playing demonstration, when the app has one. Without it the built-in drawing is shown
    /// as a still preview, which keeps the view testable and safe before a tutorial is opened.
    pub player: Option<&'a TutorialDemoPlayer>,
    pub assets: &'a Assets,
    pub toggle: TutorialDemoToggle,
    pub restart: TutorialDemoRestart,
}

/// The callbacks the browser needs. A plain function pointer can be passed for each; they are
/// copied into the card and step handlers, which capture only stable ids.
#[derive(Clone, Copy)]
struct Actions {
    query_edit: QueryEdit,
    select: TutorialSelect,
    back: TutorialBack,
    close: TutorialClose,
    category: TutorialCategory,
}

/// The whole library over the window: a shade that keeps presses off the canvas and the centered
/// panel. 'query' is the current search text, 'selected' the tutorial whose steps to show, and
/// 'category' the active chip (with 'select_category' to change it).
///
///     root.child(view::tutorial_browser::browser(
///         w, h, &p,
///         &s.tutorials.query,
///         s.tutorials.selected,
///         s.tutorials.category,
///         query_edit,
///         select_tutorial,
///         tutorial_back,
///         close_tutorials,
///         select_category,
///         demo,
///     ))
#[allow(clippy::too_many_arguments)]
pub(super) fn browser(
    w: f32,
    h: f32,
    p: &Palette,
    query: &TextEdit,
    selected: Option<&str>,
    category: Option<&str>,
    query_edit: QueryEdit,
    select: TutorialSelect,
    back: TutorialBack,
    close: TutorialClose,
    select_category: TutorialCategory,
    demo: Demo<'_>,
) -> El {
    let actions = Actions {
        query_edit,
        select,
        back,
        close,
        category: select_category,
    };
    // Leave a 12 px margin so the panel's shadow is not cut off, and never exceed a comfortable
    // reading width. Both bounds hold at the editor's smallest window (420 x 350).
    let width = 880.0_f32.min((w - 24.0).max(240.0));
    let height = 620.0_f32.min((h - 24.0).max(220.0));

    let shade = el()
        .key("tutorial-browser-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        // The library is a modal: a press outside it must not reach the drawing.
        .on_press(|_: &mut AppState| {});

    let detail = selected.and_then(tutorials::find);
    let showing_steps = detail.is_some();
    let card = panel(p)
        .key("tutorial-browser")
        .role("dialog")
        .label("Tutorial library")
        .modal_trap()
        .size(width, height)
        .padding(18.0)
        .gap(10.0);
    let card = match detail {
        Some(tutorial) => steps(card, tutorial, p, &actions, width, demo),
        None => cards(card, p, query, category, &actions, width, height),
    };
    // Escape is the one key that means the same thing everywhere: step back from a tutorial, or
    // close the library. Card and Close buttons keep their own Enter/Space behaviour.
    let card = card.on_key_preview(
        move |s: &mut AppState, ev: &rune::KeyEvent, _tx: &mut rune::Tx| {
            if !matches!(ev.key, rune::Key::Escape) {
                return false;
            }
            if showing_steps {
                (actions.back)(s);
            } else {
                (actions.close)(s);
            }
            true
        },
    );

    col()
        .key("tutorial-browser-layer")
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(shade)
        .child(super::centred(w, h, card))
}

// ---------------------------------------------------------------------------------------------
// The card grid.

/// The grid of matching tutorials, with the search field and category chips above it and a count
/// below. A typed query and a category narrow together.
fn cards(
    mut card: El,
    p: &Palette,
    query: &TextEdit,
    category: Option<&str>,
    actions: &Actions,
    width: f32,
    height: f32,
) -> El {
    let needle = query.text.trim();
    // An empty query lists the whole catalog; a typed one is ranked by the catalog's own search.
    let matched: Vec<&'static Tutorial> = if needle.is_empty() {
        tutorials::TUTORIALS.iter().collect()
    } else {
        tutorials::search(needle)
    };
    let hits: Vec<&'static Tutorial> = match category {
        Some(category) => matched
            .into_iter()
            .filter(|tutorial| tutorial.category == category)
            .collect(),
        None => matched,
    };
    let first = hits.first().map(|t| t.id);

    card = card
        .child(header(p, actions.close, width))
        .child(search_row(p, query, actions, first))
        .child(categories(p, category, actions, width))
        .child(grid(p, &hits, needle, category, actions, width))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(small(
                    p,
                    format!(
                        "{} tutorial{}",
                        hits.len(),
                        if hits.len() == 1 { "" } else { "s" }
                    ),
                ))
                .child(el().grow(1.0))
                .child(small(
                    p,
                    if width >= 560.0 {
                        "Pick a card for its steps · Esc closes"
                    } else if height >= 380.0 {
                        "Pick a card for its steps"
                    } else {
                        "Esc closes"
                    },
                )),
        );

    card
}

/// Category chips under the search field: wraps cleanly on desktop widths so every category is
/// visible at once, and falls back to a horizontal filmstrip on narrow windows so the card grid
/// keeps its height.
fn categories(p: &Palette, active: Option<&str>, actions: &Actions, width: f32) -> El {
    let wrap = width >= 560.0;
    let mut rail = row()
        .key("tutorial-chips")
        .items_center()
        .gap(6.0);
    if wrap {
        rail = rail.w_full().flex_wrap();
    }
    rail = rail.child(chip(
        p,
        "All",
        active.is_none(),
        "tutorial-category-all".into(),
        actions,
        None,
    ));
    for category in tutorials::CATEGORIES {
        let picked = active == Some(*category);
        rail = rail.child(chip(
            p,
            category,
            picked,
            format!("tutorial-category-{}", slug(category)),
            actions,
            Some(category),
        ));
    }
    let container = row().key("tutorial-chips-rail").w_full();
    if wrap {
        container.child(rail)
    } else {
        container.scroll_x().scroll_edge_fade(12.0).child(rail)
    }
}

/// One category chip. Pressing the active one goes back to every category, like a filter toggle.
fn chip(
    p: &Palette,
    label: &str,
    active: bool,
    key: String,
    actions: &Actions,
    category: Option<&'static str>,
) -> El {
    let select = actions.category;
    col()
        .key(key)
        .center()
        .px(10.0)
        .py(5.0)
        .radius(99.0)
        .fill(if active {
            p.accent.alpha(if p.dark { 0.26 } else { 0.14 })
        } else {
            p.wash
        })
        .border(
            1.0,
            if active {
                p.accent.alpha(0.65)
            } else {
                p.border
            },
        )
        .role("button")
        .label(if active {
            format!("{label} — showing this category")
        } else {
            format!("Show {label}")
        })
        .focusable(true)
        .on_press(move |s: &mut AppState| select(s, if active { None } else { category }))
        .child(
            text(label)
                .font(type_::LABEL)
                .color(if active { p.accent } else { p.muted })
                .max_lines(1),
        )
}

/// A stable key suffix for a category: "Drawing & ink" becomes "drawing-ink".
fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn header(p: &Palette, close: TutorialClose, width: f32) -> El {
    row()
        .w_full()
        .center_y()
        .gap(10.0)
        .child(brand_tile(p))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(small(p, "TUTORIAL LIBRARY"))
                .child(
                    title(
                        p,
                        if width >= 560.0 {
                            "Find a walkthrough"
                        } else {
                            "Tutorials"
                        },
                    )
                    .truncate(),
                ),
        )
        .child(
            button(p, "Close", false)
                .key("tutorial-close")
                .on_press(move |s: &mut AppState| close(s)),
        )
}

/// A small stack of coloured cards: the library's own preview, drawn rather than an icon font.
fn brand_tile(p: &Palette) -> El {
    col()
        .center()
        .w(34.0)
        .h(34.0)
        .radius(9.0)
        .fill(p.accent.alpha(if p.dark { 0.20 } else { 0.10 }))
        .child(
            canvas(
                Shape::new()
                    .view_box(24.0, 24.0)
                    .rounded_rect([3.5, 7.0, 12.0, 13.0], 2.0, p.accent.alpha(0.55))
                    .rounded_rect([7.5, 5.0, 12.0, 13.0], 2.0, p.accent.alpha(0.75))
                    .rounded_rect([11.5, 3.0, 9.0, 13.0], 2.0, p.accent),
            )
            .size(20.0, 20.0),
        )
}

/// The search field, its magnifier, and a Clear button once there is something to clear.
fn search_row(p: &Palette, query: &TextEdit, actions: &Actions, first: Option<&'static str>) -> El {
    let edit = actions.query_edit;
    let select = actions.select;
    let mut field = text_input(query, type_::BODY)
        .key("tutorial-search")
        .label("Search tutorials")
        .single_line()
        .autofocus()
        .on_edit(edit)
        .placeholder("Search tools, shortcuts, or features…", p.muted)
        .caret(p.accent, p.wash)
        .color(p.ink)
        .grow(1.0)
        .min_w(0.0)
        .h(36.0)
        .padding(8.0)
        .radius(8.0)
        .fill(p.wash);
    // Return in the field opens the first match, so the whole library is reachable from the keys.
    if let Some(id) = first {
        field = field.on_submit(move |s: &mut AppState, _tx: &mut rune::Tx| select(s, id));
    }
    let mut line = row()
        .key("tutorial-search-row")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            col()
                .center()
                .w(32.0)
                .h(32.0)
                .radius(8.0)
                .fill(p.accent.alpha(if p.dark { 0.20 } else { 0.10 }))
                .child(magnifier(p.accent)),
        )
        .child(field);
    if !query.text.is_empty() {
        line = line.child(
            button(p, "Clear", false)
                .key("tutorial-search-clear")
                .on_press(move |s: &mut AppState| edit(s).replace_text("")),
        );
    }
    line
}

/// A magnifier drawn on the same 24 x 24 grid as the toolbar's icons.
fn magnifier(color: Color) -> El {
    let lens: Vec<[f32; 2]> = (0..20)
        .map(|i| {
            let t = i as f32 / 20.0 * std::f32::consts::TAU;
            [10.0 + t.cos() * 5.6, 10.0 + t.sin() * 5.6]
        })
        .collect();
    canvas(
        Shape::new()
            .view_box(24.0, 24.0)
            .stroke_with(lens, true, 1.8, LineCap::Round, color)
            .line([14.6, 14.6], [19.5, 19.5], 1.8, LineCap::Round, color),
    )
    .size(17.0, 17.0)
}

/// The scrolling wall of cards, laid out in as many columns as the panel can hold.
fn grid(
    p: &Palette,
    hits: &[&'static Tutorial],
    needle: &str,
    category: Option<&str>,
    actions: &Actions,
    width: f32,
) -> El {
    let inner = (width - 36.0).max(0.0);
    let columns = if inner >= 740.0 {
        3
    } else if inner >= 470.0 {
        2
    } else {
        1
    };
    let gap = 10.0;
    let card_width = ((inner - gap * (columns - 1) as f32) / columns as f32).max(60.0);

    let body = if hits.is_empty() {
        empty(p, inner, needle, category, actions)
    } else {
        let mut wall = col().key("tutorial-cards").w_full().gap(gap);
        for chunk in hits.chunks(columns) {
            let mut line = row().w_full().gap(gap).items_start();
            for tutorial in chunk {
                line = line.child(card(p, tutorial, actions, card_width));
            }
            // Keep the last row's cards as wide as every other row's.
            for _ in chunk.len()..columns {
                line = line.child(el().w(card_width).h(1.0));
            }
            wall = wall.child(line);
        }
        wall
    };
    scroll_body("tutorial-scroll", body).grow(1.0).min_h(0.0)
}

/// One visual card: a coloured glyph tile, a title that wraps to two lines, its category, a
/// compact shortcut badge when it has one, and a two-line summary. No hover tooltip: the card
/// already says everything, so a second floating copy of it would only cover its neighbours.
fn card(p: &Palette, t: &Tutorial, actions: &Actions, width: f32) -> El {
    let tint = tint(t.category, p);
    let glyph = glyph(t);
    let select = actions.select;
    let id = t.id;
    let mut head = row()
        .w_full()
        .items_start()
        .gap(9.0)
        .child(
            col()
                .center()
                .w(34.0)
                .h(34.0)
                .radius(9.0)
                .fill(tint.alpha(if p.dark { 0.24 } else { 0.13 }))
                .child(super::toolbar::icon(glyph, tint)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(plain(t.title))
                        .font(tok::TextStyle::new(13.0, 600.0))
                        .color(p.ink)
                        .wrap()
                        .max_lines(2),
                )
                .child(
                    text(t.category.to_uppercase())
                        .font(type_::LABEL)
                        .color(tint)
                        .max_lines(1),
                ),
        );
    if !t.shortcut.is_empty() {
        let badge = compact_shortcut(t.shortcut);
        head = head.child(
            row()
                .key(format!("tutorial-card-shortcut-{}", t.id))
                .center()
                .px(5.0)
                .py(2.0)
                .radius(5.0)
                .fill(p.panel)
                .border(1.0, p.border)
                .child(
                    text(badge.clone())
                        .font(tok::TextStyle::new(10.5, 600.0).mono())
                        .color(p.muted)
                        .max_lines(1),
                ),
        );
    }
    let mut label = format!("{}. {}", t.title, plain(t.summary));
    if !t.shortcut.is_empty() {
        label.push_str(&format!(". Shortcut {}", compact_shortcut(t.shortcut)));
    }
    col()
        .key(format!("tutorial-card-{}", t.id))
        .w(width)
        .h(112.0)
        .padding(12.0)
        .gap(7.0)
        .radius(10.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .role("button")
        .label(label)
        .focusable(true)
        .on_press(move |s: &mut AppState| select(s, id))
        .child(head)
        .child(
            text(plain(t.summary))
                .font(type_::LABEL)
                .color(p.muted)
                .wrap()
                .max_lines(2),
        )
}

/// The first run of a shortcut, short enough for a corner badge: "D / P" stays "D/P",
/// "Ctrl+O / Ctrl+S" reads "Ctrl+O" on the card and the full list in the tutorial.
fn compact_shortcut(shortcut: &str) -> String {
    let head = shortcut.split(" or ").next().unwrap_or(shortcut).trim();
    let parts: Vec<&str> = head
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return String::new();
    }
    let short = if parts.iter().all(|part| part.chars().count() <= 3) {
        parts.join("/")
    } else {
        parts[0].to_owned()
    };
    shortcut_label(&short).into_owned()
}

/// What an empty result says. When a category is hiding matches, it offers the one press that
/// shows every category again, so a filter never feels like a dead end.
fn empty(p: &Palette, inner: f32, needle: &str, category: Option<&str>, actions: &Actions) -> El {
    let select = actions.category;
    let has_query = !needle.is_empty();
    let heading = match (category, has_query) {
        (Some(category), true) => format!("Nothing in {category} matches that search"),
        (Some(category), false) => format!("{category} has no tutorials yet"),
        (None, true) => "No tutorial matches that search".to_owned(),
        (None, false) => "No tutorials yet".to_owned(),
    };
    let mut body = col()
        .key("tutorial-empty")
        .w_full()
        .min_h(140.0)
        .center()
        .gap(8.0)
        .padding(12.0)
        .child(
            col()
                .center()
                .w(40.0)
                .h(40.0)
                .radius(12.0)
                .fill(p.wash)
                .child(magnifier(p.muted)),
        )
        .child(
            text(heading)
                .font(tok::TextStyle::new(14.0, 600.0))
                .color(p.ink)
                .wrap()
                .max_lines(2),
        )
        .child(
            text(if has_query {
                "Try a feature, a tool name or a key like export, shape or timeline."
            } else {
                "Pick another category to keep browsing."
            })
            .font(type_::LABEL)
            .color(p.muted)
            .wrap()
            .max_lines(2)
            .w(inner.min(360.0)),
        );
    if category.is_some() {
        body = body.child(
            button(p, "Show all categories", false)
                .key("tutorial-empty-all")
                .on_press(move |s: &mut AppState| select(s, None)),
        );
    }
    body
}

// ---------------------------------------------------------------------------------------------
// One tutorial's steps.

fn steps(
    mut card: El,
    t: &Tutorial,
    p: &Palette,
    actions: &Actions,
    width: f32,
    demo: Demo<'_>,
) -> El {
    let tint = tint(t.category, p);
    let back = actions.back;
    let close = actions.close;
    let glyph = glyph(t);

    let mut header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            button(p, "‹ Back", false)
                .key("tutorial-back")
                .on_press(move |s: &mut AppState| back(s)),
        )
        .child(el().grow(1.0));
    if crate::app::guide::tutorial_walkthrough(t.id).is_some() {
        let card_id = t.id;
        let guide = button(p, "Guide me", true)
            .key("tutorial-guide")
            .label(format!("Guide me through {}", plain(t.title)))
            .on_press(move |s: &mut AppState| {
                s.start_tutorial_tour(card_id);
            });
        // Card-id and legacy files keys wrap the one button, so tests and the accessible
        // tree can find the walkthrough by either the card or the generic control.
        let mut wrapped = row()
            .key(format!("tutorial-guide-{}", t.id))
            .items_center()
            .child(guide);
        if t.id == "open-save-start" {
            wrapped = row()
                .key("tutorial-guide-files")
                .items_center()
                .child(wrapped);
        }
        header = header.child(wrapped);
    }
    card = card.child(
        header.child(
            button(p, "Close", false)
                .key("tutorial-close")
                .on_press(move |s: &mut AppState| close(s)),
        ),
    );
    card = card.child(
        col()
            .w_full()
            .gap(1.0)
            .child(
                text(t.category.to_uppercase())
                    .font(type_::LABEL)
                    .color(tint)
                    .truncate(),
            )
            .child(
                text(plain(t.title))
                    .font(tok::TextStyle::new(20.0, 650.0))
                    .color(p.ink)
                    .wrap()
                    .max_lines(2),
            ),
    );

    let mut hero_text = col().grow(1.0).min_w(0.0).gap(8.0).child(
        text(plain(t.summary))
            .font(type_::BODY)
            .color(p.ink)
            .wrap()
            .max_lines(3),
    );
    // A tutorial without a shortcut simply has no key row: no "No keyboard shortcut" filler.
    if !t.shortcut.is_empty() {
        hero_text = hero_text.child(shortcut(p, t.shortcut));
    }
    let hero = row()
        .w_full()
        .items_start()
        .gap(12.0)
        .padding(12.0)
        .radius(10.0)
        .fill(p.wash)
        .child(
            col()
                .center()
                .w(46.0)
                .h(46.0)
                .radius(12.0)
                .fill(tint.alpha(if p.dark { 0.24 } else { 0.13 }))
                .child(canvas_icon(glyph, tint, 24.0)),
        )
        .child(hero_text);

    let mut list = col()
        .key("tutorial-steps")
        .role("list")
        .label(format!("{} steps", t.steps.len()))
        .w_full()
        .gap(8.0)
        .child(small(p, "STEPS"));
    if t.steps.is_empty() {
        list = list.child(
            text("This tutorial's steps are still being written.")
                .font(type_::BODY)
                .color(p.muted)
                .wrap(),
        );
    } else {
        for (i, step) in t.steps.iter().enumerate() {
            list = list.child(
                row()
                    .key(format!("tutorial-step-{i}"))
                    .role("listitem")
                    .label(format!("Step {}. {}", i + 1, plain(step)))
                    .w_full()
                    .items_start()
                    .gap(10.0)
                    .py(5.0)
                    .px(2.0)
                    .child(
                        col()
                            .center()
                            .w(22.0)
                            .h(22.0)
                            .radius(11.0)
                            .fill(tint.alpha(if p.dark { 0.26 } else { 0.15 }))
                            .child(
                                text((i + 1).to_string())
                                    .font(tok::TextStyle::new(11.5, 650.0))
                                    .color(tint),
                            ),
                    )
                    .child(
                        text(plain(step))
                            .font(type_::BODY)
                            .color(p.ink)
                            .wrap()
                            .grow(1.0)
                            .min_w(0.0),
                    ),
            );
        }
    }

    // A wide panel puts the live demo beside the written steps; a narrow one stacks it between
    // the summary and the list, so both stay inside the scrolling body.
    let body = if width >= 600.0 {
        let demo_width = (width * 0.34).clamp(220.0, 300.0);
        row()
            .w_full()
            .items_start()
            .gap(16.0)
            .child(col().grow(1.0).min_w(0.0).gap(10.0).child(hero).child(list))
            .child(demo_card(t, p, demo, demo_width))
    } else {
        let demo_width = (width - 36.0).max(200.0);
        col()
            .w_full()
            .gap(10.0)
            .child(hero)
            .child(demo_card(t, p, demo, demo_width))
            .child(list)
    };
    card.child(
        col()
            .key("tutorial-details")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(scroll_body("tutorial-scroll", body).grow(1.0).min_h(0.0)),
    )
    .child(small(
        p,
        if width >= 560.0 {
            "Esc goes back · Close returns to the drawing"
        } else {
            "Esc goes back"
        },
    ))
}

/// The looping demonstration: a live mini canvas, its progress and playback controls.
fn demo_card(t: &Tutorial, p: &Palette, demo: Demo<'_>, width: f32) -> El {
    let (id, frame, progress, playing, elapsed, duration, dark) = match demo.player {
        Some(player) => (
            player.tutorial_id,
            player.frame.clone(),
            player.progress(),
            player.playing,
            player.elapsed(),
            player.duration,
            player.dark,
        ),
        None => (
            t.id,
            crate::tutorial_demo::demo_document(t.id),
            1.0,
            false,
            0.0,
            0.0,
            p.dark,
        ),
    };
    let inner = (width - 16.0).max(60.0);
    let preview_height = (inner * 0.55).clamp(96.0, 190.0);
    let label = "DEMO PREVIEW";
    let time = if duration > 0.0 {
        format!("{} / {} · loop", clock(elapsed), clock(duration))
    } else {
        "loop".to_owned()
    };

    let toggle = demo.toggle;
    let restart = demo.restart;

    let controls = row()
        .key("tutorial-demo-controls")
        .w_full()
        .items_center()
        .gap(5.0)
        .flex_wrap()
        .child(
            button(p, if playing { "Pause" } else { "Play" }, false)
                .key("tutorial-demo-toggle")
                .on_press(move |s: &mut AppState| toggle(s)),
        )
        .child(
            button(p, "Replay", false)
                .key("tutorial-demo-restart")
                .on_press(move |s: &mut AppState| restart(s)),
        );

    let fill_width = (inner * progress).max(if progress > 0.0 { 2.0 } else { 0.0 });

    col()
        .key("tutorial-demo")
        .w(width)
        .padding(8.0)
        .gap(7.0)
        .radius(10.0)
        .fill(p.wash)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(small(p, label))
                .child(el().grow(1.0))
                .child(small(p, time)),
        )
        .child(preview(
            &frame,
            id,
            p,
            dark,
            demo.assets,
            inner,
            preview_height,
        ))
        .child(
            col()
                .key("tutorial-demo-progress")
                .w_full()
                .h(5.0)
                .radius(3.0)
                .fill(p.border)
                .child(el().w(fill_width).h(5.0).radius(3.0).fill(p.accent)),
        )
        .child(controls)
}

/// The drawing at the current replay moment, fitted cleanly inside a clipped rounded box.
fn preview(
    frame: &crate::scene::Document,
    id: &str,
    p: &Palette,
    dark: bool,
    assets: &Assets,
    width: f32,
    height: f32,
) -> El {
    let pad = 10.0;
    let mut document = frame.clone();
    let mut viewport = Viewport::default();
    if let Some(b) = geometry::content_bounds(&document, |_| true) {
        let bw = (b[2] - b[0]).max(1.0);
        let bh = (b[3] - b[1]).max(1.0);
        let zoom = ((width - pad * 2.0) / bw)
            .min((height - pad * 2.0) / bh)
            .clamp(0.01, 2.0);
        viewport.zoom = zoom;
        viewport.pan_x = pad + (width - bw * zoom) / 2.0 - b[0] * zoom;
        viewport.pan_y = pad + (height - bh * zoom) / 2.0 - b[1] * zoom;
    }
    document.viewport = viewport.clone();
    let context = RenderContext::new(&viewport, [width, height], dark, assets);
    let layer = render::document(
        el().key(format!("tutorial-demo-canvas-{id}"))
            .absolute(0.0, 0.0)
            .size(width, height),
        &document,
        &context,
    );
    col()
        .key("tutorial-demo-preview")
        .w_full()
        .h(height)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .child(layer)
}

/// Seconds as m:ss, so a short loop fits the card's top row.
fn clock(seconds: f32) -> String {
    let total = seconds.max(0.0).round() as u32;
    format!("{}:{:02}", total / 60, total % 60)
}

/// A shortcut split into keycaps: Ctrl+Shift+Z reads as three keys, not one run of text. The
/// caller only draws it for a real shortcut, so an empty one never becomes a filler sentence.
fn shortcut(p: &Palette, shortcut: &str) -> El {
    let parts: Vec<&str> = shortcut
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return el();
    }
    let mut keys = row().key("tutorial-shortcut").center_y().gap(4.0);
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            keys = keys.child(small(p, "+"));
        }
        keys = keys.child(
            col()
                .px(6.0)
                .py(2.0)
                .radius(5.0)
                .fill(p.panel)
                .border(1.0, p.border)
                .child(
                    text(keycap_label(part).into_owned())
                        .font(tok::TextStyle::new(11.5, 600.0).mono())
                        .color(p.ink),
                ),
        );
    }
    keys
}

// ---------------------------------------------------------------------------------------------
// Category colours and glyphs.

/// A colour per kind of feature, so a wall of cards reads as groups before the titles are read.
/// The dark variants are lighter: the same hue has to carry on a dark wash.
fn tint(category: &str, p: &Palette) -> Color {
    let c = category.to_lowercase();
    let pick = |light: &str, dark: &str| {
        rune::color::hex(if p.dark { dark } else { light }).unwrap_or(p.accent)
    };
    if c.contains("draw") || c.contains("ink") || c.contains("brush") || c.contains("pen") {
        pick("#d9480f", "#ffa94d")
    } else if c.contains("diagram") || c.contains("shape") || c.contains("connect") {
        pick("#1971c2", "#74c0fc")
    } else if c.contains("text") || c.contains("content") || c.contains("write") {
        pick("#0b7285", "#66d9e8")
    } else if c.contains("layout") || c.contains("canvas") || c.contains("view") {
        pick("#2b8a3e", "#8ce99a")
    } else if c.contains("file") || c.contains("export") || c.contains("share") {
        pick("#6741d9", "#b197fc")
    } else if c.contains("ai") || c.contains("assist") || c.contains("generate") {
        pick("#c2255c", "#faa2c1")
    } else if c.contains("style")
        || c.contains("theme")
        || c.contains("colour")
        || c.contains("color")
    {
        pick("#e67700", "#ffd43b")
    } else if c.contains("chart") || c.contains("timeline") || c.contains("data") {
        pick("#5f3dc4", "#d0bfff")
    } else {
        p.accent
    }
}

/// The toolbar icons this view may ask for, so a catalogued name always draws something.
const GLYPHS: &[&str] = &[
    "select",
    "hand",
    "pen",
    "highlighter",
    "eraser",
    "rect",
    "ellipse",
    "callout",
    "pin",
    "diamond",
    "line",
    "arrow",
    "text",
    "sticky",
    "frame",
    "image",
    "stamps",
    "code",
    "ui",
    "scene",
    "region",
    "more",
    "fill-solid",
    "lock",
    "eye",
];

/// The catalog's icon when it is one of the toolbar's, else a glyph for its category.
fn glyph(t: &Tutorial) -> &'static str {
    if GLYPHS.contains(&t.icon) {
        t.icon
    } else {
        category_glyph(t.category)
    }
}

fn category_glyph(category: &str) -> &'static str {
    let c = category.to_lowercase();
    if c.contains("diagram") || c.contains("shape") {
        "rect"
    } else if c.contains("text") || c.contains("content") {
        "text"
    } else if c.contains("share") {
        "arrow"
    } else if c.contains("file") || c.contains("export") {
        "image"
    } else if c.contains("canvas") || c.contains("layout") {
        "frame"
    } else if c.contains("ai") || c.contains("assist") {
        "more"
    } else if c.contains("style") || c.contains("theme") {
        "fill-solid"
    } else if c.contains("chart") || c.contains("timeline") {
        "line"
    } else {
        "pen"
    }
}

/// The catalog writes paths and commands in Markdown backticks for the repository index. The
/// card draws plain text, so it drops the markers rather than showing them literally.
fn plain(s: &str) -> String {
    shortcut_label(&s.replace('`', "")).into_owned()
}

/// A toolbar icon at a larger size for the tutorial's hero tile.
fn canvas_icon(name: &str, color: Color, size: f32) -> El {
    super::toolbar::icon(name, color).size(size, size)
}

// ---------------------------------------------------------------------------------------------
// Tests. They render the component on its own, with AppState's scratch text and id as probes:
// the app's real tutorial fields are the parent's to add when it hooks the browser in.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;
    use crate::themes::Chrome;
    use rune::{Cx, Env, Runtime};

    fn palette() -> Palette {
        Palette::from_chrome(&Chrome::crtalo(false))
    }

    fn dark_palette() -> Palette {
        Palette::from_chrome(&Chrome::crtalo(true))
    }

    fn query_edit(s: &mut AppState) -> &mut TextEdit {
        &mut s.edit
    }

    fn select(s: &mut AppState, id: &'static str) {
        s.edit_id = Some(id.to_owned());
    }

    fn back(s: &mut AppState) {
        s.edit_id = Some("back".to_owned());
    }

    fn close(s: &mut AppState) {
        s.edit_id = Some("close".to_owned());
    }

    fn category(s: &mut AppState, picked: Option<&'static str>) {
        s.edit_id = picked.map(str::to_owned);
    }

    fn demo_noop(_: &mut AppState) {}

    fn demo_of(s: &AppState) -> Demo<'_> {
        Demo {
            player: None,
            assets: &s.assets,
            toggle: demo_noop,
            restart: demo_noop,
        }
    }

    /// A view of a chosen tutorial that renders the app's real demo player, so playback state and
    /// the two-column detail layout are exercised together.
    fn played_details(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        let player = s
            .tutorials
            .demo
            .as_ref()
            .expect("an opened tutorial has a demo");
        let demo = Demo {
            player: Some(player),
            ..demo_of(s)
        };
        browser(
            1200.0,
            800.0,
            &palette(),
            &s.edit,
            s.tutorials.selected,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo,
        )
    }

    fn played_small(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        let player = s
            .tutorials
            .demo
            .as_ref()
            .expect("an opened tutorial has a demo");
        let demo = Demo {
            player: Some(player),
            ..demo_of(s)
        };
        browser(
            420.0,
            350.0,
            &palette(),
            &s.edit,
            s.tutorials.selected,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo,
        )
    }

    fn grid_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        browser(
            1200.0,
            800.0,
            &palette(),
            &s.edit,
            None,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    fn drawing_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        browser(
            1200.0,
            800.0,
            &palette(),
            &s.edit,
            None,
            Some("Drawing & ink"),
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    fn dark_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        browser(
            1200.0,
            800.0,
            &dark_palette(),
            &s.edit,
            None,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    #[test]
    fn the_library_draws_on_a_dark_window_too() {
        let Some(first) = crate::tutorials::TUTORIALS.first() else {
            return;
        };
        let rt = render(state(), dark_view, 1200.0, 800.0);
        assert!(has(&rt, "tutorial-browser"));
        assert!(has(&rt, "tutorial-search"));
        assert!(has(&rt, &format!("tutorial-card-{}", first.id)));
    }

    fn maybe_played_details(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        let demo = Demo {
            player: s.tutorials.demo.as_ref(),
            ..demo_of(s)
        };
        browser(
            1200.0,
            800.0,
            &palette(),
            &s.edit,
            s.tutorials.selected,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo,
        )
    }

    fn small_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        browser(
            420.0,
            350.0,
            &palette(),
            &s.edit,
            None,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    fn small_details(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        browser(
            420.0,
            350.0,
            &palette(),
            &s.edit,
            Some(crate::tutorials::TUTORIALS[0].id),
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    fn details_view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        browser(
            1200.0,
            800.0,
            &palette(),
            &s.edit,
            Some(crate::tutorials::TUTORIALS[0].id),
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    fn plain_details(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        let id = crate::tutorials::TUTORIALS
            .iter()
            .find(|t| t.shortcut.is_empty())
            .map(|t| t.id);
        browser(
            1200.0,
            800.0,
            &palette(),
            &s.edit,
            id,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    fn shortcut_details(s: &AppState, _cx: &mut Cx<AppState>) -> El {
        let id = crate::tutorials::TUTORIALS
            .iter()
            .find(|t| !t.shortcut.is_empty())
            .map(|t| t.id);
        browser(
            1200.0,
            800.0,
            &palette(),
            &s.edit,
            id,
            None,
            query_edit,
            select,
            back,
            close,
            category,
            demo_of(s),
        )
    }

    fn render(
        s: AppState,
        view: fn(&AppState, &mut Cx<AppState>) -> El,
        w: f32,
        h: f32,
    ) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            view,
            (w, h),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt
    }

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn element(rt: &Runtime<AppState>, key: &str) -> rune::runtime::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
    }

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        element(rt, key).rect
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect_of(rt, key);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    fn escape() -> rune::KeyEvent {
        rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        }
    }

    fn inside(outer: [f32; 4], inner: [f32; 4]) -> bool {
        inner[0] >= outer[0] - 0.5
            && inner[1] >= outer[1] - 0.5
            && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
            && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
    }

    #[test]
    fn the_grid_is_a_wall_of_visual_buttons_and_a_card_selects_its_tutorial() {
        let Some(first) = crate::tutorials::TUTORIALS.first() else {
            return;
        };
        let mut rt = render(state(), grid_view, 1200.0, 800.0);
        for key in [
            "tutorial-browser",
            "tutorial-search",
            "tutorial-cards",
            "tutorial-scroll",
            "tutorial-close",
        ] {
            assert!(has(&rt, key), "{key} is missing");
        }
        let card_key = format!("tutorial-card-{}", first.id);
        let card = element(&rt, &card_key);
        assert_eq!(card.role, "button");
        assert!(card.focusable, "a card is reachable from the keyboard");
        assert!(
            card.label.as_deref().unwrap_or("").contains(first.title),
            "the card's label names its tutorial: {:?}",
            card.label
        );
        assert!(inside(rect_of(&rt, "tutorial-browser"), card.rect));

        click(&mut rt, &card_key);
        assert_eq!(rt.state.edit_id.as_deref(), Some(first.id));
    }

    #[test]
    fn a_card_shows_the_tutorials_real_steps_its_shortcut_and_a_way_back() {
        let Some(first) = crate::tutorials::TUTORIALS.first() else {
            return;
        };
        let rt = render(state(), details_view, 1200.0, 800.0);
        for key in [
            "tutorial-browser",
            "tutorial-details",
            "tutorial-steps",
            "tutorial-back",
            "tutorial-close",
        ] {
            assert!(has(&rt, key), "{key} is missing");
        }
        assert!(has(&rt, "tutorial-step-0") || first.steps.is_empty());
        if let Some(step) = first.steps.first() {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some(plain(step).as_str())),
                "the first step is drawn: {step}"
            );
        }
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(first.title)),
            "the tutorial's title is drawn"
        );
    }

    #[test]
    fn back_and_close_are_buttons_with_keys() {
        let Some(_) = crate::tutorials::TUTORIALS.first() else {
            return;
        };
        let mut rt = render(state(), details_view, 1200.0, 800.0);
        for key in ["tutorial-back", "tutorial-close"] {
            let e = element(&rt, key);
            assert_eq!(e.role, "button");
            assert!(e.focusable);
        }
        click(&mut rt, "tutorial-back");
        assert_eq!(rt.state.edit_id.as_deref(), Some("back"));
    }

    #[test]
    fn escape_steps_back_from_details_and_closes_the_grid() {
        if crate::tutorials::TUTORIALS.is_empty() {
            return;
        }
        let mut rt = render(state(), details_view, 1200.0, 800.0);
        rt.key(escape());
        rt.frame(0.02);
        assert_eq!(rt.state.edit_id.as_deref(), Some("back"));

        let mut rt = render(state(), grid_view, 1200.0, 800.0);
        rt.key(escape());
        rt.frame(0.02);
        assert_eq!(rt.state.edit_id.as_deref(), Some("close"));
    }

    #[test]
    fn a_search_with_no_matches_explains_itself_instead_of_showing_a_bare_list() {
        let mut s = state();
        s.edit = TextEdit::new("zzzz-no-such-tutorial");
        let rt = render(s, grid_view, 1200.0, 800.0);
        assert!(has(&rt, "tutorial-empty"));
        assert!(has(&rt, "tutorial-search-clear"));
        assert!(
            !rt.elements().iter().any(|e| e
                .key
                .as_deref()
                .is_some_and(|k| k.starts_with("tutorial-card-"))),
            "no stale cards remain under the empty state"
        );
    }

    #[test]
    fn a_category_filter_lists_only_that_categorys_cards() {
        let rt = render(state(), drawing_view, 1200.0, 800.0);
        assert!(has(&rt, "tutorial-chips"));
        assert!(has(&rt, "tutorial-category-all"));
        let mut shown = 0;
        for e in rt.elements() {
            let Some(id) = e
                .key
                .as_deref()
                .and_then(|k| k.strip_prefix("tutorial-card-"))
            else {
                continue;
            };
            if id == "s" || id.starts_with("shortcut-") {
                continue;
            }
            let tutorial = crate::tutorials::find(id)
                .unwrap_or_else(|| panic!("{id} is not a catalogued tutorial"));
            assert_eq!(
                tutorial.category, "Drawing & ink",
                "{id} belongs to another category"
            );
            shown += 1;
        }
        assert_eq!(
            shown,
            crate::tutorials::in_category("Drawing & ink").len(),
            "the whole category is shown, and nothing else"
        );
    }

    #[test]
    fn a_search_and_a_category_narrow_together() {
        let mut s = state();
        s.edit = TextEdit::new("pen");
        let rt = render(s, drawing_view, 1200.0, 800.0);
        let matches = crate::tutorials::search("pen");
        let mut shown = 0;
        for e in rt.elements() {
            let Some(id) = e
                .key
                .as_deref()
                .and_then(|k| k.strip_prefix("tutorial-card-"))
            else {
                continue;
            };
            if id == "s" || id.starts_with("shortcut-") {
                continue;
            }
            let tutorial = crate::tutorials::find(id).expect("a catalogued card");
            assert_eq!(tutorial.category, "Drawing & ink");
            assert!(
                matches.iter().any(|hit| hit.id == tutorial.id),
                "{id} does not match the search"
            );
            shown += 1;
        }
        assert!(shown >= 1, "the Pen tutorial is in Drawing & ink");
    }

    #[test]
    fn a_chip_press_reports_its_category() {
        let mut rt = render(state(), grid_view, 1200.0, 800.0);
        click(&mut rt, "tutorial-category-drawing-ink");
        assert_eq!(rt.state.edit_id.as_deref(), Some("Drawing & ink"));
    }

    #[test]
    fn an_empty_category_offers_a_way_back_to_every_category() {
        let mut s = state();
        s.edit = TextEdit::new("zzzz-no-such-tutorial");
        let mut rt = render(s, drawing_view, 1200.0, 800.0);
        assert!(has(&rt, "tutorial-empty"));
        assert!(has(&rt, "tutorial-empty-all"));
        click(&mut rt, "tutorial-empty-all");
        assert_eq!(rt.state.edit_id, None);
    }

    #[test]
    fn cards_badge_real_shortcuts_and_leave_shortcutless_ones_clean() {
        let with = crate::tutorials::TUTORIALS
            .iter()
            .find(|t| !t.shortcut.is_empty())
            .expect("a catalogued shortcut");
        let without = crate::tutorials::TUTORIALS
            .iter()
            .find(|t| t.shortcut.is_empty())
            .expect("a card without a shortcut");
        let rt = render(state(), grid_view, 1200.0, 800.0);
        let badge = format!("tutorial-card-shortcut-{}", with.id);
        assert!(has(&rt, &badge), "the shortcut badge is on the card");
        assert!(
            inside(
                rect_of(&rt, &format!("tutorial-card-{}", with.id)),
                rect_of(&rt, &badge)
            ),
            "the badge sits inside its card"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(compact_shortcut(with.shortcut).as_str())),
            "the badge reads the compact shortcut"
        );
        assert!(
            !has(&rt, &format!("tutorial-card-shortcut-{}", without.id)),
            "a card without a shortcut has no badge"
        );
    }

    #[test]
    fn card_titles_draw_whole_instead_of_truncating() {
        let Some(first) = crate::tutorials::TUTORIALS.first() else {
            return;
        };
        let rt = render(state(), grid_view, 1200.0, 800.0);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(plain(first.title).as_str())),
            "the full title is drawn: {}",
            first.title
        );
    }

    #[test]
    fn a_tutorial_without_a_shortcut_omits_the_key_row_instead_of_filling_it() {
        let rt = render(state(), plain_details, 1200.0, 800.0);
        assert!(has(&rt, "tutorial-details"));
        assert!(!has(&rt, "tutorial-shortcut"));
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("No keyboard shortcut")),
            "no filler sentence stands in for a missing shortcut"
        );

        let rt = render(state(), shortcut_details, 1200.0, 800.0);
        assert!(has(&rt, "tutorial-details"));
        assert!(has(&rt, "tutorial-shortcut"));
    }

    #[test]
    fn clearing_the_search_uses_the_provided_editor() {
        let mut s = state();
        s.edit = TextEdit::new("export");
        let mut rt = render(s, grid_view, 1200.0, 800.0);
        assert!(has(&rt, "tutorial-search-clear"));
        click(&mut rt, "tutorial-search-clear");
        assert!(rt.state.edit.text.is_empty());
    }

    #[test]
    fn the_whole_library_fits_and_stays_tappable_at_420_by_350() {
        let Some(first) = crate::tutorials::TUTORIALS.first() else {
            return;
        };
        let rt = render(state(), small_view, 420.0, 350.0);
        let panel = rect_of(&rt, "tutorial-browser");
        assert!(
            inside([0.0, 0.0, 420.0, 350.0], panel),
            "panel {panel:?} leaves the window"
        );
        assert!(inside(panel, rect_of(&rt, "tutorial-search")));
        assert!(inside(panel, rect_of(&rt, "tutorial-close")));
        assert!(
            inside(panel, rect_of(&rt, "tutorial-chips-rail")),
            "the chip filmstrip fits the panel"
        );
        let all = rect_of(&rt, "tutorial-category-all");
        assert!(inside(panel, all), "the All chip is drawn in full");
        assert!(all[2] >= 24.0 && all[3] >= 18.0, "All is tappable: {all:?}");
        assert!(
            rect_of(&rt, "tutorial-category-first-steps")[2] > 20.0,
            "the next chip keeps its natural width"
        );
        assert!(inside(panel, rect_of(&rt, "tutorial-scroll")));
        // The wall itself is taller than its viewport; its columns must still stay inside.
        let wall = rect_of(&rt, "tutorial-cards");
        assert!(wall[0] >= panel[0] - 0.5 && wall[0] + wall[2] <= panel[0] + panel[2] + 0.5);
        let card = rect_of(&rt, &format!("tutorial-card-{}", first.id));
        assert!(
            inside(panel, card),
            "the first card {card:?} is inside the panel"
        );
        assert!(
            card[2] > 300.0,
            "one wide column at 420 px, not a squeezed pair: {card:?}"
        );
        assert!(
            card[3] >= 108.0,
            "the taller card leaves room for a two-line title: {card:?}"
        );
    }

    #[test]
    fn the_steps_stay_reachable_at_420_by_350() {
        if crate::tutorials::TUTORIALS.is_empty() {
            return;
        }
        let rt = render(state(), small_details, 420.0, 350.0);
        let panel = rect_of(&rt, "tutorial-browser");
        assert!(inside([0.0, 0.0, 420.0, 350.0], panel));
        for key in ["tutorial-back", "tutorial-close", "tutorial-scroll"] {
            assert!(
                inside(panel, rect_of(&rt, key)),
                "{key} is inside the panel"
            );
        }
        let back = element(&rt, "tutorial-back");
        assert_eq!(back.role, "button");
        assert!(back.focusable);
    }

    #[test]
    fn every_tutorial_has_a_valid_non_empty_demo_that_animates() {
        use crate::replay::{ReplayPace, ReplayPlan};
        for tutorial in crate::tutorials::TUTORIALS {
            let document = crate::tutorial_demo::demo_document(tutorial.id);
            assert!(
                !document.elements.is_empty(),
                "{} has no demo elements",
                tutorial.id
            );
            assert_ne!(
                document.meta.title, "Crtalo",
                "{} has only the generic fallback demo, not one showing its feature",
                tutorial.id
            );
            document
                .validate()
                .unwrap_or_else(|e| panic!("{} demo is invalid: {e}", tutorial.id));
            let plan =
                ReplayPlan::only_themed_pace(&document, ReplayPace::Speed(1.0), None, None, false);
            let (duration, _) = plan
                .schedule()
                .unwrap_or_else(|| panic!("{} demo draws no ink", tutorial.id));
            assert!(duration > 0.0, "{} demo has no duration", tutorial.id);
        }
    }

    #[test]
    fn the_highlighter_demo_sweeps_a_real_highlighter_band_over_text() {
        let document = crate::tutorial_demo::demo_document("highlighter");
        let bands = document
            .elements
            .iter()
            .filter(|e| e.brush == Some(crate::scene::Brush::Highlighter))
            .count();
        assert!(bands >= 2, "the highlighter demo draws bands: {bands}");
        assert!(
            document
                .elements
                .iter()
                .any(|e| e.kind == "text" && e.label.as_deref().is_some_and(|l| !l.is_empty())),
            "the bands lie across readable text"
        );
    }

    #[test]
    fn the_demo_player_advances_through_frames_and_loops_cleanly() {
        let mut s = state();
        s.select_tutorial("highlighter");
        let player = s.tutorials.demo.as_mut().expect("a demo player");
        assert!(player.duration > 0.0);
        assert!(player.playing);
        assert_eq!(player.progress(), 0.0);
        let empty = player.frame.elements.is_empty();
        assert!(!empty, "the first frame already holds the title");

        let duration = player.duration;
        let first = player.frame.clone();
        player.advance_for(duration * 0.5);
        assert!(
            (player.progress() - 0.5).abs() < 0.05,
            "half way through: {}",
            player.progress()
        );
        assert_ne!(player.frame, first, "the frame changed as it played");

        player.advance_for(duration * 0.75);
        assert!(player.playing, "playback loops instead of stopping");
        assert!(
            player.position < player.duration + 1.0,
            "the position wrapped back into the loop: {}",
            player.position
        );
        assert!((0.0..=1.0).contains(&player.progress()));

        player.toggle(std::time::Instant::now());
        assert!(!player.playing, "toggle pauses");
        player.toggle(std::time::Instant::now());
        assert!(player.playing, "toggle resumes");
        player.restart(std::time::Instant::now());
        assert_eq!(player.progress(), 0.0, "restart goes back to the start");
        assert!(player.playing);
    }

    #[test]
    fn the_detail_view_draws_the_live_demo_and_its_controls_at_both_sizes() {
        for (w, h, view) in [
            (
                1200.0,
                800.0,
                played_details as fn(&AppState, &mut Cx<AppState>) -> El,
            ),
            (
                420.0,
                350.0,
                played_small as fn(&AppState, &mut Cx<AppState>) -> El,
            ),
        ] {
            let mut s = state();
            s.select_tutorial("highlighter");
            let rt = render(s, view, w, h);
            let panel = rect_of(&rt, "tutorial-browser");
            for key in [
                "tutorial-demo",
                "tutorial-demo-toggle",
                "tutorial-demo-restart",
                "tutorial-demo-progress",
                "tutorial-details",
            ] {
                assert!(has(&rt, key), "{key} is missing at {w}x{h}");
                if w >= 600.0 {
                    assert!(
                        inside(panel, rect_of(&rt, key)),
                        "{key} is inside the panel at {w}x{h}"
                    );
                } else {
                    // A narrow window scrolls the detail body; the card must still fit the
                    // panel's width so nothing spills sideways.
                    let rect = rect_of(&rt, key);
                    assert!(
                        rect[0] >= panel[0] - 0.5 && rect[0] + rect[2] <= panel[0] + panel[2] + 0.5,
                        "{key} stays within the panel's width at {w}x{h}: {rect:?}"
                    );
                }
            }
            assert_eq!(element(&rt, "tutorial-demo-toggle").role, "button");
            assert_eq!(element(&rt, "tutorial-demo-restart").role, "button");
            assert!(
                rt.elements().iter().any(|e| e
                    .key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("tutorial-demo-canvas"))),
                "the mini canvas is drawn at {w}x{h}"
            );
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("element-"))),
                "the demo's own elements are drawn at {w}x{h}"
            );
            assert!(
                element(&rt, "tutorial-demo").label.as_deref().is_none(),
                "the demo card is a container, not a button"
            );
            assert!(
                !has(&rt, "tutorial-demo-record") && !has(&rt, "tutorial-demo-reset"),
                "the demo preview offers no way to replace the built-in demo at {w}x{h}"
            );
            assert!(
                !rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some("Record from canvas")),
                "no record-from-canvas label is drawn at {w}x{h}"
            );
        }
    }

    #[test]
    fn the_components_demo_shows_a_master_and_its_instances() {
        let document = crate::tutorial_demo::demo_document("components-reusable");
        let labels: Vec<&str> = document
            .elements
            .iter()
            .filter_map(|e| e.label.as_deref())
            .collect();
        assert!(
            labels.contains(&"Master"),
            "the demo names its master: {labels:?}"
        );
        assert!(
            labels.iter().filter(|label| **label == "Instance").count() >= 2,
            "linked instances follow the master: {labels:?}"
        );
    }
    #[test]
    fn guide_me_is_offered_only_for_tutorials_with_a_real_walkthrough() {
        for (card, walkthrough) in [
            ("first-five-minutes", "first-steps"),
            ("open-save-start", "files"),
            ("swimlanes", "diagram"),
            ("smart-import", "smart-import"),
            ("live-share", "share"),
            ("present", "present"),
            ("export-drawing", "export"),
            ("make-a-style", "style"),
            ("style-panel", "style-panel"),
        ] {
            if crate::tutorials::find(card).is_none() {
                continue;
            }
            let mut s = state();
            s.select_tutorial(card);
            let rt = render(s, maybe_played_details, 1200.0, 800.0);
            assert!(has(&rt, "tutorial-guide"), "{card} has a Guide me button");
            assert!(
                has(&rt, &format!("tutorial-guide-{card}")),
                "{card} has its id-keyed Guide me wrapper"
            );
            assert_eq!(element(&rt, "tutorial-guide").role, "button");
            if card == "open-save-start" {
                assert!(has(&rt, "tutorial-guide-files"));
            }
            assert!(
                crate::app::guide::tutorial_walkthrough(card).is_some_and(|w| w.id == walkthrough),
                "{card} maps to {walkthrough}"
            );
        }

        // A card without a walkthrough offers no dead Guide me button.
        if crate::tutorials::find("themes").is_some() {
            let mut s = state();
            s.select_tutorial("themes");
            let rt = render(s, maybe_played_details, 1200.0, 800.0);
            assert!(!has(&rt, "tutorial-guide"));
            assert!(!has(&rt, "tutorial-guide-themes"));
        }
    }

    #[test]
    fn clicking_guide_me_opens_the_cards_walkthrough_from_the_library() {
        let Some(card) = crate::tutorials::TUTORIALS
            .iter()
            .find(|t| crate::app::guide::tutorial_walkthrough(t.id).is_some())
        else {
            return;
        };
        let mut s = state();
        s.guide.testing = false;
        s.open_tutorial_library();
        s.select_tutorial(card.id);
        let mut rt = render(s, maybe_played_details, 1200.0, 800.0);
        assert!(has(&rt, &format!("tutorial-guide-{}", card.id)));
        click(&mut rt, "tutorial-guide");
        assert!(
            rt.state
                .guide
                .tour
                .as_ref()
                .is_some_and(|t| !t.is_welcome()),
            "{} opens its walkthrough",
            card.id
        );
        assert_eq!(
            rt.state.guide.tour.as_ref().unwrap().walkthrough,
            crate::app::guide::tutorial_walkthrough(card.id).unwrap().id
        );
        assert!(rt.state.tutorials.demo.is_none());
    }
}
