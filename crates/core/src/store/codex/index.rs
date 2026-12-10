//! Which rollouts a Codex root holds, and which of them are agents another thread spawned. A spawned agent's first
//! line says so (`"thread_source":"subagent"`) in its first kilobyte, ahead of the instructions, so telling them apart
//! reads only the head of each file, once per process.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use serde_json::Value;

use super::{rollout_id, sessions_dir};

/// How much of a rollout's first line is read to find whether it is an agent's.
const HEAD: u64 = 16 * 1024;

/// One rollout file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rollout {
    pub path: PathBuf,
    pub id: String,
    /// The thread that spawned it, for a spawned agent's.
    pub parent: Option<String>,
}

/// Every rollout under a root, oldest first.
#[derive(Debug, Clone, Default)]
pub struct Index {
    pub rollouts: Vec<Rollout>,
}

impl Index {
    /// The rollouts that are sessions: every one no thread spawned.
    pub fn sessions(&self) -> impl Iterator<Item = &Rollout> {
        self.rollouts.iter().filter(|r| r.parent.is_none())
    }

    pub fn get(&self, id: &str) -> Option<&Rollout> {
        self.rollouts.iter().find(|r| r.id == id)
    }

    /// The agents `id` spawned itself.
    pub fn children_of(&self, id: &str) -> Vec<&Rollout> {
        self.rollouts.iter().filter(|r| r.parent.as_deref() == Some(id)).collect()
    }

    /// Every agent below `id`, each after the thread that spawned it.
    pub fn descendants(&self, id: &str) -> Vec<&Rollout> {
        let mut out = self.children_of(id);
        let mut i = 0;
        // A spawn loop cannot occur on disk, but a hand-edited file must not hang the walk.
        while i < out.len() {
            let kids: Vec<&Rollout> = self.children_of(&out[i].id).into_iter().filter(|k| k.id != id && !out.iter().any(|o| o.id == k.id)).collect();
            out.extend(kids);
            i += 1;
        }
        out
    }

    /// The session at the top of an agent's spawn chain; the session itself for a session.
    pub fn session_of(&self, id: &str) -> Option<&Rollout> {
        let mut at = self.get(id)?;
        for _ in 0..self.rollouts.len() {
            match at.parent.as_deref().and_then(|p| self.get(p)) {
                Some(up) => at = up,
                None => break,
            }
        }
        at.parent.is_none().then_some(at)
    }
}

/// What was last found under each root, and the directory times it was found at.
struct Walked {
    probe: Vec<(PathBuf, Option<SystemTime>)>,
    files: Vec<PathBuf>,
}

fn walks() -> &'static Mutex<HashMap<PathBuf, Arc<Walked>>> {
    static WALKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Walked>>>> = OnceLock::new();
    WALKS.get_or_init(Default::default)
}

/// What a rollout's first line says of the thread that spawned it, and whether it has said it yet.
#[derive(Debug, Clone)]
struct Head {
    parent: Option<String>,
    /// Its `session_meta` was read: a first line never changes once written.
    settled: bool,
    /// The file's length when it was read, so an unsettled head is read again once the file grows.
    len: u64,
}

/// Each rollout's head, by path.
fn heads() -> &'static Mutex<HashMap<PathBuf, Head>> {
    static HEADS: OnceLock<Mutex<HashMap<PathBuf, Head>>> = OnceLock::new();
    HEADS.get_or_init(Default::default)
}

/// The rollouts under `root`, one per thread: reverting a thread writes it a new rollout, and the newest is the thread.
/// Codex files a new rollout under today's date, so the directories on the newest path changing makes a walk stale, as
/// does a walked rollout leaving an older date's folder (archived, deleted).
pub fn index(root: &Path) -> Index {
    let dir = sessions_dir(root);
    let probe = probe(&dir);
    let cached = walks().lock().ok().and_then(|w| w.get(&dir).filter(|w| w.probe == probe).cloned());
    let cached = cached.filter(|w| w.files.iter().all(|p| p.exists()));
    let walked = cached.unwrap_or_else(|| {
        let w = Arc::new(Walked { probe, files: rollout_files(&dir) });
        if let Ok(mut all) = walks().lock() {
            all.insert(dir.clone(), w.clone());
        }
        w
    });
    let mut heads = heads().lock().unwrap_or_else(|e| e.into_inner());
    let mut rollouts: Vec<Rollout> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for path in &walked.files {
        let Some(id) = rollout_id(path).map(|u| u.to_string()) else { continue };
        let parent = head(&mut heads, path);
        let rollout = Rollout { path: path.clone(), id: id.clone(), parent };
        match at.get(&id) {
            Some(&i) if newer(path, &rollouts[i].path) => rollouts[i] = rollout,
            Some(_) => {}
            None => {
                at.insert(id, rollouts.len());
                rollouts.push(rollout);
            }
        }
    }
    Index { rollouts }
}

/// Whether rollout `a` was written after `b`: by modification time, then by the time its name was given.
fn newer(a: &Path, b: &Path) -> bool {
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    (mtime(a), a) > (mtime(b), b)
}

/// The rollout's spawning thread, read again while its first line has not said and the file has grown since.
fn head(heads: &mut HashMap<PathBuf, Head>, path: &Path) -> Option<String> {
    if let Some(h) = heads.get(path).filter(|h| h.settled) {
        return h.parent.clone();
    }
    let len = std::fs::metadata(path).map_or(0, |m| m.len());
    if let Some(h) = heads.get(path).filter(|h| h.len == len) {
        return h.parent.clone();
    }
    let read = read_head(path, len);
    let parent = read.parent.clone();
    heads.insert(path.to_path_buf(), read);
    parent
}

/// `dir` and the newest entry at each of the three date levels below it, with their modification times.
fn probe(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut out = vec![(dir.to_path_buf(), mtime(dir))];
    let mut at = dir.to_path_buf();
    for _ in 0..3 {
        let Some(newest) = subdirs(&at).pop() else { break };
        out.push((newest.clone(), mtime(&newest)));
        at = newest;
    }
    out
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    out.sort();
    out
}

/// Every `rollout-*.jsonl` under `sessions/YYYY/MM/DD/`, in name order: oldest first.
fn rollout_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for year in subdirs(dir) {
        for month in subdirs(&year) {
            for day in subdirs(&month) {
                let files = std::fs::read_dir(&day).into_iter().flatten().flatten().map(|e| e.path());
                out.extend(files.filter(|p| rollout_id(p).is_some()));
            }
        }
    }
    out.sort();
    out
}

/// The thread that spawned the rollout's agent, read from its first line's head (`None` for a session's), and whether
/// the head says: a rollout Codex has only just made has no `session_meta` yet.
fn read_head(path: &Path, len: u64) -> Head {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|file| BufReader::new(file.take(HEAD)).read_until(b'\n', &mut bytes));
    // Bytes, not a string: the cut can land inside a character of the instructions that follow.
    let head = String::from_utf8_lossy(&bytes);
    let whole = bytes.ends_with(b"\n") || bytes.len() as u64 >= HEAD;
    let settled = read.is_ok() && head.contains(r#""type":"session_meta""#) && (whole || head.contains(r#""thread_source":""#));
    let parent = head.contains(r#""thread_source":"subagent""#).then(|| {
        let key = r#""parent_thread_id":""#;
        let at = head.find(key)? + key.len();
        head.get(at..at + 36).map(str::to_string)
    });
    Head { parent: parent.flatten(), settled, len }
}

/// Each thread's name in `session_index.jsonl`: the last one written for it.
pub fn titles(root: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(file) = std::fs::File::open(root.join("session_index.jsonl")) else { return out };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let field = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
        if let (Some(id), Some(name)) = (field("id"), field("thread_name")) {
            out.insert(id, name);
        }
    }
    out
}

/// Each agent the rollout at `spawner` started, by its thread id, with the `spawn_agent` call that started it: the
/// spawner's `SubAgentActivity` item of kind `started` carries the call's id.
pub fn spawn_calls(spawner: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(file) = std::fs::File::open(spawner) else { return out };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if !line.contains(r#""SubAgentActivity""#) || !line.contains(r#""kind":"started""#) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let item = v.pointer("/payload/item");
        let field = |k: &str| item.and_then(|i| i.get(k)).and_then(Value::as_str).map(str::to_string);
        if let (Some(child), Some(call)) = (field("agent_thread_id"), field("id")) {
            out.insert(child, call);
        }
    }
    out
}
