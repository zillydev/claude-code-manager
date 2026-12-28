//! The diagnostics need no service ownership and never change an automation.
use super::*;
use claude_code_manager_core::{automations::view::snapshot, registry::RegistryStore};
use serde_json::json;
use std::fs;

pub(super) fn doctor(owner: bool, reason: &str, full: Option<bool>, db: &Store) -> Response {
    actions::response((|| {
        let mut problems = Vec::new();
        if !owner {
            problems.push(format!("{reason}. {INSTALL}"));
        }
        if full.is_none() {
            problems.push("System Capabilities unreadable, assuming full wake".into());
        }
        let path = db.path();
        let config = path
            .parent()
            .and_then(|p| p.parent())
            .context("missing config directory")?;
        let registry = RegistryStore::new(config).load()?;
        for a in snapshot(
            &registry,
            &db.load()?,
            chrono::Utc::now().timestamp_millis(),
        )? {
            if a.clock_error {
                problems.push(format!("{}: clock error", a.id));
            }
            if a.stuck_cancel() {
                problems.push(format!("{}: cancel has not finished", a.id));
            }
            if a.unapplied_edits || a.record.applied.is_none() {
                problems.push(format!("{}: unapplied edits", a.id));
            }
            let source = a.record.applied.or_else(|| {
                let text = fs::read_to_string(a.path.join("automation.toml")).ok()?;
                claude_code_manager_core::automations::config::Snapshot::parse(
                    &text,
                    chrono::Utc::now(),
                )
                .ok()
            });
            if let Some(s) = source {
                let args = &s.config.command;
                if let Some(script) = args.first().and_then(|cmd| {
                    if matches!(
                        cmd.rsplit('/').next(),
                        Some("bash" | "sh" | "zsh" | "python" | "python3" | "node" | "nu")
                    ) {
                        args.get(1).filter(|v| !v.starts_with('-'))
                    } else {
                        Some(cmd).filter(|s| s.contains('/'))
                    }
                }) && !a.path.join(script).is_file()
                {
                    problems.push(format!("{}: missing script {script}", a.id));
                }
            }
        }
        Ok(json!({"owner":owner,"scheduler_lock":owner,"full_wake":full,"problems":problems}))
    })())
}

pub fn offline_doctor(db: &Store) -> Response {
    doctor(false, "daemon unavailable", power::full_wake(), db)
}
