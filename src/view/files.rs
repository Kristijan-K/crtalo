//! The Open and Save As dialog. Recent folders and the usual places sit on the left; the
//! selected folder's drawings (with previews in Open) and recent drawings fill the right.
//! "Other folder" opens the desktop's chooser for anything else. The state and every action are
//! in app/files.rs.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::AppState;
use crate::app::files::{
    self, EXTERNAL_LINK_KEY, EXTERNAL_NAME_KEY, Entry, FILTER_KEY, FilesDialog, FilesMode,
    FilesView, NAME_KEY, NEW_FOLDER_KEY, PATH_KEY, Preview, SavePlace,
};
use crate::assets::{Assets, Picture};
use crate::shortcut_text::shortcut_label;
use rune::tok::type_;
use rune::{Color, El, TextEdit, col, el, row, text};
use std::path::{Path, PathBuf};

const SIDEBAR: f32 = 200.0;
const THUMB: [f32; 2] = [150.0, 94.0];

pub(super) fn dialog(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(d) = &s.files else {
        return root;
    };
    let width = 920.0_f32.min(w - 32.0).max(320.0);
    let height = 640.0_f32.min(h - 32.0).max(320.0);
    let shade = el()
        .key("files-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    let open = d.mode == FilesMode::Open;

    let header = row()
        .w_full()
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(small(
                    p,
                    match (open, d.merge_compare) {
                        (true, Some(true)) => "COMPARE",
                        (true, Some(false)) => "MERGE",
                        (true, None) => "OPEN",
                        (false, _) => "SAVE AS",
                    },
                ))
                .child(title(
                    p,
                    if open {
                        match d.merge_compare {
                            Some(true) => "Compare with",
                            Some(false) => "Merge drawing",
                            None => "Open drawing",
                        }
                    } else {
                        "Save drawing as"
                    },
                )),
        )
        .child(small(
            p,
            &*shortcut_label("Ctrl+L types a path · Alt+↑ goes up"),
        ));

    let mut card = panel(p)
        .key("files-dialog")
        .size(width, height)
        .padding(18.0)
        .gap(10.0)
        .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            s.files_key(ev, tx)
        })
        .child(header);
    if !open {
        card = card.child(name_row(d, p)).child(save_place_row(d, p));
    }
    if d.view == FilesView::Folder {
        card = card.child(nav_row(d, p));
    }
    card = card
        .child(
            row()
                .key("files-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .child(sidebar(s, d, p))
                .child(main(s, d, p)),
        )
        .child(footer(s, d, p));
    root.child(shade).child(centred(w, h, card))
}

fn field(edit: &TextEdit, key: &str, label: &str, p: &Palette) -> El {
    super::single_line_input(p, edit, key, label)
        .h(34.0)
        .padding(7.0)
        .radius(7.0)
        .fill(p.wash)
}

/// The dialog's text fields, for on_edit. The fallback is never edited: the fields exist only
/// while the dialog and the edit do.
fn name_edit(s: &mut AppState) -> &mut TextEdit {
    match &mut s.files {
        Some(d) => &mut d.name,
        None => &mut s.edit,
    }
}

fn filter_edit(s: &mut AppState) -> &mut TextEdit {
    match &mut s.files {
        Some(d) => &mut d.filter,
        None => &mut s.edit,
    }
}

fn path_edit(s: &mut AppState) -> &mut TextEdit {
    match &mut s.files {
        Some(FilesDialog {
            path_edit: Some(e), ..
        }) => e,
        _ => &mut s.edit,
    }
}

fn folder_edit(s: &mut AppState) -> &mut TextEdit {
    match &mut s.files {
        Some(FilesDialog {
            new_folder: Some(e),
            ..
        }) => e,
        _ => &mut s.edit,
    }
}

fn external_link_edit(s: &mut AppState) -> &mut TextEdit {
    match &mut s.files {
        Some(d) => &mut d.external_link,
        None => &mut s.edit,
    }
}

fn external_name_edit(s: &mut AppState) -> &mut TextEdit {
    match &mut s.files {
        Some(d) => &mut d.external_name,
        None => &mut s.edit,
    }
}

fn name_row(d: &FilesDialog, p: &Palette) -> El {
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(text("Name").font(type_::BODY).color(p.ink))
        .child(
            field(&d.name, NAME_KEY, "File name", p)
                .grow(1.0)
                .on_edit(name_edit)
                .on_submit(|s: &mut AppState, _| s.files_confirm()),
        )
        .child(small(p, files::EXTENSION))
}

/// Save As: where the drawing goes — the project's drawings folder, this folder, or the
/// Drawings subfolder — plus the sidebar's "Other folder" for anywhere else.
fn save_place_row(d: &FilesDialog, p: &Palette) -> El {
    let mut row = row()
        .key("files-save-place")
        .w_full()
        .center_y()
        .gap(6.0)
        .child(small(p, "Save in"));
    for (place, key) in [
        (SavePlace::ProjectDrawings, "files-save-place-project"),
        (SavePlace::CurrentFolder, "files-save-place-current"),
        (SavePlace::DrawingsFolder, "files-save-place-drawings"),
    ] {
        row = row.child(
            button(p, place.label(), d.save_place == place)
                .key(key)
                .label(format!("Save in {}", place.label()))
                .on_press(move |s: &mut AppState| s.files_set_save_place(place)),
        );
    }
    row
}

fn nav_row(d: &FilesDialog, p: &Palette) -> El {
    let back = button(p, "‹", false)
        .key("files-back")
        .label("Back")
        .help(shortcut_label("Back (Alt+←)"))
        .opacity(if d.back.is_empty() { 0.4 } else { 1.0 })
        .on_press(|s: &mut AppState| s.files_back());
    let up = button(p, "↑", false)
        .key("files-up")
        .label("Up a folder")
        .help(shortcut_label("Up a folder (Alt+↑)"))
        .opacity(if d.folder.parent().is_some() {
            1.0
        } else {
            0.4
        })
        .on_press(|s: &mut AppState| s.files_up());
    let mut line = row().w_full().center_y().gap(6.0).child(back).child(up);
    if let Some(edit) = &d.path_edit {
        line = line
            .child(
                field(edit, PATH_KEY, "Folder or drawing path", p)
                    .grow(1.0)
                    .on_edit(path_edit)
                    .on_submit(|s: &mut AppState, _| s.files_submit_path()),
            )
            .child(
                button(p, "Go", true)
                    .key("files-path-go")
                    .on_press(|s: &mut AppState| s.files_submit_path()),
            );
    } else {
        line = line.child(breadcrumb(&d.folder, p)).child(
            button(p, "Type path", false)
                .key("files-type-path")
                .help(shortcut_label("Type a folder or a drawing's path (Ctrl+L)"))
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.files_edit_path(tx)),
        );
        let folder = d.folder.clone();
        line = line.child(
            button(p, "Reveal", false)
                .key("files-reveal-folder")
                .label("Reveal this folder in the file manager")
                .help("Open this folder in the OS file manager")
                .on_press(move |s: &mut AppState| s.projects_reveal(&folder)),
        );
    }
    if d.mode == FilesMode::Open && d.path_edit.is_none() {
        line = line.child(
            field(&d.filter, FILTER_KEY, "Filter drawings by name", p)
                .w(200.0)
                .placeholder("Type to filter", p.muted)
                .on_edit(filter_edit)
                .on_submit(|s: &mut AppState, _| s.files_confirm()),
        );
    }
    line
}

/// The folder as clickable parts: Home / Pictures / Crtalo. Long paths keep their start and
/// their last three parts.
fn breadcrumb(folder: &Path, p: &Palette) -> El {
    let mut parts: Vec<(String, PathBuf)> = Vec::new();
    let home = files::home();
    let mut start = PathBuf::from("/");
    if let Some(home) = home.as_ref().filter(|h| folder.starts_with(h)) {
        parts.push(("Home".into(), home.clone()));
        start = home.clone();
    } else {
        parts.push(("/".into(), start.clone()));
    }
    let mut at = start.clone();
    if let Ok(rest) = folder.strip_prefix(&start) {
        for part in rest.components() {
            at = at.join(part);
            parts.push((part.as_os_str().to_string_lossy().into_owned(), at.clone()));
        }
    }
    let shown: Vec<Option<(String, PathBuf)>> = if parts.len() > 5 {
        let mut v = vec![Some(parts[0].clone()), None];
        v.extend(parts[parts.len() - 3..].iter().cloned().map(Some));
        v
    } else {
        parts.into_iter().map(Some).collect()
    };
    let last = shown.len() - 1;
    let from_root = home.as_ref().is_none_or(|h| !folder.starts_with(h));
    let mut line = row()
        .key("files-breadcrumb")
        .grow(1.0)
        .min_w(0.0)
        .h(34.0)
        .px(8.0)
        .radius(7.0)
        .fill(p.wash)
        .center_y()
        .gap(2.0)
        .clip_rounded(7.0);
    for (i, part) in shown.into_iter().enumerate() {
        // The root is already a slash; no second one after it.
        if i > 0 && !(i == 1 && from_root) {
            line = line.child(small(p, "/"));
        }
        match part {
            None => line = line.child(small(p, "…")),
            Some((name, path)) => {
                line = line.child(
                    row()
                        .key(format!("files-crumb-{i}"))
                        .px(5.0)
                        .py(3.0)
                        .radius(5.0)
                        .role("button")
                        .label(format!("Go to {name}"))
                        .focusable(true)
                        .on_press(move |s: &mut AppState| s.files_go(path.clone()))
                        .child(
                            text(name)
                                .font(type_::BODY)
                                .color(if i == last { p.accent } else { p.ink })
                                .nowrap(),
                        ),
                )
            }
        }
    }
    line
}

fn side_item(key: String, name: String, path: PathBuf, active: bool, p: &Palette) -> El {
    let help = files::display(&path);
    row()
        .key(key)
        .w_full()
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(if active { p.wash } else { Color::TRANSPARENT })
        .role("button")
        .label(format!("Go to {name}"))
        .help(help)
        .focusable(true)
        .on_press(move |s: &mut AppState| s.files_go(path.clone()))
        .child(
            text(name)
                .font(type_::BODY)
                .color(if active { p.accent } else { p.ink })
                .truncate(),
        )
}

fn sidebar(s: &AppState, d: &FilesDialog, p: &Palette) -> El {
    let mut list = col().w_full().gap(1.0);
    if let Some(compare) = d.merge_compare
        && s.image_count() > 1
    {
        list = list.child(small(p, "OPEN DRAWINGS"));
        let active_id = s
            .store
            .document
            .meta
            .lineage
            .as_ref()
            .map(|l| l.drawing_id.as_str())
            .filter(|id| !id.is_empty());
        for i in 0..s.image_count() {
            if i == s.active_image() {
                continue;
            }
            let title = s.image_title(i);
            let same = active_id.is_some()
                && s.image_data(i)
                    .1
                    .document
                    .meta
                    .lineage
                    .as_ref()
                    .is_some_and(|l| active_id == Some(l.drawing_id.as_str()));
            let label = if same {
                format!("{title} · same")
            } else {
                title
            };
            list = list.child(
                row()
                    .key(format!("files-open-tab-{i}"))
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .radius(6.0)
                    .role("button")
                    .label(label.clone())
                    .help("Merge or diff with this open drawing tab")
                    .focusable(true)
                    .on_press(
                        move |s: &mut AppState| match s.merge_open_image(i, compare) {
                            Ok(()) => s.close_files(),
                            Err(e) => s.files_error(e),
                        },
                    )
                    .child(text(label).font(type_::BODY).color(p.ink).truncate()),
            );
        }
        list = list.child(el().h(8.0));
    }
    let projects_active = matches!(d.view, FilesView::Projects | FilesView::Project(_));
    let project_count = s.projects.projects.len();
    list = list
        .child(small(p, "PROJECTS"))
        .child(
            row()
                .key("files-nav-projects")
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(6.0)
                .center_y()
                .fill(if projects_active {
                    p.wash
                } else {
                    Color::TRANSPARENT
                })
                .role("button")
                .label("All Crtalo projects")
                .help("Search, sort, favorite, reveal, and open indexed Crtalo projects")
                .focusable(true)
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.files_select_projects(tx))
                .child(
                    text("Projects")
                        .font(type_::BODY)
                        .color(if projects_active { p.accent } else { p.ink })
                        .grow(1.0)
                        .truncate(),
                )
                .child(small(p, format!("{project_count}"))),
        )
        .child(el().h(8.0));
    list = list.child(small(p, "RECENT FOLDERS"));
    let folders: Vec<_> = s
        .recents
        .folders
        .iter()
        .filter(|f| {
            f.path.is_dir() && crate::app::projects::project_root_for_folder(&f.path).is_none()
        })
        .collect();
    if folders.is_empty() {
        list = list.child(small(p, "Folders you open or save in appear here.").wrap());
    }
    for (i, item) in folders.into_iter().enumerate() {
        let name = item
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| files::display(&item.path));
        list = list.child(side_item(
            format!("files-recent-folder-{i}"),
            name,
            item.path.clone(),
            d.view == FilesView::Folder && d.folder == item.path,
            p,
        ));
    }
    list = list.child(el().h(8.0)).child(small(p, "PLACES"));
    for (i, (name, path)) in files::places().into_iter().enumerate() {
        let active = d.view == FilesView::Folder && d.folder == path;
        list = list.child(side_item(format!("files-place-{i}"), name, path, active, p));
    }
    if d.mode == FilesMode::Open {
        let active = d.view == FilesView::External;
        list = list
            .child(el().h(8.0))
            .child(small(p, "REMOTE"))
            .child(
                row()
                    .key("files-external")
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .radius(6.0)
                    .fill(if active { p.wash } else { Color::TRANSPARENT })
                    .role("button")
                    .label("Open external shared drawing")
                    .help("Join a live drawing shared from another computer")
                    .focusable(true)
                    .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.files_select_external(tx))
                    .child(
                        text("External")
                            .font(type_::BODY)
                            .color(if active { p.accent } else { p.ink })
                            .truncate(),
                    ),
            );
    }
    col()
        .key("files-sidebar")
        .w(SIDEBAR)
        .min_h(0.0)
        .padding(8.0)
        .gap(8.0)
        .radius(10.0)
        .fill(p.wash.alpha(0.45))
        .child(scroll_body("files-sidebar-scroll", list).grow(1.0))
        .child(
            button(p, "Other folder", false)
                .key("files-other-folder")
                .w_full()
                .help("Pick any folder with the desktop's chooser")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.files_other_folder(tx)),
        )
}

fn preview_cards(
    previews: &[&Preview],
    d: &FilesDialog,
    key_prefix: &str,
    now: u64,
    p: &Palette,
) -> El {
    let mut cards = row().w_full().gap(10.0).flex_wrap();
    for (i, preview) in previews.iter().enumerate() {
        let selected = d.selected.as_ref() == Some(&preview.path);
        cards = cards.child(preview_card(
            preview,
            d.thumbs.as_ref(),
            key_prefix,
            i,
            selected,
            now,
            p,
        ));
    }
    cards
}

fn main(s: &AppState, d: &FilesDialog, p: &Palette) -> El {
    match &d.view {
        FilesView::External if d.mode == FilesMode::Open => return external_pane(s, d, p),
        FilesView::Projects => return projects_pane(s, d, p),
        FilesView::Project(root) => return project_pane(s, d, root, p),
        _ => {}
    }
    let now = files::now_secs();
    let open = d.mode == FilesMode::Open;
    let mut body = col().w_full().gap(8.0);

    let folder_name = d
        .folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| files::display(&d.folder));
    let mut heading = row()
        .w_full()
        .center_y()
        .child(small(p, format!("IN {}", folder_name.to_uppercase())).grow(1.0));
    // A project folder surfaces its `.crtalo/drawings` thumbnails below; say so.
    if open
        && let Some(root) = crate::app::projects::project_root_for_folder(&d.folder)
        && d.folder != crate::app::projects::drawings_folder(&root)
        && crate::app::projects::drawing_count(&crate::app::projects::drawings_folder(&root)) > 0
    {
        heading = heading.child(
            text("Project drawings · shown below")
                .key("files-project-note")
                .font(p.font_label())
                .color(p.accent),
        );
    }
    if !open && d.new_folder.is_none() {
        heading = heading.child(
            button(p, "New folder", false)
                .key("files-new-folder")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.files_begin_new_folder(tx)),
        );
    }
    body = body.child(heading);

    if let Some(edit) = &d.new_folder {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(
                    field(edit, NEW_FOLDER_KEY, "New folder name", p)
                        .grow(1.0)
                        .on_edit(folder_edit)
                        .on_submit(|s: &mut AppState, _| s.files_create_folder()),
                )
                .child(
                    button(p, "Create", true)
                        .key("files-new-folder-create")
                        .on_press(|s: &mut AppState| s.files_create_folder()),
                )
                .child(
                    button(p, "Cancel", false)
                        .key("files-new-folder-cancel")
                        .on_press(|s: &mut AppState| s.files_cancel_new_folder()),
                ),
        );
    }

    if open {
        let folders = d.visible_folders();
        let drawings = d.visible_folder_previews();
        if !d.folder.exists() {
            body = body.child(small(p, "This folder does not exist yet."));
        } else if let Some(error) = &d.listing_error {
            body = body.child(text(error.clone()).font(p.font_label()).color(p.danger));
        } else if folders.is_empty() && drawings.is_empty() {
            body = body.child(small(
                p,
                if d.filter.text.trim().is_empty() {
                    "No drawings or folders here."
                } else {
                    "Nothing here matches the filter."
                },
            ));
        } else {
            if !folders.is_empty() {
                let mut list = col().key("files-list").w_full().gap(2.0);
                for (i, entry) in folders.into_iter().enumerate() {
                    let selected = d.selected.as_ref() == Some(&entry.path);
                    list = list.child(entry_row(entry, i, selected, d.mode, now, p));
                }
                body = body.child(list);
            }
            if !drawings.is_empty() {
                body = body.child(
                    preview_cards(&drawings, d, "files-drawing", now, p)
                        .key("files-folder-drawings"),
                );
            } else if d.filter.text.trim().is_empty() {
                body = body.child(small(p, "No drawings in this folder."));
            }
        }

        let previews = d.visible_previews();
        if !previews.is_empty() {
            body = body
                .child(el().w_full().h(1.0).fill(p.border))
                .child(small(p, "RECENT DRAWINGS"))
                .child(preview_cards(&previews, d, "files-recent", now, p));
        }
    } else {
        let rows = d.visible();
        if !d.folder.exists() {
            body = body.child(super::muted_wrap(
                p,
                "This folder does not exist yet. Saving here makes it.",
            ));
        } else if let Some(error) = &d.listing_error {
            body = body.child(
                text(error.clone())
                    .font(p.font_label())
                    .color(p.danger)
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
            );
        } else if rows.is_empty() {
            body = body.child(small(p, "No drawings or folders here."));
        }
        let mut list = col().key("files-list").w_full().gap(2.0);
        for (i, entry) in rows.into_iter().enumerate() {
            let selected = d.selected.as_ref() == Some(&entry.path);
            list = list.child(entry_row(entry, i, selected, d.mode, now, p));
        }
        body = body.child(list);
    }

    let scroll_key = format!("files-scroll-{}", d.folder_seq);
    col()
        .key("files-main")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(scroll_body(&scroll_key, body).grow(1.0))
}

fn projects_pane(s: &AppState, d: &FilesDialog, p: &Palette) -> El {
    let scanning = s
        .projects_panel
        .scanning
        .load(std::sync::atomic::Ordering::Acquire);
    let count = d.project_rows.len();
    let header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            field(&d.filter, FILTER_KEY, "Search projects", p)
                .grow(1.0)
                .placeholder("Search name, path, or drawing title…", p.muted)
                .on_edit(filter_edit)
                .on_submit(|s: &mut AppState, _| s.files_confirm()),
        )
        .child(
            button(p, format!("Sort: {}", d.project_sort.label()), false)
                .key("projects-sort")
                .label(format!("Sort projects by {}", d.project_sort.label()))
                .help("Cycle project sort: recent, name, most drawings")
                .on_press(|s: &mut AppState| s.files_cycle_project_sort()),
        )
        .child(
            button(p, if scanning { "Scanning…" } else { "Refresh" }, scanning)
                .key("projects-refresh")
                .label("Scan home folders for projects")
                .help("Scan ~/dev, ~/Documents and ~/Desktop (as set in Settings) for .crtalo/drawings folders")
                .on_press(|s: &mut AppState| s.scan_projects_now()),
        );
    let subhead = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(small(
            p,
            format!("{count} project{} · ★ first", if count == 1 { "" } else { "s" }),
        ));
    let mut list = col().key("projects-list").w_full().gap(4.0);
    if d.project_rows.is_empty() {
        list = list.child(
            small(
                p,
                if d.filter.text.trim().is_empty() {
                    "No projects yet. Open a folder with .crtalo/drawings, save with an agent, or press Refresh to scan your home folders."
                } else {
                    "No projects match the search."
                },
            )
            .wrap(),
        );
    } else {
        let now = files::now_secs();
        for (i, project) in d.project_rows.iter().enumerate() {
            let root = project.root.clone();
            let root_open = root.clone();
            let root_fav = root.clone();
            let root_reveal = root.clone();
            let root_remove = root.clone();
            let selected = d.selected_project.as_ref() == Some(&root);
            let star = if project.favorite { "★" } else { "☆" };
            let when = files::ago(project.modified, now);
            let meta = format!(
                "{} drawing{} · {when}",
                project.count,
                if project.count == 1 { "" } else { "s" }
            );
            list = list.child(
                row()
                    .key(format!("projects-row-{i}"))
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(8.0)
                    .radius(8.0)
                    .center_y()
                    .fill(if selected {
                        p.wash
                    } else if project.favorite {
                        p.wash.alpha(0.45)
                    } else {
                        Color::TRANSPARENT
                    })
                    .border(1.0, if selected { p.accent } else { Color::TRANSPARENT })
                    .role("button")
                    .label(format!("Open project {}", project.name))
                    .help(files::display(&project.root))
                    .focusable(true)
                    .on_press(move |s: &mut AppState| s.files_open_project(root_open.clone()))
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
                            .on_press(move |s: &mut AppState| {
                                s.projects_toggle_favorite(&root_fav)
                            }),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(project.name.clone())
                                    .font(p.font_body())
                                    .color(if selected { p.accent } else { p.ink })
                                    .truncate(),
                            )
                            .child(
                                small(p, format!("{} · {meta}", files::display(&project.root)))
                                    .truncate(),
                            ),
                    )
                    .child(
                        button(p, "Reveal", false)
                            .key(format!("projects-reveal-{i}"))
                            .label(format!("Reveal {} in the file manager", project.name))
                            .on_press(move |s: &mut AppState| s.projects_reveal(&root_reveal)),
                    )
                    .child(
                        button(p, "Remove", false)
                            .key(format!("projects-remove-{i}"))
                            .label(format!("Remove {} from the project list", project.name))
                            .help("Remove from this list only; the folder and its drawings stay on disk")
                            .on_press(move |s: &mut AppState| s.projects_remove(&root_remove)),
                    ),
            );
        }
    }
    let mut pane = col()
        .key("files-projects-pane")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .child(header)
        .child(subhead);
    if scanning {
        pane = pane.child(small(p, "Scanning home folders…"));
    }
    pane.child(scroll_body("projects-list-scroll", list).grow(1.0))
}

fn project_pane(s: &AppState, d: &FilesDialog, root: &Path, p: &Palette) -> El {
    let now = files::now_secs();
    let open = d.mode == FilesMode::Open;
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| files::display(root));
    let favorite = s.is_project_favorite(root);
    let root_fav = root.to_path_buf();
    let root_reveal = root.to_path_buf();
    let root_browse = root.to_path_buf();
    let mut header = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(
            button(p, "‹ Projects", false)
                .key("projects-back")
                .label("Back to all projects")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.files_select_projects(tx)),
        )
        .child(
            button(p, if favorite { "★" } else { "☆" }, favorite)
                .key("project-fav")
                .label(if favorite {
                    "Unfavorite project"
                } else {
                    "Favorite project"
                })
                .on_press(move |s: &mut AppState| s.projects_toggle_favorite(&root_fav)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(name).font(p.font_title()).color(p.ink).truncate())
                .child(small(p, files::display(root)).truncate()),
        )
        .child(
            button(p, "Reveal", false)
                .key("project-reveal")
                .label("Reveal project folder in the file manager")
                .on_press(move |s: &mut AppState| s.projects_reveal(&root_reveal)),
        )
        .child(
            button(p, "Browse folder", false)
                .key("project-browse-folder")
                .label("Browse raw project folder")
                .help("Switch to the raw filesystem view for this project folder")
                .on_press(move |s: &mut AppState| {
                    s.files_browse_project_folder(root_browse.clone())
                }),
        );
    if open {
        header = header.child(
            field(&d.filter, FILTER_KEY, "Filter drawings by name", p)
                .w(170.0)
                .placeholder("Filter…", p.muted)
                .on_edit(filter_edit)
                .on_submit(|s: &mut AppState, _| s.files_confirm()),
        );
    }
    let mut body = col().w_full().gap(8.0);
    if open {
        let drawings = d.visible_folder_previews();
        if drawings.is_empty() {
            body = body.child(small(
                p,
                if d.filter.text.trim().is_empty() {
                    "No drawings in this project yet."
                } else {
                    "Nothing here matches the filter."
                },
            ));
        } else {
            body = body.child(
                preview_cards(&drawings, d, "projects-drawing", now, p).key("projects-grid"),
            );
        }
        let previews = d.visible_previews();
        if !previews.is_empty() {
            body = body
                .child(el().w_full().h(1.0).fill(p.border))
                .child(small(p, "RECENT DRAWINGS"))
                .child(preview_cards(&previews, d, "files-recent", now, p));
        }
    } else {
        let rows: Vec<_> = d.visible().into_iter().filter(|e| !e.folder).collect();
        if rows.is_empty() {
            body = body.child(small(p, "No drawings in this project yet."));
        } else {
            let mut list = col().key("files-list").w_full().gap(2.0);
            for (i, entry) in rows.into_iter().enumerate() {
                let selected = d.selected.as_ref() == Some(&entry.path);
                list = list.child(entry_row(entry, i, selected, d.mode, now, p));
            }
            body = body.child(list);
        }
    }
    let scroll_key = format!("files-project-scroll-{}", d.folder_seq);
    col()
        .key("files-project-pane")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0)
        .child(header)
        .child(scroll_body(&scroll_key, body).grow(1.0))
}

fn external_pane(s: &AppState, d: &FilesDialog, p: &Palette) -> El {
    let mut pane = col()
        .key("files-external-pane")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(10.0)
        .fill(p.wash.alpha(0.35))
        .child(small(p, "EXTERNAL LIVE DRAWING"))
        .child(
            text("Join a shared drawing")
                .font(p.font_heading())
                .color(p.ink),
        )
        .child(super::muted_wrap(
            p,
            "Paste a crtalo://join/... link from someone who clicked Share. Edits sync in real time over direct P2P while the file stays on the host's PC.",
        ))
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(small(p, "SHARE LINK"))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            field(&d.external_link, EXTERNAL_LINK_KEY, "Share link", p)
                                .grow(1.0)
                                .placeholder("crtalo://join/...", p.muted)
                                .on_edit(external_link_edit)
                                .on_submit(|s: &mut AppState, _| s.files_confirm()),
                        )
                        .child(
                            button(p, "Paste", false)
                                .key("files-external-paste")
                                .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                                    s.files_paste_external_link(tx)
                                }),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(small(p, "YOUR NAME"))
                .child(
                    field(&d.external_name, EXTERNAL_NAME_KEY, "Your display name", p)
                        .w(260.0)
                        .placeholder("Guest", p.muted)
                        .on_edit(external_name_edit)
                        .on_submit(|s: &mut AppState, _| s.files_confirm()),
                ),
        );

    if s.collab.connecting {
        pane = pane.child(
            text("Connecting to host over peer-to-peer QUIC…")
                .key("files-external-connecting")
                .font(p.font_label())
                .color(p.accent)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        );
    } else if let Some(err) = &s.collab.external_error {
        pane = pane.child(
            text(err.clone())
                .key("files-external-error")
                .w_full()
                .min_w(0.0)
                .wrap_anywhere()
                .font(p.font_label())
                .color(p.danger),
        );
    }
    pane
}

/// A drawing's preview picture in a box of `size`, with the given corner radius. While the picture is
/// being drawn, or when there is none, the box says so in a note, unless `with_note` is false.
pub(super) fn preview_box(
    preview: &Preview,
    thumbs: Option<&Assets>,
    size: [f32; 2],
    radius: f32,
    p: &Palette,
    with_note: bool,
) -> El {
    let [w, h] = size;
    let mut thumb = el()
        .size(w, h)
        .radius(radius)
        .fill(p.wash.alpha(0.5))
        .border(1.0, p.border)
        .clip_rounded(radius);
    // The cached picture of the drawing, drawn once in the background (app/files.rs).
    let picture = match (preview.state(), preview.thumb.get(), thumbs) {
        (files::THUMB_READY, Some(name), Some(thumbs)) => Some(thumbs.picture(name)),
        _ => None,
    };
    let note = match (&picture, preview.state()) {
        (Some(Picture::Ready(image)), _) => {
            thumb = thumb.child(el().absolute(0.0, 0.0).size(w, h).pixels(image.pixels()));
            None
        }
        _ if !with_note => None,
        _ if preview.missing => Some("Moved or deleted"),
        (Some(Picture::Loading), _) | (None, files::THUMB_PENDING) => Some("Drawing preview…"),
        _ => Some("No preview"),
    };
    if let Some(note) = note {
        thumb = thumb.child(
            col()
                .absolute(0.0, 0.0)
                .size(w, h)
                .center()
                .child(small(p, note)),
        );
    }
    thumb
}

fn preview_card(
    preview: &Preview,
    thumbs: Option<&Assets>,
    key_prefix: &str,
    i: usize,
    selected: bool,
    now: u64,
    p: &Palette,
) -> El {
    let select = preview.path.clone();
    let open = preview.path.clone();
    let thumb = preview_box(preview, thumbs, THUMB, 7.0, p, true);
    let mut card = col()
        .key(format!("{key_prefix}-{i}"))
        .w(THUMB[0] + 12.0)
        .padding(6.0)
        .gap(3.0)
        .radius(9.0)
        .fill(if selected { p.wash } else { p.panel })
        .border(1.0, if selected { p.accent } else { p.border })
        .role("button")
        .label(format!("Open {}", preview.label))
        .help(files::display(&preview.path))
        .focusable(true)
        .on_press(move |s: &mut AppState| s.files_select(select.clone()))
        .on_double_press(move |s: &mut AppState| s.files_open(open.clone()))
        .child(thumb)
        .child(
            text(preview.label.clone())
                .font(type_::BODY)
                .color(p.ink)
                .truncate(),
        );
    if preview.missing {
        let forget = preview.path.clone();
        card = card.opacity(0.6).child(
            row()
                .w_full()
                .center_y()
                .child(small(p, "Missing").grow(1.0))
                .child(
                    button(p, "Remove", false)
                        .key(format!("files-recent-remove-{i}"))
                        .label(format!("Remove {} from recent drawings", preview.label))
                        .on_press(move |s: &mut AppState| s.forget_recent(&forget)),
                ),
        );
    } else {
        card = card.child(small(p, files::ago(preview.at, now)));
    }
    card
}

fn entry_row(
    entry: &Entry,
    i: usize,
    selected: bool,
    mode: FilesMode,
    now: u64,
    p: &Palette,
) -> El {
    let path = entry.path.clone();
    let twice = entry.path.clone();
    let folder = entry.folder;
    // In Save As the drawings already here are shown dimmed: they are names to avoid.
    let dim = mode == FilesMode::Save && !folder;
    let name = if folder {
        format!("{}/", entry.label)
    } else {
        entry.label.clone()
    };
    let when = entry
        .modified
        .map(|m| files::ago(m, now))
        .unwrap_or_default();
    let size = if folder {
        "Folder".to_string()
    } else if entry.images > 0 {
        format!(
            "{} · {} image{}",
            files::human_bytes(entry.bytes),
            entry.images,
            if entry.images == 1 { "" } else { "s" }
        )
    } else {
        files::human_bytes(entry.bytes)
    };
    let mut row_el = row()
        .key(format!("files-row-{i}"))
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(12.0)
        .radius(6.0)
        .center_y()
        .fill(if selected { p.wash } else { Color::TRANSPARENT })
        .role("option")
        .label(if folder {
            format!("Folder {}", entry.label)
        } else {
            format!("Drawing {}", entry.label)
        })
        .focusable(true)
        .on_press(move |s: &mut AppState| {
            if folder {
                s.files_go(path.clone())
            } else {
                s.files_select(path.clone())
            }
        })
        .on_double_press(move |s: &mut AppState| s.files_activate(twice.clone()))
        .child(
            text(name)
                .font(type_::BODY)
                .color(if selected {
                    p.accent
                } else if dim {
                    p.muted
                } else {
                    p.ink
                })
                .truncate()
                .grow(1.0),
        );
    if let Some(badge) = &entry.badge {
        row_el = row_el.child(
            text(badge.clone())
                .key(format!("files-badge-{i}"))
                .font(p.font_label())
                .color(p.accent)
                .nowrap(),
        );
        if let Some(jump) = &entry.jump {
            let target = jump.clone();
            row_el = row_el.child(
                button(p, "Open drawings", false)
                    .key(format!("files-jump-{i}"))
                    .label(format!("Open the project drawings in {}", entry.label))
                    .help("Jump straight to this project's drawings folder")
                    .on_press(move |s: &mut AppState| s.files_go(target.clone())),
            );
        }
    }
    row_el
        .child(small(p, when).w(110.0))
        .child(small(p, size).w(140.0))
}

fn footer(s: &AppState, d: &FilesDialog, p: &Palette) -> El {
    let open = d.mode == FilesMode::Open;
    let mut out = col().w_full().gap(6.0);
    if !open {
        out = out.child(
            row()
                .w_full()
                .center_y()
                .gap(10.0)
                .child(small(p, d.estimate()).grow(1.0)),
        );
        if let Ok(target) = d.target()
            && target.exists()
        {
            out = out.child(
                text("A file with this name is already here. Choose another name to keep it.")
                    .key("files-name-taken")
                    .font(p.font_label())
                    .color(p.danger)
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
            );
        }
    }
    if let Some(error) = &d.error {
        out = out.child(
            text(error.clone())
                .key("files-error")
                .w_full()
                .min_w(0.0)
                .wrap_anywhere()
                .font(p.font_label())
                .color(p.danger),
        );
    }
    let hint = if open && d.view == FilesView::External {
        "Paste a crtalo://join/... share link and press Connect".into()
    } else if d.view == FilesView::Projects {
        match &d.selected_project {
            Some(path) => files::display(path),
            None => "Click a project or press Enter to view its drawings".into(),
        }
    } else if open && d.merge_compare == Some(false) && !d.merge_picks.is_empty() {
        format!(
            "To merge, in order: {}",
            d.merge_picks
                .iter()
                .map(|path| files::display(path))
                .collect::<Vec<_>>()
                .join(" · ")
        )
    } else if open {
        match &d.selected {
            Some(path) => files::display(path),
            None => "Double-click a drawing, or select it and press Enter".into(),
        }
    } else {
        d.target()
            .map(|t| format!("Saves to {}", files::display(&t)))
            .unwrap_or_default()
    };
    let confirm_label = if open && d.view == FilesView::External {
        if s.collab.connecting {
            "Connecting…"
        } else {
            "Connect"
        }
    } else if d.view == FilesView::Projects {
        "Open project"
    } else if d.merge_compare.is_some() {
        if d.merge_compare == Some(true) {
            "Compare"
        } else {
            "Merge"
        }
    } else if open {
        "Open"
    } else {
        "Save"
    };
    let mut actions = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(small(p, hint).truncate_head().grow(1.0));
    if open
        && !matches!(d.view, FilesView::External | FilesView::Projects)
        && let Some(sel) = d.selected.clone()
    {
        actions = actions.child(
            button(p, "Reveal", false)
                .key("files-reveal-selected")
                .label("Reveal selected drawing in the file manager")
                .on_press(move |s: &mut AppState| s.projects_reveal(&sel)),
        );
    }
    if open && d.merge_compare == Some(false) {
        actions = actions.child(
            button(p, "Add to merge", false)
                .key("files-add-merge")
                .on_press(|s: &mut AppState| s.files_add_merge_pick()),
        );
    }
    out.child(
        actions
            .child(
                button(p, "Cancel", false)
                    .key("files-cancel")
                    .on_press(|s: &mut AppState| s.close_files()),
            )
            .child(
                button(p, confirm_label, true)
                    .key("files-confirm")
                    .on_press(|s: &mut AppState| s.files_confirm()),
            ),
    )
}
