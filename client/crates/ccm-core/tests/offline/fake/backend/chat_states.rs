//! The chat scenarios as a window meets them: a local command's output and the cached command list, background work
//! after an Agy turn, an old agy holding a mid-turn prompt, the activity row on a retry and on thinking tokens, a fresh
//! Agy session renamed by agy, and the new-session screen's folder, branch and parked draft.

use ccm_core::fake::hooks::STREAM;
use ccm_core::{Backend, Command, Event};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, PromptStage, RunState, TurnOutcome};
use ccm_domain::backend::composer::{ComposerCommand, folder_key};

use super::{Fb, sid};
use crate::ended;

#[test]
fn slash_output_prints_a_local_commands_output_and_lists_commands_before_a_first_send() {
    let mut fb = Fb::new("slash-output");
    let s = sid(0xc01);
    let printed = fb.chats(&s).into_iter().find_map(|e| if let ChatEvent::CommandOutput { text, .. } = e { Some(text) } else { None });
    assert!(printed.is_some_and(|t| t.starts_with("Context usage")), "the output went out live");
    assert!(fb.chats(&s).contains(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: true, text: None }));
    let turns = fb.open(1, &s, None).turns;
    assert!(
        turns.iter().filter(|t| matches!(t.kind, ccm_domain::backend::transcript::TurnKind::Command { .. })).count() == 2,
        "/cost and /context"
    );
    let never = fb.snapshot(&sid(0xc02));
    let commands: Vec<String> = never.info.map(|i| i.commands.into_iter().map(|c| c.name).collect()).unwrap_or_default();
    assert!(commands.len() == 10 && commands.contains(&"context".to_owned()), "the provider's cached list: {commands:?}");
    assert_eq!(fb.snapshot(&s).activity.ended, None, "a local command leaves no end line");
}

#[test]
fn agy_detached_shows_background_work_after_its_turn_ended() {
    let mut fb = Fb::new("agy-detached");
    let s = sid(0xe01);
    let snapshot = fb.snapshot(&s);
    assert_eq!(snapshot.run, RunState::Idle);
    let row = snapshot.activity;
    assert_eq!((row.label.as_deref(), row.background), (Some("background"), 1), "{row:?}");
    assert_eq!(row.ended.map(|e| e.outcome), Some(TurnOutcome::Done), "the end line stays above the background work");
    fb.hooks.release(&s, "detached");
    fb.chat_until(&s, "the background work's end", |e| *e == ChatEvent::Detached { active: false });
    fb.settle(&s);
    assert_eq!(fb.snapshot(&s).activity.background, 0);
}

#[test]
fn agy_old_holds_a_prompt_sent_mid_turn_until_the_turn_ends() {
    let mut fb = Fb::new("agy-old");
    let s = sid(0xe11);
    let held = fb.prompt(&s, "Then update the docs.");
    fb.settle(&s);
    let snapshot = fb.snapshot(&s);
    assert!(snapshot.prompts.iter().any(|(p, _, stage)| *p == held && *stage == PromptStage::Sending), "{:?}", snapshot.prompts);
    assert_eq!(snapshot.withdrawable, std::slice::from_ref(&held), "a held prompt can be taken back");
    assert!(!fb.chats(&s).contains(&ChatEvent::Prompt { prompt: held.clone(), stage: PromptStage::Steered }), "never steered");
    fb.hooks.release(&s, STREAM);
    fb.chat_until(&s, "the held prompt's own turn", |e| *e == ChatEvent::Prompt { prompt: held.clone(), stage: PromptStage::Started });
    fb.chat_until(&s, "its end", ended);
}

#[test]
fn activity_retry_waits_on_a_retry_and_counts_thinking_tokens() {
    let mut fb = Fb::new("activity-retry");
    let now = fb.backend.now_ms();
    let retry = fb.snapshot(&sid(0xa01)).activity;
    assert_eq!((retry.label.as_deref(), retry.retry, retry.retry_cause.as_deref()), (Some("retrying"), Some((2, 10)), Some("server")));
    assert_eq!(
        (retry.since_ms, retry.retry_at_ms, retry.turn_since_ms),
        (Some(now), Some(now + 30_000), Some(now)),
        "on the backend's clock"
    );
    let thinking = fb.snapshot(&sid(0xa02)).activity;
    assert_eq!((thinking.label.as_deref(), thinking.tokens), (Some("thinking"), Some(12_345)));
}

#[test]
fn a_fresh_agy_session_is_renamed_by_agy_and_opens_under_its_new_id() {
    let mut fb = Fb::new("agy-rekey");
    fb.send(Command::WindowOpened { key: super::MAIN.into(), window_number: None });
    fb.send(Command::NewSession { provider: Provider::Agy, cwd: "/fake/code/core".into() });
    let Event::SessionCreated { session, branch, .. } = fb.until("minted", |e| matches!(e, Event::SessionCreated { .. })) else { panic!() };
    assert_eq!(branch.as_deref(), Some("main"), "the folder's branch, as its listed sessions name it");
    fb.prompt(&session, "Start fresh.");
    let Event::SessionRekeyed { to, .. } = fb.until("the rekey", |e| matches!(e, Event::SessionRekeyed { .. })) else { panic!() };
    assert_ne!(to, session);
    fb.chat_until(&to, "the turn's end", ended);
    // The driver is still the one started under the client's id.
    fb.settle(&session);
    assert!(fb.rows().iter().any(|r| r.id == to), "listed under agy's id");
    let opened = fb.open(1, &to, None);
    assert!(
        opened
            .turns
            .iter()
            .any(|t| matches!(&t.kind, ccm_domain::backend::transcript::TurnKind::User { text, .. } if text == "Start fresh."))
    );
}

#[test]
fn chat_start_names_the_folders_branch_and_keeps_its_parked_draft() {
    let mut fb = Fb::new("chat-start");
    fb.send(Command::NewSession { provider: Provider::Claude, cwd: "/fake/code/web-app".into() });
    let created = fb.until("minted", |e| matches!(e, Event::SessionCreated { .. }));
    assert!(matches!(&created, Event::SessionCreated { branch: Some(b), .. } if b == "feature/chat-pane"), "{created:?}");
    fb.send(Command::Composer(ComposerCommand::Load));
    let Event::Composer { doc, .. } = fb.until("the drafts", |e| matches!(e, Event::Composer { .. })) else { panic!() };
    assert_eq!(doc.draft(&folder_key("/fake/code/web-app")), "Add a Retry button to the error notice");
    assert_eq!(doc.pick_for("any", Provider::Claude).and_then(|p| p.model.as_deref()), Some("claude-sonnet-4-5"));
    let web_app = fb.rows().iter().filter(|r| r.cwd.as_deref() == Some("/fake/code/web-app")).count();
    assert_eq!(web_app, 7);
}
