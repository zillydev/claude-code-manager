//! The card an archive stopped by open todos opens: every todo dealt with on it, then Archive now.

use ccm_ui::state::board::RowState;
use rune::{Key, Mods};
use serde_json::{Value, json};

use super::fixture::{HOUR, NOW, Todo, has, lit, says, store, stored};
use crate::projects::{open_picker, pill, row_key, scroll_to, unfold};
use crate::registry::{is_archived, pid, registry_seed, start};
use crate::support::{TestApp, click, cmd, elements, press, type_text};

fn blocked(todos: Vec<Todo>) -> TestApp {
    let mut app = start(registry_seed().clock(NOW).files(move |config, _| store(config, &todos)));
    app.poll_until("the todos", |rt| !rt.state.session().data().todos.items.is_empty());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    archive(&mut app);
    app.pump_until("the refusal", |rt| elements(rt).has("project-blocked"));
    app.settle();
    app
}

fn archive(app: &mut TestApp) {
    let more = row_key(app, "Selector Redesign").replace("menu-item", "project-more");
    click(&mut app.rt, &more);
    click(&mut app.rt, "project-archive");
}

fn both() -> Vec<Todo> {
    vec![
        Todo::new("aa0001", "Rerun the probe on a clean profile", HOUR).workspace("selector"),
        Todo::new("aa0002", "Ask for approval before pushing the branch", 2 * HOUR).workspace("selector"),
        Todo::new("aa0003", "Fix tray icon flicker when the menu bar auto-hides", 3 * HOUR).repo("cm").claim("selector", Some(2)),
    ]
}

fn settled(app: &mut TestApp, open: usize) {
    app.pump_until("the answers", |rt| {
        rt.state.session().board().is_some_and(|b| b.open() == open && b.rows.iter().all(|r| r.state != RowState::Asked))
    });
    app.settle();
}

#[test]
fn both_groups_clear_from_the_keyboard_then_archive() {
    let mut app = blocked(both());
    assert_eq!(says(&app, "blocked-title"), "Not archived yet: 3 open todos");
    assert!(elements(&app.rt).texts_under("move-all").contains(&"Move all to claude-manager"));
    assert!(elements(&app.rt).texts_under("release-all").contains(&"Release"));
    assert_eq!(says(&app, "blocked-force"), "Archive anyway keeps 2 todos inside and releases 1 claim.");
    let key = |app: &mut TestApp, k: Key| {
        press(&mut app.rt, k, Mods::default());
        app.settle();
    };
    key(&mut app, Key::Down);
    type_text(&mut app.rt, "x");
    settled(&mut app, 2);
    assert_eq!(says(&app, "blocked-title"), "Not archived yet: 2 open todos");
    key(&mut app, Key::Down);
    type_text(&mut app.rt, "m");
    settled(&mut app, 1);
    assert_eq!(stored(&app, "aa0002")["repo"], json!(pid("cm")));
    key(&mut app, Key::Down);
    type_text(&mut app.rt, "c");
    settled(&mut app, 0);
    assert_eq!(says(&app, "blocked-title"), "Ready to archive");
    assert!(!has(&app, "group:In this workspace"), "each one settled is a line of its own");
    let line = |id: &str| elements(&app.rt).texts_under(&format!("board:{id}")).join(" ");
    assert_eq!(line("aa0002"), "Ask for approval before pushing the branch · moved to claude-manager Undo");
    assert!(!is_archived(&app, "selector"), "never without the press");
    // ⌘Z takes the last one back, and the card with it.
    cmd(&mut app.rt, 'z');
    settled(&mut app, 1);
    assert_eq!(says(&app, "blocked-title"), "Not archived yet: 1 open todo");
    assert_eq!(stored(&app, "aa0003")["claimed_by"]["workspace"], json!(pid("selector")));
    type_text(&mut app.rt, "c");
    settled(&mut app, 0);
    key(&mut app, Key::Enter);
    app.pump_until("the archive", |rt| elements(rt).has("archive-undo"));
    assert!(is_archived(&app, "selector"));
}

#[test]
fn move_all_and_undo_cover_a_branch_once_through_a_finished_parent() {
    let mut rows = both();
    rows.push(Todo::new("aa0004", "Finished", HOUR).workspace("selector").done(HOUR, "", None));
    rows[3].0["parent"] = json!("aa0002");
    rows[0].0["parent"] = json!("aa0004");
    let mut app = blocked(rows);
    click(&mut app.rt, "move-all");
    settled(&mut app, 1);
    for id in ["aa0001", "aa0002", "aa0004"] {
        assert_eq!(stored(&app, id)["repo"], json!(pid("cm")));
    }
    assert_eq!(stored(&app, "aa0001")["parent"], "aa0004");
    cmd(&mut app.rt, 'z');
    settled(&mut app, 3);
    assert_eq!(stored(&app, "aa0001")["workspace"], json!(pid("selector")));
}

#[test]
fn bulk_moves_and_releases_take_the_rows_behind_the_fold() {
    let mut todos = both();
    todos.extend((0..5).map(|n| Todo::new(&format!("bb000{n}"), &format!("Leftover {n}"), (5 + n) * HOUR).workspace("selector")));
    let mut app = blocked(todos);
    assert!(elements(&app.rt).texts_under("more-own").contains(&"+ 4 more"));
    assert!(!has(&app, "board:bb0004"));
    click(&mut app.rt, "more-own");
    app.settle();
    assert!(has(&app, "board:bb0004"));
    scroll_to(&mut app.rt, "move-all");
    click(&mut app.rt, "move-all");
    settled(&mut app, 1);
    scroll_to(&mut app.rt, "release-all");
    click(&mut app.rt, "release-all");
    settled(&mut app, 0);
    for id in ["aa0001", "bb0004"] {
        assert_eq!((&stored(&app, id)["repo"], &stored(&app, id)["workspace"]), (&json!(pid("cm")), &Value::Null), "{id}");
    }
    // Keep workspace is the second button now.
    scroll_to(&mut app.rt, "project-keep");
    click(&mut app.rt, "project-keep");
    app.settle();
    assert!(!has(&app, "project-blocked") && !is_archived(&app, "selector"));
}

/// A cleared card lists every row dealt with, and the keys reach and light each of them, past where its groups folded.
#[test]
fn the_keys_walk_every_row_of_a_cleared_card() {
    let ids = ["cc0001", "cc0002", "cc0003", "cc0004"];
    let todos = ids.iter().enumerate().map(|(n, id)| Todo::new(id, &format!("Leftover {n}"), (1 + n as i64) * HOUR).workspace("selector"));
    let mut app = blocked(todos.collect());
    click(&mut app.rt, "move-all");
    settled(&mut app, 0);
    assert!(ids.iter().all(|id| !lit(&app, id)));
    for id in ids {
        press(&mut app.rt, Key::Down, Mods::default());
        app.settle();
        let walked: Vec<_> = ids.iter().filter(|id| lit(&app, id)).collect();
        assert_eq!(walked, [&id]);
    }
}

/// Only the card's heading is marked in colour: a finished row under it takes a plain check.
#[test]
fn a_finished_row_on_the_card_has_a_plain_mark() {
    let mut app = blocked(both());
    click(&mut app.rt, "tick:aa0001");
    settled(&mut app, 2);
    let inside =
        |app: &TestApp, key: &str| app.rt.elements().iter().any(|e| e.path.contains("/board:aa0001/") && e.key.as_deref() == Some(key));
    assert!(inside(&app, "dealt") && !inside(&app, "done-mark"));
}

/// A todo an agent finishes while the card is up leaves it.
#[test]
fn the_card_follows_the_backlog() {
    let mut app = blocked(both());
    super::fixture::agent_edits(&mut app, "aa0001", "selector", |t| {
        (t["done_at"], t["done_by"]) = (t["updated_at"].clone(), json!({}));
        t["completion"] = json!("019b3f2a-7c41-7000-8000-0000ffffffff");
    });
    app.pump_until("one fewer", |rt| elements(rt).text("blocked-title") == Some("Not archived yet: 2 open todos"));
}

/// A picker that has not heard the workspace was archived elsewhere asks again: that is done, not refused.
#[test]
fn archiving_what_is_already_archived_is_not_refused() {
    let mut app = blocked(both());
    crate::support::escape(&mut app.rt);
    app.settle();
    let registry = app.config.path().join("registry.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&registry).unwrap()).unwrap();
    doc["workspaces"][pid("selector")]["archived_at"] = json!(crate::test_app::fixtures::iso(NOW));
    // The window keeps the list it has while the file already says otherwise.
    app.rt.state.shared().hold_events_for_test(true);
    std::fs::write(&registry, doc.to_string()).unwrap();
    app.rt.update(|w, _| w.session_mut().archive_project(&pid("selector"), false));
    app.rt.state.shared().hold_events_for_test(false);
    app.pump_until("the undo", |rt| elements(rt).has("archive-undo"));
    assert!(!has(&app, "project-blocked"));
}
