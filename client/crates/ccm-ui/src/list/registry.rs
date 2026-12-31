//! This Mac's registry as the project selector lists it: each space's workspaces by type in its harness's order, one
//! type grouped under its repos, then the folders in no workspace, for what its popover holds.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use ccm_domain::backend::projects::{Place, ProjectsDoc, RepoRecord, SpaceView, WorkspaceRecord};
use ccm_domain::pick::{Folder, Places, ProjectPick, abbreviate};
use ccm_domain::{MachineId, SessionRow};

use super::time::ago;
use crate::tokens::glyphs::Status;

mod names;
pub use names::{BETWEEN, Label, Project, capitalized, kind_name, new_name, row_label, workspace_label};

/// The sessions behind a selector row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub sessions: usize,
    pub last_ms: Option<i64>,
    /// The most pressing thing one of them is doing now.
    pub status: Option<Status>,
}

impl Tally {
    pub fn add(&mut self, last_ms: i64, status: Status) {
        self.join(Tally { sessions: 1, last_ms: Some(last_ms), status: pressing(status) });
    }

    fn join(&mut self, other: Tally) {
        let rank = |s: Option<Status>| match s {
            Some(Status::Waiting) => 3,
            Some(Status::Running) => 2,
            Some(_) => 1,
            None => 0,
        };
        self.sessions += other.sessions;
        self.last_ms = self.last_ms.max(other.last_ms);
        if rank(other.status) > rank(self.status) {
            self.status = other.status;
        }
    }
}

/// `status` where it says a session is at work or asks for the user.
fn pressing(status: Status) -> Option<Status> {
    matches!(status, Status::Waiting | Status::Running | Status::Background).then_some(status)
}

/// Every listed session, counted by the workspace it ran in or, in none, by its folder.
#[derive(Clone, Debug, Default)]
pub struct Tallies {
    pub all: usize,
    pub workspaces: HashMap<String, Tally>,
    /// What counts for a repo itself or a space itself, under no workspace: only a todo does.
    pub repos: HashMap<String, Tally>,
    pub spaces: HashMap<String, usize>,
    pub strays: BTreeMap<Folder, Tally>,
}

impl Tallies {
    pub fn add(&mut self, row: &SessionRow, place: Place<'_>, last_ms: i64, status: Status) {
        match place {
            Place::Hidden => return,
            Place::Workspace(p) => self.workspaces.entry(p.id.clone()).or_default().add(last_ms, status),
            Place::Stray => {
                if let Some(folder) = Folder::of(row) {
                    self.strays.entry(folder).or_default().add(last_ms, status);
                }
            }
        }
        self.all += 1;
    }

    /// An attached worker's `status` lights the dot of where it runs; its owner's row is the one counted.
    pub fn add_worker(&mut self, row: &SessionRow, place: Place<'_>, status: Status) {
        let worker = Tally { status: pressing(status), ..Tally::default() };
        match place {
            Place::Hidden => {}
            Place::Workspace(p) => self.workspaces.entry(p.id.clone()).or_default().join(worker),
            Place::Stray => {
                if let Some(tally) = Folder::of(row).and_then(|folder| self.strays.get_mut(&folder)) {
                    tally.join(worker);
                }
            }
        }
    }

    fn of(&self, id: &str) -> Tally {
        self.workspaces.get(id).copied().unwrap_or_default()
    }
}

/// Which foldable rows the user opened or closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folds {
    /// By repo id; one never touched opens when it is the pick or holds it.
    pub repos: BTreeMap<String, bool>,
    /// The repos without workspaces, by space; one never touched opens when it holds the pick.
    pub more: BTreeMap<String, bool>,
    pub other: bool,
    /// The folders in no workspace under a search that also matches registered work.
    pub strays: bool,
    /// The archived matches under a search; untouched, they open when nothing active matches.
    pub matches: Option<bool>,
}

/// What the popover shows of the registry.
#[derive(Clone, Copy, Debug)]
pub struct Scope<'a> {
    /// The space its pill browses; none is All.
    pub space: Option<&'a str>,
    pub query: &'a str,
    pub archived: bool,
    pub picked: Option<&'a ProjectPick>,
    pub folds: &'a Folds,
    pub places: &'a Places,
    pub now_ms: i64,
    pub counts: Counts,
}

/// What the rows count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counts {
    Sessions,
    Automations,
    /// On every row, and a knowledge base is listed: todos live there too.
    Todos,
}

impl Counts {
    fn noun(self) -> &'static str {
        match self {
            Counts::Sessions => "session",
            Counts::Automations => "automation",
            Counts::Todos => "todo",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// Every project, or every one of the browsed space.
    All,
    Repo,
    Workspace,
    /// A space's repos with no workspace to show, folded together.
    MoreRepos,
    Other,
    /// A folder in no workspace.
    Folder,
    /// The folders in no workspace a search matches beside registered work.
    Strays,
    /// What is put away and a search matches while it is hidden.
    Matches,
}

impl RowKind {
    /// Whether the row picks nothing, only showing and hiding the rows under it.
    pub fn only_folds(self) -> bool {
        matches!(self, RowKind::MoreRepos | RowKind::Strays | RowKind::Matches)
    }
}

/// One row of the selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerRow {
    pub kind: RowKind,
    /// What a press filters by; none for every project, and for the row that only unfolds.
    pub pick: Option<ProjectPick>,
    /// The repo or workspace it names, which its ⋯ acts on.
    pub project: Option<String>,
    /// The space whose repos it folds.
    pub folds: Option<String>,
    pub label: Label,
    /// Where the query matches the label's name.
    pub hit: Option<Range<usize>>,
    /// The alias the query matched, when the name did not.
    pub alias: Option<String>,
    /// Whether its rows under it show, for a row with any.
    pub open: Option<bool>,
    /// Indented under the row that unfolds it.
    pub child: bool,
    /// Put away (`ProjectsDoc::tucked`), so drawn dim.
    pub archived: bool,
    /// A repo with no workspace to show, muted as the fold of such repos is.
    pub idle: bool,
    pub checked: bool,
    /// What it counts (`14 sessions`), drawn dimmer than its time.
    pub count: Option<String>,
    pub when: Option<String>,
    pub status: Option<Status>,
    pub section: Option<String>,
}

impl PickerRow {
    fn new(kind: RowKind, label: Label) -> PickerRow {
        PickerRow {
            kind,
            pick: None,
            project: None,
            folds: None,
            label,
            hit: None,
            alias: None,
            open: None,
            child: false,
            archived: false,
            idle: false,
            checked: false,
            count: None,
            when: None,
            status: None,
            section: None,
        }
    }

    /// Whether `other` is this row, wherever each is listed.
    pub fn is(&self, other: &PickerRow) -> bool {
        (self.kind, &self.pick, &self.folds) == (other.kind, &other.pick, &other.folds)
    }
}

/// Where `query` (lowercase) first stands in `text`, in any case.
fn find(text: &str, query: &str) -> Option<Range<usize>> {
    text.char_indices().find_map(|(at, _)| {
        let mut wanted = query.chars().peekable();
        for (offset, c) in text[at..].char_indices() {
            if wanted.peek().is_none() {
                return Some(at..at + offset);
            }
            for lower in c.to_lowercase() {
                if wanted.next() != Some(lower) {
                    return None;
                }
            }
        }
        wanted.peek().is_none().then_some(at..text.len())
    })
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

/// The row, and the filter, that list everything.
pub const ALL_SPACES: &str = "All spaces";
pub const ALL_TODOS: &str = "All todos";

/// What a folder in no workspace is counted as.
const UNREGISTERED: &str = "unregistered folder";

/// The fewest repos without workspaces worth folding.
const FOLDED_REPOS: usize = 3;

struct Build<'a> {
    doc: &'a ProjectsDoc,
    tallies: &'a Tallies,
    scope: Scope<'a>,
    /// The workspaces listed under each repo, which are what a pick of the repo shows.
    linked: HashMap<&'a str, Vec<&'a WorkspaceRecord>>,
    rows: Vec<PickerRow>,
}

/// The selector's rows for `scope`.
pub fn picker_rows(doc: &ProjectsDoc, tallies: &Tallies, scope: Scope<'_>) -> Vec<PickerRow> {
    let mut linked: HashMap<&str, Vec<&WorkspaceRecord>> = HashMap::new();
    for w in &doc.workspaces {
        if let Some(repo) = doc.repo_of(w) {
            linked.entry(&repo.id).or_default().push(w);
        }
    }
    let mut build = Build { doc, tallies, scope, linked, rows: Vec::new() };
    if scope.query.is_empty() {
        build.browse()
    } else {
        build.search()
    }
    build.rows
}

impl<'a> Build<'a> {
    fn spaces(&self) -> impl Iterator<Item = &'a SpaceView> + use<'a> {
        let only = self.scope.space;
        self.doc.spaces.iter().filter(move |s| only.is_none_or(|name| s.name == name))
    }

    fn tally(&self, p: Project<'_>) -> Tally {
        match p {
            Project::Workspace(w) => self.tallies.of(&w.id),
            Project::Repo(r) => {
                let mut sum = self.tallies.repos.get(&r.id).copied().unwrap_or_default();
                self.linked
                    .get(r.id.as_str())
                    .into_iter()
                    .flatten()
                    .filter(|w| r.archived_at_ms.is_some() || w.archived_at_ms.is_none())
                    .for_each(|w| sum.join(self.tallies.of(&w.id)));
                sum
            }
        }
    }

    fn listed(&self) -> impl Iterator<Item = Project<'a>> + use<'a> {
        let doc = self.doc;
        let kbs = self.scope.counts == Counts::Todos;
        Project::listed(doc).chain(doc.repos.iter().filter(move |r| kbs && doc.is_kb(r)).map(Project::Repo))
    }

    /// By newest session, then those put away, the archived last by when they were; ties newest made first.
    fn order(&self, projects: &mut [Project<'_>]) {
        projects.sort_by_cached_key(|p| {
            let archived = p.archived_at_ms();
            let moved = archived.or_else(|| self.tally(*p).last_ms);
            (p.tucked(self.doc), archived.is_some(), std::cmp::Reverse((moved, p.created_at_ms())))
        });
    }

    fn row(&self, p: Project<'_>) -> PickerRow {
        let pick = ProjectPick::Project(p.id().to_owned());
        let tally = self.tally(p);
        let ago = |at: i64| ago(self.scope.now_ms, at);
        let archived = p.archived_at_ms();
        let repo = matches!(p, Project::Repo(_));
        PickerRow {
            project: Some(p.id().to_owned()),
            checked: self.scope.picked == Some(&pick),
            pick: Some(pick),
            archived: p.tucked(self.doc),
            count: (archived.is_none() && (repo || tally.sessions == 0 || self.scope.counts == Counts::Todos)).then(|| {
                match tally.sessions {
                    0 => format!("no {}s", self.scope.counts.noun()),
                    n => plural(n, self.scope.counts.noun()),
                }
            }),
            when: archived.map(|at| format!("archived {}", ago(at))).or_else(|| tally.last_ms.map(ago)),
            status: tally.status.filter(|_| !repo && archived.is_none()),
            ..PickerRow::new(if repo { RowKind::Repo } else { RowKind::Workspace }, p.name())
        }
    }

    fn browse(&mut self) {
        let space = self.scope.space;
        let pick = space.map(|s| ProjectPick::Space(s.to_owned()));
        let sessions = match space {
            Some(s) => {
                let under = self.doc.workspaces.iter().filter(|w| w.space == s && !self.doc.tucked(w)).map(|w| self.tallies.of(&w.id));
                let own = self.doc.repos.iter().filter(|r| r.space == s).filter_map(|r| self.tallies.repos.get(&r.id).copied());
                under.chain(own).map(|t| t.sessions).sum::<usize>() + self.tallies.spaces.get(s).copied().unwrap_or_default()
            }
            None => {
                let tucked: usize =
                    self.doc.workspaces.iter().filter(|w| self.doc.tucked(w)).map(|w| self.tallies.of(&w.id).sessions).sum();
                self.tallies.all.saturating_sub(tucked)
            }
        };
        let every = if self.scope.counts == Counts::Todos { ALL_TODOS } else { ALL_SPACES };
        let name = space.map_or_else(|| every.to_owned(), |s| format!("All of {}", capitalized(s)));
        self.rows.push(PickerRow {
            checked: self.scope.picked == pick.as_ref(),
            pick,
            when: Some(plural(sessions, self.scope.counts.noun())),
            ..PickerRow::new(RowKind::All, Label::plain(name))
        });
        for space in self.spaces() {
            self.space(space);
        }
        self.other();
    }

    fn space(&mut self, space: &'a SpaceView) {
        let doc = self.doc;
        let shown = |w: &&WorkspaceRecord| w.space == space.name && (self.scope.archived || !doc.tucked(w));
        let workspaces: Vec<&WorkspaceRecord> = doc.workspaces.iter().filter(shown).collect();
        let undefined: BTreeSet<&str> = workspaces.iter().map(|w| w.kind.as_str()).filter(|k| space.kind(k).is_none()).collect();
        let defined = space.kinds.iter().map(|k| (k.key.as_str(), k.title.as_str(), k.by_repo));
        for (key, title, by_repo) in defined.chain(undefined.into_iter().map(|key| (key, key, false))) {
            let section = match self.scope.space {
                Some(_) => title.to_owned(),
                None => format!("{}{BETWEEN}{title}", capitalized(&space.name)),
            };
            let mut plain: Vec<Project<'_>> =
                workspaces.iter().filter(|w| w.kind == key && doc.repo_of(w).is_none()).map(|w| Project::Workspace(w)).collect();
            self.order(&mut plain);
            let from = self.rows.len();
            let idle = if by_repo { self.repos(space, &section) } else { Vec::new() };
            for p in plain {
                let row = self.row(p);
                self.rows.push(PickerRow { section: Some(section.clone()), ..row });
            }
            if idle.len() < FOLDED_REPOS {
                for p in idle {
                    let row = self.row(p);
                    self.rows.push(PickerRow { section: Some(section.clone()), idle: true, ..row });
                }
            } else {
                self.more_repos(space, &idle, self.rows.len() == from, &section);
            }
        }
    }

    /// `space`'s repos over their workspaces; the ones with none, in order, which go last.
    fn repos(&mut self, space: &SpaceView, section: &str) -> Vec<Project<'a>> {
        let doc = self.doc;
        let shown = |p: &Project<'_>| matches!(p, Project::Repo(_)) && p.space() == space.name && (self.scope.archived || !p.tucked(doc));
        let (mut listed, mut idle): (Vec<Project<'_>>, Vec<Project<'_>>) =
            self.listed().filter(shown).partition(|p| self.has_workspace(*p) || self.tallies.repos.contains_key(p.id()));
        self.order(&mut listed);
        self.order(&mut idle);
        for repo in listed {
            self.group(repo, section);
        }
        idle
    }

    /// Whether a workspace under the repo `p` is listed in this scope.
    fn has_workspace(&self, p: Project<'_>) -> bool {
        self.linked.get(p.id()).into_iter().flatten().any(|w| self.scope.archived || !self.doc.tucked(w))
    }

    /// The row folding a space's `idle` repos, `alone` when it lists no other, over them by name while it is open.
    fn more_repos(&mut self, space: &SpaceView, idle: &[Project<'_>], alone: bool, section: &str) {
        let section = Some(section.to_owned());
        let holds = |pick: &ProjectPick| matches!(pick, ProjectPick::Project(id) if idle.iter().any(|p| p.id() == id));
        let open = self.scope.folds.more.get(&space.name).copied().unwrap_or_else(|| self.scope.picked.is_some_and(holds));
        let says = if alone { plural(idle.len(), "repo") } else { plural(idle.len(), "more repo") };
        let row = PickerRow::new(RowKind::MoreRepos, Label::plain(says));
        self.rows.push(PickerRow { section: section.clone(), open: Some(open), folds: Some(space.name.clone()), ..row });
        if open {
            let mut idle = idle.to_vec();
            idle.sort_by_cached_key(|p| (p.archived_at_ms().is_some(), p.name().name.to_lowercase()));
            for p in idle {
                self.rows.push(PickerRow { section: section.clone(), child: true, count: None, ..self.row(p) });
            }
        }
    }

    /// The repo `p`'s row and, while it is open, the workspaces listed under it.
    fn group(&mut self, p: Project<'_>, section: &str) {
        let under = self.linked.get(p.id()).into_iter().flatten();
        let mut under: Vec<Project<'_>> =
            under.filter(|w| self.scope.archived || w.archived_at_ms.is_none()).map(|w| Project::Workspace(w)).collect();
        let open = (!under.is_empty()).then(|| {
            let holds = |pick: &ProjectPick| matches!(pick, ProjectPick::Project(id) if p.id() == id || under.iter().any(|w| w.id() == id));
            self.scope.folds.repos.get(p.id()).copied().unwrap_or_else(|| self.scope.picked.is_some_and(holds))
        });
        let section = Some(section.to_owned());
        self.rows.push(PickerRow { section: section.clone(), open, ..self.row(p) });
        if open == Some(true) {
            self.order(&mut under);
            for w in under {
                self.rows.push(PickerRow { section: section.clone(), child: true, ..self.row(w) });
            }
        }
    }

    /// The folders in no workspace that `scope` covers, newest first: under a space, only those in its folders.
    fn strays(&self) -> Vec<(&'a Folder, Tally)> {
        let covered = |f: &Folder| match self.scope.space {
            Some(space) => f.machine == MachineId::Local && self.doc.space_at(&f.path).is_some_and(|s| s.name == space),
            None => true,
        };
        let mut strays: Vec<(&Folder, Tally)> = self.tallies.strays.iter().filter(|(f, _)| covered(f)).map(|(f, t)| (f, *t)).collect();
        strays.sort_by_key(|(_, t)| std::cmp::Reverse(t.last_ms));
        strays
    }

    /// A stray folder's row: its path within the repo or the space it is in, else from its home, and a remote's name.
    fn folder(&self, folder: &Folder, tally: Tally) -> PickerRow {
        let pick = ProjectPick::Dir(folder.clone());
        let within = |dir: &str| folder.path.strip_prefix(dir)?.strip_prefix('/');
        let local = folder.machine == MachineId::Local;
        let in_repo = || self.doc.repos.iter().find_map(|r| Some(format!("{}/{}", r.name, within(&r.path)?)));
        let in_space = || self.doc.space_at(&folder.path).and_then(|s| within(&s.root)).map(str::to_owned);
        let shown = local.then(|| in_repo().or_else(in_space)).flatten();
        let shown = shown.unwrap_or_else(|| abbreviate(&folder.path, self.scope.places.home(&folder.machine)));
        PickerRow {
            checked: self.scope.picked == Some(&pick),
            pick: Some(pick),
            count: self.scope.places.labels.get(&folder.machine).cloned(),
            when: tally.last_ms.map(|at| ago(self.scope.now_ms, at)),
            status: tally.status,
            ..PickerRow::new(RowKind::Folder, Label::plain(shown))
        }
    }

    fn other(&mut self) {
        let strays = self.strays();
        let Some((_, newest)) = strays.first() else { return };
        let pick = ProjectPick::Other { space: self.scope.space.map(str::to_owned) };
        let holds = matches!(self.scope.picked, Some(ProjectPick::Dir(dir)) if strays.iter().any(|(f, _)| *f == dir));
        let open = self.scope.folds.other || holds;
        self.rows.push(PickerRow {
            checked: self.scope.picked == Some(&pick),
            pick: Some(pick),
            open: Some(open),
            count: Some(plural(strays.len(), UNREGISTERED)),
            when: newest.last_ms.map(|at| ago(self.scope.now_ms, at)),
            ..PickerRow::new(RowKind::Other, Label::plain("Other"))
        });
        if open {
            let folders: Vec<PickerRow> = strays.iter().map(|(f, t)| PickerRow { child: true, ..self.folder(f, *t) }).collect();
            self.rows.extend(folders);
        }
    }

    /// `p`'s row when the query is in its name, an alias, the name of the repo it is under or, with a `/`, its path. It
    /// says where `p` is, as a search has no sections.
    fn matched(&self, p: Project<'_>) -> Option<PickerRow> {
        let query = self.scope.query;
        let hit = find(&p.name().name, query);
        let alias = p.aliases().iter().filter(|_| hit.is_none()).find(|a| find(a, query).is_some()).cloned();
        let repo = p.under(self.doc);
        let around = || repo.is_some_and(|r| find(&r.name, query).is_some()) || p.stands_in(query);
        if hit.is_none() && alias.is_none() && !around() {
            return None;
        }
        let twin = |r: &RepoRecord| self.doc.repos.iter().any(|other| other.id != r.id && other.name == r.name);
        let says_space = self.scope.space.is_none() && !matches!(p, Project::Repo(r) if !twin(r));
        let label = if repo.is_some() || says_space { p.placed(self.doc) } else { p.name() };
        Some(PickerRow { hit, alias, label, ..self.row(p) })
    }

    /// `row`, a folder's, when the query is in its name, in what its label starts from (a repo, say) or, with a `/`,
    /// anywhere in the label.
    fn matched_folder(&self, row: PickerRow) -> Option<PickerRow> {
        let (says, query) = (&row.label.name, self.scope.query);
        let name = says.rfind('/').map_or(0, |at| at + 1);
        let last = || find(&says[name..], query).map(|hit| name + hit.start..name + hit.end);
        let first = || find(says.split('/').next()?, query);
        let hit = if query.contains('/') { find(says, query) } else { last().or_else(first) };
        Some(PickerRow { hit: Some(hit?), ..row })
    }

    fn search(&mut self) {
        let mut projects: Vec<Project<'_>> = self.listed().filter(|p| self.scope.space.is_none_or(|s| p.space() == s)).collect();
        self.order(&mut projects);
        let mut matched: Vec<PickerRow> = projects.into_iter().filter_map(|p| self.matched(p)).collect();
        // What the query names goes before what only stands in something it names.
        matched.sort_by_key(|row| (row.archived, row.hit.is_none() && row.alias.is_none()));
        let (archived, mut rows): (Vec<PickerRow>, Vec<PickerRow>) =
            matched.into_iter().partition(|row| row.archived && !self.scope.archived);
        let strays: Vec<PickerRow> = self.strays().into_iter().filter_map(|(f, t)| self.matched_folder(self.folder(f, t))).collect();
        // Alone they stand unfolded with no row over them, so Return picks the first.
        if rows.is_empty() {
            rows = strays;
        } else if let Some(newest) = strays.first() {
            let open = self.scope.folds.strays;
            let says = Label::plain(plural(strays.len(), UNREGISTERED));
            rows.push(PickerRow { open: Some(open), when: newest.when.clone(), ..PickerRow::new(RowKind::Strays, says) });
            if open {
                rows.extend(strays.into_iter().map(|row| PickerRow { child: true, ..row }));
            }
        }
        let open = self.scope.folds.matches.unwrap_or(rows.is_empty());
        if !archived.is_empty() {
            let says = if archived.len() == 1 { "1 archived match".to_owned() } else { format!("{} archived matches", archived.len()) };
            rows.push(PickerRow { open: Some(open), ..PickerRow::new(RowKind::Matches, Label::plain(says)) });
            if open {
                rows.extend(archived.into_iter().map(|row| PickerRow { child: true, ..row }));
            }
        }
        self.rows = rows;
    }
}

#[cfg(test)]
mod tests;
