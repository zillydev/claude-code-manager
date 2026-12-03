//! `ClaudeDriver` over a scripted stand-in that checks what fake-claude cannot: the environment the CLI gets, a reply
//! written back to its stdin, the stderr tail's last lines, and every stdout line reported before the exit.

use std::path::PathBuf;

use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage};

use super::driver::Host;

/// Prints its environment and a 30-line stderr, asks an elicitation and waits for the reply, then bursts `LINES`
/// lifecycle lines and exits 3 at once: the exit races its own stdout.
const CLI: &str = r#"
import json, os, sys
for i in range(30):
    print(f"err {i}", file=sys.stderr)
env = [os.environ.get(k, "unset") for k in ("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "CCM_SPEC", "HOME")]
print("env " + " ".join(env), file=sys.stderr)
print(json.dumps({"type": "control_request", "request_id": "e1", "request": {"subtype": "elicitation"}}), flush=True)
for line in sys.stdin:
    response = json.loads(line).get("response") or {}
    if response.get("request_id") == "e1":
        print("reply " + json.dumps(response.get("response"), separators=(",", ":")), file=sys.stderr)
        break
for i in range(int(sys.argv[1])):
    print(json.dumps({"type": "command_lifecycle", "command_uuid": f"p{i}", "state": "queued"}))
sys.exit(3)
"#;

const LINES: usize = 2000;

#[test]
fn the_cli_gets_its_env_its_replies_and_reports_every_line_before_it_exits() {
    let mut host = Host::start_with(
        |dir| (PathBuf::from("python3"), vec!["-I".into(), "-c".into(), CLI.into(), LINES.to_string()], dir),
        |spec| {
            spec.env.push(("CCM_SPEC".into(), "from-spec".into()));
            spec.env_remove.push("HOME".into());
        },
    );
    let events = host.until("the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    let Some((ChatEvent::Exit { exit }, lines)) = events.split_last() else { panic!("{events:?}") };
    let queued: Vec<ChatEvent> =
        (0..LINES).map(|i| ChatEvent::Prompt { prompt: PromptId(format!("p{i}")), stage: PromptStage::Queued }).collect();
    assert!(lines == queued.as_slice(), "every stdout line is reported before the exit, in order: {} of {LINES}", lines.len());
    assert_eq!(exit.code, Some(3));
    assert!(!exit.closed && exit.at_start && !exit.during_turn, "{exit:?}");
    let tail = &exit.stderr_tail;
    assert_eq!(tail.len(), 20, "{tail:?}");
    assert_eq!(tail[0], "err 12", "the last 20 lines: {tail:?}");
    assert_eq!(tail[18], "env 1 from-spec unset", "the state-events switch, the spec's env, its env_remove");
    assert_eq!(tail[19], r#"reply {"action":"decline"}"#, "the reader wrote the elicitation's decline back");
}
