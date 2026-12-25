use super::super::{Registry, RegistryStore};
use crate::store::json_file;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{fs, io::Write, os::unix::fs::PermissionsExt, path::Path};

pub(super) const COMMAND: &str = "ccm hook codex-session-start";

fn failure_scope(reg: &Registry) -> String {
    if reg.spaces.is_empty() {
        return "exit 0".into();
    }
    let patterns = reg
        .spaces
        .values()
        .map(|space| {
            let path = space.root.to_string_lossy().replace('\'', "'\\''");
            format!("'{}/'*", path.trim_end_matches('/'))
        })
        .collect::<Vec<_>>()
        .join("|");
    format!(r#"case "$(pwd -P)/" in {patterns}) ;; *) exit 0 ;; esac"#)
}

pub(super) fn guard() -> Value {
    super::Client::Codex.command(
        r#"d=${CODEX_HOME:-$HOME/.codex}; { /bin/sh "$d/ccm-guard.sh" || /bin/sh "$d/ccm-roots.sh"; }"#,
    )
}

pub(super) fn script(home: &Path, store: &RegistryStore, check: bool) -> Result<()> {
    let root = home.canonicalize()?;
    let state = store.dir.join("delivery/codex.json");
    let reg = store.load()?;
    super::Outputs::apply(&root, &state, check, |out| {
        let scope = failure_scope(&reg);
        out.copy_text(
            Path::new("ccm-roots.sh"),
            Ok(format!("#!/bin/sh\n{scope}\nexit 1\n")),
        );
        let script = super::Client::Codex.script(&scope);
        out.copy_text(Path::new("ccm-guard.sh"), Ok(script));
    })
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

pub(super) fn install(home: &Path, store: &RegistryStore) -> Result<()> {
    fs::create_dir_all(home)?;
    let hooks = home.join("hooks.json");
    let path = if hooks.is_symlink() {
        hooks.canonicalize()?
    } else {
        hooks
    };
    json_file::locked(&path, || {
        let original = if path.try_exists()? {
            Some(fs::read(&path)?)
        } else {
            None
        };
        let mut doc: Value = match &original {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => json!({}),
        };
        let before = doc.clone();
        script(home, store, false)?;
        merge(&mut doc)?;
        if doc == before {
            return Ok(());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("missing parent")?)?;
        let mode = if original.is_some() {
            path.metadata()?.permissions().mode() & 0o777
        } else {
            0o600
        };
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
        serde_json::to_writer_pretty(&mut tmp, &doc)?;
        tmp.write_all(b"\n")?;
        tmp.as_file().sync_all()?;
        if let Some(raw) = original {
            ensure!(fs::read(&path)? == raw, "hooks file changed during sync");
            tmp.persist(&path)?;
        } else {
            tmp.persist_noclobber(&path)?;
        }
        Ok(())
    })
    .with_context(|| format!("configuring {}", path.display()))
}
