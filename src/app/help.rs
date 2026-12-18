//! Help's open tab and the What's new view's navigation. Window state only, never saved.
use super::{AppState, Modal};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HelpTab {
    #[default]
    Shortcuts,
    WhatsNew,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum WhatsNewView {
    /// The installed version and its highlights.
    #[default]
    Installed,
    /// One published release, by version.
    Release(String),
    /// The unreleased notes, kept distinct from every published release.
    Unreleased,
    /// The whole bundled changelog, including Unreleased.
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct HelpState {
    pub tab: HelpTab,
    pub view: WhatsNewView,
}

impl AppState {
    /// Open Help on the keyboard reference. Does nothing while another dialog is open.
    pub fn open_help(&mut self) {
        if self.modal != Modal::None {
            return;
        }
        self.help.tab = HelpTab::Shortcuts;
        self.modal = Modal::Help;
    }

    /// Open Help straight on What's new, showing the installed release.
    pub fn open_whats_new(&mut self) {
        if self.modal != Modal::None {
            return;
        }
        self.help.tab = HelpTab::WhatsNew;
        self.help.view = WhatsNewView::Installed;
        self.modal = Modal::Help;
    }

    pub fn show_help_tab(&mut self, tab: HelpTab) {
        self.help.tab = tab;
        if tab == HelpTab::WhatsNew {
            self.help.view = WhatsNewView::Installed;
        }
    }
}
