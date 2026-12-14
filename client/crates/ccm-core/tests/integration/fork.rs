//! Claude's Fork from here at a slash command on the installed CLI: the fork holds the command whole (what it printed)
//! and none of the turn after it, and the real `claude` resumes the fork, its stamp on the command's `system` line.

use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Turn, TurnKind};

use crate::rig::Rig;
use crate::scenarios::{AFTER, AGAIN, OK, answered};

const COMMAND: &str = "/effort low";

fn printed(turn: &Turn) -> bool {
    matches!(turn.kind, TurnKind::Command { output: Some(_), .. })
}

pub fn at_a_command() {
    let mut rig = Rig::new("claude fork at a command", Provider::Claude);
    for text in [OK, COMMAND, AGAIN] {
        let from = rig.mark();
        rig.prompt(text);
        assert!(rig.turn_end(from).ok, "{text:?} failed: {:#?}", rig.chats(from));
    }
    rig.note_group();
    let parent = rig.session();
    let transcript = rig.transcript(1, "the command and the turn after it", |t| answered(t, AGAIN, "again"));
    let Some(at) = transcript.turns.iter().position(printed) else { panic!("no command with its output: {:#?}", transcript.turns) };
    let command = &transcript.turns[at];
    let fork = rig.fork(&parent, command.fork_uuid.clone().unwrap_or_else(|| command.uuid.clone()));

    let forked = rig.opened(2, &fork);
    assert_eq!(forked, transcript.turns[..=at], "the fork holds the command whole and none of the turn after it");

    rig.follow(fork);
    let stamped = rig.rollout_lines("system").into_iter().filter(|v| v.get("forkedFrom").is_some()).count();
    assert_eq!(stamped, 1, "the stamp sits on the command's printed `system` line");
    let again = rig.mark();
    rig.prompt(AFTER);
    assert!(rig.turn_end(again).ok, "the resumed fork's turn failed: {:#?}", rig.chats(again));
    rig.note_group();
    let resumed = rig.transcript(3, "the fork's own reply", |t| answered(t, AFTER, "after"));
    let asked = resumed.turns.iter().position(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(AFTER)));
    assert_eq!(asked, Some(at + 1), "the fork's prompt follows the command: {:#?}", resumed.turns);
    rig.finish();
}
