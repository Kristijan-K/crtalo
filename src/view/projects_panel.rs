//! The Projects explorer: every indexed Crtalo project (a folder holding
//! `.crtalo/drawings`), with its path, drawing count and newest drawing time. Opening a
//! project shows its drawings as a thumbnail grid. Removing one only drops it from the
//! index; its files stay. State and actions live in `app/projects.rs`.
use super::files::preview_box;
use super::{Palette, button, panel, single_line_input, small, title};
use crate::app::AppState;
use crate::app::files::{self, Preview};
use rune::tok::type_;
use rune::{Color, El, col, el, row, text};

const WIDTH: f32 = 330.0;

pub(super) fn panel_width(scale: f32) -> f32 {
    (WIDTH * scale).round().max(280.0)
}

fn query_edit(s: &mut AppState) -> &mut rune::TextEdit {
    &mut s.projects_panel.query
}

pub(super) fn panel_view(
    root: El,
    s: &AppState,
    _w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    if !s.projects_panel.open {
        return root;
    }
    let panel_w = panel_width(p.scale);
    let bottom_reserve = if minimap_shown {
        20.0 + super::minimap::MINIMAP_H + 12.0
    } else {
        76.0
    };
    let max_h = (h - 78.0 - bottom_reserve).max(160.0);
    let scanning = s
        .projects_panel
        .scanning
        .load(std::sync::atomic::Ordering::Acquire);

    let mut body = col()
        .key("projects-body")
        .gap(p.sp(8.0).max(5.0))
        .padding(p.sp(12.0).max(8.0))
        .w(panel_w);

    if let Some(selected) = &s.projects_panel.selected {
        body = body
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(
                        button(p, "‹ Projects", false)
                            .key("projects-back")
                            .label("Back to all projects")
                            .on_press(|s: &mut AppState| s.projects_back()),
                    )
                    .child(title(p, project_name(selected)).grow(1.0))
                    .child(
                        button(p, "Close", false)
                            .key("projects-close")
                            .on_press(|s: &mut AppState| s.close_projects_panel()),
                    ),
            )
            .child(
                small(p, files::display(selected))
                    .key("projects-selected-path")
                    .wrap(),
            )
            .child(
                col()
                    .key("projects-grid-scroll")
                    .w_full()
                    .max_h((h - 78.0 - bottom_reserve - 130.0).max(110.0))
                    .shrink()
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(grid(s, p)),
            );
    } else {
        let count = s.projects_panel.rows.len();
        body = body
            .child(
                row()
                    .center_y()
                    .child(title(p, "Projects").grow(1.0))
                    .child(small(p, format!("{count}")))
                    .child(el().w(6.0))
                    .child(
                        button(p, "Close", false)
                            .key("projects-close")
                            .on_press(|s: &mut AppState| s.close_projects_panel()),
                    ),
            )
            .child(
                single_line_input(p, &s.projects_panel.query, "projects-search", "Search projects")
                    .w_full()
                    .on_edit(query_edit)
                    .on_submit(|s: &mut AppState, _| s.rebuild_project_rows())
                    .placeholder("Search name, path or title", p.muted),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(6.0)
                    .child(
                        button(p, format!("Sort: {}", s.projects_panel.sort.label()), false)
                            .key("projects-sort")
                            .label(format!("Sort projects by {}", s.projects_panel.sort.label()))
                            .help("Cycle the project sort: recent, name, most drawings")
                            .on_press(|s: &mut AppState| {
                                s.projects_panel.sort = s.projects_panel.sort.next();
                                s.rebuild_project_rows();
                            }),
                    )
                    .child(
                        button(p, if scanning { "Scanning…" } else { "Refresh" }, scanning)
                            .key("projects-refresh")
                            .label("Scan the home folders for projects")
                            .help("Scan ~/dev, ~/Documents and ~/Desktop (as set in Settings) for .crtalo/drawings folders")
                            .on_press(|s: &mut AppState| s.scan_projects_now()),
                    )
                    .child(small(p, "★ first").grow(1.0)),
            );
        if scanning {
            body = body.child(small(p, "Scanning home folders…"));
        }
        body = body.child(
            col()
                .key("projects-list-scroll")
                .w_full()
                .max_h((h - 78.0 - bottom_reserve - 190.0).max(110.0))
                .shrink()
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(project_list(s, p)),
        );
    }

    root.child(
        panel(p)
            .key("projects-panel")
            .pin(None, Some(78.0), Some(20.0), None)
            .w(panel_w)
            .max_h(max_h)
            .child(body),
    )
}

fn project_name(root: &std::path::Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string())
}

fn project_list(s: &AppState, p: &Palette) -> El {
    let mut list = col().key("projects-list").w_full().gap(2.0);
    if s.projects_panel.rows.is_empty() {
        return list.child(
            small(
                p,
                "No projects yet. Open a folder with .crtalo/drawings in Ctrl+O, save with an agent, or press Refresh to scan your home folders.",
            )
            .wrap(),
        );
    }
    let now = files::now_secs();
    for (i, project) in s.projects_panel.rows.iter().enumerate() {
        let root = project.root.clone();
        let star = if project.favorite { "★" } else { "☆" };
        let when = files::ago(project.modified, now);
        let meta = format!(
            "{} drawing{} · {when}",
            project.count,
            if project.count == 1 { "" } else { "s" }
        );
        list = list.child(
            col()
                .key(format!("projects-row-{i}"))
                .w_full()
                .px(8.0)
                .py(6.0)
                .gap(2.0)
                .radius(8.0)
                .fill(if project.favorite {
                    p.wash.alpha(0.6)
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(4.0)
                        .child(
                            button(p, star, project.favorite)
                                .key(format!("projects-fav-{i}"))
                                .label(format!(
                                    "{} {}",
                                    if project.favorite {
                                        "Unfavorite"
                                    } else {
                                        "Favorite"
                                    },
                                    project.name
                                ))
                                .on_press({
                                    let root = root.clone();
                                    move |s: &mut AppState| s.projects_toggle_favorite(&root)
                                }),
                        )
                        .child(
                            text(project.name.clone())
                                .font(type_::BODY)
                                .color(p.ink)
                                .truncate()
                                .grow(1.0),
                        ),
                )
                .child(small(p, files::display(&project.root)).truncate())
                .child(small(p, meta).truncate())
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(el().grow(1.0))
                        .child(
                            button(p, "Open", false)
                                .key(format!("projects-open-{i}"))
                                .label(format!("Open {} drawings", project.name))
                                .on_press({
                                    let root = root.clone();
                                    move |s: &mut AppState| s.projects_open_project(root.clone())
                                }),
                        )
                        .child(
                            button(p, "Reveal", false)
                                .key(format!("projects-reveal-{i}"))
                                .label(format!("Reveal {} in the file manager", project.name))
                                .on_press({
                                    let root = root.clone();
                                    move |s: &mut AppState| s.projects_reveal(&root)
                                }),
                        )
                        .child(
                            button(p, "Remove", false)
                                .key(format!("projects-remove-{i}"))
                                .label(format!("Remove {} from the project list", project.name))
                                .help("Remove from this list only; the folder and its drawings stay on disk")
                                .on_press({
                                    let root = root.clone();
                                    move |s: &mut AppState| s.projects_remove(&root)
                                }),
                        ),
                ),
        );
    }
    list
}

/// The selected project's drawings as a thumbnail grid.
fn grid(s: &AppState, p: &Palette) -> El {
    let panel = &s.projects_panel;
    let out = col().key("projects-grid").w_full().gap(8.0);
    if panel.previews.is_empty() {
        return out.child(small(p, "No drawings in this project yet."));
    }
    let now = files::now_secs();
    let mut cards = row().w_full().gap(8.0).flex_wrap();
    for (i, preview) in panel.previews.iter().enumerate() {
        cards = cards.child(drawing_card(preview, panel.thumbs.as_ref(), i, now, p));
    }
    out.child(cards)
}

fn drawing_card(
    preview: &Preview,
    thumbs: Option<&crate::assets::Assets>,
    i: usize,
    now: u64,
    p: &Palette,
) -> El {
    let path = preview.path.clone();
    col()
        .key(format!("projects-drawing-{i}"))
        .w(140.0)
        .padding(5.0)
        .gap(3.0)
        .radius(8.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .role("button")
        .label(format!("Open {}", preview.label))
        .help(files::display(&preview.path))
        .focusable(true)
        .on_press(move |s: &mut AppState| {
            s.close_projects_panel();
            s.open_recent(path.clone());
        })
        .child(preview_box(preview, thumbs, [130.0, 82.0], 6.0, p, true))
        .child(
            text(preview.label.clone())
                .font(p.font_label())
                .color(p.ink)
                .truncate(),
        )
        .child(small(p, files::ago(preview.at, now)))
}
