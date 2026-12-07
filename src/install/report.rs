//! What the updater, the rollback and the uninstaller tell the person. In `--json` mode each event is one JSON
//! line for the app; otherwise it is plain text. Every write ignores its errors: the app may close the pipe
//! while an update runs, and that must never stop the update itself. Each line is also appended to the log.

use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

/// The writer for one command. `streams` is true when the app reads phase lines from this command.
pub struct Reporter<'a> {
    json: bool,
    streams: bool,
    out: &'a mut dyn Write,
    log: Option<PathBuf>,
    phase: String,
}

impl<'a> Reporter<'a> {
    /// A reporter that writes to `out`. `log` is the file every line is appended to, when there is one.
    pub fn new(json: bool, out: &'a mut dyn Write, log: Option<PathBuf>) -> Self {
        Self {
            json,
            streams: false,
            out,
            log,
            phase: "fetch".to_string(),
        }
    }

    /// Marks the reporter as the one that streams phases to the app, which is only the `update --yes` and
    /// `rollback` runs. A check prints exactly one JSON object, so it does not stream.
    pub fn streaming(mut self) -> Self {
        self.streams = true;
        self
    }

    /// A progress step of the update. In JSON mode it is a phase line, in text mode its message.
    pub fn phase(&mut self, phase: &str, message: &str) {
        self.phase = phase.to_string();
        self.log_line(&format!("[{phase}] {message}"));
        if self.json {
            if self.streams {
                self.write_line(
                    &serde_json::json!({"phase": phase, "message": message}).to_string(),
                );
            }
        } else if !message.is_empty() {
            self.write_line(message);
        }
    }

    /// Something the person should know but that does not stop the command. Text mode prints it, JSON
    /// streams it as a phase line only for a streaming command, and otherwise it goes to the log only.
    pub fn warn(&mut self, message: &str) {
        self.log_line(&format!("[warning] {message}"));
        if self.json {
            if self.streams {
                let phase = self.phase.clone();
                let text = format!("Warning: {message}");
                self.write_line(&serde_json::json!({"phase": phase, "message": text}).to_string());
            }
        } else {
            self.write_line(&format!("Warning: {message}"));
        }
    }

    /// A line of plain information. Text mode prints it; JSON mode only logs it, because stdout is reserved
    /// for JSON there.
    pub fn note(&mut self, message: &str) {
        self.log_line(message);
        if !self.json {
            self.write_line(message);
        }
    }

    /// The final answer. JSON mode prints the value as one line, text mode prints the text.
    pub fn result(&mut self, value: &Value, text: &str) {
        self.log_line(text);
        if self.json {
            self.write_line(&value.to_string());
        } else {
            self.write_line(text);
        }
    }

    /// Whether this reporter writes JSON.
    pub fn is_json(&self) -> bool {
        self.json
    }

    fn write_line(&mut self, text: &str) {
        let _ = writeln!(self.out, "{text}");
        let _ = self.out.flush();
    }

    fn log_line(&self, text: &str) {
        let Some(path) = &self.log else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{text}");
        }
    }
}

/// Asks a yes-or-no question on the terminal. Only "y" and "yes" count as yes, so a bare Enter means no.
pub fn ask_yes_no(question: &str) -> bool {
    let answer = ask_line(&format!("{question} [y/N] "));
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Prints a prompt and reads one line from the terminal. An unreadable input reads as an empty answer.
pub fn ask_line(prompt: &str) -> String {
    let mut stdout = std::io::stdout();
    let _ = write!(stdout, "{prompt}");
    let _ = stdout.flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    line
}
