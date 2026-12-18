//! The bundled `CHANGELOG.md`: release sections, highlights, and upgrade actions.
//!
//! Help > What's new reads this offline copy, never the network. The same parser keeps
//! unreleased notes distinct from published releases and extracts the actionable parts of
//! `Before updating` / `Upgrade notes` for the update preview. Section headings stay compatible
//! with the updater (`## [X.Y.Z] - date`, `## [Unreleased]`, `###` headings and `- ` bullets).
use std::sync::OnceLock;

/// The changelog shipped inside the app, used by Help > What's new.
pub const BUNDLED: &str = include_str!("../CHANGELOG.md");

/// Whether a section is a published release with a version and date, or the unreleased notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseKind {
    /// `## [Unreleased]`: changes not yet in a published release, with no release date.
    Unreleased,
    /// `## [X.Y.Z] - DATE` (the date may be empty in synthetic changelogs).
    Published { version: String, date: String },
}

/// One `## ` section of a changelog, with its body (without the heading).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: ReleaseKind,
    pub body: String,
}

impl Section {
    /// The release version, or None for the unreleased section.
    pub fn version(&self) -> Option<&str> {
        match &self.kind {
            ReleaseKind::Published { version, .. } => Some(version),
            ReleaseKind::Unreleased => None,
        }
    }

    /// The release date, or None for the unreleased section.
    pub fn date(&self) -> Option<&str> {
        match &self.kind {
            ReleaseKind::Published { date, .. } if !date.is_empty() => Some(date),
            _ => None,
        }
    }

    pub fn is_unreleased(&self) -> bool {
        matches!(self.kind, ReleaseKind::Unreleased)
    }

    /// Whether the section has any notes at all.
    pub fn has_content(&self) -> bool {
        !self.body.trim().is_empty()
    }

    /// The heading line used in lists: `0.14.0 · 2026-12-16` or `Unreleased`.
    pub fn title(&self) -> String {
        match &self.kind {
            ReleaseKind::Published { version, date } if !date.is_empty() => {
                format!("{version} · {date}")
            }
            ReleaseKind::Published { version, .. } => version.clone(),
            ReleaseKind::Unreleased => "Unreleased".into(),
        }
    }
}

/// One release's actionable upgrade notes extracted from cumulative notes or a full changelog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeGroup {
    /// The release heading this group belongs to, if any (`0.10.0 · 2026-12-16`).
    pub release: Option<String>,
    /// Each bullet or paragraph under `Before updating` / `Upgrade notes`.
    pub actions: Vec<String>,
}

/// Parses every `## ` release heading in `text`, newest first as written. Unknown `## ` headings
/// are skipped rather than mixed into a release.
pub fn parse(text: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut current: Option<(ReleaseKind, Vec<&str>)> = None;
    let flush = |current: &mut Option<(ReleaseKind, Vec<&str>)>, sections: &mut Vec<Section>| {
        if let Some((kind, lines)) = current.take() {
            sections.push(Section {
                kind,
                body: lines.join("\n").trim().to_owned(),
            });
        }
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            flush(&mut current, &mut sections);
            if let Some(kind) = parse_heading(rest) {
                current = Some((kind, Vec::new()));
            }
        } else if let Some((_, lines)) = current.as_mut() {
            lines.push(line);
        }
    }
    flush(&mut current, &mut sections);
    sections
}

/// The bundled changelog, parsed once.
pub fn bundled() -> &'static [Section] {
    static SECTIONS: OnceLock<Vec<Section>> = OnceLock::new();
    SECTIONS.get_or_init(|| parse(BUNDLED))
}

/// The published section for `version` (without a leading `v`), if the changelog has one.
pub fn installed_section<'a>(sections: &'a [Section], version: &str) -> Option<&'a Section> {
    let wanted = version.trim().trim_start_matches('v');
    sections
        .iter()
        .find(|section| section.version() == Some(wanted))
}

/// The unreleased section with notes, when it has any.
pub fn unreleased(sections: &[Section]) -> Option<&Section> {
    sections
        .iter()
        .find(|section| section.is_unreleased() && section.has_content())
}

/// Every published release with notes, newest first as in the changelog.
pub fn published(sections: &[Section]) -> Vec<&Section> {
    sections
        .iter()
        .filter(|section| section.version().is_some() && section.has_content())
        .collect()
}

fn parse_heading(heading: &str) -> Option<ReleaseKind> {
    let trimmed = heading.trim();
    let (first, rest) = if let Some(after_open) = trimmed.strip_prefix('[') {
        let close = after_open.find(']')?;
        (&after_open[..close], after_open[close + 1..].trim())
    } else {
        match trimmed.split_once(char::is_whitespace) {
            Some((first, rest)) => (first, rest.trim()),
            None => (trimmed, ""),
        }
    };
    if first.eq_ignore_ascii_case("unreleased") {
        return Some(ReleaseKind::Unreleased);
    }
    if !is_version(first) {
        return None;
    }
    let date = rest.strip_prefix('-').unwrap_or("").trim().to_owned();
    Some(ReleaseKind::Published {
        version: first.to_owned(),
        date,
    })
}

fn is_version(text: &str) -> bool {
    let mut parts = text.split('.');
    let three = (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    });
    three && parts.next().is_none()
}

/// A release heading such as `0.14.0 · 2026-12-16` or `Unreleased`.
fn heading_label(rest: &str) -> Option<String> {
    let kind = parse_heading(rest)?;
    Some(
        Section {
            kind,
            body: String::new(),
        }
        .title(),
    )
}

/// Brief highlights for a section. A `### Highlights` list wins; otherwise the first few bullets
/// of the first feature section are shortened to their bold lead or first sentence.
pub fn highlights(section: &Section) -> Vec<String> {
    let subs = subsections(&section.body);
    if let Some((_, lines)) = subs
        .iter()
        .find(|(heading, _)| heading.eq_ignore_ascii_case("highlights"))
    {
        let items = bullets(lines);
        if !items.is_empty() {
            return items
                .into_iter()
                .take(6)
                .map(|raw| shorten(&clean_inline(&raw)))
                .collect();
        }
    }
    let preferred = ["added", "changed", "fixed"]
        .iter()
        .find_map(|wanted| {
            subs.iter()
                .find(|(heading, _)| heading.eq_ignore_ascii_case(wanted))
        })
        .or_else(|| subs.iter().find(|(_, lines)| !bullets(lines).is_empty()));
    let Some((_, lines)) = preferred else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for raw in bullets(lines).into_iter().take(4) {
        let text = shorten(&clean_inline(&raw));
        if !text.is_empty() && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

fn subsections(body: &str) -> Vec<(String, Vec<&str>)> {
    let mut out: Vec<(String, Vec<&str>)> = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if hashes >= 3 && trimmed[hashes..].starts_with(' ') {
            out.push((trimmed[hashes..].trim().to_owned(), Vec::new()));
        } else if let Some((_, lines)) = out.last_mut() {
            lines.push(line);
        }
    }
    out
}

/// Bullet items with indented continuations joined, raw Markdown still present.
fn bullets(lines: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for raw in lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            open = false;
            continue;
        }
        let indented = raw.starts_with(' ') || raw.starts_with('\t');
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            out.push(rest.trim().to_owned());
            open = true;
        } else if indented && open {
            if let Some(last) = out.last_mut() {
                last.push(' ');
                last.push_str(trimmed);
            }
        } else {
            open = false;
        }
    }
    out
}

/// Keeps a bold lead (without its trailing full stop) or the first sentence, bounded in length.
fn shorten(text: &str) -> String {
    let trimmed = text.trim();
    let lead = if let Some(rest) = trimmed.strip_prefix("**") {
        rest.find("**").map(|end| rest[..end].trim())
    } else {
        None
    };
    let mut out = match lead {
        Some(value) if !value.is_empty() => value.to_owned(),
        _ => {
            let first = trimmed
                .split_once(". ")
                .map(|(head, _)| head)
                .unwrap_or(trimmed);
            first
                .split_once(" — ")
                .map(|(head, _)| head)
                .unwrap_or(first)
                .trim_end_matches('.')
                .to_owned()
        }
    };
    const LIMIT: usize = 118;
    if out.chars().count() > LIMIT {
        let mut cut: String = out.chars().take(LIMIT - 1).collect();
        if let Some(index) = cut.rfind(' ') {
            cut.truncate(index);
        }
        out = format!("{}…", cut.trim_end());
    }
    out
}

/// Extracts upgrade actions from notes or a changelog: every `### Before updating`,
/// `### Upgrade notes` (or `### Upgrade actions`) section, grouped by the release heading above it.
pub fn upgrade_actions(notes: &str) -> Vec<UpgradeGroup> {
    let mut groups: Vec<UpgradeGroup> = Vec::new();
    let mut release: Option<String> = None;
    let mut active = false;
    let mut current: Vec<String> = Vec::new();
    let mut open_bullet = false;

    let flush =
        |release: &Option<String>, current: &mut Vec<String>, groups: &mut Vec<UpgradeGroup>| {
            if current.is_empty() {
                return;
            }
            let actions = std::mem::take(current);
            if let Some(last) = groups.iter_mut().find(|g| g.release == *release) {
                last.actions.extend(actions);
            } else {
                groups.push(UpgradeGroup {
                    release: release.clone(),
                    actions,
                });
            }
        };

    for line in notes.lines() {
        let trimmed = line.trim();
        if let Some(rest) = line.strip_prefix("## ") {
            flush(&release, &mut current, &mut groups);
            active = false;
            open_bullet = false;
            release = heading_label(rest);
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if hashes >= 3 && trimmed[hashes..].starts_with(' ') {
            flush(&release, &mut current, &mut groups);
            let heading = trimmed[hashes..].trim().trim_end_matches(':');
            active = is_upgrade_heading(heading);
            open_bullet = false;
            continue;
        }
        if !active {
            continue;
        }
        if trimmed.is_empty() {
            open_bullet = false;
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            current.push(clean_inline(rest.trim()));
            open_bullet = true;
        } else if indented && open_bullet {
            if let Some(last) = current.last_mut() {
                last.push(' ');
                last.push_str(&clean_inline(trimmed));
            }
        } else {
            current.push(clean_inline(trimmed));
            open_bullet = false;
        }
    }
    flush(&release, &mut current, &mut groups);
    groups
}

fn is_upgrade_heading(heading: &str) -> bool {
    let lower = heading.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "upgrade notes" | "before updating" | "upgrade actions" | "before you update"
    )
}

/// Removes inline Markdown: bold, underscores, code ticks and link targets.
fn clean_inline(text: &str) -> String {
    let linked = strip_links(text);
    linked.replace("**", "").replace("__", "").replace('`', "")
}

fn strip_links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        if let Some(close) = after.find(']')
            && after[close + 1..].starts_with('(')
            && let Some(end) = after[close + 1..].find(')')
        {
            out.push_str(&rest[..open]);
            out.push_str(&after[..close]);
            rest = &after[close + 1 + end + 1..];
        } else {
            out.push_str(&rest[..open + 1]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Changelog\n\n## [Unreleased]\n\n### Highlights\n- **A new thing** to try.\n- Read [the guide](https://example.com).\n\n### Added\n- detail\n\n### Before updating\n- Run `/reload`.\n\n## [0.3.0] - 2026-12-20\n\n### Added\n- **First big change.** With a long explanation that is not needed here.\n- Second change. More words.\n\n### Upgrade notes\n- **Restart Crtalo.** Old windows keep the old version.\n\n## [0.2.0] - 2026-12-01\n\n### Fixed\n- A bug was fixed with a very long description that keeps going and going until it passes the highlight limit and is finally cut off at a word boundary.\n\n### Upgrade notes\n- Nothing to do.\n";

    #[test]
    fn unreleased_and_published_versions_are_distinguished() {
        let sections = parse(SAMPLE);
        assert_eq!(sections.len(), 3);
        assert!(sections[0].is_unreleased());
        assert_eq!(sections[0].title(), "Unreleased");
        assert_eq!(sections[0].version(), None);
        assert_eq!(sections[0].date(), None);
        assert_eq!(sections[1].version(), Some("0.3.0"));
        assert_eq!(sections[1].date(), Some("2026-12-20"));
        assert_eq!(sections[1].title(), "0.3.0 · 2026-12-20");
        assert_eq!(sections[2].version(), Some("0.2.0"));
        assert!(unreleased(&sections).is_some());
        assert_eq!(installed_section(&sections, "0.3.0"), Some(&sections[1]));
        assert_eq!(installed_section(&sections, "v0.2.0"), Some(&sections[2]));
        assert_eq!(published(&sections).len(), 2);
    }

    #[test]
    fn bundled_changelog_has_installed_release_date_and_unreleased_notes() {
        let sections = bundled();
        let installed = installed_section(sections, crate::version::VERSION)
            .expect("the installed version has a published section");
        assert!(!installed.is_unreleased());
        assert!(
            installed.date().is_some(),
            "installed section has a date: {}",
            installed.title()
        );
        assert!(!highlights(installed).is_empty());
        assert!(
            unreleased(sections).is_some(),
            "the development notes stay separate from the installed release"
        );
    }

    #[test]
    fn highlights_prefer_the_highlights_list_and_strip_markdown() {
        let sections = parse(SAMPLE);
        assert_eq!(
            highlights(&sections[0]),
            vec!["A new thing to try".to_owned(), "Read the guide".to_owned()]
        );
    }

    #[test]
    fn highlights_fall_back_to_the_first_bullets_shortened_and_bounded() {
        let sections = parse(SAMPLE);
        let got = highlights(&sections[1]);
        assert_eq!(got[0], "First big change");
        assert_eq!(got[1], "Second change");
        let older = highlights(&sections[2]);
        assert_eq!(older.len(), 1);
        assert!(older[0].ends_with('…') || older[0].chars().count() <= 118);
    }

    #[test]
    fn upgrade_actions_group_cumulative_notes_and_recognise_before_updating() {
        let notes = "## [0.4.0] - 2026-12-22\n\n### Added\n- new\n\n### Before updating\n- **Restart the service.**\n  Do it after updating.\n\n### Upgrade notes\n- Check your links.\n\n## [0.3.0] - 2026-12-20\n\n### Upgrade notes\n- Run /reload.\n";
        let groups = upgrade_actions(notes);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].release.as_deref(), Some("0.4.0 · 2026-12-22"));
        assert_eq!(
            groups[0].actions,
            vec![
                "Restart the service. Do it after updating.".to_owned(),
                "Check your links.".to_owned(),
            ]
        );
        assert_eq!(groups[1].release.as_deref(), Some("0.3.0 · 2026-12-20"));
        assert_eq!(groups[1].actions, vec!["Run /reload.".to_owned()]);
    }

    #[test]
    fn upgrade_actions_without_headings_is_empty_and_unversioned_notes_still_extract() {
        assert!(upgrade_actions("- just a change\n- another").is_empty());
        let groups = upgrade_actions("### Upgrade notes\n- Nothing to do.\n");
        assert_eq!(
            groups,
            vec![UpgradeGroup {
                release: None,
                actions: vec!["Nothing to do.".to_owned()],
            }]
        );
    }

    #[test]
    fn headings_accept_unbracketed_versions_and_skip_non_releases() {
        let sections = parse("## 0.1.0\n- old\n\n## Notes\n- ignored\n");
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].version(), Some("0.1.0"));
        assert_eq!(sections[0].date(), None);
        assert_eq!(sections[0].title(), "0.1.0");
    }
}
