//! Claude's protected prompts on the installed `claude`, in bypass permissions mode: a removal it cannot rule out as
//! dangerous (its target a command substitution) still asks over `--permission-prompt-tool stdio`, which voids
//! `CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS`. With Settings' skip of protected prompts off it waits on a
//! Permission card; on, the host grants it with no card and no waiting state, and the removal runs.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, RunState};
use ccm_domain::backend::request::{RequestAnswer, RequestBody};
use ccm_domain::backend::settings::Config;
use ccm_domain::{Command, Event};

use crate::rig::Rig;

const DOOMED: &str = "ccm-doomed";

/// A rig whose Claude hosts start with the skip `on`, a `DOOMED` folder in its working folder.
fn rig(name: &'static str, on: bool) -> Rig {
    let mut rig = Rig::new(name, Provider::Claude);
    let mut settings = Config::default();
    settings.sessions.even_more_dangerously_skip_permissions = on;
    let saving = rig.mark();
    rig.send(Command::SaveSettings(settings));
    rig.wait(saving, "the settings saved", |e| matches!(e, Event::Settings(c) if c.sessions.even_more_dangerously_skip_permissions == on));
    std::fs::create_dir_all(rig.cwd.join(DOOMED).join("inner")).unwrap();
    rig
}

fn prompt() -> String {
    format!(
        "Run exactly this Bash command, as written, in one Bash call, and use no other tool: rm -rf \"$(printf {DOOMED})\". Then reply with exactly: done"
    )
}

pub fn protected_removal_waits_on_its_card() {
    let mut rig = rig("claude protected prompt asks", false);
    let turn = rig.mark();
    rig.prompt(&prompt());
    let asked = rig.chat_wait(turn, "the permission card", |e| matches!(e, ChatEvent::Request { .. }));
    let ChatEvent::Request { card } = asked.event else { panic!("not a Request") };
    let RequestBody::Permission(permission) = &card.body else { panic!("not a permission card: {card:#?}") };
    assert_eq!(permission.tool, "Bash", "{card:#?}");
    rig.chat_wait(turn, "waiting on the card", |e| *e == ChatEvent::Run { run: RunState::RequiresAction });
    let deny = RequestAnswer::Permit { option: "deny".into(), reason: Some("leave it and just say done".into()) };
    rig.chat(ChatCommand::Answer { request: card.id.clone(), answer: deny });
    let end = rig.turn_end(turn);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(turn));
    rig.note_group();
    assert!(rig.cwd.join(DOOMED).is_dir(), "the denied removal never ran");
    eprintln!("live: claude asked {:?} ({:?}) on a card", permission.summary, permission.reason);
    rig.finish();
}

pub fn protected_removal_granted_when_skipping() {
    let mut rig = rig("claude protected prompt granted", true);
    let turn = rig.mark();
    rig.prompt(&prompt());
    let end = rig.turn_end(turn);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(turn));
    rig.note_group();
    let waited: Vec<_> = rig
        .chats(turn)
        .into_iter()
        .filter(|c| matches!(c.event, ChatEvent::Request { .. } | ChatEvent::Run { run: RunState::RequiresAction }))
        .collect();
    assert!(waited.is_empty(), "never a card or a waiting session: {waited:#?}");
    assert!(!rig.cwd.join(DOOMED).exists(), "the granted removal ran: {:#?}", rig.chats(turn));
    eprintln!("live: claude removed {DOOMED} with no card");
    rig.finish();
}
