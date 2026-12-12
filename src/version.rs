//! Version, commit and platform of this build, and the fingerprint of the headless MCP tool list.
//!
//! `--version` prints `long()`, the updater compares `VERSION` and `COMMIT`, and the release
//! check reads the signers in `release/allowed_signers`.
use crate::canvas_api::Profile;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::sync::OnceLock;

/// The version from `Cargo.toml`, the single source for `--version` and the MCP `serverInfo`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The short git commit of the build, or "unknown" when the build had no git repository.
pub const COMMIT: &str = env!("CRTALO_GIT_COMMIT");
/// The Rust target triple the binary was built for, such as "x86_64-unknown-linux-gnu".
#[allow(dead_code)] // Read by the installer and updater, which come in a later change.
pub const TARGET: &str = env!("CRTALO_TARGET");
/// The signers that may sign release tags, in the OpenSSH allowed_signers format.
#[allow(dead_code)] // Read by the updater's tag check, which comes in a later change.
pub const ALLOWED_SIGNERS: &str = include_str!("../release/allowed_signers");

/// The OS and CPU pair, such as "linux-x86_64", "macos-aarch64" or "windows-x86_64".
///
/// Every Unix other than macOS is reported as "linux", matching `paths::Platform`. The string is built once
/// and kept for the life of the process, so it can be returned as a static reference.
pub fn platform_label() -> &'static str {
    static LABEL: OnceLock<String> = OnceLock::new();
    LABEL.get_or_init(|| {
        let os = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(windows) {
            "windows"
        } else {
            "linux"
        };
        format!("{os}-{}", std::env::consts::ARCH)
    })
}

/// The one-line build description, such as "0.2.0 (a1b2c3d, linux-x86_64)".
pub fn long() -> String {
    format_long(VERSION, COMMIT, platform_label())
}

/// Builds the one-line description from its parts. Kept separate so the format can be tested directly.
fn format_long(version: &str, commit: &str, platform: &str) -> String {
    format!("{version} ({commit}, {platform})")
}

#[allow(dead_code)] // Used by the updater's tag check, which comes in a later change.
/// Whether the release signers file lists at least one key, meaning signed release tags are required.
pub fn has_release_signers() -> bool {
    signers_have_entries(ALLOWED_SIGNERS)
}

/// True when the text has a line that is neither blank nor a comment. Kept separate so it can be tested.
fn signers_have_entries(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with('#')
    })
}

/// The lowercase sha256 hex of the headless service's actually advertised
/// tools/list result (the compact list while the compact profile is in
/// effect, otherwise the full list, with `script` only while scripting is
/// on for the computing process).
///
/// The digest is [`crate::canvas_api::registry::fingerprint`] for the
/// headless profile: a hash of the same `{"tools": [...]}` payload the
/// service sends for `tools/list`, so it changes exactly when a client
/// would see a different tool list — a full/compact switch included.
/// Clients that cache the list compare this value to know whether a chat
/// needs `/reload`. The `--mcp-tools-digest` CLI inherits the caller's
/// environment, so an updater comparing builds should run both sides under
/// the service's environment for a like-for-like read.
pub fn tools_digest() -> String {
    crate::canvas_api::registry::fingerprint(Profile::Headless)
}

/// The JSON text with object keys sorted at every level, so the same value always gives the same bytes.
pub(crate) fn canonical_json(value: &Value) -> String {
    serde_json::to_string(&sorted(value)).unwrap_or_default()
}

/// A copy of the value whose objects have their keys in sorted order.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for key in keys {
                out.insert(key.clone(), sorted(&map[key]));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The lowercase hex of the sha256 of the text.
pub(crate) fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn long_joins_version_commit_and_platform() {
        assert_eq!(
            format_long("0.2.0", "a1b2c3d", "linux-x86_64"),
            "0.2.0 (a1b2c3d, linux-x86_64)"
        );
        assert_eq!(
            format_long("0.1.0", "unknown", "macos-aarch64"),
            "0.1.0 (unknown, macos-aarch64)"
        );
    }

    #[test]
    fn long_uses_this_build() {
        let text = long();
        assert!(text.starts_with(&format!("{VERSION} (")), "{text}");
        assert!(
            text.ends_with(&format!(", {})", platform_label())),
            "{text}"
        );
    }

    #[test]
    fn platform_label_is_os_and_arch() {
        let label = platform_label();
        assert!(
            label.ends_with(&format!("-{}", std::env::consts::ARCH)),
            "{label}"
        );
        assert!(
            ["linux", "macos", "windows"]
                .iter()
                .any(|os| label.starts_with(&format!("{os}-")))
        );
    }

    #[test]
    fn signers_need_a_key_line() {
        assert!(!signers_have_entries(""));
        assert!(!signers_have_entries(
            "# header only\n\n   \n# another comment\n"
        ));
        assert!(signers_have_entries(
            "# header\ncrtalo-release ssh-ed25519 AAAAC3 key\n"
        ));
        assert!(signers_have_entries("crtalo-release ssh-ed25519 AAAAC3"));
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn canonical_json_sorts_keys_at_every_level() {
        let a: Value = serde_json::from_str(r#"{"b":1,"a":{"d":[{"z":1,"y":2}],"c":3}}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":{"c":3,"d":[{"y":2,"z":1}]},"b":1}"#).unwrap();
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(
            canonical_json(&a),
            r#"{"a":{"c":3,"d":[{"y":2,"z":1}]},"b":1}"#
        );
    }

    #[test]
    fn digest_is_stable_and_follows_content() {
        let first = sha256_hex(&canonical_json(&json!({"tools": [{"name": "draw"}]})));
        let again = sha256_hex(&canonical_json(&json!({"tools": [{"name": "draw"}]})));
        let changed = sha256_hex(&canonical_json(&json!({"tools": [{"name": "fill"}]})));
        assert_eq!(first, again);
        assert_ne!(first, changed);
        assert_eq!(first.len(), 64);
        assert!(
            first
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
    }

    #[test]
    fn tools_digest_is_stable_across_calls() {
        let first = tools_digest();
        assert_eq!(first, tools_digest());
        assert_eq!(first.len(), 64);
    }
}
