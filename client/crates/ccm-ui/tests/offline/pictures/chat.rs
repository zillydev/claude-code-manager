//! The chat dock's picture cases over hosts `ccm-replay` plays: a prompt sent with an image before its CLI runs (the
//! image under the live prompt), a Claude reply streaming
//! (the live reply under its head, the working dot, Stop) and writing with the caret in the box, a streaming reply's
//! Mermaid fence open on its header (an empty place, not its source), text typed mid-turn beside Interrupt, Queue and
//! Steer, prompts queued behind a running turn, a held prompt `Queued` beside a steer `Steering…`, a rate limit's and a crash's notices, a crash handing back two queued prompts' images (one an image
//! alone) to the box's attachments beside the text, a draft past
//! the box's cap beside its scroll bar, and (`SHORT`, at the smallest and the narrow window) the header and the box on
//! screen over a long draft: behind queued prompts, under a permission card squeezed to its floor, on the start screen;
//! and (`NARROW_PANE`) the chip, the model panel and the mid-turn buttons as glyphs in a narrow pane. A new session's start screen is `chat_menus`'.

use ccm_domain::SessionState::{AwaitingInput, Idle, Running};
use ccm_ui::WindowShell;
use rune::Runtime;

use super::{Case, plain};
use crate::chat::images::{attached, paste};
use crate::chat::{HOSTED, enter, queue, show, text_of};
use crate::support::{BEFORE_RESULT, BEFORE_RUNNING, Replay, Seed, TestApp, click, settle, type_text};

pub const CASES: [Case; 11] = [
    Case { name: "chat-sent-image", seed: sending, setup: sent_image, shows: &["images", "image-0"], sidebar: false },
    Case {
        name: "chat-streaming-claude",
        seed: streaming,
        setup: claude_streaming,
        shows: &["dock", "activity-mark", "chat-action"],
        sidebar: false,
    },
    Case { name: "chat-writing", seed: streaming, setup: writing, shows: &["dock", "activity-writing"], sidebar: false },
    Case { name: "chat-mermaid-open", seed: mermaid_open, setup: fence_open, shows: &["dock", "activity-mark"], sidebar: false },
    Case {
        name: "chat-mid-turn",
        seed: streaming,
        setup: mid_turn,
        shows: &["chat-interrupt", "chat-queue", "chat-action", "context"],
        sidebar: false,
    },
    Case { name: "chat-queued", seed: streaming, setup: queued, shows: &["queue-tray", "queued-text"], sidebar: false },
    Case {
        name: "chat-steering",
        seed: sleeping,
        setup: queued_and_steering,
        shows: &["queue-tray", "queued-label", "queued-actions"],
        sidebar: false,
    },
    Case { name: "chat-rate-limit", seed: rate_limited, setup: |app, _| replied(app, Idle), shows: &["chat-notice"], sidebar: false },
    Case { name: "chat-crash", seed: crashing, setup: crash, shows: &["chat-notice", "notice-detail"], sidebar: false },
    Case {
        name: "chat-returned-images",
        seed: crashing_held,
        setup: returned_images,
        shows: &["attachments", "attachment-0", "attachment-1", "composer-box"],
        sidebar: false,
    },
    Case { name: "chat-long-draft", seed: plain, setup: long_draft, shows: &["composer-box"], sidebar: false },
];

/// At the smallest window and the narrow one.
pub const SHORT: [Case; 3] = [
    Case {
        name: "chat-short-queued",
        seed: streaming,
        setup: queued_typed,
        shows: &["queue-tray", "composer-box", "session-header"],
        sidebar: false,
    },
    Case {
        name: "chat-short-permission",
        seed: permission,
        setup: permission_typed,
        shows: &["chat-card", "composer-box", "session-header"],
        sidebar: false,
    },
    Case { name: "chat-short-start", seed: plain, setup: start_typed, shows: &["composer-box"], sidebar: false },
];

/// At the smallest window in 16 pt type, where the pane is under 30 em (`Theme::chat_narrow`): the chip's tail, the
/// context figure and the activity row's tokens and cause drop out, while a turn runs and once it ended; and the model
/// panel over that chip.
pub const NARROW_PANE: [Case; 6] = [
    Case {
        name: "chat-narrow-mid-turn",
        seed: || large(streaming()),
        setup: narrow_mid_turn,
        shows: &["chat-interrupt", "chat-queue", "chat-action", "chip-text"],
        sidebar: false,
    },
    Case {
        name: "chat-narrow-running",
        seed: || large(streaming()),
        setup: narrow_streaming,
        shows: &["dock", "activity-mark", "chat-action", "chip-text"],
        sidebar: false,
    },
    Case {
        name: "chat-narrow-ended",
        seed: || large(Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply"))),
        setup: narrow_ended,
        shows: &["dock", "activity-ended", "chip-text"],
        sidebar: false,
    },
    Case {
        name: "chat-model-narrow",
        seed: || large(super::chat_menus::hosted()),
        setup: super::chat_menus::model_narrow,
        shows: &["model-menu", "model-strip", "ultracode-off", "model-default", "chip-text"],
        sidebar: false,
    },
    Case {
        name: "chat-model-codex-narrow",
        seed: || large(crate::chat::start_tabs::every_cached()),
        setup: |app, _| {
            super::chat_menus::codex_tab(app, "persistent");
            assert_narrow(app);
        },
        shows: &["model-menu", "model-tab-codex", "model-strip", "level-persistent", "model-default", "chip-text"],
        sidebar: false,
    },
    Case {
        name: "chat-stash-narrow",
        seed: || large(super::chat_menus::hosted()),
        setup: super::chat_menus::stash_narrow,
        shows: &["composer-box", "stash-chip", "stash-count"],
        sidebar: false,
    },
];

/// `seed` in 16 pt type, the size `NARROW_PANE` needs.
fn large(seed: Seed) -> Seed {
    seed.settings(|c| c.typography.font_size = 16)
}

/// Fails unless the main pane is narrow, so a `NARROW_PANE` case can never draw the wide layout unnoticed.
pub(super) fn assert_narrow(app: &TestApp) {
    let [_, _, w, _] = crate::support::rect(&app.rt, "main");
    let t = ccm_ui::tokens::theme(app.rt.state.session().config(), true);
    assert!(t.chat_narrow(w), "the pane is {w} pt wide, not under 30 em: give the case a larger font or a smaller window");
}

fn narrow_streaming(app: &mut TestApp, size: (f32, f32)) {
    claude_streaming(app, size);
    assert_narrow(app);
}

fn narrow_mid_turn(app: &mut TestApp, size: (f32, f32)) {
    mid_turn(app, size);
    assert_narrow(app);
    let side = app.rt.state.session().chat_side_buttons(true);
    assert!(side.iter().all(|b| b.label.is_none()), "glyphs alone beside Steer: {side:?}");
}

fn narrow_ended(app: &mut TestApp, _: (f32, f32)) {
    replied(app, Idle);
    assert_narrow(app);
}

/// `HOSTED`'s reply held before its result: streamed, not ended.
fn streaming() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT))
}

/// `HOSTED`'s Mermaid reply held with its fence open on `flowchart TD`, before its first node.
fn mermaid_open() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-mermaid-boundaries").hold("fence", "A[Prompt typed\""))
}

/// `HOSTED`'s CLI held before it says its turn runs: what was sent draws live, nothing of the reply yet.
fn sending() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply").hold("running", BEFORE_RUNNING))
}

/// A prompt sent with a pasted image, its CLI yet to say it runs: the image under the live prompt's bubble.
fn sent_image(app: &mut TestApp, _: (f32, f32)) {
    show(app, HOSTED);
    paste(app, 48);
    attached(app, 1);
    type_text(&mut app.rt, "What is on this?");
    enter(&mut app.rt);
    app.hold("running");
    let drawn =
        |rt: &Runtime<WindowShell>| rt.elements().iter().any(|e| !e.exiting && e.label.as_deref() == Some("Image 1, click to view"));
    app.pump_until("the sent image decoded under the live prompt", drawn);
    settle(&mut app.rt);
}

fn rate_limited() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/errors-rate-limit"))
}

fn crashing() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply").flags(&["--exit-code", "134", "--before", BEFORE_RESULT]))
}

/// `crashing`, held before its result so prompts queue behind the turn first.
fn crashing_held() -> Seed {
    let flags = ["--exit-code", "134", "--before", BEFORE_RESULT];
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT).flags(&flags))
}

fn permission() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/perm-bash"))
}

/// `HOSTED` shown, a prompt sent from its box, and its host come to `state`.
pub(super) fn replied(app: &mut TestApp, state: ccm_domain::SessionState) {
    show(app, HOSTED);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.until_host(HOSTED, state);
    settle(&mut app.rt);
}

/// `replied` up to the held point, the reply streamed under its head.
fn claude_streaming(app: &mut TestApp, _: (f32, f32)) {
    show(app, HOSTED);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.hold("end");
    app.until_host(HOSTED, Running);
    app.pump_until("the live reply", |rt| rt.state.session().chat().is_some_and(|c| !c.live.blocks().is_empty()));
    settle(&mut app.rt);
}

/// The Mermaid reply streamed up to its held fence.
fn fence_open(app: &mut TestApp, _: (f32, f32)) {
    show(app, HOSTED);
    type_text(&mut app.rt, "Draw it.");
    enter(&mut app.rt);
    app.hold("fence");
    let held = |rt: &Runtime<WindowShell>| {
        rt.state.session().chat().is_some_and(|c| c.live.blocks().iter().any(|b| b.text.ends_with("flowchart TD\n    ")))
    };
    app.pump_until("the open fence", held);
    settle(&mut app.rt);
}

/// The reply streaming, the caret in the box.
fn writing(app: &mut TestApp, size: (f32, f32)) {
    claude_streaming(app, size);
    click(&mut app.rt, "composer");
    settle(&mut app.rt);
    assert_eq!(text_of(&app.rt, "activity-phrase").as_deref(), Some("Writing"));
}

/// Text typed while the reply streams: Interrupt and Queue beside Steer.
fn mid_turn(app: &mut TestApp, size: (f32, f32)) {
    claude_streaming(app, size);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Actually, skip the slow integration tests");
    settle(&mut app.rt);
}

/// `HOSTED` running `sleep 20` (`interrupt-queued`), which says `queued` of the one prompt written behind it.
fn sleeping() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/interrupt-queued"))
}

/// A prompt the client holds `Queued`, with its buttons, over a steer Claude holds, `Steering…` with none.
fn queued_and_steering(app: &mut TestApp, _: (f32, f32)) {
    show(app, HOSTED);
    type_text(&mut app.rt, "Run the bash command `sleep 20` and then say done.");
    enter(&mut app.rt);
    app.until_host(HOSTED, Running);
    type_text(&mut app.rt, "Then the docs.");
    queue(&mut app.rt);
    type_text(&mut app.rt, "Skip the slow integration tests.");
    enter(&mut app.rt);
    let both = |rt: &Runtime<WindowShell>| {
        let rows = rt.state.session().chat_queued();
        rows.len() == 2 && !rows[0].sending && !rows[0].steering && rows[1].steering
    };
    app.pump_until("a queued row over a steering one", both);
    settle(&mut app.rt);
}

/// Three prompts behind the running reply.
fn queued(app: &mut TestApp, size: (f32, f32)) {
    claude_streaming(app, size);
    for text in ["Then the docs.", "Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        queue(&mut app.rt);
    }
    app.pump_until("three queued", |rt| crate::chat::queued_texts(rt).len() == 3);
    settle(&mut app.rt);
}

/// Queued, with a draft long enough to grow the box to its cap.
fn queued_typed(app: &mut TestApp, size: (f32, f32)) {
    queued(app, size);
    type_text(&mut app.rt, &["A draft that runs on."; 12].join("\n"));
    settle(&mut app.rt);
}

fn crash(app: &mut TestApp, _: (f32, f32)) {
    show(app, HOSTED);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.pump_until("the crash's notice", |rt| crate::support::elements(rt).has("notice-detail"));
    settle(&mut app.rt);
}

/// A prompt with an image and an image alone queued behind the turn, then the crash: both images back on the box, its
/// text beside them.
fn returned_images(app: &mut TestApp, _: (f32, f32)) {
    show(app, HOSTED);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.hold("end");
    app.until_host(HOSTED, Running);
    for (side, text) in [(48, "What is on this?"), (32, "")] {
        paste(app, side);
        attached(app, 1);
        type_text(&mut app.rt, text);
        queue(&mut app.rt);
    }
    crate::chat::queued_in_host(app, 2);
    app.release("end");
    let drawn = |rt: &Runtime<WindowShell>| (0..2).all(|at| rt.state.session().attachment_thumb(at).is_some_and(|t| t.image.is_some()));
    app.pump_until("both images back on the box, drawn", drawn);
    settle(&mut app.rt);
}

/// A draft past the box's cap: it scrolls beside the classic bar.
fn long_draft(app: &mut TestApp, _: (f32, f32)) {
    show(app, HOSTED);
    type_text(&mut app.rt, &["A draft that runs on and on."; 14].join("\n"));
    settle(&mut app.rt);
}

/// A permission card over a long draft: the card and the box both squeezed to their floors.
fn permission_typed(app: &mut TestApp, _: (f32, f32)) {
    replied(app, AwaitingInput);
    type_text(&mut app.rt, &["Say what to do instead."; 12].join("\n"));
    settle(&mut app.rt);
}

/// A new Claude session in the web app's folder: its start screen.
fn start(app: &mut TestApp, _: (f32, f32)) {
    let cwd = app.listed("inbox/login").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| crate::support::elements(rt).has("start-title"));
    settle(&mut app.rt);
}

fn start_typed(app: &mut TestApp, size: (f32, f32)) {
    start(app, size);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, &["A first prompt that runs on."; 12].join("\n"));
    settle(&mut app.rt);
}
