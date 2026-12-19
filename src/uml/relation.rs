//! UML relationship presets: one meaning maps to a dash style, two heads and an optional default
//! label. The meaning is kept beside the style so later hand edits keep it for export and lint.
use crate::scene::{Arrowhead, Dash, Relation};

/// The dash, head at the start (`tail`), head at the end (`head`) and default label of a relation.
/// `None` heads mean no head is drawn at that end.
pub fn preset(
    relation: Relation,
) -> (
    Dash,
    Option<Arrowhead>,
    Option<Arrowhead>,
    Option<&'static str>,
) {
    match relation {
        Relation::Association => (Dash::Solid, None, None, None),
        Relation::Directed => (Dash::Solid, None, Some(Arrowhead::Arrow), None),
        Relation::Generalization => (Dash::Solid, None, Some(Arrowhead::TriangleOpen), None),
        Relation::Realization => (Dash::Dashed, None, Some(Arrowhead::TriangleOpen), None),
        Relation::Dependency => (Dash::Dashed, None, Some(Arrowhead::Arrow), None),
        Relation::Aggregation => (Dash::Solid, Some(Arrowhead::DiamondOpen), None, None),
        Relation::Composition => (Dash::Solid, Some(Arrowhead::Diamond), None, None),
        Relation::Include => (
            Dash::Dashed,
            None,
            Some(Arrowhead::Arrow),
            Some("«include»"),
        ),
        Relation::Extend => (Dash::Dashed, None, Some(Arrowhead::Arrow), Some("«extend»")),
        Relation::Transition => (Dash::Solid, None, Some(Arrowhead::Arrow), None),
    }
}

/// The default label of a relation, if it has one.
pub fn preset_label(relation: Relation) -> Option<&'static str> {
    preset(relation).3
}

/// A human title for the relation picker and tooltips.
pub fn title(relation: Relation) -> &'static str {
    match relation {
        Relation::Association => "Association",
        Relation::Directed => "Directed association",
        Relation::Generalization => "Generalization",
        Relation::Realization => "Realization",
        Relation::Dependency => "Dependency",
        Relation::Aggregation => "Aggregation",
        Relation::Composition => "Composition",
        Relation::Include => "Include",
        Relation::Extend => "Extend",
        Relation::Transition => "Transition",
    }
}

/// A short explanation shown when the pointer rests on the relation button.
pub fn hint(relation: Relation) -> &'static str {
    match relation {
        Relation::Association => "Association — solid line, no heads",
        Relation::Directed => "Directed association — solid line, open arrow",
        Relation::Generalization => "Generalization — solid line, hollow triangle",
        Relation::Realization => "Realization — dashed line, hollow triangle",
        Relation::Dependency => "Dependency — dashed line, open arrow",
        Relation::Aggregation => "Aggregation — solid line, hollow diamond at the start",
        Relation::Composition => "Composition — solid line, filled diamond at the start",
        Relation::Include => "Include — dashed arrow labelled «include»",
        Relation::Extend => "Extend — dashed arrow labelled «extend»",
        Relation::Transition => "Transition — solid line, open arrow",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relation_presets_set_dash_and_heads() {
        let table = [
            (Relation::Association, Dash::Solid, None, None, None),
            (
                Relation::Directed,
                Dash::Solid,
                None,
                Some(Arrowhead::Arrow),
                None,
            ),
            (
                Relation::Generalization,
                Dash::Solid,
                None,
                Some(Arrowhead::TriangleOpen),
                None,
            ),
            (
                Relation::Realization,
                Dash::Dashed,
                None,
                Some(Arrowhead::TriangleOpen),
                None,
            ),
            (
                Relation::Dependency,
                Dash::Dashed,
                None,
                Some(Arrowhead::Arrow),
                None,
            ),
            (
                Relation::Aggregation,
                Dash::Solid,
                Some(Arrowhead::DiamondOpen),
                None,
                None,
            ),
            (
                Relation::Composition,
                Dash::Solid,
                Some(Arrowhead::Diamond),
                None,
                None,
            ),
            (
                Relation::Include,
                Dash::Dashed,
                None,
                Some(Arrowhead::Arrow),
                Some("«include»"),
            ),
            (
                Relation::Extend,
                Dash::Dashed,
                None,
                Some(Arrowhead::Arrow),
                Some("«extend»"),
            ),
            (
                Relation::Transition,
                Dash::Solid,
                None,
                Some(Arrowhead::Arrow),
                None,
            ),
        ];
        for (relation, dash, tail, head, label) in table {
            assert_eq!(
                preset(relation),
                (dash, tail, head, label),
                "{}",
                title(relation)
            );
        }
        for &relation in Relation::ALL {
            assert!(!title(relation).is_empty());
            assert!(!hint(relation).is_empty());
        }
    }
}
