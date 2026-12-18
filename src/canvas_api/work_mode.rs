//! The two tools that belong to the editor agent itself: reading one of its reference files, and
//! choosing the working mode, which sets the draft's defaults and review warnings.
use super::args::{Object, Problems};
use super::{Draft, Mode, Outcome, Profile, ToolResult, skill};
use serde_json::{Value, json};

/// The most text bytes one skill read returns. A program's answer (result plus logs) is capped at
/// 64 KiB (script.rs MAX_OUTPUT_BYTES) and a larger result is cut mid-text, so a longer file is
/// read in pages: each page is at most this many bytes, and `next_offset` names the next one.
pub const PAGE_BYTES: usize = 24 * 1024;

/// Returns the text of one file of the crtalo skill, such as hand-drawing.md.
///
/// `{file}` returns the whole file when it fits one page, and otherwise its first page. `{file,
/// offset}` continues at a byte offset (a previous `next_offset`), and `{file, section}` returns one
/// markdown section (its heading through the line before the next heading of the same or a higher
/// level), paged the same way with `offset` counting inside the section. Every answer names its
/// `offset`, `end`, `file_bytes`, `total_bytes` (of the text read) and `next_offset` (null when done).
pub(super) fn read_skill(arguments: &Value) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[("file", &["path"]), ("offset", &[]), ("section", &[])],
        &mut problems,
    );
    let file = call.text("file", 200, &mut problems);
    let offset = call.integer("offset", 0..=u32::MAX as u64, &mut problems);
    let section = call.text("section", 200, &mut problems);
    problems.check()?;
    let Some(file) = file else {
        return Ok(ToolResult::error(format!(
            "read_skill needs a file. Available: {}",
            available()
        )));
    };
    let Some(found) = skill::file(file.trim()) else {
        return Ok(ToolResult::error(format!(
            "No skill file {file}. Available: {}",
            available()
        )));
    };
    let read = match read_page(found.text, offset.unwrap_or(0) as usize, section.as_deref()) {
        Ok(read) => read,
        Err(message) => return Ok(ToolResult::error(format!("{}: {message}", found.path))),
    };
    let section = match &read.section {
        Some((title, level)) => json!({"title": title, "level": level}),
        None => Value::Null,
    };
    Ok(ToolResult::ok(json!({
        "file": found.path,
        "text": read.text,
        "section": section,
        "offset": read.offset,
        "end": read.end,
        "file_bytes": found.text.len(),
        "total_bytes": read.total,
        "next_offset": read.next,
        "paged": read.offset > 0 || read.next.is_some(),
    })))
}

/// One page of a skill file, or of one of its sections.
struct Page {
    text: String,
    /// Where the page starts, after rounding the requested offset down to a character boundary.
    offset: usize,
    end: usize,
    /// The length of the text read: the whole file, or the section.
    total: usize,
    next: Option<usize>,
    /// The section's title and heading level, when one was asked for.
    section: Option<(String, usize)>,
}

/// The page of `file_text` at `offset`, of the section `section` when one is named.
fn read_page(file_text: &str, offset: usize, section: Option<&str>) -> Result<Page, String> {
    let (body, section) = match section {
        None => (file_text, None),
        Some(wanted) => {
            let found = find_section(file_text, wanted)?;
            let body = &file_text[found.start..found.end];
            (body, Some((found.title, found.level)))
        }
    };
    if offset > body.len() {
        return Err(format!(
            "offset {offset} is past the end: the text read has {} bytes",
            body.len()
        ));
    }
    let start = floor_boundary(body, offset);
    let end = page_end(body, start);
    Ok(Page {
        text: body[start..end].to_owned(),
        offset: start,
        end,
        total: body.len(),
        next: (end < body.len()).then_some(end),
        section,
    })
}

/// Where the page starting at `start` ends: the whole rest when it fits, otherwise a line break in
/// the page's second half (so a page ends on a line), or the page's last character boundary.
fn page_end(body: &str, start: usize) -> usize {
    if body.len() - start <= PAGE_BYTES {
        return body.len();
    }
    let limit = floor_boundary(body, start + PAGE_BYTES);
    let half = floor_boundary(body, start + PAGE_BYTES / 2);
    match body[half..limit].rfind('\n') {
        Some(at) => half + at + 1,
        None => limit,
    }
}

/// The largest character boundary of `text` at or before `at`.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// A markdown section of a skill file: its title, heading level and byte range in the file.
struct Section {
    title: String,
    level: usize,
    start: usize,
    end: usize,
}

/// The section whose heading slug (`3. Checks` is `3-checks`), or the slug of any backticked name
/// in its heading (`### `canvas.stamps` and `crtalo.stamps`` answers to either), or its title is
/// `wanted`, outside code fences. Its range runs to the next heading of the same or a higher
/// level, or to the end.
fn find_section(text: &str, wanted: &str) -> Result<Section, String> {
    let mut headings: Vec<(usize, usize, String)> = Vec::new();
    let mut fenced = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && let Some((level, title)) = heading(trimmed) {
            headings.push((level, at, title));
        }
        at += line.len();
    }
    let key = slug(wanted);
    let index = headings.iter().position(|(_, _, title)| {
        !key.is_empty() && heading_keys(title).iter().any(|alias| alias == &key)
    });
    let Some(index) = index else {
        let names: Vec<&str> = headings
            .iter()
            .take(60)
            .map(|(_, _, title)| title.as_str())
            .collect();
        return Err(format!(
            "no section {wanted:?}. Sections: {}",
            names.join(", ")
        ));
    };
    let (level, start, title) = headings[index].clone();
    let end = headings[index + 1..]
        .iter()
        .find(|(next, _, _)| *next <= level)
        .map_or(text.len(), |(_, at, _)| *at);
    Ok(Section {
        title,
        level,
        start,
        end,
    })
}

/// A heading's slug and the slug of each inline-code name in it. A heading such as
/// `` `canvas.stamps` and `crtalo.stamps` `` is addressable by either function name.
fn heading_keys(title: &str) -> Vec<String> {
    let mut keys = vec![slug(title)];
    let mut rest = title;
    while let Some(open) = rest.find('`') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('`') else {
            break;
        };
        let key = slug(&rest[..close]);
        if !key.is_empty() && !keys.contains(&key) {
            keys.push(key);
        }
        rest = &rest[close + 1..];
    }
    keys
}

/// The level and title of an ATX heading line (`## Title`), or None for any other line.
fn heading(line: &str) -> Option<(usize, String)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let rest = &line[level..];
    let heading = (1..=6).contains(&level)
        && (rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace()));
    heading.then(|| (level, rest.trim().trim_end_matches('#').trim().to_owned()))
}

/// A heading's slug: its words lowercased, letters and digits only, joined by hyphens.
fn slug(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '-')
        .map(|part| {
            part.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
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
    fn a_small_file_is_read_whole_and_unpaged() {
        let mut d = draft(Profile::Headless);
        let value = run(&mut d, "read_skill", json!({"file":"SKILL.md"}));
        let full = skill::file("SKILL.md").unwrap().text;
        assert_eq!(value["text"], full);
        assert_eq!(value["offset"], 0);
        assert_eq!(value["end"], full.len());
        assert_eq!(value["total_bytes"], full.len());
        assert!(value["next_offset"].is_null(), "{value}");
        assert_eq!(value["paged"], false);
        assert!(value["section"].is_null());
    }

    #[test]
    fn an_oversized_file_comes_in_pages_that_join_back_to_the_whole() {
        for name in ["scripting.md", "function-reference.md"] {
            let full = skill::file(name).unwrap().text;
            assert!(full.len() > PAGE_BYTES, "{name} must need paging");
            let mut d = draft(Profile::Headless);
            let mut joined = String::new();
            let mut offset = 0;
            let mut pages = 0;
            loop {
                let args = if offset == 0 {
                    json!({"file": name})
                } else {
                    json!({"file": name, "offset": offset})
                };
                let value = run(&mut d, "read_skill", args);
                let text = value["text"].as_str().unwrap();
                assert!(text.len() <= PAGE_BYTES, "{name}: page of {}", text.len());
                assert_eq!(value["offset"], offset, "{name}");
                assert_eq!(value["file_bytes"], full.len(), "{name}");
                assert_eq!(value["paged"], true, "{name}");
                joined.push_str(text);
                pages += 1;
                match value["next_offset"].as_u64() {
                    Some(next) => offset = next as usize,
                    None => break,
                }
            }
            assert!(pages >= 2, "{name}: {pages} page");
            assert_eq!(joined, full, "{name}: pages must join back to the file");
        }
    }

    #[test]
    fn a_section_is_read_up_to_the_next_heading_of_its_level_or_higher() {
        let mut d = draft(Profile::Headless);
        let limits = run(
            &mut d,
            "read_skill",
            json!({"file":"scripting.md","section":"Limits"}),
        );
        assert_eq!(limits["section"]["title"], "Limits");
        assert_eq!(limits["section"]["level"], 3);
        let text = limits["text"].as_str().unwrap();
        assert!(text.starts_with("### Limits"), "{text}");
        assert!(!text.contains("### Time limits"), "{text}");
        let recipes = run(
            &mut d,
            "read_skill",
            json!({"file":"scripting.md","section":"recipes"}),
        );
        assert_eq!(recipes["section"]["level"], 2);
        let text = recipes["text"].as_str().unwrap();
        assert!(text.starts_with("## Recipes"), "{text}");
        assert!(!text.contains("## Merge another drawing"), "{text}");
        let message = fails(
            &mut d,
            "read_skill",
            json!({"file":"scripting.md","section":"Nope"}),
        );
        assert!(
            message.contains("Sections:") && message.contains("Recipes"),
            "{message}"
        );
    }

    #[test]
    fn function_reference_sections_answer_to_the_names_programs_call() {
        let mut d = draft(Profile::Headless);
        for (section, heading) in [
            ("canvas.draw", "### `canvas.draw`"),
            ("crtalo.open", "### `crtalo.open`"),
            ("crtalo.workspace.commit", "### `crtalo.workspace.begin`"),
            ("canvas.stamps", "### `canvas.stamps` and `crtalo.stamps`"),
            ("crtalo.stamps", "### `canvas.stamps` and `crtalo.stamps`"),
            (
                "crtalo.preview.discard",
                "### `crtalo.preview.apply` and `crtalo.preview.discard`",
            ),
            ("script", "### `script` tool"),
        ] {
            let value = run(
                &mut d,
                "read_skill",
                json!({"file":"function-reference.md","section":section}),
            );
            let text = value["text"].as_str().unwrap();
            assert!(text.starts_with(heading), "{section}: {text}");
            assert!(value["next_offset"].is_null(), "{section}: {value}");
        }
        // Existing readers that still name the old file keep working and get the canonical path.
        let old = run(&mut d, "read_skill", json!({"file":"tools.md"}));
        let canonical = run(
            &mut d,
            "read_skill",
            json!({"file":"function-reference.md"}),
        );
        assert_eq!(old["file"], "function-reference.md");
        assert_eq!(old["text"], canonical["text"]);
        assert_eq!(old["next_offset"], canonical["next_offset"]);
    }

    #[test]
    fn paging_keeps_characters_whole_and_never_splits_a_line_it_can_keep() {
        let text = "é".repeat(PAGE_BYTES);
        let mut joined = String::new();
        let mut offset = 0;
        loop {
            let page = read_page(&text, offset, None).unwrap();
            assert!(page.text.len() <= PAGE_BYTES);
            joined.push_str(&page.text);
            match page.next {
                Some(next) => offset = next,
                None => break,
            }
        }
        assert_eq!(joined, text);
        let lines = format!(
            "{}\n{}\n",
            "x".repeat(PAGE_BYTES - 10),
            "y".repeat(PAGE_BYTES)
        );
        let first = read_page(&lines, 0, None).unwrap();
        assert!(first.text.ends_with('\n'), "{:?}", first.text.len());
        assert_eq!(first.next, Some(first.text.len()));
    }

    #[test]
    fn headings_in_code_fences_are_not_sections_and_an_offset_past_the_end_is_refused() {
        let doc = "# Top\n```\n# Fake\n```\n## Real\nbody\n### Sub\nx\n## Next\nend\n";
        let real = find_section(doc, "real").unwrap();
        assert_eq!((real.level, real.title.as_str()), (2, "Real"));
        assert_eq!(&doc[real.start..real.end], "## Real\nbody\n### Sub\nx\n");
        let fake = find_section(doc, "Fake").err().unwrap();
        assert!(fake.contains("Sections: Top, Real, Sub, Next"), "{fake}");
        let past = read_page(doc, doc.len() + 1, None).err().unwrap();
        assert!(past.contains("past the end"), "{past}");
        let at_end = read_page(doc, doc.len(), None).unwrap();
        assert!(at_end.text.is_empty() && at_end.next.is_none());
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
