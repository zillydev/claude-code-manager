use super::super::{testkit, Registry, Repo, WorkFilter};
use super::*;
use std::path::Path;

/// Space `dev` with the repos `app`, `web` and the archived `old`, and the knowledge base `guide`; `alt` with `far`.
struct Rig {
    _dir: tempfile::TempDir,
    store: RegistryStore,
    app: Uuid,
    web: Uuid,
    old: Uuid,
    guide: Uuid,
    far: Uuid,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path());
    for name in ["dev", "alt"] {
        testkit::space(&store, name, &dir.path().join(name)).unwrap();
    }
    let add = |space: &str, name: &str| {
        let id = Uuid::now_v7();
        let repo = Repo {
            space: space.into(),
            name: name.into(),
            aliases: vec![format!("{name}-alias")],
            github_id: None,
            url: format!("local/{name}.git"),
            created_at: chrono::Utc::now(),
            archived_at: None,
        };
        edit(&store, |reg| {
            reg.repos.insert(id, repo);
        });
        id
    };
    let [app, web, old, guide] = ["app", "web", "old", "guide"].map(|name| add("dev", name));
    let far = add("alt", "far");
    store.archive_repo("dev", "old", true).unwrap();
    edit(&store, |reg| {
        reg.spaces.get_mut("dev").unwrap().kb = Some(guide)
    });
    Rig {
        _dir: dir,
        store,
        app,
        web,
        old,
        guide,
        far,
    }
}

fn edit(store: &RegistryStore, change: impl FnOnce(&mut Registry)) {
    store
        .update(|reg, _| {
            change(reg);
            Ok(())
        })
        .unwrap();
}

fn open(store: &RegistryStore, id: Uuid, repos: &[Uuid]) {
    edit(store, |reg| {
        for repo in repos {
            let w = reg.workspaces.get_mut(&id).unwrap();
            w.link(*repo, &repo.to_string());
        }
    });
}

fn refusal(result: Result<Workspace>) -> String {
    format!("{:#}", result.unwrap_err())
}

#[test]
fn a_snapshot_links_only_to_a_repo_of_its_space_that_is_not_the_knowledge_base() {
    let r = rig();
    let (id, w) = r.store.create("dev", "one", &[]).unwrap();
    assert_eq!(w.linked_repo, None);
    let mut reg = r.store.load().unwrap();
    assert!(!serde_json::to_string(&reg).unwrap().contains("linked_repo"));
    for (repo, why) in [
        (r.app, None),
        (r.old, None),
        (r.far, Some("does not have")),
        (Uuid::now_v7(), Some("does not have")),
        (r.guide, Some("knowledge base")),
    ] {
        reg.workspaces.get_mut(&id).unwrap().linked_repo = Some(repo);
        let error = reg.validate().err().map(|e| e.to_string());
        assert_eq!(error.is_some(), why.is_some(), "{repo}: {error:?}");
        assert!(error.is_none_or(|e| e.contains(why.unwrap())), "{repo}");
    }
}

#[test]
fn a_snapshot_lists_each_landed_repo_of_its_space_once_and_never_the_knowledge_base() {
    let r = rig();
    let (id, _) = r.store.create("dev", "one", &[]).unwrap();
    let mut reg = r.store.load().unwrap();
    assert!(!serde_json::to_string(&reg).unwrap().contains("landed_repos"));
    for (repos, why) in [
        (vec![r.app, r.old], None),
        (vec![r.far], Some("does not have")),
        (vec![Uuid::now_v7()], Some("does not have")),
        (vec![r.guide], Some("knowledge base")),
        (vec![r.app, r.app], Some("twice")),
    ] {
        reg.workspaces.get_mut(&id).unwrap().landed_repos = repos;
        let error = reg.validate().err().map(|e| e.to_string());
        assert_eq!(error.is_some(), why.is_some(), "{error:?}");
        assert!(error.is_none_or(|e| e.contains(why.unwrap())));
    }
    let w = reg.workspaces.get_mut(&id).unwrap();
    w.landed_repos.clear();
    for repo in [r.app, r.guide, r.web, r.app] {
        w.record_landed(repo, Some(r.guide));
    }
    assert_eq!(w.landed_repos, [r.app, r.web]);
}

#[test]
fn linking_and_unlinking_touch_nothing_but_the_link() {
    let r = rig();
    let (id, made) = r.store.create("dev", "one", &[]).unwrap();
    open(&r.store, id, &[r.app, r.web]);
    let main = r.store.load().unwrap().spaces["dev"].repo_path(r.app);
    for (query, repo) in [
        ("app".to_owned(), r.app),
        ("WEB-alias".into(), r.web),
        (r.app.to_string(), r.app),
    ] {
        let w = r.store.link_repo(id, &query).unwrap();
        assert_eq!((w.linked_repo, w.repos.len()), (Some(repo), 2), "{query}");
        assert_eq!(r.store.load().unwrap().workspaces[&id].linked_repo, Some(repo));
    }
    assert!(!main.exists() && !made.path.join("worktrees").exists());

    // Archived since, the repo still lets go, and letting go twice is no error.
    r.store.archive_repo("dev", "app", true).unwrap();
    for _ in 0..2 {
        let w = r.store.unlink_repo(id).unwrap();
        assert_eq!((w.linked_repo, w.repos.len()), (None, 2));
    }
}

#[test]
fn a_refused_link_names_the_way_on_and_changes_nothing() {
    let r = rig();
    let (id, w) = r.store.create("dev", "one", &[]).unwrap();
    r.store.link_repo(id, "web").unwrap();
    let link = |query: &str| refusal(r.store.link_repo(id, query));
    for (query, why) in [
        ("kb", "knowledge base"),
        ("guide", "knowledge base"),
        ("old", "ccm repo unarchive old"),
        ("far", "unknown repo"),
        ("nope", "unknown repo"),
    ] {
        let error = link(query);
        assert!(error.contains(why), "{query}: {error}");
    }
    assert_eq!(r.store.load().unwrap().workspaces[&id].linked_repo, Some(r.web));

    let (spike, _) = r.store.create_kind("dev", "two", &[], Some("review")).unwrap();
    let error = refusal(r.store.link_repo(spike, "app"));
    assert!(
        error.contains("\"review\"") && error.contains("ccm workspace set-kind sample"),
        "{error}"
    );
    assert_eq!(r.store.unlink_repo(spike).unwrap().linked_repo, None);

    r.store.archive(id, true).unwrap();
    for error in [link("app"), refusal(r.store.unlink_repo(id))] {
        assert!(error.contains("ccm workspace unarchive"), "{error}");
    }
    assert_eq!(r.store.load().unwrap().workspaces[&id].linked_repo, Some(r.web));
    assert!(w.path.is_dir());
}

#[test]
fn a_registered_repo_is_found_in_its_own_space_by_id_name_then_alias() {
    let r = rig();
    edit(&r.store, |reg| {
        let far = reg.repos.get_mut(&r.far).unwrap();
        far.aliases = vec!["app".into(), "only-far".into()];
    });
    let reg = r.store.load().unwrap();
    let found = |query: &str| reg.registered_repo("dev", query);
    for (query, repo) in [
        ("KB", Some(r.guide)),
        ("Guide", Some(r.guide)),
        ("APP", Some(r.app)),
        ("Web-Alias", Some(r.web)),
        ("old", Some(r.old)),
        ("only-far", None),
        ("ap", None),
    ] {
        assert_eq!(found(query), repo, "{query}");
    }
    assert_eq!(found(&r.web.to_string()), Some(r.web));
    assert_eq!(found(&r.far.to_string()), None);
    assert_eq!(reg.registered_repo("alt", "kb"), None);
}

#[test]
fn a_workspace_made_on_the_knowledge_base_is_of_the_default_type_and_stands_alone() {
    let r = rig();
    let source = r._dir.path().join("guide");
    std::fs::create_dir(&source).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&source)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.org"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "seed"]);
    edit(&r.store, |reg| {
        reg.repos.get_mut(&r.guide).unwrap().url = source.display().to_string();
        for kind in &mut reg.spaces.get_mut("dev").unwrap().kinds {
            kind.settings.default = !kind.settings.by_repo;
        }
    });
    let make = |query: &str, kind| {
        let made = r.store.create_named_with_repo("dev", query, "", &[], kind);
        made.unwrap().1
    };
    let by_id = r.guide.to_string();
    for (query, kind, expected) in [
        ("kb", None, "review"),
        (by_id.as_str(), None, "review"),
        ("guide", Some("sample"), "sample"),
    ] {
        let w = make(query, kind);
        assert_eq!((w.kind.as_str(), w.linked_repo), (expected, None), "{query}");
        assert_eq!((w.repos[0].repo, w.repos[0].dir.as_str()), (r.guide, "kb"));
        assert!(w.path.join("worktrees/kb/.git").is_file(), "{query}");
    }
}

#[test]
fn creating_a_workspace_in_a_repo_refuses_a_non_repo_type_before_cloning() {
    let r = rig();
    // `app` points at a nonexistent remote URL, so any attempt to clone would fail with git instead.
    let err = r
        .store
        .create_named_with_repo("dev", "app", "", &[], Some("review"))
        .unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("\"review\"") && msg.contains("sample"), "{msg}");
    assert!(r.store.load().unwrap().workspaces.is_empty());

    edit(&r.store, |reg| {
        for kind in &mut reg.spaces.get_mut("dev").unwrap().kinds {
            kind.settings.by_repo = false;
        }
    });
    let err = r
        .store
        .create_named_with_repo("dev", "app", "", &[], None)
        .unwrap_err();
    assert!(format!("{err:#}").contains("no type of space dev is grouped by repo"), "{err:#}");
    assert!(r.store.load().unwrap().workspaces.is_empty());
}

#[test]
fn only_a_type_not_grouped_by_repo_drops_the_link() {
    let r = rig();
    let (id, _) = r.store.create("dev", "one", &[]).unwrap();
    r.store.link_repo(id, "app").unwrap();
    assert_eq!(r.store.set_kind(id, "sample").unwrap().0.linked_repo, Some(r.app));
    assert_eq!(r.store.set_kind(id, "review").unwrap().0.linked_repo, None);
    assert_eq!(r.store.set_kind(id, "sample").unwrap().0.linked_repo, None);
}

#[test]
fn a_label_follows_the_link_and_a_repo_finds_the_linked_the_open_and_the_landed() {
    let r = rig();
    let make = |name: &str| r.store.create("dev", name, &[]).unwrap().0;
    let (linked, both, open_only, landed, neither) = (
        make("linked"),
        make("both"),
        make("open"),
        make("landed"),
        make("neither"),
    );
    r.store.link_repo(linked, "app").unwrap();
    r.store.link_repo(both, "app").unwrap();
    open(&r.store, both, &[r.web, r.guide]);
    open(&r.store, open_only, &[r.web]);
    open(&r.store, landed, &[r.web]);
    edit(&r.store, |reg| {
        let w = reg.workspaces.get_mut(&landed).unwrap();
        w.landed_repos = vec![r.web, r.app];
    });
    let mut reg = r.store.load().unwrap();
    let index = reg.session_index();
    let label = |id: Uuid| index.work[&id].label.as_str();
    assert_eq!(label(linked), "app · linked");
    assert_eq!(label(both), "app · both", "whatever it has open");
    assert_eq!(label(open_only), "open", "one open repo is no link");
    assert_eq!(index.work[&both].linked_repo, Some("app"));
    assert_eq!(index.work[&both].repos, ["guide", "web"]);
    assert_eq!(index.work[&landed].repos, ["app", "web"], "each once");
    assert_eq!(label(landed), "landed", "a landed repo is no link");

    let found = |repo: &str| {
        let filter = WorkFilter {
            repo: Some(repo.into()),
            ..WorkFilter::default()
        };
        let mut found: Vec<_> = reg
            .select_work(&filter, Path::new("/"), std::iter::empty())
            .unwrap()
            .workspaces
            .into_iter()
            .collect();
        found.sort_unstable();
        found
    };
    assert_eq!(found("app"), [linked, both, landed]);
    assert_eq!(found("web"), [both, open_only, landed]);
    assert!(!found("app").contains(&neither));

    // A type the harness no longer groups by repo names none.
    for kind in &mut reg.spaces.get_mut("dev").unwrap().kinds {
        kind.settings.by_repo = false;
    }
    assert_eq!(reg.session_index().work[&linked].label, "linked");
}
