//! A Claude session of slash commands as the TUI writes them: a skill carrying a long multi-line prompt, a setting with
//! what it printed, a bare command, a short prompt-carrying one and a long `/compact`, each echoed as `<command-name>`.

use std::path::Path;

use serde_json::json;

use super::Seed;
use super::fixtures::write_session;
use super::screenshots::line;

/// The session's name among the fixtures' ids.
pub const NAME: &str = "slash-commands";
/// The skill's prompt, under `/swarm`.
pub const SWARM: &str = "I want you to audit agents' usage of browserskill and help me understand how they use it, what challenges they \
face, and what we could improve.\n\nThen I want you to compare browserskill with opencode browse. Both repos are open source, so you are \
expected to inspect the source code directly.\n\nThen I want to know if it's possible to create my own browser use tool for my specific \
use cases.";
/// The setting command, how what it printed opens, the bare one and the short prompt-carrying one.
pub const MODEL: &str = "/model opus";
pub const MODEL_SET_OPENS: &str = "Set model to opus";
pub const COMPACT: &str = "/compact";
pub const PLAN: &str = "tighten the cache eviction before the release";
/// The lines the four commands' echoes are on.
pub const LINES: [u32; 4] = [1, 4, 6, 7];
/// A `/compact` whose instructions wrap over several lines in a narrow pane, last in the session, and its line.
pub const LONG_COMPACT: &str = "keep the cache eviction plan, the browserskill audit's findings and every file path we touched, \
and drop the exploratory tool output, the failed builds and the long test logs from before the fix landed";
pub const LONG_COMPACT_LINE: u32 = 9;

const ID: &str = "4a8c2e61-7b3d-4f19-a6c2-8d1e9b3f7a52";

/// `seed` on a copy of the fixtures that holds the session too.
pub fn with_commands(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(NAME.into(), session(root)))
}

fn session(dir: &Path) -> String {
    let echo = |name: &str, args: &str| {
        let text =
            format!("<command-message>{name}</command-message>\n<command-name>/{name}</command-name>\n<command-args>{args}</command-args>");
        json!({ "type": "user", "message": { "role": "user", "content": text } })
    };
    let reply = |id: &str, text: &str| json!({ "type": "assistant", "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "content": [{ "type": "text", "text": text }] } });
    let skill = json!({ "type": "user", "isMeta": true, "message": { "role": "user", "content": [{ "type": "text", "text": "Base directory for this skill: /work/.claude/skills/swarm" }] } });
    let printed = json!({ "type": "system", "subtype": "local_command", "content": format!("<local-command-stdout>{MODEL_SET_OPENS} (claude-opus-5-5)</local-command-stdout>") });
    let [swarm, model, compact, plan] = LINES;
    let raw = [
        line(ID, swarm, None, echo("swarm", SWARM)),
        line(ID, swarm + 1, Some(swarm), skill),
        line(ID, swarm + 2, Some(swarm + 1), reply("msg_swarm", "I'll map how the agents call browserskill first.")),
        line(ID, model, Some(swarm + 2), echo("model", "opus")),
        line(ID, model + 1, Some(model), printed),
        line(ID, compact, Some(model + 1), echo("compact", "")),
        line(ID, plan, Some(compact), echo("plan", PLAN)),
        line(ID, plan + 1, Some(plan), reply("msg_plan", "Here is the plan for the cache.")),
        line(ID, LONG_COMPACT_LINE, Some(plan + 1), echo("compact", LONG_COMPACT)),
    ]
    .join("\n")
        + "\n";
    write_session(ID, "/work", None, &raw, dir);
    ID.to_owned()
}
