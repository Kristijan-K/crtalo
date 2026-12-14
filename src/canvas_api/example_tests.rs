//! The shipped skill examples, checked as programs: every `script` call of every example must parse and
//! compile on each script engine this machine can run (Rust always, TypeScript when a JavaScript runtime is
//! installed). The examples are also run through the service, on both engines: example_replay_tests.
use super::{script, script_ts, skill};
use std::time::{Duration, Instant};

/// The parse check, asked again while the shared TypeScript workers are all busy (a refusal changes nothing).
fn check(program: &str) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match script::check_syntax(program) {
            Err(message)
                if message.contains("workers are busy")
                    && started.elapsed() < Duration::from_secs(60) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

#[test]
fn every_example_program_parses_on_each_engine() {
    script::force_enabled(Some(true));
    let mut engines = vec!["rust"];
    if script_ts::runtime().is_some() {
        engines.push("ts");
    } else {
        eprintln!("no JavaScript runtime here: the TypeScript engine's parse check is skipped");
    }
    let mut problems = Vec::new();
    for engine in engines {
        script::force_engine(Some(engine));
        for (path, spec) in skill::examples() {
            for (i, call) in spec["calls"].as_array().expect("calls").iter().enumerate() {
                // A resume or cancel call carries no program: there is nothing to parse.
                if call["arguments"].get("resume").is_some()
                    || call["arguments"].get("cancel").is_some()
                {
                    continue;
                }
                let program = skill::program_of(&call["arguments"]);
                if let Err(message) = check(&program) {
                    problems.push(format!("{engine} {path} call {i}: {message}"));
                }
            }
        }
    }
    script::force_engine(None);
    script::force_enabled(None);
    assert!(problems.is_empty(), "{problems:#?}");
}
