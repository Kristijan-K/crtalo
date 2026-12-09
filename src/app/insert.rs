//! Window-only starting choices for inserts that contain a variable number of parts.
use super::{AppState, Modal};
use crate::scene::LaneOrientation;
use rune::TextEdit;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertKind {
    Lanes(LaneOrientation),
    Erd,
    Table,
    Timeline,
}

/// One count's label, default and inclusive range.
type CountSpan = (&'static str, usize, usize, usize);

pub struct InsertOptions {
    pub kind: InsertKind,
    pub primary: TextEdit,
    pub secondary: TextEdit,
    pub error: Option<String>,
}

impl InsertKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Lanes(LaneOrientation::Horizontal) => "Horizontal swimlanes",
            Self::Lanes(LaneOrientation::Vertical) => "Vertical swimlanes",
            Self::Erd => "ERD table",
            Self::Table => "Table",
            Self::Timeline => "Timeline",
        }
    }

    /// Label, default and inclusive range for each starting count.
    pub fn counts(self) -> (&'static str, usize, usize, usize, Option<CountSpan>) {
        match self {
            Self::Lanes(_) => ("Lanes", 3, 1, 50, None),
            Self::Erd => ("Fields", 2, 0, 199, None),
            Self::Table => (
                "Rows (including header)",
                4,
                1,
                100,
                Some(("Columns", 3, 1, 20)),
            ),
            Self::Timeline => (
                "Lanes",
                3,
                1,
                crate::timeline::MAX_LANES,
                Some(("Tracks", 2, 1, crate::timeline::MAX_TRACKS)),
            ),
        }
    }
}

impl AppState {
    pub fn configure_insert(&mut self, kind: InsertKind) {
        if self.gesture.is_some() || self.modal != Modal::None || self.presenting() {
            return;
        }
        let (_, first, _, _, second) = kind.counts();
        self.insert_options = Some(InsertOptions {
            kind,
            primary: TextEdit::new(first.to_string()),
            secondary: TextEdit::new(second.map_or(String::new(), |(_, n, _, _)| n.to_string())),
            error: None,
        });
        self.popover = None;
        self.modal = Modal::InsertOptions;
    }

    pub fn cancel_insert_options(&mut self) {
        self.insert_options = None;
        self.modal = Modal::None;
    }

    pub fn step_insert_count(&mut self, secondary: bool, delta: isize) {
        let Some(options) = self.insert_options.as_mut() else {
            return;
        };
        let (_, first, min, max, second) = options.kind.counts();
        let (edit, default, min, max) = if secondary {
            let Some((_, default, min, max)) = second else {
                return;
            };
            (&mut options.secondary, default, min, max)
        } else {
            (&mut options.primary, first, min, max)
        };
        let current = edit
            .text
            .trim()
            .parse::<usize>()
            .unwrap_or(default)
            .clamp(min, max);
        *edit = TextEdit::new(
            current
                .saturating_add_signed(delta)
                .clamp(min, max)
                .to_string(),
        );
        options.error = None;
    }

    pub fn confirm_insert_options(&mut self) {
        let Some(options) = self.insert_options.as_mut() else {
            return;
        };
        let kind = options.kind;
        let (label, _, min, max, second) = kind.counts();
        let parse = |text: &str, label: &str, min: usize, max: usize| {
            text.trim()
                .parse::<usize>()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| format!("{label} must be a whole number from {min} to {max}."))
        };
        let result = parse(&options.primary.text, label, min, max).and_then(|first| {
            second.map_or(Ok((first, 0)), |(label, _, min, max)| {
                parse(&options.secondary.text, label, min, max).map(|second| (first, second))
            })
        });
        let (first, second) = match result {
            Ok(values) => values,
            Err(error) => {
                options.error = Some(error);
                return;
            }
        };
        self.cancel_insert_options();
        match kind {
            InsertKind::Lanes(orientation) => self.insert_lanes(orientation, first),
            InsertKind::Erd if first == 2 => self.insert_erd(),
            InsertKind::Erd => self.insert_erd_with_fields(first),
            InsertKind::Table => self.insert_table(first, second),
            InsertKind::Timeline if (first, second) == (3, 2) => self.insert_timeline(),
            InsertKind::Timeline => self.insert_timeline_with_counts(first, second),
        }
    }
}
