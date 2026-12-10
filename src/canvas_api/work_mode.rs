//! The two tools that belong to the editor agent itself: reading one of its reference files, and
//! choosing the working mode, which sets the draft's defaults and review warnings.
use super::args::{Object, Problems};
use super::{Draft, Mode, Outcome, Profile, ToolResult, skill};
use serde_json::{Value, json};

/// Returns the text of one file of the crtalo skill, such as hand-drawing.md.
pub(super) fn read_skill(arguments: &Value) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", &[("file", &["path"])], &mut problems);
    let file = call.text("file", 200, &mut problems);
    problems.check()?;
    let Some(file) = file else {
        return Ok(ToolResult::error(format!(
            "read_skill needs a file. Available: {}",
            available()
        )));
    };
    match skill::file(file.trim()) {
        Some(found) => Ok(ToolResult::ok(
            json!({"file": found.path, "text": found.text}),
        )),
        None => Ok(ToolResult::error(format!(
            "No skill file {file}. Available: {}",
            available()
        ))),
    }
}

/// Switches the working mode of the draft. Later calls use this mode's defaults and warnings.
pub(super) fn set_mode(draft: &mut Draft, arguments: &Value) -> Outcome {
    if draft.profile != Profile::Editor {
        return Ok(ToolResult::error(
            "set_mode is only available to the editor agent",
        ));
    }
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", &[("mode", &[])], &mut problems);
    let names: Vec<&str> = Mode::ALL.iter().map(|mode| mode.name()).collect();
    let mode = call.one_of(
        "mode",
        &names,
        |text| Mode::ALL.into_iter().find(|mode| mode.name() == text),
        &[],
        &mut problems,
    );
    problems.check()?;
    let Some(mode) = mode else {
        return Ok(ToolResult::error(format!(
            "set_mode needs a mode: {}",
            names.join(", ")
        )));
    };
    draft.mode = mode;
    Ok(ToolResult::ok(json!({"mode": mode.name()})))
}

fn available() -> String {
    skill::FILES
        .iter()
        .map(|file| file.path)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::*;
    use crate::scene::Document;

    fn draft(profile: Profile) -> Draft {
        Draft::new(Document::default(), 0, profile, Mode::Draw)
    }

    #[test]
    fn read_skill_returns_the_skill_and_refuses_anything_else() {
        let mut d = draft(Profile::Editor);
        let value = run(&mut d, "read_skill", json!({"file":"SKILL.md"}));
        assert_eq!(value["file"], "SKILL.md");
        assert_eq!(value["text"], skill::file("SKILL.md").unwrap().text);
        let value = run(&mut d, "read_skill", json!({"file":"hand-drawing.md"}));
        assert!(value["text"].as_str().unwrap().len() > 100);
        for bad in ["../Cargo.toml", "/etc/passwd", "missing.md"] {
            let message = fails(&mut d, "read_skill", json!({"file": bad}));
            assert!(message.contains("Available"), "{bad}: {message}");
            assert!(message.contains("hand-drawing.md"), "{message}");
        }
    }

    #[test]
    fn set_mode_switches_the_working_mode_and_refuses_unknown_modes() {
        let mut d = draft(Profile::Editor);
        assert_eq!(d.mode, Mode::Draw);
        let value = run(&mut d, "set_mode", json!({"mode":"tidy"}));
        assert_eq!(value["mode"], "tidy");
        assert_eq!(d.mode, Mode::Tidy);
        let message = fails(&mut d, "set_mode", json!({"mode":"sketch"}));
        assert!(
            message.contains("draw, annotate, diagram, tidy"),
            "{message}"
        );
        assert_eq!(d.mode, Mode::Tidy);
    }

    #[test]
    fn set_mode_is_only_for_the_editor() {
        let mut headless = draft(Profile::Headless);
        let message = fails(&mut headless, "set_mode", json!({"mode":"tidy"}));
        assert!(message.contains("editor agent"), "{message}");
        assert_eq!(headless.mode, Mode::Draw);
        let mut live = draft(Profile::Live);
        let message = fails(&mut live, "set_mode", json!({"mode":"tidy"}));
        assert!(message.contains("not available"), "{message}");
        assert_eq!(live.mode, Mode::Draw);
    }
}
