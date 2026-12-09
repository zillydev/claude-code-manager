//! Claude's title for a new session, on the installed CLI: ccm asks once Claude starts the first prompt, so a long first
//! turn is named while it still runs rather than once it ends.

use std::time::Duration;

use ccm_core::timing;
use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatEvent;

use crate::rig::Rig;

/// The turn sleeps this long in a shell call; Claude's title (one Haiku call) takes about two seconds.
const TURN_SLEEP_S: u64 = 15;

pub fn titled_while_the_first_turn_runs() {
    let mut rig = Rig::new("title mid-turn", Provider::Claude);
    let from = rig.mark();
    rig.prompt(&format!(
        "Use your Bash tool to run exactly this command: sleep {TURN_SLEEP_S}. Then reply in one sentence: what does Rust's borrow \
         checker do?"
    ));
    let titled = timing::poll_until(Duration::from_secs(TURN_SLEEP_S), || {
        rig.drain();
        rig.ai_title().is_some_and(|t| !t.trim().is_empty())
    });
    assert!(titled, "no ai-title line within {TURN_SLEEP_S}s in {:?}", rig.session_files());
    let ended_first = rig.chats(from).iter().any(|env| matches!(env.event, ChatEvent::TurnEnded { .. }));
    assert!(!ended_first, "the title came only after the turn ended: {:#?}", rig.chats(from));
    eprintln!("live: claude titled the running session {:?}", rig.ai_title());
    rig.note_group();
    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(from));
    rig.finish();
}
