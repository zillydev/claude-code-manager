//! The Todos list's foot: the last row stops a gap above the window's edge however the groups fold, in the one layout Rune
//! lets a growing list have, its rows the scroll viewport's only child.

use ccm_domain::backend::todos::TodoScope;
use ccm_ui::list::todos::Fold;
use ccm_ui::state::todos::Stop;
use rune::{Key, Mods};

use super::fixture::{Todo, has, on, ready, seeded, start};
use crate::registry::pid;
use crate::support::{SCALE, Seed, TestApp, press, rect};

const TODOS: usize = 12;
/// `Theme::space.md` at the default size.
const GAP: f32 = 12.0;

fn id(at: usize) -> String {
    format!("ab{at:04}")
}

fn key(app: &mut TestApp, k: Key) {
    press(&mut app.rt, k, Mods::default());
    app.settle();
}

/// How far the last todo's row ends above the list's foot.
fn clear(app: &TestApp) -> f32 {
    let ([_, y, _, h], [_, ly, _, lh]) = (rect(&app.rt, &format!("todo:{}", id(TODOS - 1))), rect(&app.rt, "todos-list"));
    ly + lh - (y + h)
}

/// Two spaces, the last one's repo longer than a small window.
fn todos() -> Vec<Todo> {
    let mut todos = vec![Todo::new("ac0001", "Schedule the next drill", 1).space("acme").repo("core")];
    todos.extend((0..TODOS).map(|at| Todo::new(&id(at), &format!("Check the worker logs of day {}", at + 1), 2 + at as i64).repo("cm")));
    todos
}

pub fn seed() -> Seed {
    seeded(todos(), on(TodoScope::All))
}

/// ↓ to the long repo's heading.
fn to_fold(app: &mut TestApp) {
    let repo = Stop::Fold(Fold::Repo(pid("cm")));
    for _ in 0..6 {
        if app.rt.state.todos().list.cursor() == Some(&repo) {
            return;
        }
        key(app, Key::Down);
    }
    panic!("on {:?}", app.rt.state.todos().list.cursor());
}

fn to_end(app: &mut TestApp) {
    let [x, y, ..] = rect(&app.rt, "todos-list");
    for _ in 0..4 {
        app.rt.wheel(x + 40.0, y + 40.0, -400.0);
        app.settle();
    }
}

/// The long repo unfolded and wheeled to its end, for its picture.
pub fn at_the_foot(app: &mut TestApp) {
    ready(app);
    to_fold(app);
    key(app, Key::Right);
    to_end(app);
}

/// Two spaces, the last one's repo folded and unfolded by the keys, wheeled to the end each time.
#[test]
fn the_last_todo_scrolls_to_a_gap_above_the_foot_after_its_group_unfolds() {
    let mut app = start(todos(), on(TodoScope::All));
    app.rt.set_viewport((640.0, 420.0), SCALE);
    app.settle();
    let last = format!("todo:{}", id(TODOS - 1));
    to_fold(&mut app);
    for _ in 0..2 {
        key(&mut app, Key::Right);
        to_end(&mut app);
        assert!((clear(&app) - GAP).abs() < 0.5, "{} above the foot", clear(&app));
        key(&mut app, Key::Left);
        assert!(!has(&app, &last), "folded away");
    }
    key(&mut app, Key::Right);
    // The arrows reach the last todo too, whole in view.
    for _ in 0..TODOS {
        key(&mut app, Key::Down);
    }
    assert_eq!(app.rt.state.todos().selected_id(), Some(id(TODOS - 1).as_str()));
    assert!(clear(&app) >= 0.0, "{} past the foot", -clear(&app));
}

/// Rune says it on stderr, once a process, so a process of its own runs the test above.
#[test]
fn rune_warns_of_nothing_in_the_lists_layout() {
    let this = std::env::current_exe().unwrap();
    let laid = "todos::foot::the_last_todo_scrolls_to_a_gap_above_the_foot_after_its_group_unfolds";
    let ran = std::process::Command::new(this).args(["--exact", laid, "--nocapture"]).env("RUNE_PERF_WARN", "0").output().unwrap();
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success() && String::from_utf8_lossy(&ran.stdout).contains("1 passed"), "{said}");
    let warned: Vec<&str> = said.lines().filter(|l| l.starts_with("rune: ")).collect();
    assert!(warned.is_empty(), "keep the todo rows their viewport's last child, their foot as padding: {warned:#?}");
}
