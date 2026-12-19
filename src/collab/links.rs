//! Persistent Live Share links: the records the Crtalo service serves (design:
//! docs/next/persistent-share-links.md, sections 5 and 9).
//!
//! Each link is one JSON record under `<data>/share/links/`, with a join log beside it. The
//! service's endpoint key is `<data>/share/endpoint.key`. Everything is owner-only (folders 0700,
//! files 0600), written atomically under a lock file, and read with the checks the drawing leases
//! use: a symlink, an oversized file or a file other users can read is refused and reported, never
//! followed or panicked on. This module changes records and nothing else: it opens no connection
//! and does not touch drawings.

use super::{AccessMode, PersistentTicket, is_false, unix_now_ms};
use crate::persistence;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{EndpointId, RelayUrl, SecretKey};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const LINK_ID_PREFIX: &str = "lnk_";
const ID_CHARS: usize = 12;
const ID_ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_LABEL_CHARS: usize = 120;
pub const MAX_GUESTS_LIMIT: u32 = 64;
pub const DEFAULT_MAX_GUESTS: u32 = 8;
const DAY_MS: u64 = 86_400_000;
/// An expired link stays on disk this long, so **Renew** can bring the same link back.
pub const RENEW_GRACE_MS: u64 = 30 * DAY_MS;
/// Lines kept in a link's join log.
pub const JOIN_LOG_LINES: usize = 200;

/// How long a link lasts before it expires unless renewed. There is no "never".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lifetime {
    OneDay,
    SevenDays,
    #[default]
    ThirtyDays,
}

impl Lifetime {
    pub fn days(self) -> u32 {
        match self {
            Self::OneDay => 1,
            Self::SevenDays => 7,
            Self::ThirtyDays => 30,
        }
    }

    /// Parses `1d`, `7d` or `30d`, as the CLI's `--lifetime` does.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "1d" => Ok(Self::OneDay),
            "7d" => Ok(Self::SevenDays),
            "30d" => Ok(Self::ThirtyDays),
            other => Err(format!(
                "A link expires unless renewed, so its lifetime is 1d, 7d or 30d, not {other:?}"
            )),
        }
    }
}

/// The most a browser guest of this link may ever do (docs/next/web-share.md milestones B/D).
/// It is a ceiling, not a grant by itself: a browser guest may edit only while the room itself
/// is editable, the drawing needs no features it lacks, and this ceiling is `can_edit`.
/// Missing in old records means browser access is off (`web_secret` absent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebAccess {
    #[default]
    ViewOnly,
    CanEdit,
}

impl WebAccess {
    /// The word the APIs and the wire use.
    pub fn word(self) -> &'static str {
        match self {
            WebAccess::ViewOnly => "view_only",
            WebAccess::CanEdit => "can_edit",
        }
    }

    /// Reads `view_only` or `can_edit`.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "view_only" => Ok(WebAccess::ViewOnly),
            "can_edit" => Ok(WebAccess::CanEdit),
            other => Err(format!(
                "web access must be view_only or can_edit, not {other:?}"
            )),
        }
    }
}

fn web_access_is_default(access: &WebAccess) -> bool {
    *access == WebAccess::ViewOnly
}

fn u64_is_zero(value: &u64) -> bool {
    *value == 0
}

/// Whether a link is served. A paused link refuses every join until it is resumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    Active,
    Paused,
}

/// What a link is doing right now, for the lists and the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkStatus {
    Active,
    Paused,
    Expired,
    DrawingMissing,
}

impl LinkStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Expired => "expired",
            Self::DrawingMissing => "drawing missing",
        }
    }
}

/// One persistent link, as stored on disk. The secrets are base64 in the file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkRecord {
    pub id: String,
    pub label: String,
    /// The canonical path of the drawing the link shares.
    pub drawing: String,
    /// Guests prove they hold the link with this. Rotating replaces it.
    #[serde(with = "b64_32")]
    pub secret: [u8; 32],
    /// Proves the owner's own window to the service. Never leaves this computer.
    #[serde(with = "b64_32")]
    pub owner_secret: [u8; 32],
    #[serde(with = "access_json")]
    pub access: AccessMode,
    pub state: LinkState,
    pub created_unix_ms: u64,
    pub expires_unix_ms: u64,
    #[serde(default = "default_max_guests")]
    pub max_guests: u32,
    #[serde(default)]
    pub last_join_unix_ms: Option<u64>,
    #[serde(default)]
    pub rotation: u32,
    /// The lifetime **Renew** restarts the expiry with, in days.
    pub lifetime_days: u32,
    /// A browser guest's independent secret (32 bytes), separate from the native link's.
    /// Absent means browser access is off; a record written before browser access existed
    /// has no field here and reads the same way. Stored owner-only with the rest of the record
    /// and never printed (see the `Debug` impl) or put in a list reply.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_b64_32")]
    pub web_secret: Option<[u8; 32]>,
    /// The browser permission ceiling. Effective browser access also needs the room itself
    /// to be editable (see [`WebAccess`]).
    #[serde(default, skip_serializing_if = "web_access_is_default")]
    pub web_access: WebAccess,
    /// Bumped when the web secret is created, rotated or cleared, so a session admitted
    /// under an older web credential can be told it is over even before it reconnects.
    #[serde(default, skip_serializing_if = "u64_is_zero")]
    pub web_generation: u64,
    /// The owner opted in to publishing this link's browser address through the tunnel
    /// provider (milestone C). Off by default; the native link is unaffected either way.
    #[serde(default, skip_serializing_if = "is_false")]
    pub web_tunnel: bool,
    /// Bumped whenever browser edit privilege is revoked at the record level (ceiling
    /// lowered, room made view-only, credential rotated/cleared). A browser session holds
    /// the epoch it joined under; once it differs, that session can never edit again, even
    /// if the ceiling and room are later raised — a fresh web link (new secret) is required
    /// before editing is restored (milestone D).
    #[serde(default, skip_serializing_if = "u64_is_zero")]
    pub web_edit_epoch: u64,
}

fn default_max_guests() -> u32 {
    DEFAULT_MAX_GUESTS
}

// Never print the secrets, even in a debug log.
impl fmt::Debug for LinkRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkRecord")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("drawing", &self.drawing)
            .field("access", &self.access)
            .field("state", &self.state)
            .field("expires_unix_ms", &self.expires_unix_ms)
            .field("secret", &"<redacted>")
            .field("owner_secret", &"<redacted>")
            .field("web_secret", &self.web_secret.map(|_| "<redacted>"))
            .field("web_access", &self.web_access)
            .field("web_generation", &self.web_generation)
            .field("web_tunnel", &self.web_tunnel)
            .field("web_edit_epoch", &self.web_edit_epoch)
            .finish()
    }
}

impl LinkRecord {
    /// What a link is doing at `now_ms`. Paused wins, then expired, then a missing drawing.
    pub fn status(&self, now_ms: u64) -> LinkStatus {
        if self.state == LinkState::Paused {
            LinkStatus::Paused
        } else if now_ms >= self.expires_unix_ms {
            LinkStatus::Expired
        } else if !Path::new(&self.drawing).is_file() {
            LinkStatus::DrawingMissing
        } else {
            LinkStatus::Active
        }
    }

    /// Whether browser guests may join this link at all.
    pub fn web_enabled(&self) -> bool {
        self.web_secret.is_some()
    }

    /// The `#v1.<link-id>.<base64url-secret>` fragment a browser guest opens at the web
    /// origin. The secret is in the fragment, never a request URL; the page reads it into
    /// memory and clears it from the address bar.
    pub fn web_fragment(&self) -> Option<String> {
        let secret = self.web_secret?;
        Some(format!(
            "#v1.{}.{}",
            self.id,
            URL_SAFE_NO_PAD.encode(secret)
        ))
    }

    /// The `crtalo://join/…` link (ticket version 2) that names this link on `endpoint`. It
    /// carries no IP addresses.
    pub fn ticket(&self, endpoint: EndpointId, relay: Option<RelayUrl>) -> String {
        PersistentTicket {
            version: 2,
            endpoint,
            relay,
            link: self.id.clone(),
            secret: self.secret,
        }
        .encode()
        .expect("a link ticket always encodes")
    }
}

/// The result of listing the store: the readable links, and a message for each record that was
/// refused (a symlink, an oversized file, readable by others, or not valid JSON).
#[derive(Debug, Default)]
pub struct Listing {
    pub links: Vec<LinkRecord>,
    pub invalid: Vec<String>,
}

/// The folder of link records. The user's store is `LinkStore::default_store()`; tests use their
/// own root.
#[derive(Clone, Debug)]
pub struct LinkStore {
    root: PathBuf,
}

impl LinkStore {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder this store keeps its `share` folder in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The store under the Crtalo data folder.
    pub fn default_store() -> Self {
        Self::at(crate::paths::data_dir())
    }

    /// Creates a new link for `drawing`. The drawing must be an existing regular file; the link
    /// stores its canonical path.
    pub fn create(
        &self,
        drawing: &Path,
        label: &str,
        access: AccessMode,
        lifetime: Lifetime,
        max_guests: u32,
        now_ms: u64,
    ) -> Result<LinkRecord, String> {
        check_max_guests(max_guests)?;
        let canonical = canonical_drawing(drawing)?;
        let drawing_text = canonical
            .to_str()
            .ok_or("The drawing's path is not valid UTF-8")?
            .to_owned();
        let links = self.ensure_dirs()?;
        let record = LinkRecord {
            id: new_id(),
            label: clean_label(label, &canonical),
            drawing: drawing_text,
            secret: random_secret(),
            owner_secret: random_secret(),
            access,
            state: LinkState::Active,
            created_unix_ms: now_ms,
            expires_unix_ms: now_ms.saturating_add(u64::from(lifetime.days()) * DAY_MS),
            max_guests,
            last_join_unix_ms: None,
            rotation: 0,
            lifetime_days: lifetime.days(),
            web_secret: None,
            web_access: WebAccess::ViewOnly,
            web_generation: 0,
            web_tunnel: false,
            web_edit_epoch: 0,
        };
        let path = links.join(format!("{}.json", record.id));
        let _lock = persistence::lock_document(&path)?;
        if fs::symlink_metadata(&path).is_ok() {
            return Err("Could not pick a free link id; try again".into());
        }
        write_record(&path, &record)?;
        Ok(record)
    }

    /// Every link on disk, oldest first. A record that cannot be read is listed in `invalid`.
    pub fn list(&self) -> Result<Listing, String> {
        let mut listing = Listing::default();
        let entries = match fs::read_dir(self.links_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(listing),
            Err(e) => return Err(format!("Cannot read the link folder: {e}")),
        };
        for entry in entries {
            let entry = entry.map_err(|e| format!("Cannot read the link folder: {e}"))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            if !valid_id(id) {
                continue;
            }
            match self.get(id) {
                Ok(record) => listing.links.push(record),
                Err(problem) => listing.invalid.push(problem),
            }
        }
        listing
            .links
            .sort_by(|a, b| (a.created_unix_ms, &a.id).cmp(&(b.created_unix_ms, &b.id)));
        Ok(listing)
    }

    pub fn get(&self, id: &str) -> Result<LinkRecord, String> {
        let path = self.record_path(id)?;
        read_record(&path, id)?.ok_or_else(|| not_found(id))
    }

    /// The links that share `drawing`. A path that does not exist has none.
    pub fn by_drawing(&self, drawing: &Path) -> Result<Vec<LinkRecord>, String> {
        let Ok(canonical) = fs::canonicalize(drawing) else {
            return Ok(Vec::new());
        };
        let wanted = canonical.to_string_lossy();
        Ok(self
            .list()?
            .links
            .into_iter()
            .filter(|record| record.drawing == wanted)
            .collect())
    }

    pub fn set_state(&self, id: &str, state: LinkState) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.state = state;
            Ok(())
        })
    }

    pub fn set_access(&self, id: &str, access: AccessMode) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            let was = record.access;
            record.access = access;
            match (was, access) {
                // Downgrading the room revokes every outstanding browser edit grant.
                (_, AccessMode::ReadOnly) => {
                    record.web_edit_epoch = record.web_edit_epoch.saturating_add(1);
                }
                // Raising the room must not upgrade a previously distributed web link:
                // with an edit ceiling already in place, the credential rotates so only a
                // freshly issued web link can edit (milestone D).
                (AccessMode::ReadOnly, AccessMode::ReadWrite)
                    if record.web_enabled() && record.web_access == WebAccess::CanEdit =>
                {
                    rotate_web_credential(record);
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// Turns browser access on with a fresh independent secret and the given ceiling.
    /// Enabling an already-enabled link rotates the secret, so an old browser URL stops
    /// working the moment it is re-enabled. The native secret is untouched.
    pub fn enable_web(&self, id: &str, access: WebAccess) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.web_secret = Some(random_secret());
            record.web_access = access;
            record.web_generation = record.web_generation.saturating_add(1);
            record.web_edit_epoch = record.web_edit_epoch.saturating_add(1);
            Ok(())
        })
    }

    /// Turns browser access off and forgets its secret. Connected browser guests are ended
    /// by the service host; native guests are unaffected.
    pub fn disable_web(&self, id: &str) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.web_secret = None;
            record.web_access = WebAccess::ViewOnly;
            record.web_generation = record.web_generation.saturating_add(1);
            record.web_edit_epoch = record.web_edit_epoch.saturating_add(1);
            Ok(())
        })
    }

    /// Gives browser access a new secret while leaving it enabled. The old browser URL
    /// stops working; connected browser guests are ended by the service host.
    pub fn rotate_web(&self, id: &str) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            if record.web_secret.is_none() {
                return Err("Browser access is not enabled for this link".into());
            }
            rotate_web_credential(record);
            Ok(())
        })
    }

    /// Changes the browser permission ceiling. Lowering it revokes every outstanding
    /// browser edit grant (epoch bump). Raising it to `can_edit` while browser access is
    /// on rotates the web secret: a previously distributed viewer URL must never gain
    /// edit rights, so editing after an escalation always needs the freshly issued URL.
    pub fn set_web_access(&self, id: &str, access: WebAccess) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            let was = record.web_access;
            record.web_access = access;
            match (was, access) {
                (WebAccess::CanEdit, WebAccess::ViewOnly) => {
                    record.web_edit_epoch = record.web_edit_epoch.saturating_add(1);
                }
                (WebAccess::ViewOnly, WebAccess::CanEdit) if record.web_enabled() => {
                    rotate_web_credential(record);
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// Publishes (or stops publishing) this link's browser address through the tunnel
    /// provider. The web secret itself is untouched.
    pub fn set_web_tunnel(&self, id: &str, on: bool) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.web_tunnel = on;
            Ok(())
        })
    }

    pub fn set_label(&self, id: &str, label: &str) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.label = clean_label(label, Path::new(&record.drawing));
            Ok(())
        })
    }

    pub fn set_max_guests(&self, id: &str, max_guests: u32) -> Result<LinkRecord, String> {
        check_max_guests(max_guests)?;
        self.update(id, |record| {
            record.max_guests = max_guests;
            Ok(())
        })
    }

    /// Restarts the expiry from `now_ms` with the link's own lifetime. The link and its secret
    /// stay the same, so guests notice nothing.
    pub fn renew(&self, id: &str, now_ms: u64) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.expires_unix_ms =
                now_ms.saturating_add(u64::from(record.lifetime_days) * DAY_MS);
            Ok(())
        })
    }

    /// Notes one guest's join: the link's last join time, and a line in its join log (the newest
    /// `JOIN_LOG_LINES` lines are kept). `transport` is a word such as "direct" or "relayed".
    pub fn record_join(
        &self,
        id: &str,
        name: &str,
        endpoint: &str,
        transport: &str,
        now_ms: u64,
    ) -> Result<(), String> {
        self.update(id, |record| {
            record.last_join_unix_ms = Some(now_ms);
            Ok(())
        })?;
        let log = self.log_path(id)?;
        let _lock = persistence::lock_document(&log)?;
        let mut lines: Vec<String> = match persistence::read_regular_bounded(&log, MAX_FILE_BYTES)?
        {
            Some(bytes) => String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::to_owned)
                .collect(),
            None => Vec::new(),
        };
        lines.push(format!(
            "{now_ms}\t{}\t{endpoint}\t{transport}",
            one_line(name)
        ));
        let keep = lines.len().saturating_sub(JOIN_LOG_LINES);
        let text = format!("{}\n", lines[keep..].join("\n"));
        persistence::atomic_write(&log, text.as_bytes())
    }

    /// Sets when the link expires. Tests use it to make a link expired without waiting.
    #[cfg(test)]
    pub fn set_expires_for_test(
        &self,
        id: &str,
        expires_unix_ms: u64,
    ) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.expires_unix_ms = expires_unix_ms;
            Ok(())
        })
    }

    /// Gives the link a new secret. The old link stops working; the owner's secret is kept.
    pub fn rotate(&self, id: &str) -> Result<LinkRecord, String> {
        self.update(id, |record| {
            record.secret = random_secret();
            record.rotation = record.rotation.saturating_add(1);
            Ok(())
        })
    }

    /// Deletes the link's record and join log. A revoked link cannot come back.
    pub fn revoke(&self, id: &str) -> Result<(), String> {
        let path = self.record_path(id)?;
        let log = self.log_path(id)?;
        self.ensure_dirs()?;
        let _lock = persistence::lock_document(&path)?;
        if fs::symlink_metadata(&path).is_err() {
            return Err(not_found(id));
        }
        remove_if_present(&path)?;
        remove_if_present(&log)
    }

    /// Pauses every active link and returns how many changed. Records that cannot be read are
    /// reported as an error after the others are paused.
    pub fn stop_all(&self) -> Result<usize, String> {
        let listing = self.list()?;
        let mut paused = 0;
        for record in listing
            .links
            .iter()
            .filter(|record| record.state == LinkState::Active)
        {
            self.set_state(&record.id, LinkState::Paused)?;
            paused += 1;
        }
        if listing.invalid.is_empty() {
            Ok(paused)
        } else {
            Err(format!(
                "Paused {paused} link(s), but some link records could not be read: {}",
                listing.invalid.join("; ")
            ))
        }
    }

    /// Deletes links that expired more than 30 days ago. Returns the ids it deleted.
    pub fn purge_expired(&self, now_ms: u64) -> Result<Vec<String>, String> {
        let mut purged = Vec::new();
        for record in self.list()?.links {
            if now_ms > record.expires_unix_ms.saturating_add(RENEW_GRACE_MS) {
                self.revoke(&record.id)?;
                purged.push(record.id);
            }
        }
        Ok(purged)
    }

    /// The service endpoint's key, created on first use. Its public half is the endpoint id that
    /// links name.
    pub fn endpoint_key(&self) -> Result<SecretKey, String> {
        let share = self.share_dir();
        persistence::create_private_dir(&share)?;
        let path = share.join("endpoint.key");
        if let Some(key) = load_endpoint_key(&path)? {
            return Ok(key);
        }
        let _lock = persistence::lock_document(&path)?;
        if let Some(key) = load_endpoint_key(&path)? {
            return Ok(key);
        }
        let key = SecretKey::generate();
        persistence::atomic_write(&path, &key.to_bytes())?;
        Ok(key)
    }

    fn share_dir(&self) -> PathBuf {
        self.root.join("share")
    }

    fn links_dir(&self) -> PathBuf {
        self.share_dir().join("links")
    }

    fn ensure_dirs(&self) -> Result<PathBuf, String> {
        persistence::create_private_dir(&self.share_dir())?;
        let links = self.links_dir();
        persistence::create_private_dir(&links)?;
        Ok(links)
    }

    fn record_path(&self, id: &str) -> Result<PathBuf, String> {
        check_id(id)?;
        Ok(self.links_dir().join(format!("{id}.json")))
    }

    /// The link's join log, oldest first. Empty when nobody has joined or the log cannot be read.
    pub fn join_log(&self, id: &str) -> Vec<String> {
        let Ok(log) = self.log_path(id) else {
            return Vec::new();
        };
        match persistence::read_regular_bounded(&log, MAX_FILE_BYTES) {
            Ok(Some(bytes)) => String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    }

    fn log_path(&self, id: &str) -> Result<PathBuf, String> {
        check_id(id)?;
        Ok(self.links_dir().join(format!("{id}.log")))
    }

    /// Changes one stored record under its lock and writes it back.
    fn update(
        &self,
        id: &str,
        change: impl FnOnce(&mut LinkRecord) -> Result<(), String>,
    ) -> Result<LinkRecord, String> {
        let path = self.record_path(id)?;
        self.ensure_dirs()?;
        let _lock = persistence::lock_document(&path)?;
        let mut record = read_record(&path, id)?.ok_or_else(|| not_found(id))?;
        change(&mut record)?;
        write_record(&path, &record)?;
        Ok(record)
    }
}

/// Whether `id` has the shape of a link id: `lnk_` and twelve lowercase letters or digits.
pub fn valid_id(id: &str) -> bool {
    id.strip_prefix(LINK_ID_PREFIX).is_some_and(|rest| {
        rest.len() == ID_CHARS && rest.bytes().all(|byte| ID_ALPHABET.contains(&byte))
    })
}

/// Compares two secrets without stopping at the first different byte.
#[allow(dead_code)] // The service host checks guests' secrets with it (next change).
pub fn secrets_match(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A name as one log field: no tabs or line breaks, and a short length.
fn one_line(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clean.trim().chars().take(80).collect()
}

fn check_id(id: &str) -> Result<(), String> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(format!(
            "{id:?} is not a link id (lnk_ and twelve lowercase letters or digits)"
        ))
    }
}

fn not_found(id: &str) -> String {
    format!("No persistent link {id}")
}

fn check_max_guests(max_guests: u32) -> Result<(), String> {
    if (1..=MAX_GUESTS_LIMIT).contains(&max_guests) {
        Ok(())
    } else {
        Err(format!(
            "The guest limit must be between 1 and {MAX_GUESTS_LIMIT}, not {max_guests}"
        ))
    }
}

fn random_secret() -> [u8; 32] {
    SecretKey::generate().to_bytes()
}

/// Replaces the web credential and revokes every edit grant issued under the old one.
fn rotate_web_credential(record: &mut LinkRecord) {
    record.web_secret = Some(random_secret());
    record.web_generation = record.web_generation.saturating_add(1);
    record.web_edit_epoch = record.web_edit_epoch.saturating_add(1);
}

fn new_id() -> String {
    let mut id = String::from(LINK_ID_PREFIX);
    let mut pool = random_secret().into_iter();
    while id.len() < LINK_ID_PREFIX.len() + ID_CHARS {
        let Some(byte) = pool.next() else {
            pool = random_secret().into_iter();
            continue;
        };
        // 252 is the largest multiple of 36 below 256, so every character is equally likely.
        if byte < 252 {
            id.push(char::from(ID_ALPHABET[usize::from(byte % 36)]));
        }
    }
    id
}

fn clean_label(label: &str, drawing: &Path) -> String {
    let cleaned: String = label
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    if !cleaned.is_empty() {
        return cleaned.to_owned();
    }
    drawing
        .file_stem()
        .map(|stem| {
            stem.to_string_lossy()
                .chars()
                .take(MAX_LABEL_CHARS)
                .collect()
        })
        .unwrap_or_else(|| "Shared drawing".to_owned())
}

/// The drawing's canonical path. Only an existing regular file qualifies.
fn canonical_drawing(path: &Path) -> Result<PathBuf, String> {
    let meta =
        fs::metadata(path).map_err(|_| format!("The drawing {} does not exist", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a drawing file", path.display()));
    }
    fs::canonicalize(path).map_err(|e| format!("Cannot find {}: {e}", path.display()))
}

fn load_endpoint_key(path: &Path) -> Result<Option<SecretKey>, String> {
    let Some(bytes) = read_private_file(path, 64)? else {
        return Ok(None);
    };
    let secret: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| format!("{} is not a 32-byte key", path.display()))?;
    Ok(Some(SecretKey::from_bytes(&secret)))
}

/// Reads one record. A missing file is None; a file that is not a valid record for `id` is an
/// error that names the file.
fn read_record(path: &Path, id: &str) -> Result<Option<LinkRecord>, String> {
    let Some(bytes) = read_private_file(path, MAX_FILE_BYTES)? else {
        return Ok(None);
    };
    let record: LinkRecord = serde_json::from_slice(&bytes)
        .map_err(|e| format!("{} is not a valid link record: {e}", path.display()))?;
    if record.id != id {
        return Err(format!(
            "{} names link {}, not {id}",
            path.display(),
            record.id
        ));
    }
    Ok(Some(record))
}

fn write_record(path: &Path, record: &LinkRecord) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    persistence::atomic_write(path, &bytes)
}

/// Reads a small file only this user may read. A symlink, a file that is not regular, one
/// larger than `limit`, or one other users can read is refused. Missing is None.
fn read_private_file(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symbolic link; it is ignored",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > limit {
        return Err(format!(
            "{} is larger than {} KiB",
            path.display(),
            limit / 1024
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!(
                "{} can be read by other users (mode {mode:o}); run chmod 600 on it",
                path.display()
            ));
        }
    }
    persistence::read_regular_bounded(path, limit)
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot delete {}: {e}", path.display())),
    }
}

// ---------------------------------------------------------------------------
// Command line: crtalo share ...
// ---------------------------------------------------------------------------

const USAGE: &str = "Usage: crtalo share create <file> [--label L] [--view-only|--edit] [--lifetime 1d|7d|30d] [--max-guests N] | list [--json] | link <id> | pause|resume|renew|rotate|revoke <id> | stop-all";

/// Handles \`crtalo share ...\`. Returns None for any other command.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("share") {
        return None;
    }
    Some(parse(&args[1..]).and_then(execute))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Pause,
    Resume,
    Renew,
    Rotate,
    Revoke,
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Create {
        file: String,
        label: Option<String>,
        access: AccessMode,
        lifetime: Lifetime,
        max_guests: u32,
    },
    List {
        json: bool,
    },
    Link {
        id: String,
    },
    Change {
        action: Action,
        id: String,
    },
    StopAll,
}

fn parse(args: &[String]) -> Result<Command, String> {
    let Some((verb, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    match verb.as_str() {
        "create" => parse_create(rest),
        "list" => match rest {
            [] => Ok(Command::List { json: false }),
            [flag] if flag == "--json" => Ok(Command::List { json: true }),
            _ => Err(USAGE.into()),
        },
        "stop-all" if rest.is_empty() => Ok(Command::StopAll),
        "link" => Ok(Command::Link { id: one_id(rest)? }),
        "pause" => Ok(Command::Change {
            action: Action::Pause,
            id: one_id(rest)?,
        }),
        "resume" => Ok(Command::Change {
            action: Action::Resume,
            id: one_id(rest)?,
        }),
        "renew" => Ok(Command::Change {
            action: Action::Renew,
            id: one_id(rest)?,
        }),
        "rotate" => Ok(Command::Change {
            action: Action::Rotate,
            id: one_id(rest)?,
        }),
        "revoke" => Ok(Command::Change {
            action: Action::Revoke,
            id: one_id(rest)?,
        }),
        other => Err(format!("Unknown share command {other:?}. {USAGE}")),
    }
}

fn parse_create(args: &[String]) -> Result<Command, String> {
    let mut file = None;
    let mut label = None;
    let mut access = AccessMode::ReadWrite;
    let mut lifetime = Lifetime::default();
    let mut max_guests = DEFAULT_MAX_GUESTS;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--label" => label = Some(option_value(&mut rest, "--label")?),
            "--view-only" => access = AccessMode::ReadOnly,
            "--edit" => access = AccessMode::ReadWrite,
            "--lifetime" => lifetime = Lifetime::parse(&option_value(&mut rest, "--lifetime")?)?,
            "--max-guests" => {
                max_guests = option_value(&mut rest, "--max-guests")?
                    .parse()
                    .map_err(|_| "--max-guests needs a whole number".to_owned())?;
            }
            flag if flag.starts_with('-') => return Err(format!("Unknown option {flag}. {USAGE}")),
            path => {
                if file.replace(path.to_owned()).is_some() {
                    return Err("Give one drawing file to share".into());
                }
            }
        }
    }
    let file = file.ok_or_else(|| format!("Give the drawing file to share. {USAGE}"))?;
    Ok(Command::Create {
        file,
        label,
        access,
        lifetime,
        max_guests,
    })
}

fn option_value(rest: &mut std::slice::Iter<'_, String>, flag: &str) -> Result<String, String> {
    rest.next()
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn one_id(rest: &[String]) -> Result<String, String> {
    match rest {
        [id] => Ok(id.clone()),
        _ => Err(format!(
            "Give one link id, such as lnk_ab12cd34ef56. {USAGE}"
        )),
    }
}

fn execute(command: Command) -> Result<(), String> {
    // An invalid CRTALO_SERVICE_PORT is refused here, not quietly answered from the records on disk.
    crate::bridge::service_port_override()?;
    match running_service() {
        Some(api) => execute_on_service(&api, command),
        None => execute_direct(command),
    }
}

/// The Crtalo service, when its share API answers on the usual port with the usual token.
pub(crate) struct ServiceApi {
    pub(crate) port: u16,
    pub(crate) token: String,
}

pub(crate) fn running_service() -> Option<ServiceApi> {
    let target = crate::bridge::target(None, None).ok()?;
    let token = std::fs::read_to_string(&target.token_file)
        .ok()?
        .trim()
        .to_owned();
    if token.is_empty() {
        return None;
    }
    let api = ServiceApi {
        port: target.port,
        token,
    };
    match api.call("GET", "/share/links", None) {
        Ok((200, _)) => Some(api),
        _ => None,
    }
}

impl ServiceApi {
    /// One request to the loopback API. Returns the status and the JSON reply (null when empty).
    pub(crate) fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(u16, serde_json::Value), String> {
        use std::io::{Read, Write};
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut stream =
            std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(2))
                .map_err(|e| format!("Cannot reach the Crtalo service: {e}"))?;
        let timeout = Some(std::time::Duration::from_secs(15));
        let _ = stream.set_read_timeout(timeout);
        let _ = stream.set_write_timeout(timeout);
        let payload = body.map(serde_json::Value::to_string).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            self.port,
            self.token,
            payload.len()
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|e| format!("Cannot send to the Crtalo service: {e}"))?;
        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .map_err(|e| format!("Cannot read the Crtalo service's reply: {e}"))?;
        let text = String::from_utf8_lossy(&raw);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or("The Crtalo service sent an unreadable reply")?;
        let value = if body.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(body).unwrap_or(serde_json::Value::Null)
        };
        Ok((status, value))
    }

    /// The API's error text, or a plain status message.
    pub(crate) fn expect(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        let (status, value) = self.call(method, path, body)?;
        if (200..300).contains(&status) {
            Ok(value)
        } else {
            Err(value
                .get("error")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("The Crtalo service refused the request ({status})")))
        }
    }
}

/// Runs a share command through the running service, so live connections change at once.
fn execute_on_service(api: &ServiceApi, command: Command) -> Result<(), String> {
    let now = unix_now_ms();
    match command {
        Command::Create {
            file,
            label,
            access,
            lifetime,
            max_guests,
        } => {
            let drawing =
                std::fs::canonicalize(&file).map_err(|e| format!("Cannot open {file}: {e}"))?;
            let body = serde_json::json!({
                "drawing": drawing,
                "label": label.unwrap_or_default(),
                "access": if access == AccessMode::ReadOnly { "view_only" } else { "can_edit" },
                "lifetime": format!("{}d", lifetime.days()),
                "max_guests": max_guests,
            });
            let link = api.expect("POST", "/share/links", Some(&body))?;
            let id = link["id"].as_str().unwrap_or_default().to_owned();
            let expires = link["expires_unix_ms"].as_u64().unwrap_or(0);
            println!(
                "Created {id} ({}, expires in {}).",
                access_word(access),
                days_left(expires, now)
            );
            let ticket = api.expect("GET", &format!("/share/links/{id}/link"), None)?;
            println!("{}", ticket["link"].as_str().unwrap_or_default());
        }
        Command::List { json } => {
            let listing = api.expect("GET", "/share/links", None)?;
            let links = listing["links"].as_array().cloned().unwrap_or_default();
            if json {
                println!("{}", serde_json::Value::Array(links));
            } else if links.is_empty() {
                println!("No persistent links. Create one with crtalo share create <file>.");
            } else {
                for r in &links {
                    println!(
                        "{}  {:<8}  {:<9}  {:<15}  {}  {}",
                        r["id"].as_str().unwrap_or_default(),
                        r["state"].as_str().unwrap_or_default(),
                        r["access"].as_str().unwrap_or_default(),
                        r["status"].as_str().unwrap_or_default(),
                        r["drawing"].as_str().unwrap_or_default(),
                        r["label"].as_str().unwrap_or_default()
                    );
                }
            }
        }
        Command::Link { id } => {
            let ticket = api.expect("GET", &format!("/share/links/{id}/link"), None)?;
            println!("{}", ticket["link"].as_str().unwrap_or_default());
        }
        Command::Change { action, id } => {
            let base = format!("/share/links/{id}");
            match action {
                Action::Pause => {
                    api.expect(
                        "PATCH",
                        &base,
                        Some(&serde_json::json!({"state": "paused"})),
                    )?;
                    println!("Paused {id}.");
                }
                Action::Resume => {
                    api.expect(
                        "PATCH",
                        &base,
                        Some(&serde_json::json!({"state": "active"})),
                    )?;
                    println!("Resumed {id}.");
                }
                Action::Renew => {
                    let record = api.expect("POST", &format!("{base}/renew"), None)?;
                    let expires = record["expires_unix_ms"].as_u64().unwrap_or(0);
                    println!("Renewed {id}: expires in {}.", days_left(expires, now));
                }
                Action::Rotate => {
                    api.expect("POST", &format!("{base}/rotate"), None)?;
                    println!(
                        "Rotated {id}. The old link no longer works; crtalo share link {id} prints the new one."
                    );
                }
                Action::Revoke => {
                    api.expect("DELETE", &base, None)?;
                    println!("Revoked {id}. Its record and join log are deleted.");
                }
            }
        }
        Command::StopAll => {
            let reply = api.expect("POST", "/share/stop-all", None)?;
            println!("Paused {} link(s).", reply["paused"].as_u64().unwrap_or(0));
        }
    }
    Ok(())
}

fn execute_direct(command: Command) -> Result<(), String> {
    let store = LinkStore::default_store();
    let now = unix_now_ms();
    match command {
        Command::Create {
            file,
            label,
            access,
            lifetime,
            max_guests,
        } => {
            let record = store.create(
                Path::new(&file),
                label.as_deref().unwrap_or(""),
                access,
                lifetime,
                max_guests,
                now,
            )?;
            let key = store.endpoint_key()?;
            println!(
                "Created {} ({}, expires in {}).",
                record.id,
                access_word(record.access),
                days_left(record.expires_unix_ms, now)
            );
            println!("{}", record.ticket(key.public(), None));
        }
        Command::List { json } => {
            let listing = store.list()?;
            for problem in &listing.invalid {
                eprintln!("Crtalo share: skipped an unreadable link record: {problem}");
            }
            if json {
                let rows: Vec<serde_json::Value> = listing
                    .links
                    .iter()
                    .map(|r| {
                        serde_json::json!({
                            "id": r.id,
                            "label": r.label,
                            "drawing": r.drawing,
                            "state": r.state,
                            "access": access_word(r.access),
                            "status": r.status(now).label(),
                            "created_unix_ms": r.created_unix_ms,
                            "expires_unix_ms": r.expires_unix_ms,
                            "max_guests": r.max_guests,
                            "last_join_unix_ms": r.last_join_unix_ms,
                            "rotation": r.rotation,
                        })
                    })
                    .collect();
                println!("{}", serde_json::Value::Array(rows));
            } else if listing.links.is_empty() {
                println!("No persistent links. Create one with crtalo share create <file>.");
            } else {
                for r in &listing.links {
                    println!(
                        "{}  {:<8}  {:<9}  {:<15}  {}  {}",
                        r.id,
                        r.state_label(),
                        access_word(r.access),
                        r.status(now).label(),
                        r.drawing,
                        r.label
                    );
                }
            }
        }
        Command::Link { id } => {
            let record = store.get(&id)?;
            let key = store.endpoint_key()?;
            println!("{}", record.ticket(key.public(), None));
        }
        Command::Change { action, id } => match action {
            Action::Pause => {
                store.set_state(&id, LinkState::Paused)?;
                println!("Paused {id}.");
            }
            Action::Resume => {
                store.set_state(&id, LinkState::Active)?;
                println!("Resumed {id}.");
            }
            Action::Renew => {
                let record = store.renew(&id, now)?;
                println!(
                    "Renewed {id}: expires in {}.",
                    days_left(record.expires_unix_ms, now)
                );
            }
            Action::Rotate => {
                store.rotate(&id)?;
                println!(
                    "Rotated {id}. The old link no longer works; crtalo share link {id} prints the new one."
                );
            }
            Action::Revoke => {
                store.revoke(&id)?;
                println!("Revoked {id}. Its record and join log are deleted.");
            }
        },
        Command::StopAll => {
            let paused = store.stop_all()?;
            println!("Paused {paused} link(s).");
        }
    }
    Ok(())
}

fn access_word(access: AccessMode) -> &'static str {
    match access {
        AccessMode::ReadWrite => "can edit",
        AccessMode::ReadOnly => "view only",
    }
}

fn days_left(expires_unix_ms: u64, now: u64) -> String {
    if expires_unix_ms <= now {
        return "already expired".into();
    }
    let days = (expires_unix_ms - now).div_ceil(DAY_MS);
    format!("{days} day{}", if days == 1 { "" } else { "s" })
}

impl LinkRecord {
    fn state_label(&self) -> &'static str {
        match self.state {
            LinkState::Active => "active",
            LinkState::Paused => "paused",
        }
    }
}

/// Base64 (URL-safe, no padding) for the 32-byte secrets in records and tickets.
pub(crate) mod b64_32 {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &[u8; 32], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&URL_SAFE_NO_PAD.encode(value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
        let text = String::deserialize(deserializer)?;
        let bytes = URL_SAFE_NO_PAD
            .decode(text.trim_end_matches('='))
            .map_err(D::Error::custom)?;
        <[u8; 32]>::try_from(bytes.as_slice())
            .map_err(|_| D::Error::custom("a link secret must be 32 bytes"))
    }
}

/// [`b64_32`] for an optional secret: absent (browser access off) writes nothing.
pub(crate) mod opt_b64_32 {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        value: &Option<[u8; 32]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(secret) => serializer.serialize_str(&URL_SAFE_NO_PAD.encode(secret)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<[u8; 32]>, D::Error> {
        let text = Option::<String>::deserialize(deserializer)?;
        let Some(text) = text else {
            return Ok(None);
        };
        let bytes = URL_SAFE_NO_PAD
            .decode(text.trim_end_matches('='))
            .map_err(D::Error::custom)?;
        <[u8; 32]>::try_from(bytes.as_slice())
            .map(Some)
            .map_err(|_| D::Error::custom("a web secret must be 32 bytes"))
    }
}

mod access_json {
    use super::AccessMode;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Wire {
        ReadWrite,
        ReadOnly,
    }

    pub fn serialize<S: Serializer>(access: &AccessMode, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match access {
            AccessMode::ReadWrite => Wire::ReadWrite,
            AccessMode::ReadOnly => Wire::ReadOnly,
        };
        wire.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<AccessMode, D::Error> {
        Ok(match Wire::deserialize(deserializer)? {
            Wire::ReadWrite => AccessMode::ReadWrite,
            Wire::ReadOnly => AccessMode::ReadOnly,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    const T0: u64 = 1_800_000_000_000;

    /// A store in a fresh folder, with one drawing to share. The folder is removed on drop.
    struct Fixture {
        root: PathBuf,
        drawing: PathBuf,
        store: LinkStore,
    }

    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("crtalo-links-{}", Uuid::new_v4().simple()));
            let drawings = root.join("drawings");
            fs::create_dir_all(&drawings).unwrap();
            let drawing = drawings.join("arch.rune-canvas.json");
            fs::write(&drawing, b"{}").unwrap();
            let store = LinkStore::at(root.join("data"));
            Self {
                root,
                drawing,
                store,
            }
        }

        fn create(&self) -> LinkRecord {
            self.store
                .create(
                    &self.drawing,
                    "Review",
                    AccessMode::ReadWrite,
                    Lifetime::ThirtyDays,
                    8,
                    T0,
                )
                .unwrap()
        }

        fn record_file(&self, id: &str) -> PathBuf {
            self.store.links_dir().join(format!("{id}.json"))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn create_lists_gets_and_finds_by_drawing() {
        let f = Fixture::new();
        let rec = f.create();
        assert!(valid_id(&rec.id));
        assert_ne!(rec.secret, rec.owner_secret);
        assert_eq!(
            rec.access,
            AccessMode::ReadWrite,
            "new links start Can edit"
        );
        assert_eq!(rec.expires_unix_ms, T0 + 30 * DAY_MS);
        assert_eq!(rec.status(T0), LinkStatus::Active);

        let listing = f.store.list().unwrap();
        assert!(listing.invalid.is_empty());
        assert_eq!(listing.links.len(), 1);
        assert_eq!(f.store.get(&rec.id).unwrap().id, rec.id);

        let found = f.store.by_drawing(&f.drawing).unwrap();
        assert_eq!(found.len(), 1);
        let other = f.root.join("drawings").join("other.rune-canvas.json");
        fs::write(&other, b"{}").unwrap();
        assert!(f.store.by_drawing(&other).unwrap().is_empty());
    }

    #[test]
    fn create_refuses_bad_input_and_bad_ids_never_touch_files() {
        let f = Fixture::new();
        let folder = f.root.join("drawings");
        assert!(
            f.store
                .create(&folder, "", AccessMode::ReadWrite, Lifetime::OneDay, 8, T0)
                .is_err()
        );
        assert!(
            f.store
                .create(
                    &f.root.join("missing.json"),
                    "",
                    AccessMode::ReadWrite,
                    Lifetime::OneDay,
                    8,
                    T0
                )
                .is_err()
        );
        assert!(
            f.store
                .create(
                    &f.drawing,
                    "",
                    AccessMode::ReadWrite,
                    Lifetime::OneDay,
                    0,
                    T0
                )
                .is_err()
        );
        assert!(
            f.store
                .create(
                    &f.drawing,
                    "",
                    AccessMode::ReadWrite,
                    Lifetime::OneDay,
                    65,
                    T0
                )
                .is_err()
        );
        assert!(f.store.get("lnk_../../etc").is_err());
        assert!(f.store.revoke("../escape").is_err());
    }

    #[test]
    fn a_record_without_web_fields_is_browser_access_off_and_round_trips() {
        let f = Fixture::new();
        let rec = f.create();
        let text = std::fs::read_to_string(f.record_file(&rec.id)).unwrap();
        assert!(
            !text.contains("web_"),
            "a fresh record carries no web fields: {text}"
        );
        let without: serde_json::Value = serde_json::from_str(&text).unwrap();
        let read_back: LinkRecord = serde_json::from_value(without).unwrap();
        assert!(!read_back.web_enabled());
        assert_eq!(read_back.web_access, WebAccess::ViewOnly);
        assert_eq!(read_back.web_generation, 0);
        assert!(read_back.web_fragment().is_none());
    }

    #[test]
    fn enable_rotate_and_disable_web_rotate_the_independent_secret() {
        let f = Fixture::new();
        let rec = f.create();
        let native_secret = rec.secret;

        let enabled = f.store.enable_web(&rec.id, WebAccess::CanEdit).unwrap();
        assert!(enabled.web_enabled());
        assert_eq!(enabled.web_access, WebAccess::CanEdit);
        assert_eq!(enabled.web_generation, 1);
        assert_eq!(
            enabled.secret, native_secret,
            "the native secret is untouched"
        );
        let fragment = enabled.web_fragment().unwrap();
        assert!(
            fragment.starts_with(&format!("#v1.{}.", rec.id)),
            "{fragment}"
        );
        assert!(
            !format!("{enabled:?}").contains(&fragment),
            "debug redacts it"
        );

        let rotated = f.store.rotate_web(&rec.id).unwrap();
        assert_eq!(rotated.web_generation, 2);
        assert_ne!(rotated.web_secret, enabled.web_secret);
        assert_ne!(rotated.web_fragment(), enabled.web_fragment());

        // Re-enabling rotates too, and sets the ceiling.
        let reenabled = f.store.enable_web(&rec.id, WebAccess::ViewOnly).unwrap();
        assert_eq!(reenabled.web_generation, 3);
        assert_ne!(reenabled.web_secret, rotated.web_secret);
        assert_eq!(reenabled.web_access, WebAccess::ViewOnly);

        let disabled = f.store.disable_web(&rec.id).unwrap();
        assert!(!disabled.web_enabled());
        assert_eq!(disabled.web_generation, 4);
        assert_eq!(disabled.access, rec.access);
        assert!(
            f.store.rotate_web(&rec.id).is_err(),
            "nothing to rotate while off"
        );

        let ceiling = f.store.set_web_access(&rec.id, WebAccess::CanEdit).unwrap();
        assert_eq!(ceiling.web_access, WebAccess::CanEdit);
        assert_eq!(
            ceiling.web_generation, 4,
            "the ceiling alone is not a new credential"
        );
    }

    #[test]
    fn escalation_rotates_the_web_credential_and_downgrades_bump_the_edit_epoch() {
        let f = Fixture::new();
        let rec = f.create();
        let enabled = f.store.enable_web(&rec.id, WebAccess::ViewOnly).unwrap();
        let epoch0 = enabled.web_edit_epoch;
        let secret0 = enabled.web_secret;
        let generation0 = enabled.web_generation;

        // Raising the ceiling rotates the credential (fresh invitation required) …
        let raised = f.store.set_web_access(&rec.id, WebAccess::CanEdit).unwrap();
        assert_ne!(raised.web_secret, secret0);
        assert_eq!(raised.web_generation, generation0 + 1);
        assert!(raised.web_edit_epoch > epoch0);

        // … lowering it only revokes grants (epoch), keeping the credential.
        let lowered = f
            .store
            .set_web_access(&rec.id, WebAccess::ViewOnly)
            .unwrap();
        assert_eq!(lowered.web_secret, raised.web_secret);
        assert_eq!(lowered.web_generation, raised.web_generation);
        assert!(lowered.web_edit_epoch > raised.web_edit_epoch);

        // Room downgrade revokes; room re-raise with an edit ceiling rotates again.
        let room_ro = f.store.set_access(&rec.id, AccessMode::ReadOnly).unwrap();
        assert!(room_ro.web_edit_epoch > lowered.web_edit_epoch);
        let ceiling = f.store.set_web_access(&rec.id, WebAccess::CanEdit).unwrap();
        assert_ne!(ceiling.web_secret, room_ro.web_secret, "re-raise rotated");
        let room_rw = f.store.set_access(&rec.id, AccessMode::ReadWrite).unwrap();
        assert_ne!(
            room_rw.web_secret, ceiling.web_secret,
            "room re-raise rotated"
        );
        assert!(room_rw.web_edit_epoch > ceiling.web_edit_epoch);
    }

    #[test]
    fn label_falls_back_to_the_drawing_name() {
        let f = Fixture::new();
        let rec = f
            .store
            .create(
                &f.drawing,
                "   ",
                AccessMode::ReadOnly,
                Lifetime::SevenDays,
                2,
                T0,
            )
            .unwrap();
        assert_eq!(rec.label, "arch.rune-canvas");
        assert_eq!(rec.access, AccessMode::ReadOnly);
        assert_eq!(rec.lifetime_days, 7);
    }

    #[test]
    fn renew_moves_expiry_with_the_links_own_lifetime() {
        let f = Fixture::new();
        let rec = f
            .store
            .create(
                &f.drawing,
                "Short",
                AccessMode::ReadWrite,
                Lifetime::OneDay,
                8,
                T0,
            )
            .unwrap();
        let later = T0 + 10 * DAY_MS;
        let renewed = f.store.renew(&rec.id, later).unwrap();
        assert_eq!(renewed.expires_unix_ms, later + DAY_MS);
        assert_eq!(renewed.secret, rec.secret, "renew keeps the same link");
        assert_eq!(
            f.store.get(&rec.id).unwrap().expires_unix_ms,
            later + DAY_MS
        );
    }

    #[test]
    fn rotate_changes_the_secret_and_keeps_the_owner_secret() {
        let f = Fixture::new();
        let rec = f.create();
        let rotated = f.store.rotate(&rec.id).unwrap();
        assert_ne!(rotated.secret, rec.secret);
        assert_eq!(rotated.owner_secret, rec.owner_secret);
        assert_eq!(rotated.rotation, 1);
        assert_eq!(f.store.get(&rec.id).unwrap().rotation, 1);
    }

    #[test]
    fn setters_change_only_their_field() {
        let f = Fixture::new();
        let rec = f.create();
        f.store.set_access(&rec.id, AccessMode::ReadOnly).unwrap();
        f.store.set_label(&rec.id, "  Renamed\u{7}  ").unwrap();
        f.store.set_max_guests(&rec.id, 3).unwrap();
        let now = f.store.get(&rec.id).unwrap();
        assert_eq!(now.access, AccessMode::ReadOnly);
        assert_eq!(now.label, "Renamed");
        assert_eq!(now.max_guests, 3);
        assert_eq!(now.secret, rec.secret);
        assert!(f.store.set_max_guests(&rec.id, 0).is_err());
    }

    #[test]
    fn revoke_deletes_the_record_and_its_log() {
        let f = Fixture::new();
        let rec = f.create();
        let log = f.store.links_dir().join(format!("{}.log", rec.id));
        fs::write(&log, b"joined\n").unwrap();
        let record_file = f.record_file(&rec.id);
        assert!(record_file.exists());
        f.store.revoke(&rec.id).unwrap();
        assert!(!record_file.exists());
        assert!(!log.exists());
        assert!(f.store.get(&rec.id).is_err());
        assert!(
            f.store.revoke(&rec.id).is_err(),
            "a second revoke says it is gone"
        );
    }

    #[test]
    fn stop_all_pauses_every_active_link() {
        let f = Fixture::new();
        let a = f.create();
        let b = f.create();
        assert_eq!(f.store.stop_all().unwrap(), 2);
        for id in [&a.id, &b.id] {
            let rec = f.store.get(id).unwrap();
            assert_eq!(rec.state, LinkState::Paused);
            assert_eq!(rec.status(T0), LinkStatus::Paused);
        }
        assert_eq!(f.store.stop_all().unwrap(), 0, "already paused");
    }

    #[test]
    fn status_reports_expired_and_drawing_missing() {
        let f = Fixture::new();
        let rec = f.create();
        assert_eq!(rec.status(T0 + 30 * DAY_MS - 1), LinkStatus::Active);
        assert_eq!(rec.status(T0 + 30 * DAY_MS), LinkStatus::Expired);
        fs::remove_file(&f.drawing).unwrap();
        let rec = f.store.get(&rec.id).unwrap();
        assert_eq!(rec.status(T0), LinkStatus::DrawingMissing);
    }

    #[test]
    fn purge_waits_thirty_days_after_expiry() {
        let f = Fixture::new();
        let rec = f
            .store
            .create(
                &f.drawing,
                "Short",
                AccessMode::ReadOnly,
                Lifetime::OneDay,
                2,
                T0,
            )
            .unwrap();
        let expired = T0 + DAY_MS;
        assert!(
            f.store
                .purge_expired(expired + 29 * DAY_MS)
                .unwrap()
                .is_empty()
        );
        assert!(f.store.get(&rec.id).is_ok());
        assert_eq!(
            f.store.purge_expired(expired + 31 * DAY_MS).unwrap(),
            vec![rec.id.clone()]
        );
        assert!(f.store.get(&rec.id).is_err());
    }

    #[test]
    fn endpoint_key_is_stable_across_calls() {
        let f = Fixture::new();
        let a = f.store.endpoint_key().unwrap();
        let b = f.store.endpoint_key().unwrap();
        assert_eq!(a.public(), b.public());
    }

    #[test]
    fn secrets_match_is_exact() {
        assert!(secrets_match(&[1, 2, 3], &[1, 2, 3]));
        assert!(!secrets_match(&[1, 2, 3], &[1, 2, 4]));
        assert!(!secrets_match(&[1, 2, 3], &[1, 2]));
    }

    #[test]
    fn ticket_names_the_link_and_its_secret() {
        let f = Fixture::new();
        let rec = f.create();
        let key = f.store.endpoint_key().unwrap();
        let link = rec.ticket(key.public(), None);
        match super::super::JoinTicket::decode(&link).unwrap() {
            super::super::JoinTicket::Persistent(ticket) => {
                assert_eq!(ticket.link, rec.id);
                assert_eq!(ticket.secret, rec.secret);
                assert_eq!(ticket.endpoint, key.public());
            }
            other => panic!("expected a persistent link, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn unsafe_records_are_refused_and_reported() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let f = Fixture::new();
        let rec = f.create();
        let path = f.record_file(&rec.id);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(f.store.get(&rec.id).unwrap_err().contains("chmod 600"));
        let listing = f.store.list().unwrap();
        assert!(listing.links.is_empty());
        assert_eq!(listing.invalid.len(), 1);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(f.store.get(&rec.id).is_ok());

        let linked = f.store.links_dir().join("lnk_aaaaaaaaaaaa.json");
        symlink(&path, &linked).unwrap();
        assert!(
            f.store
                .get("lnk_aaaaaaaaaaaa")
                .unwrap_err()
                .contains("symbolic link")
        );

        let big = f.store.links_dir().join("lnk_bbbbbbbbbbbb.json");
        fs::write(&big, vec![b' '; 70 * 1024]).unwrap();
        fs::set_permissions(&big, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(f.store.get("lnk_bbbbbbbbbbbb").unwrap_err().contains("KiB"));

        let mode = fs::metadata(f.store.links_dir())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700, "the links folder is owner-only");
    }

    #[cfg(unix)]
    #[test]
    fn endpoint_key_file_is_owner_only_and_refused_when_open() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        f.store.endpoint_key().unwrap();
        let path = f.store.share_dir().join("endpoint.key");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(f.store.endpoint_key().is_err());
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    #[test]
    fn cli_parses_create_with_options() {
        let command = parse(&args(&[
            "create",
            "a.rune-canvas.json",
            "--label",
            "Review",
            "--view-only",
            "--lifetime",
            "7d",
            "--max-guests",
            "3",
        ]))
        .unwrap();
        assert_eq!(
            command,
            Command::Create {
                file: "a.rune-canvas.json".into(),
                label: Some("Review".into()),
                access: AccessMode::ReadOnly,
                lifetime: Lifetime::SevenDays,
                max_guests: 3,
            }
        );
    }

    #[test]
    fn cli_defaults_and_refusals() {
        assert_eq!(
            parse(&args(&["create", "a.json"])).unwrap(),
            Command::Create {
                file: "a.json".into(),
                label: None,
                access: AccessMode::ReadWrite,
                lifetime: Lifetime::ThirtyDays,
                max_guests: DEFAULT_MAX_GUESTS,
            }
        );
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["create"])).is_err());
        assert!(
            parse(&args(&["create", "a.json", "--lifetime", "never"]))
                .unwrap_err()
                .contains("1d, 7d or 30d")
        );
        assert!(parse(&args(&["create", "a.json", "--bogus"])).is_err());
        assert_eq!(
            parse(&args(&["list", "--json"])).unwrap(),
            Command::List { json: true }
        );
        assert_eq!(parse(&args(&["stop-all"])).unwrap(), Command::StopAll);
        assert!(parse(&args(&["stop-all", "now"])).is_err());
        assert!(parse(&args(&["revoke"])).is_err());
        assert!(parse(&args(&["frobnicate"])).is_err());
        assert_eq!(
            parse(&args(&["renew", "lnk_ab12cd34ef56"])).unwrap(),
            Command::Change {
                action: Action::Renew,
                id: "lnk_ab12cd34ef56".into()
            }
        );
    }

    /// Visual check only (run with CRTALO_HOME set to a sandbox): creates one persistent link on the drawing
    /// named by CRTALO_LINK_DRAWING, in the sandbox's own record store, for the Live connections snapshot.
    #[test]
    #[ignore]
    fn write_a_visual_check_link() {
        let drawing =
            PathBuf::from(std::env::var("CRTALO_LINK_DRAWING").expect("CRTALO_LINK_DRAWING"));
        let store = LinkStore::at(crate::paths::data_dir());
        store
            .create(
                &drawing,
                "Checkout link",
                AccessMode::ReadWrite,
                Lifetime::SevenDays,
                8,
                crate::collab::unix_now_ms(),
            )
            .expect("the sandbox link is created");
    }
}
