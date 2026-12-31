use anyhow::{Context, Result};
use clap::{Subcommand, ValueEnum};
use claude_code_manager_core::registry::{
    guard::{Client, Refusal},
    RegistryStore, SpaceConfig,
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Debug, Subcommand)]
pub enum Hook {
    CodexSessionStart,
    SessionStart {
        client: Protocol,
    },
    /// Check a harness’s staged space.toml on stdin.
    CheckSpace,
    /// Read a client's tool request from stdin.
    PreToolUse {
        client: Protocol,
        #[arg(long)]
        json: bool,
    },
    /// List refusals and count them by guard.
    Log {
        #[arg(long, default_value_t = 7)]
        days: u32,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Protocol {
    Claude,
    Codex,
    Agy,
    #[value(name = "opencode")]
    OpenCode,
}

impl From<Protocol> for Client {
    fn from(value: Protocol) -> Self {
        match value {
            Protocol::Claude => Self::Claude,
            Protocol::Agy => Self::Agy,
            Protocol::Codex => Self::Codex,
            Protocol::OpenCode => Self::OpenCode,
        }
    }
}

fn session_start(store: &RegistryStore, client: Client) -> Result<String> {
    let event: Value = serde_json::from_reader(std::io::stdin().lock())?;
    let name = event["hook_event_name"].as_str().unwrap_or("SessionStart");
    let source = event["source"].as_str();
    let skip = match client {
        Client::Claude => match name {
            "SubagentStart" => source == Some("resume"),
            "SessionStart" => !matches!(source, Some("startup" | "clear" | "compact")),
            _ => true,
        },
        Client::Codex => source == Some("resume"),
        Client::Agy => false,
        Client::OpenCode => true,
    };
    if skip {
        return Ok(String::new());
    }
    let cwd = event["cwd"].as_str().or_else(|| match client {
        Client::Agy => event["workspacePaths"][0].as_str(),
        _ => None,
    });
    let Some(cwd) = cwd.map(Path::new).filter(|p| p.is_absolute()) else {
        return Ok(String::new());
    };
    let Some(context) = store.session_context(client, cwd)? else {
        return Ok(String::new());
    };
    if context.is_empty() {
        return Ok(String::new());
    }
    let output = match client {
        Client::Agy => {
            serde_json::json!({"injectSteps":[{"systemMessage":{"systemMessage":context}}]})
        }
        _ => {
            serde_json::json!({"hookSpecificOutput":{"hookEventName":name,"additionalContext":context}})
        }
    };
    Ok(output.to_string())
}

fn pre_tool(store: &RegistryStore, client: Client) -> Result<Option<Refusal>> {
    let event = serde_json::from_reader(std::io::stdin().lock())
        .context("invalid hook event JSON. Check the client hook input")?;
    let home = std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .context("missing HOME. Set HOME for the hook process")?;
    let launch = match client {
        Client::Claude => std::env::var_os("CLAUDE_PROJECT_DIR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        Client::Codex | Client::OpenCode => Some(
            std::env::current_dir()
                .context("cannot read hook directory. Restart in an accessible folder")?,
        ),
        Client::Agy => None,
    };
    store.pre_tool(client, &event, launch.as_deref(), Path::new(&home))
}

impl Hook {
    pub fn run(&self, store: &RegistryStore) -> Result<ExitCode> {
        match self {
            Self::CheckSpace => {
                let text = std::io::read_to_string(std::io::stdin().lock())?;
                let left = SpaceConfig::parse(&text)?.check_index(
                    &std::env::current_dir()?,
                    std::env::var_os("GIT_INDEX_FILE").as_deref(),
                )?;
                if !left.is_empty() {
                    eprintln!(
                        "Warning: ccm ignores {}. Remove from this harness.",
                        left.join(", ")
                    );
                }
                Ok(ExitCode::SUCCESS)
            }
            Self::CodexSessionStart => {
                crate::output::print(session_start(store, Client::Codex), false)
            }
            Self::SessionStart { client } => {
                crate::output::print(session_start(store, (*client).into()), false)
            }
            Self::Log { days, json } => {
                let result = store.hook_log(*days).and_then(|log| {
                    if *json {
                        return Ok(serde_json::to_string(&log)?);
                    }
                    let mut lines = vec![format!(
                        "{} refusals in the last {days} days",
                        log.entries.len()
                    )];
                    lines.extend(
                        log.counts
                            .iter()
                            .map(|(rule, count)| format!("{rule}\t{count}")),
                    );
                    lines.extend(
                        log.entries
                            .iter()
                            .map(|e| format!("{}\t{}\t{}\t{}", e.at, e.client, e.rule, e.reason)),
                    );
                    Ok(lines.join("\n"))
                });
                crate::output::print(result, *json)
            }
            Self::PreToolUse { client, json } => {
                let client = (*client).into();
                let refusal =
                    pre_tool(store, client).map_err(|err| store.guard_error(client, err))?;
                if let (Client::Claude, false, Some(block)) = (client, *json, &refusal) {
                    eprintln!("{}", block.reason);
                    return Ok(ExitCode::from(2));
                }
                let text = client.response(refusal.as_ref().map(|r| r.reason.as_str()));
                if !text.is_empty() {
                    println!("{text}");
                }
                Ok(ExitCode::SUCCESS)
            }
        }
    }
}
