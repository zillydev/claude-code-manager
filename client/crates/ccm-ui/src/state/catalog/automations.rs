//! This Mac's automations as every window reads them, the runs loaded of each, and the registry parted in two: the
//! automations' workspaces, which only their own tab lists, and everyone else's.

use std::collections::BTreeMap;
use std::sync::Arc;

use ccm_domain::backend::automations::{AutomationOutcome, AutomationsDoc, RunView, RunsPage, RunsWanted};
use ccm_domain::backend::projects::ProjectsDoc;

use super::Data;

/// How many answers to automation actions the catalog keeps for their windows.
const ANSWERS_KEPT: usize = 64;

/// The runs loaded of an automation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Runs {
    /// By number, with none missing between two.
    listed: BTreeMap<u64, RunView>,
    /// Runs asked for by id, which may lie past the listed ones.
    found: BTreeMap<String, RunView>,
    /// Why each run asked for by id could not be read, until it is asked for again.
    failed: BTreeMap<String, String>,
    /// Older ones can be asked for.
    pub more: bool,
    pub loaded: bool,
    /// Why the last page of the list could not be read.
    pub error: Option<String>,
}

impl Runs {
    fn take(&mut self, page: RunsPage) {
        match (page.wanted, page.error) {
            (RunsWanted::One { run }, Some(error)) => drop(self.failed.insert(run, error)),
            (RunsWanted::Page { .. }, Some(error)) => self.error = Some(error),
            (RunsWanted::One { run }, None) => {
                self.failed.remove(&run);
                let found = page.runs.into_iter().next().unwrap_or_else(|| RunView { id: run.clone(), ..RunView::default() });
                self.found.insert(run, found);
            }
            (RunsWanted::Page { before }, None) => {
                self.error = None;
                let oldest = page.runs.last().map(|r| r.number);
                // A newest page that no longer reaches the listed ones would leave a gap.
                let joins = oldest.is_some_and(|n| self.listed.keys().next_back().is_some_and(|newest| n <= newest + 1));
                if before.is_none() && !joins {
                    self.listed.clear();
                }
                if self.listed.keys().next().is_none_or(|first| oldest.is_none_or(|n| n <= *first)) {
                    self.more = page.more;
                }
                self.listed.extend(page.runs.into_iter().map(|r| (r.number, r)));
                self.loaded = true;
            }
        }
    }

    /// The oldest run listed, which the next page starts before.
    pub fn oldest(&self) -> Option<u64> {
        self.listed.keys().next().copied()
    }
}

impl Data {
    pub(super) fn automations_read(&mut self, doc: AutomationsDoc) {
        self.automations = Arc::new(doc);
        self.versions.automations += 1;
    }

    /// A daemon that knows no automations took over: what an earlier one said of them no longer holds.
    pub(super) fn follow_capabilities(&mut self) {
        if !self.works_automations() && *self.automations != AutomationsDoc::default() {
            self.automations_read(AutomationsDoc::default());
        }
    }

    pub(super) fn automation_answered(&mut self, ask: u64, outcome: AutomationOutcome) {
        let answers = Arc::make_mut(&mut self.automation_answers);
        answers.insert(ask, outcome);
        while answers.len() > ANSWERS_KEPT {
            answers.pop_first();
        }
        self.versions.outcomes += 1;
    }

    pub(super) fn runs_read(&mut self, page: RunsPage) {
        Arc::make_mut(&mut self.runs).entry(page.automation.clone()).or_default().take(page);
        self.versions.automations += 1;
    }

    pub fn runs_of(&self, automation: &str) -> Option<&Runs> {
        self.runs.get(automation)
    }

    /// The runs of `automation` known here, newest first, the active one as it stands now.
    pub fn listed_runs(&self, automation: &str) -> Vec<&RunView> {
        let active = self.automations.get(automation).and_then(|a| a.active.as_ref());
        let listed = self.runs.get(automation).into_iter().flat_map(|r| r.listed.values().rev());
        active.into_iter().chain(listed.filter(|r| active.is_none_or(|a| a.id != r.id))).collect()
    }

    /// `run` of `automation` as last heard, wherever it was said; one that no history holds has no attempts.
    pub fn run(&self, automation: &str, run: &str) -> Option<&RunView> {
        let a = self.automations.get(automation)?;
        let runs = self.runs.get(automation);
        let said = a.active.iter().chain(&a.latest).chain(&a.unresolved);
        let listed = runs.into_iter().flat_map(|r| r.listed.values().rev());
        said.chain(listed).find(|r| r.id == run).or_else(|| runs?.found.get(run))
    }

    /// Why `run` of `automation` could not be read when it was last asked for.
    pub fn run_failure(&self, automation: &str, run: &str) -> Option<&str> {
        self.runs.get(automation)?.failed.get(run).map(String::as_str)
    }

    pub(in crate::state) fn forget_run_failure(&mut self, automation: &str, run: &str) {
        if self.run_failure(automation, run).is_some()
            && let Some(runs) = Arc::make_mut(&mut self.runs).get_mut(automation)
        {
            runs.failed.remove(run);
            self.versions.automations += 1;
        }
    }

    /// Parts the registry by which workspaces are automations'.
    pub(super) fn part_projects(&mut self) {
        let part = |automations: bool| {
            let workspaces = self.projects.workspaces.iter().filter(|w| w.automation == automations).cloned().collect();
            Arc::new(ProjectsDoc { workspaces, ..(*self.projects).clone() })
        };
        let none = !self.projects.workspaces.iter().any(|w| w.automation);
        self.automated = part(true);
        self.work = if none { Arc::clone(&self.projects) } else { part(false) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(before: Option<u64>, numbers: std::ops::RangeInclusive<u64>, more: bool) -> RunsPage {
        let runs = numbers.rev().map(|number| RunView { id: number.to_string(), number, ..RunView::default() }).collect();
        RunsPage { automation: "a".into(), wanted: RunsWanted::Page { before }, runs, more, error: None }
    }

    #[test]
    fn a_run_that_fails_to_read_is_no_failure_of_the_list_and_the_other_way_round() {
        let one = |error: Option<&str>| {
            let wanted = RunsWanted::One { run: "7".into() };
            RunsPage { automation: "a".into(), wanted, runs: vec![], more: false, error: error.map(str::to_owned) }
        };
        let mut runs = Runs::default();
        runs.take(one(Some("busy")));
        assert_eq!((runs.failed.get("7").map(String::as_str), &runs.error), (Some("busy"), &None));
        runs.take(RunsPage { error: Some("gone".into()), ..page(None, 1..=1, false) });
        runs.take(one(None));
        assert_eq!((runs.failed.len(), runs.found.len(), runs.error.as_deref()), (0, 1, Some("gone")));
        runs.take(page(None, 1..=1, false));
        assert_eq!(runs.error, None);
    }

    #[test]
    fn pages_join_and_a_gap_starts_the_list_again() {
        let mut runs = Runs::default();
        runs.take(page(None, 11..=20, true));
        runs.take(page(Some(11), 1..=10, false));
        assert_eq!((runs.oldest(), runs.listed.len(), runs.more), (Some(1), 20, false));
        runs.take(page(None, 12..=21, true));
        assert_eq!((runs.oldest(), runs.listed.len(), runs.more), (Some(1), 21, false), "the older pages stay");
        runs.take(page(None, 91..=100, true));
        assert_eq!((runs.oldest(), runs.listed.len(), runs.more), (Some(91), 10, true));
    }
}
