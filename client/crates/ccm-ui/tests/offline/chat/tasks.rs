//! The background tasks in the dock over Claude's recorded `background` run, edited to three tasks (a dev server, a
//! test run, a subagent and its progress) with start times that read as the pinned mockup's: the chip names a lone
//! task between turns beside the turn's end line, counts several, opens the panel on ⌥J with the box keeping its caret,
//! ↑/↓ move the highlight while letters and Backspace still edit the draft, ⌘⌫ writes `stop_task` for the highlighted
//! row and shows `Stopping…`, Esc closes the panel before it could stop anything, and a task that ends stays dimmed in
//! its place until the panel closes.

use ccm_domain::machines::focus::escape::{KeyFocus, TurnActivity};
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime};
use serde_json::{Value, json};

use super::{HOSTED, box_text, enter, on_wire, show};
use crate::support::{BEFORE_RESULT, CMD, INTERRUPT, Replay, Seed, TestApp, click, elements, escape, press, type_text};

/// The hold before the recorded task ends: the turn is over, the tasks still run.
pub const BEFORE_TASK_ENDS: &str = "\"subtype\":\"task_updated\"";
/// What the recorded run's lone task is called, and what the edited run's three are.
pub const LONE: &str = "Run delayed echo in background";
pub const TITLES: [&str; 3] = ["Audit cache invalidation", "Run core test suite", "Start dev server"];
const RECORDED: &str = r#""tasks":[{"task_id":"bmo9puznm","run_id":"0mwwbwx6s-b6ef9053","task_type":"local_bash","description":"Run delayed echo in background"}]"#;

/// `s` as it sits inside a recorded row's `stdout` string.
fn escaped(s: &str) -> String {
    let quoted = serde_json::to_string(s).unwrap_or_else(|e| panic!("{e}"));
    quoted[1..quoted.len() - 1].to_owned()
}

fn row(line: &Value) -> String {
    json!({ "t": 1685, "stdout": line.to_string() }).to_string()
}

/// The recorded `background` run with three tasks where it had one: the dev server (the recorded Bash, its command
/// edited), a test run and a subagent, each started where the mockup's clocks put them before `NOW_MS`.
pub fn three_tasks() -> Replay {
    let now = crate::test_app::fixtures::NOW_MS;
    let listed = json!([
        { "task_id": "bmo9puznm", "task_type": "local_bash", "description": TITLES[2], "start_time": now - 252_000 },
        { "task_id": "b2core", "task_type": "local_bash", "description": TITLES[1], "start_time": now - 160_000 },
        { "task_id": "a3audit", "task_type": "local_agent", "subagent_type": "general-purpose", "description": TITLES[0], "start_time": now - 62_000 },
    ]);
    let session = "c633840f-d6dd-4d35-b80b-099337b0248f";
    let call = json!({
        "type": "assistant", "parent_tool_use_id": "toolu_side", "session_id": session,
        "message": { "content": [{ "type": "tool_use", "id": "toolu_b2", "name": "Bash", "input": { "command": "cargo test -p ccm-core 2>&1 | tail -5" } }] },
    });
    let started = |id: &str, tool: &str, extra: Value| {
        let mut v = json!({ "type": "system", "subtype": "task_started", "task_id": id, "tool_use_id": tool, "is_backgrounded": true, "session_id": session });
        extra.as_object().into_iter().flatten().for_each(|(k, x)| v[k] = x.clone());
        v
    };
    let agent = started("a3audit", "toolu_a3", json!({ "task_type": "local_agent", "subagent_type": "general-purpose" }));
    let progress = json!({ "type": "system", "subtype": "task_progress", "task_id": "a3audit", "description": "Reading store/cache.rs", "session_id": session });
    let anchor = recorded_line("background", "task_started");
    let added = [call, started("b2core", "toolu_b2", json!({ "task_type": "local_bash" })), agent, progress].into_iter().map(|v| row(&v));
    let inserted = std::iter::once(anchor.to_owned()).chain(added).collect::<Vec<_>>().join("\n");
    let tasks = format!("\"tasks\":{listed}");
    Replay::new("claude-wire/background")
        .edit(&escaped(RECORDED), &escaped(&tasks))
        .edit(&anchor, &inserted)
        .edit("sleep 6; echo bg-done", "npm run dev -- --port 5173")
}

/// The first line of `claude-wire/<trace>` that says `what`.
fn recorded_line(trace: &str, what: &str) -> String {
    let recorded = std::fs::read_to_string(format!("{}/claude-wire/{trace}.jsonl", crate::test_app::fixtures::FIXTURES))
        .unwrap_or_else(|e| panic!("{e}"));
    recorded.lines().find(|l| l.contains(what)).unwrap_or_else(|| panic!("{trace}: no {what}")).to_owned()
}

/// `play` (`three_tasks`) with `perm-bash`'s permission asked just after its tasks started, mid-turn.
pub fn with_card(play: Replay) -> Replay {
    let anchor = recorded_line("background", "task_started");
    let ask = recorded_line("perm-bash", "can_use_tool");
    play.edit(&anchor, &format!("{anchor}\n{ask}"))
}

/// `HOSTED` playing `play`, a prompt sent, and the recorded turn come to `hold`, the tasks listed.
pub fn tasks_shown(play: Replay, hold: &str, before: &str, want: usize) -> TestApp {
    let mut app = Seed::new().replay(HOSTED, play.hold(hold, before)).start();
    send_until(&mut app, hold, want);
    app
}

/// A prompt sent from `HOSTED`'s box, and its host come to hold `hold` with `want` tasks listed.
pub fn send_until(app: &mut TestApp, hold: &str, want: usize) {
    show(app, HOSTED);
    type_text(&mut app.rt, "Start the dev server and the tests in the background.");
    enter(&mut app.rt);
    app.hold(hold);
    app.pump_until("the tasks listed", |rt| rt.state.session().chat().is_some_and(|c| c.background_tasks().len() == want));
}

pub fn opt_j(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Text("j".into()), Mods { alt: true, ..Mods::default() });
}

fn rows(rt: &Runtime<WindowShell>) -> Vec<String> {
    let mut rows: Vec<(f64, String)> = elements(rt)
        .0
        .iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| Some((e.top, e.key.as_deref()?.strip_prefix("task-row:")?.to_owned())))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, id)| id).collect()
}

#[test]
fn a_lone_task_between_turns_names_itself_beside_the_end_line() {
    let play = Replay::new("claude-wire/background");
    let mut app = tasks_shown(play, "task", BEFORE_TASK_ENDS, 1);
    app.pump_until("the turn over", |rt| rt.state.session().turn() == TurnActivity::Idle);
    let tree = elements(&app.rt);
    let chip = tree.text("tasks-chip-text").unwrap_or_default().to_owned();
    assert!(chip.starts_with(&format!("{LONE} · ")), "the chip names it and its clock: {chip:?}");
    assert!(tree.has("activity-ended"), "the end line draws beside it, not `Claude is working in the background`");
    assert!(!tree.has("activity-background"), "the chip says what the count said");
    app.release("task");
    app.pump_until("the task ended", |rt| !elements(rt).has("tasks-chip"));
}

#[test]
fn the_panel_opens_on_option_j_with_the_box_keeping_its_keys_and_stops_the_highlighted_task() {
    let mut app = tasks_shown(three_tasks(), "task", BEFORE_TASK_ENDS, 3);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("tasks-chip-text"), Some("3 running"));
    type_text(&mut app.rt, "draft");
    opt_j(&mut app.rt);
    app.settle();
    assert!(elements(&app.rt).has("tasks-panel"), "⌥J opens the panel");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Composer, "the box keeps the caret");
    assert_eq!(rows(&app.rt), ["a3audit", "b2core", "bmo9puznm"], "newest on top");
    let tree = elements(&app.rt);
    assert_eq!(tree.text_in("task-row:b2core", "task-detail"), Some("cargo test -p ccm-core 2>&1 | tail -5"));
    assert_eq!(tree.text_in("task-row:a3audit", "task-detail"), Some("general-purpose · Reading store/cache.rs"));
    type_text(&mut app.rt, "s");
    press(&mut app.rt, Key::Backspace, Mods::default());
    assert_eq!(box_text(&app.rt), "draft", "letters and Backspace still edit the draft");
    press(&mut app.rt, Key::Down, Mods::default());
    press(&mut app.rt, Key::Backspace, CMD);
    app.settle();
    assert!(on_wire(&mut app, HOSTED, r#""subtype":"stop_task","task_id":"b2core""#) == 1, "⌘⌫ stops the highlighted row");
    assert_eq!(elements(&app.rt).text_in("task-row:b2core", "task-stopping"), Some("Stopping…"));
    assert_eq!(box_text(&app.rt), "draft");

    app.release("task");
    app.pump_until("every task ended", |rt| rt.state.session().chat().is_some_and(|c| c.background_tasks().is_empty()));
    app.settle();
    assert_eq!(rows(&app.rt), ["a3audit", "b2core", "bmo9puznm"], "ended rows stay in place while the panel is open");
    let tree = elements(&app.rt);
    assert!(tree.texts_under("task-row:b2core").contains(&"stopped"), "the stopped row says so");
    assert!(tree.texts_under("task-row:bmo9puznm").contains(&"done"), "the others ended on their own");
    escape(&mut app.rt);
    assert!(!elements(&app.rt).has("tasks-panel"));
}

#[test]
fn escape_closes_the_panel_before_it_could_stop_the_turn() {
    let mut app = tasks_shown(three_tasks(), "end", BEFORE_RESULT, 3);
    assert_eq!(app.rt.state.session().turn(), TurnActivity::Running, "held mid-turn");
    assert_eq!(elements(&app.rt).text("tasks-chip-text"), Some("3 running"));
    opt_j(&mut app.rt);
    app.settle();
    assert!(elements(&app.rt).has("tasks-panel"));
    escape(&mut app.rt);
    assert!(!elements(&app.rt).has("tasks-panel"), "the first Esc closes the panel");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Composer);
    assert_eq!(on_wire(&mut app, HOSTED, INTERRUPT), 0, "and stops nothing");
    opt_j(&mut app.rt);
    app.settle();
    opt_j(&mut app.rt);
    app.settle();
    assert!(!elements(&app.rt).has("tasks-panel"), "⌥J toggles");
    app.release("end");
}

#[test]
fn a_waiting_card_keeps_the_panel_shut_from_option_j_and_the_chip() {
    let mut app = tasks_shown(with_card(three_tasks()), "end", BEFORE_RESULT, 3);
    app.pump_until("the permission card", |rt| elements(rt).has("chat-card"));
    opt_j(&mut app.rt);
    app.settle();
    assert!(!elements(&app.rt).has("tasks-panel"), "⌥J leaves the card the box's keys");
    click(&mut app.rt, "tasks-chip");
    app.settle();
    assert!(!elements(&app.rt).has("tasks-panel"), "the chip does too");
    assert!(app.rt.state.session().chat.tasks.is_none());
    app.release("end");
}

fn panel_rect(rt: &Runtime<WindowShell>) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("tasks-panel") && !e.exiting)
        .map(|e| e.rect)
        .unwrap_or_else(|| panic!("no panel"))
}

#[test]
fn the_panel_holds_its_place_when_the_last_task_ends() {
    let mut app = tasks_shown(three_tasks(), "task", BEFORE_TASK_ENDS, 3);
    opt_j(&mut app.rt);
    app.settle();
    let before = panel_rect(&app.rt);
    let tops = |rt: &Runtime<WindowShell>| {
        let mut rows: Vec<(String, f32)> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| Some((e.key.as_deref()?.strip_prefix("task-row:")?.to_owned(), e.rect[1])))
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    };
    let rows_before = tops(&app.rt);
    app.release("task");
    app.pump_until("every task ended", |rt| rt.state.session().chat().is_some_and(|c| c.background_tasks().is_empty()));
    app.settle();
    assert!(!elements(&app.rt).has("tasks-chip"), "no task left to chip");
    let after = panel_rect(&app.rt);
    assert_eq!((after[1], after[1] + after[3]), (before[1], before[1] + before[3]), "the panel's top and bottom stay put");
    assert_eq!(tops(&app.rt), rows_before, "a row gaining its done or stopped badge keeps its place");
}

/// The recorded `background` run listing `n` shell tasks where it had one, the oldest first.
fn many_tasks(n: i64) -> Replay {
    let now = crate::test_app::fixtures::NOW_MS;
    let listed: Vec<Value> = (0..n)
        .map(|i| json!({ "task_id": format!("t{i:02}"), "task_type": "local_bash", "description": format!("Task {i}"), "start_time": now - (n - i) * 1_000 }))
        .collect();
    Replay::new("claude-wire/background").edit(&escaped(RECORDED), &escaped(&format!("\"tasks\":{}", Value::from(listed))))
}

#[test]
fn moving_the_highlight_past_the_panels_foot_scrolls_the_row_into_view() {
    let mut app = Seed::new().size(ccm_ui::tokens::MIN_WINDOW).replay(HOSTED, many_tasks(12).hold("task", BEFORE_TASK_ENDS)).start();
    send_until(&mut app, "task", 12);
    opt_j(&mut app.rt);
    app.settle();
    let rect = |rt: &Runtime<WindowShell>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
            .map(|e| e.rect)
            .unwrap_or_else(|| panic!("no {key}"))
    };
    let rows = rect(&app.rt, "tasks-rows");
    let oldest = rect(&app.rt, "task-row:t00");
    assert!(oldest[1] + oldest[3] > rows[1] + rows[3], "twelve rows overflow the panel: {oldest:?} past {rows:?}");
    for _ in 0..11 {
        press(&mut app.rt, Key::Down, Mods::default());
    }
    app.settle();
    let rows = rect(&app.rt, "tasks-rows");
    let oldest = rect(&app.rt, "task-row:t00");
    assert_eq!(app.rt.state.session().chat.tasks.as_ref().and_then(|t| t.panel.active()), Some("t00"));
    assert!(
        oldest[1] >= rows[1] && oldest[1] + oldest[3] <= rows[1] + rows[3] + 0.5,
        "the highlighted row is in view: {oldest:?} in {rows:?}"
    );
    app.release("task");
}

#[test]
fn the_project_selector_s_shortcut_closes_the_panel() {
    let mut app = tasks_shown(three_tasks(), "task", BEFORE_TASK_ENDS, 3);
    opt_j(&mut app.rt);
    app.settle();
    assert!(app.rt.state.session().chat.tasks.is_some());
    crate::support::cmd(&mut app.rt, 'p');
    app.settle();
    assert!(app.rt.state.session().chat.tasks.is_none() && !elements(&app.rt).has("tasks-panel"));
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(ccm_ui::state::Menu::Project));
}
