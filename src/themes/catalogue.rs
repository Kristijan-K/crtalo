//! The themes the window can show: OpenDraw's two palettes, Omarchy's palettes bundled with the
//! app, and the Omarchy themes installed on this machine.

use super::chrome::Chrome;
use super::colors::ThemeColors;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const OPENDRAW_LIGHT: &str = "opendraw-light";
pub const OPENDRAW_DARK: &str = "opendraw-dark";

/// Omarchy's palettes, copied into `assets/themes/omarchy`: every theme Omarchy ships with a
/// `colors.toml`. See the README in that folder. `osaka-jade` has none, so it is absent.
const BUNDLED: &[(&str, &str)] = &[
    (
        "catppuccin",
        include_str!("../../assets/themes/omarchy/catppuccin.toml"),
    ),
    (
        "catppuccin-latte",
        include_str!("../../assets/themes/omarchy/catppuccin-latte.toml"),
    ),
    (
        "ethereal",
        include_str!("../../assets/themes/omarchy/ethereal.toml"),
    ),
    (
        "everforest",
        include_str!("../../assets/themes/omarchy/everforest.toml"),
    ),
    (
        "flexoki-light",
        include_str!("../../assets/themes/omarchy/flexoki-light.toml"),
    ),
    (
        "gruvbox",
        include_str!("../../assets/themes/omarchy/gruvbox.toml"),
    ),
    (
        "hackerman",
        include_str!("../../assets/themes/omarchy/hackerman.toml"),
    ),
    (
        "jade-horse",
        include_str!("../../assets/themes/omarchy/jade-horse.toml"),
    ),
    (
        "kanagawa",
        include_str!("../../assets/themes/omarchy/kanagawa.toml"),
    ),
    (
        "last-horizon",
        include_str!("../../assets/themes/omarchy/last-horizon.toml"),
    ),
    (
        "lumon",
        include_str!("../../assets/themes/omarchy/lumon.toml"),
    ),
    (
        "lupine",
        include_str!("../../assets/themes/omarchy/lupine.toml"),
    ),
    (
        "matte-black",
        include_str!("../../assets/themes/omarchy/matte-black.toml"),
    ),
    (
        "miasma",
        include_str!("../../assets/themes/omarchy/miasma.toml"),
    ),
    (
        "nord",
        include_str!("../../assets/themes/omarchy/nord.toml"),
    ),
    (
        "retro-82",
        include_str!("../../assets/themes/omarchy/retro-82.toml"),
    ),
    (
        "ristretto",
        include_str!("../../assets/themes/omarchy/ristretto.toml"),
    ),
    (
        "rose-pine",
        include_str!("../../assets/themes/omarchy/rose-pine.toml"),
    ),
    (
        "solitude",
        include_str!("../../assets/themes/omarchy/solitude.toml"),
    ),
    (
        "starship",
        include_str!("../../assets/themes/omarchy/starship.toml"),
    ),
    (
        "tokyo-night",
        include_str!("../../assets/themes/omarchy/tokyo-night.toml"),
    ),
    (
        "vantablack",
        include_str!("../../assets/themes/omarchy/vantablack.toml"),
    ),
    (
        "white",
        include_str!("../../assets/themes/omarchy/white.toml"),
    ),
];

/// Where the themes are read from. Passed in, so tests never touch the real home folder.
#[derive(Clone, Debug)]
pub struct Roots {
    /// The XDG state folder, which holds Omarchy's `omarchy/current` theme.
    pub state: PathBuf,
    /// Omarchy's own themes: `<folder>/<slug>/colors.toml`.
    pub system_themes: PathBuf,
    /// The person's own Omarchy themes, in the same layout.
    pub user_themes: PathBuf,
}

impl Roots {
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let base = |var: &str, fallback: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
        };
        Self {
            state: base("XDG_STATE_HOME", ".local/state"),
            system_themes: PathBuf::from("/usr/share/omarchy/themes"),
            user_themes: base("XDG_CONFIG_HOME", ".config").join("omarchy/themes"),
        }
    }

    /// Roots where nothing is installed, so only the bundled themes load.
    #[cfg(test)]
    pub fn none() -> Self {
        let nowhere = PathBuf::from("/nonexistent/opendraw-theme-roots");
        Self {
            state: nowhere.clone(),
            system_themes: nowhere.join("system"),
            user_themes: nowhere.join("user"),
        }
    }

    /// Omarchy's current theme folder. A switch replaces it, so it is read, never held open.
    fn omarchy_current(&self) -> PathBuf {
        self.state.join("omarchy/current")
    }
}

/// A theme in the catalogue.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub slug: String,
    pub name: String,
    pub colors: ThemeColors,
    pub chrome: Chrome,
}

impl Entry {
    fn omarchy(slug: &str, colors: ThemeColors) -> Self {
        Self {
            slug: slug.to_owned(),
            name: display_name(slug),
            colors,
            chrome: Chrome::derive(&colors),
        }
    }

    fn opendraw(dark: bool) -> Self {
        let (slug, name) = if dark {
            (OPENDRAW_DARK, "OpenDraw Dark")
        } else {
            (OPENDRAW_LIGHT, "OpenDraw Light")
        };
        Self {
            slug: slug.to_owned(),
            name: name.to_owned(),
            colors: ThemeColors::opendraw(dark),
            chrome: Chrome::opendraw(dark),
        }
    }
}

/// Every theme the window can show, the two OpenDraw palettes first.
#[derive(Debug)]
pub struct Catalogue {
    light: Entry,
    dark: Entry,
    omarchy: Vec<Entry>,
}

impl Catalogue {
    /// The bundled themes, then the installed ones: an installed theme replaces a bundled one with
    /// the same slug, and a new slug is added. The person's folder wins over Omarchy's.
    pub fn load(roots: &Roots) -> Self {
        let mut themes: BTreeMap<String, ThemeColors> = BUNDLED
            .iter()
            .filter_map(|(slug, text)| Some(((*slug).to_owned(), ThemeColors::parse(text)?)))
            .collect();
        for folder in [&roots.system_themes, &roots.user_themes] {
            themes.extend(installed(folder));
        }
        Self {
            light: Entry::opendraw(false),
            dark: Entry::opendraw(true),
            omarchy: themes
                .iter()
                .map(|(slug, colors)| Entry::omarchy(slug, *colors))
                .collect(),
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        [&self.light, &self.dark]
            .into_iter()
            .chain(self.omarchy.iter())
    }

    pub fn get(&self, slug: &str) -> Option<&Entry> {
        self.entries().find(|entry| entry.slug == slug)
    }

    /// OpenDraw's light or dark palette.
    pub fn opendraw(&self, dark: bool) -> &Entry {
        if dark { &self.dark } else { &self.light }
    }
}

/// The Omarchy themes in `folder`. A folder without a valid palette is skipped, and so is one named
/// like a setting (`auto`, `system`), which could not be chosen.
fn installed(folder: &Path) -> Vec<(String, ThemeColors)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let slug = path.file_name()?.to_str()?.to_owned();
            if !path.is_dir() || matches!(slug.as_str(), "auto" | "system") {
                return None;
            }
            let colors = ThemeColors::parse(&fs::read_to_string(path.join("colors.toml")).ok()?)?;
            Some((slug, colors))
        })
        .collect()
}

/// Omarchy's current theme, when Omarchy is installed and has one.
pub fn current(roots: &Roots) -> Option<Entry> {
    let folder = roots.omarchy_current();
    let colors = ThemeColors::parse(&fs::read_to_string(folder.join("theme/colors.toml")).ok()?)?;
    let slug = read_line(&folder.join("theme.name")).unwrap_or_else(|| "omarchy".to_owned());
    Some(Entry::omarchy(&slug, colors))
}

/// Omarchy's theme generation. It changes on every switch, so a change means the theme changed.
pub fn read_generation(roots: &Roots) -> Option<String> {
    read_line(&roots.omarchy_current().join("theme.generation"))
}

fn read_line(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let line = text.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// "tokyo-night" → "Tokyo Night", "retro-82" → "Retro 82".
pub fn display_name(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
