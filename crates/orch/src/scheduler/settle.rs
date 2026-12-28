//! Save the decision before appending history and clear it only after the append is durable.
use super::*;
use ccm_core::run::{Marker, Receipt};
use claude_code_manager_core::automations::{
    Extra,
    history::Entry,
    plan::{Outcome, Replacement, Slot},
};
use serde_json::json;
use std::{collections::HashSet, fs};

fn verdict(a: &Active, result: Result<&Receipt, String>) -> (Outcome, Option<String>) {
    if a.cancel_intent {
        return (Outcome::Canceled, None);
    }
    let exit = match result {
        Ok(exit) => exit,
        Err(error) => return (Outcome::Failed, Some(error)),
    };
    if exit.timed_out {
        return (Outcome::Failed, Some("timeout".into()));
    }
    if let Some(error) = &exit.error {
        return (Outcome::Failed, Some(error.clone()));
    }
    if let Some(sig) = exit.signal {
        return (Outcome::Failed, Some(format!("signal {sig}")));
    }
    if exit.code != Some(0) {
        return (
            Outcome::Failed,
            Some(format!("exit {}", exit.code.unwrap_or(-1))),
        );
    }
    for outcome in [Outcome::Failed, Outcome::Attention] {
        if a.reports.iter().any(|r| r.outcome == outcome) {
            return (outcome, None);
        }
    }
    (Outcome::Quiet, None)
}

fn save_settlement(
    db: &Store,
    id: Uuid,
    active: &Active,
    receipt: Option<Receipt>,
    error: Option<String>,
    now: i64,
) -> Result<bool> {
    db.transition(id, |r| {
        let a = r.active.as_mut().context("no active run")?;
        ensure!(
            a.run_id == active.run_id && a.attempt == active.attempt,
            "stale settlement"
        );
        let result = match (receipt.as_ref(), error) {
            (_, Some(error)) => Err(error),
            (Some(exit), None) => Ok(exit),
            // The supervisor can publish Running between the tick's snapshot and this lock.
            (None, None) => return r.expire_pending(now),
        };
        let (outcome, reason) = verdict(a, result);
        a.reason = reason;
        a.settled_at = Some(now);
        a.settle(outcome)?;
        Ok(true)
    })
}

fn entry(a: &Active, transition: &str, now: i64) -> Entry {
    Entry {
        number: 0,
        run_id: a.run_id,
        attempt: a.attempt,
        transition: transition.into(),
        at_ms: now,
        slot: a.slot.clone(),
        outcome: a.outcome,
        sessions: a
            .sessions
            .iter()
            .filter(|l| l.attempt == a.attempt)
            .cloned()
            .collect(),
        extra: Extra::new(),
    }
}

impl Worker {
    pub(super) fn skipped(
        &self,
        id: Uuid,
        run_id: Uuid,
        slot: Slot,
        outcome: Outcome,
        now: i64,
    ) -> Result<()> {
        self.db.history(id).append(&Entry {
            number: 0,
            run_id,
            attempt: 1,
            transition: "settled".into(),
            at_ms: now,
            slot: Some(slot),
            outcome: Some(outcome),
            sessions: vec![],
            extra: Extra::new(),
        })?;
        self.retain(id)
    }
    pub(super) fn running(&self, id: Uuid, a: &Active, m: &Marker, now: i64) -> Result<()> {
        if a.extra.contains_key("started_at") {
            return Ok(());
        }
        self.db.transition(id, |r| {
            let current = r
                .active
                .as_mut()
                .filter(|run| run.run_id == a.run_id && run.attempt == a.attempt)
                .context("stale start")?;
            let mut row = entry(current, "started", now);
            row.extra.insert("supervisor".into(), json!(m.supervisor));
            self.db.history(id).append(&row)?;
            current.extra.insert("started_at".into(), now.into());
            Ok(())
        })
    }
    pub(super) fn settle(
        &self,
        id: Uuid,
        active: &Active,
        receipt: Option<Receipt>,
        error: Option<String>,
        now: i64,
    ) -> Result<()> {
        if !save_settlement(&self.db, id, active, receipt, error, now)? {
            return Ok(());
        }
        #[cfg(debug_assertions)]
        self.checkpoint("settling");
        Ok(())
    }
    pub(super) fn complete(
        &mut self,
        id: Uuid,
        a: &Active,
        files: &Files,
        now: i64,
    ) -> Result<u64> {
        let at = a.settled_at.unwrap_or(now);
        let outcome = a.outcome.context("no outcome")?;
        let retry = outcome == Outcome::Failed && a.attempt <= a.config.config.policy.retries;
        if (retry || a.cancel_intent || a.reason.as_deref() == Some("timeout"))
            && !self.hosts_gone(&context(id, a), a)
        {
            return Ok(200);
        }
        // A cancellation during backoff follows the failed attempt's durable settlement.
        let transition = if outcome == Outcome::Canceled {
            "canceled"
        } else {
            "settled"
        };
        self.db.transition(id, |r| {
            // Rekeys take the same lock. A tick's snapshot may still carry the provisional ID.
            let current = r
                .active
                .as_ref()
                .filter(|run| {
                    run.run_id == a.run_id
                        && run.attempt == a.attempt
                        && run.phase == Phase::Settling
                })
                .context("stale settlement")?
                .clone();
            let mut row = entry(&current, transition, at);
            row.extra.insert("reports".into(), json!(current.reports));
            row.extra.insert("reason".into(), json!(current.reason));
            row.extra
                .insert("manual_slot".into(), json!(current.manual_slot));
            self.db.history(id).append(&row)?;
            #[cfg(debug_assertions)]
            self.checkpoint("history");
            if !retry {
                r.record_outcome(&current, at);
            }
            match r.finish(at)? {
                Some(Replacement::Manual { run_id, slot, .. }) => {
                    r.manual_with_slot(run_id, slot)?
                }
                Some(Replacement::Scheduled(slot))
                    if r.enabled && r.generation == slot.generation =>
                {
                    r.manual(Uuid::now_v7())?;
                    if let Some(next) = &mut r.active {
                        next.slot = Some(slot);
                    }
                }
                _ => {}
            }
            if let Some(active) = &mut r.active {
                active.extra.remove("started_at");
            }
            Ok(())
        })?;
        #[cfg(debug_assertions)]
        self.checkpoint("cleared");
        let ctx = context(id, a);
        self.launching.remove(&ctx);
        self.canceling.remove(&ctx);
        self.groups.remove(&ctx);
        files.cleanup();
        self.retain(id)?;
        Ok(1)
    }

    pub(super) fn recover_cleanup(&self) -> Result<()> {
        for (id, record) in self.db.load()?.automations {
            let path = self
                .cfg
                .config_dir
                .join("automations")
                .join(id.to_string())
                .join("attempts");
            if !path.try_exists()? {
                continue;
            }
            for file in fs::read_dir(path)? {
                let path = file?.path();
                if !path.extension().is_some_and(|s| s == "lock") {
                    continue;
                }
                let Some((run, n)) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.split_once("-try"))
                else {
                    continue;
                };
                let (Ok(run), Ok(n)) = (run.parse::<Uuid>(), n.parse::<u32>()) else {
                    continue;
                };
                if record
                    .active
                    .as_ref()
                    .is_some_and(|a| a.run_id == run && a.attempt == n)
                {
                    continue;
                }
                let files = Files::new(&self.cfg.config_dir, &self.cfg.runtime_dir, id, run, n);
                if !files.held()? {
                    for p in [files.marker, files.exit, files.lock] {
                        fs::remove_file(p).ok();
                    }
                }
            }
        }
        Ok(())
    }

    fn retain(&self, id: Uuid) -> Result<()> {
        let history = self.db.history(id);
        let rows = history.entries()?;
        let mut recent = HashSet::new();
        let dir = self
            .cfg
            .config_dir
            .join("automations")
            .join(id.to_string())
            .join("logs");
        let mut attempts = HashSet::new();
        let mut bytes = 0;
        for row in rows
            .iter()
            .rev()
            .filter(|r| r.outcome.is_some() && attempts.insert((r.run_id, r.attempt)))
        {
            let path = dir.join(format!("{}-try{}.log", row.run_id, row.attempt));
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            recent.insert(row.run_id);
            bytes += metadata.len();
            if recent.len() > 200 || bytes > 256 * 1024 * 1024 {
                fs::remove_file(path)?;
            }
        }
        if rows.len() >= 2000 {
            let data = self.db.load()?;
            let keep = data
                .automations
                .get(&id)
                .context("automation removed")?
                .unresolved
                .iter()
                .map(|f| f.run_id)
                .collect();
            let roots = crate::daemon::disk::roots(&self.cfg);
            history.compact(&keep, |s| crate::daemon::disk::find(&roots, s).is_ok())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_code_manager_core::{
        automations::config::Snapshot,
        registry::{RegistryStore, testkit},
    };

    #[test]
    fn expiry_observed_before_start_cannot_settle_a_running_attempt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let reg = RegistryStore::new(dir.path().join("config"));
        testkit::space(&reg, "dev", &dir.path().join("space"))?;
        let (id, _) = reg.init_automation("dev", "race", None)?;
        let db = reg.automations();
        let cfg = Snapshot::parse(
            "command=['date']\n[[schedule]]\ncron='* * * * *'\n[policy]\nmissed='skip'",
            chrono::DateTime::UNIX_EPOCH,
        )?;
        let generation = db.apply(id, cfg, 0)?.generation;
        db.enable(id, 0)?;
        let slot = Slot::new(id, generation, 60_000, None);
        db.claim(id, slot, Uuid::now_v7(), 60_000)?;
        let pending = db.load()?.automations[&id]
            .active
            .clone()
            .context("missing pending attempt")?;
        let now = 180_001;
        assert!(
            pending
                .slot
                .as_ref()
                .is_some_and(|s| s.expired(&pending.config.config.policy, now))
        );
        db.admitted(id, |r| {
            r.active.as_mut().context("missing attempt")?.start()
        })?;
        let running = db.load()?;
        assert!(!save_settlement(&db, id, &pending, None, None, now)?);
        assert_eq!(
            db.load()?,
            running,
            "expiry must recheck Pending under the automation lock"
        );
        Ok(())
    }
}
