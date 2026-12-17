//! Grounded dashboards over selected workbook cells (E34).
//!
//! The agent may propose summary cards as addresses plus an operation. It may not supply numbers.
//! The host computes every value from the selected cells, keeps the contributing addresses with
//! each card, and checks that every number in the dashboard text is one the manifest produced.
//! Blank, text and uncached cells are never read as zero: a card that needs one says so.
//!
//! The cell values come from the workbook reader (E33). This module takes them as a plain map of
//! address to [`Cell`], so it does not depend on the reader's types.
use super::verify::numbers;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// The most cards one dashboard may propose.
pub const MAX_CARDS: usize = 24;
/// The most addresses one summing card may list.
pub const MAX_OPERANDS: usize = 500;
/// The largest proposal text accepted, in bytes.
pub const MAX_PROPOSAL_BYTES: usize = 64 * 1024;

/// One selected cell as the reader gives it.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Number(f64),
    Text(String),
    /// Blank, or a formula with no cached result. Never zero.
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// The sum of every listed address.
    Sum,
    /// Second minus first.
    Delta,
    /// First divided by second.
    Ratio,
    /// (Second minus first) divided by first, as a percentage.
    PctChange,
}

/// One card as the agent proposes it: addresses and an operation, never values.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub id: String,
    pub label: String,
    pub op: Op,
    /// The unit shown after the number. Explicit: no unit is guessed. `%` is written without a space.
    #[serde(default)]
    pub unit: String,
    pub operands: Vec<String>,
}

/// One computed card.
#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    pub id: String,
    pub label: String,
    pub value: Option<f64>,
    /// The text the card shows. None when no value could be computed.
    pub display: Option<String>,
    /// The addresses the value came from, as the agent listed them.
    pub contributors: Vec<String>,
    /// Why there is no value, for the person to read.
    pub note: Option<String>,
}

/// Every computed card and every number a dashboard may show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub metrics: Vec<Metric>,
    grounded: BTreeSet<String>,
}

/// Parses an agent's proposal. Unknown fields, including any `value`, are refused.
pub fn parse_proposal(json: &str) -> Result<Vec<Spec>, String> {
    if json.len() > MAX_PROPOSAL_BYTES {
        return Err("The proposal is too large".into());
    }
    serde_json::from_str::<Vec<Spec>>(json).map_err(|_| {
        "The proposal is not a list of cards with ids, labels, ops, units and operands".to_owned()
    })
}

fn format_value(value: f64, unit: &str, decimals: usize) -> String {
    let body = format!("{value:.decimals$}");
    match unit {
        "" => body,
        "%" => format!("{body}%"),
        unit => format!("{body} {unit}"),
    }
}

/// Computes every card from the selected cells.
pub fn compute(
    selected: &BTreeMap<String, Cell>,
    specs: &[Spec],
    decimals: usize,
) -> Result<Manifest, String> {
    if specs.len() > MAX_CARDS {
        return Err(format!("A dashboard has at most {MAX_CARDS} cards"));
    }
    if decimals > 6 {
        return Err("At most six decimal places".into());
    }
    let mut ids = BTreeSet::new();
    let mut metrics = Vec::with_capacity(specs.len());
    let mut grounded = BTreeSet::new();
    for spec in specs {
        if spec.id.trim().is_empty() || spec.id.len() > 64 || !ids.insert(spec.id.clone()) {
            return Err("Card ids must be unique and at most 64 bytes".into());
        }
        if spec.label.trim().is_empty() || spec.label.chars().count() > 200 {
            return Err(format!(
                "Card {} needs a label of at most 200 characters",
                spec.id
            ));
        }
        if spec.unit.chars().count() > 16 || spec.unit.chars().any(|c| c.is_ascii_digit()) {
            return Err(format!(
                "Card {} has a unit that is too long or contains digits",
                spec.id
            ));
        }
        let arity_ok = match spec.op {
            Op::Sum => (1..=MAX_OPERANDS).contains(&spec.operands.len()),
            Op::Delta | Op::Ratio | Op::PctChange => spec.operands.len() == 2,
        };
        if !arity_ok {
            return Err(format!(
                "Card {} has the wrong number of operands for its operation",
                spec.id
            ));
        }
        for address in &spec.operands {
            if !selected.contains_key(address) {
                return Err(format!("{address} is outside the selected cells"));
            }
        }

        let mut values = Vec::with_capacity(spec.operands.len());
        let mut note: Option<String> = None;
        for address in &spec.operands {
            match selected.get(address) {
                Some(Cell::Number(v)) if v.is_finite() => values.push(*v),
                _ => {
                    note.get_or_insert_with(|| format!("{address} has no number"));
                }
            }
        }
        let unit = if spec.op == Op::PctChange {
            "%"
        } else {
            spec.unit.trim()
        };
        let value = if note.is_some() {
            None
        } else {
            match spec.op {
                Op::Sum => Some(values.iter().sum::<f64>()),
                Op::Delta => Some(values[1] - values[0]),
                Op::Ratio if values[1] == 0.0 => {
                    note = Some("zero denominator".into());
                    None
                }
                Op::Ratio => Some(values[0] / values[1]),
                Op::PctChange if values[0] == 0.0 => {
                    note = Some("zero base".into());
                    None
                }
                Op::PctChange => Some((values[1] - values[0]) / values[0] * 100.0),
            }
        };
        let value = value.filter(|v| v.is_finite());
        if value.is_none() && note.is_none() {
            note = Some("the result is not a finite number".into());
        }
        let display = value.map(|v| format_value(v, unit, decimals));
        if let Some(text) = &display {
            grounded.extend(numbers(text));
        }
        metrics.push(Metric {
            id: spec.id.clone(),
            label: spec.label.clone(),
            value,
            display,
            contributors: spec.operands.clone(),
            note,
        });
    }
    Ok(Manifest { metrics, grounded })
}

/// Checks dashboard text. Every number in it must be one the manifest displays, written exactly
/// as displayed. Returns the numbers that are not grounded.
pub fn check_text(text: &str, manifest: &Manifest) -> Result<(), Vec<String>> {
    let ungrounded: Vec<String> = numbers(text)
        .into_iter()
        .filter(|n| !manifest.grounded.contains(n))
        .collect();
    if ungrounded.is_empty() {
        Ok(())
    } else {
        Err(ungrounded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells() -> BTreeMap<String, Cell> {
        BTreeMap::from([
            ("B2".to_owned(), Cell::Number(120.0)),
            ("B3".to_owned(), Cell::Number(80.0)),
            ("B4".to_owned(), Cell::Missing),
            ("C2".to_owned(), Cell::Text("n/a".into())),
            ("C3".to_owned(), Cell::Number(0.0)),
        ])
    }

    fn spec(id: &str, op: Op, operands: &[&str], unit: &str) -> Spec {
        Spec {
            id: id.into(),
            label: id.into(),
            op,
            unit: unit.into(),
            operands: operands.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn sums_and_deltas_are_computed_from_selected_cells() {
        let m = compute(
            &cells(),
            &[
                spec("total", Op::Sum, &["B2", "B3"], "EUR"),
                spec("delta", Op::Delta, &["B3", "B2"], "EUR"),
            ],
            2,
        )
        .unwrap();
        assert_eq!(m.metrics[0].display.as_deref(), Some("200.00 EUR"));
        assert_eq!(m.metrics[1].display.as_deref(), Some("40.00 EUR"));
        assert_eq!(m.metrics[0].contributors, vec!["B2", "B3"]);
    }

    #[test]
    fn blank_and_text_cells_are_never_zero() {
        let m = compute(&cells(), &[spec("gap", Op::Sum, &["B2", "B4"], "")], 0).unwrap();
        assert_eq!(m.metrics[0].value, None);
        assert_eq!(m.metrics[0].display, None);
        assert!(m.metrics[0].note.as_deref().unwrap().contains("B4"));
        let text = compute(&cells(), &[spec("t", Op::Sum, &["C2"], "")], 0).unwrap();
        assert!(text.metrics[0].value.is_none());
    }

    #[test]
    fn zero_denominator_gives_a_note_not_a_number() {
        let m = compute(&cells(), &[spec("r", Op::Ratio, &["B2", "C3"], "")], 1).unwrap();
        assert_eq!(m.metrics[0].value, None);
        assert_eq!(m.metrics[0].note.as_deref(), Some("zero denominator"));
    }

    #[test]
    fn percent_change_is_explicitly_a_percentage() {
        let m = compute(
            &cells(),
            &[spec("p", Op::PctChange, &["B2", "B3"], "EUR")],
            1,
        )
        .unwrap();
        assert_eq!(m.metrics[0].display.as_deref(), Some("-33.3%"));
    }

    #[test]
    fn addresses_outside_the_selection_are_refused() {
        let err = compute(&cells(), &[spec("x", Op::Sum, &["Z9"], "")], 0).unwrap_err();
        assert!(err.contains("Z9"));
    }

    #[test]
    fn proposals_cannot_carry_values() {
        let ok = parse_proposal(r#"[{"id":"a","label":"A","op":"sum","operands":["B2"]}]"#);
        assert!(ok.is_ok());
        let smuggled =
            parse_proposal(r#"[{"id":"a","label":"A","op":"sum","operands":["B2"],"value":999}]"#);
        assert!(smuggled.is_err());
    }

    #[test]
    fn every_displayed_number_must_be_grounded() {
        let m = compute(&cells(), &[spec("total", Op::Sum, &["B2", "B3"], "EUR")], 2).unwrap();
        assert!(check_text("Total is 200.00 EUR across two rows.", &m).is_ok());
        let bad = check_text("Total is 201.00 EUR.", &m).unwrap_err();
        assert_eq!(bad, vec!["201.00".to_owned()]);
    }

    #[test]
    fn units_cannot_smuggle_numbers() {
        assert!(compute(&cells(), &[spec("u", Op::Sum, &["B2"], "x2")], 0).is_err());
    }
}
