use super::{git, NewWorkspace, Registry, RegistryStore, Space, Workspace};
use crate::automations::store::Store;
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{LazyLock, Mutex},
};
use uuid::Uuid;

impl Registry {
    pub(crate) fn admit_workspace(&self, id: Uuid) -> Result<()> {
        let w = self.workspaces.get(&id).context("unknown workspace")?;
        ensure!(
            w.archived_at.is_none(),
            "{} is archived. Run ccm workspace unarchive {id} then use --cwd {}",
            w.path.display(),
            w.path.display()
        );
        Ok(())
    }
}

impl RegistryStore {
    pub fn automations(&self) -> Store {
        Store::new(&self.dir)
    }

    pub fn init_automation(
        &self,
        key: &str,
        name: &str,
        repo: Option<&str>,
    ) -> Result<(Uuid, Workspace)> {
        self.create_new(&NewWorkspace {
            space: key,
            repo,
            name,
            automation: true,
            ..NewWorkspace::default()
        })
    }
}

// A ref can move without changing HEAD. Unknown Git layouts bypass the cache.
fn head_revision(dir: &Path) -> Option<String> {
    let head = fs::read_to_string(dir.join("HEAD")).ok()?;
    let oid = if let Some(name) = head.trim().strip_prefix("ref: ") {
        if !name.starts_with("refs/")
            || !Path::new(name)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }
        match fs::read_to_string(dir.join(name)) {
            Ok(value) => value,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::read_to_string(dir.join("packed-refs"))
                    .ok()?
                    .lines()
                    .find_map(|line| {
                        let (hash, reference) = line.split_once(' ')?;
                        (reference == name).then(|| hash.to_owned())
                    })?
            }
            Err(_) => return None,
        }
    } else {
        head
    };
    let oid = oid.trim();
    (matches!(oid.len(), 40 | 64) && oid.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| oid.to_owned())
}

struct Marker {
    revision: String,
    kind: Option<String>,
}

fn cached_kind(
    dir: &Path,
    read: impl FnOnce() -> Result<Option<String>>,
) -> Result<Option<String>> {
    static MARKERS: LazyLock<Mutex<HashMap<PathBuf, Marker>>> = LazyLock::new(Mutex::default);
    let Some(revision) = head_revision(dir) else {
        return read();
    };
    let cache = || {
        MARKERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some(hit) = cache().get(dir).filter(|m| m.revision == revision) {
        return Ok(hit.kind.clone());
    }
    let kind = read()?;
    if head_revision(dir).as_ref() == Some(&revision) {
        cache().insert(
            dir.to_owned(),
            Marker {
                revision,
                kind: kind.clone(),
            },
        );
    }
    Ok(kind)
}

impl Space {
    /// The explicit automation kind at harness HEAD. Without a marker, init uses the space default.
    pub fn automation_kind(&self) -> Result<Option<String>> {
        let harness = self.repo_path(self.harness);
        let dir = harness.join(".git");
        if !dir.try_exists()? {
            return Ok(None);
        }
        let marker = cached_kind(&dir, || self.read_automation_kind(&harness))?;
        if let Some(key) = &marker {
            self.kind(key)
                .context("automation-kind is not registered. Run ccm space sync")?;
        }
        Ok(marker)
    }

    fn read_automation_kind(&self, harness: &Path) -> Result<Option<String>> {
        let entry = git::git(
            harness,
            &[
                "--no-lazy-fetch",
                "ls-tree",
                "HEAD",
                "--",
                "automation-kind",
            ],
        )?;
        if entry.is_empty() {
            return Ok(None);
        }
        let key = git::git(
            harness,
            &[
                "--no-lazy-fetch",
                "cat-file",
                "blob",
                "HEAD:automation-kind",
            ],
        )?;
        let key = key.trim();
        ensure!(
            self.config()?.kinds.iter().any(|k| k.key == key),
            "automation-kind must name one kind from space.toml, got {key:?}"
        );
        Ok(Some(key.to_owned()))
    }

    pub(super) fn creation(
        &self,
        space: &str,
        kind: Option<&str>,
        repo: Option<Uuid>,
        init: bool,
    ) -> Result<Creation> {
        let marker = self.automation_kind()?;
        let linked = repo.filter(|&r| Some(r) != self.kb);
        let chosen = if init {
            self.select_kind(space, marker.as_deref(), false)?
        } else if kind.is_some() && kind == marker.as_deref() {
            self.select_kind(space, kind, false)?
        } else {
            self.select_kind(space, kind, linked.is_some())?
        };
        let automation = init || marker.as_deref() == Some(chosen.key.as_str());
        ensure!(
            !automation || repo.is_none() || linked.is_some(),
            "an automation cannot link to the knowledge base"
        );
        Ok(Creation {
            kind: chosen.key.clone(),
            linked,
            automation,
        })
    }
}

pub(super) struct Creation {
    pub kind: String,
    pub linked: Option<Uuid>,
    pub automation: bool,
}

impl Creation {
    pub fn prepare(&self, w: &Workspace) -> Result<()> {
        if !self.automation {
            return Ok(());
        }
        for dir in ["state", "scratch"] {
            fs::create_dir_all(w.path.join(dir))?;
        }
        let agents = w.path.join("AGENTS.md");
        if !agents.try_exists()? {
            fs::write(agents, "# Automation\n")?;
        }
        let config = w.path.join("automation.toml");
        if !config.try_exists()? {
            let script = w.path.join("run.sh");
            if !script.try_exists()? {
                fs::write(script, "#!/bin/sh\nset -eu\ndate -u\n")?;
            }
            fs::write(config, "command = [\"sh\", \"run.sh\"]\n")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_kind_cache_follows_the_commit_including_absent_markers() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let first = "a".repeat(40);
        let second = "b".repeat(40);
        fs::create_dir_all(dir.join("refs/heads"))?;
        fs::write(dir.join("HEAD"), "ref: refs/heads/main\n")?;
        fs::write(
            dir.join("packed-refs"),
            format!("{first} refs/heads/main\n"),
        )?;
        assert_eq!(cached_kind(dir, || Ok(None))?, None);
        let unexpected = || panic!("unchanged harness HEAD must not start Git again");
        assert_eq!(cached_kind(dir, unexpected)?, None);
        fs::write(dir.join("refs/heads/main"), &second)?;
        let marker = Some("daily".to_owned());
        assert_eq!(cached_kind(dir, || Ok(marker.clone()))?, marker);
        fs::write(dir.join("HEAD"), &second)?;
        assert_eq!(cached_kind(dir, unexpected)?, marker);
        fs::write(dir.join("HEAD"), first)?;
        assert_eq!(cached_kind(dir, || Ok(None))?, None);
        Ok(())
    }
}
