use super::*;
use crate::LineageRefs;
use crate::appearance::testkit::row;
use crate::backend::projects::tests::{record, repo, space, under};

const HOME: Option<&str> = Some("/Users/me");

fn remote(label: &str) -> MachineId {
    MachineId::Remote(format!("id-{label}"))
}

fn at(id: &str, machine: MachineId, cwd: Option<&str>) -> SessionRow {
    SessionRow { machine, cwd: cwd.map(str::to_owned), ..row(id, LineageRefs::default()) }
}

#[test]
fn every_pick_reads_back_from_its_setting_and_an_old_label_still_does() {
    let places = Places {
        homes: [(MachineId::Local, "/Users/me".to_owned()), (remote("lab"), "/home/z".to_owned())].into(),
        labels: [(remote("lab"), "lab".to_owned()), (remote("lab:2"), "lab:2".to_owned())].into(),
    };
    for (setting, pick) in [
        ("space:personal", ProjectPick::Space("personal".into())),
        ("project:019a-b", ProjectPick::Project("019a-b".into())),
        ("other", ProjectPick::Other { space: None }),
        ("other:acme", ProjectPick::Other { space: Some("acme".into()) }),
        ("dir:/srv/a:b", ProjectPick::Dir(Folder::local("/srv/a:b"))),
        ("dir@lab:2:/srv/web", ProjectPick::Dir(Folder { machine: remote("lab:2"), path: "/srv/web".into() })),
        ("name:my: web", ProjectPick::Name("my: web".into())),
    ] {
        assert_eq!(ProjectPick::parse(setting, &places), Some(pick.clone()), "{setting}");
        assert_eq!(pick.setting(&places), setting);
    }
    let dir = |setting: &str| match ProjectPick::parse(setting, &places) {
        Some(ProjectPick::Dir(folder)) => folder.path,
        other => panic!("{setting}: {other:?}"),
    };
    assert_eq!((dir("dir:~/web"), dir("dir@lab:~/web")), ("/Users/me/web".into(), "/home/z/web".into()));
    for none in ["", "web", "name:", "space: ", "project:", "other:", "others", "dir:", "dir@lab:", "dir@gone:/x", "path:/x"] {
        assert_eq!(ProjectPick::parse(none, &places), None, "{none:?}");
    }
}

#[test]
fn registry_picks_admit_workspace_sessions_and_never_a_repos_or_a_knowledge_bases() {
    let doc = ProjectsDoc {
        spaces: vec![space("dev", "/dev"), space("alt", "/alt")],
        repos: vec![repo("repo", "/dev/repos/app"), repo("kb", "/dev/kb")],
        workspaces: vec![
            under("repo", record("child", "dev", "/dev/w/1", &[])),
            record("alone", "dev", "/dev/w/2", &["repo"]),
            record("other", "alt", "/alt/w/3", &[]),
        ],
        error: None,
    };
    let rows = [
        at("repo", MachineId::Local, Some("/dev/repos/app")),
        at("child", MachineId::Local, Some("/dev/w/1/src")),
        at("alone", MachineId::Local, Some("/dev/w/2")),
        at("kb", MachineId::Local, Some("/dev/kb")),
        at("other", MachineId::Local, Some("/alt/w/3")),
        at("kb-deep", MachineId::Local, Some("/dev/kb/notes")),
        at("worktree", MachineId::Local, Some("/dev/repos/app/worktrees/x")),
        at("stray", MachineId::Local, Some("/dev/scratch")),
        at("away", MachineId::Local, Some("/tmp")),
        at("remote", remote("lab"), Some("/dev/w/1")),
        at("nowhere", MachineId::Local, None),
    ];
    let shown =
        |pick: ProjectPick| -> Vec<&str> { rows.iter().filter(|r| pick.admits(r, doc.place_of(r), &doc)).map(|r| r.id.as_str()).collect() };
    let project = |id: &str| ProjectPick::Project(id.into());
    assert_eq!(shown(ProjectPick::Space("dev".into())), ["child", "alone"]);
    assert_eq!(shown(project("repo")), ["child"], "a repo shows the workspaces under it, not itself nor one that has it open");
    assert_eq!(shown(project("child")), ["child"]);
    assert!(shown(project("gone")).is_empty());
    assert_eq!(shown(ProjectPick::Other { space: None }), ["worktree", "stray", "away", "remote", "nowhere"]);
    assert_eq!(shown(ProjectPick::Other { space: Some("dev".into()) }), ["worktree", "stray"]);
    assert_eq!(
        shown(ProjectPick::Name("proj".into())).len(),
        rows.len() - 3,
        "an old label reads the row's own project, hidden ones aside"
    );

    let folder = |pick: ProjectPick| pick.folder(&rows, &doc);
    assert_eq!(folder(project("child")), Some(Folder::local("/dev/w/1")), "its root, wherever its sessions ran");
    assert_eq!(folder(project("repo")), None, "a repo names its workspaces, not its own checkout");
    assert_eq!(folder(project("kb")), None);
    for grouped in [ProjectPick::Space("dev".into()), ProjectPick::Other { space: None }, ProjectPick::Name("proj".into())] {
        assert_eq!(folder(grouped), None);
    }
    for at in [0, 1] {
        let mut archived = doc.clone();
        archived.workspaces[at].archived_at_ms = Some(1);
        let folder = project("child").folder(&rows, &archived);
        assert_eq!(folder, Some(Folder::local("/dev/w/1")), "the same with {} archived", doc.workspaces[at].id);
    }
}

#[test]
fn rollup_picks_exclude_archived_workspaces_while_direct_picks_show_them() {
    let mut archived_repo = repo("old-repo", "/dev/repos/old");
    archived_repo.archived_at_ms = Some(1);
    let mut archived_child = under("repo", record("archived-child", "dev", "/dev/w/2", &[]));
    archived_child.archived_at_ms = Some(1);
    let mut archived_alone = record("archived-alone", "dev", "/dev/w/4", &[]);
    archived_alone.archived_at_ms = Some(1);
    let mut archived_under_old = under("old-repo", record("archived-under-old", "dev", "/dev/w/6", &[]));
    archived_under_old.archived_at_ms = Some(1);
    let doc = ProjectsDoc {
        spaces: vec![space("dev", "/dev")],
        repos: vec![repo("repo", "/dev/repos/app"), archived_repo],
        workspaces: vec![
            under("repo", record("active-child", "dev", "/dev/w/1", &[])),
            archived_child,
            record("active-alone", "dev", "/dev/w/3", &[]),
            archived_alone,
            under("old-repo", record("under-old", "dev", "/dev/w/5", &[])),
            archived_under_old,
        ],
        error: None,
    };
    let rows = [
        at("active-child", MachineId::Local, Some("/dev/w/1")),
        at("archived-child", MachineId::Local, Some("/dev/w/2")),
        at("active-alone", MachineId::Local, Some("/dev/w/3")),
        at("archived-alone", MachineId::Local, Some("/dev/w/4")),
        at("under-old", MachineId::Local, Some("/dev/w/5")),
        at("archived-under-old", MachineId::Local, Some("/dev/w/6")),
    ];
    let shown =
        |pick: ProjectPick| -> Vec<&str> { rows.iter().filter(|r| pick.admits(r, doc.place_of(r), &doc)).map(|r| r.id.as_str()).collect() };
    let project = |id: &str| ProjectPick::Project(id.into());

    assert_eq!(shown(ProjectPick::Space("dev".into())), ["active-child", "active-alone"]);
    assert_eq!(shown(project("repo")), ["active-child"], "active repo admits only active workspaces");
    assert_eq!(shown(project("old-repo")), ["under-old", "archived-under-old"], "archived repo admits all workspaces under it");
    assert_eq!(shown(project("archived-child")), ["archived-child"], "direct pick of archived workspace admits it");
    assert_eq!(shown(project("archived-alone")), ["archived-alone"]);
    assert_eq!(shown(project("under-old")), ["under-old"], "direct pick of workspace under archived repo admits it");
    assert_eq!(shown(ProjectPick::Name("proj".into())), ["active-child", "active-alone"]);
}

#[test]
fn a_folder_shows_its_home_as_a_tilde_and_its_remote_by_name() {
    assert_eq!(Places::local(HOME).show(&Folder::local("/Users/me/web")), "~/web");
    let places = Places { homes: [(remote("lab"), "/home/z".to_owned())].into(), labels: [(remote("lab"), "lab".to_owned())].into() };
    assert_eq!(places.show(&Folder { machine: remote("lab"), path: "/home/z/web".into() }), "~/web · lab");
}
