//! The shipped binary lists only real bundled packs, never the unit-test fixture.
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn shipped_pack_list_excludes_the_test_fixture_and_has_real_packs() {
    let root = std::env::temp_dir().join(format!(
        "crtalo-shipped-packs-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&root).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_crtalo"))
        .args(["pack", "list", "--json"])
        .env("HOME", &root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .output()
        .expect("run crtalo pack list --json");
    let _ = fs::remove_dir_all(PathBuf::from(&root));
    assert!(
        output.status.success(),
        "pack list failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).expect("pack list JSON");
    let packs = value["packs"].as_array().expect("packs array");
    let ids: Vec<&str> = packs.iter().filter_map(|p| p["id"].as_str()).collect();
    assert!(
        !ids.contains(&"test"),
        "shipped pack list leaked test fixture: {ids:?}"
    );
    for expected in ["uml", "flowchart", "bpmn", "c4", "network", "cloud"] {
        assert!(
            ids.contains(&expected),
            "missing shipped pack {expected}: {ids:?}"
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(!text.contains("Test stencils"), "{text}");
}
