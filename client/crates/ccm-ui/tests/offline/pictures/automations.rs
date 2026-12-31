//! Automations' picture cases: the two pinned pages, each group and card of the tab and the overview, runs folded and
//! opened, a run retried, failed, never started and unreadable, a question that outlived its run, a workspace's sessions at work, folded, unfolded and none, the
//! setup's popover, the work selector, the ⋯ with Pause & archive, and a run's session under its way back.

use serde_json::json;

use ccm_ui::list::registry::RowKind;

use super::Case;
use crate::automations::fixture::*;
use crate::projects::{labels, rows, unfold};
use crate::support::{Seed, TestApp, click, cmd, settle};

const fn case(name: &'static str, seed: fn() -> Seed, setup: fn(&mut TestApp, (f32, f32)), shows: &'static [&'static str]) -> Case {
    Case { name, seed, setup, shows, sidebar: false }
}

pub const CASES: [Case; 24] = [
    Case {
        name: "automations-tab",
        seed: pinned,
        setup: |app, _| on_tab(app),
        shows: &["group-needsyou", "group-active", "group-paused", "automations-badge", "automations-footer"],
        sidebar: true,
    },
    Case {
        name: "automations-tab-sessions",
        seed: at_work,
        setup: counted,
        shows: &["group-needsyou", "group-active", "group-paused", "chats-count"],
        sidebar: true,
    },
    case(
        "automations-overview-sessions",
        || working("edit"),
        |app, _| {
            work(app, "edit");
            overview(app, 1);
        },
        &["need-waiting", "automation-setup", "chats-caption", "chats-new", "chat-doing", "runs", "quiet:16"],
    ),
    case("automations-overview-sessions-folded", many, folded, &["chats-older", "chat-doing", "chats-new"]),
    case("automations-overview-sessions-older", many, older, &["chats-older", "chat-doing"]),
    case("automations-overview-sessions-none", pinned, |app, _| overview(app, 5), &["chats-note", "chats-new"]),
    case("automations-overview", pinned, |app, _| overview(app, 1), &["need-waiting", "need-answer", "automation-zed"]),
    case("automations-overview-details", pinned, details, &["automation-details-panel"]),
    case("automations-overview-more", pinned, more, &["menu", "need-failed"]),
    case("automations-runs-open", pinned, unfolded, &["quiet:16"]),
    case("automations-draft", others, |app, _| overview(app, 6), &["setup-draft", "setup-chat", "chats-caption", "chat-facts"]),
    case("automations-ready", others, |app, _| overview(app, 7), &["setup-ready", "setup-enable", "automation-drift"]),
    case("automations-stale", others, |app, _| overview(app, 8), &["need-stale", "need-attention"]),
    case("automations-clock", others, |app, _| overview(app, 9), &["need-clock"]),
    case("automations-history-unread", pinned, unread_history, &["need-history", "need-waiting", "quiet:16"]),
    case("automations-run", asking, asked, &["run-strip", "run-log", "run-log-foot", "run-session-open"]),
    case("automations-run-retried", others, retried, &["attempt-before", "run-log-foot"]),
    case("automations-run-missed", pinned, |app, _| run_page(app, 1, 1), &["run-never"]),
    case("automations-run-unread", long, |app, _| _ = unread(app), &["run-failed", "run-why", "run-retry"]),
    case("automations-new", pinned, new, &["menu-query"]),
    case("automations-start", pinned, start, &["start-screen"]),
    case("automations-picker", pinned, picker, &["menu", "space-pills", "projects-legend"]),
    case("automations-survivor", surviving, survivor, &["automations-badge", "need-answer", "automation-setup"]),
    case("automations-session", pinned, session, &["automation-crumb", "crumb-run"]),
];

fn unread_history(app: &mut TestApp, _: (f32, f32)) {
    overview(app, 1);
    std::fs::write(home(&app.config, 1).join("runs.jsonl"), "half a row\n").unwrap();
    app.poll_until("its card", |rt| crate::support::elements(rt).has("need-history"));
    app.settle();
}

/// The work selector over the tab, each repo with an automation unfolded.
fn picker(app: &mut TestApp, _: (f32, f32)) {
    on_tab(app);
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    let folded: Vec<String> =
        rows(app).into_iter().filter(|r| r.kind == RowKind::Repo && r.open == Some(false)).map(|r| r.label.name).collect();
    assert!(!folded.is_empty(), "{:#?}", labels(app));
    folded.iter().for_each(|repo| unfold(app, repo));
}

/// A draft, one ready to enable, a stale one with a finding, one ahead of the clock and one whose run was tried again.
fn others() -> Seed {
    let nine = NOW - 12 * MIN;
    let finding = ran(4, nine - 3 * DAY, "attention", "Two feeds moved to a new address");
    let stale = json!({"last_success_at": NOW - 3 * DAY});
    let after =
        "command = [\"python3\", \"feeds.py\"]\n[[schedule]]\ncron = \"0 9 * * *\"\ntimezone = \"UTC\"\n[policy]\nstale_after = \"48h\"\n";
    let failed = ran(21, nine, "failed", "Couldn’t reach the archive").because("exit 1").after(2).took(75);
    let jobs = vec![
        Job { applied: false, enabled: false, ever: false, ..job(6, "") },
        Job {
            enabled: false,
            ever: false,
            edited: true,
            history: vec![ran(1, NOW - 5 * MIN, "quiet", "12 photos exported")],
            ..job(7, "Photo export")
        },
        Job { toml: after, history: vec![finding], unresolved: vec![4], record: stale, ..job(8, "Feed digest") },
        Job { record: json!({"consumed": NOW + 3 * DAY}), ..job(9, "Certificate check") },
        Job { history: vec![failed], unresolved: vec![21], ..job(4, "Nightly archive") },
    ];
    seed(jobs, &[("draft", 6, "check my feeds each morning", "", 2 * MIN)]).files(|config, _| {
        for attempt in 1..=3 {
            let text = output().replace("upstream", &format!("try{attempt}"));
            crate::registry::write(&log_path(config, 4, 21, attempt), &text);
        }
    })
}

fn open(app: &mut TestApp, key: u8, button: &str) {
    overview(app, key);
    click(&mut app.rt, button);
    settle(&mut app.rt);
}

/// `pinned` with a session at work in one workspace, and another's asking.
fn at_work() -> Seed {
    crate::workers::asking(working("edit"), "backup")
}

fn counted(app: &mut TestApp, _: (f32, f32)) {
    on_tab(app);
    work(app, "edit");
    crate::workers::prompt(app, "backup", ccm_domain::SessionState::AwaitingInput);
}

fn folded(app: &mut TestApp, _: (f32, f32)) {
    ask_long_ago(app);
    overview(app, 1);
}

fn older(app: &mut TestApp, size: (f32, f32)) {
    folded(app, size);
    click_in_list(app, "automation-overview", "chats-older");
    settle(&mut app.rt);
}

fn details(app: &mut TestApp, _: (f32, f32)) {
    open(app, 1, "automation-details");
}

fn more(app: &mut TestApp, _: (f32, f32)) {
    open(app, 2, "automation-more");
}

fn unfolded(app: &mut TestApp, _: (f32, f32)) {
    open(app, 1, "quiet:16");
}

fn asked(app: &mut TestApp, _: (f32, f32)) {
    ask(app);
    run_page(app, 1, WAITING);
}

fn survivor(app: &mut TestApp, _: (f32, f32)) {
    ask(app);
    overview(app, 1);
}

fn retried(app: &mut TestApp, _: (f32, f32)) {
    run_page(app, 4, 21);
    click(&mut app.rt, "attempt-before");
    app.pump_until("the second attempt's output", |rt| {
        rt.state.session().shown_run().is_some_and(|(_, n)| n == Some(2)) && rt.state.session().run_log().is_some_and(|log| log.read)
    });
    settle(&mut app.rt);
}

fn new(app: &mut TestApp, _: (f32, f32)) {
    on_tab(app);
    click(&mut app.rt, "new-automation");
    settle(&mut app.rt);
}

fn start(app: &mut TestApp, size: (f32, f32)) {
    new(app, size);
    crate::support::press(&mut app.rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut app.rt);
}

fn session(app: &mut TestApp, _: (f32, f32)) {
    run_page(app, 1, WAITING);
    click(&mut app.rt, "run-session-open");
    let id = app.sid(RESOLVE);
    app.until_shown(&id);
    settle(&mut app.rt);
}
