//! Texts of prompts Claude never read, kept in `returned.json` when hosts are torn down with no window to
//! take them back, and handed to the session's box when it is next opened.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::terminal::Host;

type Kept = BTreeMap<String, Vec<String>>;

/// Two windows taking one session's texts at once hand them to one of them.
static FILE: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    crate::config::config_dir().join("returned.json")
}

/// Keeps each chat host's unread prompts under its session, for hosts torn down with no window to return them to.
pub fn keep(hosts: &[Host]) {
    let unread = hosts.iter().filter_map(|h| match h {
        Host::Chat(c) => Some((c.session_id().to_string(), c.unread())),
        Host::Pty(_) => None,
    });
    let _file = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = keep_at(&path(), unread) {
        eprintln!("[returned] could not keep unread prompts: {e}");
    }
}

/// Removes and returns the texts kept for `session_id`, oldest first.
pub fn take(session_id: &str) -> Vec<String> {
    let _file = FILE.lock().unwrap_or_else(|e| e.into_inner());
    take_at(&path(), session_id)
}

/// Appends each session's texts after any already kept for it. Sessions with none write nothing.
pub(crate) fn keep_at(path: &Path, unread: impl IntoIterator<Item = (String, Vec<String>)>) -> std::io::Result<()> {
    let mut kept = load(path);
    let mut changed = false;
    for (session_id, texts) in unread {
        if !texts.is_empty() {
            kept.entry(session_id).or_default().extend(texts);
            changed = true;
        }
    }
    if changed {
        save(path, &kept)?;
    }
    Ok(())
}

pub(crate) fn take_at(path: &Path, session_id: &str) -> Vec<String> {
    let mut kept = load(path);
    let Some(texts) = kept.remove(session_id) else { return Vec::new() };
    let _ = if kept.is_empty() { std::fs::remove_file(path) } else { save(path, &kept) };
    texts
}

/// A missing or malformed file holds nothing.
fn load(path: &Path) -> Kept {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(path: &Path, kept: &Kept) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(kept).map_err(|e| std::io::Error::other(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cm-returned-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("returned.json")
    }

    fn texts(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn keep_then_take_returns_the_texts_in_order_once() {
        let p = temp("once");
        keep_at(&p, [("s1".to_string(), texts(&["one", "two"]))]).unwrap();
        assert_eq!(take_at(&p, "s1"), texts(&["one", "two"]));
        assert!(take_at(&p, "s1").is_empty());
    }

    #[test]
    fn two_sessions_are_kept_apart() {
        let p = temp("apart");
        keep_at(&p, [("s1".to_string(), texts(&["a"])), ("s2".to_string(), texts(&["b"]))]).unwrap();
        assert_eq!(take_at(&p, "s2"), texts(&["b"]));
        assert_eq!(take_at(&p, "s1"), texts(&["a"]));
    }

    #[test]
    fn a_second_keep_appends_after_what_is_there() {
        let p = temp("append");
        keep_at(&p, [("s1".to_string(), texts(&["first"]))]).unwrap();
        keep_at(&p, [("s1".to_string(), texts(&["second"]))]).unwrap();
        assert_eq!(take_at(&p, "s1"), texts(&["first", "second"]));
    }

    #[test]
    fn nothing_to_keep_writes_no_file() {
        let p = temp("empty");
        keep_at(&p, [("s1".to_string(), Vec::new())]).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn the_file_goes_once_the_last_session_is_taken() {
        let p = temp("gone");
        keep_at(&p, [("s1".to_string(), texts(&["a"]))]).unwrap();
        take_at(&p, "s1");
        assert!(!p.exists());
    }

    #[test]
    fn a_missing_or_malformed_file_returns_nothing() {
        let p = temp("malformed");
        assert!(take_at(&p, "s1").is_empty());
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "not json").unwrap();
        assert!(take_at(&p, "s1").is_empty());
    }
}
