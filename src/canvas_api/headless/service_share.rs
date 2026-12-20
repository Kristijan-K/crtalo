//! The Live Share functions of the headless service: crtalo.share.create, list, link,
//! pause, resume, revoke and disable_web (docs/features/live-share.md).
//!
//! A chat reaches them only in a service-level run (the registry marks all but list as an outside
//! effect, so a drawing run refuses them) and only for a drawing it names by the service's own id:
//! there is no path, link-secret or owner control in any argument, and a link argument must name a
//! link of that drawing. Everything answers through the same ServiceHost the loopback share API
//! serves — this module adds no second implementation and no token or socket plumbing.
//!
//! Secrets discipline: only create and link return the native crtalo://join/ link or the web
//! URL, and only once, in that reply. list and the stop replies are built from the same fields the
//! HTTP listing shows — never a secret, a ticket or a web URL. Browser access is view-only by
//! construction (the domain has no editable variant), the native access defaults to view-only and
//! changes on a reused link are refused rather than applied, and publishing through a tunnel needs
//! this call's explicit tunnel: true on top of the service's configured provider.
use super::super::{Service, valid_id};
use super::persistence;
use crate::collab::AccessMode;
use crate::collab::links::{Lifetime, LinkState, LinkStatus, MAX_GUESTS_LIMIT};
use crate::collab::service_host::{
    LinkView, ServiceHost, access_name, parse_access, transport_name,
};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CREATE_USAGE: &str = "crtalo.share.create takes {id, access?, web?, tunnel?, lifetime?, label?, max_guests?, reuse?, wait_ms?}: crtalo.share.create({id: '<drawing>', web: true, tunnel: true})";
const LIST_USAGE: &str = "crtalo.share.list takes {id}: crtalo.share.list({id: '<drawing>'})";
const LINK_USAGE: &str = "crtalo.share.link takes {id, link?, wait_ms?}: crtalo.share.link({id: '<drawing>', wait_ms: 30000})";
const ONE_USAGE: &str =
    "takes {id, link?}: {id: '<drawing>', link: '<link id from share.create or share.list>'})";
const NO_HOST: &str = "Live Share links are not available in this service: it was started without a share host. Share from the Crtalo window (Share button) or with 'crtalo share create <file> --view-only' in a terminal.";
/// How long wait_ms may ask a tunnel to take to report ready (a provider attaches within 30 s).
const MAX_WAIT_MS: u64 = 120_000;

/// One crtalo.share.<fn> call. drawing is the drawing a drawing run is editing, when it is one:
/// even the read-only list may then name only that drawing.
pub(super) fn call(
    s: &Service,
    name: &str,
    args: &Value,
    drawing: Option<&str>,
) -> Result<Value, String> {
    match name {
        "share.create" => create(s, args, drawing),
        "share.list" => list(s, args, drawing),
        "share.link" => link(s, args, drawing),
        "share.pause" | "share.resume" | "share.revoke" | "share.disable_web" => {
            one(s, name, args, drawing)
        }
        other => Err(format!("crtalo.{other} is not a share function")),
    }
}

/// The share host and the runtime its tasks live on. Without either, the service was not started
/// with one (a test service), and every share function refuses with that reason.
fn host(s: &Service) -> Result<(Arc<ServiceHost>, tokio::runtime::Handle), String> {
    match (&s.share, &s.share_handle) {
        (Some(host), Some(handle)) => Ok((Arc::clone(host), handle.clone())),
        _ => Err(NO_HOST.into()),
    }
}

fn only(map: &Map<String, Value>, allowed: &[&str], who: &str, usage: &str) -> Result<(), String> {
    match map.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("{who} does not take '{key}': {usage}")),
        None => Ok(()),
    }
}

/// A string argument, treating a JSON null as absent (the placeholder convention).
fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn present(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_some_and(|v| !v.is_null())
}

fn boolean(map: &Map<String, Value>, key: &str, who: &str, usage: &str) -> Result<bool, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(format!("{who}: '{key}' is true or false: {usage}")),
    }
}

fn wait_ms(map: &Map<String, Value>, who: &str, usage: &str) -> Result<u64, String> {
    match map.get("wait_ms") {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(n)) => match n.as_u64() {
            Some(ms) if ms <= MAX_WAIT_MS => Ok(ms),
            _ => Err(format!(
                "{who}: 'wait_ms' is a whole number of milliseconds up to {MAX_WAIT_MS}: {usage}"
            )),
        },
        Some(_) => Err(format!("{who}: 'wait_ms' is a number: {usage}")),
    }
}

/// The drawing named by id, as the canonical path its links are stored under. The id is the
/// service's own: no path argument exists, and an unknown or unsaved drawing is refused here,
/// before anything is created.
fn drawing(
    s: &Service,
    map: &Map<String, Value>,
    who: &str,
    usage: &str,
    run_drawing: Option<&str>,
) -> Result<(String, PathBuf), String> {
    let id = text(map, "id").ok_or(usage)?;
    if !valid_id(id) {
        return Err(format!(
            "{who}: 'id' is a drawing id: crtalo.list shows them"
        ));
    }
    if let Some(own) = run_drawing
        && own != id
    {
        return Err(format!(
            "{who} in this drawing's run may name only its own drawing ({own}), not {id}: run it in a service-level script (no id)"
        ));
    }
    let dir = persistence::dir(s, id).map_err(|e| {
        if e == "Unknown drawing" {
            format!("Unknown drawing id {id:?}: crtalo.list shows the drawings")
        } else {
            e
        }
    })?;
    let path = persistence::document_path(&dir);
    let canonical = std::fs::canonicalize(&path).map_err(|_| {
        format!(
            "Drawing {id} is not saved yet: a share link needs the saved drawing file. Finish the drawing run (it saves), then share it."
        )
    })?;
    Ok((id.to_owned(), canonical))
}

/// crtalo.share.create({id, access?, web?, tunnel?, lifetime?, label?, max_guests?, reuse?, wait_ms?}):
/// creates a persistent link for the saved drawing — or, with the default reuse: true, answers the
/// drawing's one active link instead of making a second. Browser access (web) is always view-only;
/// tunnel: true (with web) publishes it through the configured provider. The reply carries the
/// native link and, when concrete, the web URL; with wait_ms it first polls until a tunnel reports
/// ready (retrying a failed attach), so the web URL it answers is one a guest can open.
fn create(s: &Service, args: &Value, run_drawing: Option<&str>) -> Result<Value, String> {
    let who = "crtalo.share.create";
    let map = args.as_object().ok_or(CREATE_USAGE)?;
    only(
        map,
        &[
            "id",
            "access",
            "web",
            "tunnel",
            "lifetime",
            "label",
            "max_guests",
            "reuse",
            "wait_ms",
        ],
        who,
        CREATE_USAGE,
    )?;
    let (drawing_id, path) = drawing(s, map, who, CREATE_USAGE, run_drawing)?;
    let access_given = present(map, "access");
    let access = match text(map, "access") {
        Some(word) => parse_access(word)?,
        None => AccessMode::ReadOnly,
    };
    let web = boolean(map, "web", who, CREATE_USAGE)?;
    let tunnel = boolean(map, "tunnel", who, CREATE_USAGE)?;
    if tunnel && !web {
        return Err(format!(
            "{who}: 'tunnel: true' publishes the browser link, so it needs 'web: true' too: {CREATE_USAGE}"
        ));
    }
    let reuse = if present(map, "reuse") {
        boolean(map, "reuse", who, CREATE_USAGE)?
    } else {
        true
    };
    let lifetime = match text(map, "lifetime") {
        Some(word) => Lifetime::parse(word)?,
        None => Lifetime::default(),
    };
    let label = text(map, "label").unwrap_or("").to_owned();
    let max_guests = match map.get("max_guests") {
        None | Some(Value::Null) => crate::collab::links::DEFAULT_MAX_GUESTS,
        Some(Value::Number(n)) => u32::try_from(n.as_u64().unwrap_or(0))
            .ok()
            .filter(|n| (1..=MAX_GUESTS_LIMIT).contains(n))
            .ok_or_else(|| {
                format!("{who}: 'max_guests' is a whole number between 1 and {MAX_GUESTS_LIMIT}")
            })?,
        Some(_) => return Err(format!("{who}: 'max_guests' is a whole number")),
    };
    let wait = wait_ms(map, who, CREATE_USAGE)?;
    let (host, handle) = host(s)?;
    let drawing_for_errors = drawing_id.clone();
    let outcome = handle.block_on(async move {
        let views = host.views_for_drawing(&path)?;
        let active: Vec<&LinkView> = views
            .iter()
            .filter(|v| v.status == LinkStatus::Active)
            .collect();
        let mut reused = false;
        let link_id = if reuse && !active.is_empty() {
            if active.len() > 1 {
                let ids: Vec<&str> = active.iter().map(|v| v.record.id.as_str()).collect();
                return Err(format!(
                    "No share link was created. This drawing already has {} active share links ({}); revoke the extras first, or manage them in File, Live connections. crtalo.share.list({{id: '{drawing_for_errors}'}}) names them and crtalo.share.revoke({{id: '{drawing_for_errors}', link: '<a link id>'}}) revokes one.",
                    active.len(),
                    ids.join(", ")
                ));
            }
            let only = active[0];
            if only.record.access != access {
                let have = access_name(only.record.access);
                let want = access_name(access);
                let asked = if access_given {
                    "reusing a link never changes who may edit"
                } else {
                    "the default here is view-only, and reusing a link never changes who may edit"
                };
                return Err(format!(
                    "This drawing's active share link ({}) is {have}, not {want}: {asked}. To change it, revoke that link first (crtalo.share.revoke({{id: '{drawing_for_errors}', link: '{}'}})), then create a new one as {want}.",
                    only.record.id, only.record.id
                ));
            }
            reused = true;
            let id = only.record.id.clone();
            if web && !only.record.web_enabled() {
                host.enable_web(&id).await?;
            }
            if tunnel {
                host.set_web_tunnel(&id, true).await?;
            }
            id
        } else {
            let record = host
                .create(&path, &label, access, lifetime, max_guests)
                .await?;
            let id = record.id;
            if web {
                host.enable_web(&id).await?;
            }
            if tunnel {
                host.set_web_tunnel(&id, true).await?;
            }
            id
        };
        Ok::<(String, bool), String>((link_id, reused))
    })?;
    let (link_id, reused) = outcome;
    let view = wait_ready(s, &link_id, wait)?;
    reply(s, &view, &drawing_id, true, Some(reused))
}

/// crtalo.share.list({id}): the drawing's links, metadata only. No link, web URL or secret ever
/// appears here, so a list can be shown to anyone.
fn list(s: &Service, args: &Value, run_drawing: Option<&str>) -> Result<Value, String> {
    let who = "crtalo.share.list";
    let map = args.as_object().ok_or(LIST_USAGE)?;
    only(map, &["id"], who, LIST_USAGE)?;
    let (drawing_id, path) = drawing(s, map, who, LIST_USAGE, run_drawing)?;
    let (host, _) = host(s)?;
    let views = host.views_for_drawing(&path)?;
    let links: Result<Vec<Value>, String> = views
        .iter()
        .map(|view| reply(s, view, &drawing_id, false, None))
        .collect();
    Ok(json!({"drawing_id": drawing_id, "links": links?}))
}

/// crtalo.share.link({id, link?, wait_ms?}): retrieves one existing link of the drawing — the
/// native link and the web URL when it is concrete. With wait_ms it polls (retrying a failed
/// tunnel attach through the host's refresh) until the tunnel reports ready.
fn link(s: &Service, args: &Value, run_drawing: Option<&str>) -> Result<Value, String> {
    let who = "crtalo.share.link";
    let map = args.as_object().ok_or(LINK_USAGE)?;
    only(map, &["id", "link", "wait_ms"], who, LINK_USAGE)?;
    let (drawing_id, path) = drawing(s, map, who, LINK_USAGE, run_drawing)?;
    let wait = wait_ms(map, who, LINK_USAGE)?;
    let (host, _) = host(s)?;
    let views = host.views_for_drawing(&path)?;
    let view = pick_link(&views, text(map, "link"), &drawing_id)?;
    let id = view.record.id.clone();
    let view = wait_ready(s, &id, wait)?;
    reply(s, &view, &drawing_id, true, None)
}

/// crtalo.share.pause|resume|revoke|disable_web({id, link?}): the stop controls. Each names one
/// link of the drawing — by link, or by being the drawing's one link in the state the verb needs;
/// anything ambiguous is refused with the ids, never guessed.
fn one(s: &Service, name: &str, args: &Value, run_drawing: Option<&str>) -> Result<Value, String> {
    let who = format!("crtalo.{name}");
    let usage = format!("{who} {ONE_USAGE}");
    let map = args.as_object().ok_or_else(|| usage.clone())?;
    only(map, &["id", "link"], &who, &usage)?;
    let (drawing_id, path) = drawing(s, map, &who, &usage, run_drawing)?;
    let (host, handle) = host(s)?;
    let views = host.views_for_drawing(&path)?;
    let (desc, choose): (&str, fn(&LinkView) -> bool) = match name {
        "share.pause" => ("active", |v| v.status == LinkStatus::Active),
        "share.resume" => ("paused", |v| v.status == LinkStatus::Paused),
        "share.disable_web" => ("web-enabled", |v| v.record.web_enabled()),
        _ => ("", |_| true),
    };
    let id = pick(&views, text(map, "link"), desc, choose, &drawing_id)?
        .record
        .id
        .clone();
    let host_op = Arc::clone(&host);
    let id_op = id.clone();
    if name == "share.revoke" {
        handle.block_on(async move { host_op.revoke(&id_op).await })?;
        return Ok(json!({"revoked": id, "drawing_id": drawing_id}));
    }
    handle.block_on(async move {
        match name {
            "share.pause" => host_op.pause(&id_op).await,
            "share.resume" => host_op.resume(&id_op).await,
            _ => host_op.disable_web(&id_op).await,
        }
    })?;
    let view = host.view(&id)?;
    reply(s, &view, &drawing_id, false, None)
}

/// The one link a retrieval names: the link argument (which must be one of this drawing's), else
/// the single active link, else the single link of any state.
fn pick_link<'a>(
    views: &'a [LinkView],
    link: Option<&str>,
    drawing_id: &str,
) -> Result<&'a LinkView, String> {
    if let Some(want) = link {
        return views
            .iter()
            .find(|v| v.record.id == want)
            .ok_or_else(|| {
                format!(
                    "No share link {want} for this drawing. crtalo.share.list({{id: '{drawing_id}'}}) names its links."
                )
            });
    }
    let active: Vec<&LinkView> = views
        .iter()
        .filter(|v| v.status == LinkStatus::Active)
        .collect();
    if active.len() == 1 {
        return Ok(active[0]);
    }
    if views.len() == 1 {
        return Ok(&views[0]);
    }
    if views.is_empty() {
        return Err(format!(
            "This drawing has no share link yet. Create one with crtalo.share.create({{id: '{drawing_id}'}})."
        ));
    }
    let ids: Vec<&str> = views.iter().map(|v| v.record.id.as_str()).collect();
    Err(format!(
        "This drawing has {} share links ({}); name the one you mean with 'link'.",
        views.len(),
        ids.join(", ")
    ))
}

/// The one link a stop verb names: the link argument, else the drawing's one link in the state
/// the verb needs. Several candidates, or none, is a refusal listing what there is.
fn pick<'a>(
    views: &'a [LinkView],
    link: Option<&str>,
    desc: &str,
    choose: fn(&LinkView) -> bool,
    drawing_id: &str,
) -> Result<&'a LinkView, String> {
    if let Some(want) = link {
        return views
            .iter()
            .find(|v| v.record.id == want)
            .ok_or_else(|| {
                format!(
                    "No share link {want} for this drawing. crtalo.share.list({{id: '{drawing_id}'}}) names its links."
                )
            });
    }
    let matching: Vec<&LinkView> = views.iter().filter(|v| choose(v)).collect();
    match matching.as_slice() {
        [only] => Ok(only),
        [] => Err(format!(
            "This drawing has no {desc} share link to name here. crtalo.share.list({{id: '{drawing_id}'}}) shows its links."
        )),
        many => {
            let ids: Vec<&str> = many.iter().map(|v| v.record.id.as_str()).collect();
            Err(format!(
                "This drawing has {} {desc} share links ({}); name the one you mean with 'link'.",
                many.len(),
                ids.join(", ")
            ))
        }
    }
}

/// The link's view after the tunnel had its chance to become ready: the current view at once, or,
/// while wait_ms lasts, a poll that refreshes the host each round (a failed attach is retried by
/// the next refresh) until the web address is ready or the wait ends. The view is answered either
/// way — a tunnel that never came up reports unavailable, never a made-up address.
fn wait_ready(s: &Service, link_id: &str, wait: u64) -> Result<LinkView, String> {
    let (host, handle) = host(s)?;
    let id = link_id.to_owned();
    handle.block_on(async move {
        let deadline = Instant::now() + Duration::from_millis(wait);
        loop {
            let view = host.view(&id)?;
            if web_ready(&host, &view) || Instant::now() >= deadline {
                return Ok(view);
            }
            host.refresh().await?;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
}

/// Whether a guest could open this link's web address now — or whether polling cannot make
/// progress (disabled, paused/expired/missing drawing, or tunnel permanently unavailable).
fn web_ready(host: &ServiceHost, view: &LinkView) -> bool {
    let record = &view.record;
    if !record.web_enabled() || view.status != LinkStatus::Active {
        return true;
    }
    if record.web_tunnel {
        view.web_status == "ready"
            || (view.web_status == "unavailable" && host.tunnel_block_reason().is_some())
    } else {
        web_url(host, view).is_some()
    }
}

/// The concrete web URL for a secret-bearing reply, or None while there is none a guest could
/// open (a tunnel still starting or unavailable answers no relative placeholder).
fn web_url(host: &ServiceHost, view: &LinkView) -> Option<String> {
    let record = &view.record;
    if !record.web_enabled() {
        return None;
    }
    if record.web_tunnel && view.web_status != "ready" {
        return None;
    }
    let url = host.web_url(record);
    (url.starts_with("http://") || url.starts_with("https://")).then_some(url)
}

/// One link as JSON. With secrets, the native link and the concrete web URL (or null) join the
/// metadata — the only fields of any share reply that carry a credential, answered here alone.
/// Without them the shape is the HTTP listing's, minus the drawing path.
fn reply(
    s: &Service,
    view: &LinkView,
    drawing_id: &str,
    secrets: bool,
    reused: Option<bool>,
) -> Result<Value, String> {
    let (host, _) = host(s)?;
    let r = &view.record;
    let mut out = json!({
        "link_id": r.id,
        "drawing_id": drawing_id,
        "label": r.label,
        "access": access_name(r.access),
        "state": match r.state { LinkState::Active => "active", LinkState::Paused => "paused" },
        "status": view.status.label(),
        "web_enabled": r.web_enabled(),
        "web_access": r.web_access.word(),
        "web_tunnel": r.web_tunnel,
        "web_status": view.web_status,
        "web_origin": view.web_origin,
        "created_unix_ms": r.created_unix_ms,
        "expires_unix_ms": r.expires_unix_ms,
        "lifetime_days": r.lifetime_days,
        "max_guests": r.max_guests,
        "last_join_unix_ms": r.last_join_unix_ms,
        "rotation": r.rotation,
        "participants": view.participants.iter().map(|p| json!({
            "id": p.id,
            "name": p.name,
            "transport": if p.web { "web" } else { transport_name(p.transport) },
            "web": p.web,
            "owner": p.owner,
        })).collect::<Vec<_>>(),
    });
    if let Some(reused) = reused {
        out["reused"] = json!(reused);
    }
    if secrets {
        out["link"] = json!(host.ticket(r)?);
        let url = web_url(&host, view);
        if r.web_enabled() && r.web_tunnel && url.is_none() {
            let hint = match host.tunnel_block_reason() {
                Some("provider_off") => {
                    "Tunnel publishing is turned off on this service (CRTALO_WEB_PROVIDER=off), so there is no public web address. The native link above works; restart the service without CRTALO_WEB_PROVIDER=off to publish."
                }
                Some("build_missing") => {
                    "No browser viewer build is installed on this service, so the web link is not published. Build or install the viewer (or set CRTALO_WEB_DIR); the native link above works meanwhile."
                }
                Some("torn_down") => {
                    "The tunnel profile was torn down, so the web link is not published until explicitly republished. The native link above works meanwhile."
                }
                _ => {
                    "The tunnel is not ready yet, so there is no web address to give out. Retrieve it later with crtalo.share.link({id, link, wait_ms}) once web_status is ready; the native link above works meanwhile."
                }
            };
            out["hint"] = json!(hint);
        }
        out["web_url"] = url.map_or(Value::Null, Value::String);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collab::links::{LinkRecord, WebAccess};

    fn view(id: &str, status: LinkStatus) -> LinkView {
        let record = LinkRecord {
            id: id.to_owned(),
            label: String::new(),
            drawing: "/tmp/drawing.rune-canvas.json".into(),
            secret: [0; 32],
            owner_secret: [0; 32],
            access: AccessMode::ReadOnly,
            state: LinkState::Active,
            created_unix_ms: 1,
            expires_unix_ms: 2,
            max_guests: 8,
            last_join_unix_ms: None,
            rotation: 0,
            lifetime_days: 30,
            web_secret: None,
            web_access: WebAccess::ViewOnly,
            web_generation: 0,
            web_tunnel: false,
            web_edit_epoch: 0,
        };
        LinkView {
            record,
            status,
            participants: Vec::new(),
            web_listener: None,
            web_status: "off".into(),
            web_origin: None,
        }
    }

    #[test]
    fn pick_refuses_ambiguity_and_foreign_links() {
        let views = vec![
            view("lnk_a", LinkStatus::Active),
            view("lnk_b", LinkStatus::Active),
        ];
        let active = |v: &LinkView| v.status == LinkStatus::Active;
        let err = pick(&views, None, "active", active, "d1").unwrap_err();
        assert!(err.contains("lnk_a") && err.contains("lnk_b"), "{err}");
        let named = pick(&views, Some("lnk_b"), "active", active, "d1").unwrap();
        assert_eq!(named.record.id, "lnk_b");
        let foreign = pick(&views, Some("lnk_elsewhere"), "active", active, "d1").unwrap_err();
        assert!(foreign.contains("No share link"), "{foreign}");
    }
}
