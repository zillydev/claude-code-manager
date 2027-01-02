use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use super::{codex, opencode, Provider};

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

pub fn session_meta_json(config_dir: &Path) -> PathBuf {
    config_dir.join("session-meta.json")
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
    pub opencode: Option<opencode::Home>,
}

impl Roots {
    /// Every provider at its default root.
    pub fn from_env() -> io::Result<Roots> {
        Ok(Roots {
            claude: default_claude_root()?,
            agy: default_agy_root()?,
            codex: default_codex_root()?,
            opencode: opencode::Home::from_vars(|key| std::env::var_os(key), dirs::home_dir().as_deref())?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.claude.is_none() && self.agy.is_none() && self.codex.is_none() && self.opencode.is_none()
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
/// path as given, as much of the id as was given when that is shorter, or the shortest prefix of the id that no other
/// session's id starts with. A Codex agent's rollout is its session's child, not a session.
pub fn resolve_session(roots: &Roots, session: &str) -> anyhow::Result<(PathBuf, String)> {
    let direct = PathBuf::from(session);
    if super::exists(&direct) {
        return Ok((direct, session.to_string()));
    }
    let (files, searched) = all_session_files(roots);
    let (path, id) = the_one(&files, session, &searched)?;
    let mut name = short_id(id, files.iter().filter(|(p, _)| p != path).map(|(_, other)| other.as_str()));
    name.truncate(session.len());
    Ok((path.clone(), name))
}

/// Resolve a session path, id or unique id prefix to the full id. `known` pairs the id of each session that may have
/// no file yet with a name it goes by. A path names the session its file holds, which no list need hold.
pub fn resolve_session_id(roots: &Roots, known: Vec<(String, String)>, session: &str) -> anyhow::Result<String> {
    let direct = Path::new(session);
    let is_path = super::exists(direct);
    let held = if is_path { held_session(direct) } else { None };
    let (files, searched) = all_session_files(roots);
    let stored = files.into_iter().map(|(_, id)| (id.clone(), id));
    let all: Vec<_> = known.into_iter().chain(stored).collect();
    if let Some(id) = held {
        return Ok(exact(&all, &id).map_or(id, |(full, _)| full.clone()));
    }
    // An id typed in a folder that holds a file of the same name still names its session.
    the_one(&all, session, &searched).map(|(id, _)| id.clone()).map_err(|e| {
        if is_path {
            anyhow::anyhow!("'{session}' is not a session's own file: give the session's transcript or its id")
        } else {
            e
        }
    })
}

/// The id of the session whose own file is at `path`, archived or moved included; `None` for a subagent's or any other.
fn held_session(path: &Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    match Provider::from_path(&path) {
        Provider::Claude => {
            let id = path.file_stem()?.to_str()?;
            (path.extension()? == "jsonl" && Uuid::parse_str(id).is_ok()).then(|| id.to_string())
        }
        Provider::Agy => session_id(&agy_db_from_transcript(&path).unwrap_or(path)),
        Provider::Codex => session_id(&path).filter(|_| codex::head_meta(&path).is_none_or(|meta| meta.agent.is_none())),
        Provider::OpenCode => opencode::Locator::parse(&path).filter(|session| opencode::top_of(session) == *session).map(|session| session.id),
    }
}

fn exact<'a, T>(all: &'a [(T, String)], id: &str) -> Option<&'a (T, String)> {
    all.iter().find(|(_, name)| name.eq_ignore_ascii_case(id))
}

/// The session `typed` names among `all`, each beside a name it goes by: the one whose name it is, else the only one
/// whose name starts with it.
fn the_one<'a, T: Ord>(all: &'a [(T, String)], typed: &str, searched: &[String]) -> anyhow::Result<&'a (T, String)> {
    if !names_a_session(typed) {
        let after = if id_starts_with(typed, OPENCODE_PREFIX) { " after 'ses_'" } else { "" };
        return Err(anyhow::anyhow!("'{typed}' is too short to name a session: give 4 or more characters of its id{after}"));
    }
    if let Some(named) = exact(all, typed) {
        return Ok(named);
    }
    let hits: BTreeMap<&T, &(T, String)> = all.iter().filter(|(_, name)| id_starts_with(name, typed)).map(|hit| (&hit.0, hit)).collect();
    match (hits.len(), hits.into_values().next()) {
        (1, Some(hit)) => Ok(hit),
        (0, _) | (_, None) => Err(anyhow::anyhow!(
            "session '{typed}' not found: not an existing path, and no session id under {} starts with it",
            searched.join(" or ")
        )),
        (many, _) => Err(anyhow::anyhow!("'{typed}' matches {many} sessions: use more characters of the id")),
    }
}

/// What every OpenCode session id opens with, so it tells no two apart.
const OPENCODE_PREFIX: &str = "ses_";

/// The characters a short name of `id` starts at: 8, counted after the `ses_` every OpenCode id opens with.
pub fn short_len(id: &str) -> usize {
    if id_starts_with(id, OPENCODE_PREFIX) { OPENCODE_PREFIX.len() + 8 } else { 8 }
}

/// Whether `id` starts with what was typed. OpenCode's ids hold capitals, so case is ignored and neither is rewritten.
pub fn id_starts_with(id: &str, typed: &str) -> bool {
    id.get(..typed.len()).is_some_and(|start| start.eq_ignore_ascii_case(typed))
}

/// Whether `typed` is long enough to look a session up by: 4 characters, after an OpenCode id's `ses_`.
pub fn names_a_session(typed: &str) -> bool {
    typed.len() + 4 >= short_len(typed)
}

/// The shortest prefix of `id`, from [`short_len`], that none of `others` starts with in any case.
pub fn short_id<'a>(id: &str, others: impl IntoIterator<Item = &'a str>) -> String {
    let longest = others.into_iter().filter(|o| *o != id).map(|other| shared_len(id, other)).max().unwrap_or(0);
    short_past(id, longest).to_string()
}

/// How many characters two ids open with in common, in any case.
pub fn shared_len(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x.eq_ignore_ascii_case(y)).count()
}

/// `id` up to the first character past the `shared` ones, and no shorter than [`short_len`].
pub fn short_past(id: &str, shared: usize) -> &str {
    let chars = (shared + 1).max(short_len(id));
    id.char_indices().nth(chars).map_or(id, |(end, _)| &id[..end])
}

/// A session's id from its path: the stem of a Claude Code `.jsonl` or an Antigravity `.db`, the uuid ending a Codex
/// rollout's name, or the last part of an OpenCode one, whose ids hold no dot.
pub fn session_id(path: &Path) -> Option<String> {
    if let Some(id) = codex::rollout_id(path) {
        return Some(id.to_string());
    }
    path.file_stem()?.to_str().map(str::to_string)
}

/// The top-level session files under any root whose id starts with `prefix` (case ignored).
pub fn session_matches(roots: &Roots, prefix: &str) -> Vec<PathBuf> {
    all_session_files(roots).0.into_iter().filter(|(_, id)| id_starts_with(id, prefix)).map(|(p, _)| p).collect()
}

/// Every top-level session under any root by path, with its id, and the places looked in.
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
        searched.push(codex::sessions_dir(root).display().to_string());
        files.extend(codex::index(root).sessions().map(|r| r.path.clone()));
    }
    if let Some(home) = &roots.opencode {
        searched.push(home.db.display().to_string());
        files.extend(opencode::sessions(&home.db).iter().map(opencode::Locator::path));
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
    fn an_opencode_id_resolves_in_any_case_and_its_short_name_opens_it_alone() {
        let root = std::env::temp_dir().join(format!("cm-resolve-case-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        let dir = root.join("projects").join("-work-app");
        std::fs::create_dir_all(&dir).unwrap();
        // The first two differ by case alone up to their 19th character.
        let ids = ["ses_0d43eb1c2ffeAbCdEfGhIjKlMn", "ses_0d43eb1c2ffeaBzdEfGhIjKlMn", "ses_0d43f00c2ffeAbCdEfGhIjKlMn"];
        for id in ids {
            std::fs::write(dir.join(format!("{id}.jsonl")), "").unwrap();
        }
        let roots = Roots { claude: Some(root.clone()), ..Roots::default() };
        for (id, short) in ids.iter().zip(["ses_0d43eb1c2ffeAbC", "ses_0d43eb1c2ffeaBz", "ses_0d43f00c"]) {
            let found = (dir.join(format!("{id}.jsonl")), short.to_string());
            for typed in [id.to_string(), id.to_ascii_lowercase(), id.to_ascii_uppercase(), short.to_string(), short.to_ascii_uppercase()] {
                assert_eq!(resolve_session(&roots, &typed).unwrap(), found, "{typed}");
            }
        }
        assert_eq!(resolve_session(&roots, "SES_0D43F").unwrap().1, "ses_0d43f", "a shorter prefix is spelled as the id is");
        assert_eq!(session_matches(&roots, "ses_0D43EB1C2FFEABC"), [dir.join(format!("{}.jsonl", ids[0]))]);
        let short = resolve_session(&roots, "ses_0d4").unwrap_err().to_string();
        assert!(short.ends_with("too short to name a session: give 4 or more characters of its id after 'ses_'"), "{short}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_short_id_is_cut_between_characters_where_no_other_id_follows() {
        for (id, others, want) in [
            ("1234567é90", &[][..], "1234567é"),
            ("1234567é90", &["1234567é91"], "1234567é90"),
            ("1234567é90", &["1234567è90"], "1234567é"),
            ("1234567é", &["1234567é"], "1234567é"),
            ("ééééééééé", &[], "éééééééé"),
            ("ses_1234567é90", &["SES_1234567É90"], "ses_1234567é"),
            ("日本", &["日本語"], "日本"),
            ("", &["a"], ""),
        ] {
            assert_eq!(short_id(id, others.iter().copied()), want, "{id} {others:?}");
        }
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

        let roots = Roots { claude: Some(claude.clone()), agy: Some(agy.clone()), ..Roots::default() };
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
        let missing = Roots { claude: Some(root.join("nope")), agy: Some(agy), ..Roots::default() };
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
