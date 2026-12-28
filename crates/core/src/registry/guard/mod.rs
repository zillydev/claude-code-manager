//! Pre-tool decisions use the supplied working folders, never the guard process's current project.
mod lexer;
mod log;
mod shell;
use super::{catalog::main_of, Registry, RegistryStore};
use crate::store::paths;
use anyhow::{ensure, Context, Result};
pub use log::{Entry, Log};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub enum Client {
    Claude,
    Codex,
    Agy,
}

impl Client {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }
}

#[derive(Debug)]
pub struct Refusal {
    pub rule: &'static str,
    pub reason: String,
}

fn deny(rule: &'static str, reason: impl Into<String>) -> Refusal {
    Refusal {
        rule,
        reason: reason.into(),
    }
}

fn canonical(path: &Path) -> PathBuf {
    if let Ok(p) = path.canonicalize() {
        return p;
    }
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => (),
            _ => {
                resolved.push(component);
                if resolved.is_symlink() {
                    if let Ok(target) = resolved.canonicalize() {
                        resolved = target;
                    }
                }
            }
        }
    }
    resolved
}

fn patch_paths(patch: &str) -> impl Iterator<Item = &str> {
    patch.lines().filter_map(|line| {
        [
            "*** Add File: ",
            "*** Update File: ",
            "*** Delete File: ",
            "*** Move to: ",
        ]
        .iter()
        .find_map(|p| line.strip_prefix(p))
    })
}

fn field<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| args[*k].as_str().filter(|s| !s.is_empty()))
}

struct Call<'a> {
    session: PathBuf,
    cwd: PathBuf,
    command: Option<&'a str>,
    paths: Vec<&'a str>,
    texts: Vec<&'a str>,
    edit: bool,
}

impl<'a> Call<'a> {
    fn parse(client: Client, event: &'a Value, default: &Path) -> Result<Self> {
        let (tool, args) = match client {
            Client::Agy => (&event["toolCall"]["name"], &event["toolCall"]["args"]),
            _ => (&event["tool_name"], &event["tool_input"]),
        };
        let tool = tool.as_str().context("missing tool name")?;
        let cwd = default.join(field(event, &["cwd"]).unwrap_or(""));
        // Codex reports the tool's workdir in cwd but starts hooks in the session folder.
        let session = match client {
            Client::Codex => canonical(default),
            _ => canonical(&cwd.join(field(event, &["workspace_cwd"]).unwrap_or(""))),
        };
        let cwd = canonical(
            &cwd.join(
                field(args, &["Cwd", "workdir", "cwd"])
                    .or_else(|| field(event, &["exec_cwd"]))
                    .unwrap_or(""),
            ),
        );
        let mut paths = Vec::new();
        let mut texts = Vec::new();
        let mut command = None;
        let edit = matches!(
            tool,
            "Write"
                | "Edit"
                | "MultiEdit"
                | "NotebookEdit"
                | "write_file"
                | "edit_file"
                | "write_to_file"
                | "replace_file_content"
                | "multi_replace_file_content"
                | "apply_patch"
        );
        if matches!(
            tool,
            "Bash" | "run_command" | "exec_command" | "shell" | "shell_command"
        ) {
            command =
                Some(field(args, &["command", "CommandLine", "cmd"]).context("missing command")?);
        } else if tool == "apply_patch" {
            let patch = field(args, &["command", "patch", "input"])
                .or_else(|| args.as_str())
                .context("missing patch")?;
            paths.extend(patch_paths(patch));
            ensure!(!paths.is_empty(), "no edit paths in patch");
        } else {
            for key in [
                "file_path",
                "notebook_path",
                "TargetFile",
                "Path",
                "AbsolutePath",
                "DirectoryPath",
                "SearchPath",
                "SearchDirectory",
                "ScriptPath",
                "path",
                "file",
            ] {
                if let Some(value) = args[key].as_str().filter(|s| !s.is_empty()) {
                    paths.push(value);
                }
            }
            for key in ["Query", "Script"] {
                if let Some(value) = args[key].as_str().filter(|s| !s.is_empty()) {
                    texts.push(value);
                }
            }
            ensure!(!edit || !paths.is_empty(), "missing edit path");
        }
        Ok(Self {
            session,
            cwd,
            command,
            paths,
            texts,
            edit,
        })
    }
}

impl RegistryStore {
    pub fn pre_tool(
        &self,
        client: Client,
        event: &Value,
        default: &Path,
        home: &Path,
    ) -> Option<Refusal> {
        let decision = self.decide(client, event, default, home).unwrap_or_else(|e| {
            let recovery = "From a terminal, repair space.toml, registry.json or the hook input and run ccm space doctor, then ccm space sync.";
            Some(deny("guard-error", format!("Cannot verify this call: {e:#}. {recovery}")))
        });
        if let Some(block) = &decision {
            self.record(client, block);
        }
        decision
    }

    fn decide(
        &self,
        client: Client,
        event: &Value,
        default: &Path,
        home: &Path,
    ) -> Result<Option<Refusal>> {
        let call = Call::parse(client, event, default)?;
        ensure!(
            paths::registry_json(&self.dir).is_file(),
            "missing registry.json"
        );
        let reg = self.load()?;
        let mut files = Vec::new();
        for raw in &call.paths {
            let path =
                shell::resolve(Some(&call.cwd), raw, home).unwrap_or_else(|| call.cwd.join(raw));
            files.push(canonical(&path));
        }
        for (name, space) in &reg.spaces {
            let config = space
                .config()
                .map_err(|_| anyhow::anyhow!("cannot read committed space.toml for {name}"))?;
            for file in config.protected_files {
                let Some(name) = Path::new(&file).file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if call.command.is_some_and(|s| s.contains(name))
                    || call.paths.iter().any(|p| p.contains(name))
                    || call.texts.iter().any(|t| t.contains(name))
                    || files
                        .iter()
                        .any(|p| p.file_name().is_some_and(|n| n == name))
                {
                    return Ok(Some(deny(
                        "protected-file",
                        "This names a protected file. Ask the user to handle it.",
                    )));
                }
            }
        }
        if call.edit {
            for file in files {
                if let Some(block) = self.edit_block(&reg, &call, &file) {
                    return Ok(Some(block));
                }
            }
        }
        if let Some(text) = call.command {
            let mut protected = None;
            for action in shell::actions(text, &call.cwd, home) {
                let block = match action {
                    shell::Action::Launch(_)
                        if matches!(client, Client::Codex)
                            && reg.space_at(&call.session).is_none() =>
                    {
                        None
                    }
                    shell::Action::Launch(dir) => launch(&reg, dir.as_deref(), &call.session),
                    shell::Action::Write(file) => self.edit_block(&reg, &call, &canonical(&file)),
                    shell::Action::Remove(removal) => {
                        let all = protected.get_or_insert_with(|| self.protected(&reg));
                        self.edit_block(&reg, &call, &canonical(&removal.path))
                            .or_else(|| parent_block(all, &removal))
                    }
                };
                if block.is_some() {
                    return Ok(block);
                }
            }
        }
        if let Some((id, w)) = reg.containing(&call.session) {
            // Delivery errors belong to doctor and sync, never to an unrelated tool decision.
            let _ = self.refresh_repo_rules(id, w);
        }
        Ok(None)
    }

    fn edit_block(&self, reg: &Registry, call: &Call<'_>, path: &Path) -> Option<Refusal> {
        let hint = |main: &Path, name: &str| {
            reg.containing(&call.session)
                .and_then(|(_, w)| w.edit_hint(main, &call.cwd))
                .unwrap_or_else(|| format!("Run ccm repo add {name} and edit its worktree."))
        };
        let automations = self.dir.join("automations");
        if path.starts_with(canonical(&automations)) {
            return Some(deny(
                "store-edit",
                "Use ccm automation to change the automation store.",
            ));
        }
        for (file, command) in [
            (
                paths::registry_json(&self.dir),
                "ccm space, ccm workspace or ccm repo",
            ),
            (paths::todos_json(&self.dir), "ccm todo"),
        ] {
            if path == canonical(&file) {
                return Some(deny(
                    "store-edit",
                    format!("Use {command} to change {}.", file.display()),
                ));
            }
        }
        if let Some((_, w)) = reg.containing(path) {
            if let Ok(rel) = path.strip_prefix(w.path.join("read")) {
                let main = rel
                    .iter()
                    .next()
                    .and_then(|dir| main_of(&w.path.join("read").join(dir)).ok());
                let repo = main.and_then(|main| {
                    reg.repos.iter().find(|(id, r)| {
                        r.space == w.space && reg.spaces[&r.space].repo_path(**id) == main
                    })
                });
                let hint = repo.map_or_else(
                    || "Run ccm space doctor to identify the checkout.".to_owned(),
                    |(id, r)| hint(&reg.spaces[&r.space].repo_path(*id), &r.name),
                );
                return Some(deny(
                    "read-edit",
                    format!("This is a read-only snapshot. {hint}"),
                ));
            }
        }
        for (id, repo) in &reg.repos {
            let main = reg.spaces[&repo.space].repo_path(*id);
            if path.starts_with(&main)
                && !["MERGE_HEAD", "SQUASH_MSG"]
                    .iter()
                    .any(|m| main.join(".git").join(m).is_file())
            {
                return Some(deny(
                    "main-edit",
                    format!(
                        "This main copy changes only by merge. {}",
                        hint(&main, &repo.name)
                    ),
                ));
            }
        }
        None
    }

    /// Where the main copies and `ccm` stores are, which no command may remove along with a folder above them.
    fn protected(&self, reg: &Registry) -> Vec<Protected> {
        let mut all = Vec::new();
        for file in [paths::registry_json(&self.dir), paths::todos_json(&self.dir)] {
            let Some(name) = file.file_name().filter(|_| file.exists()) else {
                continue;
            };
            // A linked config folder is lost with the link as well as with its target.
            for path in [canonical(&file), placed(&self.dir).join(name)] {
                all.push(Protected {
                    path,
                    rule: "store-edit",
                    what: format!("{}, which only ccm changes", file.display()),
                });
            }
        }
        let dir = self.dir.join("automations");
        if dir.exists() {
            for path in [
                canonical(&dir),
                placed(&dir),
                placed(&self.dir).join("automations"),
            ] {
                all.push(Protected {
                    path,
                    rule: "store-edit",
                    what: format!("{}, which only ccm automation changes", dir.display()),
                });
            }
        }
        for (id, repo) in &reg.repos {
            let main = reg.spaces[&repo.space].repo_path(*id);
            if main.exists() {
                all.push(Protected {
                    path: canonical(&main),
                    rule: "main-edit",
                    what: format!(
                        "the main copy of {}, which changes only by merge",
                        repo.name
                    ),
                });
            }
        }
        all
    }
}

struct Protected {
    path: PathBuf,
    rule: &'static str,
    what: String,
}

/// A path with links resolved except in its last component.
fn placed(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => canonical(parent).join(name),
        _ => canonical(path),
    }
}

fn parent_block(all: &[Protected], removal: &shell::Removal) -> Option<Refusal> {
    let (path, glob) = (removal.path.as_path(), removal.glob.as_deref());
    // Removing a link leaves its target, except when a trailing slash names the target.
    let link = glob.is_none()
        && path.is_symlink()
        && !path.as_os_str().as_encoded_bytes().ends_with(b"/");
    let path = if link { placed(path) } else { canonical(path) };
    let held = all.iter().find(|p| {
        p.path.strip_prefix(&path).is_ok_and(|rel| {
            let named = rel.iter().count() == usize::from(glob.is_some());
            let reached = removal.folders || link || named && !p.path.is_dir();
            reached
                && glob.is_none_or(|glob| {
                    rel.iter()
                        .next()
                        .is_some_and(|name| shell::matches(glob, &name.to_string_lossy()))
                })
        })
    })?;
    Some(deny(
        held.rule,
        format!(
            "This would remove {}. Remove just the files you mean.",
            held.what
        ),
    ))
}

fn launch(reg: &Registry, dir: Option<&Path>, session: &Path) -> Option<Refusal> {
    if reg.spaces.is_empty() {
        return None;
    }
    let home = reg
        .containing(session)
        .filter(|(_, w)| w.archived_at.is_none())
        .map(|(_, w)| format!("Start the agent from {}.", w.path.display()))
        .unwrap_or_else(|| "Start the agent from an active workspace root.".into());
    let reason=match dir.map(canonical){
        None=>format!("Write the directory out explicitly. {home} Use ccm workspace ls to find workspace roots."),
        Some(dir)=>match reg.containing(&dir){
            Some((id,w)) if w.archived_at.is_some()=>format!("Run ccm workspace unarchive {id} and start the agent from {}.",w.path.display()),
            Some((_,w)) if w.path==dir && w.path.is_dir()=>return None,
            Some((_,w))=>format!("Start the agent from the workspace root {}.",w.path.display()),
            None=>format!("{home} Use ccm workspace ls or ccm workspace create."),
        }
    };
    Some(deny("agent-cwd", reason))
}

impl Client {
    pub fn response(self, denial: Option<&str>) -> String {
        match (self, denial) {
            (Self::Claude | Self::Codex, Some(msg)) => serde_json::json!({"hookSpecificOutput":{
                "hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":msg
            }}).to_string(),
            (Self::Agy, Some(msg)) => serde_json::json!({"decision":"deny","reason":msg}).to_string(),
            (Self::Agy, None) => serde_json::json!({"decision":"allow"}).to_string(),
            (_,None)=>String::new(),
        }
    }

    pub(super) fn hook(self, script: &Path) -> Value {
        let quoted = format!("'{}'", script.to_string_lossy().replace('\'', "'\\''"));
        self.command(&format!("/bin/sh {quoted}"))
    }

    pub(super) fn command(self, run: &str) -> Value {
        let deny = self.response(Some(
            "ccm guard unavailable. From a terminal run ccm space sync.",
        ));
        let command = format!("{run} 2>/dev/null || echo '{deny}'");
        serde_json::json!({"type":"command","command":command})
    }

    pub(super) fn script(self, failure_scope: &str) -> String {
        let name = self.name();
        let fallback = self.response(Some(concat!(
            "ccm guard unavailable (missing, crashed or timed out). ",
            "From a terminal, restore ccm on PATH, run ccm space doctor and ccm space sync, then restart the session."
        )));
        // The recovery path cannot depend on a working ccm, and never interpolates the tool request.
        format!(
            r#"#!/bin/sh
rc=0
out=$(/usr/bin/timeout -k 1 3 ccm hook pre-tool-use {name} --json 2>/dev/null) || rc=$?
if [ "$rc" = 0 ]; then
    if [ -n "$out" ]; then printf '%s\n' "$out"; fi
else
    {failure_scope}
    d=${{CLAUDE_CODE_MANAGER_CONFIG_DIR:-${{XDG_CONFIG_HOME:-$HOME/.config}}/claude-code-manager}}
    if [ -d "$d" ] && [ ! -L "$d/hooks.jsonl" ]; then
        (umask 077; printf '{{"at":"%s","client":"{name}","rule":"guard-error","reason":"ccm unavailable (status %s)"}}\n' "$(/bin/date -u +%Y-%m-%dT%H:%M:%SZ)" "$rc" >> "$d/hooks.jsonl") 2>/dev/null || :
    fi
    printf '%s\n' '{fallback}'
fi"#
        )
    }
}

#[cfg(test)]
mod tests;
