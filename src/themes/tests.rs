//! Tests for the theme module. Every path comes from a temp folder, never the real home folder.

use super::catalogue::display_name;
use super::chrome::{ACCENT_CONTRAST, Chrome, INK_CONTRAST, MUTED_CONTRAST};
use super::colors::Srgb;
use super::*;
use std::fs;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("opendraw-theme-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

const NORD: &str = include_str!("../../assets/themes/omarchy/nord.toml");
const LATTE: &str = include_str!("../../assets/themes/omarchy/catppuccin-latte.toml");

/// Roots inside `dir`: Omarchy's state, a system folder and a user folder.
fn roots_in(dir: &Path) -> Roots {
    Roots {
        state: dir.join("state"),
        system_themes: dir.join("system"),
        user_themes: dir.join("user"),
    }
}

fn set_current(roots: &Roots, colors: &str, name: &str, generation: &str) {
    let current = roots.state.join("omarchy/current");
    write(&current.join("theme/colors.toml"), colors);
    write(&current.join("theme.name"), name);
    write(&current.join("theme.generation"), generation);
}

#[test]
fn a_bundled_palette_reads_as_written() {
    let nord = ThemeColors::parse(NORD).expect("nord parses");
    assert!(nord.dark);
    assert_eq!(nord.background.hex(), "#2e3440");
    assert_eq!(nord.foreground.hex(), "#d8dee9");
    assert_eq!(nord.accent.hex(), "#81a1c1");
    assert_eq!(nord.red.hex(), "#bf616a");
    assert_eq!(nord.dark_background.hex(), "#222730");
}

#[test]
fn comments_blank_lines_and_unknown_keys_are_ignored() {
    let text = "# a comment

  mode = \"light\"  
background = \"#ffffff\" # trailing
foreground = \"#000000\"
active_border_color = \"#123456\"
not a line
";
    let c = ThemeColors::parse(text).expect("parses");
    assert!(!c.dark);
    assert_eq!(c.background, Srgb(255, 255, 255));
    assert_eq!(c.foreground, Srgb(0, 0, 0));
}

#[test]
fn missing_keys_are_derived_from_background_and_foreground() {
    let c =
        ThemeColors::parse("background = \"#202020\"\nforeground = \"#e0e0e0\"\n").expect("parses");
    // With no accent or blue, the accent falls back to the default blue.
    assert_eq!(c.accent, Srgb(0x61, 0xaf, 0xef));
    assert_eq!(
        c.muted,
        Srgb(0xe0, 0xe0, 0xe0).mix(Srgb(0x20, 0x20, 0x20), 0.5)
    );
    assert_eq!(
        c.dark_background,
        Srgb(0x20, 0x20, 0x20).mix(Srgb::BLACK, 0.25)
    );
    assert_eq!(
        c.lighter_background,
        Srgb(0x20, 0x20, 0x20).mix(Srgb(0xe0, 0xe0, 0xe0), 0.1)
    );
    assert_eq!(c.bright_foreground, c.foreground);
    // Hues with no value get a default, so every field is set.
    assert_ne!(c.red, c.green);
}

#[test]
fn a_missing_background_or_foreground_is_not_a_theme() {
    assert!(ThemeColors::parse("foreground = \"#ffffff\"\n").is_none());
    assert!(ThemeColors::parse("background = \"#000000\"\n").is_none());
    assert!(ThemeColors::parse("").is_none());
}

#[test]
fn bad_hex_is_ignored_and_the_key_is_derived() {
    let text = "background = \"#101010\"\nforeground = \"#eeeeee\"\naccent = \"#zzzzzz\"\nblue = \"#4080ff\"\nred = \"red\"\n";
    let c = ThemeColors::parse(text).expect("parses");
    // The accent is invalid, so it falls back to blue.
    assert_eq!(c.accent, Srgb(0x40, 0x80, 0xff));
    assert_ne!(c.red, Srgb(0, 0, 0));
}

#[test]
fn short_hex_is_accepted_and_signs_are_not() {
    assert_eq!(Srgb::parse("#abc"), Some(Srgb(0xaa, 0xbb, 0xcc)));
    assert_eq!(Srgb::parse("#ffffff"), Some(Srgb(255, 255, 255)));
    assert_eq!(Srgb::parse("#+12345"), None);
    assert_eq!(Srgb::parse("ffffff"), None);
    assert_eq!(Srgb::parse("#12345"), None);
}

#[test]
fn mode_decides_dark_and_luminance_decides_when_it_is_missing() {
    let dark_by_mode =
        ThemeColors::parse("mode = \"dark\"\nbackground = \"#ffffff\"\nforeground = \"#000000\"\n")
            .unwrap();
    assert!(dark_by_mode.dark);
    let light_by_mode = ThemeColors::parse(
        "mode = \"light\"\nbackground = \"#000000\"\nforeground = \"#ffffff\"\n",
    )
    .unwrap();
    assert!(!light_by_mode.dark);
    // No mode: a dark background is dark, a light one is light.
    let dark = ThemeColors::parse("background = \"#1a1b26\"\nforeground = \"#c0caf5\"\n").unwrap();
    assert!(dark.dark);
    let light = ThemeColors::parse("background = \"#eff1f5\"\nforeground = \"#4c4f69\"\n").unwrap();
    assert!(!light.dark);
    // An unknown mode is ignored, so luminance decides.
    let unknown = ThemeColors::parse(
        "mode = \"sepia\"\nbackground = \"#1a1b26\"\nforeground = \"#c0caf5\"\n",
    )
    .unwrap();
    assert!(unknown.dark);
}

#[test]
fn slugs_become_title_case_names() {
    assert_eq!(display_name("tokyo-night"), "Tokyo Night");
    assert_eq!(display_name("catppuccin-latte"), "Catppuccin Latte");
    assert_eq!(display_name("retro-82"), "Retro 82");
    assert_eq!(display_name("nord"), "Nord");
}

#[test]
fn a_choice_round_trips_through_its_setting() {
    for text in ["auto", "system", "nord", "catppuccin-latte"] {
        assert_eq!(ThemeChoice::from_setting(text).to_setting(), text);
    }
    assert_eq!(ThemeChoice::from_setting(""), ThemeChoice::Auto);
    assert_eq!(ThemeChoice::from_setting("  "), ThemeChoice::Auto);
    assert_eq!(
        ThemeChoice::from_setting("nord"),
        ThemeChoice::Named("nord".into())
    );
}

#[test]
fn the_catalogue_holds_both_opendraw_palettes_and_every_bundled_omarchy_theme() {
    let catalogue = Catalogue::load(&Roots::none());
    let names: Vec<&str> = catalogue.entries().map(|e| e.slug.as_str()).collect();
    assert_eq!(names[0], "opendraw-light");
    assert_eq!(names[1], "opendraw-dark");
    // 23 Omarchy themes (osaka-jade has no colors.toml) plus the two built-ins.
    assert!(names.len() >= 25, "only {} themes", names.len());
    assert_eq!(names.len(), 25);
    assert_eq!(catalogue.get("nord").unwrap().name, "Nord");
    assert_eq!(
        catalogue.get("catppuccin-latte").unwrap().name,
        "Catppuccin Latte"
    );
    assert!(catalogue.get("osaka-jade").is_none());
}

#[test]
fn an_installed_theme_replaces_a_bundled_one_of_the_same_slug() {
    let dir = scratch("override");
    let roots = roots_in(&dir);
    write(
        &roots.system_themes.join("nord/colors.toml"),
        "background = \"#000000\"\nforeground = \"#ffffff\"\n",
    );
    write(
        &roots.user_themes.join("nord/colors.toml"),
        "background = \"#101010\"\nforeground = \"#fefefe\"\n",
    );
    let catalogue = Catalogue::load(&roots);
    let nord = catalogue.get("nord").unwrap();
    // The person's copy wins over Omarchy's.
    assert_eq!(nord.colors.background, Srgb(0x10, 0x10, 0x10));
    assert_eq!(nord.name, "Nord");
    assert_eq!(catalogue.entries().filter(|e| e.slug == "nord").count(), 1);
}

#[test]
fn a_new_user_theme_is_listed_and_broken_or_reserved_folders_are_not() {
    let dir = scratch("user");
    let roots = roots_in(&dir);
    write(&roots.user_themes.join("my-theme/colors.toml"), NORD);
    write(
        &roots.user_themes.join("broken/colors.toml"),
        "accent = \"#ffffff\"\n",
    );
    write(&roots.user_themes.join("empty/README"), "no palette here\n");
    write(&roots.user_themes.join("system/colors.toml"), NORD);
    let catalogue = Catalogue::load(&roots);
    let mine = catalogue.get("my-theme").expect("listed");
    assert_eq!(mine.name, "My Theme");
    assert!(catalogue.get("broken").is_none());
    assert!(catalogue.get("empty").is_none());
    assert!(catalogue.get("system").is_none());
}

#[test]
fn a_current_omarchy_theme_is_read_from_the_state_folder() {
    let dir = scratch("current");
    let roots = roots_in(&dir);
    set_current(&roots, NORD, "nord", "1");
    let found = current(&roots).expect("present");
    assert_eq!(found.slug, "nord");
    assert_eq!(found.name, "Nord");
    assert_eq!(read_generation(&roots).as_deref(), Some("1"));
    assert!(current(&Roots::none()).is_none());
}

#[test]
fn auto_follows_omarchy_then_the_system_setting() {
    let catalogue = Catalogue::load(&Roots::none());
    let nord = ThemeColors::parse(NORD).map(|c| Entry {
        slug: "nord".into(),
        name: "Nord".into(),
        colors: c,
        chrome: Chrome::derive(&c),
    });
    let omarchy = nord.as_ref();
    let with = resolve(&ThemeChoice::Auto, &catalogue, false, omarchy);
    assert_eq!(with.name, "Nord");
    assert_eq!(
        with.chrome,
        Chrome::derive(&ThemeColors::parse(NORD).unwrap())
    );
    let light = resolve(&ThemeChoice::Auto, &catalogue, false, None);
    assert_eq!(light.name, "OpenDraw Light");
    assert!(!light.chrome.dark);
    let dark = resolve(&ThemeChoice::Auto, &catalogue, true, None);
    assert_eq!(dark.name, "OpenDraw Dark");
    assert!(dark.chrome.dark);
}

#[test]
fn system_ignores_omarchy() {
    let catalogue = Catalogue::load(&Roots::none());
    let c = ThemeColors::parse(NORD).unwrap();
    let omarchy = Entry {
        slug: "nord".into(),
        name: "Nord".into(),
        colors: c,
        chrome: Chrome::derive(&c),
    };
    assert_eq!(
        resolve(&ThemeChoice::System, &catalogue, false, Some(&omarchy)).name,
        "OpenDraw Light"
    );
    assert_eq!(
        resolve(&ThemeChoice::System, &catalogue, true, Some(&omarchy)).name,
        "OpenDraw Dark"
    );
}

#[test]
fn a_named_theme_wins_and_a_missing_one_falls_back_to_auto() {
    let catalogue = Catalogue::load(&Roots::none());
    let c = ThemeColors::parse(NORD).unwrap();
    let omarchy = Entry {
        slug: "nord".into(),
        name: "Nord".into(),
        colors: c,
        chrome: Chrome::derive(&c),
    };
    let named = resolve(
        &ThemeChoice::Named("tokyo-night".into()),
        &catalogue,
        false,
        Some(&omarchy),
    );
    assert_eq!(named.name, "Tokyo Night");
    assert_eq!(named.chrome, catalogue.get("tokyo-night").unwrap().chrome);
    let missing_with_omarchy = resolve(
        &ThemeChoice::Named("gone".into()),
        &catalogue,
        false,
        Some(&omarchy),
    );
    assert_eq!(missing_with_omarchy.name, "Nord");
    let missing = resolve(&ThemeChoice::Named("gone".into()), &catalogue, true, None);
    assert_eq!(missing.name, "OpenDraw Dark");
    let built_in = resolve(
        &ThemeChoice::Named("opendraw-light".into()),
        &catalogue,
        true,
        Some(&omarchy),
    );
    assert_eq!(built_in.name, "OpenDraw Light");
}

#[test]
fn the_window_follows_omarchy_as_its_generation_changes() {
    let dir = scratch("live");
    let roots = roots_in(&dir);
    set_current(&roots, NORD, "nord", "1");
    let mut themes = Themes::load(roots.clone(), ThemeChoice::Auto);
    assert_eq!(themes.resolve(false).name, "Nord");
    assert!(!themes.refresh(), "nothing changed yet");

    // A switch replaces the folder and bumps the generation.
    set_current(&roots, LATTE, "catppuccin-latte", "2");
    assert!(themes.refresh());
    assert_eq!(themes.resolve(true).name, "Catppuccin Latte");
    assert!(!themes.refresh());

    // Mid-switch the generation file is missing: nothing changes, and the old theme stays.
    fs::remove_file(roots.state.join("omarchy/current/theme.generation")).unwrap();
    assert!(!themes.refresh());
    assert_eq!(themes.resolve(true).name, "Catppuccin Latte");

    // The generation is back, but the palette is not written yet: try again next time.
    write(&roots.state.join("omarchy/current/theme.generation"), "3");
    fs::remove_file(roots.state.join("omarchy/current/theme/colors.toml")).unwrap();
    assert!(!themes.refresh());
    set_current(&roots, NORD, "nord", "3");
    assert!(themes.refresh());
    assert_eq!(themes.resolve(false).name, "Nord");
}

#[test]
fn omarchy_appearing_later_is_picked_up() {
    let dir = scratch("late");
    let roots = roots_in(&dir);
    let mut themes = Themes::load(roots.clone(), ThemeChoice::Auto);
    assert_eq!(themes.resolve(false).name, "OpenDraw Light");
    set_current(&roots, NORD, "nord", "1");
    assert!(themes.refresh());
    assert_eq!(themes.resolve(false).name, "Nord");
}

#[test]
fn a_system_choice_does_not_watch_omarchy() {
    let dir = scratch("watch");
    let roots = roots_in(&dir);
    let mut themes = Themes::load(roots, ThemeChoice::System);
    assert!(!themes.watches_omarchy());
    themes.set_choice(ThemeChoice::Auto);
    assert!(themes.watches_omarchy());
}

#[test]
fn the_settings_list_starts_with_auto_and_system_then_every_theme() {
    let dir = scratch("rows");
    let roots = roots_in(&dir);
    let themes = Themes::load(roots.clone(), ThemeChoice::Auto);
    let rows = themes.rows(false);
    assert_eq!(rows[0].choice, ThemeChoice::Auto);
    assert_eq!(rows[0].label, "Auto — match Omarchy, else system");
    assert_eq!(rows[1].choice, ThemeChoice::System);
    assert_eq!(rows.len(), 2 + 25);
    set_current(&roots, NORD, "nord", "1");
    let mut themes = Themes::load(roots, ThemeChoice::Auto);
    assert_eq!(themes.rows(false)[0].label, "Auto (Omarchy: Nord)");
    themes.reload();
    assert_eq!(themes.rows(false)[0].label, "Auto (Omarchy: Nord)");
}

#[test]
fn every_catalogued_theme_is_readable() {
    // Text on the panels, the muted text and the accent labels keep the contrast the window needs.
    for entry in Catalogue::load(&Roots::none()).entries() {
        let c = entry.chrome;
        assert!(
            c.ink.contrast(c.panel) >= INK_CONTRAST,
            "{}: ink {:.2}",
            entry.name,
            c.ink.contrast(c.panel)
        );
        assert!(
            c.muted.contrast(c.panel) >= MUTED_CONTRAST,
            "{}: muted {:.2}",
            entry.name,
            c.muted.contrast(c.panel)
        );
        assert!(
            c.accent.contrast(c.wash) >= ACCENT_CONTRAST,
            "{}: accent {:.2}",
            entry.name,
            c.accent.contrast(c.wash)
        );
    }
}

#[test]
fn an_unreadable_theme_is_nudged_until_it_is_readable() {
    // Nearly the same grey for text and paper: the derived text starts too close to the panel.
    let c = ThemeColors::parse("background = \"#2a2a2a\"\nforeground = \"#3a3a3a\"\n").unwrap();
    let chrome = Chrome::derive(&c);
    assert!(chrome.muted.contrast(chrome.panel) >= MUTED_CONTRAST);
}

#[test]
fn the_opendraw_palettes_are_exactly_todays_colours() {
    let light = Chrome::opendraw(false);
    assert_eq!(light.paper.hex(), "#f9f8fd");
    assert_eq!(light.ink.hex(), "#282839");
    assert_eq!(light.muted.hex(), "#656378");
    assert_eq!(light.accent.hex(), "#5541bf");
    assert_eq!(light.border.hex(), "#e2dfef");
    assert_eq!(light.wash.hex(), "#eeebff");
    assert_eq!(light.panel.hex(), "#ffffff");
    assert_eq!(light.shadow.hex(), "#c8c1df");
    assert_eq!(light.shadow_alpha, 0.25);
    assert!(!light.dark);

    let dark = Chrome::opendraw(true);
    assert_eq!(dark.paper.hex(), "#18161f");
    assert_eq!(dark.ink.hex(), "#f0eef8");
    assert_eq!(dark.muted.hex(), "#b8b2ca");
    assert_eq!(dark.accent.hex(), "#bda9ff");
    assert_eq!(dark.border.hex(), "#494358");
    assert_eq!(dark.wash.hex(), "#40345d");
    assert_eq!(dark.panel.hex(), "#282530");
    assert_eq!(dark.shadow.hex(), "#000000");
    assert_eq!(dark.shadow_alpha, 0.4);
    assert!(dark.dark);
}
