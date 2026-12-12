//! The blank-canvas quick starts: way-in buttons shown only on a new drawing, only while no
//! tour or dialog is up, and only until the person dismisses them. Every button does the real
//! thing (the pen really picks up, Paste really pastes) rather than opening a tutorial.
use super::{Palette, button, centred, panel, scroll_body, small, title};
use crate::app::files::recent_name;
use crate::app::{AppState, Command, Popover, Tool};
use rune::{El, col, el, row};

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
        .child(small(
            p,
            "Pick a way in. Everything lands on the canvas ready to edit, and one undo takes it back.",
        ));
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
                .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Pen), tx)),
            button(p, "Diagram", false)
                .key("quick-start-diagram")
                .h(42.0)
                .help("Insert menu (/) — swimlanes, ERD, tables, charts, timelines")
                .on_press(|s: &mut AppState| {
                    s.popover = Some(Popover::DiagramMenu);
                }),
        ))
        .child(pair(
            button(p, "Annotate", false)
                .key("quick-start-annotate")
                .h(42.0)
                .help("Callout (K) — drag from a spot to a note")
                .on_press_tx(|s: &mut AppState, tx| s.run(Command::SelectTool(Tool::Callout), tx)),
            button(p, "Presentation", false)
                .key("quick-start-present")
                .h(42.0)
                .help("Storyboard starter — three frames to frame as scenes (X), then F5 presents")
                .on_press(|s: &mut AppState| s.insert_builtin_template("storyboard")),
        ))
        .child(pair(
            button(p, "Paste", false)
                .key("quick-start-paste")
                .h(42.0)
                .help("Paste from the clipboard (Ctrl+V)")
                .on_press_tx(|s: &mut AppState, tx| s.run(Command::Paste, tx)),
            button(p, "Ask AI", false)
                .key("quick-start-ai")
                .h(42.0)
                .help("Ask AI (Ctrl+K) — draw, diagram, annotate or tidy from a sentence")
                .on_press(|s: &mut AppState| s.show_prompt()),
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button(p, "Templates…", false)
                        .key("quick-start-templates")
                        .grow(1.0)
                        .h(42.0)
                        .help("Flowcharts, swimlanes, kanban, meeting notes and your own templates")
                        .on_press(|s: &mut AppState| s.open_templates_mode()),
                )
                .child(
                    button(p, "Commands · Ctrl+Shift+P", false)
                        .key("quick-start-commands")
                        .grow(1.0)
                        .h(42.0)
                        .help("Every action in the app, searchable")
                        .on_press(|s: &mut AppState| s.open_command_palette()),
                ),
        );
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
            body = body.child(
                button(p, recent_name(item), false)
                    .key(format!("quick-start-recent-{index}"))
                    .w_full()
                    .help(path.display().to_string())
                    .on_press(move |s: &mut AppState| s.open_recent(path.clone())),
            );
        }
    }
    // Templates the person actually inserted, most recent first. Decided from
    // cached state (see quick_start_recent_templates): shared entries only for
    // the current project, stale ones pruned on library refresh or failed insert.
    let recent_templates = s.quick_start_recent_templates();
    if !recent_templates.is_empty() {
        body = body.child(small(p, "RECENT TEMPLATES"));
        for (index, entry) in recent_templates.iter().enumerate() {
            let kind = entry.kind.clone();
            let key = entry.key.clone();
            let label = match entry.kind.as_str() {
                "shared" => format!(
                    "{} · {}",
                    entry.name,
                    entry.owner_label.as_deref().unwrap_or("Shared")
                ),
                "user" => format!("{} · My template", entry.name),
                _ => entry.name.clone(),
            };
            let help = match entry.kind.as_str() {
                "shared" => {
                    "Shared project template (.crtalo/templates) — inserts a fresh copy".to_string()
                }
                "user" => "My template — inserts a fresh copy".to_string(),
                _ => "Built-in template — inserts a fresh copy".to_string(),
            };
            body = body.child(
                button(p, label, false)
                    .key(format!("quick-start-recent-template-{index}"))
                    .w_full()
                    .help(help)
                    .on_press(move |s: &mut AppState| match kind.as_str() {
                        "shared" => s.insert_shared_template(&key),
                        "user" => s.insert_user_template(&key),
                        _ => s.insert_builtin_template(&key),
                    }),
            );
        }
    }
    body = body.child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(small(p, "New here? Press R for a box, or P then drag to sketch."))
            .child(el().grow(1.0))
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
