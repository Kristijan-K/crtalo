//! The ticket store of the document import functions (docs/next/smart-import.md section 10).
//!
//! A ticket is a private, opaque capability for one admitted source: it names the destination
//! drawing, the source's fingerprint at admission, and the state of its probe, preparation or
//! plan. Tickets expire after 15 minutes idle; at most four are open per owner and sixteen per
//! service. Lookups for an unknown, expired, or other owner's ticket give the same answer, so a
//! handle never reveals that another one exists.
//!
//! Owner. A client's display label is not an identity (`agents::holder_label` derives it from
//! headers the caller sets). Until the service authenticates each client, a ticket belongs to the
//! service process: the caller that holds the service token. The owner is therefore a random
//! per-process capability, minted once. Finer per-client binding waits for that authentication.
//!
//! The store is kept per service root, in this process only: a restart drops every ticket, and
//! with it every plan. That is the expiry rule for restart in section 10.
use crate::canvas_api::doc_backend::{
    DocumentBackend, PrepareOptions, PreparedImport, Probed, Unavailable,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Idle time after which a ticket, and the plans it made, expire.
pub const IDLE: Duration = Duration::from_secs(15 * 60);
/// The most open tickets one owner may hold.
pub const MAX_PER_OWNER: usize = 4;
/// The most open tickets one service may hold (the global stage quota).
pub const MAX_TICKETS: usize = 16;
/// The answer for any ticket or plan this owner may not see, or that has expired.
pub const NO_TICKET: &str = "no_such_ticket: that import ticket does not exist or has expired. Start again with crtalo.documents.inspect.";

/// What the admitted file looked like: enough to notice that it changed since admission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub dev: u64,
    pub ino: u64,
}

impl Fingerprint {
    /// The fingerprint of a file's metadata (identity fields are zero off Unix).
    pub fn of(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        };
        #[cfg(not(unix))]
        let (dev, ino) = (0, 0);
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            dev,
            ino,
        }
    }
}

/// Where a ticket is.
#[derive(Clone)]
pub enum State {
    /// The probe is running on a worker.
    Probing,
    /// The probe answered: the units are known.
    Probed(Arc<Probed>),
    /// A prepare is running on a worker for this selection.
    Preparing {
        selection: Vec<u32>,
        options: PrepareOptions,
    },
    /// The prepare answered; the plan has this id.
    Ready(String),
    /// The probe or prepare failed; the reason is safe to show.
    Failed(String),
}

impl State {
    /// The state's name, as the functions report it.
    pub fn name(&self) -> &'static str {
        match self {
            State::Probing => "probing",
            State::Probed(_) => "probed",
            State::Preparing { .. } => "preparing",
            State::Ready(_) => "ready",
            State::Failed(_) => "failed",
        }
    }
}

/// One admitted source and what has been made of it.
pub struct Ticket {
    pub owner: String,
    /// The destination drawing the ticket was opened for.
    pub drawing: String,
    /// The admitted absolute path.
    pub source: PathBuf,
    /// The file's name, for review (no folders).
    pub name: String,
    /// The file as it was at admission.
    pub print: Fingerprint,
    pub state: State,
    /// When the ticket was last used; the idle clock starts here.
    pub used: SystemTime,
}

/// A frozen conversion, ready for a drawing run to import. `data` is immutable and shared by the
/// runs that hold it, so a discarded ticket never changes an import already in progress.
pub struct Plan {
    pub id: String,
    pub ticket: String,
    pub owner: String,
    pub drawing: String,
    pub data: Arc<PreparedImport>,
}

/// The tickets and plans of one service root.
pub struct Store {
    backend: Arc<dyn DocumentBackend>,
    tickets: HashMap<String, Ticket>,
    plans: HashMap<String, Plan>,
}

impl Store {
    pub fn new(backend: Arc<dyn DocumentBackend>) -> Self {
        Self {
            backend,
            tickets: HashMap::new(),
            plans: HashMap::new(),
        }
    }

    /// The backend the service's workers call.
    pub fn backend(&self) -> Arc<dyn DocumentBackend> {
        self.backend.clone()
    }

    /// Drops tickets idle past [`IDLE`], and every plan they made.
    pub fn purge(&mut self, now: SystemTime) {
        let expired: Vec<String> = self
            .tickets
            .iter()
            .filter(|(_, t)| now.duration_since(t.used).is_ok_and(|age| age > IDLE))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.remove(&id);
        }
    }

    fn remove(&mut self, ticket: &str) {
        self.tickets.remove(ticket);
        self.plans.retain(|_, plan| plan.ticket != ticket);
    }

    /// Opens a ticket for an admitted source, in the probing state. Refused past the owner and
    /// global quotas.
    pub fn admit(
        &mut self,
        owner: &str,
        drawing: &str,
        source: PathBuf,
        print: Fingerprint,
        now: SystemTime,
    ) -> Result<String, String> {
        self.purge(now);
        if self.tickets.len() >= MAX_TICKETS {
            return Err(format!(
                "budget_exceeded: {MAX_TICKETS} document imports are already open on this service. Discard one with crtalo.documents.discard, or wait for one to expire."
            ));
        }
        let mine = self.tickets.values().filter(|t| t.owner == owner).count();
        if mine >= MAX_PER_OWNER {
            return Err(format!(
                "budget_exceeded: you already have {MAX_PER_OWNER} document imports open. Discard one with crtalo.documents.discard first."
            ));
        }
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let id = new_token();
        self.tickets.insert(
            id.clone(),
            Ticket {
                owner: owner.to_owned(),
                drawing: drawing.to_owned(),
                source,
                name,
                print,
                state: State::Probing,
                used: now,
            },
        );
        Ok(id)
    }

    /// The ticket this owner holds, marked used now. Any other answer is [`NO_TICKET`].
    pub fn touch(
        &mut self,
        owner: &str,
        ticket: &str,
        now: SystemTime,
    ) -> Result<&mut Ticket, String> {
        self.purge(now);
        match self.tickets.get_mut(ticket) {
            Some(t) if t.owner == owner => {
                t.used = now;
                Ok(t)
            }
            _ => Err(NO_TICKET.into()),
        }
    }

    /// Drops the ticket and its plans. Idempotent: an unknown or other owner's ticket changes
    /// nothing and answers the same way.
    pub fn discard(&mut self, owner: &str, ticket: &str) {
        if self.tickets.get(ticket).is_some_and(|t| t.owner == owner) {
            self.remove(ticket);
        }
    }

    /// Whether a ticket still exists (a worker checks this before it stores a result).
    pub fn live(&self, ticket: &str) -> bool {
        self.tickets.contains_key(ticket)
    }

    /// Records a worker's result for a live ticket. A discarded ticket drops the result.
    pub fn settle(&mut self, ticket: &str, state: State) {
        if let Some(t) = self.tickets.get_mut(ticket) {
            t.state = state;
        }
    }

    /// Stores a plan made from a ticket, and points the ticket at it.
    pub fn store_plan(&mut self, ticket: &str, plan: Plan) {
        if let Some(t) = self.tickets.get_mut(ticket) {
            t.state = State::Ready(plan.id.clone());
            self.plans.insert(plan.id.clone(), plan);
        }
    }

    /// The frozen data of a plan, for a drawing run that imports into `drawing`. The plan must
    /// belong to `owner` and have been made for that drawing; both checks answer [`NO_TICKET`] or
    /// name the mismatch.
    pub fn plan(
        &mut self,
        owner: &str,
        plan: &str,
        drawing: &str,
        now: SystemTime,
    ) -> Result<Arc<PreparedImport>, String> {
        self.purge(now);
        let found = self
            .plans
            .get(plan)
            .filter(|p| p.owner == owner)
            .ok_or_else(|| NO_TICKET.to_owned())?;
        if found.drawing != drawing {
            return Err("plan_for_other_drawing: that plan was made for another drawing. Prepare the selection again for this drawing.".into());
        }
        Ok(found.data.clone())
    }
}

/// A random, opaque token of 256 bits (two version-4 UUIDs, each with 122 random bits).
pub fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// This process's owner capability: the caller that holds the service token (see the module note).
pub fn owner() -> String {
    static OWNER: OnceLock<String> = OnceLock::new();
    OWNER.get_or_init(new_token).clone()
}

type Stores = Mutex<HashMap<PathBuf, Arc<Mutex<Store>>>>;

fn stores() -> &'static Stores {
    static STORES: OnceLock<Stores> = OnceLock::new();
    STORES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The store of a service root, made on first use with the build's backend (none linked: refuses).
pub fn store_for(root: &Path) -> Arc<Mutex<Store>> {
    let mut all = stores().lock().unwrap_or_else(|e| e.into_inner());
    all.entry(root.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(Store::new(Arc::new(Unavailable)))))
        .clone()
}

/// Tests: installs the backend a service root uses from now on in place of the build's [`Unavailable`].
#[cfg(test)]
pub(crate) fn set_backend(root: &Path, backend: Arc<dyn DocumentBackend>) {
    let mut all = stores().lock().unwrap_or_else(|e| e.into_inner());
    all.insert(
        root.to_path_buf(),
        Arc::new(Mutex::new(Store::new(backend))),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::doc_backend::fixture::FixtureBackend;

    fn print() -> Fingerprint {
        Fingerprint {
            len: 1,
            modified: None,
            dev: 0,
            ino: 0,
        }
    }

    #[test]
    fn tokens_are_long_and_distinct() {
        let a = new_token();
        let b = new_token();
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn other_owners_and_unknown_tickets_look_the_same() {
        let now = SystemTime::now();
        let mut store = Store::new(Arc::new(FixtureBackend::default()));
        let id = store
            .admit("me", "d1", "/x.pptx".into(), print(), now)
            .unwrap();
        let unknown = store.touch("me", "nope", now).err().unwrap();
        let theirs = store.touch("them", &id, now).err().unwrap();
        assert_eq!(unknown, NO_TICKET);
        assert_eq!(theirs, NO_TICKET);
        // Discard by another owner changes nothing.
        store.discard("them", &id);
        assert!(store.live(&id));
        store.discard("me", &id);
        assert!(!store.live(&id));
        store.discard("me", &id); // idempotent
    }

    #[test]
    fn idle_tickets_expire_with_their_plans() {
        let start = SystemTime::now();
        let mut store = Store::new(Arc::new(FixtureBackend::default()));
        let id = store
            .admit("me", "d1", "/x.pptx".into(), print(), start)
            .unwrap();
        let data = Arc::new(PreparedImport {
            units: vec![],
            elements: vec![],
            assets: vec![],
            scenes: false,
            issues: vec![],
        });
        store.store_plan(
            &id,
            Plan {
                id: "p1".into(),
                ticket: id.clone(),
                owner: "me".into(),
                drawing: "d1".into(),
                data,
            },
        );
        assert!(store.plan("me", "p1", "d1", start).is_ok());
        // Use keeps it alive; silence past IDLE expires it and the plan.
        let later = start + IDLE + Duration::from_secs(1);
        assert_eq!(store.touch("me", &id, later).err().unwrap(), NO_TICKET);
        assert_eq!(
            store.plan("me", "p1", "d1", later).err().unwrap(),
            NO_TICKET
        );
    }

    #[test]
    fn owner_and_global_quotas_refuse_before_creating() {
        let now = SystemTime::now();
        let mut store = Store::new(Arc::new(FixtureBackend::default()));
        for _ in 0..MAX_PER_OWNER {
            store
                .admit("me", "d1", "/a.pptx".into(), print(), now)
                .unwrap();
        }
        let refused = store
            .admit("me", "d1", "/a.pptx".into(), print(), now)
            .err()
            .unwrap();
        assert!(refused.starts_with("budget_exceeded"), "{refused}");
        for i in 0..MAX_TICKETS - MAX_PER_OWNER {
            let owner = format!("other{}", i / MAX_PER_OWNER);
            store
                .admit(&owner, "d1", "/a.pptx".into(), print(), now)
                .unwrap();
        }
        let global = store
            .admit("third", "d1", "/a.pptx".into(), print(), now)
            .err()
            .unwrap();
        assert!(global.starts_with("budget_exceeded"), "{global}");
    }

    #[test]
    fn a_plan_for_another_drawing_is_named() {
        let now = SystemTime::now();
        let mut store = Store::new(Arc::new(FixtureBackend::default()));
        let id = store
            .admit("me", "d1", "/x.pptx".into(), print(), now)
            .unwrap();
        let data = Arc::new(PreparedImport {
            units: vec![],
            elements: vec![],
            assets: vec![],
            scenes: false,
            issues: vec![],
        });
        store.store_plan(
            &id,
            Plan {
                id: "p".into(),
                ticket: id.clone(),
                owner: "me".into(),
                drawing: "d1".into(),
                data,
            },
        );
        let err = store.plan("me", "p", "d2", now).err().unwrap();
        assert!(err.starts_with("plan_for_other_drawing"), "{err}");
    }
}
