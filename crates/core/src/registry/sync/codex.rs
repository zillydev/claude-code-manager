use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub(super) const COMMAND: &str = "ccm hook codex-session-start";

pub(super) fn guard() -> Value {
    super::Client::Codex.command(
        r#"d=${CODEX_HOME:-$HOME/.codex}; { /bin/sh "$d/ccm-guard.sh" || /bin/sh "$d/ccm-roots.sh"; }"#,
    )
}

pub(super) fn merge(doc: &mut Value) -> Result<()> {
    let hooks = doc
        .as_object_mut()
        .context("expected an object")?
        .entry("hooks")
        .or_insert(json!({}));
    let groups = hooks
        .as_object_mut()
        .context("hooks must be an object")?
        .entry("SessionStart")
        .or_insert(json!([]))
        .as_array_mut()
        .context("SessionStart must be an array")?;
    let mut installed = false;
    for group in groups.iter_mut() {
        let entries = group
            .get_mut("hooks")
            .and_then(Value::as_array_mut)
            .context("SessionStart hooks must be an array")?;
        entries.retain_mut(|entry| {
            if entry["command"] != COMMAND {
                return true;
            }
            if installed {
                return false;
            }
            entry["type"] = json!("command");
            entry["additionalContextLimit"] = json!(20000);
            installed = true;
            true
        });
    }
    if !installed {
        let entry = json!({"type":"command","command":COMMAND,"additionalContextLimit":20000});
        groups.push(json!({"hooks":[entry]}));
    }
    let pre = hooks
        .as_object_mut()
        .context("invalid hooks")?
        .entry("PreToolUse")
        .or_insert(json!([]))
        .as_array_mut()
        .context("PreToolUse must be an array")?;
    let guard = guard();
    let previous =
        super::Client::Codex.command(r#"/bin/sh "${CODEX_HOME:-$HOME/.codex}/ccm-guard.sh""#);
    let mut found = false;
    for group in pre.iter_mut() {
        let entries = group
            .get_mut("hooks")
            .and_then(Value::as_array_mut)
            .context("invalid PreToolUse hooks")?;
        entries.retain_mut(|e| {
            if e["command"] != guard["command"]
                && e["command"] != previous["command"]
                && !e["command"]
                    .as_str()
                    .is_some_and(|c| c.starts_with(": ccm-guard;"))
            {
                return true;
            }
            if found {
                return false;
            }
            *e = guard.clone();
            found = true;
            true
        });
    }
    if !found {
        pre.push(json!({"hooks":[guard]}));
    }
    Ok(())
}

pub(super) fn marker_configured(home: &Path) -> bool {
    let Ok(text) = fs::read_to_string(home.join("config.toml")) else {
        return false;
    };
    let Ok(config) = toml::from_str::<toml::Table>(&text) else {
        return false;
    };
    config
        .get("project_root_markers")
        .and_then(toml::Value::as_array)
        .is_some_and(|markers| markers.iter().any(|m| m.as_str() == Some(".ccm-space")))
}
