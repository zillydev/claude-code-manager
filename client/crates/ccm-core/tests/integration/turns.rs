//! What a reply carries besides its text, on the installed CLIs: Claude's thinking summary and the effort its reply
//! header names, and a real shell tool call (Claude's `Bash`, Agy's `run_command`) streamed live and kept once the file
//! settles, each drawn exactly once by a window's live fold over the transcript.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{BlockKind, ChatCommand};
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};
use ccm_domain::machines::host::ViewItem;

use crate::rig::Rig;
use crate::scenarios::asked;

const EFFORT: &str = "high";
const THINK: &str = "How many times does the letter r appear in \"strawberry raspberry cranberry\"? Think it through step by step, \
                     then reply with only the number.";

/// The settled blocks of every reply after the prompt holding `prompt`.
fn reply_blocks<'a>(transcript: &'a Transcript, prompt: &str) -> Vec<&'a Block> {
    let Some(at) = transcript.turns.iter().position(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(prompt))) else {
        return Vec::new();
    };
    let replies =
        transcript.turns[at..].iter().filter_map(|t| if let TurnKind::Assistant { blocks, .. } = &t.kind { Some(blocks) } else { None });
    replies.flatten().collect()
}

/// Fails unless a window's live fold joined with `transcript` draws nothing below it.
fn settled_once(rig: &Rig, transcript: &Transcript) {
    let live = rig.live();
    let view = live.view(&transcript.turns);
    let rest: Vec<&ViewItem<'_>> = view.iter().skip(transcript.turns.len()).collect();
    assert!(rest.is_empty(), "the live fold draws below the settled transcript: {rest:#?}");
}

/// Claude at `EFFORT`: every live block of the reply names it (the reply header), a thinking summary streams before the
/// answer, and the settled reply keeps that summary.
pub fn thinking_at_effort() {
    let mut rig = Rig::new("thinking", Provider::Claude);
    rig.chat(ChatCommand::SetEffort { effort: Some(EFFORT.into()) });
    let from = rig.mark();
    rig.prompt(THINK);
    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(from));
    rig.note_group();

    let live = rig.live();
    let blocks = live.blocks();
    let thought = blocks.iter().find(|b| b.kind == BlockKind::Thinking && !b.text.trim().is_empty());
    let thought = thought.unwrap_or_else(|| panic!("no thinking summary streamed: {blocks:#?}"));
    let answered = blocks.iter().position(|b| b.kind == BlockKind::Text).unwrap_or_else(|| panic!("no answer streamed: {blocks:#?}"));
    assert!(blocks.iter().position(|b| b == thought) < Some(answered), "the thinking streamed before the answer: {blocks:#?}");
    let unnamed: Vec<_> = blocks.iter().filter(|b| b.effort.as_deref() != Some(EFFORT)).collect();
    assert!(unnamed.is_empty(), "every live block names the effort {EFFORT}: {unnamed:#?}");
    eprintln!("live: claude thought {} chars at effort {EFFORT}", thought.text.len());

    let summarized = |t: &Transcript| {
        reply_blocks(t, THINK).iter().any(|b| matches!(b, Block::Thinking { text, summarized: true } if !text.trim().is_empty()))
    };
    let transcript = rig.transcript(1, "the thinking summary in the file", summarized);
    assert_eq!(asked(&transcript, THINK), 1, "the prompt once: {:#?}", transcript.turns);
    settled_once(&rig, &transcript);
    rig.finish();
}

/// A shell tool call: its live block names the tool and streams the command as its input, the settled call keeps the
/// command and the output it printed, and the join draws it once.
pub fn shell_tool_call(provider: Provider) {
    let (tool, token) = match provider {
        Provider::Claude => ("Bash", "ccm-live-claude-tool"),
        Provider::Agy => ("run_command", "ccm-live-agy-tool"),
    };
    let prompt = format!("Use your {tool} tool to run exactly this command: echo {token}. Then reply with exactly: done");
    let mut rig = Rig::new("tool call", provider);
    let from = rig.mark();
    rig.prompt(&prompt);
    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(from));
    rig.note_group();

    let live = rig.live();
    let calls: Vec<_> = live.blocks().iter().filter(|b| b.kind == BlockKind::ToolUse).collect();
    let call = calls.iter().find(|b| b.text.contains(token)).unwrap_or_else(|| panic!("no live tool call ran {token}: {calls:#?}"));
    assert!(call.tool_name.as_deref().is_some_and(|n| !n.is_empty()) && call.tool_id.is_some(), "the live call is named: {call:#?}");
    assert!(call.done, "the live call's input finished streaming: {call:#?}");
    eprintln!("live: {} ran {:?} live", provider.as_str(), call.tool_name);

    let ran = |t: &Transcript| {
        reply_blocks(t, &prompt).iter().any(|b| {
            matches!(b, Block::ToolCall { input_json, result: Some(result), .. } if input_json.contains(token) && format!("{result:?}").contains(token))
        })
    };
    let transcript = rig.transcript(1, "the tool call and its output in the file", ran);
    assert_eq!(asked(&transcript, &prompt), 1, "the prompt once: {:#?}", transcript.turns);
    settled_once(&rig, &transcript);
    rig.finish();
}
