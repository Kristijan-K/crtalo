//! `crtalo connect --agent <slug>|all [--dry-run]`: registers the stdio bridge (`crtalo mcp`) with
//! agents on this computer, by running each agent's own add command (`Agent::mcp_add_command`).
//! Crtalo never writes an agent's config file, and no token is part of the command. OpenCode has no
//! add command here, so its setup fragment is printed instead.
//!
//! The runner and the PATH lookup are passed in, so tests record the commands instead of running them.

use crate::agents::Agent;
use crate::paths::{self, Dirs};
use crate::service_manager::{Runner, SystemRunner};
use crate::setup_assistant::{
    self, DEFAULT_EDITOR_PORT, DEFAULT_EXTERNAL_PORT, Environment, SetupPaths,
};
use std::path::Path;

const USAGE: &str = "Usage: crtalo connect --agent <slug>|all [--dry-run]";

/// What to connect, and whether to only show the commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The agents named by --agent. Empty when `all` is set.
    pub agents: Vec<Agent>,
    /// `--agent all`: every agent whose program is on PATH.
    pub all: bool,
    pub dry_run: bool,
}

/// The lines to print, and how many agents could not be connected.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub lines: Vec<String>,
    pub failed: usize,
}

/// Runs `crtalo connect`. Returns None for any other subcommand.
pub fn run_cli(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("connect") {
        return None;
    }
    Some(execute(&args[1..]))
}

fn execute(args: &[String]) -> Result<(), String> {
    let options = parse(args)?;
    let dirs = paths::try_current()?;
    let path = std::env::var_os("PATH");
    let on_path =
        |agent: Agent| setup_assistant::find_program(path.as_deref(), agent.program()).is_some();
    let report = connect(&options, &dirs, &on_path, &SystemRunner, &opencode_fragment);
    for line in &report.lines {
        println!("{line}");
    }
    if report.failed > 0 {
        return Err(format!(
            "{} agent(s) could not be connected. See the lines above.",
            report.failed
        ));
    }
    Ok(())
}

/// The OpenCode setup fragment. It names the token file, never the token.
fn opencode_fragment() -> Result<String, String> {
    let paths = SetupPaths::resolve(&Environment::current())?;
    setup_assistant::mcp_fragment(&paths, DEFAULT_EXTERNAL_PORT, DEFAULT_EDITOR_PORT)
}

/// Reads `--agent <slug>|all` and `--dry-run`.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut agent = None;
    let mut dry_run = false;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--agent" => {
                let value = words
                    .next()
                    .ok_or_else(|| format!("--agent needs a value. {USAGE}"))?;
                agent = Some(value.clone());
            }
            "--dry-run" => dry_run = true,
            other => return Err(format!("Unknown option {other}. {USAGE}")),
        }
    }
    let value = agent.ok_or_else(|| format!("Name an agent with --agent. {USAGE}"))?;
    if value == "all" {
        return Ok(Options {
            agents: Vec::new(),
            all: true,
            dry_run,
        });
    }
    let agent = Agent::from_slug(&value).ok_or_else(|| {
        format!(
            "Unknown agent `{value}`. Use one of: {}, or all.",
            valid_slugs()
        )
    })?;
    Ok(Options {
        agents: vec![agent],
        all: false,
        dry_run,
    })
}

/// The slugs `--agent` accepts, for error messages.
pub fn valid_slugs() -> String {
    Agent::ALL.map(Agent::slug).join(", ")
}

/// Connects the chosen agents. `on_path` says which programs exist, `opencode` returns the OpenCode fragment.
pub fn connect(
    options: &Options,
    dirs: &Dirs,
    on_path: &dyn Fn(Agent) -> bool,
    runner: &dyn Runner,
    opencode: &dyn Fn() -> Result<String, String>,
) -> Report {
    let mut report = Report::default();
    let chosen: Vec<Agent> = if options.all {
        Agent::ALL
            .into_iter()
            .filter(|agent| on_path(*agent))
            .collect()
    } else {
        options.agents.clone()
    };
    if chosen.is_empty() {
        report.lines.push(
            "No supported agent is on PATH, so there is nothing to connect. Install one, or name it with --agent."
                .to_owned(),
        );
        return report;
    }
    for agent in chosen {
        connect_one(
            agent,
            options.dry_run,
            &dirs.launcher,
            runner,
            opencode,
            &mut report,
        );
    }
    report
}

fn connect_one(
    agent: Agent,
    dry_run: bool,
    launcher: &Path,
    runner: &dyn Runner,
    opencode: &dyn Fn() -> Result<String, String>,
    report: &mut Report,
) {
    if agent.mcp_add_command(launcher).is_none() {
        report.lines.push(format!(
            "{}: has no add command. Add this to its opencode.json, or use Settings > Agent connections:",
            agent.name()
        ));
        match opencode() {
            Ok(fragment) => report.lines.extend(fragment.lines().map(str::to_owned)),
            Err(error) => {
                report.failed += 1;
                report.lines.push(error);
            }
        }
        return;
    }
    report.lines.push(format!(
        "{}: {}",
        agent.name(),
        shown_command(agent, launcher)
    ));
    if dry_run {
        report.lines.push("  Dry run: nothing was run.".to_owned());
        return;
    }
    match add(agent, launcher, runner) {
        Ok(message) => report.lines.push(format!("  {message}")),
        Err(message) => {
            report.failed += 1;
            report.lines.push(format!("  {message}"));
        }
    }
}

/// The add command as a person reads it, each word quoted where the shell needs it. Empty for an
/// agent with no add command.
pub fn shown_command(agent: Agent, launcher: &Path) -> String {
    agent
        .mcp_add_command(launcher)
        .map(|command| {
            command
                .iter()
                .map(|word| setup_assistant::shell_quote(word))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// Runs one agent's add command for the bridge at `launcher`. Ok with the success line, or Err with
/// the reason. The Settings button and `crtalo connect` both come through here.
pub fn add(agent: Agent, launcher: &Path, runner: &dyn Runner) -> Result<String, String> {
    // Registering a launcher that is not there would leave the agent with a server that cannot start.
    if !launcher.is_file() {
        return Err(format!(
            "Crtalo is not installed at {}, so {} cannot start it. Install Crtalo first.",
            launcher.display(),
            agent.name()
        ));
    }
    let command = agent.mcp_add_command(launcher).ok_or_else(|| {
        format!(
            "{} has no add command: connect it from its opencode.json.",
            agent.name()
        )
    })?;
    let Some((program, args)) = command.split_first() else {
        return Err(format!("{} has an empty add command.", agent.name()));
    };
    match runner.run(program, args) {
        Ok(output) if output.success => Ok(format!("Connected {}.", agent.name())),
        Ok(output) => Err(format!(
            "Could not connect {}: {}",
            agent.name(),
            first_line(&output.stderr, &output.stdout)
        )),
        Err(error) => Err(format!("Could not connect {}: {error}", agent.name())),
    }
}

/// The first non-empty line of the error output, or of the normal output when there is no error text.
fn first_line(stderr: &str, stdout: &str) -> String {
    stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("the agent reported an error")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::{PathEnv, Platform};
    use crate::service_manager::CommandOutput;
    use std::cell::RefCell;

    /// Records every command and answers with a fixed result. Nothing is run.
    struct Fake {
        calls: RefCell<Vec<(String, Vec<String>)>>,
        answer: Result<CommandOutput, String>,
    }

    impl Fake {
        fn ok() -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                answer: Ok(CommandOutput {
                    success: true,
                    stdout: String::new(),
                    stderr: String::new(),
                }),
            }
        }
    }

    impl Runner for Fake {
        fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String> {
            self.calls
                .borrow_mut()
                .push((program.to_owned(), args.to_vec()));
            self.answer.clone()
        }
    }

    /// Scratch folders with a launcher file in place, so `add` sees an installed Crtalo. Nothing
    /// outside the temporary folder is touched.
    fn dirs() -> Dirs {
        let root =
            std::env::temp_dir().join(format!("crtalo-connect-{}", uuid::Uuid::new_v4().simple()));
        let env = PathEnv {
            crtalo_home: Some(root.join("home")),
            xdg_runtime_dir: Some(root.join("run")),
            ..PathEnv::default()
        };
        let dirs = paths::resolve(&env, Platform::Linux).expect("resolve");
        std::fs::create_dir_all(dirs.launcher.parent().expect("parent")).expect("bin folder");
        std::fs::write(&dirs.launcher, "launcher").expect("launcher");
        dirs
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    fn fragment() -> Result<String, String> {
        Ok("{\n  \"mcp\": {}\n}".to_owned())
    }

    #[test]
    fn parse_names_one_agent_or_all_and_refuses_unknown_names_with_the_valid_list() {
        assert_eq!(
            parse(&words(&["--agent", "claude", "--dry-run"])).unwrap(),
            Options {
                agents: vec![Agent::Claude],
                all: false,
                dry_run: true
            }
        );
        assert!(parse(&words(&["--agent", "all"])).unwrap().all);
        let error = parse(&words(&["--agent", "cursor"])).unwrap_err();
        assert!(error.contains("Unknown agent `cursor`"), "{error}");
        for slug in ["opencode", "claude", "codex", "agy", "gemini"] {
            assert!(error.contains(slug), "{error}");
        }
        assert!(parse(&words(&[])).unwrap_err().contains("--agent"));
        assert!(parse(&words(&["--agent"])).is_err());
        assert!(parse(&words(&["--agent", "claude", "--force"])).is_err());
    }

    #[test]
    fn connect_runs_the_agents_own_add_command_with_the_launcher_and_no_token() {
        let dirs = dirs();
        let runner = Fake::ok();
        let options = parse(&words(&["--agent", "claude"])).unwrap();
        let report = connect(&options, &dirs, &|_| true, &runner, &fragment);

        let calls = runner.calls.borrow();
        assert_eq!(calls.len(), 1);
        let (program, args) = &calls[0];
        assert_eq!(program, "claude");
        assert_eq!(
            args,
            &words(&[
                "mcp",
                "add",
                "--scope",
                "user",
                "crtalo-headless",
                "--",
                &dirs.launcher.display().to_string(),
                "mcp",
            ])
        );
        assert!(!args.iter().any(|a| a.contains("token")), "{args:?}");
        assert!(
            report
                .lines
                .contains(&"  Connected Claude Code.".to_owned())
        );
        assert_eq!(report.failed, 0);
    }

    #[test]
    fn dry_run_prints_the_exact_command_and_runs_nothing() {
        let dirs = dirs();
        let runner = Fake::ok();
        let options = parse(&words(&["--agent", "codex", "--dry-run"])).unwrap();
        let report = connect(&options, &dirs, &|_| true, &runner, &fragment);
        assert!(runner.calls.borrow().is_empty());
        let expected = format!(
            "Codex: codex mcp add crtalo-headless -- {} mcp",
            dirs.launcher.display()
        );
        assert_eq!(report.lines[0], expected);
        assert!(report.lines[1].contains("Dry run"));
    }

    #[test]
    fn every_agent_gets_its_own_command_in_dry_run() {
        let dirs = dirs();
        let runner = Fake::ok();
        let options = parse(&words(&["--agent", "all", "--dry-run"])).unwrap();
        let report = connect(&options, &dirs, &|_| true, &runner, &fragment);
        assert!(runner.calls.borrow().is_empty());
        for prefix in [
            "Claude Code: claude mcp add --scope user crtalo-headless --",
            "Codex: codex mcp add crtalo-headless --",
            "Antigravity: agy mcp add crtalo-headless --",
            "Gemini CLI: gemini mcp add --scope user crtalo-headless",
        ] {
            assert!(
                report.lines.iter().any(|l| l.starts_with(prefix)),
                "{prefix} in {:?}",
                report.lines
            );
        }
    }

    #[test]
    fn all_connects_only_the_agents_on_the_path() {
        let dirs = dirs();
        let runner = Fake::ok();
        let options = parse(&words(&["--agent", "all"])).unwrap();
        let on_path = |agent: Agent| agent == Agent::Codex;
        let report = connect(&options, &dirs, &on_path, &runner, &fragment);
        let calls = runner.calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "codex");
        assert!(report.lines.iter().all(|l| !l.contains("Claude Code")));
    }

    #[test]
    fn all_with_nothing_on_the_path_says_so_and_runs_nothing() {
        let dirs = dirs();
        let runner = Fake::ok();
        let options = parse(&words(&["--agent", "all"])).unwrap();
        let report = connect(&options, &dirs, &|_| false, &runner, &fragment);
        assert!(runner.calls.borrow().is_empty());
        assert!(report.lines[0].contains("No supported agent is on PATH"));
    }

    #[test]
    fn opencode_prints_its_fragment_and_runs_nothing() {
        let dirs = dirs();
        let runner = Fake::ok();
        let options = parse(&words(&["--agent", "opencode"])).unwrap();
        let report = connect(&options, &dirs, &|_| true, &runner, &fragment);
        assert!(runner.calls.borrow().is_empty());
        assert!(report.lines[0].contains("has no add command"));
        assert!(report.lines.iter().any(|l| l.contains("\"mcp\"")));
    }

    #[test]
    fn a_failing_add_is_reported_per_agent_with_the_agents_own_words() {
        let dirs = dirs();
        let runner = Fake {
            calls: RefCell::new(Vec::new()),
            answer: Ok(CommandOutput {
                success: false,
                stdout: String::new(),
                stderr: "\n  MCP server crtalo-headless already exists\nmore\n".into(),
            }),
        };
        let options = parse(&words(&["--agent", "claude"])).unwrap();
        let report = connect(&options, &dirs, &|_| true, &runner, &fragment);
        assert_eq!(report.failed, 1);
        assert!(
            report.lines.contains(
                &"  Could not connect Claude Code: MCP server crtalo-headless already exists"
                    .to_owned()
            )
        );
    }

    #[test]
    fn add_runs_one_agents_command_and_refuses_opencode_without_running_anything() {
        let dirs = dirs();
        let runner = Fake::ok();
        assert_eq!(
            add(Agent::Codex, &dirs.launcher, &runner),
            Ok("Connected Codex.".to_owned())
        );
        assert_eq!(runner.calls.borrow()[0].0, "codex");
        let error = add(Agent::OpenCode, &dirs.launcher, &runner).unwrap_err();
        assert!(error.contains("opencode.json"), "{error}");
        assert_eq!(runner.calls.borrow().len(), 1, "OpenCode runs nothing");
    }

    #[test]
    fn add_refuses_to_register_a_launcher_that_is_not_installed() {
        let dirs = dirs();
        let runner = Fake::ok();
        let missing = dirs.launcher.with_file_name("not-installed");
        let error = add(Agent::Claude, &missing, &runner).unwrap_err();
        assert!(error.contains("is not installed"), "{error}");
        assert!(runner.calls.borrow().is_empty(), "nothing is registered");
    }

    #[test]
    fn a_program_that_cannot_start_counts_as_a_failure() {
        let dirs = dirs();
        let runner = Fake {
            calls: RefCell::new(Vec::new()),
            answer: Err("cannot run gemini: not found".into()),
        };
        let options = parse(&words(&["--agent", "gemini"])).unwrap();
        let report = connect(&options, &dirs, &|_| true, &runner, &fragment);
        assert_eq!(report.failed, 1);
        assert!(report.lines.iter().any(|l| l.contains("cannot run gemini")));
    }
}
