//! A search in the work selector over a repo whose old worktrees left folders in no workspace: they fold behind one row
//! under the registered matches, opened by a press or the keys, and stand alone where nothing registered matches.

use ccm_ui::list::ProjectPick;
use ccm_ui::list::projects::Folder;
use rune::{Key, Mods};

use crate::projects::{labels, open_picker, row_key, rows};
use crate::registry::{folder, registry_seed, session_id, write_session};
use crate::support::{Seed, TALL, TestApp, click, press, settle, type_text};

/// Past the registry's own sessions.
const FIRST: usize = 0x40;
const LEFT: [&str; 15] = [
    "fix-eadb",
    "chore-d21c",
    "fix-5746",
    "feat-6980",
    "fix-da1d",
    "fix-7009",
    "fix-5686",
    "fix-orch",
    "feat-2742",
    "fix-4340",
    "fix-e92e",
    "fix-1983",
    "fix-0aca",
    "ccm-sessions",
    "test-questions",
];
pub const FOLDED: &str = "16 unregistered folders";

/// The registry's Mac with a session in each of 15 more worktrees of `claude-manager` long gone from it.
pub fn seed() -> Seed {
    registry_seed().and_copy(|root, ids| {
        for (n, name) in LEFT.iter().enumerate() {
            let cwd = folder(root, "cm").join("worktrees").join(name);
            write_session(root, FIRST + n, &cwd, "Tidy up", "Tidy up", (8 + n as i64) * 86_400_000);
            ids.insert(format!("stray-{n}"), session_id(FIRST + n));
        }
    })
}

pub fn search(app: &mut TestApp, query: &str) {
    open_picker(app);
    type_text(&mut app.rt, query);
    settle(&mut app.rt);
}

fn key(app: &mut TestApp, k: Key) {
    press(&mut app.rt, k, Mods::default());
    settle(&mut app.rt);
}

fn searched(query: &str) -> TestApp {
    let mut app = seed().size(TALL).start();
    search(&mut app, query);
    app
}

fn fold_at(app: &TestApp) -> usize {
    labels(app).iter().position(|l| l == FOLDED).unwrap_or_else(|| panic!("no fold in {:#?}", labels(app)))
}

#[test]
fn matching_unregistered_folders_fold_under_the_registered_ones_and_a_press_shows_them() {
    let mut app = searched("clau");
    let shut = labels(&app);
    assert_eq!(shut.first().map(String::as_str), Some("claude-manager"));
    assert_eq!(shut[shut.len() - 2..], [FOLDED, "1 archived match"], "{shut:#?}");
    let at = fold_at(&app);
    assert_eq!((rows(&app)[at].open, rows(&app)[at].when.as_deref()), (Some(false), Some("3d")), "the newest one's time");

    let fold = row_key(&app, FOLDED);
    click(&mut app.rt, &fold);
    settle(&mut app.rt);
    let open = rows(&app);
    assert_eq!(open.len(), shut.len() + 16);
    assert!(open[at + 1..at + 17].iter().all(|r| r.child && r.label.name.starts_with("claude-manager/worktrees/")));
    assert!(app.rt.state.session().picker_rows().len() == open.len(), "a press on the fold picks nothing and stays open");

    type_text(&mut app.rt, "d");
    settle(&mut app.rt);
    assert_eq!(rows(&app)[fold_at(&app)].open, Some(false), "another search folds them again");
}

#[test]
fn the_keys_unfold_them_pick_one_and_fold_them_away() {
    let mut app = searched("clau");
    let at = fold_at(&app);
    for _ in 0..at {
        key(&mut app, Key::Down);
    }
    let shut = labels(&app).len();
    key(&mut app, Key::Right);
    assert_eq!(labels(&app).len(), shut + 16, "→ unfolds");
    key(&mut app, Key::Left);
    assert_eq!((labels(&app).len(), app.rt.state.session().menu.cursor), (shut, at), "← folds, the highlight on the fold");
    key(&mut app, Key::Enter);
    assert_eq!(labels(&app).len(), shut + 16, "Return unfolds, as it picks nothing");
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    let first = folder(&app.root, "cm").join("worktrees/usage-tiers").display().to_string();
    assert_eq!(app.rt.state.session().filters.project, Some(ProjectPick::Dir(Folder::local(first))), "and one is picked as ever");
}

#[test]
fn where_nothing_registered_matches_the_folders_stand_alone_and_return_picks_the_first() {
    let mut app = searched("fix-");
    let found = rows(&app);
    assert!(found.len() == 10 && found.iter().all(|r| !r.child && r.open.is_none()), "{:#?}", labels(&app));
    key(&mut app, Key::Enter);
    let first = folder(&app.root, "cm").join("worktrees/fix-eadb").display().to_string();
    assert_eq!(app.rt.state.session().filters.project, Some(ProjectPick::Dir(Folder::local(first))));
}
