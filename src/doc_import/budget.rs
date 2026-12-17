//! Shared resource accounting (§4.2). Every limit is charged before the work that would exceed it,
//! and a refusal names the limit that was reached. Nothing is silently sampled, truncated or
//! sent on to a later stage with partial data.

use super::types::Fault;
use std::sync::atomic::{AtomicU64, Ordering};

/// The ceilings. The defaults are the §4.2 initial values; tests lower them to exercise refusals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub snapshot_file: u64,
    pub snapshot_queued: u64,
    pub package_members: u64,
    pub package_inflated: u64,
    pub xml_part: u64,
    pub xml_depth: u64,
    pub unit_nodes: u64,
    pub probe_units: u64,
    pub selected_units: u64,
    pub objects: u64,
    pub populated_cells: u64,
    pub stage_per_job: u64,
}

const MIB: u64 = 1024 * 1024;

impl Default for Limits {
    fn default() -> Self {
        Limits {
            snapshot_file: 64 * MIB,
            snapshot_queued: 256 * MIB,
            package_members: 20_000,
            package_inflated: 256 * MIB,
            xml_part: 32 * MIB,
            xml_depth: 128,
            unit_nodes: 1_000_000,
            probe_units: 2_000,
            selected_units: 250,
            objects: 100_000,
            populated_cells: 1_000_000,
            stage_per_job: 512 * MIB,
        }
    }
}

/// One counted resource. `Queued` and `Stage` are held until their owner releases them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    /// Bytes of snapshots accepted and not yet discarded.
    Queued,
    /// Bytes in a job's private stage.
    Stage,
    /// Members of package archives, counted as they are opened.
    Members,
    /// Inflated bytes of package members, counted as they are produced.
    Inflated,
    /// Units a probe enumerated.
    Units,
    /// Units a job selected.
    Selected,
    /// Object candidates a unit produced.
    Objects,
    /// Populated cells a table or workbook produced.
    Cells,
}

const RESOURCES: usize = 8;

impl Resource {
    fn index(self) -> usize {
        match self {
            Resource::Queued => 0,
            Resource::Stage => 1,
            Resource::Members => 2,
            Resource::Inflated => 3,
            Resource::Units => 4,
            Resource::Selected => 5,
            Resource::Objects => 6,
            Resource::Cells => 7,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Resource::Queued => "queued snapshot bytes",
            Resource::Stage => "stage bytes for this job",
            Resource::Members => "package members",
            Resource::Inflated => "inflated package bytes",
            Resource::Units => "enumerated units",
            Resource::Selected => "selected units",
            Resource::Objects => "object candidates",
            Resource::Cells => "populated cells",
        }
    }

    fn limit(self, limits: &Limits) -> u64 {
        match self {
            Resource::Queued => limits.snapshot_queued,
            Resource::Stage => limits.stage_per_job,
            Resource::Members => limits.package_members,
            Resource::Inflated => limits.package_inflated,
            Resource::Units => limits.probe_units,
            Resource::Selected => limits.selected_units,
            Resource::Objects => limits.objects,
            Resource::Cells => limits.populated_cells,
        }
    }
}

/// Thread-safe counters against [`Limits`]. Cheap to share through an `Arc`.
#[derive(Debug)]
pub struct Budget {
    limits: Limits,
    used: [AtomicU64; RESOURCES],
}

impl Budget {
    pub fn new(limits: Limits) -> Budget {
        Budget {
            limits,
            used: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Adds `amount` to a resource, or refuses without changing it. The refusal names the limit.
    pub fn charge(&self, resource: Resource, amount: u64) -> Result<(), Fault> {
        let limit = resource.limit(&self.limits);
        let slot = &self.used[resource.index()];
        let mut current = slot.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_add(amount);
            if next > limit {
                return Err(Fault::Budget(format!(
                    "{} would exceed the limit of {limit}",
                    resource.name()
                )));
            }
            match slot.compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return Ok(()),
                Err(seen) => current = seen,
            }
        }
    }

    /// Returns `amount` to a resource. Saturates at zero, so a double release cannot go negative.
    pub fn release(&self, resource: Resource, amount: u64) {
        let slot = &self.used[resource.index()];
        let mut current = slot.load(Ordering::SeqCst);
        loop {
            let next = current.saturating_sub(amount);
            match slot.compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return,
                Err(seen) => current = seen,
            }
        }
    }

    pub fn used(&self, resource: Resource) -> u64 {
        self.used[resource.index()].load(Ordering::SeqCst)
    }

    /// How much of `resource` is still available under the current limits.
    pub fn remaining(&self, resource: Resource) -> u64 {
        resource
            .limit(&self.limits)
            .saturating_sub(self.used(resource))
    }
}

impl Default for Budget {
    fn default() -> Self {
        Budget::new(Limits::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_charge_changes_nothing_and_names_the_limit() {
        let budget = Budget::new(Limits {
            selected_units: 3,
            ..Limits::default()
        });
        budget.charge(Resource::Selected, 2).unwrap();
        let refusal = budget.charge(Resource::Selected, 2).unwrap_err();
        assert_eq!(budget.used(Resource::Selected), 2);
        let Fault::Budget(text) = refusal else {
            panic!("expected a budget refusal");
        };
        assert!(text.contains("limit of 3"), "{text}");
    }

    #[test]
    fn release_returns_capacity_and_never_underflows() {
        let budget = Budget::default();
        budget.charge(Resource::Queued, 100).unwrap();
        budget.release(Resource::Queued, 150);
        assert_eq!(budget.used(Resource::Queued), 0);
    }

    #[test]
    fn default_ceilings_match_the_design() {
        let limits = Limits::default();
        assert_eq!(limits.snapshot_file, 64 * MIB);
        assert_eq!(limits.snapshot_queued, 256 * MIB);
        assert_eq!(limits.package_members, 20_000);
        assert_eq!(limits.xml_depth, 128);
        assert_eq!(limits.selected_units, 250);
        assert_eq!(limits.populated_cells, 1_000_000);
    }
}
