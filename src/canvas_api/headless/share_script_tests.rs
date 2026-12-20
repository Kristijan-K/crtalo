//! Service-level tests of crtalo.share.* (docs/features/live-share.md): a chat creates, retrieves,
//! polls and stops Live Share links for a saved drawing by its id, through the script tool on both
//! engines. Everything is isolated: the share store, leases and drawing jobs live in one temp root,
//! the tunnel is the fake provider (a https origin that never leaves loopback), and no real share
//! is published. The host is the real ServiceHost the loopback API serves.
use super::super::{Service, tool_call};
use crate::canvas_api::{script, script_ts};
use crate::collab::links::LinkStore;
use crate::collab::service_host::ServiceHost;
use crate::collab::web_provider::FakeProvider;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::AtomicUsize};
use std::time::{Duration, Instant};
use uuid::Uuid;

struct Fixture {
    root: PathBuf,
    service: Service,
    runtime: Option<tokio::runtime::Runtime>,
    host: Option<Arc<ServiceHost>>,
    fake: Option<Arc<FakeProvider>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let (Some(runtime), Some(host)) = (&self.runtime, &self.host) {
            let host = Arc::clone(host);
            runtime.block_on(async move {
                host.stop(Duration::from_secs(3)).await;
            });
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn fixture(with_host: bool, with_fake: bool) -> Fixture {
    let root =
        std::env::temp_dir().join(format!("crtalo-share-script-{}", Uuid::new_v4().simple()));
    let jobs = root.join("jobs");
    fs::create_dir_all(&jobs).unwrap();
    let jobs = fs::canonicalize(&jobs).unwrap();
    let (runtime, host, fake, share, share_handle) = if with_host {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .unwrap();
        let host = ServiceHost::new(
            LinkStore::at(root.join("share-data")),
            crate::file_lease::Registry::at(root.join("leases")),
            Arc::default(),
        );
        let fake = with_fake.then(|| {
            let fake = Arc::new(FakeProvider::new(root.join("provider")));
            host.set_provider_for_test(fake.clone());
            fake
        });
        // A minimal browser build, so tunnel publishing has assets to expose. The
        // provider kind is OpenTunnel only when the fake was injected (it wins over
        // the built provider); a bare host stays explicitly off and must not build
        // the real provider.
        let build = root.join("share-web-build");
        fs::create_dir_all(&build).unwrap();
        fs::write(build.join("index.html"), "<html>shell</html>").unwrap();
        fs::write(build.join("app-1234abcd.wasm"), b"wasm").unwrap();
        let provider = if with_fake {
            crate::collab::web_provider::ProviderKind::OpenTunnel
        } else {
            crate::collab::web_provider::ProviderKind::Off
        };
        runtime.block_on(async {
            host.set_web_config(crate::collab::web::WebConfig {
                static_dir: Some(build),
                provider,
                ..Default::default()
            })
            .await
            .unwrap();
            host.start().await.unwrap();
        });
        let handle = runtime.handle().clone();
        (
            Some(runtime),
            Some(Arc::clone(&host)),
            fake,
            Some(host),
            Some(handle),
        )
    } else {
        (None, None, None, None, None)
    };
    let service = Service {
        token: Arc::new(String::new()),
        root: Arc::new(jobs),
        active: Arc::new(AtomicUsize::new(0)),
        prompt_lock: Arc::new(Mutex::new(())),
        prompt_client: Arc::new(Mutex::new(None)),
        catalogue_lock: Arc::new(Mutex::new(())),
        drawing_locks: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live: Arc::new(Mutex::new(std::collections::HashMap::new())),
        live_directory: Arc::new(root.join("live")),
        import_root: None,
        leases: crate::file_lease::Registry::at(root.join("leases")),
        share,
        share_handle,
    };
    Fixture {
        root,
        service,
        runtime,
        host,
        fake,
    }
}

fn body_of(reply: &Value) -> Value {
    let text = reply["content"][0]["text"].as_str().unwrap_or("null");
    serde_json::from_str(text).unwrap_or_else(|_| json!(text))
}

fn script(s: &Service, arguments: Value) -> (Value, bool) {
    let started = Instant::now();
    loop {
        let reply = tool_call(
            s,
            &json!({"name": "script", "arguments": arguments}),
            "share-script-test",
        );
        let body = body_of(&reply);
        if body.to_string().contains("script workers are busy")
            && started.elapsed() < Duration::from_secs(60)
        {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        return (body, reply["isError"] == true);
    }
}

fn value_of(s: &Service, code: &str) -> Value {
    let (answer, error) = script(s, json!({"code": code}));
    assert!(!error && answer["ok"] == true, "{code}: {answer}");
    answer["value"].clone()
}

fn failed(s: &Service, code: &str) -> String {
    let (answer, error) = script(s, json!({"code": code}));
    assert!(
        error || answer["ok"] != true,
        "{code} should have failed: {answer}"
    );
    answer.to_string()
}

fn engines() -> Vec<&'static str> {
    let mut names = vec!["rust"];
    if script_ts::runtime().is_some() {
        names.push("ts");
    }
    names
}

fn on_each_engine(body: impl Fn(&str)) {
    script::force_enabled(Some(true));
    for engine in engines() {
        script::force_engine(Some(engine));
        body(engine);
    }
    script::force_engine(None);
    script::force_enabled(None);
}

fn open_drawing(s: &Service, title: &str) -> (String, u64) {
    let opened = value_of(
        s,
        &format!("return crtalo.open({{title: '{title}', size: [800, 600]}})"),
    );
    (
        opened["id"].as_str().unwrap().to_owned(),
        opened["revision"].as_u64().unwrap_or(0),
    )
}

#[test]
fn create_defaults_to_view_only_reuses_one_link_and_list_shows_no_secrets() {
    on_each_engine(|engine| {
        let f = fixture(true, true);
        let (id, _) = open_drawing(&f.service, "Defaults");
        let made = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}'}})"),
        );
        assert_eq!(made["access"], "view_only", "{engine}: {made}");
        assert_eq!(made["reused"], false, "{engine}: {made}");
        assert_eq!(made["web_enabled"], false, "{engine}: {made}");
        assert_eq!(made["web_url"], Value::Null, "{engine}: {made}");
        let native = made["link"].as_str().unwrap().to_owned();
        assert!(native.starts_with("crtalo://join/"), "{engine}: {native}");
        // A retry of the same request answers the same link; no second link is made.
        let again = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}'}})"),
        );
        assert_eq!(again["reused"], true, "{engine}: {again}");
        assert_eq!(again["link_id"], made["link_id"], "{engine}");
        assert_eq!(again["link"], native, "{engine}");
        let stored = f.host.as_ref().unwrap().store().list().unwrap();
        assert_eq!(stored.links.len(), 1, "{engine}");
        assert_eq!(
            stored.links[0].access,
            crate::collab::AccessMode::ReadOnly,
            "{engine}: the stored access is view-only"
        );
        // The list carries neither credential.
        let listed = value_of(
            &f.service,
            &format!("return crtalo.share.list({{id: '{id}'}})"),
        );
        let links = listed["links"].as_array().unwrap();
        assert_eq!(links.len(), 1, "{engine}: {listed}");
        assert!(links[0].get("link").is_none(), "{engine}: {listed}");
        assert!(links[0].get("web_url").is_none(), "{engine}: {listed}");
        let text = listed.to_string();
        assert!(
            !text.contains(&native),
            "{engine}: no native link in a list"
        );
    });
}

#[test]
fn editable_access_needs_an_explicit_word_and_is_never_changed_on_reuse() {
    on_each_engine(|engine| {
        let f = fixture(true, true);
        let (id, _) = open_drawing(&f.service, "Access");
        let made = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', access: 'can_edit'}})"),
        );
        assert_eq!(made["access"], "can_edit", "{engine}: {made}");
        // The default (view-only) must not silently reuse an editable link.
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}'}})"),
        );
        assert!(
            refused.contains("can_edit") && refused.contains("view-only"),
            "{engine}: {refused}"
        );
        // Nor may an explicit different word change the reused link's access.
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', access: 'view_only'}})"),
        );
        assert!(refused.contains("never changes"), "{engine}: {refused}");
        let listed = value_of(
            &f.service,
            &format!("return crtalo.share.list({{id: '{id}'}})"),
        );
        assert_eq!(listed["links"][0]["access"], "can_edit", "{engine}");
    });
}

#[test]
fn web_and_tunnel_create_a_ready_view_only_link_that_retrieval_answers_again() {
    on_each_engine(|engine| {
        let f = fixture(true, true);
        let (id, _) = open_drawing(&f.service, "Web");
        let made = value_of(
            &f.service,
            &format!(
                "return crtalo.share.create({{id: '{id}', web: true, tunnel: true, wait_ms: 10000}})"
            ),
        );
        assert_eq!(made["web_access"], "view_only", "{engine}: {made}");
        assert_eq!(made["web_tunnel"], true, "{engine}: {made}");
        assert_eq!(made["web_status"], "ready", "{engine}: {made}");
        let url = made["web_url"].as_str().unwrap().to_owned();
        let link_id = made["link_id"].as_str().unwrap().to_owned();
        assert!(
            url.starts_with("https://") && url.contains(&format!("#v1.{link_id}.")),
            "{engine}: {url}"
        );
        let secret_part = url.rsplit('.').next().unwrap().to_owned();
        // Retrieval answers the same ready addresses; a reused create does not rotate them.
        let got = value_of(
            &f.service,
            &format!("return crtalo.share.link({{id: '{id}', link: '{link_id}', wait_ms: 10000}})"),
        );
        assert_eq!(got["web_url"], url, "{engine}: {got}");
        assert_eq!(got["link"], made["link"], "{engine}");
        let again = value_of(
            &f.service,
            &format!(
                "return crtalo.share.create({{id: '{id}', web: true, tunnel: true, wait_ms: 10000}})"
            ),
        );
        assert_eq!(again["web_url"], url, "{engine}: reuse must not rotate");
        // Lists show that browser access is on, never the secret or the URL.
        let listed = value_of(
            &f.service,
            &format!("return crtalo.share.list({{id: '{id}'}})"),
        );
        assert_eq!(listed["links"][0]["web_enabled"], true, "{engine}");
        let text = listed.to_string();
        assert!(
            !text.contains(&secret_part),
            "{engine}: no web secret in a list"
        );
        assert!(!text.contains(&url), "{engine}: no web URL in a list");
        // Turning browser access off leaves the native link working.
        let off = value_of(
            &f.service,
            &format!("return crtalo.share.disable_web({{id: '{id}'}})"),
        );
        assert_eq!(off["web_enabled"], false, "{engine}: {off}");
        let got = value_of(
            &f.service,
            &format!("return crtalo.share.link({{id: '{id}'}})"),
        );
        assert_eq!(got["web_url"], Value::Null, "{engine}: {got}");
        assert_eq!(got["link"], made["link"], "{engine}");
    });
}

#[test]
fn a_tunnel_that_never_attaches_reports_unavailable_and_a_failed_attach_is_retried() {
    on_each_engine(|engine| {
        // No provider configured: no public address is invented, and the native link still works.
        let bare = fixture(true, false);
        let (id, _) = open_drawing(&bare.service, "No tunnel");
        let made = value_of(
            &bare.service,
            &format!(
                "return crtalo.share.create({{id: '{id}', web: true, tunnel: true, wait_ms: 300}})"
            ),
        );
        assert_eq!(made["web_status"], "unavailable", "{engine}: {made}");
        assert_eq!(made["web_url"], Value::Null, "{engine}: {made}");
        assert!(
            made["link"].as_str().unwrap().starts_with("crtalo://join/"),
            "{engine}"
        );
        let got = value_of(
            &bare.service,
            &format!("return crtalo.share.link({{id: '{id}', wait_ms: 300}})"),
        );
        assert_eq!(got["web_status"], "unavailable", "{engine}: {got}");
        assert_eq!(got["web_url"], Value::Null, "{engine}: {got}");

        // The fake provider fails its first attach; the wait in create retries through refresh
        // and answers the ready address instead of the failure.
        let flaky = fixture(true, true);
        flaky.fake.as_ref().unwrap().fail_next_starts(1);
        let (id, _) = open_drawing(&flaky.service, "Flaky tunnel");
        let made = value_of(
            &flaky.service,
            &format!(
                "return crtalo.share.create({{id: '{id}', web: true, tunnel: true, wait_ms: 10000}})"
            ),
        );
        assert_eq!(made["web_status"], "ready", "{engine}: {made}");
        assert!(
            made["web_url"].as_str().unwrap().starts_with("https://"),
            "{engine}: {made}"
        );
        assert!(
            flaky.fake.as_ref().unwrap().starts() >= 2,
            "{engine}: the failed attach was retried"
        );
    });
}

#[test]
fn web_without_tunnel_provisions_nothing_and_missing_assets_publish_safely() {
    on_each_engine(|engine| {
        let f = fixture(true, true);
        // web:true alone is loopback-only: the provider is never started and no
        // profile is provisioned, while the native link works as always.
        let (id, _) = open_drawing(&f.service, "Loopback only");
        let made = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', web: true}})"),
        );
        assert_eq!(made["web_enabled"], true, "{engine}: {made}");
        assert_eq!(made["web_tunnel"], false, "{engine}: {made}");
        assert_eq!(made["web_status"], "loopback", "{engine}: {made}");
        assert!(
            made["web_url"]
                .as_str()
                .unwrap()
                .starts_with("http://127.0.0.1"),
            "{engine}: loopback URL keeps working: {made}"
        );
        assert_eq!(
            f.fake.as_ref().unwrap().starts(),
            0,
            "{engine}: no attachment without tunnel:true"
        );
        assert!(
            !f.root.join("provider/hostname").exists(),
            "{engine}: no profile provisioned without tunnel:true"
        );

        // Assets unavailable: drop the browser build, then ask for a tunnel. The
        // reply is a safe unavailable with the native link intact — no origin is
        // invented and still nothing is provisioned.
        let host = Arc::clone(f.host.as_ref().unwrap());
        f.runtime.as_ref().unwrap().block_on(async {
            host.set_web_config(crate::collab::web::WebConfig {
                static_dir: None,
                provider: crate::collab::web_provider::ProviderKind::OpenTunnel,
                ..Default::default()
            })
            .await
            .unwrap();
        });
        let (id2, _) = open_drawing(&f.service, "No build");
        let made = value_of(
            &f.service,
            &format!(
                "return crtalo.share.create({{id: '{id2}', web: true, tunnel: true, wait_ms: 300}})"
            ),
        );
        assert_eq!(made["web_status"], "unavailable", "{engine}: {made}");
        assert_eq!(made["web_url"], Value::Null, "{engine}: {made}");
        assert!(
            made["link"].as_str().unwrap().starts_with("crtalo://join/"),
            "{engine}: native link unaffected: {made}"
        );
        assert_eq!(
            f.fake.as_ref().unwrap().starts(),
            0,
            "{engine}: missing assets provision nothing"
        );
        assert!(
            !f.root.join("provider/hostname").exists(),
            "{engine}: missing assets create no profile"
        );
    });
}

#[test]
fn bad_requests_create_nothing_and_foreign_links_are_refused() {
    on_each_engine(|engine| {
        let f = fixture(true, true);
        let (id, _) = open_drawing(&f.service, "Guarded");
        let count = |s: &Service, drawing: &str| {
            value_of(
                s,
                &format!("return crtalo.share.list({{id: '{drawing}'}}).links.length"),
            )
            .as_u64()
            .unwrap()
        };
        let unknown = Uuid::new_v4().simple().to_string();
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.create({{id: '{unknown}'}})"),
        );
        assert!(
            refused.contains("Unknown drawing id"),
            "{engine}: {refused}"
        );
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', tunnel: true}})"),
        );
        assert!(refused.contains("web: true"), "{engine}: {refused}");
        let refused = failed(
            &f.service,
            &format!(
                "return crtalo.share.create({{id: '{id}', path: '/tmp/anywhere.rune-canvas.json'}})"
            ),
        );
        assert!(
            refused.contains("does not take 'path'"),
            "{engine}: {refused}"
        );
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', access: 'everyone'}})"),
        );
        assert!(
            refused.contains("can_edit or view_only"),
            "{engine}: {refused}"
        );
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', wait_ms: 999999}})"),
        );
        assert!(refused.contains("wait_ms"), "{engine}: {refused}");
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', max_guests: 0}})"),
        );
        assert!(refused.contains("max_guests"), "{engine}: {refused}");
        assert_eq!(count(&f.service, &id), 0, "{engine}: nothing was created");

        // A link id belonging to another drawing is refused, and its link survives.
        let (other, _) = open_drawing(&f.service, "Other");
        let mine = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}'}})"),
        );
        let theirs = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{other}'}})"),
        );
        let refused = failed(
            &f.service,
            &format!(
                "return crtalo.share.revoke({{id: '{id}', link: '{}'}})",
                theirs["link_id"]
            ),
        );
        assert!(refused.contains("No share link"), "{engine}: {refused}");
        assert_eq!(count(&f.service, &other), 1, "{engine}");
        assert_eq!(count(&f.service, &id), 1, "{engine}");
        let _ = mine;
    });
}

#[test]
fn pause_resume_and_revoke_are_scoped_and_ambiguous_ones_are_refused() {
    on_each_engine(|engine| {
        let f = fixture(true, true);
        let (id, _) = open_drawing(&f.service, "Controls");
        let made = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}'}})"),
        );
        let link_id = made["link_id"].as_str().unwrap().to_owned();
        let paused = value_of(
            &f.service,
            &format!("return crtalo.share.pause({{id: '{id}'}})"),
        );
        assert_eq!(paused["status"], "paused", "{engine}: {paused}");
        assert!(
            paused.get("link").is_none(),
            "{engine}: no secret in a stop reply"
        );
        let resumed = value_of(
            &f.service,
            &format!("return crtalo.share.resume({{id: '{id}'}})"),
        );
        assert_eq!(resumed["status"], "active", "{engine}: {resumed}");
        // A second distinct link (reuse: false) makes an unnamed revoke ambiguous.
        let second = value_of(
            &f.service,
            &format!("return crtalo.share.create({{id: '{id}', reuse: false}})"),
        );
        assert_ne!(second["link_id"], made["link_id"], "{engine}");
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.revoke({{id: '{id}'}})"),
        );
        assert!(
            refused.contains(&link_id) && refused.contains(second["link_id"].as_str().unwrap()),
            "{engine}: {refused}"
        );
        for link in [&link_id, second["link_id"].as_str().unwrap()] {
            let gone = value_of(
                &f.service,
                &format!("return crtalo.share.revoke({{id: '{id}', link: '{link}'}})"),
            );
            assert_eq!(gone["revoked"], Value::String(link.to_owned()), "{engine}");
        }
        let listed = value_of(
            &f.service,
            &format!("return crtalo.share.list({{id: '{id}'}})"),
        );
        assert_eq!(listed["links"].as_array().unwrap().len(), 0, "{engine}");
        let refused = failed(
            &f.service,
            &format!("return crtalo.share.link({{id: '{id}'}})"),
        );
        assert!(refused.contains("no share link yet"), "{engine}: {refused}");
    });
}

#[test]
fn mutating_share_calls_are_refused_inside_a_drawing_run_but_list_is_scoped() {
    on_each_engine(|engine| {
        let f = fixture(true, true);
        let (id, revision) = open_drawing(&f.service, "Scoped");
        let (other, _) = open_drawing(&f.service, "Neighbour");
        let run = |code: &str| {
            let (answer, error) = script(
                &f.service,
                json!({"id": id, "revision": revision, "code": code}),
            );
            (answer.to_string(), error || answer["ok"] != true)
        };
        let (text, failed_run) = run(&format!("return crtalo.share.create({{id: '{id}'}})"));
        assert!(
            failed_run,
            "{engine}: create inside a drawing run must refuse: {text}"
        );
        assert!(
            text.contains("changes something outside") && text.contains("without id"),
            "{engine}: {text}"
        );
        let (answer, error) = script(
            &f.service,
            json!({"id": id, "revision": revision, "code": format!("return crtalo.share.list({{id: '{id}'}}).links.length")}),
        );
        assert!(!error && answer["ok"] == true, "{engine}: {answer}");
        assert_eq!(
            answer["value"], 0,
            "{engine}: nothing was created by the refused calls"
        );
        let (answer, error) = script(
            &f.service,
            json!({"id": id, "revision": revision, "code": format!("return crtalo.share.list({{id: '{other}'}})")}),
        );
        assert!(
            error || answer["ok"] != true,
            "{engine}: a foreign list must refuse: {answer}"
        );
        assert!(
            answer.to_string().contains("may name only its own drawing"),
            "{engine}: {answer}"
        );
    });
}

#[test]
fn a_service_without_a_share_host_refuses_with_the_reason() {
    let f = fixture(false, false);
    let (id, _) = open_drawing(&f.service, "Hostless");
    let refused = failed(
        &f.service,
        &format!("return crtalo.share.create({{id: '{id}'}})"),
    );
    assert!(
        refused.contains("not available in this service"),
        "{refused}"
    );
}
