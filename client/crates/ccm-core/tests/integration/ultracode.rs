//! Claude's ultracode on the installed CLI with no model turn: a host started on a pick that asks for it (`--settings
//! {"ultracode":true}`) reports it on through `get_settings`, `apply_flag_settings` turns it off and on, an effort
//! that moves the level turns it off, and a typed `/effort ultracode` is read back. Only local commands run.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, ChatCommand, ChatEvent};

use crate::rig::Rig;

/// The host's own settings (they name a model, which the wants a session keeps with no host never do).
fn hosted(rig: &mut Rig, what: &str, done: impl Fn(&Applied) -> bool) -> Applied {
    let from = rig.mark();
    hosted_from(rig, from, what, done)
}

fn hosted_from(rig: &mut Rig, from: usize, what: &str, done: impl Fn(&Applied) -> bool) -> Applied {
    let env = rig.chat_wait(from, what, |e| matches!(e, ChatEvent::Settings(a) if a.model.is_some() && done(a)));
    let ChatEvent::Settings(applied) = env.event else { panic!("not a Settings") };
    applied
}

pub fn round_trip() {
    let mut rig = Rig::new("ultracode", Provider::Claude);
    rig.chat(ChatCommand::SetUltracode { on: true });
    let from = rig.mark();
    rig.prompt("/effort");
    let first = hosted_from(&mut rig, from, "the first settings", |_| true);
    assert_eq!(first.ultracode, Some(true), "the lane's CLI did not start with ultracode on (None: not offered): {first:?}");
    let usage = rig.turn_end(from);
    assert!(usage.ok, "/effort failed: {:#?}", rig.chats(from));

    let at = rig.mark();
    rig.chat(ChatCommand::SetUltracode { on: false });
    hosted_from(&mut rig, at, "ultracode off", |a| a.ultracode == Some(false));
    rig.chat(ChatCommand::SetUltracode { on: true });
    let on = hosted(&mut rig, "ultracode on, the effort kept", |a| a.ultracode == Some(true));
    assert_eq!(on.effort, first.effort, "the toggle leaves the effort alone");
    let moved = if first.effort.as_deref() == Some("low") { "high" } else { "low" };
    rig.chat(ChatCommand::SetEffort { effort: Some(moved.into()) });
    let effort = hosted(&mut rig, "the moved effort", |a| a.effort.as_deref() == Some(moved));
    assert_eq!(effort.ultracode, Some(false), "an effort that moves the level turns ultracode off: {effort:?}");

    let typed = rig.mark();
    rig.prompt("/effort ultracode");
    hosted_from(&mut rig, typed, "the typed command's re-read", |a| a.ultracode == Some(true));
    assert!(rig.turn_end(typed).ok, "/effort ultracode failed: {:#?}", rig.chats(typed));
    rig.finish();
}
