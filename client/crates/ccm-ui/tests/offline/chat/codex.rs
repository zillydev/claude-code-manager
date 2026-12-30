//! A Codex session over `codex app-server` traces recorded on 0.175.0 (`codex-wire/turn-*`): a new session's first
//! send names Codex to core, follows the thread Codex mints and streams its calls live under a composer, and each item
//! hands over to its rollout line once Codex flushes it, drawn once; a Stop interrupts the turn Codex named; a failed
//! turn shows its notice once; an approval and a question (`codex-wire/ask-*`) are cards answered from the window.

use ccm_domain::Provider;
use ccm_ui::WindowShell;
use rune::Runtime;

use super::{box_text, enter, past_dwell};
use crate::support::{Replay, Seed, TALL, TestApp, click, elements, escape, new_session, settle, type_text};
use crate::test_app::fixtures::FIXTURES;

/// The threads the traces' `thread/start` minted.
const TOOLS_THREAD: &str = "01a25f66-8f8f-7f93-bc33-db7fbe069b26";
const STOPPED_THREAD: &str = "01a25f66-c190-7d70-a5e9-83798f6e4ecd";
/// The tool trace's prompt, as its rollout holds it.
pub(crate) const TOOLS_PROMPT: &str =
    "Run `ls` in this folder, then append the line `gamma` to notes.txt using a patch edit, then reply \"done\".";

/// An empty Codex home beside the Claude fixtures (whose folders a new session starts in), new sessions on Codex, and
/// every `codex app-server` playing `play`.
pub(crate) fn seed(play: Replay) -> Seed {
    let home = |root: &std::path::Path, _: &mut crate::test_app::Ids| {
        std::fs::create_dir_all(root.join("codex/sessions")).unwrap_or_else(|e| panic!("{e}"));
    };
    Seed::new().copy(home).size(TALL).settings(|c| c.ui.default_new_provider = Provider::Codex).replay_codex(play)
}

/// A new session's first prompt, sent; returns the id the client minted for it.
pub(crate) fn first_send(app: &mut TestApp, text: &str) -> ccm_domain::SessionId {
    new_session(&mut app.rt);
    app.pump_until("the new session", |rt| elements(rt).has("start-title"));
    let minted = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("no session"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, text);
    enter(&mut app.rt);
    minted
}

/// What the `codex app-server` replays read.
fn wire(app: &TestApp) -> String {
    std::fs::read_to_string(app.config.path().join("cli/stdin-codex.log")).unwrap_or_default()
}

fn on(rt: &Runtime<WindowShell>, thread: &str) -> bool {
    rt.state.session().active_id().is_some_and(|id| id.as_str() == thread)
}

pub(crate) fn live_tools(rt: &Runtime<WindowShell>) -> Vec<String> {
    let blocks = rt.state.session().chat().map(|c| c.live.blocks().to_vec()).unwrap_or_default();
    blocks.into_iter().filter_map(|b| b.tool_name).collect()
}

#[test]
fn a_codex_first_send_follows_its_thread_streams_under_a_composer_and_hands_each_item_over_once() {
    let rollout = format!("{FIXTURES}/codex-wire/turn-tools-0.175.0.rollout.jsonl");
    let play = Replay::new("codex-wire/turn-tools-0.175.0").hold("ended", "turn/completed").flags(&[
        "--append",
        &rollout,
        "--before",
        "turn/completed",
    ]);
    let mut app = seed(play).start();
    let minted = first_send(&mut app, TOOLS_PROMPT);
    app.pump_until("Codex's thread", |rt| on(rt, TOOLS_THREAD));
    let provider = app
        .rt
        .state
        .session()
        .data()
        .created
        .get(&minted)
        .or_else(|| app.rt.state.session().data().created.values().last())
        .and_then(|c| c.provider);
    assert_eq!(provider, Some(Provider::Codex), "the first send named Codex to core");
    assert!(wire(&app).contains("\"method\":\"thread/start\""), "{}", wire(&app));

    app.hold("ended");
    app.pump_until("every call live", |rt| live_tools(rt).len() == 4);
    assert_eq!(live_tools(&app.rt), ["exec_command", "exec_command", "apply_patch", "exec_command"]);
    let tree = elements(&app.rt);
    assert!(tree.has("composer"), "a Codex session is chatted with");
    assert!(!tree.has("read-only-banner"));
    assert_eq!(app.rt.state.session().chat_provider(), Some(Provider::Codex));

    crate::support::press_labelled(&mut app.rt, "Show the exec_command call");
    settle(&mut app.rt);
    crate::support::press_labelled(&mut app.rt, "Show the exec_command call");
    settle(&mut app.rt);
    let live = elements(&app.rt);
    let results = live.texts_under("main");
    assert_eq!(results.iter().filter(|t| t.contains("alpha")).count(), 1, "show the live output under its call: {results:?}");
    app.release("ended");
    app.pump_until("the turn on disk and nothing live", |rt| {
        rt.state.session().chat().is_some_and(|c| c.live.blocks().is_empty() && c.live.prompts().is_empty())
            && !rt.state.session().transcript_view().turns().is_empty()
    });
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    let texts = tree.texts_under("main");
    assert_eq!(texts.iter().filter(|t| t.contains("alpha")).count(), 1, "keep the expanded output through handoff: {texts:?}");
    assert_eq!(texts.iter().filter(|t| **t == "done").count(), 1, "the answer once: {texts:?}");
    assert_eq!(texts.iter().filter(|t| **t == TOOLS_PROMPT).count(), 1, "the prompt once: {texts:?}");
}

#[test]
fn a_stop_interrupts_the_turn_codex_named() {
    let play = Replay::new("codex-wire/turn-interrupt-0.175.0").hold("streaming", "item/agentMessage/delta");
    let mut app = seed(play).start();
    first_send(&mut app, "Write a story.");
    app.pump_until("Codex's thread", |rt| on(rt, STOPPED_THREAD));
    app.hold("streaming");
    escape(&mut app.rt);
    app.release("streaming");
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || wire(&app).contains("\"method\":\"turn/interrupt\""));
    assert!(stopped, "Esc asks Codex to interrupt: {}", wire(&app));
    let line = wire(&app).lines().find(|l| l.contains("turn/interrupt")).map(str::to_owned).unwrap_or_default();
    assert!(line.contains("\"turnId\":\"01a25f66-c1a2-7263-8d15-2d8b6a188bfa\""), "the turn Codex named: {line}");
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| c.run == ccm_domain::backend::chat::RunState::Idle));
    assert_eq!(box_text(&app.rt), "", "a stopped prompt stays in the transcript, not the box");
}

#[test]
fn a_failed_codex_turn_shows_its_notice_once() {
    let mut app = seed(Replay::new("codex-wire/turn-failed-0.175.0")).start();
    first_send(&mut app, "Say hi.");
    app.pump_until("the failure's notice", |rt| elements(rt).has("chat-notice"));
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    let notices = tree.texts_under("main").into_iter().filter(|t| t.contains("gpt-nonexistent-9")).count();
    assert_eq!(notices, 1, "one notice: {:?}", tree.texts_under("chat-notice"));
}

/// The recorded prompts of the ask traces.
pub(crate) const COMMAND_PROMPT: &str =
    "Run the shell command `touch ../outside-made.txt` (it writes outside this folder, so it needs approval), then reply \"done\".";
pub(crate) const PATCH_PROMPT: &str =
    "Append the line `gamma` to notes.txt using a patch edit (apply_patch). If the edit is refused, reply \"skipped\" and stop.";
pub(crate) const QUESTION_PROMPT: &str = "I want a tiny hello-world CLI. Before planning anything, ask me which language to use (offer Rust and Go) with your question tool, then give a two-line plan.";

/// A new session's first prompt on Codex playing `trace`, its card shown.
pub(crate) fn at_card(trace: &str, prompt: &str) -> TestApp {
    let mut app = seed(Replay::new(trace)).start();
    first_send(&mut app, prompt);
    app.pump_until("Codex's card", |rt| rt.find("card-option-0").is_some());
    app
}

#[test]
fn a_codex_approval_is_a_card_whose_allow_reaches_codex_on_its_request_id() {
    let mut app = at_card("codex-wire/ask-command-0.175.0", COMMAND_PROMPT);
    let tree = elements(&app.rt);
    let options = tree.texts_under("chat-card");
    assert!(options.iter().any(|t| t.starts_with("Allow")) && options.iter().any(|t| t.starts_with("Deny and stop")), "{options:?}");
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-0");
    let answered =
        ccm_core::timing::poll_until(crate::test_app::NEVER, || wire(&app).contains(r#"{"id":0,"result":{"decision":"accept"}}"#));
    assert!(answered, "Allow is `accept` on request 0: {}", wire(&app));
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| c.run == ccm_domain::backend::chat::RunState::Idle));
    assert!(app.rt.find("chat-card").is_none(), "the card left");
}

#[test]
fn a_codex_question_is_a_card_whose_choice_reaches_codex_by_the_question_s_id() {
    let mut app = at_card("codex-wire/ask-question-0.175.0", QUESTION_PROMPT);
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-0");
    let want = r#"{"id":0,"result":{"answers":{"language":{"answers":["Rust (Recommended)"]}}}}"#;
    let answered = ccm_core::timing::poll_until(crate::test_app::NEVER, || wire(&app).contains(want));
    assert!(answered, "the option's label under the question's id: {}", wire(&app));
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| c.run == ccm_domain::backend::chat::RunState::Idle));
}

#[test]
fn a_live_image_opens_from_the_completed_call_even_if_the_file_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.png");
    std::fs::write(&path, crate::test_app::screenshots::png(320, 160, 1)).unwrap();
    let trace = "codex-wire/turn-tools-0.175.0";
    let mut play = Replay::new(trace).hold("ended", "turn/completed");
    let wire = std::fs::read_to_string(format!("{FIXTURES}/{trace}.jsonl")).unwrap();
    for line in wire.lines().filter(|l| l.contains("tail -n 1 notes.txt") && l.contains("commandExecution")) {
        let mut record: serde_json::Value = serde_json::from_str(line).unwrap();
        let item = &mut record["msg"]["params"]["item"];
        *item = serde_json::json!({"type":"imageView","id":item["id"],"path":path});
        play = play.edit(line, &record.to_string());
    }
    let mut app = seed(play).start();
    first_send(&mut app, TOOLS_PROMPT);
    app.hold("ended");
    app.pump_until("the live preview", |rt| {
        rt.state.session().chat().is_some_and(|c| c.live.blocks().iter().any(|b| b.result.as_ref().is_some_and(|r| !r.images.is_empty())))
    });
    std::fs::remove_file(path).unwrap();
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    crate::support::press_labelled(&mut app.rt, "Show the view_image call");
    settle(&mut app.rt);
    crate::support::press_labelled(&mut app.rt, "Image 1, click to view");
    let [.., w, h] = crate::support::rect(&app.rt, "lightbox-image");
    assert!(w > 0.0 && (w / h - 2.0).abs() < 0.05, "open the live result at its recorded aspect ratio");
    app.release("ended");
}
