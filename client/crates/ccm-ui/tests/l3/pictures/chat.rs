//! The chat dock's picture cases: a new session's start screen, a Claude and an Agy reply streaming (the live reply under its head, the
//! working dot, Stop), an Agy tool call live under the header its input gives, a Claude Read call opened while it streams, a streamed
//! Claude Edit's diff Truncated opens, a Claude reply writing under the activity row's `activity-writing`, three prompts queued behind a
//! running turn, a prompt still sending behind a CLI that is starting, a rate limit's and a crash's notices, Agy's failed reply over an
//! upstream error (`end_turn`), a retry's countdown on the activity row, a pasted and a dropped image's chips over the box, a draft past
//! the box's cap beside its scroll bar, Agy working in the background after its turn and an old Agy holding a mid-turn prompt in the tray,
//! and (`SHORT`, at the smallest and the narrow window) the header and the box on screen over a long draft: behind three queued prompts,
//! under a permission card squeezed to its floor, on the start screen.
use std::path::PathBuf;

use ccm_core::fake::ScenarioData;
use ccm_core::fake::hooks::LIVE;
use ccm_core::timing::FAKE_SCENARIO_START;
use ccm_domain::Provider;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_ui::State;
use rune::{ClipboardContent, ClipboardImage, Runtime};

use super::{Case, backend};
use crate::chat::{PNG, SHOT, attached, enter, show, text_of};
use crate::session_rows::ns;
use crate::support::{click, press_labelled, rect, settle, sid, type_text};
use crate::transcript::{first_idle, open};

pub const CASES: [Case; 17] = [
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
        name: "chat-agy-tool-live",
        scenario: "agy-streaming",
        data: agy_tool,
        setup: agy_streaming,
        shows: &["tool-name", "tool-summary"],
        sidebar: false,
    },
    Case {
        name: "chat-streaming-open-call",
        scenario: "claude-streaming",
        data: live_call,
        setup: open_call,
        shows: &["dock", "input-box"],
        sidebar: false,
    },
    Case {
        name: "chat-streaming-edit",
        scenario: "claude-streaming",
        data: live_edit,
        setup: truncated_edit,
        shows: &["dock", "heading"],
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
    Case {
        name: "chat-writing",
        scenario: "claude-streaming",
        data: plain,
        setup: writing,
        shows: &["activity-writing", "chat-action"],
        sidebar: false,
    },
    Case {
        name: "chat-attachments",
        scenario: "idle",
        data: shot,
        setup: attachments,
        shows: &["attachment-0", "attachment-1"],
        sidebar: false,
    },
    Case {
        name: "chat-long-draft",
        scenario: "idle",
        data: plain,
        setup: long_draft,
        shows: &["composer-box", "composer"],
        sidebar: false,
    },
    Case { name: "chat-sending", scenario: "idle", data: plain, setup: sending, shows: &["queue-tray", "queued-label"], sidebar: false },
    Case {
        name: "chat-agy-detached",
        scenario: "agy-detached",
        data: plain,
        setup: detached,
        shows: &["activity-phrase", "composer-box"],
        sidebar: false,
    },
    Case {
        name: "chat-agy-old-held",
        scenario: "agy-old",
        data: plain,
        setup: held,
        shows: &["queue-tray", "queued-text"],
        sidebar: false,
    },
];

/// Run at `ccm_ui::tokens::MIN_WINDOW` and `NARROW` (`super::SHORT_SIZES`), where a long draft squeezes the dock.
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

/// `agy-streaming` held once its first block, a `manage_task` call, has stopped and before the file holds it.
fn agy_tool(d: &mut ScenarioData) {
    use ccm_core::fake::{Beat, DriverScript, Reply};
    let reply = Reply::new(vec![Beat::tool("manage_task", r#"{"Action":"status","TaskId":"task-3"}"#, "Running."), Beat::text("It runs.")]);
    d.scripts.insert(sid(&ns(0x301)), DriverScript::agy(vec![reply]));
    d.live[0].hold = vec![ccm_core::fake::hooks::SETTLE.into()];
}

/// `claude-streaming` held mid-Read, its thinking settled: the call continues the file's reply.
fn live_call(d: &mut ScenarioData) {
    if let Some(l) = d.live.first_mut() {
        l.hold = vec![format!("{}-1", ccm_core::fake::hooks::STREAM)];
    }
}

/// The streaming Read call opened from its header: its input, and nothing yet where its result will go.
fn open_call(rt: &mut Runtime<State>, size: (f32, f32)) {
    claude_streaming(rt, size);
    press_labelled(rt, "Show the Read call");
}

/// `claude-streaming` replying with an Edit, held once its input is whole and before the file holds it.
fn live_edit(d: &mut ScenarioData) {
    use ccm_core::fake::{Beat, DriverScript, Reply};
    let input =
        r#"{"file_path":"/fake/code/web-app/src/cache.rs","old_string":"let hits = 0;\n","new_string":"let hits = cache.len();\n"}"#;
    let reply = Reply::new(vec![Beat::tool("Edit", input, "The file has been updated.")]);
    d.scripts.insert(sid(&ns(0x201)), DriverScript::claude(vec![reply]));
    d.live[0].hold = vec![ccm_core::fake::hooks::SETTLE.into()];
}

/// The streamed Edit in Truncated, which opens its diff: its heading and lines while the call is live.
fn truncated_edit(rt: &mut Runtime<State>, size: (f32, f32)) {
    rt.update(|s, _| s.set_mode("truncated"));
    claude_streaming(rt, size);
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

/// The reply streaming, the caret in the box.
fn writing(rt: &mut Runtime<State>, _: (f32, f32)) {
    show(rt, &sid(&ns(0x201)));
    assert_eq!(text_of(rt, "activity-phrase").as_deref(), Some("Writing"));
}

/// `idle` with an image file on the fake's disk to drop.
fn shot(d: &mut ScenarioData) {
    d.images.insert(SHOT.to_owned(), ImageAttachment { media_type: "image/png".to_owned(), base64: PNG.to_owned() });
}

/// A checkered image pasted into the box, then a file dropped on it, over a line of text.
fn attachments(rt: &mut Runtime<State>, _: (f32, f32)) {
    show(rt, &sid(first_idle()));
    type_text(rt, "What is on these?");
    let pixels: Vec<u8> = (0..16 * 16).flat_map(|i| if (i / 16 + i % 16) % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] }).collect();
    let Some(image) = ClipboardImage::from_rgba(16, 16, &pixels) else { panic!("a 16×16 image") };
    rt.paste_content(ClipboardContent::default().with_image(image));
    rt.frame(0.0);
    attached(rt, 1);
    let [x, y, w, h] = rect(rt, "composer-box");
    rt.drop_files(vec![PathBuf::from(SHOT)], Some((x + w / 2.0, y + h / 2.0)));
    attached(rt, 2);
    settle(rt);
}

/// A draft past the box's cap: it scrolls beside the classic bar.
fn long_draft(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, first_idle());
    click(rt, "composer");
    type_text(rt, &["A draft that runs on and on."; 14].join("\n"));
    settle(rt);
}

/// A first prompt to a CLI held before it starts, then a second behind it: the CLI has read neither, so the second's
/// row still says "Sending…".
fn sending(rt: &mut Runtime<State>, _: (f32, f32)) {
    let (fake, id) = (backend(), sid(first_idle()));
    fake.hooks().hold(&id, LIVE);
    show(rt, &id);
    type_text(rt, "Start the work.");
    enter(rt);
    if !fake.hooks().wait_parked(&id, LIVE, FAKE_SCENARIO_START) {
        panic!("{id}'s host never parked at {LIVE}");
    }
    type_text(rt, "And then the docs.");
    enter(rt);
    settle(rt);
    let rows = rt.state.chat_queued();
    assert!(rows.len() == 1 && rows[0].sending, "{:?}", rows.iter().map(|q| (&q.text, q.sending)).collect::<Vec<_>>());
}

/// The turn has ended and Agy still works in the background.
fn detached(rt: &mut Runtime<State>, _: (f32, f32)) {
    show(rt, &sid(&ns(0xe01)));
    settle(rt);
    assert_eq!(text_of(rt, "activity-phrase").as_deref(), Some("Antigravity is working in the background"));
}

/// agy 1.4.9 cannot be steered, so a prompt sent mid-turn waits in the tray.
fn held(rt: &mut Runtime<State>, _: (f32, f32)) {
    show(rt, &sid(&ns(0xe11)));
    type_text(rt, "Then update the docs.");
    enter(rt);
    settle(rt);
}
