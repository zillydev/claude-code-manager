//! The Claude session's turns that are not replies: `!` commands, slash commands, task notifications, peer messages
//! of every kind and team colour, a system line, an API error, an interrupt and a compaction.

use ccm_domain::backend::transcript::{PeerKind, TurnKind};

use super::super::build::{Book, text};

/// A `!` command's turn.
fn bash(command: &str, stdout: Option<&str>, stderr: Option<&str>) -> TurnKind {
    TurnKind::Bash { command: command.into(), output: stdout.map(Into::into), stderr: stderr.map(Into::into) }
}

fn command(command: &str, output: Option<&str>) -> TurnKind {
    TurnKind::Command { command: command.into(), output: output.map(Into::into) }
}

fn task(status: &str, summary: &str, result: &str) -> TurnKind {
    TurnKind::TaskNotification { text: result.into(), status: Some(status.into()), summary: Some(summary.into()) }
}

fn peer(kind: PeerKind, from: &str, color: Option<&str>, tag: Option<&str>, text: &str) -> TurnKind {
    TurnKind::PeerMessage { kind, from: from.into(), color: color.map(Into::into), tag: tag.map(Into::into), text: text.into() }
}

const REPORT: &str = "## Audit\n\nThe cache key ignores the inode in **two** places:\n\n1. `key()`\n2. `evict()`\n\n\
... (truncated 4096 chars, full result in /tmp/out.txt)";

pub(super) fn claude_turns(book: &mut Book) {
    book.push(bash("ls nope", None, Some("ls: nope: No such file or directory")));
    book.push(bash("cargo build", Some("   Compiling ccm-core v0.0.1"), Some("warning: unused import: `Path`")));
    book.push(bash("", Some("output of a command the file did not keep"), None));
    book.push(command("/model opus", Some("Set model to \u{1b}[1mopus\u{1b}[22m")));
    book.push(command("/compact", Some("Compacted")));
    book.push(command("/clear", None));
    book.push(command("/cost", Some("**Total cost:** $1.20\n- input: 1.2M\n- output: 40k")));
    book.push(task("completed", "Agent \"Audit the cache\" completed", REPORT));
    let failed = "\u{1b}[31mFAIL\u{1b}[0m src/app.test.ts\n  \u{2715} renders (12 ms)\n\nTests: 1 failed, 11 passed";
    book.push(task("failed", "Background command \"npm test\" failed with exit code 1", failed));
    book.push(task("stopped", "Background command \"npm run dev\" was stopped", ""));
    book.push(peer(PeerKind::Subagent, "a1b2c3", None, None, "Found two stale links.\nREADME.md:12\ndocs/setup.md:40"));
    book.push(peer(PeerKind::Teammate, "planner", Some("blue"), Some("idle"), "Waiting for the next task."));
    for (name, colour) in [("red", "red"), ("green", "green"), ("yellow", "yellow"), ("purple", "purple")] {
        book.push(peer(PeerKind::Teammate, &format!("{name}-mate"), Some(colour), None, &format!("Hello from the {colour} teammate.")));
    }
    for (name, colour) in [("orange", "orange"), ("pink", "pink"), ("cyan", "cyan"), ("odd", "magenta")] {
        book.push(peer(PeerKind::Teammate, &format!("{name}-mate"), Some(colour), None, &format!("Hello in {colour}.")));
    }
    let long = format!("Can you also look at the login flow? {}", "It fails on the second redirect after the token refresh. ".repeat(5));
    book.push(peer(PeerKind::Session, "web-app", None, None, long.trim()));
    book.push(TurnKind::System { text: "Context left until auto-compact: 8%".into() });
    book.push(TurnKind::ApiError { text: "Prompt is too long".into() });
    book.user("Try once more.").reply(vec![text("Starting over with a smaller context.")]);
    book.push(TurnKind::Interrupted);
    let summary: Vec<String> = (1..=25).map(|n| format!("{n}. Step {n} of the cache port is done.")).collect();
    book.push(TurnKind::Compaction { messages_before: 42, summary: Some(summary.join("\n")) });
    book.user("Where were we?").reply(vec![text("The cache port is done; the docs remain.")]);
}
