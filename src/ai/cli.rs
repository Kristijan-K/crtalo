//! Coding agents other than OpenCode. Each turn starts the agent's own print-mode program in the
//! private Location, with this run's canvas tools as an MCP server at `/mcp/run/<id>`. The run's
//! lifecycle (pictures, events, pause, finish, cleanup) stays in `ai.rs`; this file only runs the
//! child and reads its answer. Killing the child is how a cancelled turn stops.
use super::*;
use base64::Engine as _;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc::RecvTimeoutError;

/// The most that is read from a child's error output, kept for a failure message.
const STDERR_LIMIT: usize = 8 * 1024 * 1024;
/// How often a waiting turn tells the window it is still working.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);
/// How often a waiting turn checks whether it was cancelled.
const POLL: Duration = Duration::from_millis(200);
/// The environment variable Codex reads the run's bearer token from. The token is never an argument.
const CODEX_TOKEN_ENV: &str = "CRTALO_RUN_TOKEN";

/// What the setup and the model picker offer for an agent that is not OpenCode. They need no
/// network: the agent chooses its own model by default, and the field takes any name it accepts.
pub(super) fn models(agent: Agent) -> (Model, Vec<Model>) {
    let vision = has_vision(agent);
    let model = |id: &str, name: &str| Model {
        id: id.to_owned(),
        name: name.to_owned(),
        tools: true,
        vision,
        variants: vec![],
    };
    let default = model("", &format!("{} default", agent.name()));
    let aliases: &[&str] = match agent {
        Agent::Claude => &["sonnet", "opus", "haiku"],
        _ => &[],
    };
    let list = aliases.iter().map(|a| model(a, a)).collect();
    (default, list)
}

/// Whether the agent's model accepts pictures in this build. Antigravity and Gemini CLI run with
/// the words only, because their picture input is not wired up here.
fn has_vision(agent: Agent) -> bool {
    matches!(agent, Agent::Claude | Agent::Codex)
}

/// One turn on a coding agent, run with the agent's program from PATH.
pub(super) fn run(client: &Client, turn: &Turn, agent: Agent) -> Result<(), String> {
    run_with(client, turn, agent, PathBuf::from(agent.program()))
}

/// The same, with the program given. Tests put a fake program here.
pub(super) fn run_with(
    client: &Client,
    turn: &Turn,
    agent: Agent,
    program: PathBuf,
) -> Result<(), String> {
    let pictures = client.freeze_pictures(turn, has_vision(agent))?;
    let text = client.prompt_text(turn, &pictures)?;
    let cli_id = client
        .sessions
        .lock()
        .ok()
        .and_then(|s| s.get(&turn.id).and_then(|s| s.cli_id.clone()));
    // Claude and Codex keep their own history by ID, so they run in the Location itself. The other
    // two read project files from the working folder, so each run gets its own folder.
    let dir = match agent {
        Agent::Claude | Agent::Codex => client.location.clone(),
        _ => client.location.join(format!("{}.work", turn.id)),
    };
    let launch = Launch {
        program,
        dir,
        url: format!(
            "http://127.0.0.1:{}/mcp/run/{}",
            client.settings.mcp_port, turn.id
        ),
        token: client.server.token.clone(),
        run: turn.id.clone(),
        cli_id,
        follow_up: turn.follow_up,
        model: client.settings.agent_model.trim().to_owned(),
        pictures: pictures.iter().map(|(path, _)| path.clone()).collect(),
        system: canvas_api::editor_system(),
        text,
    };
    let invocation = invocation(agent, &launch)?;
    prepare(&invocation)?;
    let result = execute(client, turn, agent, &invocation);
    cleanup(&invocation);
    let session = result?;
    if let Some(session) = session
        && let Ok(mut sessions) = client.sessions.lock()
        && let Some(s) = sessions.get_mut(&turn.id)
    {
        s.cli_id = Some(session);
    }
    Ok(())
}

/// What one turn needs to start an agent. Paths are absolute; the run's ID and token are the
/// private endpoint's.
#[derive(Clone, Debug)]
pub(super) struct Launch {
    pub program: PathBuf,
    /// The folder the agent works in: the private Location, or a folder of this run.
    pub dir: PathBuf,
    /// This run's MCP endpoint, `http://127.0.0.1:<port>/mcp/run/<id>`.
    pub url: String,
    pub token: String,
    pub run: String,
    /// The agent's session: a Claude session UUID, or a Codex thread ID for a follow-up.
    pub cli_id: Option<String>,
    pub follow_up: bool,
    /// The agent's own model name; empty means its default.
    pub model: String,
    pub pictures: Vec<PathBuf>,
    /// The editor's instructions. Agents without a system-prompt flag receive them first.
    pub system: String,
    /// The request and its context, as the OpenCode run sends them.
    pub text: String,
}

/// A fully described child process, built without touching the disk or the process table.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Invocation {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub dir: PathBuf,
    /// Written to the child's standard input, which is then closed.
    pub stdin: Vec<u8>,
    /// Private files written before the run and removed after it. They may hold the bearer token.
    pub files: Vec<(PathBuf, Vec<u8>)>,
    /// Folders of this run, removed with everything in them after the run.
    pub dirs: Vec<PathBuf>,
}

fn invocation(agent: Agent, launch: &Launch) -> Result<Invocation, String> {
    match agent {
        Agent::Claude => claude(launch),
        Agent::Codex => codex(launch),
        Agent::Agy => agy(launch),
        Agent::Gemini => gemini(launch),
        Agent::OpenCode => Err("OpenCode does not run as a child process".into()),
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

fn with_model(args: &mut Vec<String>, flag: &str, model: &str) {
    if !model.is_empty() {
        args.push(flag.to_owned());
        args.push(model.to_owned());
    }
}

/// Claude Code: `claude -p` with stream-json in both directions. Its tools are off; the run's own
/// canvas server is the only tool it has. The prompt goes on stdin as one user message.
fn claude(launch: &Launch) -> Result<Invocation, String> {
    let config_path = launch.dir.join(format!("{}.mcp.json", launch.run));
    let config = json!({"mcpServers":{"crtalo":{
        "type":"http","url":launch.url,"headers":{"Authorization":bearer(&launch.token)}
    }}});
    let id = launch
        .cli_id
        .as_deref()
        .ok_or("That request can no longer be continued; start a new one")?;
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--input-format",
        "stream-json",
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
    ]
    .map(str::to_owned)
    .into();
    args.push(config_path.to_string_lossy().into_owned());
    // The editor agent's one tool: script (every drawing action is a function inside it).
    args.extend(
        [
            "--allowedTools",
            "mcp__crtalo__script",
            "--append-system-prompt",
        ]
        .map(str::to_owned),
    );
    args.push(launch.system.clone());
    args.push(
        if launch.follow_up {
            "--resume"
        } else {
            "--session-id"
        }
        .to_owned(),
    );
    args.push(id.to_owned());
    with_model(&mut args, "--model", &launch.model);
    Ok(Invocation {
        program: launch.program.clone(),
        args,
        env: vec![],
        dir: launch.dir.clone(),
        stdin: claude_stdin(&launch.text, &launch.pictures)?,
        files: vec![(
            config_path,
            serde_json::to_vec(&config).map_err(|e| e.to_string())?,
        )],
        dirs: vec![],
    })
}

/// One stream-json user message: the text, then each picture as an image block. Stdin is then closed.
pub(super) fn claude_stdin(text: &str, pictures: &[PathBuf]) -> Result<Vec<u8>, String> {
    let mut content = vec![json!({"type":"text","text":text})];
    for path in pictures {
        let bytes = fs::read(path).map_err(|e| format!("Cannot read a canvas picture: {e}"))?;
        let media_type = match path.extension().and_then(|e| e.to_str()) {
            Some("jpg" | "jpeg") => "image/jpeg",
            _ => "image/png",
        };
        content.push(json!({"type":"image","source":{
            "type":"base64","media_type":media_type,"data":STANDARD.encode(bytes)
        }}));
    }
    let message = json!({"type":"user","message":{"role":"user","content":content}});
    let mut line = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
    line.push(b'\n');
    Ok(line)
}

/// Codex: `codex exec --json`, with the editor's instructions as the start of the prompt, read from
/// stdin (`-`). The token comes from an environment variable named in the config.
fn codex(launch: &Launch) -> Result<Invocation, String> {
    let mut args: Vec<String> = vec!["exec".into()];
    if launch.follow_up {
        let thread = launch
            .cli_id
            .as_deref()
            .ok_or("That request can no longer be continued; start a new one")?;
        args.extend(["resume".into(), thread.to_owned()]);
    }
    args.extend(["--json".into(), "--skip-git-repo-check".into()]);
    if launch.follow_up {
        // `resume` takes no sandbox or directory flags; the session keeps its folder.
        args.extend(["-c".into(), "sandbox_mode=\"read-only\"".into()]);
    } else {
        args.extend(["-s".into(), "read-only".into()]);
        args.extend(["-C".into(), launch.dir.to_string_lossy().into_owned()]);
    }
    // One inline table replaces the person's whole `mcp_servers`, so the canvas is the only server
    // this run can reach, as `--strict-mcp-config` does for Claude Code.
    args.extend([
        "-c".to_owned(),
        format!(
            "mcp_servers={{crtalo={{url=\"{}\",bearer_token_env_var=\"{CODEX_TOKEN_ENV}\"}}}}",
            launch.url
        ),
    ]);
    with_model(&mut args, "-m", &launch.model);
    // `--image=` binds one value, so the prompt's `-` is never taken as a picture.
    for picture in &launch.pictures {
        args.push(format!("--image={}", picture.to_string_lossy()));
    }
    args.push("-".into());
    Ok(Invocation {
        program: launch.program.clone(),
        args,
        env: vec![(CODEX_TOKEN_ENV.into(), launch.token.clone())],
        dir: launch.dir.clone(),
        stdin: format!("{}\n\n{}", launch.system, launch.text).into_bytes(),
        files: vec![],
        dirs: vec![],
    })
}

/// Antigravity (`agy`): print mode with stream-json. The run's server is a project plugin in the
/// run's own folder. Not verified against a running agy here; see the notes in docs/agents.md.
fn agy(launch: &Launch) -> Result<Invocation, String> {
    let plugin = launch.dir.join(".agents/plugins/crtalo-run");
    let mcp = json!({"mcpServers":{"crtalo":{
        "url":launch.url,"headers":{"Authorization":bearer(&launch.token)}
    }}});
    let mut args: Vec<String> = vec![
        "-p".into(),
        format!("{}\n\n{}", launch.system, launch.text),
        "--output-format".into(),
        "stream-json".into(),
    ];
    // A follow-up continues the same conversation, so the agent remembers the earlier turn.
    if launch.follow_up
        && let Some(conversation) = &launch.cli_id
    {
        args.extend(["--conversation".into(), conversation.clone()]);
    }
    with_model(&mut args, "--model", &launch.model);
    Ok(Invocation {
        program: launch.program.clone(),
        args,
        env: vec![],
        dir: launch.dir.clone(),
        stdin: vec![],
        files: vec![
            (
                plugin.join("plugin.json"),
                br#"{"name":"crtalo-run"}"#.to_vec(),
            ),
            (
                plugin.join("mcp_config.json"),
                serde_json::to_vec(&mcp).map_err(|e| e.to_string())?,
            ),
        ],
        dirs: vec![launch.dir.clone()],
    })
}

/// Gemini CLI: print mode with stream-json. The run's server is in the run's `.gemini/settings.json`.
/// Not verified here: `gemini` cannot run on the machine this was written on.
fn gemini(launch: &Launch) -> Result<Invocation, String> {
    let settings = json!({"mcpServers":{"crtalo":{
        "httpUrl":launch.url,"headers":{"Authorization":bearer(&launch.token)}
    }}});
    let mut args: Vec<String> = vec![
        "-p".into(),
        format!("{}\n\n{}", launch.system, launch.text),
        "--output-format".into(),
        "stream-json".into(),
    ];
    with_model(&mut args, "--model", &launch.model);
    Ok(Invocation {
        program: launch.program.clone(),
        args,
        env: vec![],
        dir: launch.dir.clone(),
        stdin: vec![],
        files: vec![(
            launch.dir.join(".gemini/settings.json"),
            serde_json::to_vec(&settings).map_err(|e| e.to_string())?,
        )],
        dirs: vec![launch.dir.clone()],
    })
}

/// Writes the run's private files, creating their folders.
fn prepare(inv: &Invocation) -> Result<(), String> {
    for dir in &inv.dirs {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot prepare the AI folder: {e}"))?;
    }
    for (path, bytes) in &inv.files {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot prepare the AI folder: {e}"))?;
        }
        render::write_private(path, bytes)?;
    }
    Ok(())
}

/// Removes what `prepare` wrote. Best effort: a file the run left behind is harmless and is
/// overwritten by the next run.
fn cleanup(inv: &Invocation) {
    for (path, _) in &inv.files {
        let _ = fs::remove_file(path);
    }
    for dir in &inv.dirs {
        if dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with(".work"))
        {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// What the child's output said by the time it ended.
#[derive(Default, Debug, PartialEq)]
pub(super) struct Outcome {
    /// The final answer: Ok when the agent finished the request, Err with its message otherwise.
    pub result: Option<Result<(), String>>,
    /// The agent's session or thread ID, to continue it later.
    pub session: Option<String>,
    /// An error the agent reported on the way, used when it never gave a final answer.
    pub note: Option<String>,
}

/// Reads one line of the agent's stream-json output. Lines that are not JSON are ignored.
pub(super) fn parse(agent: Agent, line: &str, out: &mut Outcome) {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return;
    };
    match agent {
        Agent::Claude => claude_event(&value, out),
        Agent::Codex => codex_event(&value, out),
        _ => print_event(&value, out),
    }
}

/// The text of a failure, from the first field that carries one.
fn failure(value: &Value, fallback: &str) -> String {
    let text = value
        .pointer("/error/message")
        .or_else(|| value.get("error"))
        .or_else(|| value.get("message"))
        .or_else(|| value.get("result"))
        .or_else(|| value.pointer("/errors/0"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback);
    text.chars().take(400).collect()
}

/// Claude Code's `result` line: `subtype` success with `is_error` false is a finished request.
fn claude_event(value: &Value, out: &mut Outcome) {
    if value.get("type").and_then(Value::as_str) != Some("result") {
        return;
    }
    let ok = value.get("subtype").and_then(Value::as_str) == Some("success")
        && !value
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    out.result = Some(if ok {
        Ok(())
    } else {
        Err(failure(value, "Claude Code did not finish the request"))
    });
}

/// Codex's JSONL: `thread.started` names the thread, `turn.completed` or `turn.failed` ends the turn.
fn codex_event(value: &Value, out: &mut Outcome) {
    match value.get("type").and_then(Value::as_str) {
        Some("thread.started") => {
            out.session = value
                .get("thread_id")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        Some("turn.completed") => out.result = Some(Ok(())),
        Some("turn.failed") => {
            out.result = Some(Err(format!(
                "Codex could not complete the request: {}",
                failure(value, "check model and MCP configuration")
            )));
        }
        Some("error") => out.note = Some(failure(value, "Codex reported an error")),
        _ => {}
    }
}

/// Antigravity and Gemini print stream-json. A `result` line ends the turn; its `status` decides.
/// The field names are not verified against a running build.
fn print_event(value: &Value, out: &mut Outcome) {
    // Antigravity names the kind `event` and nests the result (`{"event":"result","result":{...}}`,
    // status `SUCCESS`, session `conversation_id`); Gemini CLI uses `type` and flat fields.
    let kind = value
        .get("type")
        .or_else(|| value.get("event"))
        .and_then(Value::as_str);
    let nested = value.get("result").filter(|r| r.is_object());
    let body = nested.unwrap_or(value);
    let session = body
        .get("session_id")
        .or_else(|| body.get("conversation_id"))
        .or_else(|| value.get("conversation_id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    match kind {
        Some("init") => out.session = session,
        Some("result") => {
            if session.is_some() {
                out.session = session;
            }
            let value = body;
            let status = value.get("status").and_then(Value::as_str);
            let ok = match status {
                Some(status) => status.eq_ignore_ascii_case("success"),
                None => !value
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            out.result = Some(if ok {
                Ok(())
            } else {
                Err(failure(value, "The agent did not finish the request"))
            });
        }
        _ => {}
    }
}

/// Starts the child, feeds it, and follows its output until it ends, the run is cancelled or it
/// fails. Returns the agent's session ID when it reported one.
fn execute(
    client: &Client,
    turn: &Turn,
    agent: Agent,
    inv: &Invocation,
) -> Result<Option<String>, String> {
    let name = agent.name();
    let mut command = Command::new(&inv.program);
    command
        .args(&inv.args)
        .current_dir(&inv.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &inv.env {
        command.env(key, value);
    }
    crate::process::hide_console(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot run {}: {e}", inv.program.display()))?;
    let stdin = child.stdin.take().ok_or("Missing child stdin")?;
    let payload = inv.stdin.clone();
    // Writing on its own thread: a child that never reads its input must not block the turn.
    let writer = std::thread::spawn(move || {
        let mut stdin = stdin;
        let _ = stdin.write_all(&payload);
    });
    let stdout = child.stdout.take().ok_or("Missing child stdout")?;
    let (lines_tx, lines) = std::sync::mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if lines_tx.send(line).is_err() {
                break;
            }
        }
    });
    let stderr = child.stderr.take().ok_or("Missing child stderr")?;
    let errors = std::thread::spawn(move || drain_limited(stderr, STDERR_LIMIT));

    let mut outcome = Outcome::default();
    let mut last_progress: Option<std::time::Instant> = None;
    let start = std::time::Instant::now();
    loop {
        match lines.recv_timeout(POLL) {
            Ok(line) => parse(agent, &line, &mut outcome),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if turn.control.stopped() || !client.is_active(turn) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cancelled".into());
        }
        if last_progress.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY) {
            let message = if turn.control.is_paused() {
                "Paused".to_owned()
            } else {
                format!("Working… {}s", start.elapsed().as_secs())
            };
            progress(client, &turn.id, message);
            last_progress = Some(std::time::Instant::now());
        }
    }
    let status = child
        .wait()
        .map_err(|e| format!("Cannot wait for {name}: {e}"))?;
    let _ = writer.join();
    let _ = reader.join();
    let stderr = errors.join().map_err(|_| "stderr reader failed")?;
    let stderr_line = stderr.ok().and_then(|bytes| {
        String::from_utf8_lossy(&bytes)
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.chars().take(400).collect::<String>())
    });
    match outcome.result {
        Some(Ok(())) => Ok(outcome.session),
        Some(Err(message)) => Err(message),
        None => Err(outcome
            .note
            .or(stderr_line)
            .unwrap_or_else(|| format!("{name} ended without an answer ({status})"))),
    }
}

/// Tells the window the turn is still working, as the OpenCode wait does.
fn progress(client: &Client, id: &str, message: String) {
    if let Ok(active) = client.server.active.lock()
        && let Some(run) = active.get(id)
    {
        let _ = run.tx.send(Event::Progress {
            session_id: id.to_owned(),
            message,
        });
        wake(&run.waker);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(agent: Agent) -> Launch {
        Launch {
            program: PathBuf::from(agent.program()),
            dir: PathBuf::from("/loc"),
            url: "http://127.0.0.1:7331/mcp/run/ses_a".into(),
            token: "tok".into(),
            run: "ses_a".into(),
            cli_id: Some("11111111-2222-3333-4444-555555555555".into()),
            follow_up: false,
            model: String::new(),
            pictures: vec![],
            system: "EDITOR".into(),
            text: "draw a box".into(),
        }
    }

    fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    }

    #[test]
    fn claude_models_are_the_default_and_three_aliases_and_need_no_network() {
        let (default, list) = models(Agent::Claude);
        assert_eq!(default.name, "Claude Code default");
        assert!(default.id.is_empty() && default.tools && default.vision);
        assert_eq!(
            list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["sonnet", "opus", "haiku"]
        );
        let (codex, list) = models(Agent::Codex);
        assert_eq!(codex.name, "Codex default");
        assert!(list.is_empty());
        assert!(!models(Agent::Gemini).0.vision);
        // The discovery entry point answers without asking anything on the network.
        let settings = Settings {
            agent: Agent::Claude,
            ..Settings::default()
        };
        let (default, list) = crate::ai::discover(&settings, None).unwrap();
        assert_eq!(default.name, "Claude Code default");
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn claude_runs_with_the_run_endpoint_and_a_private_config() {
        let mut l = launch(Agent::Claude);
        l.model = "sonnet".into();
        let inv = invocation(Agent::Claude, &l).unwrap();
        let args = &inv.args;
        for pair in [
            ("--output-format", "stream-json"),
            ("--input-format", "stream-json"),
            ("--tools", ""),
            ("--allowedTools", "mcp__crtalo__script"),
            ("--session-id", "11111111-2222-3333-4444-555555555555"),
            ("--model", "sonnet"),
        ] {
            assert_eq!(arg_after(args, pair.0), Some(pair.1), "{}", pair.0);
        }
        assert!(args.contains(&"--strict-mcp-config".to_owned()));
        assert!(!args.contains(&"--resume".to_owned()));
        assert_eq!(arg_after(args, "--append-system-prompt"), Some("EDITOR"));
        let (path, bytes) = &inv.files[0];
        assert_eq!(path, &PathBuf::from("/loc/ses_a.mcp.json"));
        assert_eq!(arg_after(args, "--mcp-config"), Some("/loc/ses_a.mcp.json"));
        let config: Value = serde_json::from_slice(bytes).unwrap();
        let entry = &config["mcpServers"]["crtalo"];
        assert_eq!(entry["url"], "http://127.0.0.1:7331/mcp/run/ses_a");
        assert_eq!(entry["headers"]["Authorization"], "Bearer tok");
        // The token lives in the private file, never on the command line.
        assert!(!args.iter().any(|a| a.contains("tok")));
    }

    #[test]
    fn claude_follow_up_resumes_the_same_session() {
        let mut l = launch(Agent::Claude);
        l.follow_up = true;
        let args = invocation(Agent::Claude, &l).unwrap().args;
        assert_eq!(
            arg_after(&args, "--resume"),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert!(!args.contains(&"--session-id".to_owned()));
        let mut none = launch(Agent::Claude);
        none.cli_id = None;
        assert!(invocation(Agent::Claude, &none).is_err());
    }

    #[test]
    fn the_claude_prompt_line_carries_the_text_and_each_picture() {
        let dir = std::env::temp_dir().join(format!("crtalo-cli-pic-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let png = dir.join("canvas.png");
        fs::write(&png, b"\x89PNG-test").unwrap();
        let line = claude_stdin("draw", std::slice::from_ref(&png)).unwrap();
        assert_eq!(line.last(), Some(&b'\n'));
        let value: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(value["type"], "user");
        assert_eq!(value["message"]["content"][0]["text"], "draw");
        let image = &value["message"]["content"][1];
        assert_eq!(image["type"], "image");
        assert_eq!(image["source"]["media_type"], "image/png");
        assert_eq!(
            STANDARD
                .decode(image["source"]["data"].as_str().unwrap())
                .unwrap(),
            b"\x89PNG-test"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_starts_read_only_and_resumes_by_thread() {
        let mut l = launch(Agent::Codex);
        l.cli_id = None;
        l.pictures = vec![PathBuf::from("/loc/ses_a.canvas.png")];
        let inv = invocation(Agent::Codex, &l).unwrap();
        assert_eq!(&inv.args[..2], ["exec", "--json"]);
        assert_eq!(arg_after(&inv.args, "-s"), Some("read-only"));
        assert_eq!(arg_after(&inv.args, "-C"), Some("/loc"));
        assert!(
            inv.args
                .contains(&"--image=/loc/ses_a.canvas.png".to_owned())
        );
        let servers: Vec<&String> = inv
            .args
            .iter()
            .filter(|a| a.starts_with("mcp_servers"))
            .collect();
        assert_eq!(
            servers,
            [&"mcp_servers={crtalo={url=\"http://127.0.0.1:7331/mcp/run/ses_a\",bearer_token_env_var=\"CRTALO_RUN_TOKEN\"}}".to_owned()],
            "one override replaces every server of the person's own config"
        );
        assert_eq!(inv.args.last().unwrap(), "-");
        assert_eq!(inv.env, [("CRTALO_RUN_TOKEN".to_owned(), "tok".to_owned())]);
        assert!(!inv.args.iter().any(|a| a == "tok" || a.ends_with("=tok")));
        assert!(String::from_utf8_lossy(&inv.stdin).starts_with("EDITOR\n\ndraw a box"));

        l.follow_up = true;
        l.cli_id = Some("thread-7".into());
        let resumed = invocation(Agent::Codex, &l).unwrap().args;
        assert_eq!(&resumed[..3], ["exec", "resume", "thread-7"]);
        assert!(!resumed.contains(&"-C".to_owned()));
        assert_eq!(
            arg_after(&resumed, "-c"),
            Some("sandbox_mode=\"read-only\"")
        );
    }

    #[test]
    fn codex_events_report_success_failure_and_the_thread() {
        let mut out = Outcome::default();
        parse(
            Agent::Codex,
            r#"{"type":"thread.started","thread_id":"th-1"}"#,
            &mut out,
        );
        parse(Agent::Codex, r#"{"type":"turn.completed"}"#, &mut out);
        assert_eq!(out.session.as_deref(), Some("th-1"));
        assert_eq!(out.result, Some(Ok(())));

        let mut out = Outcome::default();
        parse(Agent::Codex, "not json", &mut out);
        parse(
            Agent::Codex,
            r#"{"type":"turn.failed","error":{"message":"model unavailable"}}"#,
            &mut out,
        );
        assert!(matches!(&out.result, Some(Err(m)) if m.contains("model unavailable")));
    }

    #[test]
    fn claude_result_lines_decide_the_outcome() {
        let mut out = Outcome::default();
        parse(
            Agent::Claude,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#,
            &mut out,
        );
        assert_eq!(out.result, Some(Ok(())));
        let mut out = Outcome::default();
        parse(
            Agent::Claude,
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Rate limited"}"#,
            &mut out,
        );
        assert_eq!(out.result, Some(Err("Rate limited".into())));
    }

    #[test]
    fn print_agents_read_their_result_status() {
        let mut out = Outcome::default();
        parse(
            Agent::Gemini,
            r#"{"type":"init","session_id":"g1"}"#,
            &mut out,
        );
        parse(
            Agent::Gemini,
            r#"{"type":"result","status":"error","error":{"message":"no quota"}}"#,
            &mut out,
        );
        assert_eq!(out.session.as_deref(), Some("g1"));
        assert_eq!(out.result, Some(Err("no quota".into())));
    }

    /// Lines as a real `agy -p --output-format stream-json` prints them.
    #[test]
    fn antigravity_events_end_the_turn_and_name_the_conversation() {
        let mut out = Outcome::default();
        for line in [
            r#"{"event":"init","conversation_id":"c-1","init":{"cwd":"/loc","tools":["crtalo"]}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c-1","state":"DONE"}}"#,
            r#"{"event":"result","result":{"conversation_id":"c-1","status":"SUCCESS","response":"OK"}}"#,
        ] {
            parse(Agent::Agy, line, &mut out);
        }
        assert_eq!(out.session.as_deref(), Some("c-1"));
        assert_eq!(out.result, Some(Ok(())));

        let mut failed = Outcome::default();
        parse(
            Agent::Agy,
            r#"{"event":"result","result":{"conversation_id":"c-1","status":"ERROR","error":{"message":"quota"}}}"#,
            &mut failed,
        );
        assert_eq!(failed.result, Some(Err("quota".into())));
    }

    #[test]
    fn an_antigravity_follow_up_continues_the_conversation() {
        let mut l = launch(Agent::Agy);
        l.follow_up = true;
        l.cli_id = Some("c-1".into());
        let args = invocation(Agent::Agy, &l).unwrap().args;
        assert_eq!(arg_after(&args, "--conversation"), Some("c-1"));
        l.follow_up = false;
        let args = invocation(Agent::Agy, &l).unwrap().args;
        assert!(!args.contains(&"--conversation".to_owned()));
    }

    #[test]
    fn gemini_and_agy_write_their_server_into_the_run_folder() {
        let mut l = launch(Agent::Gemini);
        l.dir = PathBuf::from("/loc/ses_a.work");
        let inv = invocation(Agent::Gemini, &l).unwrap();
        assert_eq!(
            inv.files[0].0,
            PathBuf::from("/loc/ses_a.work/.gemini/settings.json")
        );
        let settings: Value = serde_json::from_slice(&inv.files[0].1).unwrap();
        assert_eq!(settings["mcpServers"]["crtalo"]["httpUrl"], l.url.as_str());
        assert!(inv.args.contains(&"stream-json".to_owned()));
        assert!(!inv.args.iter().any(|a| a.contains("dangerously")));

        let agy = invocation(Agent::Agy, &l).unwrap();
        assert!(agy.files.iter().any(|(p, _)| p.ends_with("plugin.json")));
        assert!(
            agy.files
                .iter()
                .any(|(p, _)| p.ends_with("mcp_config.json"))
        );
        assert_eq!(
            arg_after(&agy.args, "-p").map(|p| p.starts_with("EDITOR")),
            Some(true)
        );
    }

    #[cfg(unix)]
    fn fake(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A client whose one active run is `ses_own`, with the given agent settings.
    #[cfg(unix)]
    fn harness(agent: Agent, dir: &Path) -> (Client, Turn, Arc<Mutex<HashMap<String, Run>>>) {
        let (server, _rx) = crate::mcp::tests::state(Document::default(), Mode::Draw);
        let active = server.active.clone();
        let control = active
            .lock()
            .unwrap()
            .get("ses_own")
            .unwrap()
            .control
            .clone();
        let settings = Settings {
            agent,
            agent_model: String::new(),
            mcp_port: 7399,
            ..Settings::default()
        };
        let mut sessions = HashMap::new();
        sessions.insert(
            "ses_own".to_owned(),
            Session {
                settings: settings.clone(),
                mode: Mode::Draw,
                scope: Scope::default(),
                owned: vec![],
                turn: Arc::default(),
                started: std::time::Instant::now(),
                cli_id: Some("11111111-2222-3333-4444-555555555555".into()),
            },
        );
        let client = Client {
            settings,
            server,
            location: dir.to_path_buf(),
            sessions: Arc::new(Mutex::new(sessions)),
        };
        let turn = Turn {
            id: "ses_own".into(),
            text: "draw a box".into(),
            document: Document::default(),
            control,
            follow_up: false,
            style: None,
        };
        (client, turn, active)
    }

    #[cfg(unix)]
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crtalo-cli-{name}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    #[cfg(unix)]
    fn a_claude_turn_succeeds_and_passes_the_flags_and_removes_its_config() {
        let dir = scratch("claude-ok");
        let record = dir.join("record");
        // Records its arguments, the mode and the contents of the config file, and reads stdin.
        let program = fake(
            &dir,
            "claude",
            &format!(
                "for a in \"$@\"; do if [ \"$prev\" = --mcp-config ]; then cp \"$a\" '{rec}/config.json'; stat -c %a \"$a\" > '{rec}/mode'; fi; prev=\"$a\"; done\n\
                 printf '%s\\n' \"$@\" > '{rec}/args'\n\
                 cat > '{rec}/stdin'\n\
                 printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"done\"}}'",
                rec = record.display()
            ),
        );
        fs::create_dir_all(&record).unwrap();
        let (client, turn, _) = harness(Agent::Claude, &dir);
        run_with(&client, &turn, Agent::Claude, program).unwrap();
        let args = fs::read_to_string(record.join("args")).unwrap();
        assert!(args.contains("--session-id\n11111111-2222-3333-4444-555555555555"));
        assert!(args.contains("--tools\n\n"));
        let mode = fs::read_to_string(record.join("mode")).unwrap();
        assert_eq!(
            mode.trim(),
            "600",
            "the config holds the token and is private"
        );
        let config = fs::read_to_string(record.join("config.json")).unwrap();
        assert!(config.contains("/mcp/run/ses_own") && config.contains("Bearer"));
        assert!(
            !dir.join("ses_own.mcp.json").exists(),
            "removed after the turn"
        );
        let stdin = fs::read_to_string(record.join("stdin")).unwrap();
        assert!(stdin.contains("\"draw a box"), "{stdin}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_claude_failure_result_is_the_turn_error() {
        let dir = scratch("claude-fail");
        let program = fake(
            &dir,
            "claude",
            "cat > /dev/null\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"Credit balance too low\"}'",
        );
        let (client, turn, _) = harness(Agent::Claude, &dir);
        let error = run_with(&client, &turn, Agent::Claude, program).unwrap_err();
        assert_eq!(error, "Credit balance too low");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_claude_follow_up_resumes_with_the_same_uuid() {
        let dir = scratch("claude-resume");
        let record = dir.join("args");
        let program = fake(
            &dir,
            "claude",
            &format!(
                "printf '%s\\n' \"$@\" > '{}'\ncat > /dev/null\nprintf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}}'",
                record.display()
            ),
        );
        let (client, mut turn, _) = harness(Agent::Claude, &dir);
        turn.follow_up = true;
        run_with(&client, &turn, Agent::Claude, program).unwrap();
        let args = fs::read_to_string(&record).unwrap();
        assert!(args.contains("--resume\n11111111-2222-3333-4444-555555555555"));
        assert!(!args.contains("--session-id"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn cancelling_kills_the_child_and_the_turn_reports_cancelled() {
        let dir = scratch("cancel");
        // Prints progress, then would wait a long time; `exec` makes sleep the process killed.
        let program = fake(
            &dir,
            "claude",
            "cat > /dev/null\nprintf '%s\\n' '{\"type\":\"system\"}'\nexec sleep 30",
        );
        let (client, turn, active) = harness(Agent::Claude, &dir);
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            // What cancel does: the run leaves the active set and its control stops.
            active.lock().unwrap().clear();
        });
        let start = std::time::Instant::now();
        let error = run_with(&client, &turn, Agent::Claude, program).unwrap_err();
        stopper.join().unwrap();
        assert_eq!(error, "Cancelled");
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            start.elapsed()
        );
        assert!(!dir.join("ses_own.mcp.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn codex_records_the_thread_for_a_follow_up() {
        let dir = scratch("codex");
        let program = fake(
            &dir,
            "codex",
            "cat > /dev/null\nprintf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"th-42\"}'\nprintf '%s\\n' '{\"type\":\"turn.completed\"}'",
        );
        let (client, turn, _) = harness(Agent::Codex, &dir);
        run_with(&client, &turn, Agent::Codex, program).unwrap();
        let sessions = client.sessions.lock().unwrap();
        assert_eq!(
            sessions["ses_own"].cli_id.as_deref(),
            Some("th-42"),
            "the next turn resumes this thread"
        );
        drop(sessions);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_codex_failure_names_the_error() {
        let dir = scratch("codex-fail");
        let program = fake(
            &dir,
            "codex",
            "cat > /dev/null\nprintf '%s\\n' '{\"type\":\"turn.failed\",\"error\":{\"message\":\"usage limit\"}}'",
        );
        let (client, turn, _) = harness(Agent::Codex, &dir);
        let error = run_with(&client, &turn, Agent::Codex, program).unwrap_err();
        assert!(error.contains("usage limit"), "{error}");
        fs::remove_dir_all(dir).unwrap();
    }
}
