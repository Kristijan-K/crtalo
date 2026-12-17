//! Edit → Paste as…: the readings the clipboard really offers. Each option is enabled only by a
//! representation that is present, and a disabled option says what is missing. The menu itself is
//! the document UI's; this is the model it lists and the hook it calls (`request_paste_as`).
#![allow(dead_code)] // The Paste as menu (U13) consumes this; tests cover it until then.

use crate::app::paste_route::{PasteAsTarget, offers_table};
use rune::ClipboardContent;

/// One row of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteAsOption {
    pub target: PasteAsTarget,
    pub label: &'static str,
    pub enabled: bool,
    /// Why the option is disabled; empty when it is enabled.
    pub reason: &'static str,
}

/// The menu rows for the clipboard now, in their fixed order.
pub fn options(content: &ClipboardContent) -> Vec<PasteAsOption> {
    let text = content.text().trim();
    let has_text = !text.is_empty();
    let picture = content.image().is_some();
    vec![
        row(
            PasteAsTarget::Table,
            "Table",
            offers_table(content),
            "No table on the clipboard",
        ),
        row(
            PasteAsTarget::Picture,
            "Picture",
            picture,
            "No picture on the clipboard",
        ),
        row(
            PasteAsTarget::Text,
            "Text",
            has_text,
            "No plain text on the clipboard",
        ),
        row(
            PasteAsTarget::Code,
            "Code",
            has_text,
            "No plain text on the clipboard",
        ),
    ]
}

fn row(
    target: PasteAsTarget,
    label: &'static str,
    present: bool,
    missing: &'static str,
) -> PasteAsOption {
    PasteAsOption {
        target,
        label,
        enabled: present,
        reason: if present { "" } else { missing },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(content: &ClipboardContent) -> Vec<(&'static str, bool)> {
        options(content)
            .into_iter()
            .map(|o| (o.label, o.enabled))
            .collect()
    }

    #[test]
    fn only_the_representations_present_are_enabled() {
        let text = ClipboardContent::new("a,b\n1,2");
        assert_eq!(
            enabled(&text),
            vec![
                ("Table", true),
                ("Picture", false),
                ("Text", true),
                ("Code", true)
            ]
        );
    }

    #[test]
    fn an_html_only_table_offers_a_table_and_no_text() {
        let html = ClipboardContent::new("").with_html("<table><tr><td>1</td></tr></table>");
        assert_eq!(
            enabled(&html),
            vec![
                ("Table", true),
                ("Picture", false),
                ("Text", false),
                ("Code", false)
            ]
        );
    }

    #[test]
    fn a_disabled_option_names_what_is_missing() {
        let nothing = ClipboardContent::new("");
        let rows = options(&nothing);
        assert!(rows.iter().all(|o| !o.enabled));
        assert_eq!(rows[1].reason, "No picture on the clipboard");
        assert!(!rows.iter().any(|o| o.enabled));
    }
}
