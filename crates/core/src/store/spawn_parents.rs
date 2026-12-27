//! Which session spawned which, as the session daemon and the app record it. Read-only: they own the file.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

const VERSION: u32 = 1;

#[derive(Deserialize)]
struct Document {
    version: u32,
    parents: BTreeMap<String, String>,
}

/// Each spawned worker's id with the id of the session that spawned it; empty when the file is missing, malformed or
/// of another version, so a reader falls back to treating every session as its own.
pub fn load(path: &Path) -> BTreeMap<String, String> {
    let doc = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Document>(&bytes).ok());
    let mut parents = doc.filter(|d| d.version == VERSION).map(|d| d.parents).unwrap_or_default();
    parents.retain(|child, parent| child != parent);
    parents
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::paths::spawn_parents_json;

    #[test]
    fn only_a_version_one_document_gives_edges_and_never_a_session_to_itself() {
        let dir = tempfile::tempdir().unwrap();
        let path = spawn_parents_json(dir.path());
        assert_eq!(path, dir.path().join("spawn-parents.json"));
        assert!(load(&path).is_empty());
        assert!(!path.exists(), "reading a missing file must not create it");

        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            let parents = load(&path);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "the file is another program's");
            parents
        };
        let edges = read(r#"{"version": 1, "parents": {"b": "a", "c": "b", "d": "d"}}"#);
        assert_eq!(edges, BTreeMap::from([("b".to_string(), "a".to_string()), ("c".to_string(), "b".to_string())]));
        for refused in [
            r#"{"version": 2, "parents": {"b": "a"}}"#,
            r#"{"parents": {"b": "a"}}"#,
            r#"{"version": 1, "parents": {"b": 7}}"#,
            r#"{"version": 1, "parents": {"b": "a""#,
            "",
        ] {
            assert!(read(refused).is_empty(), "{refused}");
        }
    }
}
