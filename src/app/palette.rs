//! Recent colours, the document's own palette, and built-in palette sets.
use super::AppState;

const MAX_RECENT: usize = 12;

/// A named set of swatches the style panel can show instead of the document palette.
pub struct PaletteSet {
    pub name: &'static str,
    pub colors: &'static [&'static str],
}

pub const SETS: &[PaletteSet] = &[
    PaletteSet {
        name: "Default",
        colors: &[
            "#282839", "#5541bf", "#e03131", "#f08c00", "#2f9e44", "#1098ad", "#eeebff", "#ffe99a",
            "#ffe3e3", "#e5f6ed", "#e5f1ff",
        ],
    },
    PaletteSet {
        name: "Warm marker",
        colors: &[
            "#7a2e00", "#b4421f", "#d9480f", "#e8590c", "#f08c00", "#f5a524", "#fff3bf", "#ffe8cc",
            "#ffd8a8", "#fff9db",
        ],
    },
    PaletteSet {
        name: "Blueprint",
        colors: &[
            "#0b2545", "#13315c", "#134074", "#1f6feb", "#8da9c4", "#c7ddf2", "#eef4ed",
        ],
    },
    PaletteSet {
        name: "Print-safe",
        colors: &[
            "#000000", "#404040", "#737373", "#a6a6a6", "#d9d9d9", "#ffffff",
        ],
    },
    PaletteSet {
        name: "Colour-blind safe",
        colors: &[
            "#000000", "#e69f00", "#56b4e9", "#009e73", "#f0e442", "#0072b2", "#d55e00", "#cc79a7",
        ],
    },
];

impl AppState {
    pub fn push_recent_color(&mut self, color: &str) {
        if !crate::scene::valid_color(color) || color == "auto" || color == "transparent" {
            return;
        }
        self.recent_colors.retain(|c| c != color);
        self.recent_colors.insert(0, color.to_owned());
        self.recent_colors.truncate(MAX_RECENT);
    }

    /// Adds `color` to the document's own palette (`meta.palette`), newest first, deduplicated.
    pub fn add_document_color(&mut self, color: &str) {
        if !crate::scene::valid_color(color) {
            return;
        }
        let mut next = self.store.document.clone();
        next.meta.palette.retain(|c| c != color);
        next.meta.palette.insert(0, color.to_owned());
        next.meta.palette.truncate(32);
        self.commit(next);
    }

    pub fn set_palette_set(&mut self, index: usize) {
        self.palette_set = index.min(SETS.len().saturating_sub(1));
    }

    pub fn active_palette(&self) -> &'static [&'static str] {
        SETS.get(self.palette_set)
            .map_or(SETS[0].colors, |s| s.colors)
    }
}
