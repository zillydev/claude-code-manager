use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::backend::wire::{WireCommand, WireEvent};
use crate::{Command, Event};

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) -> Value {
    let json = serde_json::to_value(value).unwrap_or_else(|e| panic!("{value:?}: {e}"));
    assert_eq!(&serde_json::from_value::<T>(json.clone()).unwrap_or_else(|e| panic!("{json}: {e}")), value);
    json
}

pub(crate) fn record(id: &str, space: &str, path: &str, repos: &[&str]) -> WorkspaceRecord {
    WorkspaceRecord {
        former_paths: Vec::new(),
        kind: "sample".into(),
        id: id.into(),
        space: space.into(),
        name: id.into(),
        path: path.into(),
        aliases: vec![],
        created_at_ms: 0,
        archived_at_ms: None,
        linked_repo: None,
        automation: false,
        repos: repos.iter().map(|r| WorkspaceRepo { repo: (*r).into(), dir: (*r).into(), branch: None }).collect(),
        landed_repos: vec![],
    }
}
/// `w` listed under `repo`.
pub(crate) fn under(repo: &str, w: WorkspaceRecord) -> WorkspaceRecord {
    WorkspaceRecord { linked_repo: Some(repo.into()), ..w }
}
pub(crate) fn repo(id: &str, path: &str) -> RepoRecord {
    RepoRecord {
        id: id.into(),
        space: "dev".into(),
        name: id.into(),
        path: path.into(),
        aliases: vec![],
        created_at_ms: 0,
        archived_at_ms: None,
        url: String::new(),
        github_id: None,
    }
}
pub(crate) fn space(name: &str, root: &str) -> SpaceView {
    let kind = |key: &str, by_repo| WorkspaceKind { key: key.into(), title: format!("{key}s"), by_repo, default: !by_repo };
    SpaceView {
        kinds: vec![kind("sample", true), kind("review", false)],
        name: name.into(),
        root: root.into(),
        harness: "h".into(),
        kb: Some("kb".into()),
        automation_kind: None,
    }
}
#[test]
fn every_action_and_outcome_survives_both_encodings() {
    let (project, name) = ("id".to_owned(), "Name".to_owned());
    let actions = [
        ProjectAction::CreateWorkspace {
            space: "dev".into(),
            repo: None,
            kind: Some("one".into()),
            automation: true,
            creation: Some("c".into()),
        },
        ProjectAction::SetKind { workspace: project.clone(), kind: "two".into() },
        ProjectAction::SetLinkedRepo { workspace: project.clone(), repo: Some(name.clone()) },
        ProjectAction::SetLinkedRepo { workspace: project.clone(), repo: None },
        ProjectAction::Rename { workspace: project.clone(), name: name.clone() },
        ProjectAction::AddAlias { workspace: project.clone(), alias: name.clone() },
        ProjectAction::RemoveAlias { workspace: project.clone(), alias: name.clone() },
        ProjectAction::CheckArchive { workspace: project.clone() },
        ProjectAction::Archive { workspace: project.clone(), force: false, pause: true },
        ProjectAction::Unarchive { workspace: project.clone() },
        ProjectAction::SetRepoArchived { repo: project.clone(), archived: true },
    ];
    for action in actions {
        let command = Command::Projects(ProjectsCommand::Act { ask: 7, action });
        let json = round_trip(&command);
        assert_eq!((&json["cmd"], &json["op"], &json["ask"]), (&json!("projects"), &json!("act"), &json!(7)));
        round_trip(&WireCommand(command));
    }
    round_trip(&Command::Projects(ProjectsCommand::Load));
    // An older daemon reads what it always did, unless asked for something only a newer one does.
    let plain = serde_json::to_value(ProjectAction::Archive { workspace: "id".into(), force: true, pause: false });
    assert_eq!(plain.unwrap_or_default(), json!({"act": "archive", "workspace": "id", "force": true}));
    let older = json!({"act": "create_workspace", "kind": null, "space": "dev", "repo": null});
    let read = ProjectAction::CreateWorkspace { kind: None, space: "dev".into(), repo: None, automation: false, creation: None };
    assert_eq!(serde_json::from_value::<ProjectAction>(older).ok(), Some(read));

    let outcomes = [
        ProjectActionOutcome::Prepared { workspace: WorkspacePrep { id: project, path: "/w/id".into() } },
        ProjectActionOutcome::Done,
        ProjectActionOutcome::AutomationEnabled,
        ProjectActionOutcome::ArchiveBlocked {
            blockers: vec![
                ArchiveBlocker { held: Held::Scoped, id: "a1b2c3".into(), title: "Fix it".into() },
                ArchiveBlocker {
                    held: Held::Claimed { repo: None, session: Some("s".into()) },
                    id: "abc123".into(),
                    title: "Investigate".into(),
                },
            ],
        },
        ProjectActionOutcome::UnsafeCopies {
            blockers: vec![CopyBlocker { repo: "app".into(), folder: "/w/id/worktrees/app".into(), reason: "uncommitted changes".into() }],
        },
        ProjectActionOutcome::Restored { warnings: vec!["branch x is gone".into()] },
        ProjectActionOutcome::AliasTaken { alias: "x".into(), owner: "id".into(), owner_name: name },
        ProjectActionOutcome::Failed { error: "no".into() },
    ];
    for outcome in outcomes {
        let event = Event::ProjectAction { ask: u64::MAX, outcome };
        assert_eq!(round_trip(&event)["event"], "project_action");
        round_trip(&WireEvent(event));
    }
}

#[test]
fn work_starts_as_any_type_but_the_automations_and_an_older_daemon_names_none() {
    let marked = SpaceView { automation_kind: Some("review".into()), ..space("dev", "/dev") };
    let keys = |s: &SpaceView| s.work_kinds().map(|k| k.key.clone()).collect::<Vec<_>>();
    assert_eq!((keys(&space("dev", "/dev")), keys(&marked)), (vec!["sample".to_owned(), "review".to_owned()], vec!["sample".to_owned()]));
    let mut wire = serde_json::to_value(&marked).unwrap_or_default();
    assert_eq!(wire["automation_kind"], "review");
    wire.as_object_mut().map(|fields| fields.remove("automation_kind"));
    assert_eq!(serde_json::from_value::<SpaceView>(wire).ok(), Some(space("dev", "/dev")));
}

#[test]
fn registry_round_trip_and_visibility() {
    let mut doc = ProjectsDoc {
        spaces: vec![space("dev", "/dev"), space("sub", "/dev/sub")],
        repos: vec![repo("kb", "/dev/repos/kb"), repo("a", "/dev/repos/a"), repo("b", "/dev/repos/b")],
        workspaces: vec![under("a", record("one", "dev", "/dev/w/1", &["kb", "a", "b"])), record("alone", "dev", "/dev/w/2", &["a"])],
        error: None,
    };
    for r in &mut doc.repos {
        r.archived_at_ms = Some(1);
    }
    assert!(doc.tucked(&doc.workspaces[0]));
    assert!(!doc.tucked(&doc.workspaces[1]));
    assert_eq!(doc.repo_of(&doc.workspaces[0]).map(|r| r.id.as_str()), Some("a"), "whatever else it has open");
    assert_eq!(doc.repo_of(&doc.workspaces[1]), None, "an open repo is no link");
    for gone in ["kb", "missing"] {
        assert_eq!(doc.repo_of(&under(gone, doc.workspaces[0].clone())), None, "{gone}");
    }
    doc.workspaces[0].former_paths = vec!["/old/missing".into(), "/dev".into()];
    assert_eq!(doc.place("/old/missing/src"), Place::Workspace(&doc.workspaces[0]));
    assert_eq!(doc.place("/dev/w/2/src"), Place::Workspace(&doc.workspaces[1]));
    assert!(doc.owner("/old/missing2").is_none());
    doc.workspaces[0].former_paths.pop();
    for kind in ["review", "gone"] {
        let other = WorkspaceRecord { kind: kind.into(), ..doc.workspaces[0].clone() };
        assert_eq!((doc.repo_of(&other), doc.tucked(&other)), (None, false), "{kind} is not grouped by repo");
    }
    for kind in ["review", "gone"] {
        let made = |linked: &str| {
            let w = WorkspaceRecord { kind: kind.into(), automation: true, ..doc.workspaces[0].clone() };
            doc.repo_of(&under(linked, w)).map(|r| r.id.as_str())
        };
        assert_eq!((made("a"), made("kb")), (Some("a"), None), "an automation is listed under a repo, never the kb");
    }
    let started = |in_repo| doc.spaces[0].starting_kind(in_repo).map(|k| k.key.as_str());
    assert_eq!((started(true), started(false)), (Some("sample"), Some("review")));
    let mut ungrouped = doc.spaces[0].clone();
    ungrouped.kinds.retain(|k| !k.by_repo);
    assert_eq!((ungrouped.starting_kind(true), ungrouped.starting_kind(false).map(|k| k.key.as_str())), (None, Some("review")));
    assert!(doc.owner("/dev/w/10").is_none());
    let at = |cwd: &str| doc.repo_at(cwd).map(|r| r.id.as_str());
    assert_eq!((at("/dev/repos/a"), at("/dev/repos/a/src"), at("/dev/repos/kb/notes")), (Some("a"), None, Some("kb")));
    assert_eq!(doc.space_at("/dev/sub/path").map(|s| s.name.as_str()), Some("sub"));
    round_trip(&Event::Projects(doc));
}

#[test]
fn a_session_s_project_goes_by_its_label_aliases_and_repos_and_never_by_an_id() {
    let named = |w: WorkspaceRecord| WorkspaceRecord { name: "Retries".into(), aliases: vec!["pd1".into()], ..w };
    let doc = ProjectsDoc {
        spaces: vec![space("dev", "/dev")],
        repos: vec![
            repo("kb", "/dev/repos/kb"),
            RepoRecord { aliases: vec!["old-a".into()], ..repo("a", "/dev/repos/1") },
            repo("b", "/dev/repos/2"),
        ],
        workspaces: vec![
            named(under("a", record("w1", "dev", "/dev/w/1", &["kb", "a"]))),
            WorkspaceRecord { name: String::new(), kind: "code-review".into(), ..record("w2", "dev", "/dev/w/2", &[]) },
            under("a", record("w3", "dev", "/dev/w/3", &["b"])),
            WorkspaceRecord { landed_repos: vec!["kb".into(), "a".into(), "b".into()], ..record("w4", "dev", "/dev/w/4", &["b"]) },
        ],
        error: None,
    };
    let of = |cwd: &str| {
        let row = crate::appearance::testkit::row("s", Default::default());
        doc.goes_by(&SessionRow { cwd: Some(cwd.into()), project: "folder".into(), ..row })
    };
    assert_eq!(of("/dev/w/1/worktrees/a"), ["a · Retries", "pd1", "a", "old-a"], "the knowledge base is no repo of its");
    assert_eq!(of("/dev/w/2"), ["dev · New code review"], "placed as its label is");
    assert_eq!(of("/dev/w/3"), ["a · w3", "a", "old-a", "b"], "by the repo it is linked to and the one it has open");
    assert_eq!(of("/dev/w/4"), ["w4", "a", "old-a", "b"], "by a repo it landed, and once by one also open");
    let found: Vec<&str> = doc.found_by(&doc.workspaces[3]).map(|r| r.id.as_str()).collect();
    assert_eq!(found, ["a", "b"]);
    assert_eq!(of("/dev/repos/kb/folder"), ["kb", "folder"]);
    assert_eq!(of("/elsewhere"), ["folder"]);
    let main_copy =
        SessionRow { cwd: Some("/dev/repos/1".into()), project: "1".into(), ..crate::appearance::testkit::row("s", Default::default()) };
    assert_eq!(doc.goes_by(&main_copy), ["a", "old-a"], "its folder is an id");
    assert!(doc.named(&main_copy, "OLD") && doc.named(&main_copy, "1") && !doc.named(&main_copy, "b"));
}

#[test]
fn landed_repos_cross_the_wire_and_an_older_daemon_names_none() {
    let landed = WorkspaceRecord { landed_repos: vec!["a".into()], ..record("w1", "dev", "/dev/w/1", &[]) };
    let mut wire = round_trip(&landed);
    assert_eq!(wire["landed_repos"], json!(["a"]));
    wire.as_object_mut().map(|fields| fields.remove("landed_repos"));
    assert_eq!(serde_json::from_value::<WorkspaceRecord>(wire.clone()).ok(), Some(record("w1", "dev", "/dev/w/1", &[])));
    assert_eq!(round_trip(&record("w1", "dev", "/dev/w/1", &[])), wire, "none is not said");
}

#[test]
fn session_folders_ignore_ascii_case_but_have_one_owner() {
    let mut doc =
        ProjectsDoc { workspaces: vec![record("one", "dev", "/w/1", &[]), record("two", "dev", "/w/2", &[])], ..ProjectsDoc::default() };
    doc.workspaces[0].former_paths = vec!["/Old".into()];
    for path in ["/Old/sub", "/old/sub", "/W/1/sub"] {
        assert_eq!(doc.owner(path), Some(&doc.workspaces[0]), "{path}");
    }
    assert!(doc.owner("/older/sub").is_none());
    doc.workspaces[1].former_paths = vec!["/old".into()];
    assert!(doc.owner("/old/sub").is_none());
}
