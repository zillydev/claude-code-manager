//! The Automations tab (⌘5) in this window: its own name box and work filter, the page it shows in the main pane (an
//! automation's overview or one run), the output that page follows, and the actions asked for and not yet answered.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use ccm_domain::SessionId;
use ccm_domain::backend::automations::{AutomationAction, AutomationOutcome, AutomationView, AutomationsCommand, RunView, RunsWanted};
use ccm_domain::backend::projects::WorkspaceRecord;
use rune::{TextEdit, Tx};

use super::chat::lazy::LazyTarget;
use super::projects::ProjectEdit;
use super::{Menu, State, Surface, Tab};
use crate::list::ProjectPick;
use crate::list::automations::{Asks, Clock, Group, Line, RunFilter, lines, order};
use crate::list::projects::Folder;
use crate::list::registry::{Project, capitalized};
use crate::list::time::MINUTE_MS;
use crate::tokens::glyphs::Status;

mod chats;
mod log;
pub use log::{LogLine, RunLog};

/// What the main pane shows of an automation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Overview {
        automation: String,
    },
    /// A run, at its latest attempt while `attempt` names none.
    Run {
        automation: String,
        run: String,
        attempt: Option<u32>,
    },
}

impl Page {
    pub fn automation(&self) -> &str {
        match self {
            Page::Overview { automation } | Page::Run { automation, .. } => automation,
        }
    }
}

/// An action out to the scheduler.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    automation: String,
    /// What did not happen, should it fail; none for a run opened, whose finding only stays.
    does: Option<&'static str>,
    /// The run whose page asked to run again, which the new one replaces.
    from: Option<String>,
}

/// What of an automation a page's loaded runs were read under: any change can have added one.
type Mark = (String, Option<(String, usize)>, Option<(String, i64)>, bool);

#[derive(Default)]
pub struct Automations {
    pub text: TextEdit,
    pub project: Option<ProjectPick>,
    page: Option<Page>,
    /// The session a page opened, for the way back while its row does not say which run it is of.
    from: Option<(SessionId, Page)>,
    /// The page a new session was asked for from.
    asking: Option<Page>,
    pub filter: RunFilter,
    /// The folds opened, by the number of each one's newest run.
    opened: BTreeSet<u64>,
    asked: BTreeMap<u64, Asked>,
    /// The run whose page asked to run again and the one started for it, until the scheduler has that one.
    next: Option<(String, String)>,
    read: Option<Mark>,
    /// The runs asked for by id and not failed since.
    found: BTreeSet<String>,
    /// The findings this window already said it opened.
    seen: BTreeSet<String>,
    log: Option<RunLog>,
    /// The overview shows the older conversations it folds.
    older_chats: bool,
    /// How tall the tab's list and its rows last laid out.
    list_h: f32,
    rows_h: f32,
    /// The minute the page's times were last drawn at.
    minute: i64,
}

/// What an automation goes by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutomationName {
    /// The repo it is linked to, else its space.
    pub place: String,
    pub name: String,
    pub untitled: bool,
}

/// What an automation nobody named yet goes by.
pub const UNTITLED: &str = "New automation";

impl State {
    pub fn automations(&self) -> &[AutomationView] {
        &self.data.automations.automations
    }

    fn automation_workspace(&self, id: &str) -> Option<&WorkspaceRecord> {
        self.data.projects.workspace(id)
    }

    pub fn automation_name(&self, id: &str) -> AutomationName {
        let doc = &self.data.projects;
        let Some(w) = doc.workspace(id) else { return AutomationName { name: UNTITLED.to_owned(), untitled: true, ..Default::default() } };
        let place = doc.repo_of(w).map_or_else(|| capitalized(&w.space), |r| r.name.clone());
        let untitled = w.name.is_empty();
        AutomationName { place, name: if untitled { UNTITLED.to_owned() } else { w.name.clone() }, untitled }
    }

    /// The wall clock, for whatever draws an automation's times.
    pub fn with_clock<R>(&self, read: impl FnOnce(Clock<'_>) -> R) -> R {
        let zone = |at_ms: i64| self.shared.backend().utc_offset_min(at_ms);
        read(Clock { now_ms: self.shared.now_ms(), zone: &zone })
    }

    /// The automations' sessions that ask something, whether or not the run that started them still goes.
    pub fn automation_asks(&self) -> Asks<'_> {
        let mut asks = Asks::new();
        if self.automations().is_empty() {
            return asks;
        }
        let owned = self.data.rows.iter().filter_map(|r| Some((r.automation.as_ref()?, r)));
        for (of, row) in owned.filter(|(_, row)| self.own_status(row) == Status::Waiting) {
            asks.entry(of.id.as_str()).or_default().push(row);
        }
        asks
    }

    /// The automations the tab's name box and work filter admit, by group, in `order`.
    pub fn listed_automations(&self, asks: &Asks<'_>) -> Vec<(Group, Vec<&AutomationView>)> {
        let words = self.automations.text.text.trim().to_lowercase();
        let doc = &self.data.projects;
        let admitted = |a: &&AutomationView| {
            let Some(w) = doc.workspace(&a.id) else { return false };
            let named = self.automation_name(&a.id);
            let holds = |text: &str| text.to_lowercase().contains(&words);
            let here = match &self.automations.project {
                Some(ProjectPick::Space(space)) => w.space == *space,
                Some(ProjectPick::Project(id)) => w.id == *id || doc.repo_of(w).is_some_and(|r| r.id == *id),
                Some(_) => false,
                None => true,
            };
            here && (words.is_empty() || holds(&named.name) || holds(&named.place) || w.aliases.iter().any(|alias| holds(alias)))
        };
        let mut shown: Vec<&AutomationView> = self.automations().iter().filter(admitted).collect();
        shown.sort_by_key(|a| (order(a, asks), &a.id));
        let of = |group: Group| (group, shown.iter().copied().filter(|a| Group::of(a, asks) == group).collect::<Vec<_>>());
        Group::ALL.into_iter().map(of).filter(|(_, rows)| !rows.is_empty()).collect()
    }

    /// Whether the tab's rows run past its list, which then keeps a gutter for its scroll bar. A row is as tall in either
    /// width, so the gutter never decides whether it is needed.
    pub fn automations_overflow(&self) -> bool {
        self.automations.rows_h > self.automations.list_h + 0.5
    }

    pub fn automation_list_laid(&mut self, h: f32, tx: &mut Tx) {
        let was = self.automations_overflow();
        self.automations.list_h = h;
        if self.automations_overflow() == was {
            tx.live_only();
        }
    }

    pub fn automation_rows_laid(&mut self, h: f32, tx: &mut Tx) {
        let was = self.automations_overflow();
        self.automations.rows_h = h;
        if self.automations_overflow() == was {
            tx.live_only();
        }
    }

    /// How many automations need the user, which the tab is badged with.
    pub fn automations_waiting(&self) -> usize {
        let asks = self.automation_asks();
        self.automations().iter().filter(|a| Group::of(a, &asks) == Group::NeedsYou).count()
    }

    /// The page the main pane shows.
    pub fn automation_page(&self) -> Option<&Page> {
        self.automations.page.as_ref()
    }

    /// The page the open session is under: where it was opened from, else what its row says it belongs to.
    pub fn automation_crumb(&self) -> Option<Page> {
        let id = self.active.as_ref()?;
        if let Some((_, page)) = self.automations.from.as_ref().filter(|(session, _)| session == id) {
            return Some(page.clone());
        }
        let of = self.data.row(id)?.automation.as_ref()?;
        self.data.automations.get(&of.id)?;
        let automation = of.id.clone();
        Some(match &of.run {
            Some(run) => Page::Run { automation, run: run.id.clone(), attempt: Some(run.attempt) },
            None => Page::Overview { automation },
        })
    }

    /// What the sidebar marks as open: the page's automation, or the open session's.
    pub fn automation_shown(&self) -> Option<Page> {
        self.automations.page.clone().or_else(|| self.automation_crumb())
    }

    /// The number of the run `page` shows, once known.
    pub fn run_number(&self, page: &Page) -> Option<u64> {
        let Page::Run { automation, run, .. } = page else { return None };
        let marked = || Some(self.active()?.automation.as_ref()?.run.as_ref().filter(|r| r.id == *run)?.number);
        self.data.run(automation, run).map(|r| r.number).or_else(marked)
    }

    /// Shows `page` in place of whatever the main pane does.
    pub fn show_page(&mut self, page: Page) {
        self.close_menu();
        if self.active.is_some() {
            self.show(None);
        } else if self.chat.lazy.is_some() {
            self.chat_shown(None);
        }
        self.pending_new = None;
        if self.automations.page.as_ref().map(Page::automation) != Some(page.automation()) {
            self.automations.opened.clear();
            self.automations.older_chats = false;
            self.automations.filter = RunFilter::All;
        }
        if let Page::Run { run, .. } = &page {
            // Opened again, it is said again, should the first word not have got through.
            self.automations.seen.remove(run);
        }
        self.automations.page = Some(page);
        self.automations.from = None;
        self.acknowledge();
        self.read_run_again();
    }

    pub fn open_automation(&mut self, automation: &str) {
        self.show_page(Page::Overview { automation: automation.to_owned() });
    }

    pub fn open_run(&mut self, automation: &str, run: &str) {
        self.show_page(Page::Run { automation: automation.to_owned(), run: run.to_owned(), attempt: None });
    }

    /// The run page's `‹` and `›`: the attempt `number` of the run it shows.
    pub fn show_attempt(&mut self, number: u32) {
        if let Some(Page::Run { attempt, .. }) = &mut self.automations.page {
            *attempt = Some(number);
            self.follow_page();
        }
    }

    /// The page gives way to a session or a start screen.
    pub(super) fn leave_page(&mut self) {
        self.overlays.close_surface(&Surface::AutomationDetails);
        if self.automations.page.take().is_some() {
            self.end_log();
        }
    }

    /// Opens a session from the page, which stays its way back.
    pub fn open_from_page(&mut self, session: &SessionId) {
        let page = self.automations.page.clone();
        self.select(session);
        self.automations.from = page.map(|page| (session.clone(), page));
    }

    /// Opens a session that asks, whose way back is `page`. That page was not seen, so nothing of it is acknowledged.
    pub fn answer(&mut self, page: Page, session: &SessionId) {
        self.select(session);
        self.automations.from = Some((session.clone(), page));
    }

    /// The run and the attempt the page shows; no attempt for a slot that never ran.
    pub fn shown_run(&self) -> Option<(&RunView, Option<u32>)> {
        let Some(Page::Run { automation, run, attempt }) = &self.automations.page else { return None };
        let run = self.data.run(automation, run)?;
        let latest = || run.last_attempt().map(|a| a.number);
        Some((run, attempt.filter(|n| run.attempt(*n).is_some()).or_else(latest)))
    }

    /// Why the page's run cannot be shown: it could not be read, or none of the automations can.
    pub fn run_failure(&self) -> Option<&str> {
        let Some(Page::Run { automation, run, .. }) = &self.automations.page else { return None };
        self.data.run_failure(automation, run).or(self.data.automations.error.as_deref())
    }

    /// Reads what the page shows, a run that failed to read once more.
    pub fn read_run_again(&mut self) {
        if let Some(Page::Run { automation, run, .. }) = self.automations.page.clone()
            && self.run_failure().is_some()
        {
            self.automations.found.remove(&run);
            self.shared.forget_run_failure(&automation, &run);
            if let Some(data) = self.shared.data_since(self.seen) {
                self.data = data;
            }
            if self.data.automations.error.is_some() {
                self.ask_automations(AutomationsCommand::Load);
            }
        }
        self.follow_page();
    }

    /// The overview's lines over `Data::listed_runs`, as the filter and the folds leave them.
    pub fn run_lines<'a>(&self, runs: &[&'a RunView]) -> (Vec<&'a RunView>, Vec<Line>) {
        let filter = self.automations.filter;
        let shown: Vec<&RunView> = runs.iter().copied().filter(|r| filter.admits(r)).collect();
        let lines = lines(&shown, filter != RunFilter::Quiet, &self.automations.opened);
        (shown, lines)
    }

    pub fn fold_runs(&mut self, newest: u64) {
        if !self.automations.opened.remove(&newest) {
            self.automations.opened.insert(newest);
        }
    }

    /// Asks for the runs before the ones listed.
    pub fn older_runs(&mut self) {
        let Some(automation) = self.automations.page.as_ref().map(|p| p.automation().to_owned()) else { return };
        let before = self.data.runs_of(&automation).and_then(|r| r.oldest());
        self.ask_automations(AutomationsCommand::Runs { automation, wanted: RunsWanted::Page { before } });
    }

    pub fn automation_details_open(&self) -> bool {
        self.overlays.is_open(&Surface::AutomationDetails)
    }

    pub fn toggle_automation_details(&mut self) {
        let open = self.automation_details_open();
        self.close_menu();
        if !open {
            self.overlays.open(Surface::AutomationDetails);
        }
    }

    fn ask_automations(&self, command: AutomationsCommand) {
        if self.data.works_automations() {
            self.shared.send(ccm_core::Command::Automations(command));
        }
    }

    fn act(&mut self, action: AutomationAction, asked: Asked) {
        self.settle_report(&asked.automation);
        if !self.data.works_automations() {
            let error = "The ccm daemon is older than this app. Restart it to work automations.".to_owned();
            return self.automation_answered(asked, &AutomationOutcome::Failed { error });
        }
        let ask = self.shared.next_number();
        self.automations.asked.insert(ask, asked);
        self.ask_automations(AutomationsCommand::Act { ask, action });
    }

    /// An action on `automation` is on its way.
    pub fn automation_busy(&self, automation: &str) -> bool {
        self.automations.asked.values().any(|a| a.automation == automation && a.does.is_some())
    }

    pub fn run_now(&mut self, automation: &str) {
        let action = AutomationAction::Run { automation: automation.to_owned(), slot: None };
        self.act(action, Asked { automation: automation.to_owned(), does: Some("did not start"), from: None });
    }

    /// Re-run: the shown run's slot once more, whose page then takes this one's place.
    pub fn run_again(&mut self) {
        let Some(automation) = self.automations.page.as_ref().map(|p| p.automation().to_owned()) else { return };
        let Some((run, slot)) = self.shown_run().map(|(run, _)| (run.id.clone(), run.slot.clone())) else { return };
        let action = AutomationAction::Run { automation: automation.clone(), slot };
        self.act(action, Asked { automation, does: Some("did not start"), from: Some(run) });
    }

    pub fn cancel_run(&mut self, automation: &str, run: &str) {
        let action = AutomationAction::Cancel { run: run.to_owned() };
        self.act(action, Asked { automation: automation.to_owned(), does: Some("was not canceled"), from: None });
    }

    /// Pause and Resume, and Enable for one never enabled.
    pub fn enable_automation(&mut self, automation: &str, enabled: bool) {
        let id = automation.to_owned();
        let (action, does) = if enabled {
            (AutomationAction::Enable { automation: id.clone() }, Some("was not enabled"))
        } else {
            (AutomationAction::Pause { automation: id.clone() }, Some("was not paused"))
        };
        self.act(action, Asked { automation: id, does, from: None });
    }

    /// The shown run is open: a failure or a finding of its own no longer needs the user. No other one's is touched.
    fn acknowledge(&mut self) {
        let Some(Page::Run { automation, run, .. }) = self.automations.page.clone() else { return };
        let waits = self.data.automations.get(&automation).is_some_and(|a| a.unresolved.iter().any(|r| r.id == run));
        if waits && self.automations.seen.insert(run.clone()) {
            let action = AutomationAction::Open { automation: automation.clone(), run };
            self.act(action, Asked { automation, does: None, from: None });
        }
    }

    /// The runs and the output the page needs and does not have.
    fn follow_page(&mut self) {
        let Some(page) = self.automations.page.clone() else { return self.end_log() };
        let id = page.automation().to_owned();
        let Some(a) = self.data.automations.get(&id) else { return self.end_log() };
        let mark = (
            id.clone(),
            a.active.as_ref().map(|r| (r.id.clone(), r.attempts.len())),
            a.latest.as_ref().map(|r| (r.id.clone(), r.at_ms)),
            a.history_error.is_some(),
        );
        if self.automations.read.as_ref() != Some(&mark) {
            self.automations.read = Some(mark);
            self.ask_automations(AutomationsCommand::Runs { automation: id.clone(), wanted: RunsWanted::Page { before: None } });
        }
        if let Page::Run { run, .. } = &page {
            if self.data.run_failure(&id, run).is_some() {
                // Only a retry asks again, or a broken history would be read on every frame.
                self.automations.found.remove(run);
            } else if self.data.run(&id, run).is_none() && self.automations.found.insert(run.clone()) {
                self.ask_automations(AutomationsCommand::Runs { automation: id, wanted: RunsWanted::One { run: run.clone() } });
            }
        }
        self.follow_output();
    }

    /// Takes what the catalog heard of automations: answers to this window's actions, then what its page shows.
    pub(super) fn follow_automations(&mut self) {
        let answers = std::sync::Arc::clone(&self.data.automation_answers);
        let answered: Vec<u64> = self.automations.asked.keys().filter(|ask| answers.contains_key(ask)).copied().collect();
        for ask in answered {
            let (Some(asked), Some(outcome)) = (self.automations.asked.remove(&ask), answers.get(&ask)) else { continue };
            self.automation_answered(asked, outcome);
        }
        if let Some(page) = &self.automations.page
            && self.data.versions.automations > 0
            && self.data.automations.error.is_none()
            && self.data.automations.get(page.automation()).is_none()
        {
            return self.leave_page();
        }
        self.follow_next();
        // What settles while the user looks at it is open already.
        if self.window_focused {
            self.acknowledge();
        }
        self.follow_page();
    }

    fn automation_answered(&mut self, asked: Asked, outcome: &AutomationOutcome) {
        match outcome {
            AutomationOutcome::Failed { error } => {
                if let Some(does) = asked.does {
                    let name = self.automation_name(&asked.automation).name;
                    self.report(asked.automation, true, format!("{name} {does}.\n{error}"));
                }
            }
            AutomationOutcome::Started { run } => {
                self.automations.next = asked.from.map(|from| (from, run.clone()));
            }
            AutomationOutcome::Done => {}
        }
    }

    /// The run started from a run's page takes its place, once the run it replaces has ended.
    fn follow_next(&mut self) {
        let Some((from, next)) = &self.automations.next else { return };
        let Some(Page::Run { automation, run, .. }) = &self.automations.page else { return self.automations.next = None };
        if run != from {
            self.automations.next = None;
        } else if self.data.run(automation, next).is_some() {
            let (automation, next) = (automation.clone(), next.clone());
            self.automations.next = None;
            self.open_run(&automation, &next);
        }
    }

    /// The times an automation's page or the tab says move with the minute; true when they did.
    pub(super) fn follow_minute(&mut self, tx: &mut Tx) -> bool {
        let tab = self.sidebar.tab == Tab::Automations && !self.sidebar.collapsed;
        if self.automations().is_empty() || !tab && self.automations.page.is_none() {
            return false;
        }
        let now = self.shared.now_ms();
        let minute = now.div_euclid(MINUTE_MS);
        tx.wake_after(Duration::from_millis((MINUTE_MS - now.rem_euclid(MINUTE_MS)).unsigned_abs()));
        std::mem::replace(&mut self.automations.minute, minute) != minute
    }

    /// The work filter of the tab in front: the Automations tab keeps one of its own.
    pub fn work_pick(&self) -> Option<&ProjectPick> {
        if self.on_automations() { self.automations.project.as_ref() } else { self.filters.project.as_ref() }
    }

    pub fn on_automations(&self) -> bool {
        self.sidebar.tab == Tab::Automations
    }

    pub fn clear_automation_text(&mut self) {
        self.automations.text.clear();
        self.automations.text.focused = true;
    }

    /// The space or repo the tab's filter names, where + New makes its automation without asking.
    pub fn automation_target(&self) -> Option<LazyTarget> {
        let doc = &self.data.projects;
        let target = match self.automations.project.as_ref()? {
            ProjectPick::Space(name) => LazyTarget::space(&doc.space(name)?.name),
            ProjectPick::Project(id) => LazyTarget::repo(doc.repo(id).filter(|r| !doc.is_kb(r))?),
            _ => return None,
        };
        Some(target.automating())
    }

    /// The tab's + New: its start screen, or a search over spaces and repos first. Nothing is made before the first send.
    pub fn new_automation(&mut self) {
        if let Some(ProjectPick::Project(id)) = &self.automations.project
            && let Some(blocker) = Project::find(&self.data.projects, id).and_then(|p| self.start_blocker(p)).map(|p| p.id().to_owned())
        {
            return self.refuse_start(&blocker);
        }
        match self.automation_target() {
            Some(target) => self.open_lazy(target),
            None => self.open_menu(Menu::NewAutomation),
        }
    }

    /// What the page's ⋯ offers on its workspace.
    pub(super) fn automation_edits(&self) -> Vec<ProjectEdit> {
        let Some(w) = self.automations.page.as_ref().and_then(|p| self.automation_workspace(p.automation())) else { return Vec::new() };
        let kept = |edit: &ProjectEdit| {
            use ProjectEdit::{Archive, Link, PauseArchive, Relink, Unlink};
            matches!(edit, Link | Relink | Unlink | Archive | PauseArchive)
        };
        self.project_edits(Project::Workspace(w)).into_iter().filter(kept).collect()
    }

    pub(super) fn take_automation_edit(&mut self, edit: ProjectEdit) {
        let Some(id) = self.automations.page.as_ref().map(|p| p.automation().to_owned()) else { return };
        match edit {
            ProjectEdit::Link | ProjectEdit::Relink => self.open_menu(Menu::AutomationRepo),
            edit => self.take_project_edit(&id, edit),
        }
    }

    /// Opens the page's workspace in Zed.
    pub fn open_automation_in_zed(&mut self) {
        let page = self.automations.page.as_ref();
        if let Some(w) = page.and_then(|p| self.automation_workspace(p.automation())) {
            self.open_in_zed(&Folder::local(w.path.clone()));
        }
    }
}
