//! Capability discovery and fingerprint regressions: the advertised
//! `tools/list` digest, the scripting gates per profile/process, and the
//! headless gateway overlay for a live (window) drawing. Expected digests
//! are always computed from a real `tools/list` payload first, never by
//! calling fingerprint/capabilities, so a digest that secretly hashed a
//! different list than the one advertised fails here.
use super::registry;
use super::{Mode, Profile};
use serde_json::{Value, json};
use std::sync::MutexGuard;

/// Holds the scoped-script lock and drives every gate a capability answer
/// reads (both script forces), restoring them on drop so a failed assertion
/// cannot poison a parallel test.
struct Gates {
    _lock: MutexGuard<'static, ()>,
}

impl Gates {
    fn new(script_on: bool) -> Self {
        let lock = super::scoped_script::test_lock();
        set(script_on);
        Self { _lock: lock }
    }

    fn set(&self, script_on: bool) {
        set(script_on);
    }
}

fn set(script_on: bool) {
    super::script::force_enabled(Some(script_on));
    super::scoped_script::force_scoped_on(Some(script_on));
}

impl Drop for Gates {
    fn drop(&mut self) {
        super::script::force_enabled(None);
        super::script::force_engine(None);
        super::scoped_script::force_scoped_on(None);
    }
}

fn names_of(list: &[Value]) -> Vec<String> {
    list.iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect()
}

/// The expected digest of one real tool list, computed the way a client
/// would: hash the `tools/list` result payload, nothing else.
fn expected_hash(list: &[Value]) -> String {
    crate::version::sha256_hex(&crate::version::canonical_json(&json!({"tools": list})))
}

fn get_caps(profile: Profile, mode: Mode) -> Value {
    registry::capabilities(profile, mode)
}

fn listed_names(profile: Profile) -> Vec<String> {
    names_of(&super::tools(profile))
}

#[test]
fn headless_capabilities_follow_the_scripting_gate_and_the_advertised_list() {
    let gates = Gates::new(true);
    let on = get_caps(Profile::Headless, Mode::Draw);
    assert_eq!(on["profile"], "headless");
    assert_eq!(on["connection_profile"], "headless");
    assert_eq!(on["script"]["enabled"], true);
    assert_eq!(on["script"]["usable"], true);
    assert_eq!(on["script"]["gateway_enabled"], true);
    assert!(on["script"]["window_enabled"].is_null(), "{on}");
    assert!(on["script"]["blocked_by"].is_null(), "{on}");
    assert_eq!(on["script"]["executor"], "service");
    assert_ne!(on["script"]["engine"], "none", "{on}");
    assert_eq!(
        on["script"]["persistent"],
        on["script"]["engine"] == "ts",
        "{on}"
    );
    assert_eq!(on["mcp"]["profile"], "script");
    assert_eq!(on["mcp"]["tools"], json!(["script"]), "{on}");

    gates.set(false);
    let off = get_caps(Profile::Headless, Mode::Draw);
    assert_eq!(off["script"]["enabled"], false);
    assert_eq!(off["script"]["usable"], false);
    assert_eq!(off["script"]["gateway_enabled"], false);
    assert_eq!(off["script"]["blocked_by"], "gateway");
    assert_eq!(off["script"]["engine"], "none");
    assert!(off["script"]["runtime"].is_null(), "{off}");
    assert_eq!(off["script"]["persistent"], false);
    assert_eq!(off["script"]["session_lifetime"], "none");
    // Scripting off still lists `script` (calls fail with the reason), so the list and its fingerprint
    // do not move with the gate.
    assert_eq!(off["mcp"]["tools"], json!(["script"]), "{off}");
    assert_eq!(off["mcp"]["fingerprint"], on["mcp"]["fingerprint"]);
}

#[test]
fn editor_and_live_capabilities_use_the_scoped_gate_of_this_process() {
    let gates = Gates::new(true);
    let editor = get_caps(Profile::Editor, Mode::Draw);
    assert_eq!(editor["script"]["enabled"], true, "{editor}");
    assert_eq!(editor["script"]["gateway_enabled"], true);
    assert!(editor["script"]["window_enabled"].is_null(), "{editor}");
    assert_eq!(editor["script"]["executor"], "editor");
    assert_ne!(editor["script"]["engine"], "none", "{editor}");
    assert_eq!(editor["mcp"]["tools"], json!(listed_names(Profile::Editor)));

    let live = get_caps(Profile::Live, Mode::Draw);
    assert_eq!(live["script"]["enabled"], true, "{live}");
    assert!(live["script"]["gateway_enabled"].is_null(), "{live}");
    assert_eq!(live["script"]["window_enabled"], true);
    assert_eq!(live["script"]["executor"], "window");
    assert!(live["script"]["blocked_by"].is_null(), "{live}");
    assert_eq!(live["mcp"]["profile"], "script");
    assert_eq!(live["mcp"]["tools"], json!(["script"]));

    gates.set(false);
    let editor = get_caps(Profile::Editor, Mode::Draw);
    assert_eq!(editor["script"]["enabled"], false, "{editor}");
    assert_eq!(editor["script"]["gateway_enabled"], false);
    assert_eq!(editor["script"]["blocked_by"], "editor");
    assert_eq!(editor["script"]["engine"], "none");

    let live = get_caps(Profile::Live, Mode::Draw);
    assert_eq!(live["script"]["enabled"], false, "{live}");
    assert!(live["script"]["gateway_enabled"].is_null(), "{live}");
    assert_eq!(live["script"]["window_enabled"], false);
    assert_eq!(live["script"]["blocked_by"], "window");
    assert_eq!(live["script"]["engine"], "none");
    assert_eq!(live["mcp"]["tools"], json!(listed_names(Profile::Live)));
}

#[test]
fn the_advertised_list_is_script_alone_on_every_profile_and_gate() {
    let gates = Gates::new(true);
    for profile in [Profile::Headless, Profile::Editor, Profile::Live] {
        let caps = get_caps(profile, Mode::Draw);
        assert_eq!(caps["mcp"]["profile"], "script", "{profile:?}");
        assert_eq!(
            caps["mcp"]["tools"],
            json!(["script"]),
            "{profile:?}: {caps}"
        );
        assert_eq!(
            caps["mcp"]["fingerprint"],
            json!(expected_hash(&super::tools(profile))),
            "{profile:?}"
        );
        assert!(caps["mcp"].get("full_fingerprint").is_none(), "{caps}");
        assert!(caps["mcp"].get("compact_requested").is_none(), "{caps}");
    }
    gates.set(false);
    let off = get_caps(Profile::Headless, Mode::Draw);
    assert_eq!(off["mcp"]["tools"], json!(["script"]), "{off}");
}

#[test]
fn fingerprints_match_the_real_tools_list_payloads_without_recursion() {
    let gates = Gates::new(true);
    for script_on in [true, false] {
        gates.set(script_on);
        for profile in [Profile::Headless, Profile::Editor, Profile::Live] {
            // The real payload, through the same RPC shape a client calls.
            let server = super::rpc::Server {
                name: "test",
                profile,
            };
            let reply = super::rpc::respond(
                &server,
                &json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
                |_| json!({}),
            )
            .unwrap();
            let listed = reply["result"]["tools"].clone();
            let expected = expected_hash(listed.as_array().unwrap());
            assert_eq!(
                registry::fingerprint(profile),
                expected,
                "{profile:?} script={script_on}"
            );
            let caps = get_caps(profile, Mode::Draw);
            assert_eq!(caps["mcp"]["fingerprint"], json!(expected), "{profile:?}");
            assert_eq!(
                caps["mcp"]["tools"],
                json!(names_of(listed.as_array().unwrap()))
            );
        }
        // The version digest is exactly the advertised headless digest.
        assert_eq!(
            crate::version::tools_digest(),
            expected_hash(&super::tools(Profile::Headless)),
            "script={script_on}"
        );
    }
}

#[test]
fn tools_digest_is_the_script_only_list_whatever_the_gates() {
    let gates = Gates::new(true);
    assert_eq!(
        crate::version::tools_digest(),
        expected_hash(&super::tools(Profile::Headless))
    );
    gates.set(false);
    assert_eq!(
        crate::version::tools_digest(),
        expected_hash(&super::tools(Profile::Headless))
    );
}

#[test]
fn reference_fingerprint_agrees_with_capabilities_and_is_complete() {
    let gates = Gates::new(true);
    let caps = get_caps(Profile::Headless, Mode::Draw);
    let answer = registry::reference(&[], false).unwrap();
    assert_eq!(answer["fingerprint"], caps["mcp"]["fingerprint"]);
    assert_eq!(answer["reference_scope"], "complete");
    assert_eq!(answer["script_enabled"], true);
    assert!(answer.get("profile").is_none(), "{answer}");
    assert!(answer.get("full_fingerprint").is_none(), "{answer}");
    // The reference tools are every registered tool's schema, not the one-tool list.
    let reference_names: Vec<String> = answer["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        reference_names,
        names_of(&registry::catalogue(Profile::Headless))
    );
    assert_ne!(reference_names, listed_names(Profile::Headless));

    gates.set(false);
    let caps = get_caps(Profile::Headless, Mode::Draw);
    let answer = registry::reference(&[], false).unwrap();
    assert_eq!(answer["script_enabled"], false);
    assert_eq!(answer["fingerprint"], caps["mcp"]["fingerprint"]);
    // Complete even while scripting is off: the script definition stays readable.
    assert!(
        answer["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "script"),
        "{answer}"
    );
}

#[test]
fn bound_script_tools_are_reported_separately_from_mode_allowed_tools() {
    let _gates = Gates::new(true);
    let live_annotate = get_caps(Profile::Live, Mode::Annotate);
    let bound: Vec<&str> = live_annotate["script"]["bound_tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let allowed: Vec<&str> = live_annotate["script"]["allowed_tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(bound, registry::engine_tool_names());
    assert!(
        bound.contains(&"picture"),
        "bound in every engine: {bound:?}"
    );
    assert!(bound.contains(&"erase"), "{bound:?}");
    assert!(
        !allowed.contains(&"picture"),
        "picture is draw-mode only live, so a bound canvas.picture is refused: {allowed:?}"
    );
    assert!(
        allowed.contains(&"draw") && allowed.contains(&"erase"),
        "{allowed:?}"
    );
    assert!(
        allowed.iter().all(|name| bound.contains(name)),
        "allowed must stay a subset of bound"
    );
    // Compatibility fields keep their previous meaning.
    assert_eq!(
        live_annotate["script"]["tools"],
        json!(registry::script_names())
    );
    assert_eq!(
        live_annotate["script"]["extras"],
        json!(registry::SCRIPT_EXTRAS)
    );

    let live_draw = get_caps(Profile::Live, Mode::Draw);
    assert!(
        live_draw["script"]["allowed_tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "picture"),
        "{live_draw}"
    );

    // An editor run may call every editor tool in any mode, and every bound
    // tool is an editor tool, so there bound and allowed coincide.
    let editor = get_caps(Profile::Editor, Mode::Annotate);
    assert_eq!(
        editor["script"]["allowed_tools"], editor["script"]["bound_tools"],
        "{editor}"
    );

    // A headless draft offers every registered tool; binding is the gate.
    let headless = get_caps(Profile::Headless, Mode::Annotate);
    assert_eq!(
        headless["script"]["allowed_tools"], headless["script"]["bound_tools"],
        "{headless}"
    );
}

#[test]
fn session_lifetime_matches_the_reported_engine_and_executor() {
    let gates = Gates::new(true);
    // Ask for the TS engine; where no runtime exists the honest fallback is
    // the Rust engine with no saved session, and the lifetime must say so.
    super::script::force_engine(Some("ts"));
    for (profile, ts_lifetime) in [
        (Profile::Headless, "file-sidecar"),
        (Profile::Editor, "job"),
        (Profile::Live, "job"),
    ] {
        let caps = get_caps(profile, Mode::Draw);
        let engine = caps["script"]["engine"].as_str().unwrap();
        let expected = if engine == "ts" { ts_lifetime } else { "none" };
        assert_eq!(
            caps["script"]["session_lifetime"],
            json!(expected),
            "{profile:?} engine={engine}: {caps}"
        );
        assert_eq!(
            caps["script"]["persistent"],
            json!(engine == "ts"),
            "{profile:?}: {caps}"
        );
    }
    gates.set(false);
    for profile in [Profile::Headless, Profile::Editor, Profile::Live] {
        let caps = get_caps(profile, Mode::Draw);
        assert_eq!(caps["script"]["engine"], "none", "{profile:?}: {caps}");
        assert_eq!(caps["script"]["session_lifetime"], "none", "{profile:?}");
        assert_eq!(caps["script"]["persistent"], false, "{profile:?}");
    }
}

#[test]
fn gateway_overlay_requires_both_gates_and_advertises_the_gateway_list() {
    let gates = Gates::new(true);
    // The window's own live answer: window on, gateway unknown (null).
    let window_caps = get_caps(Profile::Live, Mode::Draw);
    assert!(window_caps["script"]["gateway_enabled"].is_null());
    let window_engine = window_caps["script"]["engine"].clone();

    let mut both = window_caps.clone();
    registry::overlay_live_gateway(&mut both, true);
    assert_eq!(both["profile"], "live", "the draft is still the window's");
    assert_eq!(both["connection_profile"], "headless");
    assert_eq!(both["script"]["gateway_enabled"], true);
    assert_eq!(both["script"]["window_enabled"], true);
    assert_eq!(both["script"]["enabled"], true);
    assert_eq!(both["script"]["usable"], true);
    assert!(both["script"]["blocked_by"].is_null(), "{both}");
    // Engine/runtime/session facts are the window executor's, unchanged.
    assert_eq!(both["script"]["engine"], window_engine);
    assert_eq!(
        both["script"]["session_lifetime"],
        window_caps["script"]["session_lifetime"]
    );
    // The MCP surface is now the gateway's actual advertisement.
    assert_eq!(both["mcp"]["tools"], json!(listed_names(Profile::Headless)));
    assert_eq!(
        both["mcp"]["fingerprint"],
        json!(expected_hash(&super::tools(Profile::Headless)))
    );

    let mut gateway_off = window_caps.clone();
    registry::overlay_live_gateway(&mut gateway_off, false);
    assert_eq!(gateway_off["script"]["enabled"], false);
    assert_eq!(gateway_off["script"]["usable"], false);
    assert_eq!(gateway_off["script"]["blocked_by"], "gateway");
    assert_eq!(gateway_off["script"]["window_enabled"], true);
    assert_eq!(
        gateway_off["script"]["engine"], window_engine,
        "the executor's engine is still reported while the gateway blocks"
    );

    // Window off: the gateway alone cannot make scripting usable.
    gates.set(false);
    let window_off_caps = get_caps(Profile::Live, Mode::Draw);
    let mut window_off = window_off_caps.clone();
    registry::overlay_live_gateway(&mut window_off, true);
    assert_eq!(window_off["script"]["enabled"], false);
    assert_eq!(window_off["script"]["blocked_by"], "window");
    assert_eq!(window_off["script"]["engine"], "none");

    let mut both_off = window_off_caps;
    registry::overlay_live_gateway(&mut both_off, false);
    assert_eq!(both_off["script"]["blocked_by"], "gateway");
    assert_eq!(both_off["script"]["enabled"], false);

    // A window answer with no window gate is never upgraded to usable.
    let mut gateless = window_caps.clone();
    gateless["script"]
        .as_object_mut()
        .unwrap()
        .remove("window_enabled");
    registry::overlay_live_gateway(&mut gateless, true);
    assert_eq!(gateless["script"]["window_enabled"], false);
    assert_eq!(gateless["script"]["enabled"], false);
}

#[test]
fn gateway_overlay_advertises_the_one_tool_list() {
    let _gates = Gates::new(true);
    // Window caps carry the window's own `mcp` block; the overlay replaces it with the gateway's.
    let mut overlaid = get_caps(Profile::Live, Mode::Draw);
    registry::overlay_live_gateway(&mut overlaid, true);
    assert_eq!(overlaid["mcp"]["profile"], "script", "{overlaid}");
    assert_eq!(overlaid["mcp"]["tools"], json!(["script"]));
    assert_eq!(
        overlaid["mcp"]["fingerprint"],
        json!(registry::fingerprint(Profile::Headless))
    );
    assert!(
        overlaid["mcp"].get("full_fingerprint").is_none(),
        "{overlaid}"
    );
}

#[test]
fn gateway_overlay_answer_rewrites_only_the_text_and_spares_errors() {
    let _gates = Gates::new(true);
    let window_caps = get_caps(Profile::Live, Mode::Draw);
    let text = json!({"revision": 3, "capabilities": window_caps}).to_string();
    let answer = json!({
        "content": [
            {"type": "text", "text": text},
            {"type": "image", "data": "AA==", "mimeType": "image/png"},
        ]
    });
    let patched = registry::overlay_live_gateway_answer(answer.clone(), false);
    assert_eq!(
        patched["content"][1], answer["content"][1],
        "pictures untouched"
    );
    assert!(patched.get("isError").is_none(), "{patched}");
    let value: Value =
        serde_json::from_str(patched["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(value["revision"], 3, "the rest of get_state is untouched");
    assert_eq!(value["capabilities"]["connection_profile"], "headless");
    assert_eq!(value["capabilities"]["script"]["gateway_enabled"], false);
    assert_eq!(value["capabilities"]["script"]["enabled"], false);
    assert_eq!(value["capabilities"]["script"]["blocked_by"], "gateway");

    let error = json!({
        "isError": true,
        "content": [{"type": "text", "text": "{\"capabilities\":{}}"}],
    });
    assert_eq!(
        registry::overlay_live_gateway_answer(error.clone(), true),
        error,
        "error answers pass through byte-for-byte"
    );

    let plain = json!({"content": [{"type": "text", "text": "not json"}]});
    assert_eq!(
        registry::overlay_live_gateway_answer(plain.clone(), true),
        plain
    );
}
