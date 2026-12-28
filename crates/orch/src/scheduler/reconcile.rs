//! Only the supervisor holding the attempt lock may publish a start marker or receipt.
use super::*;
use ccm_core::{
    run::{Marker, Receipt, RunRequest, RunResponse},
    transport::framing,
};
use chrono::DateTime;
use claude_code_manager_core::automations::{
    config::Wake,
    plan::{Decision, Outcome},
    view::STUCK_CANCEL,
};
use std::os::unix::net::UnixStream;

pub(super) struct Peer {
    stream: UnixStream,
    parked: bool,
}
impl Drop for Peer {
    fn drop(&mut self) {
        framing::write(&self.stream, &RunRequest::Detach).ok();
    }
}

impl Worker {
    pub(super) fn reconcile(&mut self) -> Result<u64> {
        let now = self.now();
        let mut wait = 60_000;
        let records = self.db.load()?.automations;
        for (id, r) in records {
            if !r.enabled && r.active.is_none() {
                continue;
            }
            match self.one(id, r, now) {
                Ok(ms) => wait = wait.min(ms),
                Err(e) => {
                    eprintln!("ccm: automation {id}: {e:#}");
                    wait = wait.min(1000);
                }
            }
        }
        Ok(wait)
    }

    fn one(&mut self, id: Uuid, mut record: Record, now: i64) -> Result<u64> {
        let mut delay = 60_000;
        if record.enabled && !record.clock_error(now) {
            let cfg = &record.applied.as_ref().context("missing config")?.config;
            let wall = DateTime::from_timestamp_millis(now).context("invalid wall time")?;
            let mark = DateTime::from_timestamp_millis(record.consumed.unwrap_or(now))
                .context("invalid consumed mark")?;
            if let Some(slot) = cfg.latest_slot(id, record.generation, mark, wall)? {
                let Some(_claim) = self.hosts.claim_workspace(id) else {
                    return Ok(250);
                };
                let run = Uuid::now_v7();
                let old = record.active.as_ref().map(|a| a.run_id);
                let result = self.db.claim(id, slot.clone(), run, now)?;
                if let Some(s) = result.superseded {
                    self.skipped(
                        id,
                        old.filter(|_| result.decision == Decision::Claimed)
                            .unwrap_or_else(Uuid::now_v7),
                        s,
                        Outcome::Missed,
                        now,
                    )?;
                }
                match result.decision {
                    Decision::Missed => self.skipped(id, run, slot, Outcome::Missed, now)?,
                    Decision::Skipped => self.skipped(id, run, slot, Outcome::Skipped, now)?,
                    _ => {}
                }
                record = self
                    .db
                    .load()?
                    .automations
                    .remove(&id)
                    .context("automation removed")?;
            } else if let Some(next) = cfg
                .next_slots(id, record.generation, wall.max(mark), 1)?
                .first()
            {
                delay = delay.min(next.at_ms.saturating_sub(now).max(1) as u64);
            }
        }
        let Some(active) = record.active else {
            return Ok(delay);
        };
        let ctx = context(id, &active);
        let files = Files::new(
            &self.cfg.config_dir,
            &self.cfg.runtime_dir,
            id,
            active.run_id,
            active.attempt,
        );
        if active.phase == Phase::Settling {
            return self.complete(id, &active, &files, now);
        }
        if active.phase == Phase::RetryWait {
            let remaining = self.db.transition(id, |r| {
                let a = r.active.as_mut().context("missing retry")?;
                if a.phase != Phase::RetryWait || a.retry_due(now) {
                    return Ok(1);
                }
                Ok(a.retry_at
                    .context("missing retry deadline")?
                    .saturating_sub(now)
                    .max(1) as u64)
            })?;
            return Ok(delay.min(remaining));
        }
        let marker = Files::read::<Marker>(&files.marker)?;
        let held = files.held()?;
        if let Some(m) = &marker {
            self.running(id, &active, m, now)?;
        }
        if active.phase == Phase::Canceling {
            self.peers.remove(&ctx);
            let elapsed = self
                .canceling
                .entry(ctx.clone())
                .or_insert_with(Instant::now)
                .elapsed();
            let hosts_gone = self.hosts_gone(&ctx, &active);
            if held {
                if elapsed < Duration::from_secs(5) {
                    files.command(&ctx, RunRequest::Cancel).ok();
                } else if let Some(m) = &marker {
                    m.supervisor.kill();
                    m.kill_group();
                } else if let Ok(Some(supervisor)) =
                    Files::read::<ccm_core::run::Identity>(&files.lock)
                {
                    supervisor.kill();
                }
            }
            if elapsed >= Duration::from_secs(5) && !active.extra.contains_key(STUCK_CANCEL) {
                self.db.transition(id, |r| {
                    if let Some(a) = &mut r.active {
                        a.extra.insert(STUCK_CANCEL.into(), true.into());
                    }
                    Ok(())
                })?;
            }
            if !hosts_gone || held {
                return Ok(delay.min(200));
            }
        }
        if held {
            self.launching.remove(&ctx);
            if marker.is_some() {
                self.park(id, &ctx, &files, active.phase)?;
            }
            return Ok(delay.min(250));
        }
        self.peers.remove(&ctx);
        if let Some(m) = &marker
            && m.group_alive()
        {
            if !m.supervisor.alive() || active.cancel_intent {
                m.kill_group();
            }
            return Ok(200);
        }
        if let Some(receipt) = Files::read::<Receipt>(&files.exit)? {
            ensure!(receipt.attempt == ctx, "wrong attempt receipt");
            self.settle(id, &active, Some(receipt), None, now)?;
        } else if active.phase == Phase::Canceling || marker.is_some() {
            self.settle(id, &active, None, Some("supervisor lost".into()), now)?;
        } else if active.phase == Phase::Pending {
            if active.pending_expired(now) {
                self.settle(id, &active, None, None, now)?;
            } else if active.config.config.policy.wake == Wake::Any || self.full() != Some(false) {
                if self
                    .launching
                    .get(&ctx)
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
                {
                    return Ok(250);
                }
                let launch = Launch {
                    config: self.cfg.config_dir.clone(),
                    runtime: self.cfg.runtime_dir.clone(),
                    attempt: ctx.clone(),
                    env: self.env.clone(),
                    controlled: self.sandbox.as_ref().is_some_and(|f| f.controlled),
                };
                match ccm_core::run::spawn(&self.exe, &launch) {
                    Ok(()) => {
                        self.launching.insert(ctx, Instant::now());
                        return Ok(100);
                    }
                    Err(e) => {
                        self.settle(id, &active, None, Some(format!("launch failed: {e}")), now)?
                    }
                }
            } else {
                return Ok(delay);
            }
        } else {
            self.db.transition(id, |r| {
                if let Some(a) = r
                    .active
                    .as_mut()
                    .filter(|a| matches!(a.phase, Phase::Running | Phase::Waiting))
                {
                    a.phase = Phase::Pending;
                }
                Ok(())
            })?;
        }
        Ok(1)
    }

    fn park(&mut self, id: Uuid, ctx: &Attempt, files: &Files, phase: Phase) -> Result<()> {
        let waiting = self.questions.contains_key(ctx);
        if !self.peers.contains_key(ctx) {
            let Ok((stream, RunResponse::Hello { parked, .. })) = files.attach(ctx) else {
                return Ok(());
            };
            self.peers.insert(ctx.clone(), Peer { stream, parked });
        }
        let Some(peer) = self.peers.get_mut(ctx) else {
            return Ok(());
        };
        if peer.parked != waiting {
            if !acknowledge(&peer.stream, waiting) {
                self.peers.remove(ctx);
                return Ok(());
            }
            peer.parked = waiting;
        }
        if waiting == (phase == Phase::Waiting) {
            return Ok(());
        }
        self.db.transition(id, |r| {
            if let Some(a) = r
                .active
                .as_mut()
                .filter(|a| matches!(a.phase, Phase::Running | Phase::Waiting))
            {
                a.waiting(waiting)?;
            }
            Ok(())
        })
    }

    pub(super) fn hosts_gone(&mut self, ctx: &Attempt, a: &Active) -> bool {
        use ccm_domain::{Command, SessionId, backend::ChatCommand};
        if self
            .starts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(ctx)
        {
            return false;
        }
        let groups = self.groups.entry(ctx.clone()).or_default();
        let mut gone = true;
        for link in a.sessions.iter().filter(|l| l.attempt == a.attempt) {
            let name = link.canonical_id.as_ref().unwrap_or(&link.session);
            let Ok(session) = SessionId::new(name) else {
                continue;
            };
            let session = self.hosts.current(&session);
            if self.hosts.generation(&session).is_some() {
                if let Some(pgid) = self.hosts.pgid(&session)
                    && !groups.iter().any(|g| g.pid == pgid)
                    && let Ok(group) = ccm_core::run::Identity::capture(pgid)
                {
                    groups.push(group);
                }
                self.hosts.handle(Command::Chat {
                    session,
                    window: crate::daemon::host::WINDOW.into(),
                    command: ChatCommand::Close { force: true },
                });
                gone = false;
            } else if crate::lock::sessions(&self.cfg).holder(name).is_some() {
                gone = false;
            }
        }
        gone && !groups.iter().any(|g| g.group_alive())
    }
}

fn acknowledge(stream: &UnixStream, waiting: bool) -> bool {
    framing::write(stream, &RunRequest::SetParked(waiting)).is_ok()
        && matches!(framing::read(stream),Ok(RunResponse::Parked(p)) if p==waiting)
}
