//! OpenCode's picture cases: the sidebar with all four providers' marks, the list narrowed to OpenCode, transcripts with
//! a card of each of its tools open, a fork under the marker of its parent, Details, the delete confirm beside Codex's and
//! Claude's lines; and on a service that plays a recording a call streaming under the composer, a permission to edit (and
//! one with words typed for the no), a form's question and its several picks, a prompt waiting here while a turn runs, a
//! turn whose service was stopped, a start refused for a model that is gone, and the start screen on its tab.

use super::Case;
use super::transcript::{at_top, down_to_text};
use crate::chat::opencode::{asking, seed};
use crate::support::{CMD, Seed, TestApp, click, click_with, elements, press_last_labelled, reveal, settle, type_text};
use crate::test_app::lay_out_opencode;
use crate::transcript::open;

/// A card of every tool but `patch` and `question`, whose pictures are `opencode-patch` and `opencode-transcript`; each lands
/// anew at each size.
pub const CARDS: [Case; 7] = [
    card("opencode-cards-shell", |app, _| cards(app, TOOLS, "Calling shell.", &["shell", "read"])),
    card("opencode-cards-edit", |app, _| cards(app, TOOLS, "Calling write.", &["write", "edit"])),
    card("opencode-cards-search", |app, _| cards(app, TOOLS, "Calling glob.", &["glob", "grep"])),
    card("opencode-cards-skill", |app, _| cards(app, TOOLS, "Calling webfetch.", &["webfetch", "skill"])),
    card("opencode-cards-todo", |app, _| cards(app, TOOLS, "Calling todowrite.", &["todowrite", "nosuchtool"])),
    card("opencode-cards-execute", |app, _| cards(app, TOOLS, "Calling execute.", &["execute"])),
    card("opencode-cards-subagent", |app, _| cards(app, "opencode-subagents", "Delegating.", &["subagent"])),
];

const fn card(name: &'static str, setup: fn(&mut TestApp, (f32, f32))) -> Case {
    Case { name, seed: stored, setup, shows: &["input-box"], sidebar: false }
}

pub const CASES: [Case; 15] = [
    Case { name: "opencode-sidebar", seed: four, setup: |app, _| settle(&mut app.rt), shows: &["filter-provider"], sidebar: true },
    Case { name: "opencode-filtered", seed: stored, setup: filtered, shows: &["filters-clear"], sidebar: true },
    Case { name: "opencode-transcript", seed: stored, setup: |app, _| open(app, "opencode-tools"), shows: &["composer"], sidebar: false },
    Case { name: "opencode-patch", seed: stored, setup: patch, shows: &["changes", "output-box"], sidebar: false },
    Case { name: "opencode-ends", seed: stored, setup: |app, _| open(app, "opencode-ends"), shows: &["composer"], sidebar: false },
    Case { name: "opencode-fork", seed: stored, setup: fork, shows: &["fork-marker"], sidebar: false },
    Case { name: "details-opencode", seed: stored, setup: details, shows: &["details-file", "details-version"], sidebar: false },
    Case {
        name: "delete-confirm-opencode",
        seed: four,
        setup: delete_confirm,
        shows: &["delete-dialog", "delete-trash", "delete-archive", "delete-archive-opencode", "delete-confirm"],
        sidebar: false,
    },
    Case {
        name: "chat-opencode-streaming",
        seed: || seed("turns"),
        setup: streamed,
        shows: &["composer", "activity-mark", "chat-action", "output-box", "result"],
        sidebar: false,
    },
    Case {
        name: "chat-permission-opencode",
        seed: || asking("cards"),
        setup: |app, _| asked(app),
        shows: &["chat-card", "card-title", "card-path", "card-diff", "card-option-2"],
        sidebar: false,
    },
    Case {
        name: "chat-permission-opencode-words",
        seed: || asking("cards"),
        setup: words_typed,
        shows: &["chat-card", "card-title", "card-option-2", "card-keys-armed", "composer"],
        sidebar: false,
    },
    Case {
        name: "chat-question-opencode",
        seed: || asking("cards"),
        setup: question,
        shows: &["chat-card", "card-header", "card-option-1", "card-own", "card-keys-armed"],
        sidebar: false,
    },
    Case {
        name: "chat-queue-opencode",
        seed: || seed("queue"),
        setup: queued,
        shows: &["queue-tray", "queued-send-now", "composer", "chat-action"],
        sidebar: false,
    },
    Case {
        name: "chat-opencode-stopped",
        seed: || seed("stopped"),
        setup: stopped,
        shows: &["activity-mark", "composer", "chat-action"],
        sidebar: false,
    },
    Case {
        name: "chat-opencode-refused",
        seed: || seed("stale"),
        setup: refused,
        shows: &["chat-notice", "composer", "chip-text"],
        sidebar: false,
    },
];

fn stored() -> Seed {
    Seed::new().with_opencode()
}

/// OpenCode's and Codex's sessions beside one Claude session and the Antigravity ones, so each provider's mark shows in the
/// first rows.
fn four() -> Seed {
    super::codex::three().and_copy(lay_out_opencode)
}

fn filtered(app: &mut TestApp, _: (f32, f32)) {
    crate::session_filters::pick_provider(&mut app.rt, "OpenCode");
    settle(&mut app.rt);
}

fn fork(app: &mut TestApp, _: (f32, f32)) {
    open(app, "opencode-fork");
    reveal(&mut app.rt, "fork-marker");
    settle(&mut app.rt);
}

const TOOLS: &str = "opencode-tools";

/// `session` in Everything from the text `from` down, the cards of `tools` in view.
fn cards(app: &mut TestApp, session: &str, from: &str, tools: &[&str]) {
    at_top(app, session);
    app.rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(&mut app.rt);
    down_to_text(app, from);
    let shown = app.rt.elements();
    for tool in tools {
        let name = format!("{tool}:");
        let drawn = shown.iter().any(|e| e.visible[3] > 0.0 && e.text.as_deref() == Some(name.as_str()));
        assert!(drawn, "no card of {tool} under {from:?}");
    }
}

/// A patch over four files, open.
fn patch(app: &mut TestApp, _: (f32, f32)) {
    open(app, "opencode-patches");
    press_last_labelled(&mut app.rt, "Show the patch call");
    settle(&mut app.rt);
}

fn details(app: &mut TestApp, _: (f32, f32)) {
    open(app, "opencode-tools");
    click(&mut app.rt, "header-details");
    settle(&mut app.rt);
}

fn delete_confirm(app: &mut TestApp, _: (f32, f32)) {
    for name in ["opencode-tools", "codex-commands", "inbox/discovery"] {
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-delete");
    settle(&mut app.rt);
}

fn hold(app: &TestApp, text: &str) -> ccm_core::testkit::opencode::Hold {
    app.service.as_ref().unwrap().hold(text)
}

/// A new session's first prompt, its call running with both its lines printed.
fn streamed(app: &mut TestApp, _: (f32, f32)) {
    let held = hold(app, "session.tool.success");
    crate::chat::codex::first_send(app, "Count to two in the shell");
    held.reached();
    app.pump_until("both lines", |rt| {
        let blocks = rt.state.session().chat().map(|c| c.live.blocks().to_vec()).unwrap_or_default();
        blocks.iter().any(|b| b.result.as_ref().is_some_and(|r| r.text == "one\ntwo\n"))
    });
    settle(&mut app.rt);
    press_last_labelled(&mut app.rt, "Show the shell call");
    settle(&mut app.rt);
    app.keep(held);
}

fn asked(app: &mut TestApp) {
    crate::chat::codex::first_send(app, "Write a greeting");
    app.pump_until("OpenCode's card", |rt| rt.find("card-option-2").is_some());
    settle(&mut app.rt);
}

/// The second card of the turn, which changes the file the first one made, with words for the no.
fn words_typed(app: &mut TestApp, _: (f32, f32)) {
    asked(app);
    crate::chat::past_dwell(app);
    click(&mut app.rt, "card-option-0");
    app.pump_until("the second card", |rt| elements(rt).text("card-diff").is_some_and(|d| d.contains("+ there.")));
    settle(&mut app.rt);
    crate::chat::past_dwell(app);
    type_text(&mut app.rt, "Say it in French");
    settle(&mut app.rt);
}

fn question(app: &mut TestApp, size: (f32, f32)) {
    words_typed(app, size);
    crate::chat::enter(&mut app.rt);
    app.pump_until("the turn over", crate::chat::opencode::idle);
    type_text(&mut app.rt, "Ask me two things");
    crate::chat::enter(&mut app.rt);
    app.pump_until("the question", |rt| rt.find("card-option-1").is_some());
    // The service runs on the wall's clock, so only a card past its dwell keeps one state while the case is drawn.
    crate::chat::past_dwell(app);
    settle(&mut app.rt);
}

fn queued(app: &mut TestApp, _: (f32, f32)) {
    let held = hold(app, "Seventy-eight.");
    crate::chat::codex::first_send(app, "Count to twelve");
    app.pump_until("a turn of OpenCode's", |rt| rt.state.session().chat().is_some_and(|c| !c.live.blocks().is_empty()));
    type_text(&mut app.rt, "Then say done");
    crate::chat::queue(&mut app.rt);
    app.pump_until("it waits", |rt| elements(rt).has("queued-send-now"));
    settle(&mut app.rt);
    app.keep(held);
}

/// The user stopped OpenCode's service in the middle of a turn, which waits for it.
fn stopped(app: &mut TestApp, _: (f32, f32)) {
    let end = app.service.as_ref().unwrap().hold_end();
    crate::chat::codex::first_send(app, "Count to two in the shell");
    app.pump_until("the call", |rt| crate::chat::codex::live_tools(rt) == ["shell"]);
    drop(end);
    let cause = |rt: &rune::Runtime<ccm_ui::WindowShell>| rt.state.session().chat()?.activity.as_ref()?.retry_cause.clone();
    app.pump_until("the service stopped", |rt| cause(rt).as_deref() == Some("service_stopped"));
    settle(&mut app.rt);
    let row = app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some("activity-phrase")).unwrap();
    assert!(!row.text_cut, "what to do is cut from {:?}", row.text);
}

/// The default saved for new sessions names a model that is gone.
fn refused(app: &mut TestApp, _: (f32, f32)) {
    crate::chat::opencode::saved_default(app, "stub/gone", None);
    crate::chat::codex::first_send(app, "Say done");
    app.pump_until("the refusal", |rt| elements(rt).has("chat-notice"));
    settle(&mut app.rt);
}
