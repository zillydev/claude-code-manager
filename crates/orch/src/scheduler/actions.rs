use super::*;
use ccm_core::run::matches_attempt;
use claude_code_manager_core::automations::{Extra, plan::SessionLink};
use serde_json::{Value, json};

pub(super) fn response(value: Result<Value>) -> Response {
    match value {
        Ok(value) => Response::Automation { value },
        Err(e) => Response::error(format!("{e:#}")),
    }
}

pub fn pause(db: &Store, id: Uuid) -> Result<Value> {
    db.transition(id, |r| {
        r.pause();
        Ok(json!({"id":id,"enabled":false}))
    })
}

fn current<'a>(r: &'a mut Record, ctx: &Attempt) -> Result<&'a mut Active> {
    r.active
        .as_mut()
        .filter(|a| matches_attempt(a, ctx) && matches!(a.phase, Phase::Running | Phase::Waiting))
        .context("stale or fenced automation attempt")
}

// Cancellation must see a linked host even between saving its link and installing its generation.
pub(crate) struct Starting {
    starts: Arc<std::sync::Mutex<BTreeSet<Attempt>>>,
    ctx: Attempt,
}
impl Drop for Starting {
    fn drop(&mut self) {
        self.starts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.ctx);
    }
}
impl Scheduler {
    fn starting(&self, ctx: &Attempt) -> Starting {
        self.starts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(ctx.clone());
        Starting {
            starts: self.starts.clone(),
            ctx: ctx.clone(),
        }
    }
    pub(crate) fn resume(&self, ctx: &Attempt) -> Result<Starting> {
        let guard = self.starting(ctx);
        let id = ctx.automation_id.parse::<Uuid>()?;
        if let Some(active) = self
            .db
            .load()?
            .automations
            .get(&id)
            .and_then(|r| r.active.as_ref())
            && matches_attempt(active, ctx)
        {
            ensure!(
                matches!(active.phase, Phase::Running | Phase::Waiting),
                "automation attempt is ending"
            );
        }
        Ok(guard)
    }
    pub(crate) fn link(&self, ctx: &Attempt, session: &str) -> Result<Starting> {
        let guard = self.starting(ctx);
        ensure!(self.owner(), "{INSTALL}");
        self.db.transition(ctx.automation_id.parse()?, |record| {
            let active = current(record, ctx)?;
            active.sessions.push(SessionLink {
                session: session.into(),
                canonical_id: None,
                attempt: ctx.attempt,
                extra: Extra::new(),
            });
            Ok(guard)
        })
    }

    pub(crate) fn rekey(&self, ctx: &Attempt, from: &str, to: &str) -> Result<()> {
        let Some(tx) = &self.tx else { return Ok(()) };
        let id = ctx.automation_id.parse()?;
        let run_id = ctx.run_id.parse()?;
        let changed = self.db.transition(id, |r| {
            if let Some(a) = r.active.as_mut().filter(|a| a.run_id == run_id) {
                for link in &mut a.sessions {
                    link.rekey(ctx.attempt, from, to);
                }
            }
            self.db.history(id).rekey(run_id, ctx.attempt, from, to)
        })?;
        // A history-only edit leaves automations.json unchanged, so its watcher cannot wake the desktop.
        if changed {
            tx.send(Job::HistoryChanged)
                .map_err(|_| anyhow::anyhow!("scheduler stopped"))?;
        }
        Ok(())
    }
}

impl Worker {
    pub(super) fn action(&mut self, action: Action) -> Response {
        if matches!(action, Action::Doctor) {
            return view::doctor(true, "", self.full(), &self.db);
        }
        #[cfg(debug_assertions)]
        let stage = match &action {
            Action::Run { .. } => "claim",
            Action::Report { .. } => "report",
            Action::Cancel { .. } => "cancel",
            _ => "action",
        };
        let result = self.perform(action);
        #[cfg(debug_assertions)]
        if result.is_ok() {
            self.checkpoint(stage);
        }
        response(result)
    }

    fn perform(&mut self, action: Action) -> Result<Value> {
        let now = self.now();
        match action {
            Action::Enable { id } => {
                let _claim = self
                    .hosts
                    .claim_workspace(id)
                    .context("workspace reserved for archive")?;
                self.db.enable(id, now)?;
                Ok(json!({"id":id,"enabled":true}))
            }
            Action::Pause { id } => pause(&self.db, id),
            Action::Run { id, slot } => {
                let _claim = self
                    .hosts
                    .claim_workspace(id)
                    .context("workspace reserved for archive")?;
                let run_id = Uuid::now_v7();
                ensure!(
                    slot.as_ref()
                        .is_none_or(|s| !s.contains('\0') && !s.trim().is_empty()),
                    "invalid slot name"
                );
                self.db.admitted(id, |r| {
                    r.manual_with_slot(run_id, slot.clone())?;
                    Ok(json!({"id":id,"run_id":run_id,"slot":slot}))
                })
            }
            Action::Cancel { run_id } => {
                let id = self
                    .db
                    .load()?
                    .automations
                    .into_iter()
                    .find(|(_, r)| r.active.as_ref().is_some_and(|a| a.run_id == run_id))
                    .context("no such active run")?
                    .0;
                self.db.transition(id, |r| {
                    let run = r
                        .active
                        .as_mut()
                        .filter(|a| a.run_id == run_id)
                        .context("run has settled")?;
                    ensure!(run.phase != Phase::Settling, "run already settling");
                    run.phase = Phase::Canceling;
                    run.cancel_intent = true;
                    run.replacement = None;
                    run.retry_at = None;
                    Ok(json!({"run_id":run_id,"phase":"canceling"}))
                })
            }
            Action::Report { attempt, report } => {
                ensure!(!report.summary.trim().is_empty(), "empty report summary");
                ensure!(
                    matches!(
                        report.outcome,
                        claude_code_manager_core::automations::plan::Outcome::Quiet
                            | claude_code_manager_core::automations::plan::Outcome::Attention
                            | claude_code_manager_core::automations::plan::Outcome::Failed
                    ),
                    "invalid report outcome"
                );
                self.db.transition(attempt.automation_id.parse()?, |r| {
                    let run = current(r, &attempt)?;
                    run.reports.push(report);
                    Ok(json!({"run_id":run.run_id,"attempt":run.attempt,"reported":true}))
                })
            }
            Action::Doctor => anyhow::bail!("diagnostics requested"),
        }
    }
}
