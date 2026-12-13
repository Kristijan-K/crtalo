//! Running programs for the updater, the rollback, the uninstaller and the doctor. Every command goes through
//! `Exec`, so the tests script git, cargo and the installed programs instead of running them, and no test
//! reaches a real service manager.

use crate::service_manager::{CommandOutput, Runner};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};

/// The result of one program run. The whole output is kept, because callers quote the end of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs programs. `on_stderr_line` gets each line of standard error as it arrives, which is how cargo's
/// progress reaches the person. Standard input is always closed, so no program can stop and wait for a
/// prompt.
pub trait Exec {
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        on_stderr_line: &mut dyn FnMut(&str),
    ) -> Result<Output, String>;
}

/// Runs the programs for real.
pub struct SystemExec;

impl Exec for SystemExec {
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        on_stderr_line: &mut dyn FnMut(&str),
    ) -> Result<Output, String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        crate::process::hide_console(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| format!("Could not run {program}: {e}"))?;
        let mut stdout_pipe = child.stdout.take();
        // Standard output is read on its own thread, so a program that fills one pipe cannot block the other.
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(pipe) = stdout_pipe.as_mut() {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        });
        let mut stderr = String::new();
        if let Some(pipe) = child.stderr.take() {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                on_stderr_line(&line);
                stderr.push_str(&line);
                stderr.push('\n');
            }
        }
        let status = child
            .wait()
            .map_err(|e| format!("Could not wait for {program}: {e}"))?;
        let stdout_bytes = reader.join().unwrap_or_default();
        Ok(Output {
            success: status.success(),
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr,
        })
    }
}

/// The environment for git: it must never wait for a password, because nobody is watching a child process.
pub fn git_env() -> Vec<(String, String)> {
    vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())]
}

/// Runs git in `dir` with `-C`, without streaming.
pub fn git(exec: &dyn Exec, dir: &Path, args: &[&str]) -> Result<Output, String> {
    let mut all = vec!["-C".to_string(), dir.to_string_lossy().into_owned()];
    all.extend(args.iter().map(|arg| (*arg).to_string()));
    exec.run("git", &all, None, &git_env(), &mut |_| {})
}

/// Runs a program with plain arguments, without streaming.
pub fn plain(exec: &dyn Exec, program: &str, args: &[&str]) -> Result<Output, String> {
    let all: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    exec.run(program, &all, None, &[], &mut |_| {})
}

/// The last `lines` lines of a text, for error messages that must not flood the screen.
pub fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}

/// The first non-empty of the error stream or the output stream, trimmed. Used to say why a program failed.
pub fn failure_text(output: &Output) -> String {
    let text = tail(&output.stderr, 8);
    if !text.is_empty() {
        return text;
    }
    let text = tail(&output.stdout, 8);
    if text.is_empty() {
        "it exited with an error".to_string()
    } else {
        text
    }
}

/// Adapts an `Exec` to the service manager's runner, so the service commands run through the same seam.
pub struct ServiceCommands<'a>(pub &'a dyn Exec);

impl Runner for ServiceCommands<'_> {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, String> {
        let output = self.0.run(program, args, None, &[], &mut |_| {})?;
        Ok(CommandOutput {
            success: output.success,
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }
}
