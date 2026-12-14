//! Headless region leases (docs/next/script-workspaces.md section 3.2).
//!
//! A workspace that locks its slice of a drawing holds a claim from `claims.rs`, the model live windows
//! already use. The claims of one drawing are rebuilt on each call from its lease files, so a restart keeps
//! every lease without any in-memory state to restore. Nothing waits in a queue: an overlapping claim is
//! refused at once, naming the workspace that holds it.
//!
//! Three checks use these rules:
//! - `begin` refuses an area that overlaps a locked lease (`refuse_overlap`);
//! - a drawing change that is about to be saved outside a workspace is refused when it touches a leased area,
//!   or a shared definition while any area is leased (`direct_refusal`);
//! - a workspace's commit and each of its saves refuse when the drawing changed what the workspace changed,
//!   or something inside its area, since the workspace began (`conflict`).
use crate::canvas_api::geometry::element_bounds;
use crate::canvas_api::live::ClaimInfo;
use crate::canvas_api::{Draft, Mode, Profile};
use crate::claims::{self, Area, Claims, Holder, Rect};
use crate::scene::{Document, Element, Patch};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How far an element may stick out of a lease before it counts as touching it: strokes have width.
const SLACK: f32 = 2.0;

/// The part of a drawing a workspace covers, as it was stored when the workspace began.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum StoredArea {
    /// The whole drawing: every other lock is refused, and shared definitions may change.
    Whole,
    /// A rectangle `[left, top, right, bottom]`.
    Region { rect: Rect },
    /// A scene element's rectangle, frozen when the workspace began.
    Scene { id: String, rect: Rect },
    /// A selection and the padded box around it (`claims::padded_selection`).
    Elements { ids: Vec<String>, rect: Rect },
}

impl StoredArea {
    /// The claims-model area this stored one stands for.
    pub(super) fn area(&self) -> Area {
        match self {
            StoredArea::Whole => Area::Whole,
            StoredArea::Region { rect } => Area::Region(*rect),
            StoredArea::Scene { id, rect } => Area::Scene {
                id: id.clone(),
                rect: *rect,
            },
            StoredArea::Elements { ids, rect } => Area::Elements {
                ids: ids.clone(),
                rect: *rect,
            },
        }
    }

    /// The rectangle `[left, top, right, bottom]`; None for the whole drawing.
    pub(super) fn rect(&self) -> Option<Rect> {
        self.area().rect()
    }

    /// A short words-only description for answers and refusals.
    pub(super) fn describe(&self) -> String {
        match self {
            StoredArea::Whole => "the whole drawing".into(),
            StoredArea::Region { rect } => {
                let [l, t, r, b] = *rect;
                format!("region {:.0},{:.0} {:.0}x{:.0}", l, t, r - l, b - t)
            }
            StoredArea::Scene { id, .. } => format!("scene {id}"),
            StoredArea::Elements { ids, .. } => format!("{} selected elements", ids.len()),
        }
    }
}

/// One workspace's lease, as it is stored beside its record. Small: the record holds the heavy parts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Lease {
    pub(super) workspace: String,
    pub(super) base_revision: u64,
    pub(super) area: StoredArea,
    /// Whether the workspace holds its area as a claim (`lock: true`). An unlocked workspace still
    /// expires, and its commit still checks for conflicts; it just does not keep others out.
    pub(super) locks: bool,
    pub(super) ttl_minutes: u64,
    pub(super) created_at: u64,
    /// Unix seconds. Every call on the workspace moves it forward by the TTL.
    pub(super) expires_at: u64,
    /// A background script is running in the workspace.
    #[serde(default)]
    pub(super) running: bool,
    /// The paused run this workspace belongs to, when it is one the run made for itself (an implicit workspace,
    /// docs/next/script-workspaces.md section 7). Such a workspace is not listed for the person to commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) run: Option<String>,
    /// The person released this lease in an open window (window_leases.rs). A released lease holds nothing: its
    /// area is free for others, and the workspace's next call and its commit are refused.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) released: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Lease {
    /// Whether this lease keeps others out of its area now: it locks, and the person has not released it. Expiry is
    /// checked by the sweep, which removes the record, so a lease still on disk may be past its time.
    pub(super) fn holds(&self) -> bool {
        self.locks && !self.released
    }

    /// The holder's name in refusals and get_state: the workspace, then what it covers.
    pub(super) fn label(&self) -> String {
        format!("workspace {} ({})", self.workspace, self.area.describe())
    }

    /// The lease as get_state's other claims show it.
    pub(super) fn claim_info(&self) -> ClaimInfo {
        ClaimInfo {
            holder: "workspace".into(),
            label: format!("{} ({})", self.workspace, self.area.describe()),
            rect: self.area.rect(),
        }
    }
}

fn holder(workspace: &str) -> Holder {
    Holder::Headless {
        job: workspace.to_owned(),
    }
}

/// `[left, top, right, bottom]` of an element's bounds in `document`.
fn bounds_of(document: &Document, element: &Element) -> Rect {
    let [x, y, w, h] = element_bounds(document, element);
    [x, y, x + w, y + h]
}

/// Whether two `[left, top, right, bottom]` rectangles touch, within the slack.
fn touches(a: Rect, b: Rect) -> bool {
    a[0] <= b[2] + SLACK && b[0] <= a[2] + SLACK && a[1] <= b[3] + SLACK && b[1] <= a[3] + SLACK
}

/// The changes that turn `before` into `after`, as a patch (elements and shared definitions). None when
/// nothing differs. The patch's base revision is 0: callers set the revision they mean.
pub(super) fn changes_between(before: &Document, after: &Document) -> Option<Patch> {
    let mut probe = Draft::new(before.clone(), 0, Profile::Headless, Mode::Draw);
    probe.document = Arc::new(after.clone());
    probe.patch("workspace")
}

/// Whether a patch touches a shared definition: a master, a token or a named style.
pub(super) fn touches_library(patch: &Patch) -> bool {
    patch.components.is_some() || patch.tokens.is_some() || patch.named_styles.is_some()
}

/// The claims of the locked leases, requested against `doc`. A lease that cannot be requested (two
/// overlapping locks, which `begin` never allows) is left out of the list.
fn claims_of(doc: &Document, leases: &[&Lease]) -> Claims {
    let mut claims = Claims::default();
    for lease in leases.iter().filter(|lease| lease.holds()) {
        let _ = claims.request(
            doc,
            holder(&lease.workspace),
            lease.area.area(),
            &lease.label(),
            false,
        );
    }
    claims
}

/// Refuses a new locked area that overlaps a locked lease, naming each holder. `leases` are the
/// drawing's current leases; the new one is `workspace` over `area`.
pub(super) fn refuse_overlap(
    doc: &Document,
    leases: &[Lease],
    workspace: &str,
    area: &StoredArea,
    label: &str,
) -> Result<(), String> {
    let existing: Vec<&Lease> = leases.iter().collect();
    let mut claims = claims_of(doc, &existing);
    match claims.request(doc, holder(workspace), area.area(), label, false) {
        Ok(_) => Ok(()),
        Err(busy) => {
            let names: Vec<String> = busy
                .blocking
                .iter()
                .filter_map(|id| claims.get(*id))
                .map(|claim| claim.label.clone())
                .collect();
            Err(format!(
                "This area overlaps {}, which holds it. A workspace takes an area no other locked workspace holds: wait for that one to commit or discard, or begin on another area (lock: false shares the area, and its commit checks for conflicts).",
                names.join("; ")
            ))
        }
    }
}

/// Why a drawing change that is about to be saved outside any workspace may not be saved: it changes a
/// leased area, or a shared definition while any area is leased. `before` is the drawing the change
/// started from; `after` is what the change would save. None when it may be saved.
pub(super) fn direct_refusal(
    before: &Document,
    after: &Document,
    leases: &[Lease],
) -> Option<String> {
    let locked: Vec<&Lease> = leases.iter().filter(|lease| lease.holds()).collect();
    if locked.is_empty() {
        return None;
    }
    let patch = changes_between(before, after)?;
    let refuse = |lease: &Lease| {
        format!(
            "The change would touch {}, which {} holds. Nothing was saved. Commit or discard that workspace first, or change the drawing outside its area.",
            lease.area.describe(),
            lease.label()
        )
    };
    if touches_library(&patch) {
        return Some(format!(
            "The change would alter the drawing's shared masters, tokens or named styles, which need the whole drawing; {} holds part of it. Nothing was saved. Commit or discard that workspace first.",
            locked[0].label()
        ));
    }
    let changed: HashSet<&str> = patch
        .delete_ids
        .iter()
        .map(String::as_str)
        .chain(patch.upsert_elements.iter().map(|e| e.id.as_str()))
        .collect();
    for lease in locked.iter().copied() {
        let Some(rect) = lease.area.rect() else {
            return Some(refuse(lease));
        };
        let owned = claims::owned_ids(before, &lease.area.area());
        if changed.iter().any(|id| owned.contains(*id)) {
            return Some(refuse(lease));
        }
        let inside_after = patch
            .upsert_elements
            .iter()
            .any(|e| touches(bounds_of(after, e), rect));
        let inside_before = patch.delete_ids.iter().any(|id| {
            before
                .elements
                .iter()
                .find(|e| &e.id == id)
                .is_some_and(|e| touches(bounds_of(before, e), rect))
        });
        if inside_after || inside_before {
            return Some(refuse(lease));
        }
    }
    None
}

/// What the drawing changed since a workspace began, and that the workspace also changed, or that lies
/// in its area: the message to refuse with, or None when the workspace may go on. `base` is the drawing
/// as the workspace began; `current` is the drawing now; `own` is the workspace's own changes.
pub(super) fn conflict(
    base: &Document,
    current: &Document,
    own: Option<&Patch>,
    rect: Option<Rect>,
) -> Option<String> {
    let touched: HashSet<&str> = own
        .map(|patch| {
            patch
                .delete_ids
                .iter()
                .map(String::as_str)
                .chain(patch.upsert_elements.iter().map(|e| e.id.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let base_by_id: HashMap<&str, &Element> =
        base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let current_by_id: HashMap<&str, &Element> = current
        .elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let mut ids: Vec<&str> = base_by_id
        .keys()
        .chain(current_by_id.keys())
        .copied()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let before = base_by_id.get(id).copied();
        let now = current_by_id.get(id).copied();
        if before == now {
            continue;
        }
        if touched.contains(id) {
            return Some(format!(
                "{id} changed in the drawing since this workspace began, and the workspace changed it too. Discard the workspace and begin again on it."
            ));
        }
        if let Some(rect) = rect {
            let inside = before.is_some_and(|e| touches(bounds_of(base, e), rect))
                || now.is_some_and(|e| touches(bounds_of(current, e), rect));
            if inside {
                return Some(format!(
                    "{id} changed inside this workspace's area while it was open. Discard the workspace and begin again."
                ));
            }
        }
    }
    let library_now = changes_between(base, current).is_some_and(|p| touches_library(&p));
    if library_now && own.is_some_and(touches_library) {
        return Some(
            "The drawing's shared masters, tokens or named styles changed since this workspace began, and the workspace changed them too. Discard the workspace and begin again.".into(),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 100.0, 100.0);
        e
    }

    fn doc() -> Document {
        let mut d = Document::default();
        d.elements.push(boxed("a", 0.0, 0.0));
        d.elements.push(boxed("b", 400.0, 0.0));
        d
    }

    fn lease(id: &str, area: StoredArea, locks: bool) -> Lease {
        Lease {
            workspace: id.into(),
            base_revision: 1,
            area,
            locks,
            ttl_minutes: 30,
            created_at: 0,
            expires_at: 1_800,
            running: false,
            run: None,
            released: false,
        }
    }

    #[test]
    fn overlapping_locked_areas_are_refused_naming_the_holder() {
        let d = doc();
        let held = [lease(
            "w-held",
            StoredArea::Region {
                rect: [0.0, 0.0, 300.0, 300.0],
            },
            true,
        )];
        let clash = refuse_overlap(
            &d,
            &held,
            "w-new",
            &StoredArea::Region {
                rect: [100.0, 100.0, 200.0, 200.0],
            },
            "workspace w-new",
        )
        .unwrap_err();
        assert!(clash.contains("w-held"), "{clash}");
        refuse_overlap(
            &d,
            &held,
            "w-far",
            &StoredArea::Region {
                rect: [600.0, 0.0, 800.0, 200.0],
            },
            "workspace w-far",
        )
        .unwrap();
    }

    #[test]
    fn a_lease_the_person_released_holds_nothing() {
        let d = doc();
        let mut released = lease(
            "w-released",
            StoredArea::Region {
                rect: [0.0, 0.0, 300.0, 300.0],
            },
            true,
        );
        released.released = true;
        assert!(!released.holds());
        let held = [released];
        // Its area is free for another locked workspace, and a direct change there is not refused.
        refuse_overlap(
            &d,
            &held,
            "w-new",
            &StoredArea::Region {
                rect: [100.0, 100.0, 200.0, 200.0],
            },
            "x",
        )
        .unwrap();
        let mut inside = d.clone();
        inside.elements.push(boxed("new", 50.0, 50.0));
        assert!(direct_refusal(&d, &inside, &held).is_none());
    }

    #[test]
    fn an_unlocked_lease_keeps_nobody_out() {
        let d = doc();
        let shared = [lease(
            "w-shared",
            StoredArea::Region {
                rect: [0.0, 0.0, 300.0, 300.0],
            },
            false,
        )];
        refuse_overlap(
            &d,
            &shared,
            "w-new",
            &StoredArea::Region {
                rect: [0.0, 0.0, 300.0, 300.0],
            },
            "x",
        )
        .unwrap();
    }

    #[test]
    fn a_direct_change_into_a_leased_area_is_refused_and_one_outside_is_not() {
        let before = doc();
        let held = [lease(
            "w-held",
            StoredArea::Region {
                rect: [0.0, 0.0, 300.0, 300.0],
            },
            true,
        )];
        let mut inside = before.clone();
        inside.elements.push(boxed("new", 50.0, 50.0));
        let refusal = direct_refusal(&before, &inside, &held).unwrap();
        assert!(refusal.contains("w-held"), "{refusal}");
        let mut outside = before.clone();
        outside.elements.push(boxed("far", 700.0, 0.0));
        assert!(direct_refusal(&before, &outside, &held).is_none());
        // A change to an element the lease owns is refused, even when it stays where it was drawn.
        let mut moved = before.clone();
        moved.elements[0].x = 10.0;
        assert!(direct_refusal(&before, &moved, &held).is_some());
    }

    #[test]
    fn conflicts_are_touched_elements_and_changes_inside_the_area() {
        let base = doc();
        let mut current = base.clone();
        current.elements[1].x = 420.0; // b moved outside a region around a
        let own = {
            let mut own_doc = base.clone();
            own_doc.elements[0].x = 5.0;
            changes_between(&base, &own_doc)
        };
        // a was changed by the workspace and nobody else: no conflict.
        assert!(
            conflict(
                &base,
                &current,
                own.as_ref(),
                Some([0.0, 0.0, 300.0, 300.0])
            )
            .is_none()
        );
        // a changed outside too: refused.
        let mut clash = base.clone();
        clash.elements[0].y = 30.0;
        let message = conflict(&base, &clash, own.as_ref(), None).unwrap();
        assert!(message.starts_with("a changed"), "{message}");
        // b (not touched by the workspace) changed inside its area: refused.
        let message = conflict(&base, &current, None, Some([380.0, -10.0, 600.0, 200.0])).unwrap();
        assert!(message.starts_with("b changed inside"), "{message}");
    }
}
