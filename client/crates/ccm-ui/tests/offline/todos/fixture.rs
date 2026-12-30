//! The backlog the Todos cases read: a `todos.json` as the store writes it, over the registry fixture's spaces, repos and
//! workspaces, with its attachments on disk.

use ccm_core::persist::ConfigDir;
use ccm_domain::backend::todos::TodoScope;
use ccm_domain::window::WindowKind;
use ccm_ui::{RelaunchWindow, TodosSeed, WindowSpawn};
use serde_json::{Value, json};

use crate::registry::{crowded_seed, pid, registry_seed, session_id, write};
use crate::support::{Seed, TestApp, click, elements};
use crate::test_app::fixtures::{NOW_MS, iso};
use crate::test_app::screenshots::png;

/// Mid-afternoon of the fixtures' day, so work finished hours ago was finished today.
pub const NOW: i64 = NOW_MS + 15 * HOUR;
pub const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

/// One stored todo, built field by field.
#[derive(Clone)]
pub struct Todo(pub Value);

fn uuid(id: &str, n: u8) -> String {
    format!("019b3f2a-7c41-7000-8000-{n:06x}{id}")
}

fn when(ago: i64) -> String {
    iso(NOW - ago)
}

fn by(workspace: &str, session: Option<usize>) -> Value {
    let mut by = json!({});
    if !workspace.is_empty() {
        by["workspace"] = json!(pid(workspace));
    }
    if let Some(at) = session {
        by["session"] = json!(session_id(at));
    }
    by
}

impl Todo {
    /// An open todo of Personal in no repo, last changed `ago`.
    pub fn new(id: &str, title: &str, ago: i64) -> Todo {
        Todo(json!({
            "id": id, "space": "personal", "title": title, "created_at": when(ago + DAY), "updated_at": when(ago),
            "revision": uuid(id, 0), "ownership": uuid(id, 1), "updated_by": {},
        }))
    }

    fn set(mut self, key: &str, value: Value) -> Todo {
        self.0[key] = value;
        self
    }

    pub fn repo(self, repo: &str) -> Todo {
        self.set("repo", json!(pid(repo)))
    }

    pub fn raw_repo(self, id: &str) -> Todo {
        self.set("repo", json!(id))
    }

    pub fn workspace(self, workspace: &str) -> Todo {
        self.set("workspace", json!(pid(workspace)))
    }

    pub fn under(self, parent: &str) -> Todo {
        self.set("parent", json!(parent))
    }

    pub fn space(self, space: &str) -> Todo {
        self.set("space", json!(space))
    }

    pub fn tags(self, tags: &[&str]) -> Todo {
        self.set("tags", json!(tags))
    }

    pub fn body(self, body: &str) -> Todo {
        self.set("body", json!(body))
    }

    pub fn after(self, ids: &[&str]) -> Todo {
        self.set("blocked_by", json!(ids))
    }

    /// Claimed by `workspace`, and by its session at `session` in the registry fixture.
    pub fn claim(self, workspace: &str, session: Option<usize>) -> Todo {
        let mut claim = by(workspace, session);
        claim["at"] = json!(when(HOUR));
        self.set("claimed_by", claim)
    }

    /// Finished `ago` by a workspace and its session, or by the user where `workspace` is empty.
    pub fn done(self, ago: i64, workspace: &str, session: Option<usize>) -> Todo {
        let id = self.0["id"].as_str().unwrap().to_owned();
        self.set("done_at", json!(when(ago))).set("done_by", by(workspace, session)).set("completion", json!(uuid(&id, 2)))
    }

    pub fn note(mut self, ago: i64, workspace: &str, session: Option<usize>, text: &str) -> Todo {
        let note = json!({"at": when(ago), "author": by(workspace, session), "text": text});
        match self.0["notes"].as_array_mut() {
            Some(notes) => notes.push(note),
            None => self.0["notes"] = json!([note]),
        }
        self
    }

    pub fn file(mut self, name: &str) -> Todo {
        let file = json!({"name": blob(name), "display_name": name});
        match self.0["attachments"].as_array_mut() {
            Some(files) => files.push(file),
            None => self.0["attachments"] = json!([file]),
        }
        self
    }
}

/// The name the store keeps `name`'s bytes under: a hash stands before its extension.
pub fn blob(name: &str) -> String {
    let hash: String = name.bytes().cycle().take(32).map(|b| format!("{b:02x}")).collect();
    format!("{hash}.{}", name.rsplit('.').next().unwrap())
}

pub fn store(config: &ConfigDir, todos: &[Todo]) {
    let items: Vec<&Value> = todos.iter().map(|t| &t.0).collect();
    for file in items.iter().flat_map(|t| t["attachments"].as_array().into_iter().flatten()) {
        let (at, name) =
            (config.path().join("todo-attachments").join(file["name"].as_str().unwrap()), file["display_name"].as_str().unwrap());
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let bytes = if name.ends_with(".png") { png(960, 600, name.len()) } else { b"12:01 moved\n".to_vec() };
        std::fs::write(at, bytes).unwrap();
    }
    write(&config.path().join("todos.json"), &json!({"version": 2, "items": items}).to_string());
}

pub const ATTACHMENTS: &str = "3fa9c1";
pub const CHIP: &str = "5b20de";
pub const ARCHIVE_TODO: &str = "9be576";
pub const PER_SPACE: &str = "a10b2c";
pub const RESIZE: &str = "d41d8c";

/// The backlog the design draws: two claims, three todos in no repo, a full repo and several smaller ones, and a month of
/// finished work.
pub fn backlog() -> Vec<Todo> {
    let body = "Seen twice on 12-28: moving a todo leaves its files under the old id. `core/src/todos/store.rs:212` copies the \
                record but not the folder. Reproduced in a temp config dir.";
    let mut all = vec![
        Todo::new(ATTACHMENTS, "Attachments vanish after a todo is moved between spaces", 20 * MINUTE)
            .repo("cm")
            .tags(&["bug", "data-loss"])
            .body(body)
            .after(&[ARCHIVE_TODO])
            .claim("uuid", Some(0))
            .file("before.png")
            .file("after.png")
            .file("daemon.log")
            .note(6 * DAY, "", None, "Asked whether .txt files are affected too.")
            .note(2 * DAY, "", None, "Happens with .log files too.")
            .note(3 * HOUR, "uuid", Some(0), "Reproduced; the fix is on branch attach-move."),
        Todo::new(CHIP, "Claim chip stays after archive", 2 * HOUR).repo("cm").tags(&["bug"]).after(&[ARCHIVE_TODO]).claim("todo", None),
        Todo::new("7c0abb", "Renew the notarization certificate", DAY).tags(&["chore"]),
        Todo::new("c0ffee", "Write the Q1 backup drill", 2 * DAY),
        Todo::new("beef01", "Pick a second offsite target", 3 * DAY).after(&["c0ffee"]),
        Todo::new(RESIZE, "Sidebar resize drops focus when the picker is open and the pointer leaves the window", 3 * HOUR)
            .repo("cm")
            .tags(&["bug", "client"])
            .note(5 * HOUR, "", None, "Only on the external display.")
            .note(4 * HOUR, "", None, "Also with the trackpad."),
        Todo::new(PER_SPACE, "Add per-space archive", 4 * HOUR).repo("cm").tags(&["feature"]).after(&[ARCHIVE_TODO]),
        Todo::new(ARCHIVE_TODO, "Keep archived work out of every count", 5 * HOUR).repo("cm"),
        Todo::new("ab12cd", "Measure a cold start with 10k sessions", 6 * HOUR).workspace("selector").tags(&["perf"]),
        Todo::new("ac0001", "Rotate the signing keys", DAY).space("acme").repo("core"),
    ];
    let filler = |prefix: u32, n: u32| format!("{:06x}", prefix * 0x1000 + n);
    all.extend(
        (0..6)
            .map(|n| Todo::new(&filler(0x111, n), &format!("Tidy the settings pane, part {}", n + 1), (7 + i64::from(n)) * DAY).repo("cm")),
    );
    all.extend((0..5).map(|n| Todo::new(&filler(0x222, n), &format!("Workbench chore {}", n + 1), DAY).repo("wb")));
    all.extend((0..3).map(|n| Todo::new(&filler(0x333, n), &format!("Switchboard item {}", n + 1), DAY).repo("sb")));
    // Repos of `crowded_seed`, whose ids run from zero.
    all.extend((0..6u32).flat_map(|repo| {
        (0..2).map(move |n| {
            let id = format!("019b3f2a-7c41-7000-9000-0000000000{repo:02x}");
            Todo::new(&format!("{:06x}", 0x444000 + repo * 16 + n), &format!("Small job {}", n + 1), 9 * DAY).raw_repo(&id)
        })
    }));
    let done = |id: &str, title: &str, ago: i64| Todo::new(id, title, ago).repo("cm");
    all.extend([
        done("d00001", "Attachments vanish after a todo is moved between spaces, first report from the drill", 2 * HOUR)
            .tags(&["bug", "data-loss"])
            .body(body)
            .note(5 * HOUR, "uuid", Some(0), "Reproduced; the fix is on branch attach-move.")
            .note(3 * HOUR, "", None, "Ship it.")
            .done(2 * HOUR, "uuid", Some(0)),
        done("d00002", "Claim chip stays after a forced archive", 4 * HOUR).tags(&["bug"]).done(4 * HOUR, "todo", None),
        done("d00003", "Add per-space archive", 6 * HOUR).tags(&["feature"]).done(6 * HOUR, "", None),
        done("d00004", "Picker forgets the space after relaunch", DAY).tags(&["bug"]).done(DAY, "todo", Some(3)),
        done("d00005", "Usage popover clips at 640pt", DAY).tags(&["bug", "client"]).done(DAY + HOUR, "", None),
    ]);
    all.extend((0..9).map(|n| {
        let ago = (3 + 5 * i64::from(n)) * DAY;
        done(&filler(0x555, n), &format!("Older fix {}", n + 1), ago).done(ago, "audit", Some(8))
    }));
    all
}

pub const PLAN: &str = "c1a000";
pub const TREE: &str = "c1a002";
pub const PAGE: &str = "c1a003";
pub const REPARENT: &str = "c1a004";
pub const DEEP: [&str; 3] = ["c1a021", "c1a022", "c1a023"];
pub const IMPORTER: &str = "c2b000";
pub const BACKUP: &str = "c2b001";
pub const CARD: &str = "c3d000";

/// Todos of one repo in three branches: a plan five levels deep with two steps done and one claimed, a finished todo with
/// one step still open, and a plain parent.
pub fn nested() -> Vec<Todo> {
    let new = |id: &str, title: &str, ago: i64| Todo::new(id, title, ago).repo("cm");
    vec![
        new(PLAN, "Group todos under one another", HOUR)
            .tags(&["feature"])
            .body("Any todo can hold others, as deep as it takes. A parent starts folded, and says how far its steps are."),
        new("c1a001", "Agree on how a finished parent shows", 9 * HOUR).under(PLAN).done(3 * HOUR, "todo", None),
        new(TREE, "Draw the tree in the list", 8 * HOUR).under(PLAN).tags(&["client"]),
        new(PAGE, "List the steps on the todo’s page", 7 * HOUR).under(PLAN).claim("todo", Some(0)),
        new(REPARENT, "Move a todo under another from its menu", 6 * HOUR).under(PLAN),
        new("c1a005", "Carry the parent in the store", 5 * HOUR).under(PLAN).done(2 * HOUR, "todo", None),
        new(DEEP[0], "Step in no further than three levels", 8 * HOUR).under(TREE),
        new(DEEP[1], "Keep a long title readable in the narrowest list there is", 8 * HOUR).under(DEEP[0]),
        new(DEEP[2], "Try it 340 points wide", 8 * HOUR).under(DEEP[1]),
        new(IMPORTER, "Retire the old importer", DAY).tags(&["chore"]).done(4 * HOUR, "", None),
        new(BACKUP, "Delete the v1 backup in a week", 20 * HOUR).under(IMPORTER),
        new("c2b002", "Drop its command", 21 * HOUR).under(IMPORTER).done(5 * HOUR, "", None),
        new(CARD, "Polish the archive card", 2 * DAY).tags(&["client"]),
        new("c3d001", "Say what a move does", 2 * DAY).under(CARD),
        new("c3d002", "Line its rows up with the popover’s", 2 * DAY).under(CARD),
        new(RESIZE, "Sidebar resize drops focus when the picker is open", 3 * HOUR).tags(&["bug", "client"]),
        new(ARCHIVE_TODO, "Keep archived work out of every count", 3 * DAY),
        Todo::new("222000", "Workbench chore", DAY).repo("wb"),
    ]
}

/// The app on `todos`, its one window a Todos window on `seed`.
pub fn seeded(todos: Vec<Todo>, seed: TodosSeed) -> Seed {
    let window = RelaunchWindow { kind: WindowKind::Todos, placement: None, space: None, state: WindowSpawn::Todos(seed).encode() };
    crowded_seed().clock(NOW).envelopes(vec![window]).files(move |config, _| store(config, &todos))
}

pub fn on(scope: TodoScope) -> TodosSeed {
    TodosSeed { scope, ..TodosSeed::default() }
}

pub fn personal() -> TodoScope {
    TodoScope::Space("personal".into())
}

pub fn manager() -> TodoScope {
    TodoScope::Repo(pid("cm"))
}

/// The Todos window on `scope`, its backlog and the registry read.
pub fn start(todos: Vec<Todo>, seed: TodosSeed) -> TestApp {
    let mut app = seeded(todos, seed).start();
    ready(&mut app);
    app
}

pub fn ready(app: &mut TestApp) {
    app.poll_until("the backlog", |rt| {
        let s = rt.state.todos();
        s.loaded() && !s.projects().spaces.is_empty() && s.sessions_listed()
    });
    app.settle();
}

/// Holds the backlog's lock, as another `ccm todo` at work on it does: no read, write or answer comes until it drops.
pub fn hold_store(config: &std::path::Path) -> std::fs::File {
    let file = std::fs::File::create(config.canonicalize().unwrap().join("todos.json.lock")).unwrap();
    file.lock().unwrap();
    file
}

/// `todos.json` now.
pub fn stored(app: &TestApp, id: &str) -> Value {
    let text = std::fs::read_to_string(app.config.path().join("todos.json")).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    doc["items"].as_array().unwrap().iter().find(|t| t["id"] == id).cloned().unwrap_or(Value::Null)
}

/// Changes `id` on disk as an agent's `ccm todo` does while the app runs, by `workspace`.
pub fn agent_edits(app: &mut TestApp, id: &str, workspace: &str, edit: impl FnOnce(&mut Value)) {
    let path = app.config.path().join("todos.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let item = doc["items"].as_array_mut().unwrap().iter_mut().find(|t| t["id"] == id).unwrap_or_else(|| panic!("no todo {id}"));
    edit(item);
    let revisions = item["revision"].as_str().unwrap().split_at(24);
    item["revision"] = json!(format!("{}{:06x}{id}", revisions.0, u32::from_str_radix(&revisions.1[..6], 16).unwrap() + 16));
    (item["updated_at"], item["updated_by"]) = (json!(when(0)), by(workspace, None));
    write(&path, &doc.to_string());
    app.backend.poll_now();
}

/// The text of the todo window's element keyed `key`.
pub fn says(app: &TestApp, key: &str) -> String {
    elements(&app.rt).text(key).unwrap_or_else(|| panic!("no {key:?}")).to_owned()
}

/// Whether the board's row `id` is filled, as the one under the keys is.
pub fn lit(app: &TestApp, id: &str) -> bool {
    let row = format!("/board:{id}/");
    app.rt.elements().iter().any(|e| {
        let line = e.path.split_once(&row).is_some_and(|(_, inside)| !inside.contains('/'));
        line && !e.exiting && e.fill.a > 0.0
    })
}

pub fn has(app: &TestApp, key: &str) -> bool {
    elements(&app.rt).has(key)
}

/// A workspace with two todos of its own, one claimed by another session, and one claimed from its repo by the session
/// `popover_session` shows.
pub fn popover_seed() -> Seed {
    registry_seed().clock(NOW).files(|config, _| {
        store(
            config,
            &[
                Todo::new("aa0001", "Rerun the probe on a clean profile", 3_600_000).workspace("selector"),
                Todo::new("aa0002", "Ask for approval before pushing the branch", 7_200_000)
                    .workspace("selector")
                    .claim("selector", Some(0)),
                Todo::new("aa0003", "Fix tray icon flicker when the menu bar auto-hides", 9_000_000)
                    .repo("cm")
                    .tags(&["bug"])
                    .claim("selector", Some(2)),
            ],
        );
    })
}

/// Shows the session in the workspace `popover_seed` gives todos.
pub fn show_session(app: &mut TestApp) {
    crate::registry::ready(app);
    let row = app.row("session-2");
    click(&mut app.rt, &row);
    app.settle();
}

pub fn popover_session() -> TestApp {
    let mut app = popover_seed().start();
    show_session(&mut app);
    app.poll_until("its todos", |rt| rt.state.session().todo_count() == 3);
    app
}
