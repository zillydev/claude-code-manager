use super::{codex, scripts, Client, Outputs, RegistryStore};
use crate::store::json_file;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::{ErrorKind, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn claude(doc: &mut Value) -> Result<()> {
    let hooks = doc
        .as_object_mut()
        .context("expected an object")?
        .entry("hooks")
        .or_insert(json!({}))
        .as_object_mut()
        .context("hooks must be an object")?;
    let startup = json!({"type":"command","command":"ccm hook session-start claude"});
    for (event, entry, matcher) in [
        ("PreToolUse", scripts::hook(Client::Claude), "*"),
        ("SessionStart", startup.clone(), "startup|clear|compact"),
        ("SubagentStart", startup, "*"),
    ] {
        let groups = hooks
            .entry(event)
            .or_insert(json!([]))
            .as_array_mut()
            .with_context(|| format!("hooks.{event} must be an array"))?;
        let mut installed = false;
        for group in groups.iter_mut() {
            let applies = group
                .get("matcher")
                .is_none_or(|m| m == matcher || m == "*");
            let entries = group
                .get_mut("hooks")
                .and_then(Value::as_array_mut)
                .with_context(|| format!("hooks.{event} needs a hooks array"))?;
            entries.retain_mut(|hook| {
                if hook["command"] != entry["command"] {
                    return true;
                }
                if !applies || installed {
                    return false;
                }
                *hook = entry.clone();
                installed = true;
                true
            });
        }
        if !installed {
            groups.push(json!({"matcher":matcher,"hooks":[entry]}));
        }
    }
    Ok(())
}

fn merge(client: Client, doc: &mut Value) -> Result<()> {
    match client {
        Client::Codex => codex::merge(doc),
        Client::Claude => claude(doc),
        Client::Agy => {
            let entries = doc.as_object_mut().context("expected an object")?;
            entries.insert(
                "ccm-guards".into(),
                json!({"PreToolUse":[{"matcher":"*","hooks":[scripts::hook(client)]}]}),
            );
            entries.insert(
                "ccm-context".into(),
                json!({"SessionStart":[{"type":"command","command":"ccm hook session-start agy"}]}),
            );
            Ok(())
        }
        Client::OpenCode => Ok(()),
    }
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn update(path: &Path, mut edit: impl FnMut(&mut Value) -> Result<()>) -> Result<()> {
    for _ in 0..5 {
        let target = if path.is_symlink() {
            path.canonicalize()?
        } else {
            path.to_owned()
        };
        let raw = read(&target)?;
        let mut doc = match &raw {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => json!({}),
        };
        let before = doc.clone();
        edit(&mut doc)?;
        if before == doc {
            return Ok(());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(target.parent().context("missing parent")?)?;
        serde_json::to_writer_pretty(&mut tmp, &doc)?;
        tmp.write_all(b"\n")?;
        if raw.is_some() {
            let mode = match target.metadata() {
                Ok(meta) => meta.permissions().mode() & 0o7777,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))?;
        }
        tmp.as_file().sync_all()?;
        if raw.is_some() {
            if read(&target)? != raw {
                continue;
            }
            tmp.persist(&target)?;
        } else if let Err(e) = tmp.persist_noclobber(&target) {
            if e.error.kind() == ErrorKind::AlreadyExists {
                continue;
            }
            return Err(e.into());
        }
        return Ok(());
    }
    anyhow::bail!("settings changed repeatedly during sync. Retry ccm space sync")
}

pub(super) struct Installation<'a> {
    pub client: Client,
    home: &'a Path,
    pub path: PathBuf,
    store: &'a RegistryStore,
}

impl Installation<'_> {
    fn files(&self) -> Result<[(&'static str, String); 2]> {
        let reg = self.store.load()?;
        Ok([
            ("ccm-roots.sh", scripts::roots(self.client, &reg)),
            ("ccm-guard.sh", scripts::guard(self.client)),
        ])
    }

    fn scripts(&self, check: bool) -> Result<()> {
        let root = self.home.canonicalize()?;
        let state = self
            .store
            .dir
            .join("delivery")
            .join(format!("{}.json", self.client.name()));
        let files = self.files()?;
        Outputs::apply(&root, &state, check, |out| {
            for (name, text) in files {
                out.script(name, text);
            }
        })
    }

    fn settings(&self) -> Result<()> {
        let original: Value = serde_json::from_slice(&fs::read(&self.path)?)?;
        let mut merged = original.clone();
        merge(self.client, &mut merged)?;
        ensure!(original == merged, "missing or stale hooks");
        Ok(())
    }

    pub fn check(&self) -> Result<()> {
        self.settings()?;
        self.scripts(true)
    }

    fn install(&self) -> Result<()> {
        json_file::locked(&self.path, || {
            self.scripts(false)?;
            self.scripts(true)?;
            update(&self.path, |doc| merge(self.client, doc))?;
            self.settings()
        }).with_context(|| format!("configuring {}. Repair any malformed JSON or edited scripts and run ccm space sync", self.path.display()))
    }
}

impl RegistryStore {
    pub fn with_client_homes(mut self, claude: PathBuf, agy: PathBuf, codex: PathBuf) -> Self {
        self.claude_home = Some(claude);
        self.agy_config = Some(agy);
        self.codex_home = Some(codex);
        self
    }

    pub(super) fn installations(&self) -> impl Iterator<Item = Installation<'_>> {
        [
            (Client::Claude, &self.claude_home, "settings.json"),
            (Client::Agy, &self.agy_config, "hooks.json"),
            (Client::Codex, &self.codex_home, "hooks.json"),
        ]
        .into_iter()
        .filter_map(|(client, home, file)| {
            let home = home.as_deref()?;
            Some(Installation {
                client,
                home,
                path: home.join(file),
                store: self,
            })
        })
    }

    pub(in crate::registry) fn sync_hooks(&self) -> Result<()> {
        for installation in self.installations() {
            installation.install()?;
        }
        Ok(())
    }

    pub fn restore_hooks(&self) -> Result<()> {
        // Keep the last known roots when the command cannot read its registry.
        if !self.load().is_ok_and(|reg| !reg.spaces.is_empty()) {
            return Ok(());
        }
        for installation in self.installations() {
            if installation.settings().is_err()
                || ["ccm-guard.sh", "ccm-roots.sh"]
                    .iter()
                    .any(|file| !installation.home.join(file).is_file())
            {
                installation.install()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_competing_settings_writer_keeps_its_keys_and_mode() {
        for exists in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let file = temp.path().join("settings.json");
            if exists {
                fs::write(&file, "{}").unwrap();
            }
            let mut writes = 0;
            json_file::locked(&file, || {
                update(&file, |doc| {
                    writes += 1;
                    if writes == 1 {
                        fs::write(&file, r#"{"other":42,"hooks":{"SessionStart":[{"hooks":[{"command":"keep"}]}]}}"#)?;
                        fs::set_permissions(&file, fs::Permissions::from_mode(0o640))?;
                    }
                    claude(doc)
                })
            }).unwrap();
            assert_eq!(writes, 2);
            let mut doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(doc["other"], 42);
            assert_eq!(
                doc["hooks"]["SessionStart"][0]["hooks"][0]["command"],
                "keep"
            );
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o640);
            let before = doc.clone();
            claude(&mut doc).unwrap();
            assert_eq!(doc, before);
        }
    }
}
