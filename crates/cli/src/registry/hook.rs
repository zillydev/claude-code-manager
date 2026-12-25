use anyhow::{Context, Result};
use clap::{Subcommand, ValueEnum};
use claude_code_manager_core::registry::{guard::Client, RegistryStore, SpaceConfig};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Debug, Subcommand)]
pub enum Hook {
    CodexSessionStart,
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
}

fn session_start(store: &RegistryStore) -> Result<String> {
    let event: Value = serde_json::from_reader(std::io::stdin().lock())?;
    let Some(cwd) = event["cwd"]
        .as_str()
        .filter(|cwd| Path::new(cwd).is_absolute())
    else {
        return Ok(String::new());
    };
    let Some(context) = store.session_context(Path::new(cwd))? else {
        return Ok(String::new());
    };
    Ok(serde_json::json!({"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":context}}).to_string())
}

impl Hook {
    pub fn run(&self, store: &RegistryStore) -> Result<ExitCode> {
        match self {
            Self::CheckSpace => {
                let text = std::io::read_to_string(std::io::stdin().lock())?;
                SpaceConfig::parse(&text)?.check_index(
                    &std::env::current_dir()?,
                    std::env::var_os("GIT_INDEX_FILE").as_deref(),
                )?;
                Ok(ExitCode::SUCCESS)
            }
            Self::CodexSessionStart => crate::output::print(session_start(store), false),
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
                let client = match client {
                    Protocol::Claude => Client::Claude,
                    Protocol::Agy => Client::Agy,
                    Protocol::Codex => Client::Codex,
                };
                let event: Value =
                    serde_json::from_reader(std::io::stdin().lock()).unwrap_or_default();
                let home = PathBuf::from(std::env::var_os("HOME").context("missing HOME")?);
                let cwd = std::env::current_dir()?;
                let refusal = store.pre_tool(client, &event, &cwd, &home);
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
