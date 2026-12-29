//! Prompts sent mid-turn through the hosts layer: a queued one the client holds and shows queued, an Interrupt's that
//! stops the turn and runs ahead of the queue, and every one the CLI never took back in the composer exactly once when
//! the host goes, however it goes: a crash, a Close, a window closing (kept on disk, no window left) or the quit (kept
//! on disk, whatever is open); each with its images, an image alone included.

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{
    ChatCommand, ChatEvent, ImageAttachment, PromptId, PromptStage, ReturnedPrompt, RunState, SendMode, returned_texts,
};
use ccm_domain::session::Provider;
use ccm_domain::{Command, SessionId};

use super::Harness;
use super::script::{Factory, Scripted, next};
use crate::MAIN;

const THREE: [&str; 3] = ["two", "three", "four"];

/// A Claude host running `one`'s turn with three steers written behind it, unread.
fn three_behind(h: &mut Harness, started: &std::sync::mpsc::Receiver<Scripted>) -> (SessionId, Scripted) {
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(started);
    host.say(ChatEvent::Prompt { prompt: one, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    for text in THREE {
        h.steer(&s, MAIN, text);
    }
    let behind: Vec<(String, bool)> = THREE.iter().map(|t| (t.to_string(), true)).collect();
    assert_eq!(host.prompts()[1..], behind, "written behind the turn for Claude to take in");
    (s, host)
}

#[test]
fn a_crash_returns_the_prompts_it_never_read() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, host) = three_behind(&mut h, &started);
    host.crash();
    assert_eq!(h.returned_texts(&s), THREE, "oldest first, the running one kept");
}

fn shot(n: &str) -> ImageAttachment {
    ImageAttachment { media_type: "image/png".into(), base64: n.into() }
}

/// A Claude host running a turn with a steer with images and an image alone written behind it: what they return as.
fn images_behind(h: &mut Harness, started: &std::sync::mpsc::Receiver<Scripted>) -> (SessionId, Scripted, Vec<ReturnedPrompt>) {
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(started);
    host.say(ChatEvent::Prompt { prompt: one, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    let back = vec![
        ReturnedPrompt { text: "look at these".into(), images: vec![shot("a"), shot("b")] },
        ReturnedPrompt { text: String::new(), images: vec![shot("alone")] },
    ];
    for r in &back {
        let prompt = PromptId(uuid::Uuid::new_v4().to_string());
        h.chat(&s, MAIN, ChatCommand::Send { prompt, text: r.text.clone(), images: r.images.clone(), mode: SendMode::Steer });
    }
    assert_eq!(host.prompts().len(), 3, "written behind the turn");
    (s, host, back)
}

#[test]
fn a_crash_returns_each_prompts_images_to_the_window() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, host, back) = images_behind(&mut h, &started);
    host.crash();
    assert_eq!(h.returned_prompts(&s), back, "images beside their texts, the image alone too");
}

#[test]
fn a_closed_window_keeps_their_images_on_disk_until_taken() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, _host, back) = images_behind(&mut h, &started);
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    h.chat(&s, MAIN, ChatCommand::Close { force: true });
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(h.returned_prompts(&s).is_empty(), "no window to hand them to");
    h.window("window#2");
    h.chat(&s, "window#2", ChatCommand::TakeReturned);
    assert_eq!(h.returned_prompts(&s), back);
}

#[test]
fn a_close_returns_them_once_to_the_window() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, _host) = three_behind(&mut h, &started);
    h.chat(&s, MAIN, ChatCommand::Close { force: false });
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert_eq!(h.returned_texts(&s), THREE, "returned at the close, never again at the exit");
}

#[test]
fn a_closed_window_keeps_them_on_disk_until_taken() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, host) = three_behind(&mut h, &started);
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    h.chat(&s, MAIN, ChatCommand::Close { force: true });
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(host.closed() && h.returned_texts(&s).is_empty(), "no window to hand them to");
    h.window("window#2");
    h.chat(&s, "window#2", ChatCommand::TakeReturned);
    assert_eq!(h.returned_texts(&s), THREE);
    let entries = h.returned.delivery(&s).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(entries.len(), THREE.len(), "offering a prompt must not consume it");
    let ids: Vec<_> = entries.into_iter().map(|(id, _)| id).collect();
    h.returned.acknowledge(&s, &ids).unwrap_or_else(|e| panic!("{e}"));
    assert!(h.returned.delivery(&s).unwrap_or_else(|e| panic!("{e}")).is_empty());
}

#[test]
fn the_quit_keeps_them_on_disk_for_the_next_launch_though_a_window_is_open() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, host) = three_behind(&mut h, &started);
    h.hosts.shutdown();
    assert!(host.closed());
    assert!(h.returned_texts(&s).is_empty(), "a window that is quitting takes nothing");
    assert_eq!(returned_texts(&h.returned.take(&s).unwrap_or_else(|e| panic!("{e}"))), THREE, "kept before the quit returns");
}

#[test]
fn a_held_prompt_on_an_old_agy_is_kept_on_disk_when_its_window_closes() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let first = h.send(&s, MAIN, "first");
    let host = next(&started);
    host.say(ChatEvent::Prompt { prompt: first, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    h.send(&s, MAIN, "held");
    assert_eq!(host.prompts().len(), 1, "an Agy that never named its version cannot be steered");
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    h.chat(&s, MAIN, ChatCommand::Close { force: true });
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert_eq!(returned_texts(&h.returned.take(&s).unwrap_or_else(|e| panic!("{e}"))), ["held"]);
}

/// Queue on Claude: held by the client, shown `Queued` at once, and written as a turn of its own once the turn ends.
#[test]
fn a_queued_claude_prompt_is_held_shown_queued_and_runs_after_the_whole_turn() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(ChatEvent::Prompt { prompt: one.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    let later = h.send(&s, MAIN, "later");
    assert_eq!(host.prompts().len(), 1, "never folded into the running turn");
    assert!(h.chats(&s).contains(&ChatEvent::Prompt { prompt: later.clone(), stage: PromptStage::Queued }), "the tray shows it queued");
    host.say(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    assert_eq!(host.prompts()[1], ("later".to_owned(), false), "a turn of its own");
}

/// Interrupt & send on Claude: a hard stop naming the turn, cancelling the steers Claude holds unread, then the prompt
/// runs ahead of what is queued.
#[test]
fn a_claude_interrupt_cancels_unread_steers_and_runs_ahead_of_the_queue() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(ChatEvent::Prompt { prompt: one.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    h.send(&s, MAIN, "queued");
    let steer = h.steer(&s, MAIN, "steer");
    host.say(ChatEvent::Prompt { prompt: steer.clone(), stage: PromptStage::Steering });
    h.send_as(&s, MAIN, "now", SendMode::Interrupt);
    let stop = DriverInput::Interrupt { for_prompts: vec![one], cancel_steers: true, hold_queue: true };
    assert_eq!(host.inputs().last(), Some(&stop));
    host.say(ChatEvent::Prompt { prompt: steer, stage: PromptStage::Cancelled });
    assert_eq!(h.returned_texts(&s), ["steer"], "the unread steer is back in the box");
    host.say(ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
    let texts: Vec<String> = host.prompts().into_iter().map(|(t, _)| t).collect();
    assert_eq!(texts, ["one", "steer", "now"], "the Interrupt's prompt goes before the queued one");
}

/// OpenCode's paused turn ends only once the user's send has its service started, and one that waits reaches no driver.
#[test]
fn a_cli_is_told_of_a_prompt_that_waits_for_its_turn_to_end_and_of_no_other() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(ChatEvent::Prompt { prompt: one, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    h.steer(&s, MAIN, "steer");
    assert_eq!((host.prompts().len(), host.woken()), (2, 0), "it took both");
    h.send(&s, MAIN, "after");
    assert_eq!((host.prompts().len(), host.woken()), (2, 1));
}
