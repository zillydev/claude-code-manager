//! An automation's history as runs: its appended transitions folded by run and attempt, the active run over them.
use std::collections::BTreeMap;

use ccm_domain::SessionId;
use ccm_domain::backend::automations::*;
use claude_code_manager_core::automations::history::{Entry, number_of};
use claude_code_manager_core::automations::plan::{Active, Finding, Outcome, Phase, Report, SessionLink};
use claude_code_manager_core::automations::view::STUCK_CANCEL;
use uuid::Uuid;

/// Every run a history holds.
#[derive(Default)]
pub(super) struct History {
    /// Newest first.
    runs: Vec<RunView>,
    /// Every id a run's session went by.
    linked: Vec<(String, SessionRun)>,
    next: u64,
}

fn status(outcome: Outcome) -> RunStatus {
    match outcome {
        Outcome::Quiet => RunStatus::Quiet,
        Outcome::Attention => RunStatus::Attention,
        Outcome::Failed => RunStatus::Failed,
        Outcome::Canceled => RunStatus::Canceled,
        Outcome::Missed => RunStatus::Missed,
        Outcome::Skipped => RunStatus::Skipped,
    }
}

/// The report an attempt goes by: the last that says how it ended, else the last of any.
fn summary(reports: &[Report], outcome: Option<Outcome>) -> Option<String> {
    let ended = reports.iter().rev().find(|r| Some(r.outcome) == outcome);
    ended.or_else(|| reports.last()).map(|r| r.summary.clone())
}

fn sessions<'a>(links: impl Iterator<Item = &'a SessionLink>) -> Vec<SessionId> {
    links.filter_map(|l| SessionId::new(l.canonical_id.as_ref().unwrap_or(&l.session).clone()).ok()).collect()
}

fn ids(link: &SessionLink) -> impl Iterator<Item = &String> {
    std::iter::once(&link.session).chain(&link.canonical_id)
}

/// When a v7 id was minted, epoch milliseconds.
fn minted(id: Uuid) -> Option<i64> {
    let (secs, nanos) = id.get_timestamp()?.to_unix();
    i64::try_from(secs * 1000 + u64::from(nanos) / 1_000_000).ok()
}

fn attempt(run: &mut RunView, number: u32) -> &mut AttemptView {
    let at = run.attempts.iter().position(|a| a.number == number).unwrap_or_else(|| {
        run.attempts.push(AttemptView { number, status: RunStatus::Running, ..AttemptView::default() });
        run.attempts.len() - 1
    });
    &mut run.attempts[at]
}

impl History {
    pub(super) fn new(entries: &[Entry]) -> History {
        let mut runs: BTreeMap<u64, RunView> = BTreeMap::new();
        let mut linked = Vec::new();
        for e in entries {
            let run = runs.entry(e.number).or_insert_with(|| RunView { id: e.run_id.to_string(), number: e.number, ..RunView::default() });
            run.at_ms = e.at_ms;
            if let Some(slot) = &e.slot {
                (run.slot_ms, run.slot) = (Some(slot.at_ms), slot.name.clone());
            }
            let extra = |key: &str| e.extra.get(key).cloned().unwrap_or_default();
            if run.slot.is_none() {
                run.slot = extra("manual_slot").as_str().map(str::to_owned);
            }
            run.status = e.outcome.map_or(RunStatus::Running, status);
            if matches!(run.status, RunStatus::Missed | RunStatus::Skipped) {
                continue;
            }
            for link in &e.sessions {
                let to = SessionRun { id: run.id.clone(), number: e.number, attempt: e.attempt };
                linked.extend(ids(link).map(|id| (id.clone(), to.clone())));
            }
            let status = run.status;
            let attempt = attempt(run, e.attempt);
            let Some(outcome) = e.outcome else {
                attempt.started_ms = Some(e.at_ms);
                continue;
            };
            let reports: Vec<Report> = serde_json::from_value(extra("reports")).unwrap_or_default();
            attempt.status = status;
            attempt.ended_ms = Some(e.at_ms);
            attempt.summary = summary(&reports, Some(outcome)).or_else(|| attempt.summary.take());
            attempt.reason = extra("reason").as_str().map(str::to_owned).or_else(|| attempt.reason.take());
            attempt.sessions = sessions(e.sessions.iter());
        }
        let next = runs.keys().next_back().map_or(1, |n| n + 1);
        History { runs: runs.into_values().rev().collect(), linked, next: next.max(number_of(entries, Uuid::nil())) }
    }

    fn run(&self, id: Uuid) -> Option<&RunView> {
        let id = id.to_string();
        self.runs.iter().find(|r| r.id == id)
    }

    /// The active run as its record stands, over the attempts already in the history.
    pub(super) fn active(&self, active: &Active) -> RunView {
        let known = self.run(active.run_id).cloned();
        let mut run = known.unwrap_or_else(|| RunView { id: active.run_id.to_string(), number: self.next, ..RunView::default() });
        run.status = match active.phase {
            Phase::Pending => RunStatus::Pending,
            Phase::Running => RunStatus::Running,
            Phase::Waiting => RunStatus::Waiting,
            Phase::Settling => RunStatus::Settling,
            Phase::RetryWait => RunStatus::Retrying,
            Phase::Canceling => RunStatus::Canceling,
        };
        if let Some(slot) = &active.slot {
            (run.slot_ms, run.slot) = (Some(slot.at_ms), slot.name.clone());
        }
        run.slot = run.slot.or_else(|| active.manual_slot.clone());
        run.retry_ms = active.retry_at;
        run.stuck_cancel = active.extra.contains_key(STUCK_CANCEL);
        let begun = active.extra.get("started_at").and_then(|at| at.as_i64());
        run.at_ms = begun.max(minted(active.run_id)).max(Some(run.at_ms)).unwrap_or_default();
        // A failed attempt waiting to be tried again is over, as the history has it.
        if active.phase != Phase::RetryWait {
            let status = run.status;
            let now = attempt(&mut run, active.attempt);
            now.status = status;
            now.started_ms = now.started_ms.or(begun);
            now.summary = summary(&active.reports, active.outcome);
            now.reason.clone_from(&active.reason);
            now.sessions = sessions(active.sessions.iter().filter(|l| l.attempt == active.attempt));
        }
        run
    }

    /// Every run, newest first, the active one as its record stands.
    pub(super) fn with(&self, active: Option<&Active>) -> Vec<RunView> {
        let active = active.map(|a| self.active(a));
        let older = self.runs.iter().filter(|r| active.as_ref().is_none_or(|a| a.id != r.id)).cloned();
        let mut runs: Vec<RunView> = active.clone().into_iter().chain(older).collect();
        runs.sort_by_key(|r| std::cmp::Reverse(r.number));
        runs
    }

    /// The newest run that is over.
    pub(super) fn latest(&self, active: Option<&Active>) -> Option<RunView> {
        let active = active.map(|a| a.run_id.to_string());
        self.runs.iter().find(|r| Some(&r.id) != active.as_ref() && r.status.settled()).cloned()
    }

    /// The run `finding` is about, by the finding alone once the history let it go.
    pub(super) fn finding(&self, finding: &Finding) -> RunView {
        self.run(finding.run_id).cloned().unwrap_or_else(|| {
            let status = status(finding.report.outcome);
            let summary = Some(finding.report.summary.clone());
            let ended = AttemptView { number: 1, status, summary, ended_ms: Some(finding.at_ms), ..AttemptView::default() };
            RunView { id: finding.run_id.to_string(), status, at_ms: finding.at_ms, attempts: vec![ended], ..RunView::default() }
        })
    }

    /// Adds which run of `automation` each session belongs to.
    pub(super) fn link(&self, automation: Uuid, active: Option<&Active>, to: &mut BTreeMap<String, SessionAutomation>) {
        let of = |run: &SessionRun| SessionAutomation { id: automation.to_string(), run: Some(run.clone()) };
        to.extend(self.linked.iter().map(|(id, run)| (id.clone(), of(run))));
        let Some(active) = active else { return };
        let number = self.run(active.run_id).map_or(self.next, |r| r.number);
        for link in &active.sessions {
            let run = SessionRun { id: active.run_id.to_string(), number, attempt: link.attempt };
            to.extend(ids(link).map(|id| (id.clone(), of(&run))));
        }
    }
}
