//! Workspace changes and first-title naming through the desktop backend.
use std::path::{Path, PathBuf};

use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::projects::{
    ArchiveBlocker, ProjectAction, ProjectActionOutcome, ProjectsCommand, ProjectsDoc, WorkspacePrep, WorkspaceRecord,
};
use ccm_domain::{Command, Event, Provider};
use claude_code_manager_core::automations::{config::Snapshot, plan::SessionLink};
use claude_code_manager_core::registry::{RegistryStore, testkit};
use claude_code_manager_core::store::agy::testkit::{Fixture, SummaryFixture, write_summaries};
use claude_code_manager_core::todos::{Actor, NewTodo, Target, TodoStore};
use serde_json::json;
use uuid::Uuid;

use super::{Dirs, Rig};
use crate::cli::path;
use crate::store::{RICH, RICH_ID, append, line, user, write_session};

fn store(dirs: &Dirs) -> RegistryStore {
    RegistryStore::new(&dirs.config)
}

fn configure(dirs: &Dirs) {
    testkit::space(&store(dirs), "dev", &dirs.work).unwrap_or_else(|e| panic!("{e:#}"));
}
fn workspace(dirs: &Dirs, name: &str) -> (String, PathBuf) {
    let (id, w) = store(dirs).create("dev", name, &[]).unwrap_or_else(|e| panic!("{e:#}"));
    (id.to_string(), w.path)
}
fn rig() -> Rig {
    Rig::with(|dirs, config| {
        config.poll_interval = None;
        configure(dirs);
    })
}
impl Rig {
    fn projects_until(&mut self, what: &str, done: impl Fn(&ProjectsDoc) -> bool) -> ProjectsDoc {
        match self.until(what, |e| matches!(e, Event::Projects(doc) if done(doc))) {
            Event::Projects(doc) => doc,
            other => panic!("{other:?}"),
        }
    }

    fn act(&mut self, ask: u64, action: ProjectAction) {
        self.send(Command::Projects(ProjectsCommand::Act { ask, action }));
    }

    fn outcome(&mut self, asked: u64) -> ProjectActionOutcome {
        match self.until("the action's answer", |e| matches!(e, Event::ProjectAction { ask, .. } if *ask == asked)) {
            Event::ProjectAction { outcome, .. } => outcome,
            other => panic!("{other:?}"),
        }
    }

    fn create(&mut self, ask: u64) -> WorkspacePrep {
        self.act(ask, ProjectAction::CreateWorkspace { kind: None, space: "dev".into(), repo: None, automation: false, creation: None });
        self.prepared(ask)
    }

    fn prepared(&mut self, ask: u64) -> WorkspacePrep {
        match self.outcome(ask) {
            ProjectActionOutcome::Prepared { workspace } => workspace,
            other => panic!("{other:?}"),
        }
    }

    fn documents(&mut self) -> usize {
        self.drain().iter().filter(|e| matches!(e, Event::Projects(_))).count()
    }
}

fn find<'a>(doc: &'a ProjectsDoc, id: &str) -> &'a WorkspaceRecord {
    doc.workspace(id).unwrap_or_else(|| panic!("no {id} in {doc:?}"))
}

fn named(doc: &ProjectsDoc, id: &str, name: &str) -> bool {
    doc.workspace(id).is_some_and(|p| p.name == name)
}

#[test]
fn the_poller_sends_outside_edits_once_and_names_a_broken_file_without_touching_it() {
    let mut rig = Rig::with(|_, config| config.poll_interval = None);
    let dirs = rig.dirs();
    rig.send(Command::Projects(ProjectsCommand::Load));
    rig.until("the empty registry", |e| *e == Event::Projects(ProjectsDoc::default()));
    let registry = dirs.config.join("registry.json");
    assert!(!registry.exists(), "reading makes no file");

    configure(&dirs);
    let (id, at) = workspace(&dirs, "Outside");
    rig.backend.poll_now();
    let doc = rig.projects_until("the edit another process made", |doc| !doc.workspaces.is_empty());
    let space = &doc.spaces[0];
    assert_eq!(space.name, "dev");
    assert_eq!(
        space.kinds.iter().map(|k| (k.key.as_str(), k.title.as_str(), k.default, k.by_repo)).collect::<Vec<_>>(),
        [("sample", "Samples", true, true), ("review", "Reviews", false, false)]
    );
    assert_eq!(find(&doc, &id).kind, "sample");
    assert_eq!(space.root, path(&dirs.work));
    assert_eq!(doc.repos[0].id, space.harness);
    let w = find(&doc, &id);
    assert_eq!((&w.path, w.name.as_str()), (&path(&at), "Outside"));
    assert!(w.created_at_ms > 0 && w.archived_at_ms.is_none());
    let sent = rig.documents();
    rig.backend.poll_now();
    assert_eq!(rig.documents(), sent);
    let good = std::fs::read(&registry).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&registry, "{").unwrap_or_else(|e| panic!("{e}"));
    rig.backend.poll_now();
    let broken = rig.projects_until("the broken file", |doc| doc.error.is_some());
    assert!(broken.workspaces.is_empty() && broken.error.is_some_and(|e| e.contains("registry.json")));
    rig.act(1, ProjectAction::CreateWorkspace { kind: None, space: "dev".into(), repo: None, automation: false, creation: None });
    assert!(matches!(rig.outcome(1), ProjectActionOutcome::Failed { error } if error.contains("registry.json")));
    assert_eq!(std::fs::read(&registry).unwrap_or_else(|e| panic!("{e}")), b"{", "never overwritten");

    std::fs::write(&registry, good).unwrap_or_else(|e| panic!("{e}"));
    rig.backend.poll_now();
    rig.projects_until("the repaired file", |doc| doc.error.is_none() && named(doc, &id, "Outside"));
    std::fs::remove_file(&registry).unwrap_or_else(|e| panic!("{e}"));
    rig.backend.poll_now();
    rig.until("the removed file", |e| *e == Event::Projects(ProjectsDoc::default()));
}

#[test]
fn each_action_stores_its_change_and_answers_its_own_ask() {
    let mut rig = rig();
    let dirs = rig.dirs();
    let (other, _) = workspace(&dirs, "Base");
    let made = rig.create(1);
    assert!(Path::new(&made.path).join("AGENTS.md").is_file());
    let id = made.id;
    let project = || id.clone();
    rig.rewind(0);
    rig.projects_until("the new workspace", |doc| named(doc, &id, ""));
    for (ask, name) in [(2, "First"), (3, "Second")] {
        rig.act(ask, ProjectAction::Rename { workspace: project(), name: name.into() });
        assert_eq!(rig.outcome(ask), ProjectActionOutcome::Done);
    }
    rig.act(4, ProjectAction::AddAlias { workspace: project(), alias: "extra".into() });
    assert_eq!(rig.outcome(4), ProjectActionOutcome::Done);
    let before = std::fs::read(dirs.config.join("registry.json")).unwrap_or_else(|e| panic!("{e}"));
    rig.act(5, ProjectAction::AddAlias { workspace: project(), alias: "BASE".into() });
    let taken = ProjectActionOutcome::AliasTaken { alias: "BASE".into(), owner: other.clone(), owner_name: "Base".into() };
    assert_eq!(rig.outcome(5), taken);
    assert_eq!(std::fs::read(dirs.config.join("registry.json")).unwrap_or_else(|e| panic!("{e}")), before);
    rig.act(6, ProjectAction::RemoveAlias { workspace: project(), alias: "extra".into() });
    assert_eq!(rig.outcome(6), ProjectActionOutcome::Done);

    let todo = |project: &str| {
        let target = Target::Workspace(project.parse().unwrap_or_else(|e| panic!("{e}")));
        let new = NewTodo {
            title: "Open",
            actor: Actor::default(),
            body: None,
            tags: &[],
            after: &[],
            attachments: &[],
            claim: false,
            target: Some(target),
            parent: None,
        };
        TodoStore::new(&dirs.config).add(new).unwrap_or_else(|e| panic!("{e:#}")).id
    };
    let blocker = ArchiveBlocker { held: ccm_domain::backend::projects::Held::Scoped, id: todo(&id), title: "Open".into() };

    let archive = |project: &str, force| ProjectAction::Archive { workspace: project.into(), force, pause: false };
    rig.act(7, archive(&id, false));
    assert_eq!(rig.outcome(7), ProjectActionOutcome::ArchiveBlocked { blockers: vec![blocker] });
    for (ask, action) in [(8, archive(&id, true)), (9, archive(&other, false))] {
        rig.act(ask, action);
        assert_eq!(rig.outcome(ask), ProjectActionOutcome::Done, "only open workspace todos block archive");
    }
    rig.act(10, ProjectAction::Unarchive { workspace: other.clone() });
    assert_eq!(rig.outcome(10), ProjectActionOutcome::Done);
    rig.send(Command::Projects(ProjectsCommand::Load));
    let doc = rig.projects_until("the registry asked for", |_| true);
    let stored = find(&doc, &id);
    assert_eq!((stored.name.as_str(), stored.aliases.as_slice()), ("Second", &["First".to_owned()][..]), "each old name stays an alias");
    assert!(stored.archived_at_ms.is_some() && find(&doc, &other).archived_at_ms.is_none());

    let repo = doc.repos[0].id.clone();
    for (ask, archived) in [(20, true), (21, false)] {
        rig.act(ask, ProjectAction::SetRepoArchived { repo: repo.clone(), archived });
        assert_eq!(rig.outcome(ask), ProjectActionOutcome::Done);
        let stored = store(&dirs).load().unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(stored.repos.values().all(|r| r.archived_at.is_some()), archived);
    }
    rig.act(22, ProjectAction::SetRepoArchived { repo: "dev-harness".into(), archived: true });
    assert_eq!(rig.outcome(22), ProjectActionOutcome::Failed { error: "unknown repo dev-harness".into() }, "a name is never looked up");

    // A name is no id: the registry could resolve it, but to a project the window never meant.
    for (ask, project) in [(11, "Base"), (12, "019a0000-0000-7000-8000-000000000000")] {
        rig.act(ask, ProjectAction::Unarchive { workspace: project.into() });
        assert!(matches!(rig.outcome(ask), ProjectActionOutcome::Failed { error } if error.contains("workspace")), "{project}");
    }
}
/// Holds the lock file `path` as another process at work does.
fn hold(path: &Path) -> std::fs::File {
    let file = std::fs::File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    file.lock().unwrap_or_else(|e| panic!("{e}"));
    file
}

#[test]
fn a_held_registry_stalls_no_other_command_and_one_workspace_s_edits_keep_their_order() {
    let mut rig = rig();
    let dirs = rig.dirs();
    let (id, _) = workspace(&dirs, "Start");
    let held = hold(&dirs.config.join("registry.json.lock"));
    let names: Vec<String> = (0..24).map(|n| format!("Name {n}")).collect();
    for (ask, name) in names.iter().enumerate() {
        rig.act(ask as u64, ProjectAction::Rename { workspace: id.clone(), name: name.clone() });
    }
    // The worker takes commands in order, so this answer comes only once it is past every rename.
    rig.send(Command::LoadSettings);
    rig.until("the settings, asked for behind the edits", |e| matches!(e, Event::Settings(_)));
    assert!(!rig.drain().iter().any(|e| matches!(e, Event::ProjectAction { .. })), "none could be stored yet");
    drop(held);
    for ask in 0..names.len() as u64 {
        assert_eq!(rig.outcome(ask), ProjectActionOutcome::Done);
    }
    let stored = store(&dirs).load().unwrap_or_else(|e| panic!("{e:#}"));
    let w = stored.workspaces.values().next().unwrap_or_else(|| panic!("no workspace"));
    assert_eq!(w.name, "Name 23");
    let old: Vec<&str> = std::iter::once("Start").chain(names[..23].iter().map(String::as_str)).collect();
    assert_eq!(w.aliases, old, "each rename kept the name just before it");
}

#[test]
fn kind_changes_wait_their_turn_off_worker() {
    let mut rig = rig();
    let dirs = rig.dirs();
    rig.act(
        1,
        ProjectAction::CreateWorkspace { space: "dev".into(), repo: None, kind: Some("review".into()), automation: false, creation: None },
    );
    let made = rig.prepared(1);
    let workspace = made.id;
    rig.act(2, ProjectAction::SetKind { workspace: workspace.clone(), kind: "sample".into() });
    assert_eq!(rig.outcome(2), ProjectActionOutcome::Done);
    let title = Path::new(&made.path).join("title");
    std::fs::remove_file(&title).unwrap();
    let held = hold(&dirs.config.join("registry.json.lock"));
    rig.act(3, ProjectAction::Rename { workspace: workspace.clone(), name: "During".into() });
    rig.act(4, ProjectAction::SetKind { workspace: workspace.clone(), kind: "review".into() });
    rig.act(5, ProjectAction::Rename { workspace: workspace.clone(), name: "After".into() });
    rig.send(Command::LoadSettings);
    rig.until("worker remains responsive", |e| matches!(e, Event::Settings(_)));
    drop(held);
    for ask in 3..=5 {
        assert_eq!(rig.outcome(ask), ProjectActionOutcome::Done);
    }
    assert_eq!(std::fs::read_to_string(title).unwrap(), "During");
    rig.act(6, ProjectAction::Archive { workspace, force: false, pause: false });
    assert_eq!(rig.outcome(6), ProjectActionOutcome::Done);
}

#[test]
fn one_workspace_s_slow_archive_holds_up_no_other_workspace() {
    let mut rig = rig();
    let dirs = rig.dirs();
    let ((slow, at), (quick, _)) = (workspace(&dirs, "Slow"), workspace(&dirs, "Quick"));
    let held = hold(&at.with_added_extension("lock"));
    rig.act(1, ProjectAction::Archive { workspace: slow.clone(), force: false, pause: false });
    rig.act(2, ProjectAction::Rename { workspace: slow, name: "Behind it".into() });
    rig.act(3, ProjectAction::Rename { workspace: quick, name: "Past it".into() });
    assert_eq!(rig.outcome(3), ProjectActionOutcome::Done);
    assert!(!rig.drain().iter().any(|e| matches!(e, Event::ProjectAction { ask: 1 | 2, .. })), "the slow one's rename waits its turn");
    drop(held);
    for ask in [1, 2] {
        assert_eq!(rig.outcome(ask), ProjectActionOutcome::Done);
    }
}

/// A Claude session's file in `cwd` holding `prompt`, under `n`'s id; its path.
fn claude_session(claude: &Path, n: u8, cwd: &Path, prompt: &str) -> PathBuf {
    let id = format!("dddddddd-4444-4444-8444-0000000000{n:02x}");
    let line = line(user(prompt), &id, n, None, 1).replace("/work/app", &path(cwd));
    write_session(claude, "-work", &id, &line)
}

#[test]
fn a_find_knows_a_session_s_workspace_by_name_and_alias_as_the_registry_has_them_now() {
    let mut rig = rig();
    let dirs = rig.dirs();
    let (retries, retries_at) = workspace(&dirs, "Webhook retries");
    let (_, other_at) = workspace(&dirs, "Checkout timeout");
    let (_, unnamed_at) = workspace(&dirs, "");
    let stray = dirs.work.join("scratch/bench");
    std::fs::create_dir_all(&stray).unwrap_or_else(|e| panic!("{e}"));
    for (n, at) in [(1, &retries_at), (2, &other_at), (3, &unnamed_at), (4, &stray)] {
        claude_session(&dirs.claude, n, at, "needle");
    }
    let found = |rig: &mut Rig, query: &str| -> Vec<u8> {
        rig.send(Command::GlobalFind { query: format!("in:{query} needle"), page: 0 });
        let Event::FindResults(page) = rig.until("the hits", |e| matches!(e, Event::FindResults(_))) else { panic!() };
        let mut found: Vec<u8> = page.hits.iter().map(|h| h.session.as_str().as_bytes()[35] - b'0').collect();
        found.sort_unstable();
        found
    };
    assert_eq!(found(&mut rig, "webhook"), [1]);
    assert_eq!(found(&mut rig, "\"checkout time\""), [2]);
    assert_eq!(found(&mut rig, "new"), [3], "what an untitled one goes by");
    assert_eq!(found(&mut rig, "bench"), [4], "a folder in no workspace");
    assert_eq!(found(&mut rig, &retries[..8]), [0u8; 0], "part of an id is no name");
    assert_eq!(found(&mut rig, &retries), [1], "a whole one is what another machine's list shows");
    rig.act(1, ProjectAction::Rename { workspace: retries.clone(), name: "Backoff".into() });
    assert_eq!(rig.outcome(1), ProjectActionOutcome::Done);
    assert_eq!((found(&mut rig, "backoff"), found(&mut rig, "webhook")), (vec![1], vec![1]), "the old name is an alias");
}

#[test]
fn a_title_generated_outside_the_app_names_its_workspace_and_a_prompt_never_does() {
    let mut rig = rig();
    let dirs = rig.dirs();
    let (claude, claude_at) = workspace(&dirs, "");
    let (agy, agy_at) = workspace(&dirs, "");
    let (prompted, prompted_at) = workspace(&dirs, "");
    let (manual, manual_at) = workspace(&dirs, "Mine");
    let (archived, archived_at) = workspace(&dirs, "");
    store(&dirs).archive(archived.parse().unwrap_or_else(|e| panic!("{e}")), false).unwrap_or_else(|e| panic!("{e:#}"));
    let sub = claude_at.join("src");
    std::fs::create_dir(&sub).unwrap_or_else(|e| panic!("{e}"));
    let titled = claude_session(&dirs.claude, 1, &sub, "Please fix the login");
    claude_session(&dirs.claude, 2, &prompted_at, "Only a prompt");
    let title = |text: &str| format!("{}\n", json!({"type": "ai-title", "aiTitle": text, "sessionId": "s"}));
    for (n, at) in [(3, &manual_at), (4, &archived_at)] {
        append(&claude_session(&dirs.claude, n, at, "Anything"), &title("Generated"));
    }
    rig.backend.poll_now();
    let doc = rig.projects_until("every workspace", |doc| doc.workspaces.len() == 5);
    assert!(named(&doc, &claude, "") && named(&doc, &prompted, ""), "a prompt names nothing");

    append(&titled, &title("Fix login flow"));
    rig.backend.poll_now();
    rig.projects_until("Claude's title", |doc| named(doc, &claude, "Fix login flow"));

    let cid = uuid::Uuid::new_v4();
    let root = ccm_core::real::agy_store(&dirs.agy_home);
    Fixture::new(&root, cid, &path(&agy_at)).user("hi there").write();
    rig.backend.poll_now();
    assert!(!store(&dirs).load().unwrap_or_else(|e| panic!("{e:#}")).workspaces.values().any(|p| p.name.contains("hi there")));
    write_summaries(&root, &[SummaryFixture { id: cid, title: "Greeting flow", workspace: "/elsewhere", ..Default::default() }]);
    std::fs::create_dir_all(root.join("annotations")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(root.join("annotations").join(format!("{cid}.pbtxt")), "title:\"Greeting flow\"\n").unwrap_or_else(|e| panic!("{e}"));
    rig.backend.poll_now();
    let doc = rig.projects_until("Agy's title", |doc| named(doc, &agy, "Greeting flow"));
    assert!(find(&doc, &agy).aliases.is_empty());
    assert!(named(&doc, &manual, "Mine") && named(&doc, &archived, "") && named(&doc, &prompted, ""));

    append(&titled, &title("A later title"));
    rig.act(1, ProjectAction::Rename { workspace: agy.clone(), name: "By hand".into() });
    assert_eq!(rig.outcome(1), ProjectActionOutcome::Done);
    rig.backend.poll_now();
    rig.send(Command::Projects(ProjectsCommand::Load));
    let doc = rig.projects_until("the registry asked for", |_| true);
    assert!(named(&doc, &claude, "Fix login flow") && named(&doc, &agy, "By hand"), "a name is never replaced: {doc:?}");
}

#[test]
fn a_live_agy_session_names_its_untitled_workspace_from_its_first_title() {
    let mut rig = rig();
    rig.window("main#1");
    rig.act(
        1,
        ProjectAction::CreateWorkspace { space: "dev".into(), repo: None, kind: Some("review".into()), automation: false, creation: None },
    );
    let made = rig.prepared(1);
    rig.send(Command::NewSession { cwd: made.path.clone(), ask: 2 });
    let Event::SessionCreated { session, .. } = rig.until("the new session", |e| matches!(e, Event::SessionCreated { .. })) else {
        panic!("expected SessionCreated")
    };
    rig.chat(&session, ChatCommand::SetProvider { provider: Provider::Agy });
    rig.prompt(&session, "Reply with exactly: ok");
    let doc = rig.projects_until("Agy's live title", |doc| named(doc, &made.id, "Ok Command Response"));
    let stored = find(&doc, &made.id);
    assert_eq!((stored.kind.as_str(), stored.aliases.as_slice()), ("review", &[][..]));
}

#[test]
fn failed_creation_returns_a_refusal_and_leaves_no_workspace() {
    let mut rig = rig();
    let dirs = rig.dirs();
    let store = store(&dirs);
    let reg = store.load().unwrap_or_else(|e| panic!("{e:#}"));
    let space = &reg.spaces["dev"];
    let template = space.repo_path(space.harness).join("kinds/sample/template");
    std::fs::rename(&template, template.with_file_name("missing")).unwrap_or_else(|e| panic!("{e}"));
    rig.act(1, ProjectAction::CreateWorkspace { kind: None, space: "dev".into(), repo: None, automation: false, creation: None });
    assert!(matches!(rig.outcome(1),ProjectActionOutcome::Failed{error} if error.contains("template")));
    assert!(store.load().unwrap_or_else(|e| panic!("{e:#}")).workspaces.is_empty());
    assert_eq!(std::fs::read_dir(space.root.join("w")).unwrap_or_else(|e| panic!("{e}")).count(), 0);
}

#[test]
fn first_repo_and_copy_blockers_reach_the_window() {
    let mut rig = Rig::with(|_, config| config.poll_interval = None);
    let dirs = rig.dirs();
    let source = dirs.bin.join("source");
    let remote = dirs.bin.join("starter.git");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&source)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(out.status.success(), "{args:?} {out:?}");
    };
    std::fs::create_dir_all(source.join("kinds/sample/template")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(
        source.join("space.toml"),
        "clone='local/{name}'\ngithub_account='test'\n[kinds.sample]\ntitle='Samples'\nby_repo=true\n[kinds.other]\ntitle='Others'\ndefault=true",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(source.join("kinds/sample/template/AGENTS.md"), "hello").unwrap_or_else(|e| panic!("{e}"));
    std::fs::create_dir_all(source.join("kinds/other/template")).unwrap();
    std::fs::write(source.join("kinds/other/template/AGENTS.md"), "other").unwrap();
    git(&["init", "-b", "main"]);
    git(&["add", "."]);
    git(&["-c", "user.name=test", "-c", "user.email=test@example.org", "commit", "-m", "seed"]);
    git(&["clone", "--bare", ".", &path(&remote)]);
    let store = store(&dirs);
    let space = store.add_space("dev", &dirs.work, &path(&remote)).unwrap_or_else(|e| panic!("{e:#}"));
    let action = || ProjectAction::CreateWorkspace {
        kind: None,
        space: "dev".into(),
        repo: Some(space.harness.to_string()),
        automation: false,
        creation: None,
    };
    rig.act(
        9,
        ProjectAction::CreateWorkspace {
            kind: Some("other".into()),
            space: "dev".into(),
            repo: Some(space.harness.to_string()),
            automation: false,
            creation: None,
        },
    );
    assert!(matches!(rig.outcome(9), ProjectActionOutcome::Failed { error } if error.contains("\"other\"") && error.contains("sample")));
    assert!(store.load().unwrap_or_else(|e| panic!("{e}")).workspaces.is_empty());
    let collision = space.repo_path(space.harness).join("kinds/sample/template/worktrees/starter");
    std::fs::create_dir_all(&collision).unwrap_or_else(|e| panic!("{e}"));
    rig.act(1, action());
    assert!(matches!(rig.outcome(1),ProjectActionOutcome::Failed{error} if error.contains("--as")));
    assert!(store.load().unwrap_or_else(|e| panic!("{e}")).workspaces.is_empty());
    assert_eq!(std::fs::read_dir(space.root.join("w")).unwrap_or_else(|e| panic!("{e}")).count(), 0);
    std::fs::remove_dir(collision).unwrap_or_else(|e| panic!("{e}"));
    rig.act(2, action());
    let made = rig.prepared(2);
    let checkout = Path::new(&made.path).join("worktrees/starter");
    let starter = space.harness.to_string();
    let linked = |doc: &ProjectsDoc| doc.workspace(&made.id).and_then(|w| w.linked_repo.clone());
    for (ask, repo) in [(6, None), (7, Some(starter.clone()))] {
        rig.act(ask, ProjectAction::SetLinkedRepo { workspace: made.id.clone(), repo: repo.clone() });
        rig.projects_until("the link", |doc| linked(doc) == repo);
        assert_eq!(rig.outcome(ask), ProjectActionOutcome::Done);
        assert!(checkout.is_dir(), "its checkout stays");
    }
    rig.act(8, ProjectAction::SetLinkedRepo { workspace: made.id.clone(), repo: Some("elsewhere".into()) });
    assert!(matches!(rig.outcome(8), ProjectActionOutcome::Failed { error } if error.contains("elsewhere")));
    std::fs::write(checkout.join("local"), "unfinished").unwrap_or_else(|e| panic!("{e}"));
    rig.act(3, ProjectAction::Archive { workspace: made.id.clone(), force: true, pause: false });
    let ProjectActionOutcome::UnsafeCopies { blockers } = rig.outcome(3) else { panic!("expected checkout blockers") };
    assert_eq!(blockers[0].folder, path(&checkout));
    assert_eq!(blockers[0].repo, "starter");
    assert!(blockers[0].reason.contains("uncommitted"));

    std::fs::remove_file(checkout.join("local")).unwrap_or_else(|e| panic!("{e}"));
    rig.act(4, ProjectAction::Archive { workspace: made.id.clone(), force: false, pause: false });
    assert_eq!(rig.outcome(4), ProjectActionOutcome::Done);
    assert!(!checkout.exists());
    rig.act(5, ProjectAction::Unarchive { workspace: made.id });
    let ProjectActionOutcome::Restored { warnings } = rig.outcome(5) else { panic!("expected the unused branch to be gone") };
    assert!(warnings.iter().any(|w| w.contains("ccm repo add starter")), "{warnings:?}");
}

#[test]
fn an_automations_sessions_are_marked_as_its_workspace_and_its_links_change() {
    let mut rig = Rig::with(|dirs, config| {
        config.poll_interval = None;
        configure(dirs);
        write_session(&dirs.claude, "-work-app", RICH_ID, RICH);
    });
    let db = store(&rig.dirs()).automations();
    rig.act(1, ProjectAction::CreateWorkspace { kind: None, space: "dev".into(), repo: None, automation: true, creation: None });
    let made = rig.prepared(1);
    let id = Uuid::parse_str(&made.id).unwrap();
    rig.send(Command::Projects(ProjectsCommand::Load));
    rig.projects_until("the automation", |doc| doc.workspaces.iter().any(|w| w.id == made.id && w.automation));
    let config = Snapshot::parse("command=['true']", Default::default()).unwrap();
    db.apply(id, config, 0).unwrap();
    let run = Uuid::from_u128(7);
    db.claim_manual(id, run).unwrap();
    let marked = |rig: &mut Rig, what: &str, wanted: Option<&str>| {
        rig.backend.poll_now();
        rig.sessions_until(what, |rows| {
            let row = rows.iter().find(|r| r.id.as_str() == RICH_ID);
            row.is_some_and(|r| r.automation.as_ref().and_then(|a| a.run.as_ref()).map(|r| r.id.as_str()) == wanted)
        });
    };
    let link = |session: &str, canonical: Option<&str>| {
        let link =
            SessionLink { session: session.into(), canonical_id: canonical.map(str::to_owned), attempt: 1, extra: Default::default() };
        db.transition(id, |r| {
            r.active.as_mut().unwrap().sessions = vec![link];
            Ok(())
        })
        .unwrap();
    };
    link(RICH_ID, None);
    marked(&mut rig, "the linked session", Some(&run.to_string()));
    link("minted", None);
    marked(&mut rig, "the link gone", None);
    link("minted", Some(RICH_ID));
    marked(&mut rig, "the link under its new id", Some(&run.to_string()));
}

#[test]
fn direct_todo_writes_publish_before_ack_and_archive_releases_claims() {
    use ccm_domain::backend::todos::*;
    let mut rig = rig();
    let (owner, _) = workspace(&rig.dirs(), "Owner");
    let actor = TodoDoneBy { workspace: Some(owner.clone()), session: Some("runner".into()) };
    rig.send(Command::LoadTodos);
    rig.until("initial todos", |e| matches!(e,Event::Todos(doc) if doc.items.is_empty()));
    let mutate = |rig: &mut Rig, ask, command| {
        rig.send(Command::Todo { ask, actor: actor.clone(), command: Box::new(command) });
        let Event::Todos(doc) = rig.until("snapshot before result", |e| matches!(e, Event::Todos(_) | Event::TodoResult { .. })) else {
            panic!("answer before snapshot")
        };
        let Event::TodoResult { outcome, .. } = rig.until("numbered reply", |e| matches!(e,Event::TodoResult{ask:n,..} if *n==ask)) else {
            panic!()
        };
        (doc.items[0].clone(), outcome)
    };
    let (initial, _) = mutate(
        &mut rig,
        1,
        TodoCommand::Add {
            parent: None,
            scope: TodoScope::Space("dev".into()),
            title: "Collect receipts".into(),
            body: None,
            tags: vec![],
            after: vec![],
            claim: true,
        },
    );
    let id = || initial.id.clone();
    let (done, saved) = mutate(&mut rig, 2, TodoCommand::Done { id: id(), revision: initial.revision.clone() });
    assert_eq!(done.done_by, Some(actor.clone()));
    let TodoOutcome::Saved { receipt: Some(receipt), .. } = saved else { panic!("{saved:?}") };
    let bytes = vec![0, 1, 2, 255];
    let (attached, _) = mutate(&mut rig, 3, TodoCommand::AttachBytes { id: id(), name: "data.bin".into(), bytes: bytes.clone() });
    let name = attached.attachments[0].name.clone();
    let (_, file) = mutate(&mut rig, 4, TodoCommand::ReadAttachment { id: id(), name: name.clone() });
    assert_eq!(file, TodoOutcome::Attachment { id: id(), name, bytes });
    let (open, _) = mutate(&mut rig, 5, TodoCommand::Undo(receipt));
    assert_eq!(open.claimed_by, initial.claimed_by);
    assert_eq!(open.attachments, attached.attachments);
    let (_, refusal) = mutate(&mut rig, 6, TodoCommand::Claim { id: id(), base: None, force: true });
    assert!(matches!(refusal,TodoOutcome::Conflict{current} if *current==open));
    rig.act(7, ProjectAction::Archive { workspace: owner, force: true, pause: false });
    rig.until("claim release before archive success", |e| matches!(e,Event::Todos(d) if d.items[0].claimed_by.is_none()));
    assert_eq!(rig.outcome(7), ProjectActionOutcome::Done);
}
