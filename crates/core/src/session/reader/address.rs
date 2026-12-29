//! What a `<s>` argument names: a top-level session, or a child of one, by scoped address (`<parent>/<child>`), by
//! file path, or by an id or prefix unique across sessions, Claude Code's subagent and workflow files and Codex's and
//! OpenCode's agents. A child opens under its scoped address however it was named.

use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::family::{Child, Family};
use super::{board, workflow, Doc, DocKind};
use crate::store::agy::swarm::{self, Swarm};
use crate::store::agy::SessionFiles;
use crate::store::codex;
use crate::store::opencode::{self, Locator};
use crate::store::paths::{self, id_starts_with, names_a_session, Roots};
use crate::store::{self, Provider};

/// An opened document and what continuation hints call it.
#[derive(Debug)]
pub struct Opened {
    pub doc: Doc,
    /// A child's scoped address (`da50b299/wf_c9ba42b7`); a session's short id, or its path as given.
    pub name: String,
    /// The family a child belongs to; `None` for a session.
    pub family: Option<Family>,
}

pub fn open(roots: &Roots, s: &str) -> Result<Opened> {
    let s = s.trim();
    let path = Path::new(s);
    if store::exists(path) {
        return open_path(path, s);
    }
    // Its database is a file, which would otherwise read as the session this id is a child of.
    if let Some(missing) = Locator::parse(path).filter(|l| l.db.is_file()) {
        bail!("no session {} in {}", missing.id, missing.db.display());
    }
    if let Some((parent, rest)) = split_scoped(s) {
        return scoped(roots, parent, rest);
    }
    by_id(roots, s)
}

/// `<parent>/<child>[/<child>…]`, where `<parent>` is an id, a prefix of one, or a session's path.
fn split_scoped(s: &str) -> Option<(&str, &str)> {
    let cuts: Vec<usize> = s.match_indices('/').map(|(i, _)| i).collect();
    if let Some(&i) = cuts.iter().rev().find(|&&i| store::exists(Path::new(&s[..i]))) {
        return Some((&s[..i], &s[i + 1..]));
    }
    let first = *cuts.first()?;
    (first > 0 && !s.starts_with(['.', '~'])).then(|| (&s[..first], &s[first + 1..]))
}

fn scoped(roots: &Roots, parent: &str, rest: &str) -> Result<Opened> {
    let path = match paths::resolve_session(roots, parent) {
        Ok((path, _)) => path,
        Err(e) => orphan(roots, parent).ok_or(e)?,
    };
    let family = family_of(&path);
    // Each later selector is looked up among the children the one before it started.
    let mut child: Option<&Child> = None;
    for sel in rest.split('/').filter(|sel| !sel.is_empty()) {
        child = Some(family.select_in(child, sel)?);
    }
    let child = child.with_context(|| format!("'{parent}/{rest}' names no child after the '/'"))?.clone();
    // A fork's copy of a swarm worker opens as its owner's, as it does by id.
    if child.inherited && child.kind == DocKind::SwarmWorker {
        if let Some(owned) = agy_child(&child.path)? {
            return Ok(owned);
        }
    }
    child_doc(family, child)
}

/// A session file's family.
fn family_of(path: &Path) -> Family {
    let path = paths::agy_db_from_transcript(path).unwrap_or_else(|| path.to_path_buf());
    let id = paths::session_id(&path).unwrap_or_default();
    Family::at(&path, Provider::from_path(&path), &id)
}

fn child_doc(family: Family, child: Child) -> Result<Opened> {
    let doc = family.open_child(&child, None)?;
    Ok(Opened { doc, name: family.addr(&child), family: Some(family) })
}

/// The child of `family` whose file is `path`.
fn child_at(family: Option<Family>, path: &Path) -> Option<(Family, Child)> {
    let family = family?;
    let child = family.children.iter().find(|c| c.path == path)?.clone();
    Some((family, child))
}

fn session(doc: Doc, name: &str) -> Opened {
    Opened { doc, name: name.to_string(), family: None }
}

fn open_path(path: &Path, given: &str) -> Result<Opened> {
    let path = &absolute(path)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if store::agent_id(path).is_some() {
        if let Some((family, child)) = child_at(claude_family(path, "subagents"), path) {
            return child_doc(family, child);
        }
    } else if name.starts_with("wf_") && name.ends_with(".json") {
        if let Some((family, child)) = child_at(claude_family(path, "workflows"), path) {
            return child_doc(family, child);
        }
        return Ok(session(workflow::open(path)?, given));
    } else if name == "board.jsonl" {
        let family = Swarm::files_of(path).map(|f| Family::at(&f.db, Provider::Agy, &f.id.to_string()));
        if let Some((family, child)) = child_at(family, path) {
            return child_doc(family, child);
        }
        return Ok(session(board::open(path)?, given));
    }
    match spawned(path)? {
        Some(child) => Ok(child),
        None => Ok(session(read(path)?, given)),
    }
}

/// `path` from the root with `.` and `..` dropped: a child's session is found from its file's ancestors. Symlinks
/// stay, so a session's path reads as given.
fn absolute(path: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path).with_context(|| format!("could not resolve {}", path.display()))?.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    Ok(out)
}

/// The family of the Claude Code session whose `<sid>/` dir holds `path` under its first ancestor named `under`.
fn claude_family(path: &Path, under: &str) -> Option<Family> {
    let sid_dir = path.ancestors().skip(1).find(|d| d.file_name().is_some_and(|n| n == under))?.parent()?;
    let sid = sid_dir.file_name()?.to_str()?;
    Some(Family::at(&sid_dir.with_file_name(format!("{sid}.jsonl")), Provider::Claude, sid))
}

/// The session at `path` as the child of the one its CLI spawned it from; `None` for one the user started.
fn spawned(path: &Path) -> Result<Option<Opened>> {
    let (top, id) = match Provider::from_path(path) {
        Provider::Claude => return Ok(None),
        Provider::Agy => return agy_child(&paths::agy_db_from_transcript(path).unwrap_or_else(|| path.to_path_buf())),
        Provider::Codex => {
            let (Some(root), Some(id)) = (codex::root_of(path), codex::rollout_id(path)) else { return Ok(None) };
            let (index, id) = (codex::index(&root), id.to_string());
            let Some(top) = index.get(&id).filter(|r| r.parent.is_some()).and_then(|_| index.session_of(&id)) else { return Ok(None) };
            (top.path.clone(), id)
        }
        Provider::OpenCode => {
            let Some(session) = Locator::parse(path) else { return Ok(None) };
            let top = opencode::top_of(&session);
            if top == session {
                return Ok(None);
            }
            (top.path(), session.id)
        }
    };
    let family = family_of(&top);
    let Some(child) = family.children.iter().find(|c| c.id == id).cloned() else { return Ok(None) };
    child_doc(family, child).map(Some)
}

/// `db` as the child of the Antigravity session that spawned it; `None` when no session did.
fn agy_child(db: &Path) -> Result<Option<Opened>> {
    let Some(files) = SessionFiles::from_db(db) else { return Ok(None) };
    let Some(parent) = swarm::parent_of(&files.root, files.id) else { return Ok(None) };
    let family = Family::at(&files.sibling(parent).db, Provider::Agy, &parent.to_string());
    let id = files.id.to_string();
    let Some(child) = family.children.iter().find(|c| c.id.eq_ignore_ascii_case(&id) && !c.inherited).cloned() else { return Ok(None) };
    child_doc(family, child).map(Some)
}

/// The Codex or OpenCode agent whose id starts with `prefix`, as its session's child; `None` when no agent's does.
fn agent_by_id(roots: &Roots, prefix: &str) -> Result<Option<Opened>> {
    let mut agents: Vec<(String, PathBuf)> = Vec::new();
    if let Some(root) = &roots.codex {
        agents.extend(codex::index(root).rollouts.into_iter().filter(|r| r.parent.is_some()).map(|r| (r.id, r.path)));
    }
    if let Some(home) = &roots.opencode {
        agents.extend(opencode::subagents(&home.db).into_iter().map(|s| (s.id.clone(), s.path())));
    }
    agents.retain(|(id, _)| id_starts_with(id, prefix));
    match agents.as_slice() {
        [] => Ok(None),
        [(_, path)] => spawned(path),
        many => {
            let ids: Vec<&str> = many.iter().map(|(id, _)| id.as_str()).collect();
            bail!("'{prefix}' matches {} agents: {}", many.len(), ids.join(", "))
        }
    }
}

/// A Claude Code agent or workflow run file whose id starts with the selector.
struct Found {
    path: PathBuf,
    id: String,
}

impl Found {
    fn family(&self) -> Option<Family> {
        // A run with no record is its agents' dir, under `subagents/workflows/`.
        let record = self.id.starts_with("wf_") && !self.path.is_dir();
        claude_family(&self.path, if record { "workflows" } else { "subagents" })
    }

    /// Its scoped address and kind, else its path.
    fn describe(&self) -> String {
        match child_at(self.family(), &self.path) {
            Some((f, c)) => format!("{} ({})", f.addr(&c), c.kind.as_str()),
            None => self.path.display().to_string(),
        }
    }
}

/// A top-level session's id or prefix resolves as a session alone; Claude Code's agent and workflow files are
/// searched only when no session's id starts with `s`.
fn by_id(roots: &Roots, s: &str) -> Result<Opened> {
    let child_like = names_a_session(s) && (id_starts_with(s, "wf_") || id_starts_with(s, "a"));
    if !child_like || !paths::session_matches(roots, s).is_empty() {
        return top_level(roots, s);
    }
    let mut found = claude_children(roots, s);
    if found.iter().any(|f| f.id.eq_ignore_ascii_case(s)) {
        found.retain(|f| f.id.eq_ignore_ascii_case(s));
    }
    match found.as_slice() {
        [] => top_level(roots, s),
        [one] => {
            let (family, child) = child_at(one.family(), &one.path).context("its session dir is gone")?;
            child_doc(family, child)
        }
        many => {
            let addrs: Vec<String> = many.iter().map(Found::describe).collect();
            bail!("'{s}' matches {} children: {}", many.len(), addrs.join(", "))
        }
    }
}

/// A top-level session by id or prefix, opened as a child when it is an Antigravity subagent or swarm worker.
fn top_level(roots: &Roots, s: &str) -> Result<Opened> {
    let (path, name) = match paths::resolve_session(roots, s) {
        Ok(found) => found,
        Err(e) => {
            // A prefix several sessions share is ambiguous, not missing: it names no child either.
            if !names_a_session(s) || !paths::session_matches(roots, s).is_empty() {
                return Err(e);
            }
            if let Some(agent) = agent_by_id(roots, s)? {
                return Ok(agent);
            }
            let Some(path) = orphan(roots, s) else { return Err(e) };
            let family = family_of(&path);
            let counts = super::about::count_line(&family.counts());
            bail!("{}: transcript missing; its dir holds {counts} → ccm session tree {}", family.parent, family.short())
        }
    };
    match agy_child(&path)? {
        Some(child) => Ok(child),
        None => Ok(session(read(&path)?, &name)),
    }
}

/// `s` opened for `tree`: as [`open`] does, or, for a Claude Code session whose dir outlived its transcript, a
/// document with no turns whose family is that dir's.
pub fn open_tree(roots: &Roots, s: &str) -> Result<Opened> {
    let err = match open(roots, s) {
        Ok(opened) => return Ok(opened),
        Err(e) => e,
    };
    let path = orphan(roots, s.trim()).ok_or(err)?;
    let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
    let name: String = id.chars().take(8).collect();
    let doc = Doc {
        session_id: id,
        provider: Provider::Claude,
        title: "(transcript missing)".to_string(),
        path,
        cwd: None,
        git_branch: None,
        models: Vec::new(),
        efforts: Vec::new(),
        file_bytes: 0,
        segments: 1,
        abandoned: 0,
        turns: Vec::new(),
        origin: Default::default(),
        forked_from: None,
    };
    Ok(session(doc, &name))
}

/// The transcript path of the one Claude Code session whose id starts with `prefix` and whose `<sid>/` dir holds
/// children but no `<sid>.jsonl` beside it.
fn orphan(roots: &Roots, prefix: &str) -> Option<PathBuf> {
    if !names_a_session(prefix) || prefix.contains('/') {
        return None;
    }
    let root = roots.claude.as_ref()?;
    let found: Vec<PathBuf> = dirs(&paths::projects_dir(root))
        .iter()
        .flat_map(|p| dirs(p))
        .filter(|d| d.file_name().and_then(|n| n.to_str()).is_some_and(|n| id_starts_with(n, prefix)))
        .filter(|d| !d.with_extension("jsonl").is_file() && (d.join("subagents").is_dir() || d.join("workflows").is_dir()))
        .collect();
    match found.as_slice() {
        [one] => Some(one.with_extension("jsonl")),
        _ => None,
    }
}

fn read(path: &Path) -> Result<Doc> {
    Doc::open(path).with_context(|| format!("could not read {}", path.display()))
}

/// Every Claude Code workflow run (`wf_…`, its record, else its agents' dir) or agent (`a…`) whose id starts with
/// `prefix`, across the root's sessions.
fn claude_children(roots: &Roots, prefix: &str) -> Vec<Found> {
    let Some(root) = &roots.claude else { return Vec::new() };
    let run = id_starts_with(prefix, "wf_");
    let mut out: Vec<Found> = Vec::new();
    for sid_dir in dirs(&paths::projects_dir(root)).iter().flat_map(|p| dirs(p)) {
        if run {
            let records = files_named(&sid_dir.join("workflows"), "", ".json", prefix);
            let dirs = dirs(&sid_dir.join("subagents").join("workflows")).into_iter().filter_map(|d| {
                let id = d.file_name()?.to_str()?.to_string();
                let unrecorded = id_starts_with(&id, prefix) && !records.iter().any(|r| r.id == id);
                unrecorded.then_some(Found { path: d, id })
            });
            let dirs: Vec<Found> = dirs.collect();
            out.extend(records);
            out.extend(dirs);
        } else {
            let subagents = sid_dir.join("subagents");
            out.extend(files_named(&subagents, "agent-", ".jsonl", prefix));
            for wf in dirs(&subagents.join("workflows")) {
                out.extend(files_named(&wf, "agent-", ".jsonl", prefix));
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
}

/// The files `<head><id><tail>` in `dir` whose id starts with `prefix`.
fn files_named(dir: &Path, head: &str, tail: &str, prefix: &str) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let id = name.to_str()?.strip_prefix(head)?.strip_suffix(tail)?;
            id_starts_with(id, prefix).then(|| Found { path: e.path(), id: id.to_string() })
        })
        .collect()
}

#[cfg(test)]
mod tests;
