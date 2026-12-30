//! What this window asks of the registry and what its answers do: an edit's failure, an archive's refusal or its undo,
//! what an unarchive could not restore. An answer that takes seconds of git can land
//! once the popover has closed.

use ccm_domain::backend::projects::{Place, ProjectAction, ProjectActionOutcome};
use ccm_domain::{MachineId, SessionRow};

use super::{Inline, Refusal};
use crate::list::registry::Project;
use crate::state::State;
use crate::state::board::On;
use crate::tokens::glyphs::Status;

/// What a finished ask left to say: why it failed, or what an unarchive could not restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub failed: bool,
    pub text: String,
}

/// What finished asks left to say, the latest last: one of each project or start screen, by its id or draft key.
#[derive(Clone, Debug, Default)]
pub struct Reports(Vec<(String, Report)>);

impl Reports {
    fn say(&mut self, about: String, report: Report) {
        self.settle(&about);
        self.0.push((about, report));
    }

    /// What was said of `about` no longer holds.
    pub(super) fn settle(&mut self, about: &str) {
        self.0.retain(|(of, _)| of != about);
    }

    /// Everything there is to say, as one.
    pub fn all(&self) -> Option<Report> {
        let texts: Vec<&str> = self.0.iter().map(|(_, r)| r.text.as_str()).collect();
        (!texts.is_empty()).then(|| Report { failed: self.0.iter().any(|(_, r)| r.failed), text: texts.join("\n\n") })
    }
}

/// What an ask out to the registry was for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// `was` is what it went by.
    Rename {
        workspace: String,
        was: String,
        name: String,
    },
    AddAlias {
        workspace: String,
        alias: String,
    },
    RemoveAlias {
        workspace: String,
    },
    Kind {
        workspace: String,
    },
    Link {
        workspace: String,
    },
    CheckArchive {
        project: String,
        name: String,
        sessions: Vec<String>,
    },
    Archive {
        project: String,
        name: String,
    },
    Unarchive {
        project: String,
        name: String,
    },
}

impl Asked {
    fn project(&self) -> &str {
        match self {
            Asked::Rename { workspace, .. }
            | Asked::AddAlias { workspace, .. }
            | Asked::RemoveAlias { workspace }
            | Asked::Kind { workspace }
            | Asked::Link { workspace } => workspace,
            Asked::CheckArchive { project, .. } | Asked::Archive { project, .. } | Asked::Unarchive { project, .. } => project,
        }
    }
}

impl State {
    pub fn archive_project(&mut self, project: &str, force: bool) {
        self.leave_inline();
        let sessions = self.working_in(project);
        if !sessions.is_empty() {
            if force {
                return self.show_refusal(project.to_owned(), &self.called(project), Inline::Working { sessions });
            }
            if self.moving(project).is_none() {
                self.ask_project(
                    ProjectAction::CheckArchive { workspace: project.to_owned() },
                    Asked::CheckArchive { project: project.to_owned(), name: self.called(project), sessions },
                );
            }
            return;
        }
        let pause = self.pauses(project);
        let archive = |workspace| ProjectAction::Archive { workspace, force, pause };
        self.ask_away(project, true, archive, |project, name| Asked::Archive { project, name });
    }

    /// Whether `project` is an automation an archive would have to pause first.
    pub(in crate::state) fn pauses(&self, project: &str) -> bool {
        self.data.works_automations() && self.data.automations.get(project).is_some_and(|a| a.enabled)
    }

    /// The names of the sessions working in the workspace `project`; a repo's archive removes no folder.
    fn working_in(&self, project: &str) -> Vec<String> {
        let here = |row: &&SessionRow| matches!(self.place_of(row), Place::Workspace(w) if w.id == project);
        let busy = |row: &&SessionRow| matches!(self.work_status(row), Status::Running | Status::Background | Status::Waiting);
        let listed = self.data.rows.iter().filter(here).filter(busy).map(|row| self.data.name_of(&row.id));
        // One whose first prompt just went runs before the list holds it.
        let unlisted = self.data.created.iter().filter(|(id, made)| {
            made.machine == MachineId::Local
                && self.data.row(id).is_none()
                && self.data.activity_of(id).is_some_and(|a| a.state.is_busy())
                && matches!(self.data.projects.place(&made.cwd), Place::Workspace(w) if w.id == project)
        });
        listed.chain(unlisted.map(|_| "New session".to_owned())).collect()
    }

    pub fn unarchive_project(&mut self, project: &str) {
        let unarchive = |workspace| ProjectAction::Unarchive { workspace };
        self.ask_away(project, false, unarchive, |project, name| Asked::Unarchive { project, name });
    }

    /// Puts `project` away or brings it back, unless one or the other is already under way.
    fn ask_away(
        &mut self,
        project: &str,
        archived: bool,
        workspace: impl FnOnce(String) -> ProjectAction,
        what: impl FnOnce(String, String) -> Asked,
    ) {
        let Some(p) = Project::find(&self.data.projects, project) else { return };
        let (id, name) = (p.id().to_owned(), p.called(&self.data.projects));
        let action = match p {
            Project::Repo(_) => ProjectAction::SetRepoArchived { repo: id.clone(), archived },
            Project::Workspace(_) => workspace(id.clone()),
        };
        if self.moving(&id).is_none() {
            self.ask_project(action, what(id, name));
        }
    }

    /// What `project`'s archive or unarchive says while it is under way.
    pub fn moving(&self, project: &str) -> Option<String> {
        self.projects.asked.values().find_map(|asked| match asked {
            Asked::CheckArchive { project: id, name, .. } | Asked::Archive { project: id, name } if id == project => {
                Some(format!("Archiving {name}…"))
            }
            Asked::Unarchive { project: id, name } if id == project => Some(format!("Unarchiving {name}…")),
            _ => None,
        })
    }

    /// The latest archive or unarchive still under way.
    pub fn moving_now(&self) -> Option<String> {
        self.projects.asked.values().rev().find_map(|asked| match asked {
            Asked::CheckArchive { project, .. } | Asked::Archive { project, .. } | Asked::Unarchive { project, .. } => self.moving(project),
            _ => None,
        })
    }

    /// The last name asked for `project` and not answered yet.
    pub(super) fn name_asked(&self, project: &str) -> Option<&str> {
        self.projects.asked.values().rev().find_map(|asked| match asked {
            Asked::Rename { workspace, name, .. } if workspace == project => Some(name.as_str()),
            _ => None,
        })
    }

    pub(in crate::state) fn ask_project(&mut self, action: ProjectAction, what: Asked) {
        self.menu.picker.reports.settle(what.project());
        self.projects.reports.settle(what.project());
        let ask = self.shared.ask_project(action);
        self.projects.asked.insert(ask, what);
    }

    /// Says `text` of `about` (a project's id, or a start screen's draft key) where the user is: in the open popover, else
    /// in a notice, as while the popover's footer says what is under way.
    pub(in crate::state) fn report(&mut self, about: String, failed: bool, text: String) {
        let shows = self.picker_open() && self.moving_now().is_none();
        let reports = if shows { &mut self.menu.picker.reports } else { &mut self.projects.reports };
        reports.say(about, Report { failed, text });
    }

    pub fn project_report(&self) -> Option<Report> {
        self.projects.reports.all()
    }

    pub fn dismiss_project_report(&mut self) {
        self.projects.reports = Reports::default();
    }

    /// The notice's word on `about` no longer holds.
    pub(in crate::state) fn settle_report(&mut self, about: &str) {
        self.projects.reports.settle(about);
    }

    /// Opens why `project` was not archived on its row, or says it when the popover closed or shows no such row, where a
    /// card could not be seen taking the keys, or when an edit is open on another row, whose keys and text it keeps.
    fn show_refusal(&mut self, project: String, name: &str, refusal: Inline) {
        let listed = || self.picker_rows().iter().any(|r| r.project.as_ref() == Some(&project));
        let editing = self.menu.picker.inline.as_ref().is_some_and(|(id, _)| *id != project);
        if self.picker_open() && !editing && listed() {
            self.menu.query.focused = false;
            if let Inline::Refused { why: Refusal::Todos(blockers), .. } = &refusal {
                self.open_board(On::Card, &project, blockers);
            }
            self.menu.picker.inline = Some((project, refusal));
            self.menu.picker.reveal = true;
            return self.seat_inline();
        }
        let blockers: Vec<String> = match refusal {
            Inline::Refused { why: Refusal::Todos(todos), .. } => {
                todos.iter().map(|t| format!("{} [{}] {}", t.group(), t.id, t.title)).collect()
            }
            Inline::Refused { why: Refusal::Enabled, .. } => vec!["It is enabled now. Archive it again to pause it first.".to_owned()],
            Inline::Unsafe { copies } => copies.iter().map(|c| format!("{} ({}): {}", c.repo, c.folder, c.reason_there())).collect(),
            Inline::Working { sessions } => sessions.iter().map(|name| format!("“{name}” is still working")).collect(),
            Inline::Menu { .. } | Inline::Kinds { .. } | Inline::Repos { .. } | Inline::Rename { .. } | Inline::Aliases { .. } => return,
        };
        self.report(project, false, format!("{name} was not archived.\n{}", blockers.join("\n")));
    }

    /// Says `owner` has `alias`: by the name it had then, else as its row reads.
    fn taken(&self, alias: &str, owner: &str, named: String) -> String {
        let name = if named.is_empty() { self.called(owner) } else { named };
        format!("“{alias}” already names {name}")
    }

    /// Why the registry refused a name or an alias, if it did.
    fn refusal(&self, outcome: ProjectActionOutcome) -> Option<String> {
        match outcome {
            ProjectActionOutcome::AliasTaken { alias, owner, owner_name } => Some(self.taken(&alias, &owner, owner_name)),
            ProjectActionOutcome::Failed { error } => Some(error),
            _ => None,
        }
    }

    /// The rename field closes on the name the registry took and keeps a refused one, which a report says once the field
    /// is gone.
    fn renamed(&mut self, workspace: String, was: &str, name: &str, outcome: ProjectActionOutcome) {
        let editing = matches!(self.inline_on(&workspace), Some(Inline::Rename { .. }));
        let typed = self.menu.picker.field.text.trim();
        // The field holds what was answered, or was opened again on the name this replaced.
        let (same, stale) = (editing && typed == name, editing && typed == was);
        match self.refusal(outcome) {
            None if same || stale => self.leave_inline(),
            None => {}
            Some(why) if same => {
                if let Some((_, Inline::Rename { refused })) = &mut self.menu.picker.inline {
                    *refused = Some(why);
                }
            }
            Some(why) => {
                let called = self.called(&workspace);
                self.report(workspace, true, format!("{called} was not renamed to “{name}”.\n{why}"));
            }
        }
    }

    /// What a sentence calls `project`.
    fn called(&self, project: &str) -> String {
        Project::find(&self.data.projects, project).map_or_else(|| project.to_owned(), |p| p.called(&self.data.projects))
    }

    /// Takes the registry's answers to this window's asks.
    pub(in crate::state) fn follow_projects(&mut self) {
        let answered: Vec<(u64, ProjectActionOutcome)> =
            self.projects.asked.keys().filter_map(|ask| Some((*ask, self.data.answers.get(ask)?.clone()))).collect();
        for (ask, outcome) in answered {
            let Some(what) = self.projects.asked.remove(&ask) else { continue };
            self.project_answered(what, outcome);
        }
    }

    fn project_answered(&mut self, what: Asked, outcome: ProjectActionOutcome) {
        match (what, outcome) {
            (Asked::CheckArchive { project, name, sessions }, ProjectActionOutcome::Done) => {
                self.show_refusal(project, &name, Inline::Working { sessions })
            }
            (
                Asked::CheckArchive { project, name, .. } | Asked::Archive { project, name },
                ProjectActionOutcome::ArchiveBlocked { blockers },
            ) => {
                self.show_refusal(project, &name, Inline::Refused { why: Refusal::Todos(blockers), force: false });
            }
            (Asked::Archive { project, name }, ProjectActionOutcome::AutomationEnabled) => {
                self.show_refusal(project, &name, Inline::Refused { why: Refusal::Enabled, force: false });
            }
            (Asked::Archive { project, name }, ProjectActionOutcome::UnsafeCopies { blockers }) => {
                self.show_refusal(project, &name, Inline::Unsafe { copies: blockers });
            }
            (Asked::Archive { project, name }, ProjectActionOutcome::Done) => {
                let automation = self.data.projects.workspace(&project).is_some_and(|w| w.automation);
                // Its page went with it, and the popover that would offer it back may never have been open.
                if automation && !self.picker_open() {
                    let says = format!("{name} is paused and archived. The work filter (⌘P) lists it under Archived.");
                    self.report(project.clone(), false, says);
                }
                self.menu.picker.undo = Some((project, name));
            }
            (Asked::Unarchive { project, name }, outcome @ (ProjectActionOutcome::Done | ProjectActionOutcome::Restored { .. })) => {
                self.menu.picker.undo.take_if(|(id, _)| *id == project);
                self.projects.refused.take_if(|id| *id == project);
                if let ProjectActionOutcome::Restored { warnings } = outcome {
                    self.report(project, false, format!("{name} is back.\n{}", warnings.join("\n")));
                }
            }
            (Asked::Rename { workspace, was, name }, outcome) => self.renamed(workspace, &was, &name, outcome),
            (Asked::AddAlias { workspace, alias }, outcome) => {
                let why = self.refusal(outcome);
                if !matches!(self.inline_on(&workspace), Some(Inline::Aliases { .. })) {
                    if let Some(why) = why {
                        let called = self.called(&workspace);
                        self.report(workspace, true, format!("{called} did not get the alias “{alias}”.\n{why}"));
                    }
                    return;
                }
                if why.is_none() && self.menu.picker.field.text.trim() == alias {
                    self.menu.picker.field.clear();
                }
                if let Some((_, Inline::Aliases { refused })) = &mut self.menu.picker.inline {
                    *refused = why;
                }
            }
            (Asked::Kind { workspace } | Asked::Link { workspace }, ProjectActionOutcome::Done) => self.menu.picker.moved = Some(workspace),
            (what, outcome) => {
                if let Some(why) = self.refusal(outcome) {
                    self.report(what.project().to_owned(), true, why);
                }
            }
        }
    }
}
