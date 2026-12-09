//! The History panel: the named versions of a saved drawing, with Save, Preview, Restore and
//! Rename. It sits under the top bar on the right and lists the newest versions first.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use crate::shortcut_text::shortcut_label;
use rune::{El, col, row, text};

const WIDTH: f32 = 300.0;

pub(super) fn panel_width(scale: f32) -> f32 {
    (WIDTH * scale).round().max(232.0)
}

pub(super) fn panel_view(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    if !s.versions.open {
        return root;
    }
    let panel_w = panel_width(p.scale);
    let mut body = col()
        .gap(p.sp(8.0).max(5.0))
        .padding(p.sp(12.0).max(8.0));
    body = body.child(
        row().center_y().child(title(p, "History").grow(1.0)).child(
            button(p, "Close", false)
                .key("history-close")
                .on_press(|s: &mut AppState| s.close_history()),
        ),
    );
    if s.file.is_none() {
        body = body.child(small(p, "Save this drawing to keep named versions of it."));
    } else {
        body = body.child(
            button(p, &*shortcut_label("Save version (Ctrl+Alt+S)"), false)
                .key("history-save")
                .w_full()
                .on_press(|s: &mut AppState| s.save_version_now()),
        );
        if s.versions.list.is_empty() {
            body = body.child(small(p, "No versions yet."));
        } else {
            let mut paging = row().key("history-paging").center_y().gap(4.0).child(
                small(
                    p,
                    format!("{} / {}", s.versions.page + 1, s.versions.pages()),
                )
                .grow(1.0),
            );
            if s.versions.page > 0 {
                paging = paging
                    .child(
                        button(p, "«", false)
                            .key("history-first")
                            .label("Newest versions")
                            .on_press(|s: &mut AppState| s.history_first()),
                    )
                    .child(
                        button(p, "Newer", false)
                            .key("history-newer")
                            .on_press(|s: &mut AppState| s.history_newer()),
                    );
            }
            if s.versions.page + 1 < s.versions.pages() {
                paging = paging
                    .child(
                        button(p, "Older", false)
                            .key("history-older")
                            .on_press(|s: &mut AppState| s.history_older()),
                    )
                    .child(
                        button(p, "»", false)
                            .key("history-last")
                            .label("Oldest versions")
                            .on_press(|s: &mut AppState| s.history_last()),
                    );
            }
            body = body.child(paging);
            if let Some((_, document)) = &s.versions.preview {
                body = body.child(small(p, format!("Previewing: {}", document.meta.title)));
                body = body.child(
                    button(p, "Back to the drawing", false)
                        .key("history-back")
                        .on_press(|s: &mut AppState| s.end_preview()),
                );
            }
            let mut list = col().key("history-list").w_full().gap(8.0);
            for version in s.versions.visible() {
                list = list.child(version_row(s, version, p));
            }
            // Keep navigation and preview controls visible, even on a short window, and clear the minimap.
            let bottom_reserve = if minimap_shown {
                20.0 + super::minimap::MINIMAP_H + 12.0
            } else {
                76.0
            };
            let reserved = if s.versions.preview.is_some() {
                254.0 + bottom_reserve
            } else {
                194.0 + bottom_reserve
            };
            body = body.child(
                col()
                    .key("history-scroll")
                    .w_full()
                    .max_h((h - reserved).max(90.0))
                    .shrink()
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(list),
            );
        }
    }
    let x = (w - panel_w - 16.0).max(8.0);
    root.child(
        panel(p)
            .key("history-panel")
            .absolute(x, 72.0)
            .w(panel_w)
            .child(body),
    )
}

fn version_row(s: &AppState, version: &crate::app::history::Version, p: &Palette) -> El {
    let path = version.path.clone();
    let name: El = match s
        .versions
        .renaming
        .as_ref()
        .filter(|at| *at == &version.path)
    {
        Some(_) => rune::text_input(&s.versions.rename_edit, p.font_label())
            .key(format!("history-rename-{}", version.path.display()))
            .label("Version name")
            .single_line()
            .color(p.ink)
            .caret(p.accent, p.wash)
            .w_full()
            .h(p.sp(20.0).max(16.0))
            .on_edit(|s: &mut AppState| &mut s.versions.rename_edit)
            .on_submit(|s: &mut AppState, _| s.finish_rename_version())
            .on_input_key(|s: &mut AppState, key, _tx| {
                if matches!(key.key, rune::Key::Escape) {
                    s.versions.renaming = None;
                    true
                } else {
                    false
                }
            }),
        None => {
            let name = version.name.as_deref().unwrap_or("Unavailable version");
            let shown = if name.is_empty() {
                "Untitled version".to_owned()
            } else {
                name.to_owned()
            };
            text(shown).font(p.font_body()).color(p.ink)
        }
    };
    let rename_path = path.clone();
    let rename_name = version.name.clone().unwrap_or_default();
    let preview_path = path.clone();
    let restore_path = path.clone();
    let when = version.when.format("%b %-d, %H:%M").to_string();
    let when = if version.automatic {
        format!("{when} · automatic")
    } else {
        when
    };
    col()
        .key(format!("history-row-{}", version.path.display()))
        .gap(4.0)
        .child(name)
        .child(small(p, when))
        .child(
            row()
                .gap(6.0)
                .child(
                    button(p, "Preview", false)
                        .key(format!("history-preview-{}", version.path.display()))
                        .on_press(move |s: &mut AppState| s.preview_version(preview_path.clone())),
                )
                .child(
                    button(p, "Restore", false)
                        .key(format!("history-restore-{}", version.path.display()))
                        .on_press(move |s: &mut AppState| s.restore_version(&restore_path)),
                )
                .child(
                    button(p, "Rename", false)
                        .key(format!("history-rename-button-{}", version.path.display()))
                        .on_press(move |s: &mut AppState| {
                            s.begin_rename_version(rename_path.clone(), &rename_name)
                        }),
                ),
        )
}
