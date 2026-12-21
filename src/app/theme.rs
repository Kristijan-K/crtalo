//! The window's colour theme: which one is drawn, and following Omarchy as its theme changes.

use super::AppState;
use crate::themes::{Resolved, ThemeChoice};
use rune::Tx;
use std::time::{Duration, Instant};

/// How often the window checks Omarchy's theme while it follows one.
pub(super) const CHECK_EVERY: Duration = Duration::from_secs(1);

impl AppState {
    /// Whether the window follows the chosen theme. Snapshots, canvas-only renders and headless
    /// drawing keep Crtalo's own palette, so their pictures do not depend on the machine.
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

    /// The interface size multiplier for the window chrome, clamped to its valid
    /// range. A corrupt or hand-edited settings file falls back to standard size
    /// instead of shrinking the chrome away or blowing it up.
    pub fn interface_scale(&self) -> f32 {
        let scale = self.settings.interface_scale;
        if scale.is_finite() {
            scale.clamp(0.75, 2.0)
        } else {
            1.0
        }
    }

    /// The interface sizes Settings offers, as multipliers.
    pub const INTERFACE_SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

    /// Makes `scale` the interface size at once and saves it with the other settings.
    /// Snapshots and canvas-only renders keep the setting in memory, like the other
    /// switches, so tests and renders never touch the settings file.
    pub fn choose_interface_scale(&mut self, scale: f32) {
        if (self.settings.interface_scale - scale).abs() < f32::EPSILON {
            return;
        }
        let scale = scale.clamp(0.75, 2.0);
        if self.snapshot_only || self.canvas_only {
            self.settings.interface_scale = scale;
        } else {
            match crate::ai::Settings::update(|s| s.interface_scale = scale) {
                Ok(next) => self.settings = next,
                Err(e) => {
                    self.error = Some(format!("Settings: {e}"));
                    return;
                }
            }
        }
        let percent = (self.interface_scale() * 100.0).round();
        self.status = format!("Interface size: {percent:.0}%");
    }

    /// Makes `choice` the theme at once and saves it with the other settings.
    pub fn choose_theme(&mut self, choice: ThemeChoice, tx: &mut Tx) {
        if *self.themes.choice() == choice {
            return;
        }
        let theme = choice.to_setting();
        let saved = if self.snapshot_only || self.canvas_only {
            let mut next = self.settings.clone();
            next.theme = theme;
            Ok(next)
        } else {
            crate::ai::Settings::update(|s| s.theme = theme)
        };
        match saved {
            Ok(next) => {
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

#[cfg(test)]
mod interface_scale_tests {
    #[test]
    fn interface_scale_clamps_to_its_valid_range() {
        let mut s = crate::app::tests::state();
        assert_eq!(s.interface_scale(), 1.0);
        for (setting, shown) in [(1.25, 1.25), (0.0, 0.75), (5.0, 2.0)] {
            s.settings.interface_scale = setting;
            assert_eq!(s.interface_scale(), shown, "setting {setting}");
        }
        s.settings.interface_scale = f32::NAN;
        assert_eq!(s.interface_scale(), 1.0);
    }
}
