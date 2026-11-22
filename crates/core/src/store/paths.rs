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

/// Default Claude root: `$CLAUDE_CONFIG_DIR` when set and non-empty (as the `claude` CLI does), else `~/.claude`.
pub fn default_claude_root() -> Option<PathBuf> {
    claude_root_from(std::env::var_os("CLAUDE_CONFIG_DIR"), dirs::home_dir())
}

pub fn claude_root_from(config_dir: Option<std::ffi::OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    match config_dir {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => home.map(|h| h.join(".claude")),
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

/// Resolve a session path, id or unique id prefix to its jsonl under `<root>/projects`, plus the
/// shortest name for it: the path as given, or the id cut to 8 characters when that is unique.
pub fn resolve_session(root: &Path, session: &str) -> anyhow::Result<(PathBuf, String)> {
    let direct = PathBuf::from(session);
    if direct.is_file() {
        return Ok((direct, session.to_string()));
    }
    let projects = projects_dir(root);
    let wanted = session.to_ascii_lowercase();
    let short: String = wanted.chars().take(8).collect();
    if wanted.len() < 4 {
        return Err(anyhow::anyhow!("'{}' is too short to name a session: give 4 or more characters of its id", session));
    }
    let mut hits: Vec<(PathBuf, String)> = Vec::new();
    let mut share_short = 0usize;
    for dir in std::fs::read_dir(&projects)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        for file in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if file.extension().is_none_or(|x| x != "jsonl") {
                continue;
            }
            let Some(stem) = file.file_stem().and_then(|s| s.to_str()) else { continue };
            share_short += usize::from(stem.starts_with(&short));
            if stem == wanted {
                hits.insert(0, (file.clone(), stem.to_string()));
            } else if stem.starts_with(&wanted) {
                hits.push((file.clone(), stem.to_string()));
            }
        }
    }
    let exact = hits.first().is_some_and(|(_, stem)| *stem == wanted);
    match hits.len() {
        0 => Err(anyhow::anyhow!(
            "session '{}' not found: not an existing path, and no session id under {} starts with it",
            session,
            projects.display()
        )),
        n if n > 1 && !exact => Err(anyhow::anyhow!("'{}' matches {} sessions: use more characters of the id", session, n)),
        _ => {
            let (path, stem) = hits.swap_remove(0);
            let name = if share_short == 1 { short } else { stem };
            Ok((path, name))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_root_prefers_config_dir() {
        assert_eq!(claude_root_from(Some("/sb".into()), Some("/h".into())), Some("/sb".into()));
    }

    #[test]
    fn claude_root_falls_back_to_home() {
        assert_eq!(claude_root_from(None, Some("/h".into())), Some("/h/.claude".into()));
    }

    #[test]
    fn claude_root_ignores_empty_config_dir() {
        assert_eq!(claude_root_from(Some("".into()), Some("/h".into())), Some("/h/.claude".into()));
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
        let (path, name) = resolve_session(&root, "bbbb").unwrap();
        assert_eq!(path, dir.join(format!("{}.jsonl", ids[2])));
        assert_eq!(name, "bbbb");
        assert_eq!(resolve_session(&root, ids[2]).unwrap().1, "bbbbbbbb");
        // Two sessions share the first 8 characters, so the short name would not resolve.
        assert_eq!(resolve_session(&root, ids[0]).unwrap().1, ids[0]);
        assert!(resolve_session(&root, "aaaaaaaa").unwrap_err().to_string().contains("matches 2 sessions"));
        assert!(resolve_session(&root, "cccc").unwrap_err().to_string().contains("not found"));
        std::fs::remove_dir_all(&root).ok();
    }
}
