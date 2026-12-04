//! The History panel: the named versions of a saved drawing, with Save, Preview, Restore and
//! Rename. It sits under the top bar on the right and lists the newest versions first.
use super::{Palette, button, panel, small, title};
use crate::app::AppState;
use rune::tok::type_;
use rune::{El, col, row, text};

/// How many of the newest versions the panel lists; the rest stay on disk.
const SHOWN: usize = 40;
const WIDTH: f32 = 300.0;

pub(super) fn panel_view(root: El, s: &AppState, w: f32, p: &Palette) -> El {
    if !s.versions.open {
        return root;
    }
    let mut body = col().gap(8.0).padding(12.0);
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
            button(p, "Save version (Ctrl+Alt+S)", false)
                .key("history-save")
                .w_full()
                .on_press(|s: &mut AppState| s.save_version_now()),
        );
        if s.versions.list.is_empty() {
            body = body.child(small(p, "No versions yet."));
        }
        for version in s.versions.list.iter().rev().take(SHOWN) {
            body = body.child(version_row(s, version, p));
        }
        if let Some((_, document)) = &s.versions.preview {
            body = body.child(small(p, format!("Previewing: {}", document.meta.title)));
            body = body.child(
                button(p, "Back to the drawing", false)
                    .key("history-back")
                    .on_press(|s: &mut AppState| s.end_preview()),
            );
        }
    }
    root.child(
        panel(p)
            .key("history-panel")
            .absolute(w - WIDTH - 16.0, 72.0)
            .w(WIDTH)
            .child(body),
    )
}

fn version_row(s: &AppState, version: &crate::app::history::Version, p: &Palette) -> El {
    let path = version.path.clone();
    let name: El = match s
        .versions
        .renaming
        .as_ref()
        .filter(|(at, _)| at == &version.path)
    {
        Some((_, edit)) => rune::text_input(edit, type_::LABEL)
            .key(format!("history-rename-{}", version.path.display()))
            .label("Version name")
            .single_line()
            .color(p.ink)
            .caret(p.accent, p.wash)
            .w_full()
            .h(20.0)
            .on_edit(|s: &mut AppState| {
                &mut s
                    .versions
                    .renaming
                    .as_mut()
                    .expect("renders only while renaming")
                    .1
            })
            .on_submit(|s: &mut AppState, _| s.finish_rename_version())
            .on_key(|s: &mut AppState, key, _tx| {
                if matches!(key.key, rune::Key::Escape) {
                    s.versions.renaming = None;
                    true
                } else {
                    false
                }
            }),
        None => {
            let shown = if version.name.is_empty() {
                "Untitled version".to_owned()
            } else {
                version.name.clone()
            };
            text(shown).font(type_::BODY).color(p.ink)
        }
    };
    let rename_path = path.clone();
    let rename_name = version.name.clone();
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
