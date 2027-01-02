//! `RealBackend`'s own chat files: drafts and picks answered on every write and read back after a restart, a draft
//! written as the app quits still landing, a crashed run's pending prompts handed back on the next start, each
//! provider's info cached after a turn, and a new session told its folder's branch.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use ccm_core::persist::{ComposerStore, Opener};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase, returned_texts};
use ccm_domain::backend::composer::ComposerCommand;
use ccm_domain::{Command, Event, Provider};

use super::Rig;
use crate::{MAIN, NEVER, ended, sid};

fn draft(key: &str, text: &str) -> Command {
    Command::Composer(ComposerCommand::SetDraft { key: key.into(), text: text.into(), attachments: Vec::new() })
}

#[test]
fn every_write_answers_the_stored_drafts_and_a_restart_reads_them_back() {
    let mut rig = Rig::new();
    rig.send(draft("s1", "half a thought"));
    rig.until("the write", |e| matches!(e, Event::Composer { rev: 1, doc } if doc.draft("s1") == "half a thought"));
    rig.send(Command::Composer(ComposerCommand::Load));
    rig.until("the load", |e| matches!(e, Event::Composer { rev: 1, .. }));
    let path = rig.dirs().config.join("composer.json");
    let restarted = ComposerStore::new(&path).load(0).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(restarted.doc.draft("s1"), "half a thought");
}

#[test]
fn a_new_session_is_told_its_folders_branch() {
    let mut rig = Rig::new();
    let work = rig.dirs().work;
    std::fs::create_dir_all(work.join(".git")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(work.join(".git/HEAD"), "ref: refs/heads/feature/start\n").unwrap_or_else(|e| panic!("{e}"));
    rig.send(Command::NewSession { cwd: work.display().to_string(), ask: 1 });
    let created = rig.until("the new session", |e| matches!(e, Event::SessionCreated { .. }));
    assert!(matches!(&created, Event::SessionCreated { branch: Some(b), .. } if b == "feature/start"), "{created:?}");
}

#[test]
fn a_crashed_runs_pending_prompts_come_back_on_the_next_start() {
    let pending = r#"{"5e55a000-0000-4000-8000-000000000001": [
        {"prompt": "p1", "text": "queued when it crashed", "pid": 999999999}
    ]}"#;
    let mut rig = Rig::with(|dirs, _| std::fs::write(dirs.config.join("pending.json"), pending).unwrap_or_else(|e| panic!("{e}")));
    let s = sid("5e55a000-0000-4000-8000-000000000001");
    rig.window(MAIN);
    rig.chat(&s, ChatCommand::TakeReturned);
    let back = rig.chat_until(&s, "the returned prompt", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(
        matches!(&back.event, ChatEvent::Returned { returned, .. } if returned_texts(returned) == ["queued when it crashed"]),
        "{back:?}"
    );
    assert!(!rig.dirs().config.join("pending.json").exists(), "recovered once");
}

/// A Zed that says it was asked, then holds the worker until the test lets go.
struct Gate {
    entered: Mutex<Sender<()>>,
    release: Mutex<Receiver<()>>,
}

impl Opener for Gate {
    fn open_zed(&self, _target: &str) -> Result<(), String> {
        self.entered.lock().unwrap_or_else(PoisonError::into_inner).send(()).ok();
        let release = self.release.lock().unwrap_or_else(PoisonError::into_inner);
        release.recv_timeout(NEVER).map_err(|e| format!("never released: {e}"))
    }
}

#[test]
fn a_draft_written_as_the_app_quits_still_lands_and_the_providers_info_is_cached() {
    let (entered, asked) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let gate = Arc::new(Gate { entered: Mutex::new(entered), release: Mutex::new(held) });
    let mut rig = Rig::with(|_, config| config.opener = gate);
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hello");
    rig.chat_until(&s, "the turn's end", ended);
    let infos = std::fs::read_to_string(rig.dirs().config.join("chat-info.json")).unwrap_or_else(|e| panic!("chat-info.json: {e}"));
    assert!(infos.contains("\"claude\"") && infos.contains("2.1.332"), "{infos}");

    rig.send(Command::OpenInZed { dir: rig.dirs().work.display().to_string() });
    asked.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the worker never reached the opener: {e}"));
    rig.send(draft(s.as_str(), "last words"));
    rig.send(Command::LoadSettings);
    let (tx, woke) = mpsc::channel();
    rig.backend.add_waker(Arc::new(move || {
        tx.send(()).ok();
    }));
    std::thread::scope(|scope| {
        let backend = &rig.backend;
        scope.spawn(move || backend.shutdown());
        // The host's Closing is sent once the quit has begun: only then may the worker go on.
        let mut seen = Vec::new();
        while !seen.iter().any(|e| matches!(e, Event::Chat(env) if env.event == ChatEvent::Phase { phase: HostPhase::Closing })) {
            woke.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the quit never closed the host: {e}; saw {seen:#?}"));
            seen.extend(backend.drain());
        }
        release.send(()).unwrap_or_else(|e| panic!("release: {e}"));
    });
    let path = rig.dirs().config.join("composer.json");
    assert_eq!(ComposerStore::new(&path).load(0).unwrap_or_else(|e| panic!("{e}")).doc.draft(s.as_str()), "last words");
    assert!(!rig.drain().iter().any(|e| matches!(e, Event::Settings(_))), "nothing else runs once the quit began");
}

#[test]
fn a_session_never_hosted_answers_the_info_cached_by_an_earlier_run() {
    let cached = r#"{"claude": {"provider": "claude", "version": "2.1.332", "models": [], "commands":
        [{"name": "compact", "description": "Compact", "argument_hint": null}], "modes": [], "account": null}}"#;
    let mut rig = Rig::with(|dirs, _| std::fs::write(dirs.config.join("chat-info.json"), cached).unwrap_or_else(|e| panic!("{e}")));
    let s = rig.new_session(Provider::Claude);
    rig.chat(&s, ChatCommand::Snapshot);
    let envelope = rig.chat_until(&s, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    let ChatEvent::Snapshot { snapshot } = envelope.event else { panic!() };
    let commands: Vec<String> = snapshot.info.map(|i| i.commands.into_iter().map(|c| c.name).collect()).unwrap_or_default();
    assert_eq!(commands, ["compact"], "the `/` menu works before the first send");
}

#[test]
fn the_backend_reads_the_rune_named_info_cache_until_its_first_save_to_chat_info_json_removes_it() {
    let cached = r#"{"claude": {"provider": "claude", "version": "2.1.300", "models": [], "commands":
        [{"name": "compact", "description": "Compact", "argument_hint": null}], "modes": [], "account": null}}"#;
    let mut rig = Rig::with(|dirs, _| std::fs::write(dirs.config.join("chat-info.rune.json"), cached).unwrap_or_else(|e| panic!("{e}")));
    let s = rig.new_session(Provider::Claude);
    rig.chat(&s, ChatCommand::Snapshot);
    let envelope = rig.chat_until(&s, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    let ChatEvent::Snapshot { snapshot } = envelope.event else { panic!() };
    assert_eq!(snapshot.info.and_then(|i| i.version).as_deref(), Some("2.1.300"), "read from chat-info.rune.json");
    assert!(!rig.dirs().config.join("chat-info.json").exists());

    rig.window(MAIN);
    rig.prompt(&s, "hello");
    rig.chat_until(&s, "the turn's end", ended);
    let infos = std::fs::read_to_string(rig.dirs().config.join("chat-info.json")).unwrap_or_else(|e| panic!("chat-info.json: {e}"));
    assert!(infos.contains("2.1.332"), "the host's report goes to chat-info.json: {infos}");
    assert!(!rig.dirs().config.join("chat-info.rune.json").exists(), "the save removed chat-info.rune.json, so it is never read again");
}

#[test]
fn a_draft_a_later_window_flushes_after_the_first_window_shut_the_backend_down_lands() {
    let rig = Rig::new();
    rig.backend.shutdown();
    rig.send(draft("fresh", "typed in the second window"));
    let path = rig.dirs().config.join("composer.json");
    let doc = ComposerStore::new(&path).load(0).unwrap_or_else(|e| panic!("{e}")).doc;
    assert_eq!(doc.draft("fresh"), "typed in the second window");
}

#[test]
fn stashed_prompts_and_sidecar_blobs_persist_read_back_and_gc_on_remove() {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use ccm_core::persist::stash_blob_name;
    use ccm_domain::backend::chat::ImageAttachment;
    use ccm_domain::backend::composer::{StashAttachment, StashEntry};

    const TINY_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63,
        0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60,
        0x82,
    ];

    let mut rig = Rig::new();
    let image = ImageAttachment { media_type: "image/png".into(), base64: STANDARD.encode(TINY_PNG) };
    let blob = stash_blob_name(TINY_PNG, "image/png");
    let entry = StashEntry {
        id: "st-1".into(),
        text: "stashed with shot".into(),
        attachments: vec![StashAttachment {
            blob: blob.clone(),
            name: Some("shot.png".into()),
            media_type: "image/png".into(),
            bytes: TINY_PNG.len(),
        }],
        at_ms: 0,
    };

    rig.send(Command::WriteStashBlob { blob: blob.clone(), image: image.clone() });
    rig.send(Command::Composer(ComposerCommand::PushStash { key: "s1".into(), entry }));
    rig.until("stash persisted", |e| matches!(e, Event::Composer { doc, .. } if doc.stashes("s1").len() == 1));

    let blob_path = rig.dirs().config.join("stash-attachments").join(&blob);
    assert!(blob_path.is_file(), "sidecar blob written under temp config dir");

    rig.send(Command::ReadStashBlob { blob: blob.clone() });
    rig.until("blob read", |e| matches!(e, Event::StashBlobRead { blob: b, read: Ok(img) } if b == &blob && img == &image));

    let missing = format!("{}.png", "0".repeat(64));
    rig.send(Command::ReadStashBlob { blob: missing.clone() });
    rig.until(
        "missing blob reported",
        |e| matches!(e, Event::StashBlobRead { blob: b, read: Err(err) } if b == &missing && err == "not_found"),
    );

    // Removing the stash entry GCs its unreferenced sidecar blob.
    rig.send(Command::Composer(ComposerCommand::RemoveStash { key: "s1".into(), id: "st-1".into() }));
    rig.until("stash removed", |e| matches!(e, Event::Composer { doc, .. } if doc.stashes("s1").is_empty()));
    assert!(!blob_path.exists(), "orphan blob deleted after stash removal");
}
