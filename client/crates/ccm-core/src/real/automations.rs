//! This Mac's automations for the desktop beside it: their stores read again whenever a file moves or time changes what
//! they say, the sessions each one owns, and its actions, which the daemon that owns the scheduler runs.
mod log;
mod runs;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use ccm_domain::backend::automations::*;
use ccm_domain::backend::projects::ProjectsDoc;
use ccm_domain::{Event, SessionRow};
use claude_code_manager_core::automations::config::{Missed, Overlap, Snapshot};
use claude_code_manager_core::automations::store::Data;
use claude_code_manager_core::automations::view::{Automation, snapshot};
use claude_code_manager_core::registry::{Registry, RegistryStore};
use uuid::Uuid;

use crate::persist::ConfigDir;
use crate::util::lock;

use super::client::Shared;
use super::projects::convert;
use super::signature::Signature;
use runs::History;

/// How many runs a page holds.
const PAGE: usize = 100;
const NO_SCHEDULER: &str = "Run ccm daemon install to start the automation scheduler";

pub type AutomationReply = Box<dyn FnOnce(Result<AutomationOutcome, String>) + Send>;
/// Runs an action on the scheduler and says how it went.
pub type AutomationRunner = Box<dyn Fn(AutomationAction, AutomationReply) + Send + Sync>;

pub(super) struct Automations {
    store: RegistryStore,
    registry: PathBuf,
    runner: OnceLock<AutomationRunner>,
    seen: Mutex<Seen>,
}

/// The stores as last read.
#[derive(Default)]
struct Seen {
    signature: Option<(Signature, Signature)>,
    stored: Option<Arc<(Registry, Data)>>,
    histories: BTreeMap<Uuid, (Signature, Arc<History>)>,
    doc: Arc<AutomationsDoc>,
    links: Arc<Links>,
}

/// Which sessions are an automation's.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Links {
    /// The automations' workspaces by id, archived ones too.
    pub(super) members: Arc<BTreeSet<String>>,
    /// Those workspaces alone, to find a folder's.
    workspaces: ProjectsDoc,
    /// The sessions runs started, by every id each went by.
    sessions: BTreeMap<String, SessionAutomation>,
}

impl Links {
    pub(super) fn mark(&self, rows: &mut [SessionRow]) {
        let mut folders: BTreeMap<String, Option<String>> = BTreeMap::new();
        for row in rows {
            let linked = self.sessions.get(row.id.as_str()).cloned();
            row.automation = linked.or_else(|| {
                let cwd = row.cwd.as_ref().filter(|_| !self.members.is_empty())?;
                if !folders.contains_key(cwd) {
                    folders.insert(cwd.clone(), self.workspaces.owner(cwd).map(|w| w.id.clone()));
                }
                let id = folders.get(cwd)?.clone()?;
                Some(SessionAutomation { id, run: None })
            });
        }
    }
}

impl super::HostEngine {
    pub fn set_automation_runner(&self, runner: AutomationRunner) -> Result<(), String> {
        self.shared.automations.runner.set(runner).map_err(|_| "automation runner already set".into())
    }

    /// Call it whenever the scheduler did something, so the desktop hears of it before the next poll.
    pub fn automations_changed(&self) -> crate::Waker {
        let shared = Arc::downgrade(&self.shared);
        Arc::new(move || {
            let Some(shared) = shared.upgrade().filter(|s| !s.stopping()) else { return };
            let before = Arc::clone(&lock(&shared.automations.seen).links);
            if *shared.sync_automations() != *before {
                shared.refresh(false);
                shared.sync_projects();
            }
            shared.serve_logs();
        })
    }
}

impl Automations {
    pub(super) fn new(dir: &ConfigDir) -> Automations {
        Automations {
            store: RegistryStore::new(dir.path()),
            registry: dir.registry_json(),
            runner: OnceLock::new(),
            seen: Mutex::default(),
        }
    }

    /// Reads the stores again if they moved.
    fn stored(&self, seen: &mut Seen) -> Result<Arc<(Registry, Data)>, String> {
        let db = self.store.automations();
        // Taken before the read, so a write landing during it is read at the next look.
        let signature = (Signature::of(&db.path()), Signature::of(&self.registry));
        if let Some(stored) = seen.stored.as_ref().filter(|_| seen.signature == Some(signature)) {
            return Ok(Arc::clone(stored));
        }
        seen.stored = None;
        let data = db.load().map_err(|e| format!("{e:#}"))?;
        let registry = if data.automations.is_empty() { Registry::default() } else { self.store.load().map_err(|e| format!("{e:#}"))? };
        let stored = Arc::new((registry, data));
        (seen.signature, seen.stored) = (Some(signature), Some(Arc::clone(&stored)));
        Ok(stored)
    }

    fn history(&self, seen: &mut Seen, id: Uuid) -> Result<Arc<History>, String> {
        let history = self.store.automations().history(id);
        let signature = Signature::of(history.path());
        if let Some((_, known)) = seen.histories.get(&id).filter(|(was, _)| *was == signature) {
            return Ok(Arc::clone(known));
        }
        let read = Arc::new(History::new(&history.entries().map_err(|e| format!("{e:#}"))?));
        seen.histories.insert(id, (signature, Arc::clone(&read)));
        Ok(read)
    }

    /// `id`'s history for the list, and why it cannot be read: what was last read of it then stands.
    fn known(&self, seen: &mut Seen, id: Uuid) -> (Arc<History>, Option<String>) {
        match self.history(seen, id) {
            Ok(history) => (history, None),
            Err(error) => (seen.histories.get(&id).map(|(_, last)| Arc::clone(last)).unwrap_or_default(), Some(error)),
        }
    }

    fn read(&self, seen: &mut Seen, now: i64) -> Result<(AutomationsDoc, Links), String> {
        let stored = self.stored(seen)?;
        let (registry, data) = &*stored;
        seen.histories.retain(|id, _| data.automations.contains_key(id));
        let mut links = Links::default();
        let mut members = BTreeSet::new();
        let mut histories = BTreeMap::new();
        for (id, record) in &data.automations {
            let Some(w) = registry.workspaces.get(id) else { continue };
            members.insert(id.to_string());
            links.workspaces.workspaces.push(convert::workspace(*id, w, registry.spaces.get(&w.space).and_then(|s| s.kb)));
            let known = self.known(seen, *id);
            known.0.link(*id, record.active.as_ref(), &mut links.sessions);
            histories.insert(*id, known);
        }
        links.members = Arc::new(members);
        let mut automations = Vec::new();
        for a in snapshot(registry, data, now).map_err(|e| format!("{e:#}"))? {
            let (history, error) = histories.remove(&a.id).unwrap_or_default();
            automations.push(view(&a, &history, error)?);
        }
        Ok((AutomationsDoc { automations, error: None }, links))
    }

    fn page(&self, id: &str, wanted: &RunsWanted) -> Result<(Vec<RunView>, bool), String> {
        let id = Uuid::parse_str(id).map_err(|_| format!("invalid automation id {id}"))?;
        let mut seen = lock(&self.seen);
        let stored = self.stored(&mut seen)?;
        let record = stored.1.automations.get(&id).ok_or_else(|| format!("{id} is not an automation"))?;
        let history = self.history(&mut seen, id)?;
        drop(seen);
        let runs = history.with(record.active.as_ref());
        Ok(match wanted {
            RunsWanted::One { run } => (runs.into_iter().filter(|r| r.id == *run).collect(), false),
            RunsWanted::Page { before } => {
                let mut older = runs.into_iter().filter(|r| before.is_none_or(|n| r.number < n));
                (older.by_ref().take(PAGE).collect(), older.next().is_some())
            }
        })
    }

    /// Marks `run` as opened, which settles its own finding and no other's.
    fn open(&self, automation: &str, run: &str) -> Result<(), String> {
        let id = |s: &str| Uuid::parse_str(s).map_err(|_| format!("invalid id {s}"));
        let (automation, run) = (id(automation)?, id(run)?);
        let opened = self.store.automations().transition(automation, |record| {
            record.resolve_finding(run);
            Ok(())
        });
        opened.map_err(|e| format!("{e:#}"))
    }

    fn pause(&self, automation: &str) -> Result<(), String> {
        let id = Uuid::parse_str(automation).map_err(|_| format!("invalid id {automation}"))?;
        let paused = self.store.automations().transition(id, |record| {
            record.pause();
            Ok(())
        });
        paused.map_err(|e| format!("{e:#}"))
    }
}

fn applied(snapshot: &Snapshot) -> Result<AppliedView, String> {
    let (config, policy) = (&snapshot.config, &snapshot.config.policy);
    Ok(AppliedView {
        command: config.command.clone(),
        brief: config.brief().map_err(|e| format!("{e:#}"))?,
        schedule: config.sentences().map_err(|e| format!("{e:#}"))?,
        skips_missed: policy.missed == Missed::Skip,
        max_lateness_ms: policy.max_lateness_ms,
        cancels_previous: policy.overlap == Overlap::CancelPrevious,
        timeout_ms: policy.timeout_ms,
        retries: policy.retries,
        retry_delay_ms: policy.retry_delay_ms,
        stale_after_ms: policy.stale_after_ms,
    })
}

fn view(a: &Automation, history: &History, history_error: Option<String>) -> Result<AutomationView, String> {
    let record = &a.record;
    Ok(AutomationView {
        id: a.id.to_string(),
        enabled: record.enabled,
        applied: record.applied.as_ref().map(applied).transpose()?,
        ever_enabled: record.last_enabled_at.is_some(),
        unapplied_edits: a.unapplied_edits,
        next_ms: a.next_slot.as_ref().map(|slot| slot.at_ms),
        last_success_ms: record.last_success_at,
        stale: a.stale,
        clock_error: a.clock_error,
        active: record.active.as_ref().map(|run| history.active(run)),
        latest: history.latest(record.active.as_ref()),
        unresolved: record.unresolved.iter().map(|finding| history.finding(finding)).collect(),
        history_error,
    })
}

impl Shared {
    /// The automations now, sent to every window when that changed what they say; which sessions are theirs.
    pub(super) fn sync_automations(&self) -> Arc<Links> {
        let mut seen = lock(&self.automations.seen);
        let (doc, links) = match self.automations.read(&mut seen, self.now_ms()) {
            Ok((doc, links)) => (doc, Arc::new(links)),
            // Sessions stay where they were while the file cannot be read.
            Err(error) => (AutomationsDoc { error: Some(error), ..AutomationsDoc::default() }, Arc::clone(&seen.links)),
        };
        if *seen.doc != doc {
            seen.doc = Arc::new(doc);
            self.broadcast.push([Event::Automations((*seen.doc).clone())]);
        }
        if *seen.links != *links {
            seen.links = links;
        }
        Arc::clone(&seen.links)
    }

    pub(super) fn automations_command(self: &Arc<Self>, command: AutomationsCommand) {
        match command {
            AutomationsCommand::Load => {
                self.sync_automations();
                let doc = Arc::clone(&lock(&self.automations.seen).doc);
                self.push([Event::Automations((*doc).clone())]);
            }
            AutomationsCommand::Act { ask, action } => self.act(ask, action),
            AutomationsCommand::Runs { automation, wanted } => {
                let (page, error) = match self.automations.page(&automation, &wanted) {
                    Ok(page) => (page, None),
                    Err(error) => (Default::default(), Some(error)),
                };
                let (runs, more) = page;
                self.push([Event::AutomationRuns(RunsPage { automation, wanted, runs, more, error })]);
            }
            AutomationsCommand::Log { view, follow } => self.follow_log(view, follow),
        }
    }

    fn act(self: &Arc<Self>, ask: u64, action: AutomationAction) {
        let answer = move |shared: &Shared, outcome: Result<AutomationOutcome, String>| {
            shared.sync_automations();
            let outcome = outcome.unwrap_or_else(|error| AutomationOutcome::Failed { error });
            shared.push([Event::AutomationAction { ask, outcome }]);
        };
        match (action, self.automations.runner.get()) {
            // Neither needs the scheduler, which only reads them back.
            (AutomationAction::Open { automation, run }, _) => self.off_worker("ccm-automation", move |shared| {
                answer(shared, shared.automations.open(&automation, &run).map(|()| AutomationOutcome::Done));
            }),
            (AutomationAction::Pause { automation }, None) => self.off_worker("ccm-automation", move |shared| {
                answer(shared, shared.automations.pause(&automation).map(|()| AutomationOutcome::Done));
            }),
            (action, Some(run)) => {
                let (shared, work) = (Arc::clone(self), self.work());
                run(
                    action,
                    Box::new(move |outcome| {
                        let _work = work;
                        answer(&shared, outcome);
                    }),
                );
            }
            (_, None) => answer(self, Err(NO_SCHEDULER.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests;
