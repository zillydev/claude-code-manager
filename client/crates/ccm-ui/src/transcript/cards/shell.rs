//! A shell call (Claude's `Bash`, Agy's `run_command`, Codex's `exec_command`) as the snippet it is (`bashBody.ts`): its
//! description and settings as `#` notes, then the script a line at a time.

use serde_json::Value;

use super::json::{is_true, pick, positive};

/// A shell command, as each CLI names the tool.
pub fn is_shell(name: &str) -> bool {
    matches!(name, "Bash" | "run_command" | "exec_command")
}

/// One drawn line: a dim `# note`, or a line of the script.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShellLine {
    pub note: bool,
    pub text: String,
}

/// The notes, then the script's lines; `None` when the call holds no command, so it reads as JSON instead.
pub fn lines(input: &Value) -> Option<Vec<ShellLine>> {
    let command = pick(input, &["command", "CommandLine", "cmd"])?;
    let mut out = Vec::new();
    let mut note = |text: String| out.push(ShellLine { note: true, text: format!("# {text}") });
    if let Some(d) = pick(input, &["description", "toolSummary"]) {
        note(d.to_owned());
    }
    if let Some(cwd) = pick(input, &["Cwd", "cwd"]) {
        note(format!("in {cwd}"));
    }
    if is_true(input, "run_in_background") {
        note("runs in the background".to_owned());
    }
    if is_true(input, "IsDaemon") {
        note("keeps running as a daemon".to_owned());
    }
    if is_true(input, "BypassSandbox") {
        note("runs outside the sandbox".to_owned());
    }
    if let Some(ms) = positive(input, "timeout") {
        note(format!("timeout {}", human_ms(ms)));
    }
    if let Some(secs) = positive(input, "NotificationTimeoutSeconds") {
        note(format!("notifies after {}", human_ms(secs.saturating_mul(MS_PER_S))));
    }
    out.extend(command.split('\n').map(|l| ShellLine { note: false, text: l.to_owned() }));
    Some(out)
}

/// The lines as drawn, one under another.
pub fn text(lines: &[ShellLine]) -> String {
    lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
}

const MS_PER_S: u64 = 1000;
const MS_PER_MIN: u64 = 60_000;

/// `300000` → `5m`, `30000` → `30s`: always round numbers in practice.
pub fn human_ms(ms: u64) -> String {
    if ms.is_multiple_of(MS_PER_MIN) {
        format!("{}m", ms / MS_PER_MIN)
    } else if ms.is_multiple_of(MS_PER_S) {
        format!("{}s", ms / MS_PER_S)
    } else {
        format!("{ms}ms")
    }
}
