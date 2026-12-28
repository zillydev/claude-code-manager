//! Workspace configuration, schedule previews and service-owned actions.
mod control;
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use clap::{Args, Subcommand};
use claude_code_manager_core::{
    automations::{
        config::{digest, Snapshot},
        plan::{Record, Slot},
    },
    registry::{Registry, RegistryStore, WorkFilter, Workspace},
};
use serde_json::{json, Value};
use std::{fs, num::NonZeroUsize, path::Path};
use uuid::Uuid;

/// Usage failures need the JSON envelope even when clap cannot produce an operation.
pub fn wants_json() -> bool {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--root" | "--agy-root" | "--codex-root" | "--cache-dir") => {
                args.next();
            }
            Some("automation") => return args.any(|arg| arg == "--json"),
            Some(option) if option.starts_with('-') => continue,
            _ => return false,
        }
    }
    false
}

#[derive(Debug, Args)]
pub struct Automations {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    op: Op,
}

#[derive(Debug, Subcommand)]
enum Op {
    /// Start scheduling the applied configuration.
    Enable {
        #[arg(value_name = "REF")]
        reference: Option<String>,
    },
    /// Stop future slots while allowing a started run to finish.
    Pause {
        #[arg(value_name = "REF")]
        reference: Option<String>,
    },
    /// Start one manual run, including while paused.
    Run {
        #[arg(value_name = "REF")]
        reference: Option<String>,
        #[arg(long)]
        slot: Option<String>,
    },
    /// Cancel a live run and its linked sessions.
    Cancel { run_id: Uuid },
    /// Show recent runs, newest first.
    Runs {
        #[arg(value_name = "REF")]
        reference: Option<String>,
        #[arg(long, default_value = "20")]
        limit: NonZeroUsize,
    },
    /// Read stdout and stderr from one attempt (default: latest).
    Logs {
        run_id: Uuid,
        #[arg(long)]
        attempt: Option<u32>,
    },
    /// Record a result on this script or linked agent's current attempt.
    Report {
        #[arg(long)]
        summary: String,
        #[arg(long, group = "outcome")]
        quiet: bool,
        #[arg(long, group = "outcome")]
        attention: bool,
        #[arg(long, group = "outcome")]
        failed: bool,
        #[arg(long)]
        key: Option<String>,
    },
    /// Check the installed scheduler, power and scripts.
    Doctor,
    /// Create a paused automation workspace.
    Init {
        #[arg(long)]
        space: Option<String>,
        #[arg(long)]
        repo: Option<String>,
        #[arg(long, default_value = "")]
        name: String,
    },
    /// Check automation.toml and preview the next three slots without saving.
    Validate {
        #[arg(value_name = "REF")]
        reference: Option<String>,
    },
    /// Save the validated file without changing whether the automation is enabled.
    Apply {
        #[arg(value_name = "REF")]
        reference: Option<String>,
    },
    /// Show upcoming slots from the applied schedule or an unapplied draft.
    Next {
        #[arg(value_name = "REF")]
        reference: Option<String>,
        #[arg(long, default_value = "3")]
        count: NonZeroUsize,
    },
    /// List automation workspaces.
    Ls {
        #[arg(long)]
        space: Option<String>,
        #[arg(long)]
        repo: Option<String>,
        /// draft, paused, enabled, active, archived, attention, or clock_error.
        #[arg(long)]
        status: Option<String>,
    },
    /// Inspect the applied configuration, local edits and most recent run.
    Get {
        #[arg(value_name = "REF")]
        reference: Option<String>,
    },
}

fn status(w: &Workspace, r: &Record, now: i64) -> &'static str {
    if w.archived_at.is_some() {
        "archived"
    } else if r.clock_error(now) {
        "clock_error"
    } else if r.active.is_some() {
        "active"
    } else if r.stale(now) || !r.unresolved.is_empty() {
        "attention"
    } else if r.enabled {
        "enabled"
    } else if r.applied.is_none() {
        "draft"
    } else {
        "paused"
    }
}

fn read(w: &Workspace, now: DateTime<Utc>) -> Result<Snapshot> {
    let file = w.path.join("automation.toml");
    let text = fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    Snapshot::parse(&text, now)
}

fn upcoming(
    id: Uuid,
    record: &Record,
    snapshot: &Snapshot,
    now: DateTime<Utc>,
    count: usize,
) -> Result<Vec<Value>> {
    let after = record
        .consumed
        .map_or(now.timestamp_millis(), |ms| ms.max(now.timestamp_millis()));
    let after =
        DateTime::from_timestamp_millis(after).context("consumed mark outside supported range")?;
    snapshot
        .config
        .next_slots(id, record.generation, after, count)?
        .into_iter()
        .map(slot)
        .collect()
}

fn slot(slot: Slot) -> Result<Value> {
    let mut value = json!(slot);
    value["at"] =
        json!(DateTime::<Utc>::from_timestamp_millis(slot.at_ms).context("unsupported slot")?);
    Ok(value)
}

fn display_slot(v: &Value) -> String {
    let time = v["at"].as_str().unwrap_or("—");
    v["name"]
        .as_str()
        .map_or_else(|| time.to_owned(), |s| format!("{time}  {s}"))
}

fn row(reg: &Registry, id: Uuid, record: &Record, now: i64) -> Value {
    let w = &reg.workspaces[&id];
    json!({"id":id,"space":w.space,"name":w.name,"kind":w.kind,"path":w.path,
        "linked_repo":w.linked_repo,"repo":w.linked_repo.map(|r|&reg.repos[&r].name),
        "enabled":record.enabled,"status":status(w,record,now),"generation":record.generation,
        "clock_error":record.clock_error(now)})
}

impl Automations {
    pub fn json(&self) -> bool {
        self.json
    }

    pub fn execute(&self, store: &RegistryStore) -> Result<String> {
        let reg = store.load()?;
        let cwd = Path::new(".");
        let db = store.automations();
        let now = Utc::now();
        let reference = match &self.op {
            Op::Init { space, repo, name } => {
                let cwd = cwd.canonicalize()?;
                let space = space
                    .as_deref()
                    .or_else(|| reg.space_at(&cwd))
                    .context("outside every space, specify --space <space>")?;
                let (id, w) = store.init_automation(space, name, repo.as_deref())?;
                return Ok(if self.json {
                    json!({"id":id,"name":w.name,"path":w.path,"space":w.space,"kind":w.kind,"linked_repo":w.linked_repo,"status":"draft","enabled":false}).to_string()
                } else {
                    w.path.display().to_string()
                });
            }
            Op::Ls {
                space,
                repo,
                status,
            } => {
                let filter = WorkFilter {
                    space: space.clone(),
                    repo: repo.clone(),
                    ..Default::default()
                };
                let selection = reg.select_work(&filter, cwd, std::iter::empty())?;
                let data = db.load()?;
                if let Some(s) = status {
                    ensure!(
                        matches!(
                            s.as_str(),
                            "draft"
                                | "paused"
                                | "active"
                                | "enabled"
                                | "archived"
                                | "attention"
                                | "clock_error"
                        ),
                        "unknown automation status {s:?}"
                    );
                }
                let mut rows = Vec::new();
                for (id, record) in &data.automations {
                    if !selection.workspaces.contains(id) {
                        continue;
                    }
                    let value = row(&reg, *id, record, now.timestamp_millis());
                    if status
                        .as_ref()
                        .is_none_or(|s| value["status"] == s.as_str())
                    {
                        rows.push(value);
                    }
                }
                return Ok(if self.json {
                    Value::Array(rows).to_string()
                } else {
                    rows.iter()
                        .map(|r| {
                            format!(
                                "{}  {}  {}  {}  {}",
                                r["id"].as_str().unwrap_or_default(),
                                r["status"].as_str().unwrap_or_default(),
                                r["space"].as_str().unwrap_or_default(),
                                r["name"].as_str().unwrap_or_default(),
                                r["repo"].as_str().unwrap_or("")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                });
            }
            Op::Apply { reference }
            | Op::Validate { reference }
            | Op::Next { reference, .. }
            | Op::Get { reference } => reference,
            _ => return self.control(&reg, store),
        };
        let id = reg.resolve(cwd, reference.as_deref())?;
        let w = &reg.workspaces[&id];
        let mut record = db
            .load()?
            .automations
            .remove(&id)
            .with_context(|| format!("workspace {id} is not an automation"))?;
        if matches!(self.op, Op::Get { .. }) {
            let mut out = row(&reg, id, &record, now.timestamp_millis());
            let disk = fs::read(w.path.join("automation.toml"));
            let hash = disk.as_deref().ok().map(digest);
            let drift = record
                .applied
                .as_ref()
                .is_none_or(|s| Some(&s.sha256) != hash.as_ref());
            let latest = db.history(id).entries()?.pop();
            let mut next = None;
            let mut summary = "No applied configuration".to_string();
            if let Some(applied) = &record.applied {
                summary = applied.config.summary()?;
                next = upcoming(id, &record, applied, now, 1)?.pop();
            }
            out["applied"] = json!(record.applied);
            out["unapplied_edits"] = json!(drift);
            out["disk_error"] = json!(disk.err().map(|e| e.to_string()));
            out["latest_run"] = json!(latest);
            out["next_run"] = json!(next);
            out["summary"] = json!(summary);
            out["active"] = json!(record.active);
            out["unresolved"] = json!(record.unresolved);
            out["stale"] = json!(record.stale(now.timestamp_millis()));
            out["consumed"] = json!(record.consumed);
            out["last_success_at"] = json!(record.last_success_at);
            out["last_enabled_at"] = json!(record.last_enabled_at);
            if self.json {
                return Ok(out.to_string());
            }
            let status = status(w, &record, now.timestamp_millis());
            let applied = serde_json::to_string_pretty(&record.applied)?;
            let last = latest.map_or_else(
                || "—".to_string(),
                |r| format!("{}  {}", r.run_id, r.transition),
            );
            let next = next.as_ref().map_or_else(|| "—".to_string(), display_slot);
            return Ok(format!("{}  {id}  {status}\n{}\n{summary}\nUnapplied edits  {drift}\nLatest run  {last}\nNext slot  {next}\nApplied configuration\n{applied}",w.name,w.path.display()));
        }
        let (snapshot, count) = match &self.op {
            Op::Next { count, .. } => {
                let snapshot = match record.applied.clone() {
                    Some(applied) => applied,
                    None => read(w, now)?,
                };
                (snapshot, count.get())
            }
            _ => {
                let snapshot = read(w, now)?;
                if matches!(self.op, Op::Apply { .. }) {
                    record = db.apply(id, snapshot.clone(), now.timestamp_millis())?;
                } else {
                    record.apply(snapshot.clone(), now.timestamp_millis())?;
                }
                (snapshot, 3)
            }
        };
        let next = upcoming(id, &record, &snapshot, now, count)?;
        let summary = snapshot.config.summary()?;
        if self.json {
            return Ok(json!({"id":id,"enabled":record.enabled,"sha256":snapshot.sha256,"generation":record.generation,"summary":summary,"next":next}).to_string());
        }
        let mut lines = vec![summary];
        lines.extend(next.iter().map(display_slot));
        if matches!(self.op, Op::Apply { .. }) {
            lines.push(format!(
                "Applied · {}",
                if record.enabled { "enabled" } else { "paused" }
            ));
        }
        Ok(lines.join("\n"))
    }
}
