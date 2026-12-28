use super::*;
use anyhow::{anyhow, bail};
use claude_code_manager_core::automations::{
    plan::{Outcome, Report},
    Extra,
};
use claude_code_manager_orch::{
    client,
    protocol::{Attempt, Request, Response},
    scheduler::{self, Action},
    service,
};

impl Automations {
    pub(super) fn control(&self, reg: &Registry, store: &RegistryStore) -> Result<String> {
        let db = store.automations();
        let resolve = |reference: &Option<String>| -> Result<Uuid> {
            let id = reg.resolve(Path::new("."), reference.as_deref())?;
            ensure!(db.contains(id)?, "workspace {id} is not an automation");
            Ok(id)
        };
        let action = match &self.op {
            Op::Runs { reference, limit } => {
                let rows = scheduler::runs(&db, resolve(reference)?, limit.get())?;
                return Ok(if self.json {
                    serde_json::to_string(&rows)?
                } else {
                    rows.into_iter()
                        .map(|e| {
                            format!(
                                "{}  {}  attempt {}  {}",
                                e.run_id,
                                DateTime::<Utc>::from_timestamp_millis(e.at_ms)
                                    .map_or_else(|| e.at_ms.to_string(), |at| at.to_rfc3339()),
                                e.attempt,
                                e.outcome
                                    .map_or(e.transition, |o| format!("{o:?}").to_lowercase())
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                });
            }
            Op::Logs { run_id, attempt } => {
                let text = scheduler::logs(&db, *run_id, *attempt)?;
                return Ok(if self.json {
                    json!({"run_id":run_id,"log":text}).to_string()
                } else {
                    text.trim_end_matches('\n').to_owned()
                });
            }
            Op::Run { reference, slot } => Action::Run {
                id: resolve(reference)?,
                slot: slot.clone(),
            },
            Op::Enable { reference } => Action::Enable {
                id: resolve(reference)?,
            },
            Op::Pause { reference } => Action::Pause {
                id: resolve(reference)?,
            },
            Op::Cancel { run_id } => Action::Cancel { run_id: *run_id },
            Op::Doctor => Action::Doctor,
            Op::Report {
                summary,
                key,
                attention,
                failed,
                ..
            } => {
                let attempt = Attempt::from_vars(|key| std::env::var(key).ok())
                    .map_err(anyhow::Error::msg)?
                    .context("report requires an active automation attempt")?;
                let outcome = if *failed {
                    Outcome::Failed
                } else if *attention {
                    Outcome::Attention
                } else {
                    Outcome::Quiet
                };
                Action::Report {
                    attempt,
                    report: Report {
                        summary: summary.clone(),
                        key: key.clone(),
                        outcome,
                        extra: Extra::new(),
                    },
                }
            }
            _ => bail!("expected an automation action"),
        };
        let cfg = crate::live::config()?;
        let running = client::running(&cfg).map_err(anyhow::Error::msg)?;
        let answer = if !running && matches!(action, Action::Doctor) {
            scheduler::offline_doctor(&db)
        } else if !running && matches!(action, Action::Pause { .. }) {
            let Action::Pause { id } = action else {
                bail!("missing automation")
            };
            Response::Automation {
                value: scheduler::pause(&db, id)?,
            }
        } else {
            if !running
                && (cfg.custom_roots || !service::installed(&cfg).map_err(anyhow::Error::msg)?)
            {
                bail!("automation scheduler unavailable. Run ccm daemon install");
            }
            let start = crate::live::starter(&cfg)?;
            client::request(
                &cfg,
                &Request::Automation(action),
                (!running).then_some(&start as client::Starter<'_>),
            )
            .map_err(anyhow::Error::msg)?
            .deadline(std::time::Duration::from_secs(30))
            .next()
            .transpose()
            .map_err(anyhow::Error::msg)?
            .ok_or_else(|| anyhow!(client::NO_ANSWER))?
        };
        let value = match answer {
            Response::Automation { value } => value,
            Response::Error { message, .. } => bail!("{message}"),
            _ => bail!("unexpected automation response"),
        };
        if self.json {
            return Ok(value.to_string());
        }
        if matches!(self.op, Op::Doctor) {
            let issues = value["problems"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            return Ok(if issues.is_empty() {
                "Scheduler running. No problems found.".into()
            } else {
                issues.join("\n")
            });
        }
        if let Some(run) = value["run_id"].as_str() {
            return Ok(run.to_owned());
        }
        Ok(format!(
            "{}  {}",
            value["id"].as_str().unwrap_or_default(),
            if value["enabled"] == true {
                "enabled"
            } else {
                "paused"
            }
        ))
    }
}
