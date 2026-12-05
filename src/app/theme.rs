//! The window's colour theme: which one is drawn, and following Omarchy as its theme changes.

use super::AppState;
use crate::themes::{Resolved, ThemeChoice};
use rune::Tx;
use std::time::{Duration, Instant};

/// How often the window checks Omarchy's theme while it follows one.
pub(super) const CHECK_EVERY: Duration = Duration::from_secs(1);

impl AppState {
    /// Whether the window follows the chosen theme. Snapshots, canvas-only renders and headless
    /// drawing keep OpenDraw's own palette, so their pictures do not depend on the machine.
    pub fn themed(&self) -> bool {
        !self.canvas_only && !self.snapshot_only
    }

    /// The theme the window draws with, as the system's dark setting is now.
    pub fn resolved_theme(&self, system_dark: bool) -> Resolved {
        if self.themed() {
            self.themes.resolve(system_dark)
        } else {
            self.themes.resolve_as(&ThemeChoice::System, system_dark)
        }
    }

    /// Once a second while the window follows Omarchy or a named theme, checks for a new Omarchy
    /// theme. True when the theme may have changed, so the window redraws.
    pub fn theme_tick(&mut self, now: Instant, tx: &mut Tx) -> bool {
        if !self.themed() || !self.themes.watches_omarchy() {
            return false;
        }
        let due = self
            .theme_checked
            .is_none_or(|at| now.duration_since(at) >= CHECK_EVERY);
        let changed = due && {
            self.theme_checked = Some(now);
            self.themes.refresh()
        };
        tx.wake_after(CHECK_EVERY);
        changed
    }

    /// Makes `choice` the theme at once and saves it with the other settings.
    pub fn choose_theme(&mut self, choice: ThemeChoice, tx: &mut Tx) {
        if *self.themes.choice() == choice {
            return;
        }
        let mut next = self.settings.clone();
        next.theme = choice.to_setting();
        match next.save() {
            Ok(()) => {
                self.settings = next;
                self.themes.set_choice(choice);
                let name = self.resolved_theme(self.system_dark.get()).name;
                self.status = format!("Theme: {name}");
                tx.wake_after(CHECK_EVERY);
            }
            Err(e) => self.error = Some(format!("Settings: {e}")),
        }
    }
}
