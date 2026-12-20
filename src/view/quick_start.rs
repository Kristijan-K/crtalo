//! The blank-canvas quick starts: way-in buttons shown only on a new drawing, only while no
//! tour or dialog is up, and only until the person dismisses them. Every button does the real
//! thing (the pen really picks up, Paste really pastes) rather than opening a tutorial.
//!
//! A waiting recovery copy is offered inside the top of this card, in normal layout, so the
//! card and the offer never cover each other. Recent drawings are offered with thumbnails
//! prepared by the app's poll (`ensure_quick_start_previews`, reusing File/Open's cache and
//! worker); until a preview is ready — pending, empty, oversized, unreadable or failed —
//! the row shows the same fallback tile File/Open uses.
use super::recovery;
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::files::recent_name;
use crate::app::{AppState, Command, Tool};
use rune::{El, col, el, row, text};

/// The quick-start card, centred on a blank canvas. Drawn by the chrome in place of the old
/// one-line hint; the wrapping panel keeps the hint's key so layout tests still find it.
pub(super) fn card(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 560.0_f32.min((w - 32.0).max(280.0));
    let mut body = col()
        .key("quick-start")
        .w(width)
        .max_h((h - 120.0).max(220.0))
        .padding(p.sp(18.0).max(12.0))
        .gap(p.sp(12.0).max(8.0))
        .child(title(p, "Start something"))
        .child(super::muted_wrap(
            p,
            "Pick a way in. Everything lands on the canvas ready to edit, and one undo takes it back.",
        ));
    // A waiting recovery copy is decided here, before the ways in: in normal layout at the
    // top of the card, reachable by keyboard in focus order, never under another element.
    if let Some(offer) = recovery::offer_row(s, p) {
        body = body.child(offer);
    }
    let pair = |a: El, b: El| {
        row()
            .w_full()
            .gap(8.0)
            .child(a.grow(1.0))
            .child(b.grow(1.0))
    };
    body = body
        .child(pair(
            button(p, "Draw", true)
                .key("quick-start-draw")
                .h(42.0)
                .help("Pen (P) — sketch anywhere on the canvas")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                    s.run(Command::SelectTool(Tool::Pen), tx)
                }),
            button(p, "Open file", false)
                .key("quick-start-open")
                .h(42.0)
                .help("Open drawing (Ctrl+O) — pick a drawing file to keep working on")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.open_file(tx)),
        ))
        .child(pair(
            button(p, "Insert image", false)
                .key("quick-start-image")
                .h(42.0)
                .help("Image (I) — insert a picture to draw over and annotate")
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.choose_image(tx)),
            button(p, "Ask AI", false)
                .key("quick-start-ai")
                .h(42.0)
                .help("Ask AI (Ctrl+K) — draw, diagram, annotate or tidy from a sentence")
                .on_press(|s: &mut AppState| s.show_prompt()),
        ))
        // Commands on its own full-width row, without the shortcut in its label; the
        // Ctrl+Shift+P shortcut itself keeps working.
        .child(
            button(p, "Commands", false)
                .key("quick-start-commands")
                .w_full()
                .h(42.0)
                .help("Every action in the app, searchable (Ctrl+Shift+P)")
                .on_press(|s: &mut AppState| s.open_command_palette()),
        );
    // Up to three recent drawings that still exist, most recent first: a thumbnail on the
    // left, the name on the right (truncated, with the full name and path in the row's
    // accessible label and help), and the whole row opens via the existing guarded path.
    let recents: Vec<_> = s
        .recents
        .files
        .iter()
        .filter(|item| item.path.is_file())
        .take(3)
        .collect();
    if !recents.is_empty() {
        body = body.child(small(p, "RECENT"));
        for (index, item) in recents.iter().enumerate() {
            let path = item.path.clone();
            let name = recent_name(item);
            let preview = s
                .quick_start_previews
                .iter()
                .find(|preview| preview.path == item.path);
            let thumb = match preview {
                Some(preview) => super::files::preview_box(
                    preview,
                    s.quick_start_thumbs.as_ref(),
                    [96.0, 60.0],
                    6.0,
                    p,
                    true,
                ),
                // Not prepared yet (the poll is about to): the fallback tile, with no
                // preview job built here in the view.
                None => fallback_tile(p),
            };
            body = body.child(
                row()
                    .key(format!("quick-start-recent-{index}"))
                    .w_full()
                    .gap(10.0)
                    .px(6.0)
                    .py(6.0)
                    .radius(8.0)
                    .fill(p.wash.alpha(0.55))
                    .border(1.0, p.border)
                    .hover_fill(p.wash)
                    .cursor(rune::Cursor::Pointer)
                    .role("button")
                    .label(format!("Open {name} — {}", item.path.display()))
                    .help(item.path.display().to_string())
                    .focusable(true)
                    .on_press(move |s: &mut AppState| s.open_recent(path.clone()))
                    .child(thumb)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(name).font(p.font_body()).color(p.ink).truncate())
                            .child(small(p, crate::app::files::display(&item.path)).truncate()),
                    ),
            );
        }
    }
    body = body.child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                super::muted_wrap(p, "New here? Press R for a box, or P then drag to sketch.")
                    .grow(1.0),
            )
            .child(
                button(p, "Dismiss", false)
                    .key("quick-start-dismiss")
                    .label("Dismiss quick starts")
                    .help("Hide this card. Bring it back any time from the command palette (Ctrl+Shift+P, “Show quick starts”).")
                    .on_press(|s: &mut AppState| s.dismiss_quick_start()),
            ),
    );
    centred(
        w,
        h,
        panel(p)
            .key("empty-hint")
            .w(width)
            .max_h((h - 32.0).max(220.0))
            .child(scroll_body("quick-start-scroll", body)),
    )
}

/// The tile a recent drawing shows until (or unless) its preview is drawn.
fn fallback_tile(p: &Palette) -> El {
    el().size(96.0, 60.0)
        .radius(6.0)
        .fill(p.wash.alpha(0.5))
        .border(1.0, p.border)
        .clip_rounded(6.0)
        .child(
            col()
                .absolute(0.0, 0.0)
                .size(96.0, 60.0)
                .center()
                .child(small(p, "No preview")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::app::files::{Preview, RecentItem, THUMB_NONE, THUMB_PENDING};
    use crate::app::recovery::Offer;
    use crate::app::tests::{rect_at, state};
    use crate::scene::{Document, Store};
    use chrono::NaiveDate;
    use rune::{Env, Runtime};
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU8;
    use std::sync::{Arc, OnceLock};

    fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
        let mut rt = Runtime::new(
            s,
            super::super::view,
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

    fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rect_of(rt, key);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    fn inside(outer: [f32; 4], inner: [f32; 4]) -> bool {
        inner[0] >= outer[0] - 0.5
            && inner[1] >= outer[1] - 0.5
            && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
            && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
    }

    fn any_text_contains(rt: &Runtime<AppState>, needle: &str) -> bool {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.text)
            .any(|t| t.contains(needle))
    }

    fn offer(path: PathBuf) -> Offer {
        Offer {
            path,
            when: NaiveDate::from_ymd_opt(2026, 12, 12)
                .unwrap()
                .and_hms_opt(9, 41, 0)
                .unwrap(),
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crtalo-qs-{tag}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_drawing(path: &std::path::Path) {
        let mut doc = Document::default();
        doc.elements.push(rect_at("a", 0.0, 0.0));
        std::fs::write(path, serde_json::to_vec(&doc).unwrap()).unwrap();
    }

    #[test]
    fn five_actions_without_templates_and_commands_without_a_shortcut_label() {
        let mut s = state();
        // Stored recent-template history exists but is never offered on this card.
        s.command_palette.recent_templates =
            vec![crate::app::command_palette::RecentTemplate::user(
                "retro",
                "Retro",
            )];
        let rt = rt_sized(s, 1400.0, 900.0);
        for key in [
            "quick-start-draw",
            "quick-start-open",
            "quick-start-image",
            "quick-start-ai",
            "quick-start-commands",
            "quick-start-dismiss",
        ] {
            assert!(has(&rt, key), "{key} is one of the five actions");
        }
        assert!(
            !has(&rt, "quick-start-templates"),
            "Templates… left the quick-start card"
        );
        assert!(
            !rt.elements().iter().any(|e| e
                .key
                .as_deref()
                .is_some_and(|k| k.starts_with("quick-start-recent-template"))),
            "recent templates are not offered on the quick-start card"
        );
        let commands_el = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("quick-start-commands"))
            .unwrap();
        assert_eq!(
            commands_el.label.as_deref(),
            Some("Commands"),
            "the shortcut left the Commands button's label"
        );
        assert!(
            rt.elements()
                .into_iter()
                .filter_map(|e| e.text)
                .any(|t| t == "Commands"),
            "the button reads Commands, without the shortcut"
        );
        let commands = rect_of(&rt, "quick-start-commands");
        let card = rect_of(&rt, "empty-hint");
        assert!(
            commands[2] > (card[2] - card[0]) * 0.8,
            "Commands spans the card's width: {commands:?} in {card:?}"
        );
        assert!(
            !rt.state.command_palette.recent_templates.is_empty(),
            "stored recent-template history is untouched"
        );
    }

    #[test]
    fn a_recovery_offer_sits_inside_the_card_and_dismissing_the_card_reveals_the_banner() {
        let copy = temp_dir("offer").join("untitled-1-x.rune-canvas.json");
        std::fs::write(&copy, b"{}").unwrap();
        let mut s = state();
        s.recovery.offer = Some(offer(copy.clone()));
        let mut rt = rt_sized(s, 920.0, 640.0);
        let card = rect_of(&rt, "empty-hint");
        for key in ["recovery-offer", "recover-drawing", "discard-recovery"] {
            assert!(has(&rt, key), "{key} is offered");
            assert!(
                inside(card, rect_of(&rt, key)),
                "{key} sits inside the quick-start card, even at 920x640"
            );
        }
        assert!(
            any_text_contains(&rt, "09:41"),
            "the offer names its timestamp"
        );
        assert!(
            !has(&rt, "recovery-banner"),
            "no floating banner duplicates the in-card offer"
        );
        // Dismissing the card must not dismiss or discard the offer: the standalone,
        // window-bounded banner takes over.
        click(&mut rt, "quick-start-dismiss");
        assert!(rt.state.quick_start_dismissed);
        assert!(
            rt.state.recovery.offer.is_some(),
            "dismissing quick starts leaves the recovery offer available"
        );
        assert!(has(&rt, "recovery-banner"), "the standalone banner appears");
        let banner = rect_of(&rt, "recovery-banner");
        assert!(
            banner[0] >= 0.0 && banner[0] + banner[2] <= 920.0,
            "the banner is window-bounded: {banner:?}"
        );
        let _ = std::fs::remove_dir_all(copy.parent().unwrap());
    }

    #[test]
    fn discarding_the_offered_copy_trashes_only_that_copy() {
        let dir = temp_dir("discard");
        let copy = dir.join("untitled-1-x.rune-canvas.json");
        std::fs::write(&copy, b"{}").unwrap();
        let mut s = state();
        s.recovery.offer = Some(offer(copy.clone()));
        let mut rt = rt_sized(s, 1400.0, 900.0);
        click(&mut rt, "discard-recovery");
        assert!(!copy.exists(), "the offered copy was discarded");
        let trash = dir.join("trash");
        assert_eq!(
            std::fs::read_dir(&trash).unwrap().count(),
            1,
            "only the offered copy went to the trash"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_offer_that_cannot_run_explains_itself_instead_of_offering_recover() {
        // One committed (but element-free) change: the canvas is no longer the blank the
        // guarded recovery path accepts, so Recover would be inert.
        let mut s = state();
        let mut doc = Document::default();
        doc.meta.title = "Work in progress".into();
        s.store = Store::new(Document::default()).unwrap();
        s.commit(doc);
        s.recovery.offer = Some(offer(PathBuf::from("/tmp/orphan.rune-canvas.json")));
        let rt = rt_sized(s, 1400.0, 900.0);
        assert!(
            has(&rt, "quick-start"),
            "the card still shows on an empty canvas"
        );
        assert!(
            !has(&rt, "recover-drawing"),
            "no inert Recover action is offered"
        );
        assert!(
            has(&rt, "discard-recovery"),
            "Discard still affects only the copy"
        );
        assert!(
            any_text_contains(&rt, "Return to a blank drawing to recover this copy."),
            "the explanation is in the card's normal layout"
        );
    }

    #[test]
    fn opening_a_recent_row_opens_it_without_losing_the_recovery_offer() {
        let dir = temp_dir("open-recent");
        let file = dir.join("demo.rune-canvas.json");
        write_drawing(&file);
        let orphan = dir.join("untitled-1-x.rune-canvas.json");
        let mut s = state();
        s.recovery.offer = Some(offer(orphan.clone()));
        s.recents.files = vec![RecentItem {
            path: file.clone(),
            at: 1,
            title: Some("Demo drawing".into()),
        }];
        let mut rt = rt_sized(s, 1400.0, 900.0);
        assert!(has(&rt, "quick-start-recent-0"));
        click(&mut rt, "quick-start-recent-0");
        assert_eq!(rt.state.file.as_deref(), Some(file.as_path()));
        assert!(
            rt.state.recovery.offer.is_some(),
            "opening a recent drawing does not implicitly discard the orphaned copy"
        );
        assert_eq!(rt.state.recovery.offer.unwrap().path, orphan);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_rows_skip_missing_files_truncate_long_names_and_show_fallback_tiles() {
        let dir = temp_dir("recents");
        let file = dir.join("demo.rune-canvas.json");
        write_drawing(&file);
        let long = "A very long drawing title that goes on and on and on and on and on";
        let mut s = state();
        s.recents.files = vec![
            RecentItem {
                path: dir.join("gone.rune-canvas.json"),
                at: 3,
                title: Some("Gone".into()),
            },
            RecentItem {
                path: file.clone(),
                at: 2,
                title: Some(long.into()),
            },
        ];
        s.quick_start_previews = vec![Preview {
            path: file.clone(),
            label: long.into(),
            at: 2,
            missing: false,
            thumb: Arc::new(OnceLock::new()),
            state: Arc::new(AtomicU8::new(THUMB_NONE)),
        }];
        let rt = rt_sized(s, 560.0, 700.0);
        assert!(
            has(&rt, "quick-start-recent-0"),
            "the existing file is offered"
        );
        assert!(
            !has(&rt, "quick-start-recent-1"),
            "the missing file is skipped, never opened silently"
        );
        let row = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("quick-start-recent-0"))
            .unwrap();
        assert!(
            row.label.as_deref().is_some_and(
                |l| l.contains(long) && l.contains(file.display().to_string().as_str())
            ),
            "the full name and path stay in the row's accessible text: {:?}",
            row.label
        );
        assert!(
            any_text_contains(&rt, "No preview"),
            "a drawing with no thumbnail yet gets the fallback tile"
        );
        let card = rect_of(&rt, "empty-hint");
        assert!(
            inside(card, rect_of(&rt, "quick-start-recent-0")),
            "the recent row fits the card at a narrow window"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pending_preview_shows_the_drawing_preview_tile() {
        let dir = temp_dir("pending");
        let file = dir.join("demo.rune-canvas.json");
        write_drawing(&file);
        let mut s = state();
        s.recents.files = vec![RecentItem {
            path: file.clone(),
            at: 1,
            title: Some("Demo".into()),
        }];
        s.quick_start_previews = vec![Preview {
            path: file.clone(),
            label: "Demo".into(),
            at: 1,
            missing: false,
            thumb: Arc::new(OnceLock::new()),
            state: Arc::new(AtomicU8::new(THUMB_PENDING)),
        }];
        let rt = rt_sized(s, 1400.0, 900.0);
        assert!(
            any_text_contains(&rt, "Drawing preview…"),
            "a pending thumbnail gets the existing fallback tile"
        );
        assert_eq!(rt.state.modal, Modal::None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
