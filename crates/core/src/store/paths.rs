use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Derive a human label for a project directory name.
///
/// Use the last `-`-separated component of the encoded dir name — this is
/// almost always the original project's basename even though the rest of the
/// path is lossy (e.g. `-Users-alice-dev-my-cool-tool` → `tool`). When the caller has access to the real `cwd` from a session
/// event, prefer `label_from_cwd` instead.
pub fn fallback_label(name: &str) -> String {
    name.rsplit('-')
        .find(|s| !s.is_empty())
        .unwrap_or(name)
        .to_string()
}

/// Last path component of an actual cwd string. This is the ideal label.
pub fn label_from_cwd(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| cwd.to_string())
}

// Children start in the project directory. Anchor overrides at the caller even when the store doesn't exist yet.
fn root_override(value: Option<OsString>) -> io::Result<Option<PathBuf>> {
    value.filter(|v| !v.is_empty()).map(std::path::absolute).transpose()
}

/// Default Claude root: `$CLAUDE_CONFIG_DIR` when set and non-empty (as the `claude` CLI does), else `~/.claude`.
pub fn default_claude_root() -> io::Result<Option<PathBuf>> {
    claude_root_from(std::env::var_os("CLAUDE_CONFIG_DIR"), dirs::home_dir())
}

pub fn claude_root_from(config_dir: Option<OsString>, home: Option<PathBuf>) -> io::Result<Option<PathBuf>> {
    Ok(root_override(config_dir)?.or_else(|| home.map(|h| h.join(".claude"))))
}

pub const CONFIG_DIR_VAR: &str = "CLAUDE_CODE_MANAGER_CONFIG_DIR";

pub fn config_dir_from(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    let set = |key: &str| env(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = set(CONFIG_DIR_VAR) {
        return dir;
    }
    set("XDG_CONFIG_HOME")
        .unwrap_or_else(|| set("HOME").unwrap_or_else(|| ".".into()).join(".config"))
        .join("claude-code-manager")
}

pub fn default_config_dir() -> PathBuf {
    config_dir_from(|key| std::env::var(key).ok())
}

pub fn registry_json(config_dir: &Path) -> PathBuf {
    config_dir.join("registry.json")
}

pub fn spawn_parents_json(config_dir: &Path) -> PathBuf {
    config_dir.join("spawn-parents.json")
}

pub fn todos_json(config_dir: &Path) -> PathBuf {
    config_dir.join("todos.json")
}

pub fn todo_attachments_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("todo-attachments")
}

/// Names the directory ccm keeps its caches in, overriding the OS cache dir.
pub const CACHE_DIR_VAR: &str = "CLAUDE_CODE_MANAGER_CACHE_DIR";

/// `$CLAUDE_CODE_MANAGER_CACHE_DIR` when set and non-empty, else `<OS cache dir>/claude-code-manager`.
pub fn default_cache_dir() -> Option<PathBuf> {
    cache_dir_from(std::env::var_os(CACHE_DIR_VAR), dirs::cache_dir())
}

pub fn cache_dir_from(var: Option<std::ffi::OsString>, os_cache: Option<PathBuf>) -> Option<PathBuf> {
    match var {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => os_cache.map(|d| d.join("claude-code-manager")),
    }
}

/// `<root>/projects` — where session jsonl files live.
pub fn projects_dir(root: &Path) -> PathBuf {
    root.join("projects")
}

/// Encode a real cwd into Claude Code's project directory name (replace `/` with `-`).
/// Encode a cwd into Claude Code's project-dir name. CC replaces every
/// non-alphanumeric character with `-` (so `/`, `.`, `_`, space all collapse);
/// letters/digits and case are kept. Lossy (a real `-` is indistinguishable),
/// but matches CC's own encoding so the resulting dir is the one CC reads/writes.
pub fn encode_project_dir(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Full path to a session file for `cwd`/`id` under `<root>/projects/<encoded>/<id>.jsonl`.
pub fn session_file_path(root: &Path, cwd: &str, id: Uuid) -> PathBuf {
    projects_dir(root)
        .join(encode_project_dir(cwd))
        .join(format!("{}.jsonl", id))
}

/// Where each provider keeps its sessions; `None` for one that is not looked at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    pub claude: Option<PathBuf>,
    pub agy: Option<PathBuf>,
    pub codex: Option<PathBuf>,
}

impl Roots {
    /// Every provider at its default root.
    pub fn from_env() -> io::Result<Roots> {
        Ok(Roots { claude: default_claude_root()?, agy: default_agy_root()?, codex: default_codex_root()? })
    }

    pub fn is_empty(&self) -> bool {
        self.claude.is_none() && self.agy.is_none() && self.codex.is_none()
    }
}

/// Default Codex CLI root: `$CODEX_HOME` when set and non-empty (as the `codex` CLI does), else `~/.codex`.
pub fn default_codex_root() -> io::Result<Option<PathBuf>> {
    codex_root_from(std::env::var_os("CODEX_HOME"), dirs::home_dir())
}

pub fn codex_root_from(root: Option<OsString>, home: Option<PathBuf>) -> io::Result<Option<PathBuf>> {
    Ok(root_override(root)?.or_else(|| home.map(|h| h.join(".codex"))))
}

/// `CCM_AGY_ROOT` selects the store directly. Otherwise Agy writes under `CCM_AGY_HOME` or the user's home.
pub fn default_agy_root() -> io::Result<Option<PathBuf>> {
    Ok(AgyOverrides::from_env(|key| std::env::var_os(key))?.store(dirs::home_dir().as_deref()))
}

pub struct AgyOverrides {
    pub root: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl AgyOverrides {
    pub fn from_env(var: impl Fn(&str) -> Option<OsString>) -> io::Result<Self> {
        Ok(Self { root: root_override(var("CCM_AGY_ROOT"))?, home: root_override(var("CCM_AGY_HOME"))? })
    }

    /// A reader restricted to explicitly named providers passes no fallback home.
    pub fn store(&self, home: Option<&Path>) -> Option<PathBuf> {
        self.root.clone().or_else(|| self.home.as_deref().or(home).map(agy_store))
    }
}

pub fn agy_store(home: &Path) -> PathBuf {
    home.join(".gemini").join("antigravity-cli")
}

/// `<agy_root>/conversations` — one `<uuid>.db` per Agy session.
pub fn agy_conversations_dir(root: &Path) -> PathBuf {
    root.join("conversations")
}

/// The Agy root a session's `conversations/<uuid>.db` sits in; `None` for any other `.db`.
pub fn agy_root_from_db(db_path: &Path) -> Option<PathBuf> {
    let dir = db_path.parent()?;
    if dir.file_name() != Some(std::ffi::OsStr::new("conversations")) {
        return None;
    }
    dir.parent().map(Path::to_path_buf)
}

/// The session `.db` for one of its `brain/<uuid>/.system_generated/logs/transcript[_full].jsonl` exports.
pub fn agy_db_from_transcript(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    if name != "transcript_full.jsonl" && name != "transcript.jsonl" {
        return None;
    }
    let logs = path.parent()?;
    let generated = logs.parent()?;
    let session = generated.parent()?;
    let brain = session.parent()?;
    let named = |p: &Path, want: &str| p.file_name() == Some(std::ffi::OsStr::new(want));
    if !named(logs, "logs") || !named(generated, ".system_generated") || !named(brain, "brain") {
        return None;
    }
    let id = Uuid::parse_str(session.file_name()?.to_str()?).ok()?;
    Some(agy_conversations_dir(brain.parent()?).join(format!("{id}.db")))
}

/// Resolve a session path, id or unique id prefix to its file under any root, plus the shortest name for it: the
/// path as given, the prefix as given when it is shorter, or the shortest prefix of the id, from 8 characters, that no
/// other session's id starts with. A Codex agent's rollout is its session's child, not a session.
pub fn resolve_session(roots: &Roots, session: &str) -> anyhow::Result<(PathBuf, String)> {
    let direct = PathBuf::from(session);
    if direct.is_file() {
        return Ok((direct, session.to_string()));
    }
    let wanted = session.to_ascii_lowercase();
    if wanted.len() < 4 {
        return Err(anyhow::anyhow!("'{}' is too short to name a session: give 4 or more characters of its id", session));
    }
    let (files, searched) = all_session_files(roots);
    let mut hits: Vec<&(PathBuf, String)> = files.iter().filter(|(_, id)| id.starts_with(&wanted)).collect();
    hits.sort_by_key(|(_, id)| *id != wanted);
    let exact = hits.first().is_some_and(|(_, id)| *id == wanted);
    match hits.len() {
        0 => Err(anyhow::anyhow!(
            "session '{}' not found: not an existing path, and no session id under {} starts with it",
            session,
            searched.join(" or ")
        )),
        n if n > 1 && !exact => Err(anyhow::anyhow!("'{}' matches {} sessions: use more characters of the id", session, n)),
        _ => {
            let (path, id) = hits[0];
            let short = short_id(id, files.iter().filter(|(p, _)| p != path).map(|(_, other)| other.as_str()));
            let name = if wanted.len() < short.len() { wanted } else { short };
            Ok((path.clone(), name))
        }
    }
}

/// The shortest prefix of `id`, from 8 characters, that none of `others` starts with.
pub fn short_id<'a>(id: &str, others: impl IntoIterator<Item = &'a str>) -> String {
    let shared = others.into_iter().filter(|o| *o != id).map(|o| id.bytes().zip(o.bytes()).take_while(|(x, y)| x == y).count()).max();
    let len = (shared.unwrap_or(0) + 1).max(8).min(id.len());
    id[..len].to_string()
}

/// A session's id from its file: the stem of a Claude Code `.jsonl` or an Antigravity `.db`, the uuid ending a Codex
/// rollout's name.
pub fn session_id(path: &Path) -> Option<String> {
    if let Some(id) = super::codex::rollout_id(path) {
        return Some(id.to_string());
    }
    path.file_stem()?.to_str().map(str::to_ascii_lowercase)
}

/// The top-level session files under any root whose id starts with `prefix` (case ignored).
pub fn session_matches(roots: &Roots, prefix: &str) -> Vec<PathBuf> {
    let wanted = prefix.to_ascii_lowercase();
    all_session_files(roots).0.into_iter().filter(|(_, id)| id.starts_with(&wanted)).map(|(p, _)| p).collect()
}

/// Every top-level session file under any root with its id, and the directories looked in.
fn all_session_files(roots: &Roots) -> (Vec<(PathBuf, String)>, Vec<String>) {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut searched: Vec<String> = Vec::new();
    if let Some(root) = &roots.claude {
        let projects = projects_dir(root);
        searched.push(projects.display().to_string());
        for dir in std::fs::read_dir(&projects).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
            files.extend(session_files(&dir, "jsonl"));
        }
    }
    if let Some(root) = &roots.agy {
        let conversations = agy_conversations_dir(root);
        searched.push(conversations.display().to_string());
        files.extend(session_files(&conversations, "db"));
    }
    if let Some(root) = &roots.codex {
        searched.push(super::codex::sessions_dir(root).display().to_string());
        files.extend(super::codex::index(root).sessions().map(|r| r.path.clone()));
    }
    let with_ids = files.into_iter().filter_map(|p| Some((session_id(&p)?, p))).map(|(id, p)| (p, id)).collect();
    (with_ids, searched)
}

/// The files in `dir` named `<stem>.<ext>`; none when the directory can't be read.
fn session_files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == ext))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_env_roots_use_the_callers_directory_even_before_creation() -> io::Result<()> {
        let cwd = std::env::current_dir()?;
        assert_eq!(claude_root_from(Some("claude".into()), None)?, Some(cwd.join("claude")));
        assert_eq!(codex_root_from(Some("codex".into()), None)?, Some(cwd.join("codex")));
        let agy = AgyOverrides::from_env(|key| match key {
            "CCM_AGY_ROOT" => Some("store".into()),
            "CCM_AGY_HOME" => Some("sandbox".into()),
            _ => None,
        })?;
        assert_eq!(agy.home, Some(cwd.join("sandbox")));
        assert_eq!(agy.store(None), Some(cwd.join("store")));
        Ok(())
    }

    #[test]
    fn claude_root_prefers_config_dir_and_ignores_an_empty_one() -> io::Result<()> {
        assert_eq!(claude_root_from(Some("/sb".into()), Some("/h".into()))?, Some("/sb".into()));
        assert_eq!(claude_root_from(None, Some("/h".into()))?, Some("/h/.claude".into()));
        assert_eq!(claude_root_from(Some("".into()), Some("/h".into()))?, Some("/h/.claude".into()));
        Ok(())
    }

    #[test]
    fn fallback_label_uses_last_component() {
        // For a project whose actual basename has a hyphen (e.g. my-cool-tool),
        // the lossy fallback can only recover the trailing word — which is
        // why callers should prefer label_from_cwd whenever possible.
        assert_eq!(fallback_label("-Users-alice-dev-my-cool-tool"), "tool");
        assert_eq!(fallback_label("-Users-alice"), "alice");
    }

    #[test]
    fn label_from_real_cwd() {
        assert_eq!(
            label_from_cwd("/Users/alice/dev/my-cool-tool"),
            "my-cool-tool"
        );
        assert_eq!(label_from_cwd("/tmp/x"), "x");
    }

    #[test]
    fn encode_project_dir_matches_cc() {
        // CC maps every non-alphanumeric char to '-' (verified empirically).
        assert_eq!(encode_project_dir("/Users/x/my.app"), "-Users-x-my-app");
        assert_eq!(encode_project_dir("/tmp/a_b c"), "-tmp-a-b-c");
        assert_eq!(encode_project_dir("/Users/x/v1.2-rc"), "-Users-x-v1-2-rc");
        assert_eq!(
            encode_project_dir("/Users/alice/dev/my-cool-tool"),
            "-Users-alice-dev-my-cool-tool"
        );
    }

    #[test]
    fn encode_then_session_path() {
        let dir = encode_project_dir("/Users/alice/dev/my-cool-tool");
        assert_eq!(dir, "-Users-alice-dev-my-cool-tool");

        let root = std::path::Path::new("/tmp/.claude");
        let id = uuid::Uuid::parse_str("00000000-0000-0000-0000-0000000000aa").unwrap();
        let p = session_file_path(root, "/Users/x/proj", id);
        assert_eq!(
            p,
            std::path::PathBuf::from("/tmp/.claude/projects/-Users-x-proj/00000000-0000-0000-0000-0000000000aa.jsonl")
        );
    }

    #[test]
    fn a_session_resolves_by_id_or_unique_prefix_and_gets_a_short_name() {
        let root = std::env::temp_dir().join(format!("cm-resolve-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        let dir = root.join("projects").join("-work-app");
        std::fs::create_dir_all(&dir).unwrap();
        let ids = [
            "aaaaaaaa-1111-0000-0000-000000000000",
            "aaaaaaaa-2222-0000-0000-000000000000",
            "bbbbbbbb-0000-0000-0000-000000000000",
        ];
        for id in ids {
            std::fs::write(dir.join(format!("{id}.jsonl")), "").unwrap();
        }
        let roots = Roots { claude: Some(root.clone()), ..Roots::default() };
        let (path, name) = resolve_session(&roots, "bbbb").unwrap();
        assert_eq!(path, dir.join(format!("{}.jsonl", ids[2])));
        assert_eq!(name, "bbbb");
        assert_eq!(resolve_session(&roots, ids[2]).unwrap().1, "bbbbbbbb");
        // Two sessions share the first 8 characters, so the short name runs to where they differ.
        assert_eq!(resolve_session(&roots, ids[0]).unwrap().1, "aaaaaaaa-1");
        assert!(resolve_session(&roots, "aaaaaaaa").unwrap_err().to_string().contains("matches 2 sessions"));
        assert!(resolve_session(&roots, "cccc").unwrap_err().to_string().contains("not found"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_session_resolves_across_both_roots() {
        let root = std::env::temp_dir().join(format!("cm-resolve-both-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        let claude = root.join("claude");
        let agy = root.join("agy");
        std::fs::create_dir_all(claude.join("projects").join("-work-app")).unwrap();
        std::fs::create_dir_all(agy.join("conversations")).unwrap();
        let claude_id = "cccccccc-1111-0000-0000-000000000000";
        let agy_id = "dddddddd-1111-0000-0000-000000000000";
        let twin = "cccccccc-2222-0000-0000-000000000000";
        std::fs::write(claude.join("projects").join("-work-app").join(format!("{claude_id}.jsonl")), "").unwrap();
        for id in [agy_id, twin] {
            std::fs::write(agy.join("conversations").join(format!("{id}.db")), "").unwrap();
        }
        // Sidecars beside a session's db are not sessions.
        std::fs::write(agy.join("conversations").join(format!("{agy_id}.db-wal")), "").unwrap();

        let roots = Roots { claude: Some(claude.clone()), agy: Some(agy.clone()), codex: None };
        let (path, name) = resolve_session(&roots, "dddd").unwrap();
        assert_eq!(path, agy.join("conversations").join(format!("{agy_id}.db")));
        assert_eq!(name, "dddd");
        // A Claude and an Agy session share 8 characters: each name runs to where they differ.
        assert_eq!(resolve_session(&roots, claude_id).unwrap().1, "cccccccc-1");
        assert!(resolve_session(&roots, "cccccccc").unwrap_err().to_string().contains("matches 2 sessions"));

        // A root left out is not searched, and one that does not exist is not an error.
        let claude_only = Roots { claude: Some(claude), ..Roots::default() };
        assert!(resolve_session(&claude_only, "dddd").unwrap_err().to_string().contains("not found"));
        assert_eq!(resolve_session(&claude_only, claude_id).unwrap().1, "cccccccc");
        let missing = Roots { claude: Some(root.join("nope")), agy: Some(agy), codex: None };
        assert_eq!(resolve_session(&missing, agy_id).unwrap().1, "dddddddd");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn codex_root_prefers_codex_home_and_ignores_an_empty_one() -> io::Result<()> {
        assert_eq!(codex_root_from(Some("/sb".into()), Some("/h".into()))?, Some("/sb".into()));
        assert_eq!(codex_root_from(None, Some("/h".into()))?, Some("/h/.codex".into()));
        assert_eq!(codex_root_from(Some("".into()), Some("/h".into()))?, Some("/h/.codex".into()));
        Ok(())
    }

    #[test]
    fn only_explicit_agy_overrides_resolve_without_a_home() -> io::Result<()> {
        let store = |root: &str, home: &str| {
            AgyOverrides::from_env(|key| match key {
                "CCM_AGY_ROOT" => Some(root.into()),
                "CCM_AGY_HOME" => Some(home.into()),
                _ => None,
            }).map(|agy| agy.store(None))
        };
        assert_eq!(store("", "")?, None);
        assert_eq!(store("", "/sb/home")?, Some("/sb/home/.gemini/antigravity-cli".into()));
        assert_eq!(store("/sb/root", "/sb/home")?, Some("/sb/root".into()));
        Ok(())
    }

    #[test]
    fn only_a_db_under_conversations_names_an_agy_root() {
        let db = Path::new("/r/conversations/11111111-2222-3333-4444-555555555555.db");
        assert_eq!(agy_root_from_db(db), Some(PathBuf::from("/r")));
        assert_eq!(agy_root_from_db(Path::new("/tmp/copied.db")), None);
        assert_eq!(agy_root_from_db(Path::new("copied.db")), None);
    }

    #[test]
    fn a_transcript_export_maps_to_its_session_db() {
        let id = "11111111-2222-3333-4444-555555555555";
        let db = PathBuf::from(format!("/r/conversations/{id}.db"));
        for name in ["transcript_full.jsonl", "transcript.jsonl"] {
            let export = PathBuf::from(format!("/r/brain/{id}/.system_generated/logs/{name}"));
            assert_eq!(agy_db_from_transcript(&export), Some(db.clone()), "{name}");
        }
        for other in [
            format!("/r/brain/{id}/.system_generated/logs/other.jsonl"),
            "/r/brain/not-a-uuid/.system_generated/logs/transcript_full.jsonl".to_string(),
            format!("/r/projects/-work/{id}.jsonl"),
            format!("/r/elsewhere/{id}/.system_generated/logs/transcript_full.jsonl"),
        ] {
            assert_eq!(agy_db_from_transcript(Path::new(&other)), None, "{other}");
        }
    }
}
