//! A local slash command's lines in a session file and on the wire: the command and its printed output.

use super::display::command_label;

/// What a local command printed: the inside of a `<local-command-stdout>…</local-command-stdout>` line (a
/// `system/local_command` line, a user line, or the wire's replay), trimmed; `None` for any other text.
pub fn output(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix("<local-command-stdout>")?.strip_suffix("</local-command-stdout>")?;
    Some(inner.trim())
}

/// The `/name args` a `system/local_command` line runs: the TUI's `<command-name>` echo, or a bare `/name` (a
/// command Claude answered `unavailable_headless`). A user line's echo is [`command_label`]'s alone: a bare `/word`
/// there is a prompt sent to the model.
pub fn command(text: &str) -> Option<String> {
    if let Some(label) = command_label(text) {
        return Some(label);
    }
    let bare = text.trim();
    let name = bare.strip_prefix('/')?;
    (!name.is_empty() && !name.contains(['/', '<']) && !name.contains(char::is_whitespace)).then(|| bare.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn output_is_the_inside_of_the_stdout_tags() {
        assert_eq!(output("<local-command-stdout>Compacted </local-command-stdout>"), Some("Compacted"));
        assert_eq!(output("<local-command-stdout>Set model to `Sonnet 5.5`</local-command-stdout>"), Some("Set model to `Sonnet 5.5`"));
        assert_eq!(output("<local-command-stdout></local-command-stdout>"), Some(""));
        assert_eq!(output("<local-command-stdout>## Context\n\n| a |\n</local-command-stdout>"), Some("## Context\n\n| a |"));
        assert_eq!(output("<local-command-caveat>The command below…</local-command-caveat>"), None);
        assert_eq!(output("<command-name>/context</command-name>"), None);
        assert_eq!(output("Compacted"), None);
    }

    #[test]
    fn command_reads_the_echo_and_the_bare_name() {
        let echo = "<command-name>/context</command-name>\n            <command-message>context</command-message>\n            <command-args></command-args>";
        assert_eq!(command(echo).as_deref(), Some("/context"));
        assert_eq!(command("<command-name>/model</command-name>\n<command-args>sonnet</command-args>").as_deref(), Some("/model sonnet"));
        assert_eq!(command("/login").as_deref(), Some("/login"));
        assert_eq!(command("/access").as_deref(), Some("/access"));
        for not in ["/usr/bin", "/", "hello", "<local-command-stdout>/login isn't available</local-command-stdout>", "/a\nb", ""] {
            assert_eq!(command(not), None, "{not:?}");
        }
    }

    /// A recording's lines of one stream (`stdin`, `stdout`, `file`), parsed.
    fn recorded(name: &str, stream: &str) -> Vec<Value> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/src/chat/testdata");
        let text = std::fs::read_to_string(dir.join(format!("{name}.jsonl"))).unwrap();
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|v| v.get(stream).and_then(Value::as_str).map(|f| serde_json::from_str::<Value>(f).unwrap()))
            .collect()
    }

    /// The text of a user line or a `system/local_command` line.
    fn text_of(v: &Value) -> Option<String> {
        match v.get("type").and_then(Value::as_str)? {
            "system" if v.get("subtype").and_then(Value::as_str) == Some("local_command") => {
                v.get("content").and_then(Value::as_str).map(str::to_string)
            }
            "user" => match v.pointer("/message/content")? {
                Value::String(s) => Some(s.clone()),
                Value::Array(blocks) => Some(blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect()),
                _ => None,
            },
            _ => None,
        }
    }

    fn uuid(v: &Value) -> &str {
        v.get("uuid").and_then(Value::as_str).unwrap_or_default()
    }

    /// Each output line's text and the command its parent names, in file order.
    fn outputs_under_commands(name: &str) -> Vec<(String, String)> {
        let lines = recorded(name, "file");
        let mut commands = BTreeMap::new();
        for v in &lines {
            let Some(text) = text_of(v) else { continue };
            let is_system = v.get("type").and_then(Value::as_str) == Some("system");
            let named = if is_system { command(&text) } else { command_label(&text) };
            if let Some(c) = named {
                commands.insert(uuid(v).to_string(), c);
            }
        }
        lines
            .iter()
            .filter_map(|v| {
                let out = output(&text_of(v)?)?.to_string();
                let parent = v.get("parentUuid").and_then(Value::as_str).unwrap_or_default();
                let command = commands.get(parent).unwrap_or_else(|| panic!("{name}: output {} is not under a command line: {out:?}", uuid(v)));
                Some((command.clone(), out))
            })
            .collect()
    }

    #[test]
    fn every_recorded_output_is_parented_to_its_command_line() {
        let local = outputs_under_commands("local-commands");
        let commands: Vec<&str> = local.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(commands, ["/context", "/effort low", "/model sonnet", "/usage", "/mcp", "/usage", "/login", "/compact"]);
        assert_eq!(local.last().unwrap().1, "Compacted");
        assert_eq!(local[6].1, "/login isn't available in this environment.");

        let slash: Vec<String> = outputs_under_commands("slash-commands").into_iter().map(|(c, _)| c).collect();
        assert_eq!(slash, ["/help", "/context"]);

        let terminal_only = outputs_under_commands("slash-terminal-only");
        assert_eq!(terminal_only.len(), 59);
        for (c, out) in &terminal_only {
            assert_eq!(out, &format!("{c} isn't available in this environment."));
        }

        let tui = outputs_under_commands("sessions/slash-tui");
        assert_eq!(tui.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), ["/context", "/context"]);
        assert!(tui.iter().all(|(_, out)| out.contains('\u{1b}')), "the TUI's output keeps its ANSI colour");
    }

    #[test]
    fn a_typed_commands_line_is_the_prompts_own() {
        for name in ["local-commands", "slash-commands"] {
            let prompts: BTreeSet<String> = recorded(name, "stdin")
                .iter()
                .filter(|v| v.get("type").and_then(Value::as_str) == Some("user"))
                .map(|v| uuid(v).to_string())
                .collect();
            let lines = recorded(name, "file");
            let echoes: Vec<&Value> = lines
                .iter()
                .filter(|v| v.get("type").and_then(Value::as_str) == Some("user"))
                .filter(|v| text_of(v).and_then(|t| command_label(&t)).is_some())
                .filter(|v| lines.iter().any(|o| o.get("parentUuid") == v.get("uuid") && text_of(o).is_some_and(|t| output(&t).is_some())))
                .collect();
            assert!(!echoes.is_empty(), "{name}");
            for v in echoes {
                assert!(prompts.contains(uuid(v)), "{name}: {} is not a prompt's uuid", uuid(v));
            }
        }
    }
}
