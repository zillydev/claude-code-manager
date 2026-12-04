//! The chat dock's picture cases: a new session's start screen, a Claude and an Agy reply streaming (the live reply under its head, the
//! spinner, Stop), three prompts queued behind a running turn, a rate limit's and a crash's notices, Agy's failed reply over an upstream
//! error (`end_turn`), a retry's countdown on the activity row, and (`SHORT`, at the smallest window) the header and the box on screen over
//! a long draft: behind three queued prompts, under a permission card squeezed to its floor, on the start screen.

use ccm_core::fake::ScenarioData;
use ccm_domain::Provider;
use ccm_ui::State;
use rune::Runtime;

use super::Case;
use crate::session_rows::ns;
use crate::support::{click, settle, type_text};
use crate::transcript::open;

pub const CASES: [Case; 8] = [
    Case {
        name: "chat-start",
        scenario: "chat-start",
        data: plain,
        setup: start,
        shows: &["start-title", "start-branch", "start-recent", "composer-box", "activity"],
        sidebar: false,
    },
    Case {
        name: "chat-streaming-claude",
        scenario: "claude-streaming",
        data: plain,
        setup: claude_streaming,
        shows: &["dock", "activity-mark", "chat-action"],
        sidebar: false,
    },
    Case {
        name: "chat-streaming-agy",
        scenario: "agy-streaming",
        data: plain,
        setup: agy_streaming,
        shows: &["dock", "chat-action"],
        sidebar: false,
    },
    Case {
        name: "chat-queued",
        scenario: "queued-three",
        data: plain,
        setup: queued,
        shows: &["queue-tray", "queued-text", "queued-send-now"],
        sidebar: false,
    },
    Case { name: "chat-rate-limit", scenario: "error-states", data: plain, setup: rate_limit, shows: &["chat-notice"], sidebar: false },
    Case {
        name: "chat-crash",
        scenario: "error-states",
        data: plain,
        setup: crash,
        shows: &["chat-notice", "notice-detail"],
        sidebar: false,
    },
    Case {
        name: "chat-agy-end-turn",
        scenario: "error-states",
        data: agy_end_turn,
        setup: agy_failed,
        shows: &["chat-notice", "notice-detail"],
        sidebar: false,
    },
    Case {
        name: "chat-retry",
        scenario: "activity-retry",
        data: plain,
        setup: retry,
        shows: &["activity-countdown", "activity-turn"],
        sidebar: false,
    },
];

/// Run at `ccm_ui::tokens::MIN_WINDOW` only.
pub const SHORT: [Case; 3] = [
    Case {
        name: "chat-short-queued",
        scenario: "queued-three",
        data: plain,
        setup: queued_typed,
        shows: &["session-header", "composer-box"],
        sidebar: false,
    },
    Case {
        name: "chat-short-permission",
        scenario: "permission-warning",
        data: plain,
        setup: permission_typed,
        shows: &["session-header", "card-title", "card-option-0", "card-keys", "composer-box"],
        sidebar: false,
    },
    Case {
        name: "chat-short-start",
        scenario: "chat-start",
        data: plain,
        setup: start,
        shows: &["new-session-header", "composer-box"],
        sidebar: false,
    },
];

fn plain(_: &mut ScenarioData) {}

fn start(rt: &mut Runtime<State>, _: (f32, f32)) {
    rt.update(|s, _| s.new_session(Provider::Claude, "/fake/code/web-app"));
    settle(rt);
}

fn claude_streaming(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x201));
}

fn agy_streaming(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x301));
}

fn queued(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x401));
}

/// Queued, with a draft long enough to grow the box to its cap.
fn queued_typed(rt: &mut Runtime<State>, size: (f32, f32)) {
    queued(rt, size);
    click(rt, "composer");
    type_text(rt, &["A draft that runs on."; 12].join("\n"));
    settle(rt);
}

/// A permission card over a long draft: the card and the box both squeezed to their floors.
fn permission_typed(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x801));
    click(rt, "composer");
    type_text(rt, &["Say what to do instead."; 12].join("\n"));
    settle(rt);
}

fn rate_limit(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x901));
}

fn crash(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x906));
}

/// Agy ends a turn on `end_turn` over an upstream error: its notice says the reply failed, the error as its detail.
fn agy_end_turn(d: &mut ScenarioData) {
    use ccm_core::fake::{Beat, DriverScript, Reply};
    let failure = ccm_domain::backend::chat::TurnFailure {
        kind: "unknown".into(),
        status: None,
        message: "The model's API returned an error.".into(),
        resets_at: None,
        action_url: None,
        prompts: Vec::new(),
        texts: Vec::new(),
        stop_reason: Some("end_turn".into()),
        limit: None,
    };
    let reply = Reply::new(vec![Beat::thinking("Let me start on that."), Beat::Fail(failure)]);
    d.scripts.insert(crate::support::sid(&ns(0x904)), DriverScript::agy(vec![reply]));
}

fn agy_failed(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x904));
    settle(rt);
}

fn retry(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0xa01));
}
