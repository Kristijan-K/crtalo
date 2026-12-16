//! Claims: leases on parts of a drawing, held by whoever is writing there. A run, a chat or a
//! headless job takes a claim before it draws. Two claims whose footprints overlap cannot both
//! run: the later one waits in the queue, or is refused. Pure geometry and ids: no Rune types.
//! The rules are in docs/design §2; the commit that keeps them honest is Scope::commit_rebased.
use crate::canvas_api::geometry::element_bounds;
use crate::canvas_api::tidy::ids_in;
use crate::scene::{Document, Element};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// `[left, top, right, bottom]` in world units, as `Scope::region`.
pub type Rect = [f32; 4];

/// How far a footprint may stick out before two claims count as touching: strokes have width.
const SLACK: f32 = 2.0;
/// The least padding a selection's box gets on each side, in world units. The AI works inside the
/// padded box, so it has room to insert new things next to the selection.
const MIN_PAD: f32 = 120.0;

/// The part of the drawing a claim covers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Area {
    /// The whole drawing, including its meta, paper and scene order.
    Whole,
    /// A scene element's rectangle, frozen when the claim was taken.
    Scene { id: String, rect: Rect },
    /// A marked region.
    Region(Rect),
    /// A selection: the selected elements, and the padded box around them.
    Elements { ids: Vec<String>, rect: Rect },
}

impl Area {
    /// Whether this area is the whole drawing — the only claim a
    /// library-changing commit may rest on. A whole drawing has no rectangle,
    /// but the converse needs the area itself: an absent claim is not a
    /// whole-drawing claim.
    pub fn is_whole(&self) -> bool {
        matches!(self, Area::Whole)
    }

    /// The rectangle a claim's footprint occupies, or None for the whole drawing.
    pub fn rect(&self) -> Option<Rect> {
        match self {
            Area::Whole => None,
            Area::Scene { rect, .. } | Area::Elements { rect, .. } => Some(*rect),
            Area::Region(rect) => Some(*rect),
        }
    }
}

/// Who holds a claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    Run {
        session: String,
    },
    Chat {
        draft: String,
        client: String,
    },
    Headless {
        job: String,
    },
    /// A long-running AI session started by a collaborator in a Live Share room. `merge` marks a
    /// merge review's claim instead: the same area, another message and caption.
    RemoteAi {
        peer_id: String,
        peer_name: String,
        job_id: String,
        color_index: usize,
        merge: bool,
    },
    /// This window's own merge review: it holds the area until the review is applied or cancelled.
    Merge {
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClaimState {
    /// Waiting for the claims it overlaps to finish.
    Queued,
    Running,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Claim {
    pub id: u64,
    pub holder: Holder,
    pub area: Area,
    /// Owned elements: those inside the area, the listed ones, and connectors bound to them.
    pub ids: HashSet<String>,
    pub state: ClaimState,
    pub label: String,
}

/// A claim that cannot be taken yet, with the claims standing in its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Busy {
    pub blocking: Vec<u64>,
}

/// The claims on one drawing, in the order they were requested.
#[derive(Debug, Default)]
pub struct Claims {
    claims: Vec<Claim>,
    last: u64,
}

impl Claims {
    /// Takes a claim on `area` of `doc`. A claim that overlaps a running or queued claim is
    /// refused with the claims it overlaps, unless `queue` is set: then it waits in line.
    pub fn request(
        &mut self,
        doc: &Document,
        holder: Holder,
        area: Area,
        label: &str,
        queue: bool,
    ) -> Result<u64, Busy> {
        let id = self.last + 1;
        let mut candidate = Claim {
            id,
            holder,
            ids: owned_ids(doc, &area),
            area,
            state: ClaimState::Running,
            label: label.to_owned(),
        };
        let blocking: Vec<u64> = self
            .claims
            .iter()
            .filter(|other| conflicts(other, &candidate))
            .map(|other| other.id)
            .collect();
        if !blocking.is_empty() {
            if !queue {
                return Err(Busy { blocking });
            }
            candidate.state = ClaimState::Queued;
        }
        self.claims.push(candidate);
        self.last = id;
        Ok(id)
    }

    /// Gives up a claim. Queued claims that no longer overlap a running one start, in the order
    /// they were requested; their ids are returned.
    pub fn release(&mut self, id: u64) -> Vec<u64> {
        self.release_matching(|c| c.id == id)
    }

    /// Gives up every claim matching `pred` and promotes queued claims that no longer overlap
    /// any running claim, in request order.
    pub fn release_matching(&mut self, pred: impl Fn(&Claim) -> bool) -> Vec<u64> {
        let before = self.claims.len();
        self.claims.retain(|c| !pred(c));
        if self.claims.len() == before {
            return Vec::new();
        }
        let mut promoted = Vec::new();
        for index in 0..self.claims.len() {
            if self.claims[index].state != ClaimState::Queued {
                continue;
            }
            let waiting = &self.claims[index];
            let clashes = self
                .claims
                .iter()
                .any(|other| other.state == ClaimState::Running && conflicts(other, waiting));
            if !clashes {
                self.claims[index].state = ClaimState::Running;
                promoted.push(self.claims[index].id);
            }
        }
        promoted
    }

    /// The claim whose area contains the point, if any. A whole-drawing claim contains everything.
    pub fn blocking_point(&self, p: [f32; 2]) -> Option<&Claim> {
        self.claims.iter().find(|c| match c.area.rect() {
            Some([left, top, right, bottom]) => {
                p[0] >= left && p[0] <= right && p[1] >= top && p[1] <= bottom
            }
            None => true,
        })
    }

    /// The claim that owns any of the element ids. A whole-drawing claim owns everything.
    pub fn blocking_ids(&self, ids: &[String]) -> Option<&Claim> {
        if ids.is_empty() {
            return None;
        }
        self.claims
            .iter()
            .find(|c| c.area.is_whole() || ids.iter().any(|id| c.ids.contains(id)))
    }

    /// The claim whose footprint overlaps `rect` (within the slack), if any. A whole-drawing claim
    /// overlaps everything.
    pub fn blocking_rect(&self, rect: Rect) -> Option<&Claim> {
        self.claims.iter().find(|c| match c.area.rect() {
            Some(theirs) => touches(theirs, rect),
            None => true,
        })
    }

    /// Records who holds a claim once the request it stands for has a session.
    pub fn attach(&mut self, id: u64, holder: Holder) {
        if let Some(claim) = self.claims.iter_mut().find(|c| c.id == id) {
            claim.holder = holder;
        }
    }

    pub fn get(&self, id: u64) -> Option<&Claim> {
        self.claims.iter().find(|c| c.id == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Claim> {
        self.claims.iter()
    }

    pub fn running_count(&self) -> usize {
        self.claims
            .iter()
            .filter(|c| c.state == ClaimState::Running)
            .count()
    }

    pub fn by_holder(&self, holder: &Holder) -> Vec<&Claim> {
        self.claims.iter().filter(|c| c.holder == *holder).collect()
    }
}

/// Whether two claims may not run at once: the whole drawing clashes with everything; otherwise
/// their footprints overlap or they own an element in common.
fn conflicts(a: &Claim, b: &Claim) -> bool {
    match (a.area.rect(), b.area.rect()) {
        (Some(x), Some(y)) => touches(x, y) || !a.ids.is_disjoint(&b.ids),
        _ => true,
    }
}

pub(crate) fn touches(a: Rect, b: Rect) -> bool {
    a[0] <= b[2] + SLACK && b[0] <= a[2] + SLACK && a[1] <= b[3] + SLACK && b[1] <= a[3] + SLACK
}

/// The area a selection claims: its elements, and their bounds padded on every side by a quarter
/// of the larger side, and at least 120 world units. None when none of the ids exists.
pub fn padded_selection(doc: &Document, ids: &[String]) -> Option<Area> {
    let selected: Vec<&Element> = doc
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .collect();
    let bounds = selected
        .iter()
        .map(|e| element_bounds(doc, e))
        .map(|[x, y, w, h]| [x, y, x + w, y + h])
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })?;
    let (w, h) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
    let pad = (0.25 * w.max(h)).max(MIN_PAD);
    Some(Area::Elements {
        ids: selected.iter().map(|e| e.id.clone()).collect(),
        rect: [
            bounds[0] - pad,
            bounds[1] - pad,
            bounds[2] + pad,
            bounds[3] + pad,
        ],
    })
}

/// The elements an area owns: those inside it (as Tidy and region scoping count them), the
/// elements an area names, the scene element of a scene area, and every connector bound to one of
/// those. A connector outside the area still moves with its shape, so it is owned too.
pub fn owned_ids(doc: &Document, area: &Area) -> HashSet<String> {
    if matches!(area, Area::Whole) {
        return doc.elements.iter().map(|e| e.id.clone()).collect();
    }
    let mut ids: HashSet<String> = HashSet::new();
    match area {
        Area::Whole => {}
        Area::Region(rect) => ids.extend(ids_in(doc, *rect)),
        Area::Scene { id, rect } => {
            ids.insert(id.clone());
            ids.extend(ids_in(doc, *rect));
        }
        Area::Elements { ids: listed, rect } => {
            ids.extend(listed.iter().cloned());
            ids.extend(ids_in(doc, *rect));
        }
    }
    let attached: Vec<String> = doc
        .elements
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "arrow" | "line") && bound_to(e, &ids))
        .map(|e| e.id.clone())
        .collect();
    ids.extend(attached);
    ids
}

/// Whether a connector is bound at either end to one of the ids.
fn bound_to(connector: &Element, ids: &HashSet<String>) -> bool {
    connector.bindings.as_ref().is_some_and(|b| {
        [&b.start_id, &b.end_id]
            .into_iter()
            .flatten()
            .any(|id| ids.contains(id))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Element};

    /// A rectangle with the given id, at x, y, sized 100 by 100.
    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 100.0;
        e.h = 100.0;
        e
    }

    /// Box a at the origin, box b far to the right, and an arrow from a to b.
    fn pair() -> Document {
        let mut doc = Document::default();
        doc.elements.push(boxed("a", 0.0, 0.0));
        doc.elements.push(boxed("b", 400.0, 0.0));
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "ab".into();
        arrow.points = vec![[100.0, 50.0], [400.0, 50.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        doc
    }

    fn region(l: f32, t: f32, r: f32, b: f32) -> Area {
        Area::Region([l, t, r, b])
    }

    fn run(session: &str) -> Holder {
        Holder::Run {
            session: session.into(),
        }
    }

    #[test]
    fn disjoint_regions_coexist() {
        // Without the arrow: a connector bound to both boxes would make them share an element.
        let mut doc = pair();
        doc.elements.pop();
        let mut claims = Claims::default();
        let left = claims
            .request(
                &doc,
                run("one"),
                region(-10.0, -10.0, 150.0, 150.0),
                "left",
                false,
            )
            .unwrap();
        let right = claims
            .request(
                &doc,
                run("two"),
                region(380.0, -10.0, 520.0, 150.0),
                "right",
                false,
            )
            .unwrap();
        assert_ne!(left, right);
        assert_eq!(claims.running_count(), 2);
    }

    #[test]
    fn overlapping_regions_conflict_and_report_the_blocking_claim() {
        let doc = pair();
        let mut claims = Claims::default();
        let first = claims
            .request(
                &doc,
                run("one"),
                region(-10.0, -10.0, 150.0, 150.0),
                "first",
                false,
            )
            .unwrap();
        let busy = claims
            .request(
                &doc,
                run("two"),
                region(120.0, 0.0, 200.0, 100.0),
                "second",
                false,
            )
            .unwrap_err();
        assert_eq!(busy.blocking, vec![first]);
        assert_eq!(claims.running_count(), 1, "the refused claim is not taken");
    }

    #[test]
    fn regions_that_only_just_touch_conflict_within_the_slack() {
        let doc = pair();
        let mut claims = Claims::default();
        claims
            .request(&doc, run("one"), region(0.0, 0.0, 100.0, 100.0), "x", false)
            .unwrap();
        // Two units apart is still touching: strokes have width.
        assert!(
            claims
                .request(
                    &doc,
                    run("two"),
                    region(102.0, 0.0, 200.0, 100.0),
                    "y",
                    false
                )
                .is_err()
        );
        assert!(
            claims
                .request(
                    &doc,
                    run("three"),
                    region(103.0, 0.0, 200.0, 100.0),
                    "z",
                    false
                )
                .is_ok()
        );
    }

    #[test]
    fn the_whole_drawing_blocks_everything_and_is_blocked_by_anything() {
        let doc = pair();
        let mut claims = Claims::default();
        claims
            .request(&doc, run("all"), Area::Whole, "all", false)
            .unwrap();
        assert!(
            claims
                .request(
                    &doc,
                    run("corner"),
                    region(0.0, 0.0, 10.0, 10.0),
                    "c",
                    false
                )
                .is_err()
        );
        assert!(
            claims
                .request(&doc, run("again"), Area::Whole, "w", false)
                .is_err()
        );

        let mut claims = Claims::default();
        let corner = claims
            .request(
                &doc,
                run("corner"),
                region(0.0, 0.0, 10.0, 10.0),
                "c",
                false,
            )
            .unwrap();
        let busy = claims
            .request(&doc, run("all"), Area::Whole, "all", false)
            .unwrap_err();
        assert_eq!(busy.blocking, vec![corner]);
    }

    #[test]
    fn a_shared_connector_makes_two_separate_regions_conflict() {
        let doc = pair();
        let mut claims = Claims::default();
        // Region one holds a only, region two holds b only: their rectangles do not touch, but
        // the arrow between them is bound to both, so both would change it.
        let left = claims
            .request(
                &doc,
                run("one"),
                region(-10.0, -10.0, 150.0, 150.0),
                "a",
                false,
            )
            .unwrap();
        assert!(claims.get(left).unwrap().ids.contains("ab"));
        let busy = claims
            .request(
                &doc,
                run("two"),
                region(380.0, -10.0, 520.0, 150.0),
                "b",
                false,
            )
            .unwrap_err();
        assert_eq!(busy.blocking, vec![left]);
    }

    #[test]
    fn a_region_owns_the_elements_inside_it_and_their_connectors() {
        let doc = pair();
        let mut claims = Claims::default();
        let id = claims
            .request(
                &doc,
                run("one"),
                region(-10.0, -10.0, 150.0, 150.0),
                "a",
                false,
            )
            .unwrap();
        let ids = &claims.get(id).unwrap().ids;
        assert!(ids.contains("a") && ids.contains("ab"));
        assert!(!ids.contains("b"));
    }

    #[test]
    fn a_selection_owns_its_listed_elements_even_outside_its_box() {
        let doc = pair();
        let area = Area::Elements {
            ids: vec!["b".into()],
            rect: [390.0, -10.0, 510.0, 110.0],
        };
        let ids = owned_ids(&doc, &area);
        assert!(ids.contains("b"));
        assert!(ids.contains("ab"), "the arrow bound to b comes with it");
        assert!(!ids.contains("a"));
    }

    #[test]
    fn a_scene_area_owns_its_scene_element() {
        let mut doc = pair();
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "scene-1".into();
        doc.elements.push(scene);
        let area = Area::Scene {
            id: "scene-1".into(),
            rect: [-10.0, -10.0, 150.0, 150.0],
        };
        let ids = owned_ids(&doc, &area);
        assert!(ids.contains("scene-1") && ids.contains("a"));
    }

    #[test]
    fn releasing_starts_queued_claims_that_no_longer_clash() {
        let doc = pair();
        let mut claims = Claims::default();
        let first = claims
            .request(
                &doc,
                run("one"),
                region(-10.0, -10.0, 150.0, 150.0),
                "1",
                false,
            )
            .unwrap();
        let queued = claims
            .request(
                &doc,
                run("two"),
                region(120.0, 0.0, 200.0, 100.0),
                "2",
                true,
            )
            .unwrap();
        assert_eq!(claims.get(queued).unwrap().state, ClaimState::Queued);
        // A third one behind the second waits for it, not only for the first.
        let behind = claims
            .request(
                &doc,
                run("three"),
                region(190.0, 0.0, 260.0, 100.0),
                "3",
                true,
            )
            .unwrap();
        assert_eq!(claims.running_count(), 1);

        assert_eq!(claims.release(first), vec![queued]);
        assert_eq!(claims.get(queued).unwrap().state, ClaimState::Running);
        assert_eq!(claims.get(behind).unwrap().state, ClaimState::Queued);
        assert_eq!(claims.release(queued), vec![behind]);
        assert!(
            claims.release(queued).is_empty(),
            "a released claim is gone"
        );
    }

    #[test]
    fn a_queued_claim_clashes_with_a_queued_claim_it_overlaps() {
        let doc = pair();
        let mut claims = Claims::default();
        let running = claims
            .request(&doc, run("run"), Area::Whole, "w", false)
            .unwrap();
        let first = claims
            .request(&doc, run("a"), region(0.0, 0.0, 50.0, 50.0), "a", true)
            .unwrap();
        let second = claims
            .request(&doc, run("b"), region(0.0, 0.0, 50.0, 50.0), "b", true)
            .unwrap();
        assert_eq!(claims.get(second).unwrap().state, ClaimState::Queued);
        assert_eq!(claims.release(running), vec![first], "in request order");
        assert_eq!(claims.get(second).unwrap().state, ClaimState::Queued);
    }

    #[test]
    fn blocking_point_and_blocking_ids_find_the_owner() {
        let doc = pair();
        let mut claims = Claims::default();
        let id = claims
            .request(
                &doc,
                run("one"),
                region(-10.0, -10.0, 150.0, 150.0),
                "a",
                false,
            )
            .unwrap();
        assert_eq!(claims.blocking_point([50.0, 50.0]).map(|c| c.id), Some(id));
        assert!(claims.blocking_point([300.0, 50.0]).is_none());
        assert_eq!(claims.blocking_ids(&["a".into()]).map(|c| c.id), Some(id));
        assert!(claims.blocking_ids(&["b".into()]).is_none());
        assert!(claims.blocking_ids(&[]).is_none());

        let mut whole = Claims::default();
        let all = whole
            .request(&doc, run("all"), Area::Whole, "w", false)
            .unwrap();
        assert_eq!(
            whole.blocking_point([9000.0, 9000.0]).map(|c| c.id),
            Some(all)
        );
        assert_eq!(whole.blocking_ids(&["b".into()]).map(|c| c.id), Some(all));
    }

    #[test]
    fn holders_are_listed_by_holder() {
        // Without the arrow: a connector bound to both boxes would make the two claims clash.
        let mut doc = pair();
        doc.elements.pop();
        let mut claims = Claims::default();
        let chat = Holder::Chat {
            draft: "d1".into(),
            client: "c".into(),
        };
        claims
            .request(
                &doc,
                chat.clone(),
                region(-10.0, -10.0, 150.0, 150.0),
                "chat",
                false,
            )
            .unwrap();
        claims
            .request(
                &doc,
                run("one"),
                region(380.0, -10.0, 520.0, 150.0),
                "run",
                false,
            )
            .unwrap();
        assert_eq!(claims.by_holder(&chat).len(), 1);
        assert_eq!(claims.iter().count(), 2);
    }

    #[test]
    fn only_the_whole_area_is_whole() {
        // The distinction a library-changing commit rests on: a whole claim
        // is an area of its own, not the absence of a rectangle on some
        // other claim.
        assert!(Area::Whole.is_whole());
        assert!(!region(0.0, 0.0, 10.0, 10.0).is_whole());
        assert!(
            !Area::Scene {
                id: "s".into(),
                rect: [0.0, 0.0, 10.0, 10.0],
            }
            .is_whole()
        );
        assert!(
            !Area::Elements {
                ids: vec!["a".into()],
                rect: [0.0, 0.0, 10.0, 10.0],
            }
            .is_whole()
        );
        // And only the whole area has no rectangle.
        assert_eq!(Area::Whole.rect(), None);
    }

    #[test]
    fn a_selection_is_padded_by_a_quarter_of_its_larger_side_and_never_less_than_120() {
        let doc = pair();
        let Some(Area::Elements { ids, rect }) = padded_selection(&doc, &["b".into()]) else {
            panic!("a selection with an element has an area");
        };
        // b is 100 square: 0.25 * 100 is under 120, so every side gets 120.
        assert_eq!(ids, ["b"]);
        assert_eq!(rect, [280.0, -120.0, 620.0, 220.0]);

        let mut big = Document::default();
        big.elements.push(boxed("wide", 0.0, 0.0));
        big.elements[0].w = 2000.0;
        let Some(Area::Elements { rect, .. }) = padded_selection(&big, &["wide".into()]) else {
            panic!("a selection with an element has an area");
        };
        // 0.25 * 2000 = 500 on each side.
        assert_eq!(rect, [-500.0, -500.0, 2500.0, 600.0]);

        assert!(padded_selection(&doc, &["missing".into()]).is_none());
    }
}
