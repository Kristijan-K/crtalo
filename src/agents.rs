//! The coding agents Crtalo works with: where each keeps its skills, how it is found on this machine,
//! and the command that connects it to the background service. One table, so the installer, the
//! setup assistant, `doctor` and the AI panel all agree.
//!
//! Every path is worked out from `Dirs`, never from the environment, so a scratch `CRTALO_HOME`
//! keeps tests away from the real agents' folders.
#![allow(dead_code)] // The installer, setup and AI panel tracks consume this table.

use crate::paths::Dirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The folder name the Crtalo skill is installed or linked under, in every agent's skills folder.
pub const SKILL_NAME: &str = "crtalo";
/// The MCP server name every agent registers the background service under.
pub const SERVER_NAME: &str = "crtalo-headless";
/// The launcher subcommand that bridges stdio MCP to the background service.
pub const BRIDGE_ARG: &str = "mcp";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    #[default]
    OpenCode,
    Claude,
    Codex,
    /// Google Antigravity CLI (`agy`).
    Agy,
    Gemini,
}

impl Agent {
    pub const ALL: [Agent; 5] = [
        Agent::OpenCode,
        Agent::Claude,
        Agent::Codex,
        Agent::Agy,
        Agent::Gemini,
    ];

    /// The value stored in settings and accepted on the command line.
    pub fn slug(self) -> &'static str {
        match self {
            Agent::OpenCode => "opencode",
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Agy => "agy",
            Agent::Gemini => "gemini",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Agent> {
        let slug = slug.trim().to_ascii_lowercase();
        Agent::ALL
            .into_iter()
            .find(|a| a.slug() == slug)
            .or(match slug.as_str() {
                "claude-code" => Some(Agent::Claude),
                "antigravity" | "antigravity-cli" => Some(Agent::Agy),
                "gemini-cli" => Some(Agent::Gemini),
                _ => None,
            })
    }

    /// The name people know it by.
    pub fn name(self) -> &'static str {
        match self {
            Agent::OpenCode => "OpenCode",
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Agy => "Antigravity",
            Agent::Gemini => "Gemini CLI",
        }
    }

    /// The program on PATH.
    pub fn program(self) -> &'static str {
        match self {
            Agent::OpenCode => "opencode",
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Agy => "agy",
            Agent::Gemini => "gemini",
        }
    }

    /// The folder that shows the agent has been set up on this machine, even when its program is
    /// not on PATH for this process.
    pub fn config_dir(self, dirs: &Dirs) -> PathBuf {
        let home = &dirs.agent_home;
        match self {
            Agent::OpenCode => dirs.opencode_config.clone(),
            Agent::Claude => home.join(".claude"),
            Agent::Codex => home.join(".codex"),
            Agent::Agy => home.join(".gemini").join("config"),
            Agent::Gemini => home.join(".gemini"),
        }
    }

    /// The user-level skills folder this agent reads. The Crtalo skill goes in as `SKILL_NAME`.
    /// Codex reads the shared `~/.agents/skills`, which OpenCode and Gemini CLI read as well.
    pub fn skills_dir(self, dirs: &Dirs) -> PathBuf {
        let home = &dirs.agent_home;
        match self {
            Agent::OpenCode => dirs.opencode_config.join("skills"),
            Agent::Claude => home.join(".claude").join("skills"),
            Agent::Codex => home.join(".agents").join("skills"),
            Agent::Agy => home.join(".gemini").join("config").join("skills"),
            Agent::Gemini => home.join(".gemini").join("skills"),
        }
    }

    /// Where the Crtalo skill sits for this agent.
    pub fn skill_path(self, dirs: &Dirs) -> PathBuf {
        self.skills_dir(dirs).join(SKILL_NAME)
    }

    /// Whether the agent's program is on PATH for this process.
    pub fn on_path(self) -> bool {
        crate::setup_assistant::find_program(std::env::var_os("PATH").as_deref(), self.program())
            .is_some()
    }

    /// Whether the agent is set up on this machine: its config folder exists, or its program is
    /// on PATH (`on_path`, passed in so tests and scratch runs do not depend on the real PATH).
    pub fn is_present(self, dirs: &Dirs, on_path: bool) -> bool {
        if on_path {
            return true;
        }
        match self {
            // Antigravity also creates `~/.gemini`, so Gemini CLI counts only with its own settings.
            Agent::Gemini => self.config_dir(dirs).join("settings.json").is_file(),
            _ => self.config_dir(dirs).is_dir(),
        }
    }

    /// The agent's own command that registers the stdio bridge as `SERVER_NAME`, for every user
    /// project. `None` for OpenCode, whose config is merged by hand from the setup fragment.
    /// The launcher path is stable across updates, so the entry stays valid.
    pub fn mcp_add_command(self, launcher: &Path) -> Option<Vec<String>> {
        let launcher = launcher.to_string_lossy().into_owned();
        let args: Vec<&str> = match self {
            Agent::OpenCode => return None,
            Agent::Claude => vec!["claude", "mcp", "add", "--scope", "user", SERVER_NAME, "--"],
            Agent::Codex => vec!["codex", "mcp", "add", SERVER_NAME, "--"],
            Agent::Agy => vec!["agy", "mcp", "add", SERVER_NAME, "--"],
            Agent::Gemini => vec!["gemini", "mcp", "add", "--scope", "user", SERVER_NAME],
        };
        let mut command: Vec<String> = args.into_iter().map(str::to_owned).collect();
        command.push(launcher);
        command.push(BRIDGE_ARG.to_owned());
        Some(command)
    }

    /// The agent's command that lists its MCP servers, read-only, for `doctor` and setup status.
    pub fn mcp_list_command(self) -> Vec<&'static str> {
        vec![self.program(), "mcp", "list"]
    }

    /// The agent an MCP client is, from the `clientInfo.name` it sends in `initialize`.
    pub fn from_client_name(name: &str) -> Option<Agent> {
        let name = name.to_ascii_lowercase();
        if name.contains("opencode") {
            Some(Agent::OpenCode)
        } else if name.contains("claude") {
            Some(Agent::Claude)
        } else if name.contains("codex") {
            Some(Agent::Codex)
        } else if name.contains("antigravity") || name.contains("agy") || name.contains("jetski") {
            Some(Agent::Agy)
        } else if name.contains("gemini") {
            Some(Agent::Gemini)
        } else {
            None
        }
    }

    /// The holder label shown in a window while a chat of this agent draws there.
    pub fn chat_label(agent: Option<Agent>) -> String {
        match agent {
            Some(agent) => format!("{} chat", agent.name()),
            None => "Agent chat".to_owned(),
        }
    }
}

/// The header the stdio bridge sends with every forwarded request, carrying the `clientInfo.name`
/// of the agent's `initialize` request.
pub const CLIENT_HEADER: &str = "X-Crtalo-Client";

/// The holder label for a chat, from the client that sent the request: the bridge's
/// `X-Crtalo-Client` first, then the `User-Agent` of a direct HTTP client. A client neither
/// recognises is "Agent chat".
pub fn holder_label(x_client: Option<&str>, user_agent: Option<&str>) -> String {
    let known = |name: Option<&str>| name.and_then(Agent::from_client_name);
    Agent::chat_label(known(x_client).or(known(user_agent)))
}

/// The one real copy of the skill. Each agent's skills folder links to it (or holds a copy where
/// links are not available), so an update changes every agent at once.
pub fn canonical_skill_dir(dirs: &Dirs) -> PathBuf {
    dirs.data.join("skills").join(SKILL_NAME)
}

/// The distinct skills folders of every agent, in table order. Two agents that read the same
/// folder share one entry, which names the first of them.
pub fn skill_targets(dirs: &Dirs) -> Vec<(Agent, PathBuf)> {
    let mut out: Vec<(Agent, PathBuf)> = Vec::new();
    for agent in Agent::ALL {
        let path = agent.skill_path(dirs);
        if !out.iter().any(|(_, p)| p == &path) {
            out.push((agent, path));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::{PathEnv, Platform, resolve};

    fn linux(home: &str) -> Dirs {
        let env = PathEnv {
            home: Some(PathBuf::from(home)),
            xdg_runtime_dir: Some(PathBuf::from("/run/user/1")),
            ..PathEnv::default()
        };
        resolve(&env, Platform::Linux).unwrap()
    }

    #[test]
    fn skill_folders_follow_each_agents_convention() {
        let dirs = linux("/home/t");
        let skill = |a: Agent| a.skill_path(&dirs);
        assert_eq!(
            skill(Agent::OpenCode),
            PathBuf::from("/home/t/.config/opencode/skills/crtalo")
        );
        assert_eq!(
            skill(Agent::Claude),
            PathBuf::from("/home/t/.claude/skills/crtalo")
        );
        assert_eq!(
            skill(Agent::Codex),
            PathBuf::from("/home/t/.agents/skills/crtalo")
        );
        assert_eq!(
            skill(Agent::Agy),
            PathBuf::from("/home/t/.gemini/config/skills/crtalo")
        );
        assert_eq!(
            skill(Agent::Gemini),
            PathBuf::from("/home/t/.gemini/skills/crtalo")
        );
        assert_eq!(skill_targets(&dirs).len(), 5);
    }

    #[test]
    fn a_scratch_home_keeps_every_agent_folder_inside_it() {
        let env = PathEnv {
            crtalo_home: Some(PathBuf::from("/scratch")),
            home: Some(PathBuf::from("/home/real")),
            xdg_runtime_dir: Some(PathBuf::from("/run/user/1")),
            ..PathEnv::default()
        };
        let dirs = resolve(&env, Platform::Linux).unwrap();
        for (_, path) in skill_targets(&dirs) {
            assert!(path.starts_with("/scratch"), "{}", path.display());
        }
        assert!(canonical_skill_dir(&dirs).starts_with("/scratch"));
    }

    #[test]
    fn antigravity_alone_does_not_make_gemini_present() {
        let root =
            std::env::temp_dir().join(format!("crtalo-agents-gemini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let env = PathEnv {
            crtalo_home: Some(root.clone()),
            xdg_runtime_dir: Some(PathBuf::from("/run/user/1")),
            ..PathEnv::default()
        };
        let dirs = resolve(&env, Platform::Linux).unwrap();
        std::fs::create_dir_all(Agent::Agy.config_dir(&dirs)).unwrap();
        assert!(Agent::Agy.is_present(&dirs, false));
        assert!(!Agent::Gemini.is_present(&dirs, false));
        std::fs::write(Agent::Gemini.config_dir(&dirs).join("settings.json"), "{}").unwrap();
        assert!(Agent::Gemini.is_present(&dirs, false));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn slugs_round_trip_and_accept_common_names() {
        for agent in Agent::ALL {
            assert_eq!(Agent::from_slug(agent.slug()), Some(agent));
        }
        assert_eq!(Agent::from_slug("Claude-Code"), Some(Agent::Claude));
        assert_eq!(Agent::from_slug("antigravity"), Some(Agent::Agy));
        assert_eq!(Agent::from_slug("cursor"), None);
        assert_eq!(
            serde_json::to_string(&Agent::Agy).unwrap(),
            "\"agy\"".to_owned()
        );
    }

    #[test]
    fn mcp_commands_register_the_stdio_bridge() {
        let launcher = Path::new("/home/t/.local/bin/crtalo");
        assert_eq!(Agent::OpenCode.mcp_add_command(launcher), None);
        let claude = Agent::Claude.mcp_add_command(launcher).unwrap();
        assert_eq!(
            claude,
            [
                "claude",
                "mcp",
                "add",
                "--scope",
                "user",
                "crtalo-headless",
                "--",
                "/home/t/.local/bin/crtalo",
                "mcp"
            ]
        );
        for agent in [Agent::Codex, Agent::Agy, Agent::Gemini] {
            let command = agent.mcp_add_command(launcher).unwrap();
            assert_eq!(command[0], agent.program());
            assert!(command.ends_with(&["/home/t/.local/bin/crtalo".into(), "mcp".into()]));
        }
    }

    #[test]
    fn client_names_map_to_agents() {
        assert_eq!(Agent::from_client_name("opencode"), Some(Agent::OpenCode));
        assert_eq!(Agent::from_client_name("claude-code"), Some(Agent::Claude));
        assert_eq!(
            Agent::from_client_name("codex-mcp-client"),
            Some(Agent::Codex)
        );
        assert_eq!(Agent::from_client_name("mystery"), None);
        assert_eq!(Agent::chat_label(Some(Agent::Claude)), "Claude Code chat");
        assert_eq!(Agent::chat_label(None), "Agent chat");
    }

    #[test]
    fn a_chat_is_labelled_by_the_client_that_sent_the_request() {
        // The bridge's header names the agent; a direct HTTP client is identified by User-Agent.
        assert_eq!(
            holder_label(Some("claude-code"), Some("node")),
            "Claude Code chat"
        );
        assert_eq!(holder_label(None, Some("opencode/1.2.3")), "OpenCode chat");
        assert_eq!(holder_label(Some("codex-mcp-client"), None), "Codex chat");
        // An unknown bridge name falls back to the User-Agent, then to the generic label.
        assert_eq!(
            holder_label(Some("mystery"), Some("gemini-cli/0.9")),
            "Gemini CLI chat"
        );
        assert_eq!(holder_label(Some("mystery"), Some("curl/8")), "Agent chat");
        assert_eq!(holder_label(None, None), "Agent chat");
    }

    #[test]
    fn release_skill_names_only_real_commands() {
        // release/skill.md is what agents read from crtalo.app/skill.md. Every command it names must
        // exist, and every --agent slug it names must be one that Agent::ALL has.
        const SKILL: &str = include_str!("../release/skill.md");
        // The subcommands the skill may name.
        const SUBCOMMANDS: [&str; 12] = [
            "install",
            "update",
            "rollback",
            "uninstall",
            "doctor",
            "service",
            "mcp",
            "connect",
            "selftest",
            "share",
            "merge",
            "pack",
        ];

        let lines: Vec<&str> = SKILL.lines().collect();
        assert_eq!(
            lines.first(),
            Some(&"---"),
            "the skill starts with frontmatter"
        );
        let close = lines[1..]
            .iter()
            .position(|line| *line == "---")
            .expect("the frontmatter ends")
            + 1;
        assert!(
            lines[1..close].contains(&"name: crtalo-setup"),
            "the skill is named crtalo-setup, not crtalo"
        );
        assert!(lines.contains(&"# Crtalo setup (v{{VERSION}})"));
        assert!(SKILL.contains("crtalo selftest"));

        // Commands are the lines of code blocks and the code spans. Prose is not checked.
        let mut commands: Vec<&str> = Vec::new();
        let mut in_fence = false;
        for line in &lines[close + 1..] {
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                in_fence = !in_fence;
            } else if in_fence {
                commands.push(trimmed);
            } else {
                commands.extend(trimmed.split('`').skip(1).step_by(2));
            }
        }

        let mut named = 0;
        let mut slugs_named = Vec::new();
        for command in commands {
            let Some(rest) = command.strip_prefix("crtalo") else {
                continue;
            };
            if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                continue; // For example crtalo-setup.
            }
            let mut words = rest.split_whitespace();
            if let Some(sub) = words.next()
                && !sub.starts_with('-')
                && !sub.starts_with('#')
            {
                assert!(
                    SUBCOMMANDS.contains(&sub),
                    "the skill names `crtalo {sub}`, which is not a subcommand"
                );
                named += 1;
            }
            while let Some(word) = words.next() {
                if word == "--agent"
                    && let Some(value) = words.next()
                    && !value.starts_with('<')
                {
                    slugs_named.push(value.to_owned());
                }
            }
        }
        assert!(
            named >= 8,
            "the skill names only {named} commands; the check found too few"
        );

        for value in &slugs_named {
            for slug in value.split('|') {
                assert!(
                    slug == "all" || Agent::ALL.iter().any(|a| a.slug() == slug),
                    "the skill passes --agent {slug}, which is not an agent slug"
                );
            }
        }
        for agent in Agent::ALL {
            assert!(
                SKILL.contains(&format!("`{}`", agent.slug())),
                "the skill's agent table does not name {}",
                agent.slug()
            );
        }
    }
}
