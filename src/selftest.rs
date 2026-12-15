//! `crtalo selftest [--json] [--port N]`: proves that the drawing service works. It opens an MCP session with
//! the running service, draws a small three-box diagram with `crtalo.create_drawing`, waits for the job and
//! prints the PNG path and the time. It uses the same port, token file and HTTP forwarder as `crtalo mcp`,
//! so it needs no display and no agent. The token is never printed.

use crate::agents::SERVER_NAME;
use crate::bridge::{self, Failure, Forward, Http};
use crate::version;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: crtalo selftest [--json] [--port N]";
/// How long the drawing may take, from `create_drawing` until the job is done.
const JOB_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest single `wait` call. The loop calls again until the job ends or the time is up.
const WAIT_SLICE: f64 = 30.0;
const PROTOCOL: &str = "2025-06-18";
const CLIENT_NAME: &str = "crtalo-selftest";
const DOCTOR: &str = "run `crtalo doctor` to see what is wrong.";

/// What the person asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// `--json`: print one JSON object instead of the lines for people.
    pub json: bool,
    /// `--port N`: the service port. None means the installed service's port.
    pub port: Option<u16>,
}

/// A run that worked.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub service_version: String,
    pub url: String,
    pub png: String,
    pub document: String,
    /// Seconds from `create_drawing` to the finished job, to two decimals.
    pub seconds: f64,
}

/// A run that failed: what went wrong, and the one step the person takes next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub error: String,
    pub hint: String,
}

/// Runs `crtalo selftest`. Returns None for any other subcommand.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("selftest") {
        return None;
    }
    Some(execute(&args[1..]))
}

fn execute(args: &[String]) -> Result<(), String> {
    let options = parse(args)?;
    let target = bridge::target(options.port, None)?;
    let url = bridge::service_url(target.port);
    let result = match Http::new(&target) {
        Ok(forward) => check(&forward, &url, JOB_TIMEOUT),
        Err(error) => Err(Problem {
            error,
            hint: DOCTOR.into(),
        }),
    };
    match (result, options.json) {
        (Ok(report), true) => println!("{}", json_ok(&report)),
        (Ok(report), false) => println!("{}", human(&report)),
        (Err(problem), true) => {
            println!("{}", json_error(&problem));
            return Err(problem.error);
        }
        (Err(problem), false) => {
            return Err(format!("{}\n  Next step: {}", problem.error, problem.hint));
        }
    }
    Ok(())
}

/// Reads `--json` and `--port N`.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut json = false;
    let mut port = None;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--json" => json = true,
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
            other => return Err(format!("Unknown option {other}. {USAGE}")),
        }
    }
    Ok(Options { json, port })
}

/// One MCP session with the service: numbered requests, and each reply's result or error.
struct Session<'a> {
    forward: &'a dyn Forward,
    url: &'a str,
    next_id: u64,
}

impl Session<'_> {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, Problem> {
        let id = self.next_id;
        self.next_id += 1;
        let body = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string();
        let reply = self
            .forward
            .post(&body, None)
            .map_err(|failure| explain(failure, self.url))?;
        let text = reply.ok_or_else(|| Problem {
            error: format!("The service sent no reply to {method}."),
            hint: DOCTOR.into(),
        })?;
        let value: Value = serde_json::from_str(&text).map_err(|_| Problem {
            error: format!("The service sent a reply to {method} that is not JSON."),
            hint: DOCTOR.into(),
        })?;
        if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
            return Err(Problem {
                error: format!("The service refused {method}: {message}"),
                hint: DOCTOR.into(),
            });
        }
        Ok(value.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Runs a service-level script (the `script` tool with no drawing id) and returns the value its
    /// program returned. The check drives the service only through JavaScript, as every client does.
    fn script(&mut self, code: &str) -> Result<Value, Problem> {
        let answer = self.tool("script", json!({"code": code}))?;
        if answer.get("ok") != Some(&json!(true)) {
            return Err(Problem {
                error: format!("The service refused the check script: {answer}"),
                hint: DOCTOR.into(),
            });
        }
        Ok(answer.get("value").cloned().unwrap_or(Value::Null))
    }

    /// Calls a tool and returns the JSON job or record in its first text block.
    fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, Problem> {
        let result = self.call("tools/call", json!({"name":name,"arguments":arguments}))?;
        let text = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if result.get("isError") == Some(&json!(true)) {
            return Err(Problem {
                error: format!("The service refused {name}: {text}"),
                hint: DOCTOR.into(),
            });
        }
        serde_json::from_str(text).map_err(|_| Problem {
            error: format!("The service sent a {name} result that is not JSON."),
            hint: DOCTOR.into(),
        })
    }
}

/// Runs the whole check through `forward`. The job must finish within `timeout`.
pub fn check(forward: &dyn Forward, url: &str, timeout: Duration) -> Result<Report, Problem> {
    let mut session = Session {
        forward,
        url,
        next_id: 1,
    };
    let info = session.call(
        "initialize",
        json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": CLIENT_NAME, "version": version::VERSION},
        }),
    )?;
    if info.pointer("/serverInfo/name").and_then(Value::as_str) != Some(SERVER_NAME) {
        return Err(Problem {
            error: format!("Something else answers at {url}, not the Crtalo service."),
            hint: "check the port with `crtalo service status`, or pass --port N.".into(),
        });
    }
    let service_version = info
        .pointer("/serverInfo/version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();

    let started = Instant::now();
    let job = session.script(&format!(
        "return crtalo.create_drawing({})",
        json!({"plan": plan()})
    ))?;
    let id = job
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| Problem {
            error: "The service started a drawing without a job id.".into(),
            hint: DOCTOR.into(),
        })?
        .to_owned();
    loop {
        let left = timeout.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(Problem {
                error: format!(
                    "The drawing did not finish within {:.0} s (job {id}).",
                    timeout.as_secs_f64()
                ),
                hint: "run `crtalo doctor` to check the service, then `crtalo selftest` again."
                    .into(),
            });
        }
        let slice = left.as_secs_f64().min(WAIT_SLICE);
        let job = session.script(&format!(
            "return crtalo.wait({})",
            json!({"id": id, "seconds": slice, "preview": false})
        ))?;
        match job.get("status").and_then(Value::as_str) {
            Some("succeeded") => {
                let png = job.get("png_path").and_then(Value::as_str);
                let document = job.get("document_path").and_then(Value::as_str);
                let (Some(png), Some(document)) = (png, document) else {
                    return Err(Problem {
                        error: format!("The job {id} finished without a PNG path."),
                        hint: DOCTOR.into(),
                    });
                };
                return Ok(Report {
                    service_version,
                    url: url.to_owned(),
                    png: png.to_owned(),
                    document: document.to_owned(),
                    seconds: round2(started.elapsed().as_secs_f64()),
                });
            }
            Some("failed") => {
                let stage = job
                    .get("stage")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let error = match job.get("error").and_then(Value::as_str) {
                    Some(detail) => format!("The drawing failed: {detail}"),
                    None => format!("The drawing failed at stage {stage}."),
                };
                return Err(Problem {
                    error,
                    hint: "run `crtalo doctor`, then `crtalo selftest` again.".into(),
                });
            }
            _ => {}
        }
    }
}

/// The step to take for a failure to reach the service. None of these carries the token.
fn explain(failure: Failure, url: &str) -> Problem {
    match failure {
        Failure::NoToken(path) => Problem {
            error: format!("The service token file is missing: {}.", path.display()),
            hint: "run `crtalo service install --create-token`.".into(),
        },
        Failure::NotRunning => Problem {
            error: format!("Nothing answers at {url}. The service is not running."),
            hint: "start the service: `crtalo service install --create-token` or `crtalo service restart`.".into(),
        },
        Failure::Rejected => Problem {
            error: "The service rejected the token. The token file does not match the one the service runs with.".into(),
            hint: "restart the service: `crtalo service restart`.".into(),
        },
        Failure::Other(reason) => Problem {
            error: format!("The service did not answer ({reason})."),
            hint: DOCTOR.into(),
        },
    }
}

/// The small diagram that is drawn: three boxes and two arrows that bind to them.
fn plan() -> Value {
    let rect = |id: &str, x: f64, label: &str| json!({"id":id,"kind":"rect","x":x,"y":160,"w":200,"h":80,"label":label});
    let arrow = |id: &str, x: f64, from: &str, to: &str| {
        json!({"id":id,"kind":"arrow","x":x,"y":200,"w":120,"h":0,"points":[[0,0],[120,0]],
            "bindings":{"start_id":from,"end_id":to},"style":{"stroke":"#5541bf","stroke_width":3}})
    };
    json!({
        "title": "Crtalo selftest",
        "elements": [
            rect("client", 100.0, "Client"),
            rect("service", 420.0, "Service"),
            rect("renderer", 740.0, "Renderer"),
            arrow("client_to_service", 300.0, "client", "service"),
            arrow("service_to_renderer", 620.0, "service", "renderer"),
        ]
    })
}

fn round2(seconds: f64) -> f64 {
    (seconds * 100.0).round() / 100.0
}

/// The lines for a person.
pub fn human(report: &Report) -> String {
    format!(
        "Crtalo selftest: OK\n  service:  {} at {}\n  drawing:  {}\n  time:     {:.2} s",
        report.service_version, report.url, report.png, report.seconds
    )
}

/// The one JSON object for `--json` when the check works.
pub fn json_ok(report: &Report) -> Value {
    json!({
        "ok": true,
        "service_version": report.service_version,
        "url": report.url,
        "png": report.png,
        "document": report.document,
        "seconds": report.seconds,
    })
}

/// The JSON object for `--json` when the check fails.
pub fn json_error(problem: &Problem) -> Value {
    json!({"ok": false, "error": problem.error, "hint": problem.hint})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// Answers each request with the next scripted reply and records what was sent.
    struct Fake {
        replies: RefCell<VecDeque<Result<Option<String>, Failure>>>,
        sent: RefCell<Vec<Value>>,
    }

    impl Fake {
        fn new(replies: Vec<Result<Option<String>, Failure>>) -> Self {
            Self {
                replies: RefCell::new(replies.into()),
                sent: RefCell::new(Vec::new()),
            }
        }
    }

    impl Forward for Fake {
        fn post(&self, body: &str, _client: Option<&str>) -> Result<Option<String>, Failure> {
            self.sent
                .borrow_mut()
                .push(serde_json::from_str(body).expect("a JSON request"));
            self.replies
                .borrow_mut()
                .pop_front()
                .expect("a scripted reply for every request")
        }
    }

    const URL: &str = "http://127.0.0.1:7332/mcp";

    fn rpc(result: Value) -> Result<Option<String>, Failure> {
        Ok(Some(
            json!({"jsonrpc":"2.0","id":1,"result":result}).to_string(),
        ))
    }

    fn tool_reply(record: Value) -> Result<Option<String>, Failure> {
        rpc(json!({"content":[{"type":"text","text":record.to_string()}]}))
    }

    /// The `script` tool's answer to a service-level run: its program's value as `value`.
    fn script_reply(value: Value) -> Result<Option<String>, Failure> {
        tool_reply(json!({"ok":true,"value":value}))
    }

    fn initialized() -> Result<Option<String>, Failure> {
        rpc(json!({"serverInfo":{"name":SERVER_NAME,"version":"0.6.0"}}))
    }

    fn job(status: &str, stage: &str) -> Value {
        json!({"id":"job1","status":status,"stage":stage,"error":null,
            "document_path":"/data/jobs/job1/drawing.rune-canvas.json",
            "png_path":"/data/jobs/job1/preview.png"})
    }

    fn queued() -> Value {
        json!({"id":"job1","status":"queued","stage":"queued","error":null})
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn parse_takes_json_and_port_and_refuses_the_rest() {
        assert_eq!(
            parse(&[]).unwrap(),
            Options {
                json: false,
                port: None
            }
        );
        assert_eq!(
            parse(&args(&["--json", "--port", "7600"])).unwrap(),
            Options {
                json: true,
                port: Some(7600)
            }
        );
        assert!(
            parse(&args(&["--port", "0"]))
                .unwrap_err()
                .contains("Invalid --port 0")
        );
        assert!(
            parse(&args(&["--port"]))
                .unwrap_err()
                .contains("needs a number")
        );
        let unknown = parse(&args(&["--fast"])).unwrap_err();
        assert!(unknown.contains("Unknown option --fast"), "{unknown}");
        assert!(unknown.contains("Usage: crtalo selftest"), "{unknown}");
        assert!(run_cli(&args(&["connect"])).is_none());
    }

    #[test]
    fn the_human_lines_match_the_spec_layout() {
        let report = Report {
            service_version: "0.6.0".into(),
            url: URL.into(),
            png: "/home/u/.local/share/crtalo/jobs/x/preview.png".into(),
            document: "/home/u/x/drawing.rune-canvas.json".into(),
            seconds: 1.42,
        };
        assert_eq!(
            human(&report),
            "Crtalo selftest: OK\n  service:  0.6.0 at http://127.0.0.1:7332/mcp\n  drawing:  /home/u/.local/share/crtalo/jobs/x/preview.png\n  time:     1.42 s"
        );
    }

    #[test]
    fn the_json_object_has_the_keys_from_the_spec() {
        let report = Report {
            service_version: "0.6.0".into(),
            url: URL.into(),
            png: "/p/preview.png".into(),
            document: "/p/drawing.rune-canvas.json".into(),
            seconds: 1.42,
        };
        assert_eq!(
            json_ok(&report),
            json!({"ok":true,"service_version":"0.6.0","url":URL,"png":"/p/preview.png",
                "document":"/p/drawing.rune-canvas.json","seconds":1.42})
        );
        assert_eq!(
            json_error(&Problem {
                error: "Nothing answers.".into(),
                hint: "start the service.".into()
            }),
            json!({"ok":false,"error":"Nothing answers.","hint":"start the service."})
        );
        assert_eq!(round2(1.4249), 1.42);
    }

    #[test]
    fn a_working_service_gives_a_report_and_the_requests_are_right() {
        let fake = Fake::new(vec![
            initialized(),
            script_reply(queued()),
            script_reply(job("running", "rendering")),
            script_reply(job("succeeded", "complete")),
        ]);
        let report = check(&fake, URL, JOB_TIMEOUT).expect("a report");

        assert_eq!(report.service_version, "0.6.0");
        assert_eq!(report.url, URL);
        assert_eq!(report.png, "/data/jobs/job1/preview.png");
        assert_eq!(report.document, "/data/jobs/job1/drawing.rune-canvas.json");
        assert!(report.seconds >= 0.0);

        let sent = fake.sent.borrow();
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[0]["method"], "initialize");
        assert_eq!(sent[0]["params"]["clientInfo"]["name"], CLIENT_NAME);
        // The check is a service-level script: the only tool it calls is script, with no drawing id.
        assert_eq!(sent[1]["method"], "tools/call");
        assert_eq!(sent[1]["params"]["name"], "script");
        let arguments = &sent[1]["params"]["arguments"];
        assert!(arguments.get("id").is_none(), "{arguments}");
        let code = arguments["code"].as_str().unwrap();
        let plan_json = code
            .strip_prefix("return crtalo.create_drawing(")
            .and_then(|rest| rest.strip_suffix(')'))
            .expect("create_drawing call");
        let plan: Value = serde_json::from_str(plan_json).unwrap();
        let elements = plan["plan"]["elements"].as_array().unwrap();
        assert_eq!(elements.iter().filter(|e| e["kind"] == "rect").count(), 3);
        assert_eq!(elements.iter().filter(|e| e["kind"] == "arrow").count(), 2);
        assert!(plan["plan"].get("video").is_none());
        assert_eq!(sent[2]["params"]["name"], "script");
        let waiting = sent[2]["params"]["arguments"]["code"].as_str().unwrap();
        let wait: Value = serde_json::from_str(
            waiting
                .strip_prefix("return crtalo.wait(")
                .and_then(|rest| rest.strip_suffix(')'))
                .expect("wait call"),
        )
        .unwrap();
        assert_eq!(wait["id"], "job1");
        assert_eq!(wait["preview"], false);
        assert!(wait["seconds"].as_f64().unwrap() <= WAIT_SLICE);
    }

    #[test]
    fn a_failed_job_shows_the_service_error() {
        let mut failed = job("failed", "failed");
        failed["error"] = json!("disk is full");
        let fake = Fake::new(vec![
            initialized(),
            script_reply(queued()),
            script_reply(failed),
        ]);
        let problem = check(&fake, URL, JOB_TIMEOUT).unwrap_err();
        assert_eq!(problem.error, "The drawing failed: disk is full");
        assert!(problem.hint.contains("crtalo doctor"), "{}", problem.hint);
    }

    #[test]
    fn a_job_that_does_not_finish_in_time_is_a_timeout_with_the_job_id() {
        let fake = Fake::new(vec![initialized(), script_reply(queued())]);
        let problem = check(&fake, URL, Duration::ZERO).unwrap_err();
        assert!(
            problem.error.contains("did not finish within 0 s"),
            "{}",
            problem.error
        );
        assert!(problem.error.contains("job1"), "{}", problem.error);
        assert!(problem.hint.contains("crtalo selftest"), "{}", problem.hint);
    }

    #[test]
    fn a_refused_tool_call_shows_the_service_text() {
        let fake = Fake::new(vec![
            initialized(),
            rpc(
                json!({"isError":true,"content":[{"type":"text","text":"Too many active jobs; retry later"}]}),
            ),
        ]);
        let problem = check(&fake, URL, JOB_TIMEOUT).unwrap_err();
        assert!(
            problem.error.contains("Too many active jobs"),
            "{}",
            problem.error
        );
    }

    #[test]
    fn another_server_on_the_port_is_named_and_not_used() {
        let fake = Fake::new(vec![rpc(
            json!({"serverInfo":{"name":"something-else","version":"1"}}),
        )]);
        let problem = check(&fake, URL, JOB_TIMEOUT).unwrap_err();
        assert!(
            problem.error.contains("Something else answers"),
            "{}",
            problem.error
        );
        assert_eq!(fake.sent.borrow().len(), 1, "no drawing is made");
    }

    #[test]
    fn each_transport_failure_has_one_next_step_and_no_token() {
        const TOKEN: &str = "0123456789abcdef0123456789abcdef-secret";
        let missing = explain(
            Failure::NoToken("/home/u/.config/crtalo/service-token".into()),
            URL,
        );
        assert!(missing.error.contains("token file is missing"));
        assert!(
            missing
                .hint
                .contains("crtalo service install --create-token")
        );

        let refused = explain(Failure::NotRunning, URL);
        assert!(
            refused
                .error
                .contains("Nothing answers at http://127.0.0.1:7332/mcp")
        );
        assert!(refused.hint.contains("crtalo service restart"));

        let rejected = explain(Failure::Rejected, URL);
        assert!(rejected.error.contains("rejected the token"));
        assert!(rejected.hint.contains("crtalo service restart"));

        let other = explain(Failure::Other("HTTP 500".into()), URL);
        assert!(other.error.contains("HTTP 500"));
        assert!(other.hint.contains("crtalo doctor"));

        for problem in [missing, refused, rejected, other] {
            let text = format!("{} {}", problem.error, problem.hint);
            assert!(!text.contains(TOKEN));
        }
    }

    #[test]
    fn a_rejected_token_on_the_first_request_stops_the_check() {
        let fake = Fake::new(vec![Err(Failure::Rejected)]);
        let problem = check(&fake, URL, JOB_TIMEOUT).unwrap_err();
        assert!(
            problem.hint.contains("crtalo service restart"),
            "{}",
            problem.hint
        );
        assert_eq!(fake.sent.borrow().len(), 1);
    }

    #[test]
    fn a_reply_that_is_not_json_is_reported_not_panicked_on() {
        let fake = Fake::new(vec![Ok(Some("<html>".into()))]);
        let problem = check(&fake, URL, JOB_TIMEOUT).unwrap_err();
        assert!(problem.error.contains("not JSON"), "{}", problem.error);
    }
}
