//! A Mac with a registry: two spaces of repos and typed workspaces, each linked to a repo or none and with one repo open,
//! several or none, a knowledge base (open in one workspace beside its repo), archived ones, and folders no workspace
//! holds, with Claude sessions titled in them. The registry is a `registry.json` written as `ccm` writes it, which the
//! backend reads and edits for real; `publish` and `open_in` put real git behind a repo for the actions that run it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ccm_core::persist::ConfigDir;
use serde_json::{Map, Value, json};

use crate::support::{Seed, TestApp};
use crate::test_app::fixtures::{NOW_MS, iso};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// A repo: its short name here, space, name on GitHub and how long ago it was archived.
const REPOS: [(&str, &str, &str, Option<i64>); 7] = [
    ("cm", "personal", "claude-manager", None),
    ("wb", "personal", "workbench", None),
    ("sb", "personal", "switchboard", None),
    ("tauri", "personal", "legacy-tauri", Some(60 * DAY)),
    ("pkb", "personal", "kb", None),
    ("core", "acme", "acme-core", None),
    ("acme-harness", "acme", "acme-harness", None),
];

/// Each space, its folder under the home, its harness and its knowledge base.
const SPACES: [(&str, &str, &str, Option<&str>); 2] = [("personal", "Personal", "wb", Some("pkb")), ("acme", "Acme", "acme-harness", None)];

/// A type: its space, key, title, and whether it is grouped by repo. Work starts as the one not grouped.
const KINDS: [(&str, &str, &str, bool); 4] = [
    ("personal", "feature", "Features", true),
    ("personal", "spike", "Spikes", false),
    ("acme", "feature", "Features", true),
    ("acme", "case", "Cases", false),
];

/// The repo no session or checkout has a folder of yet, so opening it clones it.
pub const UNCLONED: &str = "sb";

/// A workspace: its short name here, space, type, name, the repo it is linked to, the repos open in it, aliases, and how
/// long ago it was archived. No worktree has its folder yet, so the app reads those repos as landed until
/// `header_zed::link` or `open_in` makes them.
type Entry = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static [&'static str],
    &'static [&'static str],
    Option<i64>,
);

const WORKSPACES: [Entry; 14] = [
    ("uuid", "personal", "feature", "UUID Projects", Some("cm"), &["cm"], &[], None),
    ("selector", "personal", "feature", "Selector Redesign", Some("cm"), &["cm"], &["picker", "2e41"], None),
    ("todo", "personal", "feature", "CCM Todo", Some("cm"), &["cm", "pkb"], &[], None),
    ("claims", "personal", "feature", "Todo Claims", Some("cm"), &["cm"], &[], Some(21 * DAY)),
    ("audit", "personal", "feature", "Proj KB Audit", Some("wb"), &["wb"], &[], None),
    ("backlog", "personal", "feature", "Proj Backlog", Some("wb"), &["wb"], &["proj-todo"], None),
    ("hooks", "personal", "feature", "Shared Hooks", None, &["cm", "wb"], &[], None),
    ("rune", "personal", "spike", "Rune Virtualizer", None, &[], &[], None),
    ("blank", "personal", "spike", "", None, &[], &[], None),
    ("todocli", "personal", "spike", "Todo CLI Trial", None, &[], &[], Some(62 * DAY)),
    ("intg", "acme", "feature", "API-534", Some("core"), &["core"], &[], None),
    ("auth", "acme", "feature", "AUTH-219", Some("core"), &["core"], &[], None),
    ("checkout", "acme", "case", "Checkout timeout", None, &["core"], &[], None),
    ("sso", "acme", "case", "", None, &[], &[], None),
];

/// A session: what it ran in (a short name here, or a folder under the home or such a repo), its title and how long ago it moved.
const SESSIONS: [(&str, &str, i64); 22] = [
    ("uuid", "Link repos to old worktrees", 2 * MINUTE),
    ("intg", "Retry webhook delivery with jitter", 12 * MINUTE),
    ("selector", "Design pass: space pills and Other", HOUR),
    ("todo", "Archive guard lists blocking todos", 3 * HOUR),
    ("rune", "Measure row recycling at 10k rows", 4 * HOUR),
    ("checkout", "Find the slow checkout query", 5 * HOUR),
    ("blank", "", 6 * HOUR),
    ("sso", "", DAY),
    ("audit", "Flag notes not verified in 90 days", DAY),
    ("auth", "Rotate signing keys without sign-outs", 2 * DAY),
    ("uuid", "Sketch the registry.json schema", 2 * DAY),
    ("cm/worktrees/usage-tiers", "Compare usage tiers", 3 * DAY),
    ("todo", "Stale claims after a forced archive", 6 * DAY),
    ("backlog", "Sort the backlog by age", 7 * DAY),
    ("scratch/rune-bench", "Bench the text shaper", 14 * DAY),
    ("claims", "Expire claims on archive", 22 * DAY),
    ("todocli", "Try a todo CLI", 70 * DAY),
    ("cm", "Never listed: the base repo", MINUTE),
    ("core", "Never listed: the other base repo", MINUTE),
    ("pkb", "Never listed: the knowledge base", MINUTE),
    ("pkb", "Never listed: the knowledge base again", MINUTE),
    ("hooks", "Share one pre-commit hook", 8 * HOUR),
];

/// How many of `SESSIONS` an unfiltered list shows: all but the base repos', the knowledge base's and the archived
/// workspaces'.
pub const LISTED: usize = SESSIONS.len() - 6;

/// The id of the repo or workspace `name`.
pub fn pid(name: &str) -> String {
    let at = REPOS.iter().map(|r| r.0).chain(WORKSPACES.iter().map(|w| w.0)).position(|n| n == name);
    format!("019b3f2a-7c41-7000-8000-0000000000{:02x}", at.unwrap_or_else(|| panic!("no project {name}")))
}

pub fn space_dir(root: &Path, space: &str) -> PathBuf {
    root.join(SPACES.iter().find(|s| s.0 == space).unwrap_or_else(|| panic!("no space {space}")).1)
}

/// The folder of the repo or workspace `name` under the home `root`.
pub fn folder(root: &Path, name: &str) -> PathBuf {
    match REPOS.iter().find(|r| r.0 == name) {
        Some((_, space, ..)) => space_dir(root, space).join("repos").join(pid(name)),
        None => {
            let (_, space, ..) = WORKSPACES.iter().find(|w| w.0 == name).unwrap_or_else(|| panic!("no project {name}"));
            space_dir(root, space).join("w").join(pid(name))
        }
    }
}

/// The folder a session of `SESSIONS` ran in.
fn place(root: &Path, place: &str) -> PathBuf {
    let (name, rest) = place.split_once('/').unwrap_or((place, ""));
    let known = REPOS.iter().any(|r| r.0 == name) || WORKSPACES.iter().any(|w| w.0 == name);
    if known { folder(root, name).join(rest).components().collect() } else { root.join(place) }
}

/// Where `repo`'s `origin` is: nothing stands there until `publish`.
fn origin(root: &Path, repo: &str) -> PathBuf {
    root.join("remotes").join(format!("{repo}.git"))
}

/// The id of the session of `SESSIONS` at `at`, which `TestApp::row` and `sid` know as `session-<at>`.
pub fn session_id(at: usize) -> String {
    format!("eeeeeeee-5555-4555-8555-0000000000{at:02x}")
}

fn when(ago: i64) -> String {
    iso(NOW_MS - ago)
}

fn kinds_of(space: &str) -> Vec<Value> {
    let kinds = KINDS.iter().filter(|k| k.0 == space);
    let kind = |(_, key, title, by_repo): &(_, _, _, bool)| json!({"key": key, "title": title, "by_repo": by_repo, "default": !by_repo});
    kinds.map(kind).collect()
}

/// `registry.json` for the home `root`.
fn registry(root: &Path) -> Value {
    let at = |ago: &Option<i64>| ago.map(when);
    let spaces: Map<String, Value> = SPACES
        .iter()
        .map(|(name, _, harness, kb)| {
            (
                (*name).to_owned(),
                json!({"root": space_dir(root, name), "harness": pid(harness), "kb": kb.map(pid), "kinds": kinds_of(name)}),
            )
        })
        .collect();
    let repos: Map<String, Value> = REPOS
        .iter()
        .map(|(name, space, title, archived)| {
            let repo = json!({
                "space": space, "name": title, "aliases": [], "github_id": null, "url": origin(root, name),
                "created_at": when(90 * DAY), "archived_at": at(archived),
            });
            (pid(name), repo)
        })
        .collect();
    let workspaces: Map<String, Value> = WORKSPACES
        .iter()
        .map(|(name, space, kind, title, linked, repos, aliases, archived)| {
            let title_of = |repo: &str| REPOS.iter().find(|r| r.0 == repo).unwrap().2;
            let links: Vec<Value> = repos.iter().map(|r| json!({"repo": pid(r), "dir": title_of(r), "branch": null})).collect();
            let mut workspace = json!({
                "space": space, "kind": kind, "path": folder(root, name), "name": title, "aliases": aliases,
                "created_at": when(90 * DAY), "archived_at": at(archived), "repos": links,
            });
            if let Some(repo) = linked {
                workspace["linked_repo"] = json!(pid(repo));
            }
            (pid(name), workspace)
        })
        .collect();
    json!({"version": 1, "spaces": spaces, "repos": repos, "workspaces": workspaces})
}

pub fn write(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// Session `at`'s file: a prompt and a finished reply, titled when it has a title. The newest one's turn still runs.
fn session(root: &Path, at: usize) {
    let (ran_in, title, ago) = SESSIONS[at];
    let cwd = place(root, ran_in);
    let asked = match ran_in {
        "blank" => "can fontconfig resolve Inter headlessly?",
        "sso" => "customer hits an SSO loop after a reset",
        _ => title,
    };
    write_session(root, at, &cwd, asked, title, ago);
}

pub fn write_session(root: &Path, at: usize, cwd: &Path, asked: &str, title: &str, ago: i64) {
    std::fs::create_dir_all(cwd).unwrap_or_else(|e| panic!("{}: {e}", cwd.display()));
    let id = session_id(at);
    let running = at == 0;
    let line = |n: usize, body: Value| {
        let mut line = json!({
            "uuid": format!("00000000-0000-4000-8{at:03x}-0000000000{n:02x}"), "parentUuid": null,
            "timestamp": when(ago), "cwd": cwd, "sessionId": id, "isSidechain": false,
        });
        line.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
        format!("{line}\n")
    };
    let mut text = line(1, json!({"type": "user", "message": {"role": "user", "content": asked}}));
    if !running {
        let usage = json!({"input_tokens": 9_000 + 4_300 * at, "output_tokens": 40});
        let content = json!([{"type": "text", "text": "Done."}]);
        let message = json!({"id": format!("msg_{at}"), "type": "message", "role": "assistant", "model": "claude-fable-5-2",
            "content": content, "stop_reason": "end_turn", "usage": usage});
        text += &line(2, json!({"type": "assistant", "message": message}));
    }
    if !title.is_empty() {
        text += &format!("{}\n", json!({"type": "ai-title", "aiTitle": title, "sessionId": id}));
    }
    let dir: String = cwd.display().to_string().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let file = root.join("claude/projects").join(dir).join(format!("{id}.jsonl"));
    write(&file, &text);
    // The probe for a running turn reads files by the real clock; what it finds is judged by the backend's.
    let dated = if running { SystemTime::now() } else { UNIX_EPOCH + Duration::from_millis((NOW_MS - ago).unsigned_abs()) };
    std::fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(dated)).unwrap_or_else(|e| panic!("{e}"));
}

pub const ROOT: &str = "registry-root";

/// The app on that Mac.
pub fn registry_seed() -> Seed {
    let lay_out = |root: &Path, ids: &mut crate::support::Ids| {
        for dir in ["claude/projects", "agy-home/.gemini/antigravity-cli/conversations"] {
            std::fs::remove_dir_all(root.join(dir)).unwrap_or_else(|e| panic!("{dir}: {e}"));
        }
        ids.clear();
        ids.insert(ROOT.to_owned(), root.display().to_string());
        for name in REPOS.iter().map(|r| r.0).chain(WORKSPACES.iter().map(|w| w.0)).filter(|name| *name != UNCLONED) {
            std::fs::create_dir_all(folder(root, name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        for (space, key, ..) in KINDS {
            let harness = SPACES.iter().find(|s| s.0 == space).unwrap().2;
            write(&folder(root, harness).join(format!("kinds/{key}/template/AGENTS.md")), &format!("# {key} {{{{NAME}}}}\n"));
        }
        for at in 0..SESSIONS.len() {
            session(root, at);
            ids.insert(format!("session-{at}"), session_id(at));
        }
    };
    Seed::new().copy(lay_out).files(move |config: &ConfigDir, ids| {
        write(&config.path().join("registry.json"), &registry(Path::new(&ids[ROOT])).to_string());
    })
}

/// Names for the repos `crowded_seed` adds.
const EXTRA: [&str; 37] = [
    "agent-evals",
    "billing-api",
    "browser-pool",
    "changelog",
    "cloud-init",
    "cost-report",
    "crash-triage",
    "dashboards",
    "deploy-bot",
    "design-tokens",
    "docs-site",
    "dotfiles",
    "edge-proxy",
    "email-templates",
    "feature-flags",
    "fleet-health",
    "gitops",
    "homelab",
    "image-cache",
    "incident-notes",
    "ingest",
    "job-runner",
    "keymaps",
    "log-shipper",
    "metrics",
    "mobile-app",
    "notify",
    "oncall",
    "packer-images",
    "playground",
    "queue-tools",
    "release-train",
    "schema-registry",
    "status-page",
    "terraform",
    "usage-meter",
    "webhooks",
];

/// `registry_seed` with 40 active repos in Personal, all but two with no workspace.
pub fn crowded_seed() -> Seed {
    registry_seed().files(|config: &ConfigDir, _| {
        let path = config.path().join("registry.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for (at, name) in EXTRA.iter().enumerate() {
            let mut repo = doc["repos"][pid(UNCLONED)].clone();
            repo["name"] = json!(name);
            doc["repos"][format!("019b3f2a-7c41-7000-9000-0000000000{at:02x}")] = repo;
        }
        write(&path, &doc.to_string());
    })
}

/// `registry_seed` with 24 more features in Personal, none under a repo, each with `workbench` open: `Loose 1` and on.
pub fn crowded_features_seed() -> Seed {
    registry_seed().files(|config: &ConfigDir, ids| {
        let path = config.path().join("registry.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for at in 1..=24 {
            let id = format!("019b3f2a-7c41-7000-a000-0000000000{at:02x}");
            let folder = space_dir(Path::new(&ids[ROOT]), "personal").join("w").join(&id);
            std::fs::create_dir_all(&folder).unwrap();
            let mut workspace = doc["workspaces"][pid("hooks")].clone();
            workspace["name"] = json!(format!("Loose {at}"));
            workspace["path"] = json!(folder);
            workspace["created_at"] = json!(when(90 * DAY + at * HOUR));
            doc["workspaces"][id] = workspace;
        }
        write(&path, &doc.to_string());
    })
}

/// `registry_seed` with a third type in Acme.
pub fn three_kinds_seed() -> Seed {
    registry_seed().files(|config: &ConfigDir, ids| {
        write(&folder(Path::new(&ids[ROOT]), "acme-harness").join("kinds/bug-hunt/template/AGENTS.md"), "# bug-hunt\n");
        let path = config.path().join("registry.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let hunt = json!({"key": "bug-hunt", "title": "Bug hunts", "by_repo": false, "default": false});
        doc["spaces"]["acme"]["kinds"].as_array_mut().unwrap().push(hunt);
        write(&path, &doc.to_string());
    })
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.org"])
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// Commits `files` in a new repo at `dir`, beside whatever stands there.
pub fn commit(dir: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        write(&dir.join(name), text);
    }
    git(dir, &["init", "--quiet", "-b", "main"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "--quiet", "-m", "seed"]);
}

/// Puts a repo with one commit where `repo`'s `origin` is.
pub fn publish(app: &TestApp, repo: &str) {
    let (source, origin) = (app.root.join("remotes").join(repo), origin(&app.root, repo));
    commit(&source, &[("README.md", repo)]);
    git(&source, &["clone", "--quiet", "--bare", ".", origin.to_str().unwrap()]);
}

/// Opens `repo` in the workspace `name` as `ccm repo add` does; the checkout.
pub fn open_in(app: &TestApp, repo: &str, name: &str) -> PathBuf {
    publish(app, repo);
    let (main, title) = (folder(&app.root, repo), REPOS.iter().find(|r| r.0 == repo).unwrap().2);
    std::fs::remove_dir_all(&main).unwrap();
    git(&app.root, &["clone", "--quiet", origin(&app.root, repo).to_str().unwrap(), main.to_str().unwrap()]);
    let at = folder(&app.root, name).join("worktrees").join(title);
    git(&main, &["worktree", "add", "--quiet", "-b", &pid(name), at.to_str().unwrap()]);
    at
}

/// Holds `repo`'s lock, as another command at work on it does: opening the repo waits until this is dropped.
pub fn hold_repo(app: &TestApp, repo: &str) -> File {
    let path = folder(&app.root, repo).with_added_extension("lock");
    let file = File::create(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    file.lock().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    file
}

/// The app once the registry is in and every session is placed.
pub fn start(seed: Seed) -> TestApp {
    let mut app = seed.start();
    ready(&mut app);
    app
}

/// Which table of `registry.json` holds `name`.
fn table(name: &str) -> &'static str {
    if REPOS.iter().any(|r| r.0 == name) { "repos" } else { "workspaces" }
}

/// `name`'s entry in `registry.json` now.
pub fn stored(app: &TestApp, name: &str) -> Value {
    all_stored(app)[table(name)][pid(name)].clone()
}

pub fn is_archived(app: &TestApp, name: &str) -> bool {
    !stored(app, name)["archived_at"].is_null()
}

pub fn all_stored(app: &TestApp) -> Value {
    let text = std::fs::read_to_string(app.config.path().join("registry.json")).unwrap_or_else(|e| panic!("{e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"))
}

/// Rewrites `name`'s entry in `registry.json` as `ccm` would while the app runs, then waits for `app` to read it.
pub fn edit_entry(app: &mut TestApp, name: &str, edit: impl FnOnce(&mut Value)) {
    let mut doc = all_stored(app);
    edit(&mut doc[table(name)][pid(name)]);
    write(&app.config.path().join("registry.json"), &doc.to_string());
    let was = app.rt.state.session().data().versions.projects;
    app.poll_until("the edited registry", |rt| rt.state.session().data().versions.projects > was);
}

/// Archives `name` as `ccm` would while the app runs.
pub fn put_away(app: &mut TestApp, name: &str) {
    edit_entry(app, name, |entry| entry["archived_at"] = json!(when(DAY)));
}

/// Writes `todos.json` with an open todo per `(id, title)` on the repo or workspace `name`.
pub fn open_todos(app: &TestApp, name: &str, todos: &[(&str, &str)]) {
    let target = table(name).trim_end_matches('s');
    let space = stored(app, name)["space"].clone();
    let items: Vec<_> = todos
        .iter()
        .map(|(id, title)| {
            let revision = format!("019b3f2a-7c41-7000-8000-000000{id}");
            let ownership = format!("019b3f2a-7c41-7000-8000-000001{id}");
            json!({
                "id": id, "space": space, target: pid(name), "title": title,
                "created_at": when(DAY), "updated_at": when(DAY), "revision": revision, "ownership": ownership
            })
        })
        .collect();
    write(&app.config.path().join("todos.json"), &json!({"version":2,"items":items}).to_string());
}

pub fn mixed_todos(app: &TestApp, name: &str) {
    open_todos(app, name, &[("2e41aa", "Workspace UX"), ("7c0abb", "Alias-aware search ranking")]);
    let path = app.config.path().join("todos.json");
    let mut data: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let second = &mut data["items"][1];
    second.as_object_mut().unwrap().remove("workspace");
    second["claimed_by"] = json!({"workspace":pid(name),"session":"review","at":when(DAY)});
    write(&path, &data.to_string());
}

/// A session in the workspace `name` newer than every other one, written while `app` runs.
pub fn newer_session(app: &mut TestApp, name: &str) {
    let at = SESSIONS.len();
    write_session(&app.root, at, &folder(&app.root, name), "Newest of all", "Newest of all", MINUTE / 2);
    app.poll_until("the newer session", |rt| rt.state.session().data().rows.iter().any(|r| r.id.as_str() == session_id(at)));
}

/// Waits until `app` has read its registry.
pub fn ready(app: &mut TestApp) {
    app.poll_until("the registry", |rt| rt.state.session().has_registry());
    app.settle();
}

/// `app` filtered by `pick`, its registry read.
pub fn start_on(app: &mut TestApp, pick: ccm_ui::list::ProjectPick) {
    ready(app);
    app.rt.update(move |s, _| s.session_mut().set_project(Some(pick)));
    app.settle();
}
