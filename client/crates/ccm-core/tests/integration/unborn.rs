//! A new session's provider chosen at its first send, on the installed CLIs (Codex's mints its own id, so the session
//! is followed through its rekey): `NewSession` mints a session on no
//! provider, a send before `SetProvider` is refused and its prompt handed back, the provider set last before the first
//! send is the one whose CLI answers it, and once that CLI ran `SetProvider` is refused. Only one send is a model turn.

use ccm_core::hosts::{NO_PROVIDER, PROVIDER_FIXED};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId, SendMode};

use crate::rig::Rig;
use crate::scenarios::OK;

pub fn chosen_at_send(provider: Provider) {
    let other = match provider {
        Provider::Claude => Provider::Agy,
        Provider::Agy | Provider::Codex | Provider::OpenCode => Provider::Claude,
    };
    let mut rig = Rig::minted("provider at send", provider);
    let early = rig.mark();
    let prompt = PromptId(uuid::Uuid::new_v4().to_string());
    rig.chat(ChatCommand::Send { prompt: prompt.clone(), text: "too early".into(), images: Vec::new(), mode: SendMode::Queue });
    assert_eq!(rig.refused(early, "send"), NO_PROVIDER);
    let back = rig.chat_wait(early, "the prompt handed back", |e| matches!(e, ChatEvent::Returned { .. }));
    assert_eq!(back.event, ChatEvent::Returned { owner: None, returned: vec!["too early".to_owned().into()], prompts: vec![prompt] });

    rig.chat(ChatCommand::SetProvider { provider: other });
    rig.chat(ChatCommand::SetProvider { provider });
    let turn = rig.mark();
    rig.prompt(OK);
    let end = rig.turn_end(turn);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(turn));
    rig.note_group();
    let streamed = rig.streamed(turn, end.at);
    assert!(streamed.to_lowercase().contains("ok"), "streamed {streamed:?}");
    let said = rig.chat_wait(turn, "the CLI's info", |e| matches!(e, ChatEvent::Info { .. }));
    let ChatEvent::Info { info } = said.event else { panic!("not an Info") };
    assert_eq!(info.provider, provider, "the provider set last answers: {info:#?}");
    assert_eq!(rig.session_files().len(), 1, "{}'s file for {}", provider.as_str(), rig.session());

    let late = rig.mark();
    rig.chat(ChatCommand::SetProvider { provider: other });
    assert_eq!(rig.refused(late, "set provider"), PROVIDER_FIXED);
    eprintln!("live: a new session ran on {} once SetProvider named it", provider.as_str());
    rig.finish();
}
