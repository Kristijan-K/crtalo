//! Colour themes for the window.
//!
//! The choice is Auto (Omarchy's current theme when there is one, else OpenDraw by the system's
//! dark setting), System (OpenDraw by the system's setting), or one named theme. Only the
//! interactive window follows a theme; headless renders and exports never read one.

mod catalogue;
mod chrome;
mod colors;
#[cfg(test)]
mod tests;

pub use catalogue::{Catalogue, Entry, Roots, current, read_generation};
pub use chrome::Chrome;
pub use colors::ThemeColors;

/// What the person chose in Settings. Saved as a string: `auto`, `system` or a theme's slug.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    Auto,
    System,
    Named(String),
}

impl ThemeChoice {
    /// An unknown or empty setting is Auto. A slug that names no theme falls back to Auto too.
    pub fn from_setting(text: &str) -> Self {
        match text.trim() {
            "" | "auto" => Self::Auto,
            "system" => Self::System,
            slug => Self::Named(slug.to_owned()),
        }
    }

    pub fn to_setting(&self) -> String {
        match self {
            Self::Auto => "auto".to_owned(),
            Self::System => "system".to_owned(),
            Self::Named(slug) => slug.clone(),
        }
    }
}

/// The theme the window draws with.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub name: String,
    pub chrome: Chrome,
}

/// The theme for `choice`. Auto uses Omarchy's current theme when there is one; a named theme that
/// is missing falls back to Auto.
pub fn resolve(
    choice: &ThemeChoice,
    catalogue: &Catalogue,
    system_dark: bool,
    omarchy: Option<&Entry>,
) -> Resolved {
    let system = catalogue.opendraw(system_dark);
    let entry = match choice {
        ThemeChoice::System => system,
        ThemeChoice::Auto => omarchy.unwrap_or(system),
        ThemeChoice::Named(slug) => catalogue.get(slug).or(omarchy).unwrap_or(system),
    };
    Resolved {
        name: entry.name.clone(),
        chrome: entry.chrome,
    }
}

/// One line of the Settings theme list.
#[derive(Clone, Debug)]
pub struct Row {
    pub choice: ThemeChoice,
    pub label: String,
    pub colors: ThemeColors,
}

/// The themes the window follows, with the state needed to re-read Omarchy as it changes.
pub struct Themes {
    roots: Roots,
    choice: ThemeChoice,
    catalogue: Catalogue,
    omarchy: Option<Entry>,
    generation: Option<String>,
}

impl Themes {
    pub fn load(roots: Roots, choice: ThemeChoice) -> Self {
        let catalogue = Catalogue::load(&roots);
        let omarchy = current(&roots);
        let generation = read_generation(&roots);
        Self {
            roots,
            choice,
            catalogue,
            omarchy,
            generation,
        }
    }

    pub fn choice(&self) -> &ThemeChoice {
        &self.choice
    }

    pub fn set_choice(&mut self, choice: ThemeChoice) {
        self.choice = choice;
    }

    /// Whether the window must keep checking Omarchy. A System choice does not depend on it.
    pub fn watches_omarchy(&self) -> bool {
        self.choice != ThemeChoice::System
    }

    /// Re-reads the catalogue and Omarchy's theme, so new installed themes are listed.
    pub fn reload(&mut self) {
        *self = Self::load(self.roots.clone(), self.choice.clone());
    }

    /// Checks Omarchy's generation and reloads when it changed. True when the theme may have changed.
    pub fn refresh(&mut self) -> bool {
        let Some(generation) = read_generation(&self.roots) else {
            return false;
        };
        if self.generation.as_ref() == Some(&generation) {
            return false;
        }
        // Omarchy replaces its folder while it switches. If the palette is not there yet, the
        // next check tries again.
        let Some(omarchy) = current(&self.roots) else {
            return false;
        };
        self.generation = Some(generation);
        self.omarchy = Some(omarchy);
        self.catalogue = Catalogue::load(&self.roots);
        true
    }

    pub fn resolve(&self, system_dark: bool) -> Resolved {
        self.resolve_as(&self.choice, system_dark)
    }

    pub fn resolve_as(&self, choice: &ThemeChoice, system_dark: bool) -> Resolved {
        resolve(choice, &self.catalogue, system_dark, self.omarchy.as_ref())
    }

    /// The Settings list: Auto, System, then every catalogued theme.
    pub fn rows(&self, system_dark: bool) -> Vec<Row> {
        let system = self.catalogue.opendraw(system_dark);
        let (auto_label, auto_colors) = match &self.omarchy {
            Some(omarchy) => (format!("Auto (Omarchy: {})", omarchy.name), omarchy.colors),
            None => (
                "Auto — match Omarchy, else system".to_owned(),
                system.colors,
            ),
        };
        let mut rows = vec![
            Row {
                choice: ThemeChoice::Auto,
                label: auto_label,
                colors: auto_colors,
            },
            Row {
                choice: ThemeChoice::System,
                label: "System light/dark".to_owned(),
                colors: system.colors,
            },
        ];
        rows.extend(self.catalogue.entries().map(|entry| Row {
            choice: ThemeChoice::Named(entry.slug.clone()),
            label: entry.name.clone(),
            colors: entry.colors,
        }));
        rows
    }
}

