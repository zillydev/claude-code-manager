//! The user's marks on sessions that a reader outside the app needs: which are archived and which workers stand on their
//! own. Read-only: the session daemon and the app own the file.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Document {
    sessions: BTreeMap<String, Entry>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Entry {
    promoted: bool,
    archived_at_ms: Option<u64>,
}

/// Empty when the file is missing or malformed, so a reader falls back to showing every session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// When each archived session was, epoch milliseconds: one with a newer turn is back.
    pub archived: BTreeMap<String, u64>,
    /// The spawned workers kept as sessions of their own.
    pub promoted: BTreeSet<String>,
}

pub fn load(path: &Path) -> Marks {
    let doc = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Document>(&bytes).ok()).unwrap_or_default();
    let mut marks = Marks::default();
    for (id, entry) in doc.sessions {
        if entry.promoted {
            marks.promoted.insert(id.clone());
        }
        if let Some(at) = entry.archived_at_ms {
            marks.archived.insert(id, at);
        }
    }
    marks
}

impl Marks {
    /// The session `id` hides and shows with: itself, or the one its chain of workers hangs from. `parents` names who spawned
    /// each worker.
    pub fn owner<'a>(&self, id: &'a str, parents: &'a BTreeMap<String, String>) -> &'a str {
        let (mut at, mut seen) = (id, HashSet::new());
        // Corrupt parents can close a ring.
        while let Some(parent) = parents.get(at).filter(|_| !self.promoted.contains(at) && seen.insert(at)) {
            at = parent;
        }
        at
    }

    /// Whether `id` is out of the app's list: its owner is archived and nothing took a turn since. `last_turn_ms` gives the
    /// newest turn of an owner and every worker that hides with it.
    pub fn hides(&self, id: &str, parents: &BTreeMap<String, String>, last_turn_ms: impl Fn(&str) -> Option<i64>) -> bool {
        let owner = self.owner(id, parents);
        let newer = |mark: u64| last_turn_ms(owner).is_some_and(|turn| u64::try_from(turn).is_ok_and(|turn| turn > mark));
        self.archived.get(owner).is_some_and(|mark| !newer(*mark))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::paths::session_meta_json;

    #[test]
    fn the_marks_are_read_and_the_file_never_made_or_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = session_meta_json(dir.path());
        assert_eq!(load(&path), Marks::default());
        assert!(!path.exists(), "reading a missing file must not create it");
        let text = r#"{"version": 1, "tags": [], "sessions": {"a": {"archived_at_ms": 5, "alias": "A"}, "w": {"promoted": true}, "n": {"note": "x"}}}"#;
        std::fs::write(&path, text).unwrap();
        let marks = load(&path);
        assert_eq!(marks.archived, BTreeMap::from([("a".to_string(), 5)]));
        assert_eq!(marks.promoted, BTreeSet::from(["w".to_string()]));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "the file is another program's");
        std::fs::write(&path, r#"{"sessions": {"a": {"archived_at_ms": "soon"}}}"#).unwrap();
        assert_eq!(load(&path), Marks::default());
    }

    #[test]
    fn a_newer_turn_shows_a_session_and_a_worker_hides_with_its_owner() {
        let marks = Marks { archived: BTreeMap::from([("own".into(), 100)]), promoted: BTreeSet::from(["kept".into()]) };
        let parents = BTreeMap::from([("w", "own"), ("deep", "w"), ("kept", "own"), ("x", "y"), ("y", "x")].map(|(a, b)| (a.to_string(), b.to_string())));
        let hides = |id: &str, turn: i64| marks.hides(id, &parents, |_| Some(turn));
        for id in ["own", "w", "deep"] {
            assert!(hides(id, 100) && !hides(id, 101), "{id}");
        }
        assert!(marks.hides("own", &parents, |_| None), "no turn is no newer one");
        for shown in ["kept", "x", "other"] {
            assert!(!hides(shown, 1), "{shown}");
        }
    }

    #[test]
    fn a_workers_newer_turn_shows_its_whole_group_and_a_kept_workers_only_itself() {
        let marks = Marks { archived: BTreeMap::from([("own".into(), 100)]), promoted: BTreeSet::from(["kept".into()]) };
        let parents = BTreeMap::from([("w", "own"), ("deep", "w"), ("kept", "own")].map(|(a, b)| (a.to_string(), b.to_string())));
        let hidden = |turned: &str| {
            let mut newest: BTreeMap<&str, i64> = BTreeMap::new();
            for id in ["own", "w", "deep", "kept"] {
                let turn = if id == turned { 101 } else { 50 };
                let at = newest.entry(marks.owner(id, &parents)).or_insert(turn);
                *at = turn.max(*at);
            }
            ["own", "w", "deep", "kept"].map(|id| marks.hides(id, &parents, |id| newest.get(id).copied()))
        };
        assert_eq!(hidden("w"), [false; 4]);
        assert_eq!(hidden("deep"), [false; 4]);
        assert_eq!(hidden("kept"), [true, true, true, false]);
    }
}
