//! Options a unit redraw runs with, and the scope the agent's patch is checked against.
//!
//! Everything here is plain data. The options are frozen when a job starts; the scope is derived
//! from the unit's allowlist and region, never from the agent.
use crate::canvas_api::Scope;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Longest instruction text the person may give, in characters.
pub const MAX_INSTRUCTIONS: usize = 8_000;
/// Most elements one unit redraw may add.
pub const MAX_NEW_ELEMENTS: usize = 500;

/// How the words and numbers of the unit may change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    /// Every text span and number stays exactly as extracted, in any position.
    #[default]
    Preserve,
    /// Words may be shortened; every number must survive, and no new number may appear.
    Simplify,
    /// Words may be rewritten; numbers obey the same rule as Simplify.
    Rewrite,
}

/// How the arrangement of the unit may change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// Existing elements keep their geometry and none is deleted.
    #[default]
    Preserve,
    /// Elements may move or resize; none is deleted unless content rules allow it.
    Improve,
    /// Elements may move, resize and be removed.
    Redesign,
}

/// Whether images from the source may be reused as they are, or drawn again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Images {
    #[default]
    Reuse,
    Redraw,
}

/// Everything the person chose for one redraw run. Frozen when the job starts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub content: Content,
    pub layout: Layout,
    pub images: Images,
    /// The person's request, at most [`MAX_INSTRUCTIONS`] characters. The agent reads it as a
    /// request; document text is quoted separately and never treated as instructions.
    pub instructions: String,
    /// The model for this run. Empty means the saved default.
    pub model: String,
    /// The saved style slug the run follows (`default` or a person's style), or None.
    pub style: Option<String>,
    /// The built-in Smart Import redraw look (`clean` or `hand`), separate from saved style slugs.
    pub look: Option<String>,
    /// Derived numbers the person approved, as they will appear. Only these may be new numbers.
    pub approved_numbers: Vec<String>,
}

impl Options {
    pub fn validate(&self) -> Result<(), String> {
        let count = self.instructions.chars().count();
        if count > MAX_INSTRUCTIONS {
            return Err(format!(
                "Instructions are {count} characters; the limit is {MAX_INSTRUCTIONS}"
            ));
        }
        if self
            .instructions
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err("Instructions contain control characters".into());
        }
        Ok(())
    }
}

/// The scope a unit's patch runs under: additions inside the unit's region, changes and deletions
/// only to the ids the packet listed as editable. Everything else in the unit is read-only context.
pub fn unit_scope(editable: &BTreeSet<String>, region: [f32; 4]) -> Scope {
    let ids: Vec<String> = editable.iter().cloned().collect();
    Scope::everything().restricted_to(&ids).within(Some(region))
}
