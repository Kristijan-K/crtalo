//! `crtalo mcp`: a stdio MCP server for agents that start a command rather than read a URL (Claude
//! Code, Codex, Antigravity, Gemini CLI). It reads newline-delimited JSON-RPC from standard input and
//! posts each message to the background service at `http://127.0.0.1:<port>/mcp`, with the service
//! token. The bridge reads the token file itself, so the token is in no agent's config and on no
//! command line. It is never written to standard output or standard error.
//!
//! The service keeps no session, so every forwarded request carries the agent's name, taken from the
//! `clientInfo.name` of `initialize`, in `X-Crtalo-Client`. The service labels a window's chat with it.

use crate::agents::CLIENT_HEADER;
use crate::paths;
use crate::service_manager;
use crate::setup_assistant::{DEFAULT_EXTERNAL_PORT, TOKEN_FILE_NAME};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long one forwarded request may wait for the service. A drawing that waits its turn can be slow.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
/// JSON-RPC's code for a server-side failure. Every failure the bridge answers itself uses it.
const SERVER_ERROR: i64 = -32000;
/// JSON-RPC's code for a line that is not JSON.
const PARSE_ERROR: i64 = -32700;
const USAGE: &str = "Usage: crtalo mcp [--port N] [--token-file PATH]";

/// Where forwarded messages go, and the file the token is read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub port: u16,
    pub token_file: PathBuf,
}

/// Why a forwarded message got no reply from the service. None of these carries the token.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The token file is missing, unreadable or empty.
    NoToken(PathBuf),
    /// Nothing listens on the port.
    NotRunning,
    /// The service answered 401: the token does not match the one it runs with.
    Rejected,
    /// Anything else, with a short reason.
    Other(String),
}

/// The service as the bridge sees it. Tests implement it without a network.
pub trait Forward {
    /// Posts one JSON-RPC message with the agent's name. `Ok(None)` when the service sends no reply.
    fn post(&self, body: &str, client: Option<&str>) -> Result<Option<String>, Failure>;
}

/// Forwards over HTTP to the loopback service, reading the token from its file for each request.
pub struct Http {
    url: String,
    token_file: PathBuf,
    client: reqwest::blocking::Client,
}

impl Http {
    pub fn new(target: &Target) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            // Only the loopback service is ever reached: no proxy, and no redirect that could carry the token.
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|error| format!("cannot start the HTTP client: {error}"))?;
        Ok(Self {
            url: service_url(target.port),
            token_file: target.token_file.clone(),
            client,
        })
    }
}

impl Forward for Http {
    fn post(&self, body: &str, client: Option<&str>) -> Result<Option<String>, Failure> {
        let token = read_token(&self.token_file)?;
        let mut request = self
            .client
            .post(&self.url)
            .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_owned());
        if let Some(name) = client {
            request = request.header(CLIENT_HEADER, name);
        }
        let response = request.send().map_err(|error| {
            if error.is_connect() {
                Failure::NotRunning
            } else {
                Failure::Other(error.without_url().to_string())
            }
        })?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(Failure::Rejected);
        }
        if status == reqwest::StatusCode::ACCEPTED {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(Failure::Other(format!("HTTP {}", status.as_u16())));
        }
        let text = response
            .text()
            .map_err(|error| Failure::Other(error.without_url().to_string()))?;
        if text.trim().is_empty() {
            return Ok(None);
        }
        // One message per line on standard output, so the reply is parsed and written compactly.
        let value: Value = serde_json::from_str(text.trim())
            .map_err(|_| Failure::Other("a reply that is not JSON".into()))?;
        Ok(Some(value.to_string()))
    }
}

/// The MCP address of the service on this computer. Shared with `crtalo selftest`.
pub(crate) fn service_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

fn read_token(path: &Path) -> Result<String, Failure> {
    let token = std::fs::read_to_string(path).map_err(|_| Failure::NoToken(path.to_owned()))?;
    let token = token.trim();
    if token.is_empty() {
        return Err(Failure::NoToken(path.to_owned()));
    }
    Ok(token.to_owned())
}

/// The text an agent shows for a failure, with the step the person takes next.
pub fn explain(failure: &Failure) -> String {
    match failure {
        Failure::NoToken(path) => format!(
            "Crtalo service token not found at {}. Create one in Crtalo: Settings > Agent connections, or run `crtalo service install --create-token`.",
            path.display()
        ),
        Failure::NotRunning => {
            "Crtalo service is not running. Run `crtalo service start`.".to_owned()
        }
        Failure::Rejected => "Crtalo service token was rejected. The token file does not match the one the service runs with: create a new token in Crtalo (Settings > Agent connections), then run `crtalo service restart`.".to_owned(),
        Failure::Other(reason) => format!(
            "Crtalo service did not answer ({reason}). Run `crtalo doctor` to see what is wrong."
        ),
    }
}

fn error_reply(id: Value, code: i64, message: &str) -> String {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string()
}

fn write_line(output: &mut impl Write, line: &str) -> io::Result<()> {
    writeln!(output, "{line}")?;
    output.flush()
}

/// Answers each line of `input` until it ends. A request gets exactly one line back; a notification
/// (no `id`) gets nothing back, even when it fails. Only a failure to read or write ends the loop.
pub fn serve(
    input: impl BufRead,
    output: &mut impl Write,
    forward: &dyn Forward,
) -> io::Result<()> {
    let mut client: Option<String> = None;
    for line in input.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(_) => {
                write_line(
                    output,
                    &error_reply(Value::Null, PARSE_ERROR, "Parse error"),
                )?;
                continue;
            }
        };
        if message.get("method").and_then(Value::as_str) == Some("initialize")
            && let Some(name) = message
                .pointer("/params/clientInfo/name")
                .and_then(Value::as_str)
        {
            client = Some(name.to_owned());
        }
        let id = message.get("id").cloned();
        match forward.post(line, client.as_deref()) {
            Ok(Some(reply)) => write_line(output, &reply)?,
            Ok(None) => {}
            Err(failure) => {
                if let Some(id) = id {
                    write_line(output, &error_reply(id, SERVER_ERROR, &explain(&failure)))?;
                }
            }
        }
    }
    Ok(())
}

/// Runs `crtalo mcp`, reading standard input until it ends. Returns None for any other subcommand.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("mcp") {
        return None;
    }
    Some(parse(&args[1..]).and_then(|target| {
        let forward = Http::new(&target)?;
        let stdin = io::stdin();
        let mut stdout = io::stdout().lock();
        serve(stdin.lock(), &mut stdout, &forward).map_err(|error| format!("stdio: {error}"))
    }))
}

/// The port and token file: `--port` and `--token-file` when given, else the installed service's
/// port (7332 when none is installed) and the token file the service uses.
pub fn parse(args: &[String]) -> Result<Target, String> {
    let mut port = None;
    let mut token_file = None;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--port" => {
                let value = words
                    .next()
                    .ok_or_else(|| format!("--port needs a number. {USAGE}"))?;
                port = Some(
                    value
                        .parse::<u16>()
                        .ok()
                        .filter(|port| *port != 0)
                        .ok_or_else(|| format!("Invalid --port {value}. {USAGE}"))?,
                );
            }
            "--token-file" => {
                let value = words
                    .next()
                    .ok_or_else(|| format!("--token-file needs a path. {USAGE}"))?;
                token_file = Some(PathBuf::from(value));
            }
            other => return Err(format!("Unknown option {other}. {USAGE}")),
        }
    }
    target(port, token_file)
}

/// The target from an optional port and token file. The port is the first of: `port` (a `--port`),
/// `CRTALO_SERVICE_PORT`, the installed service's port, then 7332. The token file is the service's own
/// file in this folder set (so `CRTALO_HOME` moves it too). Shared with `crtalo selftest`.
pub(crate) fn target(port: Option<u16>, token_file: Option<PathBuf>) -> Result<Target, String> {
    let dirs = paths::try_current()?;
    let env = service_port_override()?;
    let installed = service_manager::installed_port(&dirs);
    Ok(Target {
        port: pick_port(port, env, installed),
        token_file: token_file.unwrap_or_else(|| dirs.config.join(TOKEN_FILE_NAME)),
    })
}

/// The first port that is given: explicit, from the environment, installed, else the default.
fn pick_port(explicit: Option<u16>, env: Option<u16>, installed: Option<u16>) -> u16 {
    explicit
        .or(env)
        .or(installed)
        .unwrap_or(DEFAULT_EXTERNAL_PORT)
}

/// The port named by `CRTALO_SERVICE_PORT`, read from the environment. Unset or blank means no override.
/// A value that is not a port from 1 to 65535 is refused with a message that names it.
pub fn service_port_override() -> Result<Option<u16>, String> {
    service_port_from(std::env::var("CRTALO_SERVICE_PORT").ok().as_deref())
}

/// The override for one value of `CRTALO_SERVICE_PORT` (None when it is not set).
pub(crate) fn service_port_from(value: Option<&str>) -> Result<Option<u16>, String> {
    let Some(text) = value.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    text.parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .map(Some)
        .ok_or_else(|| {
            format!("CRTALO_SERVICE_PORT must be a port number from 1 to 65535, not {text:?}.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::{BufReader, Read};
    use std::net::{TcpListener, TcpStream};

    /// A request the test server received.
    #[derive(Debug, Clone)]
    struct Seen {
        headers: Vec<(String, String)>,
        body: String,
    }

    impl Seen {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        }
    }

    /// Serves one scripted response per connection on 127.0.0.1, and records each request.
    fn scripted(
        responses: Vec<(&'static str, String)>,
    ) -> (u16, std::thread::JoinHandle<Vec<Seen>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().expect("accept");
                seen.push(read_request(&mut stream));
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = std::io::Write::write_all(&mut stream, reply.as_bytes());
            }
            seen
        });
        (port, handle)
    }

    fn read_request(stream: &mut TcpStream) -> Seen {
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        reader.read_line(&mut line).expect("request line");
        let mut headers = Vec::new();
        let mut length = 0;
        loop {
            line.clear();
            reader.read_line(&mut line).expect("header");
            let text = line.trim_end();
            if text.is_empty() {
                break;
            }
            if let Some((name, value)) = text.split_once(':') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_owned();
                if name == "content-length" {
                    length = value.parse().unwrap_or(0);
                }
                headers.push((name, value));
            }
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).expect("body");
        Seen {
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }

    fn token_file(token: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("crtalo-bridge-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("service-token");
        std::fs::write(&path, format!("{token}\n")).expect("token");
        path
    }

    fn forward_to(port: u16, token_file: PathBuf) -> Http {
        Http::new(&Target { port, token_file }).expect("client")
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef-secret";

    fn run(input: &str, forward: &dyn Forward) -> String {
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, forward).expect("serve");
        String::from_utf8(out).expect("utf8")
    }

    #[test]
    fn a_request_is_forwarded_with_the_bearer_token_and_no_origin_and_its_reply_returned() {
        let reply = r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#;
        let (port, server) = scripted(vec![("200 OK", reply.to_owned())]);
        let forward = forward_to(port, token_file(TOKEN));
        let request = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let out = run(&format!("{request}\n"), &forward);
        let seen = server.join().expect("server");

        assert_eq!(
            serde_json::from_str::<Value>(out.trim()).unwrap(),
            serde_json::from_str::<Value>(reply).unwrap()
        );
        assert_eq!(out.lines().count(), 1, "one line per reply: {out}");
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str())
        );
        assert_eq!(seen[0].header("content-type"), Some("application/json"));
        assert_eq!(
            seen[0].header("origin"),
            None,
            "no Origin header may be sent"
        );
        assert_eq!(seen[0].header(&CLIENT_HEADER.to_ascii_lowercase()), None);
        assert_eq!(seen[0].body, request);
    }

    #[test]
    fn a_notification_gets_no_line_back_when_the_service_answers_202() {
        let (port, server) = scripted(vec![("202 Accepted", String::new())]);
        let forward = forward_to(port, token_file(TOKEN));
        let out = run(
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            &forward,
        );
        server.join().expect("server");
        assert_eq!(out, "");
    }

    #[test]
    fn a_refused_connection_is_a_json_rpc_error_that_says_how_to_start_the_service() {
        // Bind and drop a listener so the port is free and nothing answers on it.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let forward = forward_to(port, token_file(TOKEN));
        let out = run(
            "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/list\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            &forward,
        );
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 1, "only the request is answered: {out}");
        let reply: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(reply["id"], json!(7));
        assert_eq!(reply["error"]["code"], json!(-32000));
        let message = reply["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("Crtalo service is not running"),
            "{message}"
        );
        assert!(message.contains("crtalo service start"), "{message}");
        assert!(!out.contains(TOKEN));
    }

    #[test]
    fn a_rejected_token_is_a_json_rpc_error_that_says_what_to_do_without_the_token() {
        let (port, server) = scripted(vec![("401 Unauthorized", String::new())]);
        let forward = forward_to(port, token_file(TOKEN));
        let out = run(
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n",
            &forward,
        );
        server.join().expect("server");
        let reply: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(reply["id"], json!(3));
        let message = reply["error"]["message"].as_str().unwrap();
        assert!(message.contains("token was rejected"), "{message}");
        assert!(message.contains("crtalo service restart"), "{message}");
        assert!(!out.contains(TOKEN));
    }

    #[test]
    fn a_missing_token_file_is_explained_and_never_read_into_the_output() {
        let missing = std::env::temp_dir().join("crtalo-no-such-token-file/service-token");
        let forward = forward_to(9, missing.clone());
        let out = run(
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\"}\n",
            &forward,
        );
        let reply: Value = serde_json::from_str(out.trim()).unwrap();
        let message = reply["error"]["message"].as_str().unwrap();
        assert!(message.contains("token not found"), "{message}");
        assert!(
            message.contains(&missing.display().to_string()),
            "{message}"
        );
    }

    #[test]
    fn the_agent_name_from_initialize_is_sent_on_every_later_request() {
        let init_reply = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18"}}"#;
        let (port, server) = scripted(vec![
            ("200 OK", init_reply.to_owned()),
            ("202 Accepted", String::new()),
            (
                "200 OK",
                r#"{"jsonrpc":"2.0","id":2,"result":{}}"#.to_owned(),
            ),
        ]);
        let forward = forward_to(port, token_file(TOKEN));
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"claude-code","version":"1.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
        );
        run(input, &forward);
        let seen = server.join().expect("server");
        assert_eq!(seen.len(), 3);
        for request in &seen {
            assert_eq!(request.header("x-crtalo-client"), Some("claude-code"));
        }
    }

    #[test]
    fn a_parse_error_is_answered_locally_and_the_loop_goes_on() {
        struct Nothing;
        impl Forward for Nothing {
            fn post(&self, _: &str, _: Option<&str>) -> Result<Option<String>, Failure> {
                Ok(None)
            }
        }
        let out = run("not json\n", &Nothing);
        let reply: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(reply["error"]["code"], json!(PARSE_ERROR));
        assert_eq!(reply["id"], Value::Null);
    }

    #[test]
    fn the_token_is_never_printed_even_when_the_service_answers_with_an_error_status() {
        let (port, server) = scripted(vec![("500 Internal Server Error", String::new())]);
        let forward = forward_to(port, token_file(TOKEN));
        let mut out = Vec::new();
        let err = serve(
            "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/list\"}\n".as_bytes(),
            &mut out,
            &forward,
        );
        server.join().expect("server");
        assert!(err.is_ok());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("HTTP 500"), "{text}");
        assert!(!text.contains(TOKEN));
    }

    #[test]
    fn parse_takes_the_port_and_token_file_or_defaults() {
        let args = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let target = parse(&args(&["--port", "7600", "--token-file", "/x/token"])).unwrap();
        assert_eq!(target.port, 7600);
        assert_eq!(target.token_file, PathBuf::from("/x/token"));
        assert!(parse(&args(&["--port", "0"])).is_err());
        assert!(parse(&args(&["--port", "many"])).is_err());
        assert!(
            parse(&args(&["--nope"]))
                .unwrap_err()
                .contains("Usage: crtalo mcp")
        );
        assert!(run_cli(&args(&["connect"])).is_none());
    }

    #[test]
    fn the_writer_sees_each_reply_flushed_as_one_line() {
        struct Counting(RefCell<Vec<u8>>, RefCell<usize>);
        impl Write for Counting {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.borrow_mut().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                *self.1.borrow_mut() += 1;
                Ok(())
            }
        }
        struct Fixed;
        impl Forward for Fixed {
            fn post(&self, _: &str, _: Option<&str>) -> Result<Option<String>, Failure> {
                Ok(Some("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}".into()))
            }
        }
        let mut writer = Counting(RefCell::new(Vec::new()), RefCell::new(0));
        serve(
            "{\"id\":1,\"method\":\"a\"}\n{\"id\":1,\"method\":\"b\"}\n".as_bytes(),
            &mut writer,
            &Fixed,
        )
        .unwrap();
        assert_eq!(*writer.1.borrow(), 2);
        let text = String::from_utf8(writer.0.into_inner()).unwrap();
        assert_eq!(text.lines().count(), 2);
    }
}

#[cfg(test)]
mod port_tests {
    use super::*;

    #[test]
    fn the_port_precedence_is_explicit_then_environment_then_installed_then_default() {
        assert_eq!(pick_port(Some(1), Some(2), Some(3)), 1, "--port wins");
        assert_eq!(
            pick_port(None, Some(2), Some(3)),
            2,
            "CRTALO_SERVICE_PORT beats the installed port"
        );
        assert_eq!(
            pick_port(None, None, Some(3)),
            3,
            "the installed port beats the default"
        );
        assert_eq!(pick_port(None, None, None), DEFAULT_EXTERNAL_PORT);
    }

    #[test]
    fn the_environment_port_is_read_and_invalid_values_are_refused_by_name() {
        assert_eq!(service_port_from(None), Ok(None));
        assert_eq!(
            service_port_from(Some("  ")),
            Ok(None),
            "blank means no override"
        );
        assert_eq!(service_port_from(Some("7395")), Ok(Some(7395)));
        assert_eq!(service_port_from(Some(" 65535 ")), Ok(Some(65535)));
        for bad in ["0", "65536", "-1", "seven", "7395x", "1.5"] {
            let error = service_port_from(Some(bad)).expect_err(bad);
            assert!(
                error.starts_with("CRTALO_SERVICE_PORT must be a port number from 1 to 65535"),
                "{error}"
            );
            assert!(
                error.contains(&format!("{bad:?}")),
                "the message names the value: {error}"
            );
        }
    }
}
