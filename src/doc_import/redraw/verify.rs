//! Checks one agent answer against its unit before anything may use it.
//!
//! The agent's own scope and claims are never trusted. Every answer is applied to the packet's
//! private draft with the unit's scope, then checked for: library and camera changes, hidden or
//! off-region content, locked or non-editable elements, asset allowlists, layout rules, text and
//! number fidelity for the chosen content mode, the element budget and the full document
//! validator. All problems are collected so a repair can name every one of them.
use super::packet::{Packet, texts};
use super::policy::{Content, Images, Layout, MAX_NEW_ELEMENTS, unit_scope};
use crate::scene::{Document, Element, Patch, valid_asset};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// One reason an answer was rejected. `message` is safe to show the person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub message: String,
    pub ids: Vec<String>,
}

/// An answer that passed every check: the unit's document after the patch, and the patch itself.
#[derive(Clone, Debug)]
pub struct Accepted {
    pub document: Document,
    pub patch: Patch,
    /// Asset names the accepted elements reference, sorted.
    pub assets: Vec<String>,
}

fn issue(code: &'static str, message: impl Into<String>, ids: Vec<String>) -> Issue {
    Issue {
        code,
        message: message.into(),
        ids,
    }
}

/// Folds text for comparison: no-break and zero-width characters, typographic minus and dashes,
/// common ligatures, and runs of whitespace. It does not change case, digits or punctuation.
/// Full Unicode normalisation needs a dependency this tree does not have yet; until then text
/// that differs only in composed/decomposed form is reported, not silently matched.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' => {}
            '\u{00A0}' | '\u{2007}' | '\u{2009}' | '\u{202F}' => out.push(' '),
            '\u{2212}' | '\u{2013}' => out.push('-'),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            other => out.push(other),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_numeric(c: char) -> bool {
    c.is_ascii_digit()
        || matches!(
            c,
            '.' | ',' | ':' | '/' | '-' | '+' | '%' | '$' | '€' | '£' | '¥'
        )
}

/// The numeric tokens of `text` in order, exactly as written (after [`fold`]). A token keeps its
/// sign, separators, currency and percent sign, so `$1,200` and `1200` are different facts.
pub fn numbers(text: &str) -> Vec<String> {
    let folded = fold(text);
    let mut out = Vec::new();
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut Vec<String>| {
        let trimmed = token
            .trim_start_matches(['.', ',', ':', '/'])
            .trim_end_matches(['.', ',', ':', '/', '-', '+']);
        if trimmed.chars().any(|c| c.is_ascii_digit()) {
            out.push(trimmed.to_owned());
        }
        token.clear();
    };
    for c in folded.chars() {
        if is_numeric(c) {
            token.push(c);
        } else {
            flush(&mut token, &mut out);
        }
    }
    flush(&mut token, &mut out);
    out
}

/// Every text span in the document, folded, counted as a multiset.
fn spans(document: &Document) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for element in &document.elements {
        for text in texts(element) {
            let folded = fold(&text);
            if !folded.is_empty() {
                *counts.entry(folded).or_insert(0) += 1;
            }
        }
    }
    counts
}

/// Numbers of the document as a multiset, taken from its spans.
fn number_counts(spans: &BTreeMap<String, usize>) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for (text, n) in spans {
        for number in numbers(text) {
            *counts.entry(number).or_insert(0) += n;
        }
    }
    counts
}

/// Items of `a` that `b` does not contain, with multiplicity, for messages.
fn difference(a: &BTreeMap<String, usize>, b: &BTreeMap<String, usize>) -> Vec<String> {
    let mut out = Vec::new();
    for (key, &count) in a {
        let have = b.get(key).copied().unwrap_or(0);
        for _ in have..count {
            out.push(key.clone());
        }
    }
    out
}

/// Short, bounded quotation for an error message.
fn quote(items: &[String]) -> String {
    let shown: Vec<String> = items
        .iter()
        .take(3)
        .map(|s| {
            let short: String = s.chars().take(60).collect();
            format!("\"{short}\"")
        })
        .collect();
    let more = items.len().saturating_sub(3);
    if more > 0 {
        format!("{} and {more} more", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

fn geometry(e: &Element) -> (f32, f32, f32, f32, f32, &[[f32; 2]]) {
    (e.x, e.y, e.w, e.h, e.rotation, e.points.as_slice())
}

/// Verifies one answer. `produced` lists the asset names the provider validated for this run.
pub fn verify(
    packet: &Packet,
    patch: &Patch,
    produced: &BTreeSet<String>,
) -> Result<Accepted, Vec<Issue>> {
    let mut issues = Vec::new();
    let base = &packet.draft;
    let base_by_id: HashMap<&str, &Element> =
        base.elements.iter().map(|e| (e.id.as_str(), e)).collect();

    if patch.components.is_some()
        || patch.tokens.is_some()
        || patch.named_styles.is_some()
        || patch.lineage.is_some()
    {
        issues.push(issue(
            "global",
            "The answer changed the component library, tokens, styles or lineage; only elements may change",
            vec![],
        ));
    }

    let next = match unit_scope(&packet.editable, packet.region).apply(base, patch) {
        Ok(next) => next,
        Err(message) => {
            issues.push(issue("scope", message, vec![]));
            return Err(issues);
        }
    };

    let mut added = 0usize;
    for element in &patch.upsert_elements {
        let before = base_by_id.get(element.id.as_str()).copied();
        if before.is_none() {
            added += 1;
        }
        if element.hidden {
            issues.push(issue(
                "hidden",
                "New hidden content is not allowed",
                vec![element.id.clone()],
            ));
        }
        if element.kind == "scene" || element.scene.is_some() {
            issues.push(issue(
                "camera",
                "Scenes and cameras belong to the host; the answer may not create or change them",
                vec![element.id.clone()],
            ));
        }
        if let Some(image) = &element.image {
            let known = packet.assets.contains(&image.asset) || produced.contains(&image.asset);
            if !valid_asset(&image.asset) || !known {
                issues.push(issue(
                    "asset",
                    "An image is not an approved asset for this unit",
                    vec![element.id.clone()],
                ));
            }
            if packet.options.images == Images::Reuse {
                let previous = before
                    .and_then(|b| b.image.as_ref())
                    .map(|i| i.asset.as_str());
                if previous != Some(image.asset.as_str()) {
                    issues.push(issue(
                        "images",
                        "Images are reused as they are; the answer may not add or replace one",
                        vec![element.id.clone()],
                    ));
                }
            }
        }
        if let Some(before) = before
            && packet.options.layout == Layout::Preserve
            && geometry(before) != geometry(element)
        {
            issues.push(issue(
                "layout",
                "Layout is preserved: this element may not move, resize or rotate",
                vec![element.id.clone()],
            ));
        }
    }

    let deletes = &patch.delete_ids;
    let may_delete = match packet.options.layout {
        Layout::Redesign => true,
        Layout::Improve => packet.options.content != Content::Preserve,
        Layout::Preserve => false,
    };
    if !deletes.is_empty() && !may_delete {
        issues.push(issue(
            "layout",
            "Deleting elements needs Redesign layout, or Improve with a content mode that allows rewriting",
            deletes.clone(),
        ));
    }

    if added > MAX_NEW_ELEMENTS {
        issues.push(issue(
            "count",
            format!("The answer adds {added} elements; the limit is {MAX_NEW_ELEMENTS}"),
            vec![],
        ));
    }

    let source_spans = spans(base);
    let output_spans = spans(&next);
    match packet.options.content {
        Content::Preserve => {
            let lost = difference(&source_spans, &output_spans);
            let added_text = difference(&output_spans, &source_spans);
            if !lost.is_empty() {
                issues.push(issue(
                    "text",
                    format!(
                        "Preserve: text or numbers were lost or changed: {}",
                        quote(&lost)
                    ),
                    vec![],
                ));
            }
            if !added_text.is_empty() {
                issues.push(issue(
                    "text",
                    format!(
                        "Preserve: text or numbers were added or changed: {}",
                        quote(&added_text)
                    ),
                    vec![],
                ));
            }
            // Tables compare by typed value and position, not as a bag of cells.
            for before in &base.elements {
                let Some(before_table) = &before.table else {
                    continue;
                };
                if let Some(after) = next.elements.iter().find(|e| e.id == before.id)
                    && after.table.as_ref().map(|t| &t.rows) != Some(&before_table.rows)
                {
                    issues.push(issue(
                        "table",
                        "Preserve: a table's cells or their positions changed",
                        vec![before.id.clone()],
                    ));
                }
            }
        }
        Content::Simplify | Content::Rewrite => {
            let source_numbers = number_counts(&source_spans);
            let output_numbers = number_counts(&output_spans);
            let approved: BTreeSet<String> = packet
                .options
                .approved_numbers
                .iter()
                .flat_map(|t| numbers(t))
                .collect();
            let missing: Vec<String> = difference(&source_numbers, &output_numbers);
            if !missing.is_empty() {
                issues.push(issue(
                    "numbers",
                    format!(
                        "A source number is missing from the answer: {}",
                        quote(&missing)
                    ),
                    vec![],
                ));
            }
            let invented: Vec<String> = output_numbers
                .keys()
                .filter(|n| !source_numbers.contains_key(*n) && !approved.contains(*n))
                .cloned()
                .collect();
            if !invented.is_empty() {
                issues.push(issue(
                    "numbers",
                    format!(
                        "The answer adds numbers that are not in the source: {}",
                        quote(&invented)
                    ),
                    vec![],
                ));
            }
        }
    }

    if let Err(message) = next.validate() {
        issues.push(issue("invalid", message, vec![]));
    }

    if !issues.is_empty() {
        return Err(issues);
    }
    let mut assets: BTreeSet<String> = BTreeSet::new();
    for e in &next.elements {
        if let Some(image) = &e.image {
            assets.insert(image.asset.clone());
        }
    }
    Ok(Accepted {
        document: next,
        patch: patch.clone(),
        assets: assets.into_iter().collect(),
    })
}
