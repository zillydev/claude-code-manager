//! Which files hold each provider's sessions, and the signature of what each session is read from: a session is
//! re-read when its signature is not the one stored.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;

use claude_code_manager_core::session::reader::family::Family;
use claude_code_manager_core::store::agy;
use claude_code_manager_core::store::codex;
use claude_code_manager_core::store::opencode;
use claude_code_manager_core::store::paths::{self, Roots};
use claude_code_manager_core::store::Provider;

/// FNV-1a: the same in every build, unlike std's hasher.
#[derive(Clone, Copy)]
pub(super) struct Fnv(pub(super) u64);

impl Fnv {
    pub(super) fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    pub(super) fn eat(mut self, bytes: &[u8]) -> Fnv {
        for b in bytes.iter().chain(&[0xff]) {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self
    }
}

pub(super) fn canonical(root: &Path) -> String {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf()).to_string_lossy().into_owned()
}

pub(super) fn ns(t: std::io::Result<SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64)
}

/// What a session is read from, as `stat` describes it.
#[derive(Debug, Clone)]
pub(super) struct File {
    pub(super) provider: Provider,
    /// The transcript, the Antigravity session's database, the Codex session's rollout, or `<database>/<session id>` for
    /// an OpenCode session.
    pub(super) path: PathBuf,
    /// A Claude Code session's project directory; empty for any other.
    pub(super) dir: String,
    pub(super) id: String,
    pub(super) sig: i64,
    pub(super) birth_ns: i64,
    /// Why `path` can't be read, where listing its sessions already failed.
    pub(super) unread: Option<String>,
}

/// A file's size and modification time, or that it is absent.
fn stat_sig(h: Fnv, path: &Path) -> Fnv {
    match std::fs::metadata(path) {
        Ok(meta) => h.eat(&meta.len().to_le_bytes()).eat(&ns(meta.modified()).to_le_bytes()),
        Err(_) => h.eat(b"absent"),
    }
}

/// `h` with every file the children of the session at `path` are read from folded in.
fn children_sig(provider: Provider, path: &Path, h: Fnv) -> Fnv {
    Family::sources(path, provider).iter().fold(h, |h, p| stat_sig(h, p))
}

fn claude_files(root: &Path, out: &mut Vec<File>) {
    let Ok(projects) = std::fs::read_dir(paths::projects_dir(root)) else { return };
    for dir in projects.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Some(dir_name) = dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let stem = path.file_stem().and_then(|s| s.to_str()).filter(|s| uuid::Uuid::parse_str(s).is_ok());
            let (Some(id), true) = (stem, path.extension().is_some_and(|x| x == "jsonl")) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            out.push(File {
                provider: Provider::Claude,
                id: id.to_string(),
                dir: dir_name.clone(),
                sig: children_sig(Provider::Claude, &path, stat_sig(Fnv::new(), &path)).0 as i64,
                birth_ns: ns(meta.created().or_else(|_| meta.modified())),
                path,
                unread: None,
            });
        }
    }
}

/// `agy` writes through the WAL, so its database alone stays old while a session runs; a title can change
/// in `conversation_summaries.db` alone, and a fork's with its ancestor's.
fn agy_files(root: &Path, out: &mut Vec<File>) -> Result<()> {
    let (sessions, _) = agy::cli_sessions(root)?;
    let titles = agy::summaries(root).unwrap_or_default();
    for f in sessions {
        let mut h = Fnv::new();
        for path in [f.db.clone(), f.wal(), f.transcript(), f.annotation()] {
            h = stat_sig(h, &path);
        }
        h = children_sig(Provider::Agy, &f.db, h);
        h = h.eat(agy::conversation_name_on_disk(root, &titles.rows, f.id).unwrap_or_default().as_bytes());
        let meta = std::fs::metadata(&f.db).ok();
        out.push(File {
            provider: Provider::Agy,
            id: f.id.to_string(),
            dir: String::new(),
            sig: h.0 as i64,
            birth_ns: meta.map_or(0, |m| ns(m.created().or_else(|_| m.modified()))),
            path: f.db,
            unread: None,
        });
    }
    Ok(())
}

/// A Codex session's rollout, its agents' rollouts and its name: a rename writes only `session_index.jsonl`.
fn codex_files(root: &Path, out: &mut Vec<File>) {
    let index = codex::index(root);
    let titles = codex::titles(root);
    for r in index.sessions() {
        let family = index.descendants(&r.id);
        let h = family.iter().fold(stat_sig(Fnv::new(), &r.path), |h, agent| stat_sig(h, &agent.path));
        let h = h.eat(titles.get(&r.id).map_or("", String::as_str).as_bytes());
        let meta = std::fs::metadata(&r.path).ok();
        out.push(File {
            provider: Provider::Codex,
            id: r.id.clone(),
            dir: String::new(),
            sig: h.0 as i64,
            birth_ns: meta.map_or(0, |m| ns(m.created().or_else(|_| m.modified()))),
            path: r.path.clone(),
            unread: None,
        });
    }
}

/// OpenCode's sessions share one database, which any of them changes, so each is signed by the numbers of its own stored
/// changes and its subagents'. A database that can't be read is one entry saying why, and the other CLIs' sessions stay.
fn opencode_files(home: &opencode::Home, out: &mut Vec<File>) {
    let file = |path: PathBuf, id: String| File { provider: Provider::OpenCode, path, dir: String::new(), id, sig: 0, birth_ns: 0, unread: None };
    match opencode::listing(&home.db) {
        Ok(listed) => out.extend(listed.into_iter().map(|s| {
            let h = s.stamps.iter().fold(Fnv::new(), |h, (id, seq)| h.eat(id.as_bytes()).eat(&seq.unwrap_or(-1).to_le_bytes()));
            File { sig: h.0 as i64, birth_ns: s.created.saturating_mul(1_000_000), ..file(s.session.path(), s.session.id) }
        })),
        Err(e) => {
            let why = format!("{e:#}");
            let id = home.db.file_name().unwrap_or_default().to_string_lossy().into_owned();
            out.push(File { sig: Fnv::new().eat(why.as_bytes()).0 as i64, unread: Some(why), ..file(home.db.clone(), id) });
        }
    }
}

pub(super) fn stat_all(roots: &Roots) -> Result<Vec<File>> {
    let mut out = Vec::new();
    if let Some(root) = &roots.claude {
        claude_files(root, &mut out);
    }
    if let Some(root) = &roots.agy {
        agy_files(root, &mut out)?;
    }
    if let Some(root) = &roots.codex {
        codex_files(root, &mut out);
    }
    if let Some(home) = &roots.opencode {
        opencode_files(home, &mut out);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}
