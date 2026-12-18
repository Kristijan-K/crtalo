//! Help's tabs and the permanent, offline What's new view.
//!
//! What's new reads the CHANGELOG.md bundled into the binary: the installed version's date and
//! highlights, previous releases, the unreleased notes (always marked as not yet released) and
//! the full changelog. Tutorial library and Guided tour stay one press away in Help's footer.
use super::updates::{bullet_item, notes_content};
use super::{Palette, body_wrap, button, small, title};
use crate::app::AppState;
use crate::app::help::{HelpTab, WhatsNewView};
use crate::changelog::{self, Section};
use crate::version;
use rune::{Cursor, El, col, el, row, text};

/// The Shortcuts / What's new tabs fixed above Help's scrolling body.
pub(super) fn tabs(s: &AppState, p: &Palette) -> El {
    let tab = |key: &'static str, label: &'static str, active: bool, which: HelpTab| -> El {
        text(label.to_owned())
            .key(key)
            .px(p.sp(9.0).max(6.0))
            .py(p.sp(5.0).max(3.0))
            .radius(p.sp(7.0).max(5.0))
            .fill(if active {
                p.accent.alpha(0.18)
            } else {
                p.wash.alpha(0.80)
            })
            .border(1.0, if active { p.accent } else { p.border })
            .hover_fill(p.wash)
            .hover_border(p.accent.alpha(0.55))
            .cursor(Cursor::Pointer)
            .role("button")
            .label(format!("Show {label} in Help"))
            .checked(active)
            .focusable(true)
            .font(p.font_body())
            .color(if active { p.accent } else { p.ink })
            .on_press(move |s: &mut AppState| s.show_help_tab(which))
    };
    row()
        .key("help-tabs")
        .w_full()
        .gap(6.0)
        .items_center()
        .child(tab(
            "help-tab-shortcuts",
            "Shortcuts",
            s.help.tab == HelpTab::Shortcuts,
            HelpTab::Shortcuts,
        ))
        .child(tab(
            "help-tab-whats-new",
            "What's new",
            s.help.tab == HelpTab::WhatsNew,
            HelpTab::WhatsNew,
        ))
}

/// The scrolling body of the What's new tab.
pub(super) fn whats_new_body(s: &AppState, p: &Palette) -> El {
    let sections = changelog::bundled();
    let installed = changelog::installed_section(sections, version::VERSION);
    let unreleased = changelog::unreleased(sections);
    match &s.help.view {
        WhatsNewView::Installed => match installed {
            Some(section) => installed_view(p, section, sections, unreleased),
            None => match unreleased {
                Some(section) => unreleased_build_view(p, section, sections),
                None => col()
                    .w_full()
                    .gap(10.0)
                    .child(title(p, format!("Crtalo {}", version::VERSION)))
                    .child(body_wrap(
                        p,
                        "The bundled changelog has no notes for this installed version.",
                    ))
                    .child(full_button(p)),
            },
        },
        WhatsNewView::Release(version) => match changelog::installed_section(sections, version) {
            Some(section) => detail_view(p, section, true),
            None => col()
                .w_full()
                .gap(10.0)
                .child(back_button(p))
                .child(body_wrap(
                    p,
                    format!("Release {version} is not in the bundled changelog."),
                )),
        },
        WhatsNewView::Unreleased => match unreleased {
            Some(section) => detail_view(p, section, true),
            None => col()
                .w_full()
                .gap(10.0)
                .child(back_button(p))
                .child(body_wrap(
                    p,
                    "There are no unreleased changes in this build.",
                )),
        },
        WhatsNewView::Full => full_view(p, sections),
    }
}

fn back_button(p: &Palette) -> El {
    button(p, "Back", false)
        .key("whats-new-back")
        .label("Back to What's new")
        .on_press(|s: &mut AppState| s.help.view = WhatsNewView::Installed)
}

fn full_button(p: &Palette) -> El {
    button(p, "Full changelog", true)
        .key("whats-new-full")
        .label("Read the full changelog offline")
        .on_press(|s: &mut AppState| s.help.view = WhatsNewView::Full)
}

fn highlights_block(p: &Palette, section: &Section) -> El {
    let items = changelog::highlights(section);
    let mut list = col().key("whats-new-highlights").w_full().gap(4.0);
    if items.is_empty() {
        list = list.child(body_wrap(
            p,
            "See the release notes in the full changelog for this version.",
        ));
    } else {
        for (index, item) in items.iter().enumerate() {
            list = list.child(bullet_item(p, item).key(format!("whats-new-highlight-{index}")));
        }
    }
    col()
        .w_full()
        .gap(6.0)
        .child(small(p, "HIGHLIGHTS"))
        .child(list)
}

fn installed_view(
    p: &Palette,
    installed: &Section,
    sections: &[Section],
    unreleased: Option<&Section>,
) -> El {
    let version = installed.version().unwrap_or_default();
    let date = installed.date().unwrap_or("date not listed");
    let mut content = col()
        .w_full()
        .gap(10.0)
        .child(
            col()
                .key("whats-new-installed")
                .w_full()
                .gap(2.0)
                .child(small(p, "INSTALLED RELEASE"))
                .child(title(p, format!("What's new in Crtalo {version}")))
                .child(
                    small(p, format!("Released {date} · installed Crtalo {version}"))
                        .key("whats-new-date")
                        .w_full()
                        .wrap(),
                ),
        )
        .child(highlights_block(p, installed));
    if let Some(unreleased) = unreleased {
        let has_highlights = !changelog::highlights(unreleased).is_empty();
        let mut callout = col()
            .key("whats-new-unreleased")
            .w_full()
            .gap(4.0)
            .padding(10.0)
            .radius(8.0)
            .fill(p.accent.alpha(if p.dark { 0.10 } else { 0.06 }))
            .border(1.0, p.accent.alpha(0.55))
            .child(
                small(p, "UNRELEASED · IN DEVELOPMENT (NOT YET RELEASED)")
                    .color(p.accent)
                    .w_full()
                    .wrap(),
            )
            .child(body_wrap(
                p,
                format!(
                    "Crtalo {version} is the installed release. Newer changes are still unreleased and have no date yet; they are not part of this install."
                ),
            ));
        if has_highlights {
            callout = callout.child(
                button(p, "See unreleased changes", false)
                    .key("whats-new-open-unreleased")
                    .on_press(|s: &mut AppState| s.help.view = WhatsNewView::Unreleased),
            );
        }
        content = content.child(callout);
    }
    let previous: Vec<&Section> = changelog::published(sections)
        .into_iter()
        .filter(|section| section.version() != Some(version))
        .collect();
    if !previous.is_empty() {
        let mut chips = row().w_full().gap(6.0).flex_wrap();
        for section in previous {
            let version = section.version().unwrap_or_default().to_owned();
            let label = section.title();
            let target = version.clone();
            chips = chips.child(
                button(p, label, false)
                    .key(format!("whats-new-release-{version}"))
                    .label(format!("Read Crtalo {version} release notes"))
                    .on_press(move |s: &mut AppState| {
                        s.help.view = WhatsNewView::Release(target.clone());
                    }),
            );
        }
        content = content.child(
            col()
                .w_full()
                .gap(6.0)
                .child(small(p, "PREVIOUS RELEASES"))
                .child(chips),
        );
    }
    content = content.child(
        col()
            .w_full()
            .gap(4.0)
            .child(small(p, "FULL CHANGELOG"))
            .child(body_wrap(
                p,
                "Every release and the unreleased notes are bundled in this app and work offline.",
            ))
            .child(full_button(p)),
    );
    content.child(
        small(
            p,
            "New to Crtalo? Open the Tutorial library or replay the Guided tour below.",
        )
        .w_full()
        .wrap(),
    )
}

fn unreleased_build_view(p: &Palette, unreleased: &Section, sections: &[Section]) -> El {
    let mut content = col()
        .w_full()
        .gap(10.0)
        .child(
            col()
                .key("whats-new-installed")
                .w_full()
                .gap(2.0)
                .child(small(p, "UNRELEASED BUILD · NOT YET RELEASED").color(p.accent))
                .child(title(p, format!("Crtalo {}", version::VERSION)))
                .child(
                    body_wrap(
                        p,
                        "This build does not match a published release in the bundled changelog, so the notes below are unreleased and have no release date.",
                    ),
                ),
        )
        .child(highlights_block(p, unreleased));
    let mut chips = row().w_full().gap(6.0).flex_wrap();
    for section in changelog::published(sections) {
        let version = section.version().unwrap_or_default().to_owned();
        let label = section.title();
        let target = version.clone();
        chips = chips.child(
            button(p, label, false)
                .key(format!("whats-new-release-{version}"))
                .label(format!("Read Crtalo {version} release notes"))
                .on_press(move |s: &mut AppState| {
                    s.help.view = WhatsNewView::Release(target.clone());
                }),
        );
    }
    content = content
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(small(p, "PREVIOUS RELEASES"))
                .child(chips),
        )
        .child(full_button(p));
    content
}

fn detail_view(p: &Palette, section: &Section, with_back: bool) -> El {
    let mut content = col().w_full().gap(10.0);
    if with_back {
        content = content.child(row().w_full().gap(8.0).child(back_button(p)));
    }
    content = content.child(release_heading(p, section));
    content = content.child(
        col()
            .key("whats-new-release-notes")
            .w_full()
            .gap(4.0)
            .child(notes_content(p, &section.body)),
    );
    content
}

fn release_heading(p: &Palette, section: &Section) -> El {
    match &section.kind {
        changelog::ReleaseKind::Unreleased => col()
            .key("whats-new-unreleased-detail")
            .w_full()
            .gap(3.0)
            .padding(10.0)
            .radius(8.0)
            .fill(p.accent.alpha(if p.dark { 0.10 } else { 0.06 }))
            .border(1.0, p.accent.alpha(0.55))
            .child(
                small(p, "UNRELEASED · IN DEVELOPMENT (NOT YET RELEASED)")
                    .color(p.accent)
                    .w_full()
                    .wrap(),
            )
            .child(title(p, "Unreleased changes"))
            .child(body_wrap(
                p,
                "These changes have no release date yet and are not part of any published release.",
            )),
        changelog::ReleaseKind::Published { version, date } => col()
            .key("whats-new-release-detail")
            .w_full()
            .gap(3.0)
            .child(small(p, "RELEASE"))
            .child(title(p, format!("Crtalo {version}")))
            .child(
                small(
                    p,
                    if date.is_empty() {
                        "Date not listed".to_owned()
                    } else {
                        format!("Released {date}")
                    },
                )
                .key("whats-new-release-date"),
            ),
    }
}

fn full_view(p: &Palette, sections: &[Section]) -> El {
    let mut content = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(back_button(p))
                .child(
                    title(p, "Full changelog")
                        .key("whats-new-full-title")
                        .grow(1.0),
                ),
        )
        .child(
            small(
                p,
                format!(
                    "Bundled with Crtalo {} · {} published section{} · works offline",
                    version::VERSION,
                    changelog::published(sections).len(),
                    if changelog::published(sections).len() == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
            )
            .w_full()
            .wrap(),
        );
    for section in sections.iter().filter(|section| section.has_content()) {
        match &section.kind {
            changelog::ReleaseKind::Unreleased => {
                content = content.child(
                    col()
                        .key("whats-new-unreleased-section")
                        .w_full()
                        .gap(6.0)
                        .padding(10.0)
                        .radius(8.0)
                        .fill(p.accent.alpha(if p.dark { 0.10 } else { 0.06 }))
                        .border(1.0, p.accent.alpha(0.55))
                        .child(
                            small(p, "UNRELEASED · IN DEVELOPMENT (NOT YET RELEASED)")
                                .color(p.accent)
                                .w_full()
                                .wrap(),
                        )
                        .child(title(p, "Unreleased"))
                        .child(body_wrap(
                            p,
                            "No release date yet. These changes are not part of an installed published release.",
                        ))
                        .child(notes_content(p, &section.body)),
                );
            }
            changelog::ReleaseKind::Published { version, date } => {
                let block = col()
                    .key(format!("whats-new-full-{version}"))
                    .w_full()
                    .gap(6.0)
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .items_center()
                            .child(title(p, format!("Crtalo {version}")).grow(1.0))
                            .child(small(
                                p,
                                if date.is_empty() {
                                    "Date not listed".to_owned()
                                } else {
                                    date.clone()
                                },
                            )),
                    )
                    .child(notes_content(p, &section.body));
                content = content
                    .child(el().h(1.0).w_full().fill(p.border))
                    .child(block);
            }
        }
    }
    content
}
