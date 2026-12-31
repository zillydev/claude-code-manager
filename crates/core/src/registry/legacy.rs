//! Workspace types in registries and harnesses written before `ccm` dropped them: read, ignored and never written.
use super::{git, Registry, SpaceConfig};
use anyhow::{ensure, Result};
use serde_json::Value;
use std::{ffi::OsStr, path::Path, process::Command};

const TABLE: &str = "[kinds] in space.toml";
const PATHS: [&str; 3] = ["kinds", "template", "automation-kind"];

/// Parses `registry.json` without the type keys of its spaces and workspaces, every other unknown key an error.
pub(super) fn registry(bytes: &[u8]) -> serde_json::Result<Registry> {
    let mut doc: Value = serde_json::from_slice(bytes)?;
    for (table, key) in [("spaces", "kinds"), ("workspaces", "kind")] {
        let entries = doc.get_mut(table).and_then(Value::as_object_mut);
        for entry in entries.into_iter().flat_map(|t| t.values_mut()) {
            if let Some(fields) = entry.as_object_mut() {
                fields.remove(key);
            }
        }
    }
    serde_json::from_value(doc)
}

fn found(config: Option<&SpaceConfig>, files: &str) -> Vec<&'static str> {
    let table = config.is_some_and(|c| c.legacy_kinds.is_some());
    let listed = |path: &&str| files.split('\0').any(|f| Path::new(f).starts_with(path));
    table
        .then_some(TABLE)
        .into_iter()
        .chain(PATHS.into_iter().filter(listed))
        .collect()
}

/// What the harness at `root` still commits for workspace types.
pub(super) fn committed(root: &Path, config: Option<&SpaceConfig>) -> Result<Vec<&'static str>> {
    let mut args = vec![
        "--no-lazy-fetch",
        "ls-tree",
        "-z",
        "--name-only",
        "HEAD",
        "--",
    ];
    args.extend(PATHS);
    Ok(found(config, &git::git(root, &args)?))
}

impl SpaceConfig {
    /// Checks what a harness commit stages. It may keep the types its parent has, which the answer names, never add any.
    pub fn check_index(&self, root: &Path, index: Option<&OsStr>) -> Result<Vec<&'static str>> {
        let mut cmd = Command::new("git");
        cmd.current_dir(root)
            .args(["ls-files", "-z", "--"])
            .args(PATHS);
        if let Some(index) = index {
            cmd.env("GIT_INDEX_FILE", index);
        }
        let files = git::checked(git::run(&mut cmd, "git ls-files")?, "git ls-files")?;
        let staged = found(Some(self), &files);
        if staged.is_empty() {
            return Ok(staged);
        }
        let had = if git::predicate(root, &["rev-parse", "-q", "--verify", "HEAD"])? {
            let config = git::git(root, &["cat-file", "blob", "HEAD:space.toml"]);
            let config = config.and_then(|text| SpaceConfig::parse(&text)).ok();
            committed(root, config.as_ref())?
        } else {
            Vec::new()
        };
        let added: Vec<_> = staged
            .iter()
            .filter(|s| !had.contains(s))
            .copied()
            .collect();
        ensure!(
            added.is_empty(),
            "remove {}: workspaces have no types, and ccm makes their starting files",
            added.join(", ")
        );
        Ok(staged)
    }
}
