//! Launch policy follows the session even when a tool works in another directory.
mod agents;
mod lexer;
mod log;
mod shell;
use super::{catalog::main_of, Registry, RegistryStore};
use crate::store::{opencode::BUNDLED_AT, paths};
use anyhow::{ensure, Context, Result};
pub use log::{Entry, Log};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub enum Client {
    Claude,
    Codex,
    Agy,
    OpenCode,
}

impl Client {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
            Self::OpenCode => "opencode",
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
    let mut update = false;
    patch.lines().filter_map(move |line| {
        // Codex and OpenCode take an indented header, except in an update, where it is a line of the file.
        let header = if update { line } else { line.trim_start() };
        [
            ("*** Add File: ", false),
            ("*** Update File: ", true),
            ("*** Delete File: ", false),
            ("*** Move to: ", true),
        ]
        .iter()
        .find_map(|(p, updates)| {
            let path = header.strip_prefix(p)?;
            update = *updates;
            Some(path.trim())
        })
    })
}

fn field<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| args[*k].as_str().filter(|s| !s.is_empty()))
}

/// Where a path given to a tool points. No shell reads it, so only a leading home is special.
fn located(dir: &Path, path: &str, home: &Path) -> PathBuf {
    shell::from_home(path, home).unwrap_or_else(|| dir.join(path))
}

/// How a call puts an agent in a folder.
#[derive(Clone, Copy, PartialEq)]
enum Placing {
    Start,
    Move,
}

struct Call<'a> {
    session: PathBuf,
    cwd: PathBuf,
    command: Option<&'a str>,
    paths: Vec<&'a str>,
    texts: Vec<&'a str>,
    edit: bool,
    placing: Option<(Placing, Option<PathBuf>)>,
}

impl<'a> Call<'a> {
    fn parse(
        client: Client,
        event: &'a Value,
        launch_dir: Option<&Path>,
        home: &Path,
    ) -> Result<Self> {
        let (tool, args) = match client {
            Client::Agy => (&event["toolCall"]["name"], &event["toolCall"]["args"]),
            _ => (&event["tool_name"], &event["tool_input"]),
        };
        let tool = tool
            .as_str()
            .filter(|s| !s.is_empty())
            .context("missing tool name")?;
        let cwd = field(event, &["cwd"])
            .map(Path::new)
            .filter(|path| path.is_absolute())
            .context("hook event requires an absolute cwd")?;
        ensure!(
            args.is_object() || (tool == "apply_patch" && args.is_string()),
            "invalid tool input"
        );
        let session = match client {
            Client::Claude => launch_dir.unwrap_or(cwd),
            Client::Codex => launch_dir.context("missing Codex hook directory")?,
            Client::Agy | Client::OpenCode => cwd,
        };
        ensure!(session.is_absolute(), "invalid session launch directory");
        let session = canonical(session);
        let workdir = field(args, &["Cwd", "workdir", "cwd"])
            .or_else(|| field(event, &["exec_cwd"]))
            .unwrap_or("");
        let cwd = canonical(&located(cwd, workdir, home));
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
                | "write"
                | "edit"
                | "patch"
        ) || matches!(tool, "generate_image" | "generate_video")
            && field(args, &["path"]).is_some();
        let placing = match tool {
            "opencode_session_create" => Some(Placing::Start),
            "opencode_session_move" => Some(Placing::Move),
            _ => None,
        }
        .map(|placing| {
            let dir = field(args, &["directory"]).map_or("", str::trim);
            // A relative folder starts at the moved session's, which is unknown when it is another one.
            let known = args["sessionID"].is_null() || Path::new(dir).is_absolute();
            let dir = shell::from_home(dir, home).or_else(|| known.then(|| cwd.join(dir)));
            (placing, dir)
        });
        if matches!(
            tool,
            "Bash" | "run_command" | "exec_command" | "shell" | "shell_command"
        ) {
            command =
                Some(field(args, &["command", "CommandLine", "cmd"]).context("missing command")?);
        } else if matches!(tool, "apply_patch" | "patch") {
            let patch = field(args, &["command", "patch", "input", "patchText"])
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
            for key in ["Query", "Script", "code", "glob", "include"] {
                texts.extend(args[key].as_str());
            }
            let filters = args["Includes"].as_array().into_iter().flatten();
            texts.extend(filters.filter_map(Value::as_str));
            // An automation runs its command later, outside every tool and so without the guard.
            if matches!(tool, "automation_create" | "automation_update") {
                command = args["action"]["command"].as_str();
                texts.extend(args["action"]["code"].as_str());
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
            placing,
        })
    }
}

impl RegistryStore {
    pub fn pre_tool(
        &self,
        client: Client,
        event: &Value,
        launch_dir: Option<&Path>,
        home: &Path,
    ) -> Result<Option<Refusal>> {
        let decision = self.decide(client, event, launch_dir, home)?;
        if let Some(block) = &decision {
            self.record(client, block.rule, &block.reason);
        }
        Ok(decision)
    }

    fn decide(
        &self,
        client: Client,
        event: &Value,
        launch_dir: Option<&Path>,
        home: &Path,
    ) -> Result<Option<Refusal>> {
        let call = Call::parse(client, event, launch_dir, home).map_err(|err| {
            anyhow::anyhow!("invalid hook event ({err}). Check the client hook input")
        })?;
        let reg = self
            .read_registry()
            .context("cannot read or validate registry.json. Repair the registry or restore a valid backup")?
            .context("missing registry.json. Restore the registry from backup")?;
        let mut files = Vec::new();
        for raw in &call.paths {
            files.push(canonical(&located(&call.cwd, raw, home)));
        }
        for (name, space) in &reg.spaces {
            let config = space.config().map_err(|_| {
                anyhow::anyhow!(
                    "cannot read committed space.toml for {name}. Restore a valid harness commit"
                )
            })?;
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
        if let Some((placing, dir)) = &call.placing {
            let block = launch(&reg, *placing, dir.as_deref(), &call.session);
            if block.is_some() {
                return Ok(block);
            }
        }
        if let Some(text) = call.command {
            let mut protected = None;
            for action in shell::actions(text, &call.cwd, home) {
                let block = match action {
                    shell::Action::Launch(_) if reg.space_at(&call.session).is_none() => None,
                    shell::Action::Launch(dir) => {
                        launch(&reg, Placing::Start, dir.as_deref(), &call.session)
                    }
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
        for (file, command) in self.protected_files() {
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

    fn protected_files(&self) -> [(PathBuf, &'static str); 4] {
        [
            (
                paths::registry_json(&self.dir),
                "ccm space, ccm workspace or ccm repo",
            ),
            (paths::todos_json(&self.dir), "ccm todo"),
            (self.dir.join("todos.v1.json"), "ccm todo migrate-v2"),
            (self.dir.join("todos.archive.json"), "ccm workspace archive"),
        ]
    }

    /// Where the main copies and `ccm` stores are, which no command may remove along with a folder above them.
    fn protected(&self, reg: &Registry) -> Vec<Protected> {
        let mut all = Vec::new();
        for (file, _) in self.protected_files() {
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
    let link =
        glob.is_none() && path.is_symlink() && !path.as_os_str().as_encoded_bytes().ends_with(b"/");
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

fn launch(reg: &Registry, placing: Placing, dir: Option<&Path>, session: &Path) -> Option<Refusal> {
    if reg.spaces.is_empty() {
        return None;
    }
    let act = match placing {
        Placing::Start => "Start the agent from",
        Placing::Move => "Move the session inside",
    };
    let home = reg
        .containing(session)
        .filter(|(_, w)| w.archived_at.is_none())
        .map(|(_, w)| format!("{act} {}.", w.path.display()))
        .unwrap_or_else(|| format!("{act} an active workspace root."));
    let reason=match dir.map(canonical){
        None=>format!("Write the directory out explicitly. {home} Use ccm workspace ls to find workspace roots."),
        Some(dir)=>match reg.containing(&dir){
            Some((id,w)) if w.archived_at.is_some()=>format!("Run ccm workspace unarchive {id}. {act} {}.",w.path.display()),
            // The guard's plugin loads in every folder of a workspace.
            Some(_) if placing==Placing::Move=>return None,
            Some((_,w)) if w.path==dir && w.path.is_dir()=>return None,
            Some((_,w))=>format!("Start the agent from the workspace root {}.",w.path.display()),
            None=>format!("{home} Use ccm workspace ls or ccm workspace create."),
        }
    };
    Some(deny("agent-cwd", reason))
}

/// The refusal when a client cannot run its guard script at all.
const UNAVAILABLE: &str = "ccm guard unavailable. From a terminal run ccm space sync.";

/// Where a workspace holds the plugin OpenCode loads, and the id the plugin gives itself.
pub const OPENCODE_PLUGIN: (&str, &str) = (".opencode/plugins/ccm-guard.js", "ccm.guard");

/// The plugin OpenCode loads in its server, which asks `script` before each tool.
pub(super) fn opencode_plugin(script: &Path) -> String {
    let script = Value::from(script.to_string_lossy());
    let unavailable = Value::from(UNAVAILABLE);
    let body = include_str!("opencode.js");
    format!("// Written by ccm space sync, which leaves an edited copy alone.\nconst SCRIPT = {script}\nconst UNAVAILABLE = {unavailable}\n{body}")
}

impl Client {
    pub fn response(self, denial: Option<&str>) -> String {
        match (self, denial) {
            (Self::Claude | Self::Codex, Some(msg)) => serde_json::json!({"hookSpecificOutput":{
                "hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":msg
            }}).to_string(),
            (Self::Agy | Self::OpenCode, Some(msg)) => serde_json::json!({"decision":"deny","reason":msg}).to_string(),
            (Self::Agy | Self::OpenCode, None) => serde_json::json!({"decision":"allow"}).to_string(),
            (_,None)=>String::new(),
        }
    }

    pub(super) fn command(self, run: &str) -> Value {
        let deny = self.response(Some(UNAVAILABLE));
        let command = format!("{run} 2>/dev/null || echo '{deny}'");
        serde_json::json!({"type":"command","command":command})
    }
    pub(super) fn script(self, failure_scope: &str) -> String {
        let name = self.name();
        let restart = match self {
            // The guard runs in OpenCode's service, which keeps the PATH it started with.
            Self::OpenCode => format!("run opencode service restart (with only the desktop app: {BUNDLED_AT} service restart)"),
            _ => "restart the session".to_owned(),
        };
        let fallback = self.response(Some(&format!(
            "ccm guard unavailable (missing, crashed or timed out). From a terminal, restore ccm on PATH, run ccm space doctor and ccm space sync, then {restart}."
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
