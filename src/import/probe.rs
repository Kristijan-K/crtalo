//! Hostile inputs are generated, never checked in as huge fixtures.
use super::*;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

pub fn hostile() -> Vec<(&'static str, String)> {
    let nested_svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg'>{}{}</svg>",
        "<g>".repeat(20_000),
        "</g>".repeat(20_000)
    );
    let brackets = "[".repeat(200_000);
    let mut aliases = String::from("a: &a [x,x,x,x,x,x,x,x,x]\n");
    for i in 1..11_u8 {
        let c = (b'a' + i) as char;
        let p = (b'a' + i - 1) as char;
        let _ = writeln!(
            aliases,
            "{c}: &{c} [{}]",
            vec![format!("*{p}"); 9].join(",")
        );
    }
    aliases.push_str("services: *k\n");
    let xml_entity = r#"<!DOCTYPE svg [<!ENTITY a "123456789"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><svg xmlns="http://www.w3.org/2000/svg"><text>&b;</text></svg>"#.to_owned();
    let mut long_graph = "flowchart LR\n".to_owned();
    for i in 0..3_000 {
        let _ = writeln!(long_graph, "N{i}-->N{}", (i + 1) % 3_000);
    }
    let mut dense = "flowchart LR\n".to_owned();
    for i in 0..120 {
        for k in 1..=20 {
            let _ = writeln!(dense, "N{i}-->N{}", (i + k) % 120);
        }
    }
    let mut subgraphs = "flowchart LR\n".to_owned();
    for i in 0..5_000 {
        let _ = writeln!(subgraphs, "subgraph g{i}");
    }
    subgraphs.push_str("A-->B\n");
    subgraphs.push_str(&"end\n".repeat(5_000));
    let mut tables = String::new();
    for i in 0..2_000 {
        let _ = writeln!(
            tables,
            "CREATE TABLE t{i} (id INT PRIMARY KEY, ref INT REFERENCES t{}(id));",
            (i + 1) % 2_000
        );
    }
    let sql_parens = format!("CREATE TABLE t {}", "(".repeat(200_000));
    let csv = format!("{}x\n{}x\n", "a,".repeat(99_999), "b,".repeat(99_999));
    let controls = "\0\u{202e}\u{feff}čćž".repeat(16_000);
    let html = "<table><tr><td>".repeat(50_000);
    let list = "- ".repeat(50_000);
    let huge_label = format!("flowchart LR\nN0[{}]-->N1\n", "x".repeat(200_000));
    let huge_generic = format!("classDiagram\nclass A~{}\n", "~List".repeat(20_000));
    vec![
        ("nested-svg", nested_svg),
        ("brackets", brackets),
        ("aliases", aliases),
        ("xml-entity", xml_entity),
        ("graph-3000", long_graph),
        ("graph-dense", dense),
        ("subgraphs", subgraphs),
        ("tables-2000", tables),
        ("sql-parens", sql_parens),
        ("csv-wide", csv),
        ("controls", controls),
        ("html-nested", html),
        ("list", list),
        ("huge-label", huge_label),
        ("huge-generic", huge_generic),
    ]
}
pub const FORMATS: [Format; 12] = [
    Format::Crtalo,
    Format::Excalidraw,
    Format::Svg,
    Format::Mermaid,
    Format::Sql,
    Format::Compose,
    Format::OpenApi,
    Format::Table,
    Format::Code,
    Format::Url,
    Format::Prose,
    Format::Text,
];

#[test]
#[ignore]
fn subprocess_probe() {
    let query = std::env::var("CRTALO_IMPORT_PROBE").expect("probe query");
    let (case, format) = query.split_once(':').unwrap();
    let inputs = hostile();
    let source = &inputs.iter().find(|(name, _)| *name == case).unwrap().1;
    let now = Instant::now();
    if format == "detect" {
        let c = detect(source, Some(source));
        eprintln!("probe {case} detect {:?} {:?}", now.elapsed(), c.first());
    } else {
        let f = FORMATS.iter().find(|f| format!("{f:?}") == format).unwrap();
        let r = import(*f, source, &Options::default());
        eprintln!(
            "probe {case} {format} {:?} {}",
            now.elapsed(),
            if r.is_ok() { "OK" } else { "ERR" }
        );
    }
}
/// The cases the review ran against an earlier revision (import-probe.md): ordinary text that
/// must stay Text, and structured pastes that must be found.
#[test]
fn review_cases_are_fixed() {
    for (text, format) in [
        (
            "Hi Ana,\n\nthanks for the file. Let's meet at 10:30, then call Marko.\n\nBest, K",
            Format::Text,
        ),
        (
            "class starts at nine and import duties apply; return the form to the function room.",
            Format::Text,
        ),
        (
            "Here is the architecture:\n\n```mermaid\nflowchart LR\nA-->B\n```\n\nThanks!",
            Format::Mermaid,
        ),
        (
            "resource \"aws_s3_bucket\" \"b\" {\n  bucket = \"x\"\n}",
            Format::Code,
        ),
        (
            "name,age,city\n\"Doe, J\",30,Zagreb\nAna,31,Split",
            Format::Table,
        ),
        ("| a | b |\n|---|:-:|\n| 1 | 2 |", Format::Table),
        (
            "The web app calls the Orders API, which writes to Postgres and publishes events to Kafka. A worker consumes the queue and sends emails.",
            Format::Prose,
        ),
    ] {
        let got = detect(text, Some(text));
        assert_eq!(got[0].format, format, "{text:?} => {got:?}");
    }
    assert_eq!(
        guess_language(
            "SELECT Id, (SELECT Id FROM Contacts) FROM Account WHERE CreatedDate = LAST_N_DAYS:30"
        ),
        Some("soql")
    );
}

/// Per-probe wall-clock limit. Generous on purpose: a full parallel `cargo test` run keeps every
/// core busy, and a probe that takes 2 s alone can take several times that under load. A real
/// hang still runs out the clock, just a few seconds later.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Runs one probe in its own process and returns how long it took, or why it failed. A probe
/// the test killed for running past `limit` is reported as a timeout, which is a different
/// problem from a child that exited abnormally.
fn run_probe(exe: &std::path::Path, query: &str, limit: Duration) -> Result<Duration, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use wait_timeout::ChildExt;

    let started = Instant::now();
    let mut probe = Command::new(exe);
    probe
        .args(["import::probe::subprocess_probe", "--exact", "--ignored"])
        .env("CRTALO_IMPORT_PROBE", query)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    crate::process::hide_console(&mut probe);
    let mut child = probe.spawn().expect("spawn probe subprocess");
    let status = match child.wait_timeout(limit) {
        Ok(Some(status)) => status,
        Ok(None) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "timeout: probe {query} did not finish within {limit:?} (killed by the test; hang or stuck loop)"
            ));
        }
        Err(e) => return Err(format!("probe {query} could not be waited on: {e}")),
    };
    if !status.success() {
        let mut stderr = String::new();
        let _ = child.stderr.take().unwrap().read_to_string(&mut stderr);
        return Err(format!(
            "probe {query} exited abnormally, not a timeout ({status:?}): {stderr}"
        ));
    }
    Ok(started.elapsed())
}

/// Every hostile case in import-probe.md, through detect and every Format, each in its own
/// subprocess so a regression that overflows the stack fails this test instead of taking the
/// whole suite down with it. Runs with the default ~2 MB test-thread stack.
#[test]
fn hostile_cases_never_panic_or_hang() {
    let exe = std::env::current_exe().expect("current test exe");
    let cases = hostile();
    let mut queries = Vec::new();
    for (name, _) in &cases {
        for format in FORMATS.iter().map(|f| format!("{f:?}")) {
            queries.push(format!("{name}:{format}"));
        }
        queries.push(format!("{name}:detect"));
    }
    let mut slowest: (&str, Duration) = ("", Duration::ZERO);
    for query in &queries {
        match run_probe(&exe, query, PROBE_TIMEOUT) {
            Ok(elapsed) => {
                if elapsed > slowest.1 {
                    slowest = (query.as_str(), elapsed);
                }
            }
            Err(message) => panic!("{message}"),
        }
    }
    eprintln!(
        "ran {} hostile probes; slowest was {} in {:?}",
        queries.len(),
        slowest.0,
        slowest.1
    );
}

#[test]
fn probe_timeout_is_reported_as_timeout_not_crash() {
    let exe = std::env::current_exe().expect("current test exe");
    // No child can finish in one nanosecond, so this always takes the kill path.
    let err = run_probe(&exe, "controls:Text", Duration::from_nanos(1))
        .expect_err("a 1 ns limit must time out");
    assert!(err.starts_with("timeout:"), "{err}");
    assert!(!err.contains("abnormally"), "{err}");
}
