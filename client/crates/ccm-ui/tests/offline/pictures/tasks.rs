//! The dock's background tasks: a lone task between turns named in its chip beside the turn's end line, three tasks
//! mid-turn counted with the turn's clock left of the chip, the panel open over them (newest on top, commands in mono,
//! the subagent's progress) and with one row `Stopping…`; Agy's panel read-only, its command waiting, its timer a
//! daemon and its subagent waiting, none with Stop; and (`NARROW_PANE`) the chip down to its count.

use ccm_core::testkit::{AgyBackground, agy_background};
use ccm_domain::Provider;
use rune::{Key, Mods};

use super::Case;
use crate::chat::HOSTED;
use crate::chat::tasks::{BEFORE_TASK_ENDS, opt_j, send_until, three_tasks};
use crate::support::{BEFORE_RESULT, CMD, Replay, Seed, TestApp, click, elements, new_session, press, settle, type_text};

/// The conversation `agy-wire/acp-session` runs.
const AGY_SESSION: &str = "3ee1c1fb-3d5e-4153-97a1-812e39f37596";

pub const CASES: [Case; 6] = [
    Case { name: "chat-tasks-one", seed: one, setup: |app, _| one_between(app), shows: &["tasks-chip", "activity-ended"], sidebar: false },
    Case {
        name: "chat-tasks-mid-turn",
        seed: mid_turn,
        setup: |app, _| send_until(app, "end", 3),
        shows: &["tasks-chip", "tasks-dot", "activity-turn"],
        sidebar: false,
    },
    Case {
        name: "chat-tasks-panel",
        seed: between,
        setup: |app, _| panel(app),
        shows: &["tasks-panel", "task-row:a3audit", "task-stop", "tasks-foot"],
        sidebar: false,
    },
    Case {
        name: "chat-tasks-stopping",
        seed: between,
        setup: stopping,
        shows: &["tasks-panel", "task-stopping", "tasks-foot"],
        sidebar: false,
    },
    Case {
        name: "chat-background-send",
        seed: agy,
        setup: |app, _| {
            agy_waiting(app);
            type_text(&mut app.rt, "Which tests cover the session store?");
            settle(&mut app.rt);
            let tree = elements(&app.rt);
            assert_eq!(tree.label("chat-action"), Some("Send (Enter)"), "only background tasks remain");
            assert!(!tree.has("chat-queue") && !tree.has("chat-interrupt"));
        },
        shows: &["tasks-chip", "activity-phrase", "chat-action"],
        sidebar: false,
    },
    Case {
        name: "chat-tasks-agy",
        seed: agy,
        setup: |app, _| {
            agy_waiting(app);
            opt_j(&mut app.rt);
            settle(&mut app.rt);
        },
        shows: &["tasks-panel", "task-badge", "tasks-foot"],
        sidebar: false,
    },
];

/// At the smallest window in 16 pt type: the chip keeps only its count.
pub const NARROW_PANE: [Case; 1] = [Case {
    name: "chat-tasks-narrow",
    seed: || mid_turn().settings(|c| c.typography.font_size = 16),
    setup: |app, _| {
        send_until(app, "end", 3);
        super::chat::assert_narrow(app);
    },
    shows: &["tasks-chip", "tasks-dot", "chat-action"],
    sidebar: false,
}];

fn one() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/background").hold("task", BEFORE_TASK_ENDS))
}

fn one_between(app: &mut TestApp) {
    send_until(app, "task", 1);
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| !c.busy()));
    settle(&mut app.rt);
}

fn mid_turn() -> Seed {
    Seed::new().replay(HOSTED, three_tasks().hold("end", BEFORE_RESULT))
}

fn between() -> Seed {
    Seed::new().replay(HOSTED, three_tasks().hold("task", BEFORE_TASK_ENDS))
}

fn panel(app: &mut TestApp) {
    send_until(app, "task", 3);
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| !c.busy()));
    opt_j(&mut app.rt);
    settle(&mut app.rt);
}

fn stopping(app: &mut TestApp, _: (f32, f32)) {
    panel(app);
    press(&mut app.rt, Key::Down, Mods::default());
    press(&mut app.rt, Key::Backspace, CMD);
    settle(&mut app.rt);
}

/// agy's recorded session held before its first reply streams, and again before that turn's RPC replies.
fn agy() -> Seed {
    let play = Replay::new("agy-wire/acp-session").hold("chunk", "agent_message_chunk").hold("reply", "\"stopReason\"");
    Seed::new().settings(|c| c.ui.default_new_provider = Provider::Agy).replay_agy(play)
}

fn agy_waiting(app: &mut TestApp) {
    new_session(&mut app.rt);
    app.pump_until("the new session's pane", |rt| rt.state.session().active_id().is_some());
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Run the workspace tests, watch CI and research the codebase.");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.hold("chunk");
    let store = ccm_core::real::agy_store(&app.config.path().join("agy-home"));
    let items = [
        AgyBackground::Task {
            tool: "schedule",
            command: "*/5 * * * * · Poll GitHub Actions status",
            title: "Every 5m · check CI",
            daemon: true,
        },
        AgyBackground::Task { tool: "run_command", command: "cargo test --workspace", title: "Workspace unit tests", daemon: false },
        AgyBackground::Subagent { type_name: "self", role: "Codebase Researcher" },
    ];
    agy_background(&store, AGY_SESSION, &app.root, &items, app.now_ms() - 192_000).unwrap_or_else(|e| panic!("{e}"));
    app.release("chunk");
    app.hold("reply");
    app.pump_until("agy waiting after usage", |rt| {
        rt.state.session().chat_row_line().is_some_and(|line| line.phrase == "Waiting on 2 tasks")
    });
}
