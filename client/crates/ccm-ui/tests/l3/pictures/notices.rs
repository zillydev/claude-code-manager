//! The notices' picture cases: a refused link and a failed load (Bookmarks' previews) over the main pane; the chat dock's notice for each
//! `error-states` failure not pictured elsewhere (an overloaded server, a signed-out Claude, Agy's account check with its
//! link, a missing `claude`, an Agy that will not start) and the line under a refused command with Send anyway; a fork
//! made here under its banner and a fork that failed; and the banner of a jump that missed onto a rewound branch.

use ccm_core::fake::ScenarioData;
use ccm_domain::backend::transcript::Turn;
use ccm_ui::State;
use ccm_ui::state::open_url;
use rune::Runtime;

use super::{Case, backend};
use crate::chat::{enter, show};
use crate::session_rows::ns;
use crate::support::{click, cmd, right_click, settle, sid, type_text};
use crate::transcript::{first_idle, open, reply, user};

pub const CASES: [Case; 11] = [
    Case {
        name: "deep-link",
        scenario: "inbox",
        data: plain,
        setup: deep_link,
        shows: &["deep-link", "deep-link-dismiss"],
        sidebar: false,
    },
    Case { name: "load-error", scenario: "inbox", data: plain, setup: load_error, shows: &["load-error", "bookmark-list"], sidebar: true },
    Case {
        name: "chat-server-error",
        scenario: "error-states",
        data: plain,
        setup: |rt, _| open(rt, &ns(0x902)),
        shows: &["chat-notice"],
        sidebar: false,
    },
    Case {
        name: "chat-auth",
        scenario: "error-states",
        data: plain,
        setup: |rt, _| open(rt, &ns(0x903)),
        shows: &["chat-notice"],
        sidebar: false,
    },
    Case {
        name: "chat-validate-url",
        scenario: "error-states",
        data: plain,
        setup: |rt, _| open(rt, &ns(0x905)),
        shows: &["chat-notice", "notice-open-link"],
        sidebar: false,
    },
    Case {
        name: "chat-spawn-error",
        scenario: "error-states",
        data: plain,
        setup: |rt, _| open(rt, &ns(0x907)),
        shows: &["chat-notice"],
        sidebar: false,
    },
    Case {
        name: "chat-agy-exit",
        scenario: "error-states",
        data: plain,
        setup: |rt, _| open(rt, &ns(0x908)),
        shows: &["chat-notice", "notice-detail"],
        sidebar: false,
    },
    Case {
        name: "chat-refused",
        scenario: "slash-output",
        data: plain,
        setup: refused,
        shows: &["chat-line", "line-send-anyway", "line-dismiss"],
        sidebar: false,
    },
    Case { name: "fork-banner", scenario: "idle", data: forkable, setup: fork, shows: &["fork-banner", "fork-dismiss"], sidebar: false },
    Case { name: "fork-error", scenario: "idle", data: fork_gone, setup: fork, shows: &["fork-error"], sidebar: false },
    Case {
        name: "miss-branch",
        scenario: "rewound-branch",
        data: plain,
        setup: missed,
        shows: &["miss-banner", "miss-branch"],
        sidebar: false,
    },
];

fn plain(_: &mut ScenarioData) {}

/// The OS hands the window a link that is not the app's.
fn deep_link(rt: &mut Runtime<State>, _: (f32, f32)) {
    rt.update(|s, tx| open_url(s, "https://example.com/not-a-session", tx));
    rt.frame(0.0);
    rt.frame(0.0);
}

/// Bookmarks' previews on a disk that cannot be read: the failure over the main pane, and each snippet saying so.
fn load_error(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x101));
    backend().fail_previews(Some("The session's file could not be read.".into()));
    cmd(rt, '2');
    settle(rt);
}

fn refused(rt: &mut Runtime<State>, _: (f32, f32)) {
    show(rt, &sid(&ns(0xc01)));
    type_text(rt, "/frobnicate now");
    enter(rt);
    settle(rt);
}

/// A prompt and a reply whose fork line is its head.
fn turns() -> Vec<Turn> {
    vec![user("u1", "Split the parser into a lexer and a parser."), reply("a1", "Done: the lexer hands tokens to the parser.")]
}

fn forkable(d: &mut ScenarioData) {
    if let Some(t) = d.transcripts.get_mut(&sid(first_idle())) {
        t.turns = turns();
    }
}

/// A reply whose fork line names a message the file no longer holds.
fn fork_gone(d: &mut ScenarioData) {
    let mut gone = turns();
    gone[1].fork_uuid = Some("gone".into());
    if let Some(t) = d.transcripts.get_mut(&sid(first_idle())) {
        t.turns = gone;
    }
}

/// Fork from here on the reply, from its right-click menu.
fn fork(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, first_idle());
    right_click(rt, "turn:a1");
    click(rt, "turn-fork");
    // The fork's answer comes back through the shared router, a frame or two later.
    for _ in 0..4 {
        rt.frame(0.0);
    }
    settle(rt);
}

/// A jump to a message on the branch `0xd01` rewound away from.
fn missed(rt: &mut Runtime<State>, _: (f32, f32)) {
    let id = sid(&ns(0xd01));
    open(rt, id.as_str());
    let leaf = ccm_core::fake::scenario_data("rewound-branch").and_then(|d| d.branches.first()?.branch.clone());
    let Some(leaf) = leaf else { panic!("no rewound branch") };
    rt.state.open_at(&id, leaf);
    settle(rt);
}
