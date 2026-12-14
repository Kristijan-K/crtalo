use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "crtalo-setup-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            label
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn env(&self) -> Environment {
        Environment {
            config_home: Some(self.root.join("config")),
            data_home: Some(self.root.join("data")),
            home: Some(self.root.join("home")),
            crtalo_home: None,
            appdata: None,
            localappdata: None,
            opencode_config: None,
            path: Some(OsString::new()),
            executable: Some(self.root.join("bin/crtalo")),
        }
    }

    fn paths(&self) -> SetupPaths {
        SetupPaths::resolve(&self.env()).unwrap()
    }

    fn config_dir(&self) -> PathBuf {
        self.root.join("config/crtalo")
    }

    fn token_path(&self) -> PathBuf {
        self.config_dir().join(TOKEN_FILE_NAME)
    }

    fn opencode_dir(&self) -> PathBuf {
        self.root.join("config/opencode")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_mode(path: &Path, text: &str, mode: u32) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
    }
}

fn write_private(path: &Path, text: &str) {
    write_mode(path, text, 0o600);
}

fn secret() -> String {
    "ab".repeat(32)
}

fn put_token(scratch: &Scratch) -> String {
    let secret = secret();
    let dir = scratch.config_dir();
    fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    write_private(&scratch.token_path(), &format!("{secret}\n"));
    secret
}

fn fake_cli(scratch: &Scratch) -> PathBuf {
    let path = scratch.root.join("bin/opencode");
    write_mode(&path, "", 0o755);
    path
}

fn inspection(scratch: &Scratch, live: LiveMode) -> Report {
    inspect(
        &scratch.env(),
        &InspectionConfig {
            live,
            ..Default::default()
        },
    )
}

fn check(report: &Report, id: CheckId) -> &Check {
    report
        .checks
        .iter()
        .find(|check| check.id == id)
        .unwrap_or_else(|| panic!("missing check {id:?}"))
}

#[test]
fn crtalo_home_moves_the_setup_folders_like_the_app() {
    let env = Environment {
        crtalo_home: Some(PathBuf::from("/scratch/od")),
        config_home: Some(PathBuf::from("/xdg/config")),
        home: Some(PathBuf::from("/home/me")),
        ..Default::default()
    };
    let paths = SetupPaths::resolve_for(&env, Platform::Linux).unwrap();
    assert_eq!(
        paths.token_path,
        PathBuf::from("/scratch/od/config/service-token")
    );
    assert_eq!(paths.data_dir, PathBuf::from("/scratch/od/data/jobs"));
    assert_eq!(
        paths.opencode_config_dir,
        PathBuf::from("/scratch/od/integration/opencode")
    );
    assert_eq!(
        paths.opencode_config_candidates,
        vec![
            PathBuf::from("/scratch/od/integration/opencode/opencode.jsonc"),
            PathBuf::from("/scratch/od/integration/opencode/opencode.json")
        ]
    );
}

#[test]
fn windows_paths_follow_appdata_and_localappdata() {
    let appdata = PathBuf::from(r"C:\Users\u\AppData\Roaming");
    let local = PathBuf::from(r"C:\Users\u\AppData\Local");
    let env = Environment {
        home: Some(PathBuf::from(r"C:\Users\u")),
        appdata: Some(appdata.clone()),
        localappdata: Some(local.clone()),
        ..Default::default()
    };
    let paths = SetupPaths::resolve_for(&env, Platform::Windows).unwrap();
    assert_eq!(
        paths.token_path,
        appdata.join("Crtalo").join("config").join(TOKEN_FILE_NAME)
    );
    assert_eq!(
        paths.data_dir,
        local.join("Crtalo").join("data").join("jobs")
    );
    assert_eq!(
        paths.opencode_config_dir,
        PathBuf::from(r"C:\Users\u")
            .join(".config")
            .join("opencode")
    );
}

#[test]
fn paths_prefer_absolute_xdg_and_fall_back_to_home() {
    let env = Environment {
        config_home: Some(PathBuf::from("/xdg/config")),
        data_home: Some(PathBuf::from("/xdg/data")),
        home: Some(PathBuf::from("/home/me")),
        ..Default::default()
    };
    let paths = SetupPaths::resolve(&env).unwrap();
    assert_eq!(
        paths.token_path,
        PathBuf::from("/xdg/config/crtalo/service-token")
    );
    assert_eq!(paths.data_dir, PathBuf::from("/xdg/data/crtalo/jobs"));
    assert_eq!(
        paths.opencode_config_candidates,
        vec![
            PathBuf::from("/xdg/config/opencode/opencode.jsonc"),
            PathBuf::from("/xdg/config/opencode/opencode.json")
        ]
    );

    let env = Environment {
        home: Some(PathBuf::from("/home/me")),
        ..Default::default()
    };
    let paths = SetupPaths::resolve(&env).unwrap();
    assert_eq!(
        paths.token_path,
        PathBuf::from("/home/me/.config/crtalo/service-token")
    );
    assert_eq!(
        paths.data_dir,
        PathBuf::from("/home/me/.local/share/crtalo/jobs")
    );

    let env = Environment {
        config_home: Some(PathBuf::from("relative")),
        data_home: Some(PathBuf::from("relative")),
        home: Some(PathBuf::from("/home/me")),
        ..Default::default()
    };
    let paths = SetupPaths::resolve(&env).unwrap();
    assert_eq!(
        paths.token_path,
        PathBuf::from("/home/me/.config/crtalo/service-token")
    );
}

#[test]
fn paths_report_missing_home_and_relative_opencode_override() {
    let report = inspect(&Environment::default(), &InspectionConfig::default());
    assert!(report.paths.is_none());
    let error = report.path_error.clone().unwrap();
    assert!(error.contains("HOME"), "{error}");
    assert!(report.preview.is_none());
    assert_eq!(report.overall(), CheckStatus::ActionNeeded);

    let env = Environment {
        home: Some(PathBuf::from("/home/me")),
        opencode_config: Some(PathBuf::from("relative.jsonc")),
        ..Default::default()
    };
    let error = SetupPaths::resolve(&env).unwrap_err();
    assert!(error.contains("absolute"), "{error}");
}

#[cfg(unix)]
#[test]
fn find_program_skips_directories_and_non_executables() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("path");
    let bin = scratch.root.join("bin");
    fs::create_dir_all(bin.join("opencode")).unwrap();
    let path = OsString::from(bin.as_os_str());
    assert!(find_program(Some(&path), "opencode").is_none());

    fs::remove_dir(bin.join("opencode")).unwrap();
    fs::write(bin.join("opencode"), "x").unwrap();
    fs::set_permissions(bin.join("opencode"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(find_program(Some(&path), "opencode").is_none());

    fs::set_permissions(bin.join("opencode"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        find_program(Some(&path), "opencode"),
        Some(bin.join("opencode"))
    );
}

struct CountCommand {
    calls: AtomicUsize,
    result: Result<CommandOutput, String>,
}

impl CountCommand {
    fn new(result: Result<CommandOutput, String>) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            result,
        }
    }
}

impl CommandRunner for CountCommand {
    fn run(
        &self,
        _program: &Path,
        _args: &[&str],
        _timeout: Duration,
    ) -> Result<CommandOutput, String> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.result.clone()
    }
}

struct CountEndpoint {
    calls: AtomicUsize,
    state: ServiceReachability,
    seen_token: Mutex<Option<String>>,
}

impl CountEndpoint {
    fn new(state: ServiceReachability) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            state,
            seen_token: Mutex::new(None),
        }
    }
}

impl EndpointProbe for CountEndpoint {
    fn probe(
        &self,
        _host: &str,
        _port: u16,
        token: Option<&str>,
        _timeout: Duration,
    ) -> ServiceReachability {
        self.calls.fetch_add(1, Ordering::Relaxed);
        *self.seen_token.lock().unwrap() = token.map(str::to_owned);
        self.state.clone()
    }
}

#[test]
fn default_inspection_is_read_only_and_never_probes() {
    let scratch = Scratch::new("default");
    let env = scratch.env();
    let command = CountCommand::new(Ok(CommandOutput {
        success: true,
        stdout: "1.0\n".into(),
        stderr: String::new(),
    }));
    let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
        server_name: SERVER_NAME.into(),
    });
    let report = inspect_with(
        &env,
        &InspectionConfig::default(),
        Some(&command),
        Some(&endpoint),
    );
    assert_eq!(command.calls.load(Ordering::Relaxed), 0);
    assert_eq!(endpoint.calls.load(Ordering::Relaxed), 0);
    assert!(!report.probe_authenticated);
    assert_eq!(report.token.as_ref().unwrap().state, TokenState::Missing);
    assert_eq!(
        check(&report, CheckId::ServiceToken).status,
        CheckStatus::ActionNeeded
    );
    assert_eq!(
        check(&report, CheckId::OpenCodeConfig).status,
        CheckStatus::ActionNeeded
    );
    assert_eq!(
        check(&report, CheckId::ExternalService).status,
        CheckStatus::Unknown
    );
    let preview = report
        .preview
        .as_ref()
        .expect("a preview is always available");
    assert_eq!(preview.external_port, DEFAULT_EXTERNAL_PORT);
    assert_eq!(preview.editor_port, DEFAULT_EDITOR_PORT);
    assert!(
        preview
            .steps
            .iter()
            .any(|step| step.title.contains("Create a private"))
    );
    assert!(preview.steps.iter().any(|step| {
        step.command
            .as_deref()
            .is_some_and(|c| c.contains("--serve"))
    }));
    assert_eq!(report.overall(), CheckStatus::ActionNeeded);
}

#[test]
fn a_valid_token_is_ready_and_its_secret_never_appears() {
    let scratch = Scratch::new("valid-token");
    let secret = put_token(&scratch);
    let report = inspection(&scratch, LiveMode::None);
    let token = report.token.as_ref().unwrap();
    assert_eq!(token.state, TokenState::Valid);
    assert_eq!(token.characters, Some(64));
    assert_eq!(token.mode, Some(0o600));
    assert_eq!(
        check(&report, CheckId::ServiceToken).status,
        CheckStatus::Ready
    );
    assert_eq!(
        check(&report, CheckId::TokenFolder).status,
        CheckStatus::Ready
    );
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains(&secret));
    assert!(!report.to_text().contains(&secret));
    let preview = report.preview.unwrap();
    assert!(!preview.fragment.contains(&secret));
    assert!(preview.fragment.contains("{file:"));
    assert!(
        preview
            .steps
            .iter()
            .any(|step| step.title.contains("Keep the existing"))
    );
    assert!(!preview.steps.iter().any(|step| {
        step.command
            .as_deref()
            .is_some_and(|c| c.contains("openssl"))
    }));
}

#[cfg(unix)]
#[test]
fn unsafe_token_files_are_reported_without_reading_them_aloud() {
    use std::os::unix::fs::PermissionsExt;

    let loose = Scratch::new("token-loose");
    fs::create_dir_all(loose.config_dir()).unwrap();
    write_mode(&loose.token_path(), &secret(), 0o644);
    let facts = inspect_token(&loose.token_path());
    assert_eq!(facts.state, TokenState::Insecure);
    assert_eq!(facts.issue, Some(TokenIssue::Permissions));

    let link = Scratch::new("token-link");
    let target = link.root.join("target-token");
    write_private(&target, &secret());
    fs::create_dir_all(link.config_dir()).unwrap();
    std::os::unix::fs::symlink(&target, link.token_path()).unwrap();
    let facts = inspect_token(&link.token_path());
    assert_eq!(facts.issue, Some(TokenIssue::Symlink));
    assert!(facts.reason.unwrap().contains("symbolic link"));

    let folder = Scratch::new("token-folder");
    fs::create_dir_all(folder.token_path()).unwrap();
    assert_eq!(
        inspect_token(&folder.token_path()).issue,
        Some(TokenIssue::NotRegularFile)
    );

    let short = Scratch::new("token-short");
    fs::create_dir_all(short.config_dir()).unwrap();
    let marker = "not-a-valid-secret-xyz";
    write_private(&short.token_path(), marker);
    assert_eq!(
        inspect_token(&short.token_path()).issue,
        Some(TokenIssue::InvalidContent)
    );

    let report = inspection(&short, LiveMode::None);
    assert_eq!(
        check(&report, CheckId::ServiceToken).status,
        CheckStatus::Insecure
    );
    assert!(!report.to_text().contains(marker));
    fs::set_permissions(short.config_dir(), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        inspect_directory(&short.config_dir(), false).state,
        DirState::Private
    );
}

#[cfg(unix)]
#[test]
fn directory_policies_differ_for_token_and_data_folders() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("dirs");
    let dir = scratch.root.join("folder");
    fs::create_dir_all(&dir).unwrap();

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(inspect_directory(&dir, false).state, DirState::Private);
    assert_eq!(inspect_directory(&dir, true).state, DirState::Insecure);

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!(inspect_directory(&dir, false).state, DirState::Insecure);

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(inspect_directory(&dir, true).state, DirState::Private);

    assert_eq!(inspect_directory(&dir, false).mode, Some(0o700));
}

#[test]
fn jsonc_keeps_strings_and_accepts_comments_and_trailing_commas() {
    let source = "\u{feff}{\n  // line comment\n  \"a\": \"http://host/*not a comment*/\",\n  \"b\": [1, 2,],\n}\n";
    let parsed = parse_jsonc(source).unwrap();
    assert!(parsed.has_comments);
    assert!(parsed.has_trailing_commas);
    assert_eq!(parsed.value["a"], "http://host/*not a comment*/");
    assert_eq!(parsed.value["b"].as_array().unwrap().len(), 2);

    assert!(parse_jsonc("/* unterminated").is_err());
    assert!(parse_jsonc("{\"a\": }").is_err());
    let plain = parse_jsonc("{\"a\": \"// still a string\"}").unwrap();
    assert!(!plain.has_comments);
    assert_eq!(plain.value["a"], "// still a string");
}

fn write_exact_config(scratch: &Scratch) -> SetupPaths {
    let paths = scratch.paths();
    let fragment = mcp_fragment(&paths, DEFAULT_EXTERNAL_PORT, DEFAULT_EDITOR_PORT).unwrap();
    fs::create_dir_all(scratch.opencode_dir()).unwrap();
    write_mode(
        &scratch.opencode_dir().join("opencode.json"),
        &fragment,
        0o600,
    );
    paths
}

#[test]
fn an_exact_configuration_is_ready_but_still_needs_a_manual_merge() {
    let scratch = Scratch::new("config-exact");
    put_token(&scratch);
    write_exact_config(&scratch);
    let report = inspection(&scratch, LiveMode::None);
    let config = report.config.as_ref().unwrap();
    assert!(config.matches_expected);
    assert!(!config.has_comments);
    assert_eq!(
        check(&report, CheckId::OpenCodeConfig).status,
        CheckStatus::Ready
    );
    let preview = report.preview.unwrap();
    assert!(preview.manual_merge_required);
    assert!(!preview.fragment_is_complete_file);
    assert_eq!(
        preview.config_path,
        scratch.opencode_dir().join("opencode.json")
    );
    assert!(preview.notes.iter().any(|n| n.contains("mcp add --url")));
}

#[test]
fn a_literal_token_in_the_config_is_flagged_without_echoing_it() {
    let scratch = Scratch::new("config-literal");
    let paths = scratch.paths();
    let secret = secret();
    let text = format!(
        "{{\"mcp\":{{\"servers\":{{\"{SERVER_NAME}\":{{\"type\":\"remote\",\"url\":\"{}\",\"oauth\":false,\"codemode\":false,\"protocol\":\"legacy\",\"headers\":{{\"Authorization\":\"Bearer {secret}\"}}}}}}}}}}",
        paths.external_url(DEFAULT_EXTERNAL_PORT)
    );
    fs::create_dir_all(scratch.opencode_dir()).unwrap();
    write_private(&scratch.opencode_dir().join("opencode.json"), &text);
    let report = inspection(&scratch, LiveMode::None);
    let server = report
        .config
        .as_ref()
        .unwrap()
        .existing_server
        .as_ref()
        .unwrap();
    assert!(!server.uses_token_file);
    assert_eq!(
        check(&report, CheckId::OpenCodeConfig).status,
        CheckStatus::Insecure
    );
    assert!(
        check(&report, CheckId::OpenCodeConfig)
            .summary
            .contains("literal token")
    );
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains(&secret));
    assert!(!report.to_text().contains(&secret));
}

#[test]
fn missing_or_wrong_authorization_is_actionable_not_a_literal_secret() {
    let scratch = Scratch::new("config-no-auth");
    let paths = scratch.paths();
    let text = format!(
        "{{\"mcp\":{{\"servers\":{{\"{SERVER_NAME}\":{{\"type\":\"remote\",\"url\":\"{}\",\"oauth\":false,\"codemode\":false}}}}}}}}",
        paths.external_url(DEFAULT_EXTERNAL_PORT)
    );
    fs::create_dir_all(scratch.opencode_dir()).unwrap();
    write_private(&scratch.opencode_dir().join("opencode.json"), &text);
    let report = inspection(&scratch, LiveMode::None);
    let check = check(&report, CheckId::OpenCodeConfig);
    assert_eq!(check.status, CheckStatus::ActionNeeded);
    assert!(!check.summary.contains("literal token"));
    assert!(check.summary.contains("Authorization"));
}

#[test]
fn jsonc_comments_are_preserved_by_offering_a_manual_merge() {
    let scratch = Scratch::new("config-comments");
    put_token(&scratch);
    fs::create_dir_all(scratch.opencode_dir()).unwrap();
    let text =
        "{\n  // keep this comment\n  \"theme\": \"dark\",\n  \"mcp\": {\"servers\": {}}\n}\n";
    write_private(&scratch.opencode_dir().join("opencode.jsonc"), text);
    let report = inspection(&scratch, LiveMode::None);
    let config = report.config.as_ref().unwrap();
    assert!(config.has_comments);
    assert_eq!(config.chosen, scratch.opencode_dir().join("opencode.jsonc"));
    assert_eq!(
        check(&report, CheckId::OpenCodeConfig).status,
        CheckStatus::ActionNeeded
    );
    let preview = report.preview.unwrap();
    assert!(preview.config_has_comments);
    assert!(preview.notes.iter().any(|n| n.contains("JSONC")));
    assert!(
        preview
            .steps
            .iter()
            .any(|step| step.body.contains("Keep every comment"))
    );
    assert_eq!(
        fs::read_to_string(scratch.opencode_dir().join("opencode.jsonc")).unwrap(),
        text
    );
}

#[test]
fn the_fragment_is_valid_json_with_a_file_reference_and_no_secret() {
    let scratch = Scratch::new("fragment");
    let paths = scratch.paths();
    let fragment = mcp_fragment(&paths, 7444, DEFAULT_EDITOR_PORT).unwrap();
    let value: Value = serde_json::from_str(&fragment).unwrap();
    assert_eq!(
        value["mcp"]["servers"][SERVER_NAME]["url"],
        "http://127.0.0.1:7444/mcp"
    );
    assert_eq!(value["mcp"]["servers"][SERVER_NAME]["type"], "remote");
    assert_eq!(value["mcp"]["servers"][SERVER_NAME]["oauth"], false);
    assert_eq!(value["mcp"]["servers"][SERVER_NAME]["codemode"], false);
    assert_eq!(value["mcp"]["servers"][SERVER_NAME]["protocol"], "legacy");
    assert_eq!(
        value["mcp"]["servers"][SERVER_NAME]["headers"]["Authorization"],
        paths.token_reference()
    );
    assert!(!fragment.contains(&secret()));
    assert!(mcp_fragment(&paths, 0, DEFAULT_EDITOR_PORT).is_err());
    assert!(mcp_fragment(&paths, DEFAULT_EDITOR_PORT, DEFAULT_EDITOR_PORT).is_err());
}

#[test]
fn missing_setup_preview_has_create_start_merge_and_verify_steps() {
    let scratch = Scratch::new("preview-missing");
    let report = inspection(&scratch, LiveMode::None);
    let preview = report.preview.unwrap();
    let titles: Vec<_> = preview.steps.iter().map(|s| s.title.as_str()).collect();
    assert!(titles.iter().any(|t| t.contains("Create a private")));
    assert!(titles.iter().any(|t| t.contains("Start the headless")));
    assert!(titles.iter().any(|t| t.contains("Add the MCP server")));
    assert!(titles.iter().any(|t| t.contains("Verify")));
    let create = preview
        .steps
        .iter()
        .find(|s| s.title.contains("Create a private"))
        .unwrap();
    assert!(create.command.as_deref().unwrap().contains("set -C"));
    assert!(create.command.as_deref().unwrap().contains("openssl"));
    let start = preview
        .steps
        .iter()
        .find(|s| s.title.contains("Start the headless"))
        .unwrap();
    let command = start.command.as_deref().unwrap();
    assert!(command.contains("--serve"));
    assert!(command.contains("--port 7332"));
    assert!(command.contains("--token-file"));
    assert!(command.contains("--data-dir"));
    assert!(!preview.manual_merge_required);
    assert!(preview.fragment_is_complete_file);
    assert!(preview.notes.iter().any(|n| n.contains("off by default")));
    assert!(preview.notes.iter().any(|n| n.contains("no credits")));
}

#[test]
fn insecure_permissions_offer_chmod_without_replacing_the_token() {
    let scratch = Scratch::new("preview-perms");
    fs::create_dir_all(scratch.config_dir()).unwrap();
    write_mode(&scratch.token_path(), &secret(), 0o644);
    let report = inspection(&scratch, LiveMode::None);
    let preview = report.preview.unwrap();
    let fix = preview
        .steps
        .iter()
        .find(|s| s.title.contains("Fix the service token"))
        .unwrap();
    assert!(fix.command.as_deref().unwrap().contains("chmod 600"));
    assert!(!preview.steps.iter().any(|s| {
        s.command
            .as_deref()
            .is_some_and(|c| c.contains("openssl") || c.contains("rm "))
    }));
}

#[test]
fn shell_quoting_handles_spaces_and_quotes() {
    assert_eq!(shell_quote("simple/path"), "simple/path");
    assert_eq!(shell_quote("a b"), "'a b'");
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn token_creation_is_no_clobber_random_and_owner_only() {
    let first = Scratch::new("create-one");
    let paths = first.paths();
    let outcome = create_token(&paths, UserConsent::after_explicit_approval()).unwrap();
    assert!(outcome.created);
    assert_eq!(outcome.characters, 64);
    assert_eq!(outcome.mode, Some(0o600));
    let text = fs::read_to_string(&paths.token_path).unwrap();
    let token = text.trim();
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        inspect_directory(paths.token_path.parent().unwrap(), false).state,
        DirState::Private
    );

    let again = create_token(&paths, UserConsent::after_explicit_approval()).unwrap();
    assert!(!again.created);
    assert_eq!(fs::read_to_string(&paths.token_path).unwrap(), text);

    let second = Scratch::new("create-two");
    let other = create_token(&second.paths(), UserConsent::after_explicit_approval()).unwrap();
    assert!(other.created);
    assert_ne!(
        fs::read_to_string(&second.paths().token_path).unwrap(),
        text
    );
}

#[cfg(unix)]
#[test]
fn token_creation_refuses_symlinks_unsafe_files_and_unsafe_folders() {
    use std::os::unix::fs::PermissionsExt;

    let link = Scratch::new("create-link");
    let paths = link.paths();
    fs::create_dir_all(link.config_dir()).unwrap();
    let target = link.root.join("target");
    write_private(&target, &secret());
    std::os::unix::fs::symlink(&target, &paths.token_path).unwrap();
    assert!(matches!(
        create_token(&paths, UserConsent::after_explicit_approval()),
        Err(TokenError::Symlink(_))
    ));
    assert_eq!(fs::read_to_string(&target).unwrap(), secret());

    let loose = Scratch::new("create-loose");
    let paths = loose.paths();
    fs::create_dir_all(loose.config_dir()).unwrap();
    write_mode(&paths.token_path, &secret(), 0o644);
    assert!(matches!(
        create_token(&paths, UserConsent::after_explicit_approval()),
        Err(TokenError::Permissions(_))
    ));
    assert_eq!(
        fs::metadata(&paths.token_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );

    let folder = Scratch::new("create-folder");
    let paths = folder.paths();
    fs::create_dir_all(&paths.token_path).unwrap();
    assert!(matches!(
        create_token(&paths, UserConsent::after_explicit_approval()),
        Err(TokenError::NotRegularFile(_))
    ));

    let parent = Scratch::new("create-parent");
    let paths = parent.paths();
    fs::create_dir_all(parent.config_dir()).unwrap();
    fs::set_permissions(parent.config_dir(), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(
        create_token(&paths, UserConsent::after_explicit_approval()),
        Err(TokenError::ParentInsecure(_))
    ));
    assert!(!paths.token_path.exists());

    let invalid = Scratch::new("create-invalid");
    let paths = invalid.paths();
    fs::create_dir_all(invalid.config_dir()).unwrap();
    write_private(&paths.token_path, "short\n");
    assert!(matches!(
        create_token(&paths, UserConsent::after_explicit_approval()),
        Err(TokenError::InvalidContent(_))
    ));
    assert_eq!(fs::read_to_string(&paths.token_path).unwrap(), "short\n");
}

#[cfg(unix)]
fn fake_service(scratch: &Scratch, args_file: &Path) -> PathBuf {
    let script = scratch.root.join("bin/crtalo-service");
    let content = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ntrap 'exit 0' TERM\nwhile :; do sleep 1; done\n",
        args_file.display()
    );
    write_mode(&script, &content, 0o755);
    script
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

#[cfg(unix)]
#[test]
fn start_service_runs_a_child_with_the_safe_token_and_stops_it() {
    let scratch = Scratch::new("start-ok");
    let secret = put_token(&scratch);
    let token_text = fs::read_to_string(scratch.token_path()).unwrap();
    let args_file = scratch.root.join("args.txt");
    let mut paths = scratch.paths();
    paths.executable = fake_service(&scratch, &args_file);
    // free_port() releases its probe socket before start_service binds, so a parallel test
    // can grab the port in between (PortInUse). The port check runs before anything is
    // spawned, so pick a fresh port and retry in that case.
    // A parallel test process can briefly hold the fresh script open for writing, which
    // makes exec fail with ETXTBSY on Linux. Nothing has started in that case, so retry.
    let mut attempt = 0;
    let (mut service, port) = loop {
        let port = free_port();
        let options = ServiceStartOptions {
            port,
            startup_grace: Duration::from_millis(500),
            ..Default::default()
        };
        match start_service(&paths, &options, StartConsent::after_explicit_approval()) {
            Ok(service) => break (service, port),
            Err(StartError::PortInUse(_)) if attempt < 20 => {
                attempt += 1;
            }
            Err(StartError::Spawn(error)) if error.contains("Text file busy") && attempt < 20 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => panic!("cannot start the fake service: {error}"),
        }
    };
    assert!(service.pid() > 0);
    assert_eq!(service.port(), port);
    assert_eq!(service.url(), format!("http://127.0.0.1:{port}/mcp"));
    assert!(service.is_running());

    for _ in 0..100 {
        if args_file.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let recorded = fs::read_to_string(&args_file).unwrap();
    assert!(recorded.contains("--serve"));
    assert!(recorded.contains("--port"));
    assert!(recorded.contains(&port.to_string()));
    assert!(recorded.contains("--token-file"));
    assert!(recorded.contains("--data-dir"));
    assert!(recorded.contains(&paths.token_path.display().to_string()));
    assert!(!recorded.contains(&secret));
    assert!(!recorded.contains("Authorization"));

    service.stop(Duration::from_secs(2)).unwrap();
    assert!(!service.is_running());
    assert_eq!(
        fs::read_to_string(scratch.token_path()).unwrap(),
        token_text
    );
}

#[test]
fn start_service_refuses_before_spawning_when_setup_is_unsafe() {
    let scratch = Scratch::new("start-refuse");
    let options = ServiceStartOptions {
        port: free_port(),
        ..Default::default()
    };
    let paths = scratch.paths();
    assert!(matches!(
        start_service(&paths, &options, StartConsent::after_explicit_approval()),
        Err(StartError::TokenMissing(_))
    ));

    put_token(&scratch);
    let mut paths = scratch.paths();
    paths.executable = PathBuf::from("/definitely/missing/crtalo");
    assert!(matches!(
        start_service(&paths, &options, StartConsent::after_explicit_approval()),
        Err(StartError::ProgramMissing(_))
    ));

    let loose = Scratch::new("start-loose");
    fs::create_dir_all(loose.config_dir()).unwrap();
    write_mode(&loose.token_path(), &secret(), 0o644);
    assert!(matches!(
        start_service(
            &loose.paths(),
            &options,
            StartConsent::after_explicit_approval()
        ),
        Err(StartError::TokenUnsafe(_))
    ));

    let data = Scratch::new("start-data");
    put_token(&data);
    fs::create_dir_all(&data.paths().data_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&data.paths().data_dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut paths = data.paths();
    paths.executable = PathBuf::from("/bin/true");
    assert!(matches!(
        start_service(&paths, &options, StartConsent::after_explicit_approval()),
        Err(StartError::DataDirUnsafe(_))
    ));
}

#[test]
fn start_service_refuses_the_editor_port_and_a_busy_port() {
    let scratch = Scratch::new("start-port");
    put_token(&scratch);
    let mut paths = scratch.paths();
    paths.executable = PathBuf::from("/bin/true");
    for port in [0, DEFAULT_EDITOR_PORT] {
        let options = ServiceStartOptions {
            port,
            ..Default::default()
        };
        assert!(matches!(
            start_service(&paths, &options, StartConsent::after_explicit_approval()),
            Err(StartError::InvalidPort(_))
        ));
    }

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let options = ServiceStartOptions {
        port,
        startup_grace: Duration::from_millis(100),
        ..Default::default()
    };
    assert_eq!(
        start_service(&paths, &options, StartConsent::after_explicit_approval()).unwrap_err(),
        StartError::PortInUse(port)
    );
    drop(listener);
}

#[cfg(unix)]
#[test]
fn start_service_reports_an_immediate_exit() {
    let scratch = Scratch::new("start-exit");
    put_token(&scratch);
    let mut paths = scratch.paths();
    paths.executable = PathBuf::from("/bin/false");
    let options = ServiceStartOptions {
        port: free_port(),
        startup_grace: Duration::from_millis(500),
        ..Default::default()
    };
    assert!(matches!(
        start_service(&paths, &options, StartConsent::after_explicit_approval()),
        Err(StartError::Exited { code: Some(1) })
    ));
}

#[test]
fn live_probes_are_opt_in_per_probe_and_authenticated_means_connected() {
    let scratch = Scratch::new("live");
    let secret = put_token(&scratch);
    let command = CountCommand::new(Ok(CommandOutput {
        success: true,
        stdout: "1.2.3\n".into(),
        stderr: String::new(),
    }));
    let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
        server_name: SERVER_NAME.into(),
    });
    let report = inspect_authenticated_with(
        &scratch.env(),
        &InspectionConfig {
            opencode_program: Some(fake_cli(&scratch)),
            live: LiveMode::Both,
            ..Default::default()
        },
        AuthenticatedProbeConsent::after_explicit_approval(),
        Some(&command),
        Some(&endpoint),
    );
    assert_eq!(command.calls.load(Ordering::Relaxed), 1);
    assert_eq!(endpoint.calls.load(Ordering::Relaxed), 1);
    assert!(report.probe_authenticated);
    assert_eq!(*endpoint.seen_token.lock().unwrap(), Some(secret.clone()));
    assert!(
        check(&report, CheckId::OpenCodeCli)
            .detail
            .as_deref()
            .unwrap()
            .contains("1.2.3")
    );
    assert_eq!(
        check(&report, CheckId::ExternalService).status,
        CheckStatus::Ready
    );
    assert!(
        check(&report, CheckId::ExternalService)
            .summary
            .contains("authenticated MCP initialize")
    );
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains(&secret));
}

#[test]
fn ordinary_live_check_never_sends_the_token_to_a_listener() {
    let scratch = Scratch::new("ordinary-no-token");
    let secret = put_token(&scratch);
    let (port, handle) = serve_once(http_response("401 Unauthorized", ""));
    let report = inspect(
        &scratch.env(),
        &InspectionConfig {
            external_port: port,
            live: LiveMode::Endpoint,
            ..Default::default()
        },
    );
    let request = handle.join().unwrap();
    assert!(!request.to_ascii_lowercase().contains("authorization:"));
    assert!(!request.contains(&secret));
    assert!(!report.probe_authenticated);
    assert_eq!(
        report.service_probe,
        Some(ServiceReachability::AuthenticationUnverified {
            reason: "HTTP 401 without a token".into()
        })
    );
    let service = check(&report, CheckId::ExternalService);
    assert_eq!(service.status, CheckStatus::Unknown);
    assert!(service.summary.contains("unverified"));
    assert!(!service.summary.contains("connected"));
    assert!(service.hint.as_deref().unwrap().contains("separate"));
}

#[test]
fn consented_authentication_without_a_safe_token_sends_nothing() {
    let scratch = Scratch::new("auth-no-token");
    let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
        server_name: SERVER_NAME.into(),
    });
    let report = inspect_authenticated_with(
        &scratch.env(),
        &InspectionConfig {
            live: LiveMode::Endpoint,
            ..Default::default()
        },
        AuthenticatedProbeConsent::after_explicit_approval(),
        None,
        Some(&endpoint),
    );
    assert_eq!(endpoint.calls.load(Ordering::Relaxed), 0);
    assert!(report.service_probe.is_none());
    assert!(!report.probe_authenticated);
    let service = check(&report, CheckId::ExternalService);
    assert_eq!(service.status, CheckStatus::ActionNeeded);
    assert!(service.summary.contains("needs a valid token"));
}

#[test]
fn each_probe_distinguishes_the_endpoint_states() {
    let cases = [
        (
            ServiceReachability::AuthenticationUnverified {
                reason: "HTTP 401 without a token".into(),
            },
            CheckStatus::Unknown,
            "unverified",
        ),
        (
            ServiceReachability::TokenRejected,
            CheckStatus::ActionNeeded,
            "rejected",
        ),
        (
            ServiceReachability::NotListening,
            CheckStatus::ActionNeeded,
            "Nothing",
        ),
        (
            ServiceReachability::PortOccupiedUnverified {
                reason: "HTTP 404 from the MCP port".into(),
            },
            CheckStatus::Unknown,
            "unverified",
        ),
        (
            ServiceReachability::Failed {
                reason: "timeout".into(),
            },
            CheckStatus::Unknown,
            "did not complete",
        ),
    ];
    for (state, expected, word) in cases {
        let scratch = Scratch::new("states");
        put_token(&scratch);
        let endpoint = CountEndpoint::new(state);
        let command = CountCommand::new(Ok(CommandOutput {
            success: true,
            stdout: "1\n".into(),
            stderr: String::new(),
        }));
        let report = inspect_with(
            &scratch.env(),
            &InspectionConfig {
                live: LiveMode::Endpoint,
                ..Default::default()
            },
            Some(&command),
            Some(&endpoint),
        );
        let service = check(&report, CheckId::ExternalService);
        assert_eq!(service.status, expected, "{word}");
        assert!(service.summary.contains(word), "{}", service.summary);
        assert_eq!(command.calls.load(Ordering::Relaxed), 0);
        assert_eq!(endpoint.calls.load(Ordering::Relaxed), 1);
        assert_eq!(*endpoint.seen_token.lock().unwrap(), None);
        assert!(!report.probe_authenticated);
    }
}

#[test]
fn an_unauthenticated_initialize_is_not_called_connected() {
    let scratch = Scratch::new("no-token-probe");
    put_token(&scratch);
    let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
        server_name: SERVER_NAME.into(),
    });
    let report = inspect_with(
        &scratch.env(),
        &InspectionConfig {
            live: LiveMode::Endpoint,
            ..Default::default()
        },
        None,
        Some(&endpoint),
    );
    assert_eq!(*endpoint.seen_token.lock().unwrap(), None);
    assert!(!report.probe_authenticated);
    let service = check(&report, CheckId::ExternalService);
    assert_eq!(service.status, CheckStatus::Unknown);
    assert!(service.summary.contains("unverified"));
    assert!(!service.summary.contains("connected"));
    assert_eq!(
        report.service_probe,
        Some(ServiceReachability::PortOccupiedUnverified {
            reason:
                "the MCP initialize succeeded without a token; the documented service requires one"
                    .into()
        })
    );
}

#[test]
fn a_cli_only_check_does_not_touch_the_network() {
    let scratch = Scratch::new("cli-only");
    let command = CountCommand::new(Ok(CommandOutput {
        success: true,
        stdout: "1\n".into(),
        stderr: String::new(),
    }));
    let endpoint = CountEndpoint::new(ServiceReachability::Authenticated {
        server_name: SERVER_NAME.into(),
    });
    let report = inspect_with(
        &scratch.env(),
        &InspectionConfig {
            opencode_program: Some(fake_cli(&scratch)),
            live: LiveMode::Cli,
            ..Default::default()
        },
        Some(&command),
        Some(&endpoint),
    );
    assert_eq!(command.calls.load(Ordering::Relaxed), 1);
    assert_eq!(endpoint.calls.load(Ordering::Relaxed), 0);
    assert!(report.service_probe.is_none());
}

#[test]
fn editor_port_and_zero_port_are_refused() {
    for port in [0, DEFAULT_EDITOR_PORT] {
        let scratch = Scratch::new("ports");
        let report = inspect(
            &scratch.env(),
            &InspectionConfig {
                external_port: port,
                ..Default::default()
            },
        );
        assert_eq!(
            check(&report, CheckId::ExternalService).status,
            CheckStatus::Insecure
        );
        assert!(report.preview.is_none());
        assert!(report.preview_error.is_some());
    }
}

#[test]
fn status_lines_are_plain_and_serialisation_is_snake_case() {
    let scratch = Scratch::new("status");
    let report = inspection(&scratch, LiveMode::None);
    let text = report.to_text();
    assert!(text.contains("ACTION"));
    assert!(text.contains("Service token"));
    assert!(text.contains("->"));
    let value = serde_json::to_value(CheckStatus::ActionNeeded).unwrap();
    assert_eq!(value, "action_needed");
    let value = serde_json::to_value(CheckId::OpenCodeConfig).unwrap();
    assert_eq!(value, "open_code_config");
}

#[test]
fn opencode_config_override_wins_and_is_noted() {
    let scratch = Scratch::new("override");
    put_token(&scratch);
    let custom = scratch.root.join("custom/opencode.jsonc");
    fs::create_dir_all(custom.parent().unwrap()).unwrap();
    write_private(&custom, "{\"mcp\":{\"servers\":{}}}");
    let mut env = scratch.env();
    env.opencode_config = Some(custom.clone());
    let report = inspect(&env, &InspectionConfig::default());
    let config = report.config.as_ref().unwrap();
    assert_eq!(config.source, ConfigSource::EnvironmentOverride);
    assert_eq!(config.chosen, custom);
    let preview = report.preview.unwrap();
    assert!(preview.notes.iter().any(|n| n.contains("OPENCODE_CONFIG")));
}

#[test]
fn multiple_config_files_are_listed_and_noted() {
    let scratch = Scratch::new("multiple");
    put_token(&scratch);
    fs::create_dir_all(scratch.opencode_dir()).unwrap();
    write_private(&scratch.opencode_dir().join("opencode.jsonc"), "{}");
    write_private(&scratch.opencode_dir().join("opencode.json"), "{}");
    let report = inspection(&scratch, LiveMode::None);
    let config = report.config.as_ref().unwrap();
    assert_eq!(
        config
            .candidates
            .iter()
            .filter(|c| c.kind != ConfigFileKind::Missing)
            .count(),
        2
    );
    assert_eq!(config.chosen, scratch.opencode_dir().join("opencode.jsonc"));
    assert!(
        report
            .preview
            .unwrap()
            .notes
            .iter()
            .any(|n| n.contains("More than one"))
    );
}

#[test]
fn spawn_inspection_runs_off_the_calling_thread() {
    let scratch = Scratch::new("spawn");
    let handle = spawn_inspection(scratch.env(), InspectionConfig::default()).unwrap();
    let report = handle.join().unwrap();
    assert!(report.paths.is_some());
    assert!(report.preview.is_some());
}

fn http_response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn serve_once(response: String) -> (u16, std::thread::JoinHandle<String>) {
    use std::io::{BufRead, BufReader, Read as _, Write as _};

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request = String::new();
        let mut content_length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                content_length = value.trim().parse().unwrap_or(0);
            }
            request.push_str(&line);
        }
        if content_length > 0 {
            let mut body = vec![0_u8; content_length];
            reader.read_exact(&mut body).unwrap();
            request.push_str(&String::from_utf8_lossy(&body));
        }
        let mut writer = stream;
        writer.write_all(response.as_bytes()).unwrap();
        writer.flush().unwrap();
        request
    });
    (port, handle)
}

#[test]
fn system_probe_authenticates_only_an_identifying_mcp_server() {
    let body =
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"serverInfo\":{\"name\":\"crtalo-headless\"}}}";
    let (port, handle) = serve_once(http_response("200 OK", body));
    let secret = secret();
    let result =
        SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret), Duration::from_secs(2));
    assert_eq!(
        result,
        ServiceReachability::Authenticated {
            server_name: SERVER_NAME.into()
        }
    );
    let request = handle.join().unwrap();
    assert!(request.starts_with("POST /mcp HTTP/1.1"));
    assert!(request.contains("Authorization: Bearer "));
    assert!(request.contains(&secret));
    assert!(request.contains("\"method\":\"initialize\""));
}

#[test]
fn system_probe_distinguishes_unauthorized_and_unverified_ports() {
    let (port, handle) = serve_once(http_response("401 Unauthorized", ""));
    assert_eq!(
        SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2)),
        ServiceReachability::TokenRejected
    );
    handle.join().unwrap();

    let (port, handle) = serve_once(http_response(
        "200 OK",
        "{\"result\":{\"serverInfo\":{\"name\":\"another-service\"}}}",
    ));
    let result =
        SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2));
    assert!(matches!(
        result,
        ServiceReachability::PortOccupiedUnverified { .. }
    ));
    handle.join().unwrap();

    let (port, handle) = serve_once(http_response("200 OK", "not json"));
    let result =
        SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2));
    assert!(matches!(
        result,
        ServiceReachability::PortOccupiedUnverified { .. }
    ));
    handle.join().unwrap();

    let (port, handle) = serve_once("NOT HTTP AT ALL\r\n\r\n".into());
    let result =
        SystemEndpointProbe.probe("127.0.0.1", port, Some(&secret()), Duration::from_secs(2));
    assert!(matches!(
        result,
        ServiceReachability::PortOccupiedUnverified { .. }
    ));
    handle.join().unwrap();
}

#[test]
fn system_probe_reports_a_closed_port_as_not_listening() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    assert_eq!(
        SystemEndpointProbe.probe("127.0.0.1", port, None, Duration::from_millis(500)),
        ServiceReachability::NotListening
    );
    assert!(matches!(
        SystemEndpointProbe.probe("example.com", port, None, Duration::from_millis(500)),
        ServiceReachability::Failed { .. }
    ));
}

#[test]
fn mcp_server_identity_is_read_from_json_and_sse() {
    let json =
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"serverInfo\":{\"name\":\"crtalo-headless\"}}}";
    assert_eq!(mcp_server_name(json).as_deref(), Some(SERVER_NAME));
    let sse =
        "event: message\ndata: {\"result\":{\"serverInfo\":{\"name\":\"crtalo-headless\"}}}\n\n";
    assert_eq!(mcp_server_name(sse).as_deref(), Some(SERVER_NAME));
    assert_eq!(mcp_server_name("{\"result\":{}}"), None);
    assert_eq!(mcp_server_name("not mcp"), None);
}
