//! Prompts written behind a running turn come back to the composer exactly once when the host goes, however it goes:
//! a crash, a Close, a window closing (kept on disk, no window left) or the quit (kept on disk, whatever is open); each
//! with its images, an image alone included.

use ccm_domain::backend::chat::{ChatCommand, ChatEvent, ImageAttachment, PromptId, PromptStage, ReturnedPrompt, RunState, returned_texts};
use ccm_domain::session::Provider;
use ccm_domain::{Command, SessionId};

use super::Harness;
use super::script::{Factory, Scripted, next};
use crate::MAIN;

const THREE: [&str; 3] = ["two", "three", "four"];

/// A Claude host running `one`'s turn with three prompts written behind it.
fn three_behind(h: &mut Harness, started: &std::sync::mpsc::Receiver<Scripted>) -> (SessionId, Scripted) {
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(started);
    host.say(ChatEvent::Prompt { prompt: one, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    for text in THREE {
        h.send(&s, MAIN, text);
    }
    let behind: Vec<(String, bool)> = THREE.iter().map(|t| (t.to_string(), true)).collect();
    assert_eq!(host.prompts()[1..], behind, "written behind the turn for Claude to queue");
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

/// A Claude host running a turn with a prompt with images and an image alone written behind it: what they return as.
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
        h.chat(&s, MAIN, ChatCommand::Send { prompt, text: r.text.clone(), images: r.images.clone() });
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
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(host.closed() && h.returned_texts(&s).is_empty(), "no window to hand them to");
    h.window("window#2");
    h.chat(&s, "window#2", ChatCommand::TakeReturned);
    assert_eq!(h.returned_texts(&s), THREE);
    assert!(h.returned.take(&s).unwrap_or_else(|e| panic!("{e}")).is_empty(), "taken once");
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
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert_eq!(returned_texts(&h.returned.take(&s).unwrap_or_else(|e| panic!("{e}"))), ["held"]);
}
