use ccm_domain::backend::projects::{RepoRecord, WorkspaceRepo};

use super::*;
use crate::list::time::{DAY_MS, HOUR_MS, MINUTE_MS};

mod search;

const NOW: i64 = 1_800_000_000_000;

fn space(name: &str, kb: Option<&str>) -> SpaceView {
    SpaceView { name: name.into(), root: format!("/{name}"), harness: "wb".into(), kb: kb.map(str::to_owned) }
}

/// Repo `id` in `space`, named `name`, registered a day before `NOW`.
fn repo(id: &str, space: &str, name: &str) -> RepoRecord {
    RepoRecord {
        id: id.into(),
        space: space.into(),
        path: format!("/{space}/repos/{id}"),
        name: name.into(),
        aliases: Vec::new(),
        archived_at_ms: None,
        created_at_ms: NOW - DAY_MS,
        github_id: None,
        url: String::new(),
    }
}

/// Workspace `id` in `space`, named `name` with `repos` open and linked to none, made a day before `NOW`.
fn workspace(id: &str, space: &str, name: &str, repos: &[&str]) -> WorkspaceRecord {
    WorkspaceRecord {
        former_paths: Vec::new(),
        id: id.into(),
        space: space.into(),
        path: format!("/{space}/w/{id}"),
        name: name.into(),
        aliases: Vec::new(),
        archived_at_ms: None,
        created_at_ms: NOW - DAY_MS,
        linked_repo: None,
        automation: false,
        repos: repos.iter().map(|r| WorkspaceRepo { repo: (*r).into(), dir: (*r).into(), branch: None }).collect(),
        landed_repos: vec![],
    }
}

/// Workspace `id` linked to `repo`, which alone it has open.
fn under(repo: &str, id: &str, space: &str, name: &str) -> WorkspaceRecord {
    WorkspaceRecord { linked_repo: Some(repo.into()), ..workspace(id, space, name, &[repo]) }
}

fn archived(w: WorkspaceRecord, ago: i64) -> WorkspaceRecord {
    WorkspaceRecord { archived_at_ms: Some(NOW - ago), ..w }
}

fn doc() -> ProjectsDoc {
    ProjectsDoc {
        spaces: vec![space("home", Some("hkb")), space("work", None)],
        repos: vec![repo("cm", "home", "claude-manager"), repo("wb", "home", "wb"), repo("hkb", "home", "kb"), repo("ec", "work", "core")],
        workspaces: vec![
            WorkspaceRecord { linked_repo: Some("cm".into()), ..workspace("uuid", "home", "UUID Projects", &["cm", "hkb", "wb"]) },
            WorkspaceRecord { aliases: vec!["proj-todo".into()], ..under("cm", "sel", "home", "Selector") },
            archived(under("cm", "old", "home", "Old Todo"), 21 * DAY_MS),
            under("wb", "audit", "home", ""),
            workspace("both", "home", "Shared Hooks", &["wb", "cm"]),
            workspace("rune", "home", "Rune Virtualizer", &["hkb"]),
            workspace("fresh", "home", "", &[]),
            under("ec", "intg", "work", "API-534"),
            workspace("slow", "work", "Checkout timeout", &["ec"]),
            workspace("sso", "work", "", &[]),
        ],
        error: None,
    }
}

fn tallies() -> Tallies {
    let mut t = Tallies::default();
    let add = |t: &mut Tallies, id: &str, ago: i64, status| t.workspaces.entry(id.into()).or_default().add(NOW - ago, status);
    add(&mut t, "uuid", 2 * MINUTE_MS, Status::Running);
    add(&mut t, "uuid", 2 * DAY_MS, Status::Idle);
    add(&mut t, "sel", HOUR_MS, Status::Unread);
    add(&mut t, "audit", DAY_MS, Status::Idle);
    add(&mut t, "both", 3 * HOUR_MS, Status::Idle);
    add(&mut t, "rune", 4 * HOUR_MS, Status::Idle);
    add(&mut t, "intg", 12 * MINUTE_MS, Status::Waiting);
    t.strays.entry(Folder::local("/home/repos/cm/worktrees/x")).or_default().add(NOW - 3 * DAY_MS, Status::Idle);
    t.strays.entry(Folder::local("/tmp/bench")).or_default().add(NOW - DAY_MS, Status::Idle);
    t.all = 9;
    t
}

/// What a test's popover shows.
#[derive(Default)]
struct Show {
    space: Option<&'static str>,
    query: &'static str,
    archived: bool,
    picked: Option<&'static str>,
    folds: Folds,
}

fn searching(query: &'static str) -> Show {
    Show { query, ..Show::default() }
}

fn browsing(space: &'static str) -> Show {
    Show { space: Some(space), ..Show::default() }
}

/// The rows as lines: indent, fold, label, then what ends them.
fn lines(doc: &ProjectsDoc, show: &Show) -> Vec<String> {
    let places = Places::local(Some("/Users/me"));
    let Show { space, query, archived, picked, folds } = show;
    let picked = picked.map(|id| ProjectPick::Project(id.to_owned()));
    let scope = Scope {
        space: *space,
        query,
        archived: *archived,
        picked: picked.as_ref(),
        folds,
        places: &places,
        now_ms: NOW,
        counts: Counts::Sessions,
    };
    let rows = picker_rows(doc, &tallies(), scope);
    let mut section = None;
    let mut out = Vec::new();
    for r in &rows {
        if r.section != section {
            section.clone_from(&r.section);
            out.extend(r.section.as_ref().map(|s| format!("# {s}")));
        }
        let fold = match r.open {
            Some(true) => "▾ ",
            Some(false) => "▸ ",
            None => "",
        };
        let ends = [r.count.clone(), r.when.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        out.push(format!("{}{fold}{} | {ends}", if r.child { "  " } else { "" }, r.label.text()));
    }
    out
}

#[test]
fn repos_and_the_workspaces_under_none_share_one_order_by_what_moved_last() {
    assert_eq!(
        lines(&doc(), &Show::default()),
        [
            "All spaces | 9 sessions",
            "# Home",
            "▸ claude-manager | 3 sessions, 2m",
            "Shared Hooks | 3h",
            "Rune Virtualizer | 4h",
            "▸ wb | 1 session, 1d",
            "New workspace | no sessions",
            "# Work",
            "▸ core | 1 session, 12m",
            "Checkout timeout | no sessions",
            "New workspace | no sessions",
            "▸ Other | 2 unregistered folders, 1d",
        ]
    );
}

#[test]
fn automations_and_todos_are_listed_as_sessions_are_but_for_the_knowledge_base_todos_live_in() {
    let (folds, places) = (Folds { more: [("home".to_owned(), true)].into(), ..Folds::default() }, Places::default());
    let mut doc = doc();
    for w in &mut doc.workspaces {
        w.automation = true;
    }
    let listed = |counts| -> Vec<(Option<String>, String)> {
        let scope = Scope { space: None, query: "", archived: false, picked: None, folds: &folds, places: &places, now_ms: NOW, counts };
        picker_rows(&doc, &tallies(), scope).into_iter().skip(1).map(|r| (r.section, r.label.name)).collect()
    };
    let sessions = listed(Counts::Sessions);
    assert_eq!(sessions[4], (Some("Home".into()), "New automation".into()));
    assert_eq!(listed(Counts::Automations), sessions);
    let mut todos = listed(Counts::Todos);
    todos.retain(|(_, name)| name != "kb");
    assert_eq!(todos, sessions);
}

#[test]
fn a_repo_opens_when_it_or_a_workspace_under_it_is_picked_until_folded_by_hand() {
    let open = |picked, folds: &[(&str, bool)]| -> Vec<String> {
        let repos = folds.iter().map(|(id, open)| ((*id).to_owned(), *open)).collect();
        let show = Show { picked, folds: Folds { repos, ..Folds::default() }, ..Show::default() };
        lines(&doc(), &show).iter().filter_map(|l| l.strip_prefix("▾ ")?.split(" | ").next()).map(str::to_owned).collect()
    };
    assert!(open(None, &[]).is_empty());
    assert_eq!(open(Some("wb"), &[]), ["wb"]);
    assert_eq!(open(Some("sel"), &[]), ["claude-manager"]);
    assert!(open(Some("both"), &[]).is_empty(), "it only has repos open");
    assert_eq!(open(Some("wb"), &[("wb", false), ("ec", true)]), ["core"]);
}

#[test]
fn a_repo_none_of_whose_workspaces_ran_stands_where_its_newest_was_made() {
    let mut doc = doc();
    let made = |ago: i64, w| WorkspaceRecord { created_at_ms: NOW - ago, ..w };
    doc.workspaces = vec![
        made(3 * HOUR_MS, workspace("older", "work", "Older", &[])),
        made(5 * HOUR_MS, under("ec", "first", "work", "First")),
        made(HOUR_MS, under("ec", "second", "work", "Second")),
        made(MINUTE_MS, workspace("newer", "work", "Newer", &[])),
    ];
    assert_eq!(lines(&doc, &browsing("work"))[1..], ["Newer | no sessions", "▸ core | no sessions", "Older | no sessions"]);
}

#[test]
fn a_repo_s_count_pick_and_labels_cover_the_same_workspaces() {
    let doc = doc();
    let mut t = tallies();
    // An archived workspace's session stays out of its active repo's count, recency and pick.
    t.workspaces.entry("old".into()).or_default().add(NOW - MINUTE_MS, Status::Idle);
    t.all += 1;
    let (folds, places) = (Folds::default(), Places::default());
    let scope = Scope {
        space: None,
        query: "",
        archived: false,
        picked: None,
        folds: &folds,
        places: &places,
        now_ms: NOW,
        counts: Counts::Sessions,
    };
    let rows = picker_rows(&doc, &t, scope);
    assert_eq!(rows[0].when.as_deref(), Some("9 sessions"), "All spaces excludes archived workspace sessions");
    for (repo, active, labelled_ids, count, when) in [
        ("claude-manager", &["uuid", "sel"][..], &["uuid", "sel", "old"][..], "3 sessions", "2m"),
        ("wb", &["audit"], &["audit"], "1 session", "1d"),
        ("core", &["intg"], &["intg"], "1 session", "12m"),
    ] {
        let row = rows.iter().find(|r| r.label.name == repo).unwrap();
        let pick = row.pick.clone().unwrap();
        let session = crate::list::tests::row(1, "folder", None, ccm_domain::Provider::Claude, 0);
        let admitted = doc.workspaces.iter().filter(|w| pick.admits(&session, Place::Workspace(w), &doc)).map(|w| w.id.as_str());
        assert_eq!(admitted.collect::<Vec<_>>(), active, "{repo}");
        let labelled = doc.workspaces.iter().filter(|w| workspace_label(&doc, w, None).prefix.as_deref() == Some(repo));
        assert_eq!(labelled.map(|w| w.id.as_str()).collect::<Vec<_>>(), labelled_ids, "{repo}");
        assert_eq!(row.count.as_deref(), Some(count), "{repo}");
        assert_eq!(row.when.as_deref(), Some(when), "{repo}");
    }
}

#[test]
fn a_browsed_space_drops_its_name_and_lists_only_the_folders_under_it() {
    let folds = Folds { repos: [("cm".to_owned(), false), ("wb".to_owned(), true)].into(), other: true, ..Folds::default() };
    assert_eq!(
        lines(&doc(), &Show { folds, ..browsing("home") }),
        [
            "All of Home | 6 sessions",
            "▸ claude-manager | 3 sessions, 2m",
            "Shared Hooks | 3h",
            "Rune Virtualizer | 4h",
            "▾ wb | 1 session, 1d",
            "  New workspace | 1d",
            "New workspace | no sessions",
            "▾ Other | 1 unregistered folder, 3d",
            "  claude-manager/worktrees/x | 3d",
        ]
    );
}

#[test]
fn archived_projects_come_back_in_place_after_the_active_ones() {
    let mut doc = doc();
    doc.repos.push(RepoRecord { archived_at_ms: Some(NOW - DAY_MS), ..repo("tauri", "home", "legacy-tauri") });
    let shown = lines(&doc, &Show { archived: true, picked: Some("cm"), ..browsing("home") });
    assert_eq!(
        shown[1..9],
        [
            "▾ claude-manager | 3 sessions, 2m",
            "  UUID Projects | 2m",
            "  Selector | 1h",
            "  Old Todo | archived 3w",
            "Shared Hooks | 3h",
            "Rune Virtualizer | 4h",
            "▸ wb | 1 session, 1d",
            "New workspace | no sessions",
        ]
    );
}

/// `doc` with `n` more repos in Home and no workspace in any, the last of them archived.
fn crowded(n: usize) -> ProjectsDoc {
    let mut doc = doc();
    for at in 0..n {
        let archived_at_ms = (at + 1 == n).then_some(NOW - DAY_MS);
        doc.repos.push(RepoRecord { archived_at_ms, ..repo(&format!("x{at}"), "home", ["zeta", "Alpha", "mid", "beta"][at]) });
    }
    doc
}

#[test]
fn three_or_more_repos_without_workspaces_fold_under_one_row() {
    // What follows the workspaces and the repos with one.
    let projects = |doc: &ProjectsDoc, show: Show| -> Vec<String> {
        let shown = lines(doc, &show);
        let from = shown.iter().position(|l| l.starts_with("New workspace")).unwrap_or_default();
        shown[from + 1..].iter().take_while(|l| !l.contains("Other")).cloned().collect()
    };
    let folds = |open: &[&str]| Folds {
        repos: [("cm".to_owned(), false)].into(),
        more: open.iter().map(|s| ((*s).to_owned(), true)).collect(),
        ..Folds::default()
    };
    let shown = |archived, open: &[&str]| Show { archived, folds: folds(open), ..browsing("home") };
    assert_eq!(projects(&crowded(3), shown(false, &[])), ["zeta | no sessions", "Alpha | no sessions"], "two stay");
    assert_eq!(projects(&crowded(4), shown(false, &[])), ["▸ 3 more repos | "]);
    assert_eq!(
        projects(&crowded(4), shown(false, &["home"])),
        ["▾ 3 more repos | ", "  Alpha | ", "  mid | ", "  zeta | "],
        "by name, with nothing said of sessions"
    );
    assert_eq!(projects(&crowded(4), shown(false, &["work"])), ["▸ 3 more repos | "], "each space folds alone");
    assert_eq!(
        projects(&crowded(4), shown(true, &["home"])),
        ["▾ 4 more repos | ", "  Alpha | ", "  mid | ", "  zeta | ", "  beta | archived 1d"],
        "the archived join last"
    );

    let mut one = crowded(4);
    one.workspaces.push(under("x0", "first", "home", "First"));
    let left = projects(&one, shown(false, &[]));
    assert_eq!(left, ["Alpha | no sessions", "mid | no sessions"], "its first workspace takes a repo out: two are left");
    let mut open = crowded(4);
    open.workspaces.push(workspace("pair", "home", "Pair", &["x0"]));
    assert!(projects(&open, shown(false, &[])).contains(&"▸ 3 more repos | ".into()), "one only open somewhere stays idle");
    let mut bare = crowded(4);
    bare.workspaces.clear();
    assert_eq!(projects(&bare, shown(false, &[]))[0], "▸ 5 repos | ", "nothing to be more than");
    bare.workspaces.push(workspace("loose", "home", "Loose", &[]));
    assert_eq!(projects(&bare, shown(false, &[]))[..2], ["Loose | no sessions", "▸ 5 more repos | "]);
    let (folds, places) = (Folds::default(), Places::default());
    let scope = Scope {
        space: None,
        query: "",
        archived: false,
        picked: None,
        folds: &folds,
        places: &places,
        now_ms: NOW,
        counts: Counts::Sessions,
    };
    let quiet: Vec<String> = picker_rows(&crowded(3), &tallies(), scope).into_iter().filter(|r| r.idle).map(|r| r.label.name).collect();
    assert_eq!(quiet, ["zeta", "Alpha"], "only a repo with nothing to show is muted");
    assert_eq!(lines(&crowded(4), &searching("mid")), ["mid | no sessions"], "a search stays flat");
}

#[test]
fn the_fold_of_repos_opens_by_itself_around_the_pick() {
    let picked = ProjectPick::Project("x1".into());
    let places = Places::default();
    let rows = |folds: &Folds| {
        let scope = Scope {
            space: None,
            query: "",
            archived: false,
            picked: Some(&picked),
            folds,
            places: &places,
            now_ms: NOW,
            counts: Counts::Sessions,
        };
        picker_rows(&crowded(4), &tallies(), scope)
    };
    let open = rows(&Folds::default());
    assert!(open.iter().any(|r| r.kind == RowKind::MoreRepos && r.open == Some(true)));
    assert!(open.iter().any(|r| r.checked && r.child && r.label.name == "Alpha"));
    let shut = rows(&Folds { more: [("home".to_owned(), false)].into(), ..Folds::default() });
    assert!(shut.iter().any(|r| r.kind == RowKind::MoreRepos && r.open == Some(false)), "and still closes by hand");
}

/// `doc` with claude-manager archived a day ago, its workspaces left active.
fn without_cm() -> ProjectsDoc {
    let mut doc = doc();
    let cm = doc.repos.iter().position(|r| r.id == "cm").unwrap();
    doc.repos[cm].archived_at_ms = Some(NOW - DAY_MS);
    doc
}

#[test]
fn an_archived_repo_takes_the_workspaces_linked_to_it_and_leaves_those_that_only_have_it_open() {
    let doc = without_cm();
    assert_eq!(lines(&doc, &Show::default())[0], "All spaces | 6 sessions");
    let shown = lines(&doc, &browsing("home"));
    assert_eq!(shown[..4], ["All of Home | 3 sessions", "Shared Hooks | 3h", "Rune Virtualizer | 4h", "▸ wb | 1 session, 1d"]);
    assert!(!shown.iter().any(|l| l.contains("UUID") || l.contains("Selector")), "{shown:#?}");

    let folds = Folds { repos: [("cm".to_owned(), true)].into(), ..Folds::default() };
    let all = Show { archived: true, folds, ..browsing("home") };
    let shown = lines(&doc, &all);
    let cm = ["▾ claude-manager | archived 1d", "  UUID Projects | 2m", "  Selector | 1h", "  Old Todo | archived 3w"];
    let at = shown.iter().position(|l| l == cm[0]).unwrap();
    assert_eq!(shown[at..at + 4], cm, "each is listed once: {shown:#?}");
    assert_eq!(shown[at - 1], "New workspace | no sessions", "after the active ones");

    let places = Places::default();
    let scope = Scope {
        space: None,
        query: "",
        archived: true,
        picked: None,
        folds: &all.folds,
        places: &places,
        now_ms: NOW,
        counts: Counts::Sessions,
    };
    let rows = picker_rows(&doc, &tallies(), scope);
    let dim = |name: &str| rows.iter().find(|r| r.label.name == name).map(|r| r.archived);
    assert_eq!((dim("UUID Projects"), dim("wb"), dim("Shared Hooks")), (Some(true), Some(false), Some(false)));
}

#[test]
fn the_pick_is_checked_and_its_repo_or_folder_list_opens() {
    let picked = |pick: ProjectPick| {
        let (folds, places) = (Folds::default(), Places::default());
        let scope = Scope {
            space: None,
            query: "",
            archived: false,
            picked: Some(&pick),
            folds: &folds,
            places: &places,
            now_ms: NOW,
            counts: Counts::Sessions,
        };
        let rows = picker_rows(&doc(), &tallies(), scope);
        rows.into_iter().filter(|r| r.checked).map(|r| (r.label.text(), r.child)).collect::<Vec<_>>()
    };
    let row = |label: &str, child: bool| vec![(label.to_owned(), child)];
    assert_eq!(picked(ProjectPick::Project("audit".into())), row("New workspace", true), "under a repo closed until then");
    assert_eq!(picked(ProjectPick::Project("both".into())), row("Shared Hooks", false));
    assert_eq!(picked(ProjectPick::Dir(Folder::local("/tmp/bench"))), row("/tmp/bench", true));
    assert_eq!(picked(ProjectPick::Other { space: None }), row("Other", false));
    assert_eq!(picked(ProjectPick::Space("home".into())), [], "All of Home shows only when browsed");
}

#[test]
fn equal_recency_puts_the_newest_made_first() {
    let mut doc = doc();
    doc.workspaces.push(WorkspaceRecord { created_at_ms: NOW, ..workspace("later", "home", "Later", &[]) });
    let shown = lines(&doc, &browsing("home"));
    let at = |name: &str| shown.iter().position(|l| l.starts_with(name));
    assert!(at("Rune") < at("Later") && at("Later") < at("New workspace"), "{shown:#?}");
}

#[test]
fn a_label_says_what_places_it_and_drops_what_the_filter_says() {
    let doc = doc();
    let label = |id: &str, filter: Option<ProjectPick>| {
        let w = doc.workspace(id).unwrap_or_else(|| panic!("{id}"));
        let label = workspace_label(&doc, w, filter.as_ref());
        (label.text(), label.untitled)
    };
    let project = |id: &str| Some(ProjectPick::Project(id.into()));
    let space = |name: &str| Some(ProjectPick::Space(name.into()));
    assert_eq!(label("uuid", None), ("claude-manager · UUID Projects".into(), false), "the knowledge base beside its repo goes unsaid");
    assert_eq!(label("audit", None), ("wb · New workspace".into(), true));
    assert_eq!(label("rune", None), ("Rune Virtualizer".into(), false));
    assert_eq!(label("both", None), ("Shared Hooks".into(), false), "open repos place nothing");
    assert_eq!(label("slow", None), ("Checkout timeout".into(), false), "one open repo is no link");
    assert_eq!(label("fresh", None), ("Home · New workspace".into(), true));

    assert_eq!(label("fresh", space("home")).0, "New workspace");
    assert_eq!(label("fresh", space("work")).0, "Home · New workspace");
    assert_eq!(label("uuid", space("home")).0, "claude-manager · UUID Projects", "a space's filter keeps the repo");
    assert_eq!(label("uuid", project("cm")).0, "UUID Projects");
    assert_eq!(label("uuid", project("sel")).0, "UUID Projects", "a sibling's filter says the repo too");
    assert_eq!(label("uuid", project("wb")).0, "claude-manager · UUID Projects");
}

#[test]
fn a_row_shows_the_most_pressing_status_and_never_an_unread_or_idle_one() {
    let mut tally = Tally::default();
    for status in [Status::Idle, Status::Unread] {
        tally.add(1, status);
    }
    assert_eq!((tally.sessions, tally.status), (2, None));
    for (status, shown) in [
        (Status::Background, Status::Background),
        (Status::Running, Status::Running),
        (Status::Waiting, Status::Waiting),
        (Status::Running, Status::Waiting),
    ] {
        tally.add(1, status);
        assert_eq!(tally.status, Some(shown));
    }
}

#[test]
fn a_match_keeps_to_whole_characters_in_any_case() {
    assert_eq!(find("Café ÉCLAIR", "écl"), Some(6..10));
    assert_eq!(find("abc", "abcd"), None);
    assert_eq!(find("abc", "c"), Some(2..3));
}

#[test]
fn a_worker_lights_where_it_runs_and_is_counted_nowhere() {
    let doc = doc();
    let mut t = tallies();
    let (all, before) = (t.all, t.workspaces["audit"]);
    let ran = |cwd: &str| crate::list::tests::row(1, "x", Some(cwd), ccm_domain::Provider::Claude, 0);
    let audit = doc.workspaces.iter().find(|w| w.id == "audit").unwrap();
    t.add_worker(&ran("/home/w/audit"), Place::Workspace(audit), Status::Running);
    assert_eq!(t.workspaces["audit"], Tally { status: Some(Status::Running), ..before });
    let fresh = doc.workspaces.iter().find(|w| w.id == "fresh").unwrap();
    t.add_worker(&ran("/home/w/fresh"), Place::Workspace(fresh), Status::Waiting);
    assert_eq!(t.workspaces["fresh"], Tally { status: Some(Status::Waiting), ..Tally::default() }, "no session, no time");
    t.add_worker(&ran("/tmp/bench"), Place::Stray, Status::Background);
    assert_eq!(t.strays[&Folder::local("/tmp/bench")].status, Some(Status::Background));
    t.add_worker(&ran("/tmp/only-workers"), Place::Stray, Status::Running);
    assert!(!t.strays.contains_key(&Folder::local("/tmp/only-workers")), "a folder only workers ran in is no row");
    assert_eq!(t.all, all);
}
