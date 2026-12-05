//! A native `/swarm`'s files under `brain/<cid>/.system_generated/swarm/`: `swarm.json` (its id), `members.json`
//! (its roster), `plan.json` (the current assignment) and `board.jsonl` (the coordination log). Also which session
//! spawned a child conversation, from the subagent manifests and rosters under `brain/`.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use uuid::Uuid;

use super::SessionFiles;
use crate::store::paths;

/// A swarm as its coordinator's `brain/` holds it, or as a fork copied it.
#[derive(Debug, Clone, PartialEq)]
pub struct Swarm {
    pub dir: PathBuf,
    /// The coordinator's conversation id. A fork's copy keeps its source's.
    pub swarm_id: String,
    pub created_at: Option<String>,
    /// Where its members run: `local`.
    pub backend: Option<String>,
    pub title: Option<String>,
    /// In roster-name order.
    pub members: Vec<Member>,
    /// `plan.json` as written: only the latest goal, tasks and threads.
    pub plan: Value,
    /// Lines in `board.jsonl`.
    pub posts: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// The roster name, which board mentions and `swarm` calls use.
    pub name: String,
    pub conversation_id: String,
    /// `coordinator` or `worker`.
    pub role: String,
    /// The member's entry in `members.json`.
    pub fields: Map<String, Value>,
}

/// One `board.jsonl` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post {
    pub seq: u64,
    pub agent: String,
    pub text: String,
    /// Local time, `YYYY-MM-DD HH:MM:SS`.
    pub time: Option<String>,
    /// `swarm add`'s assignment, not a `post_message`.
    pub brief: bool,
    pub request_id: Option<String>,
}

#[derive(Deserialize, Default)]
struct Anchor {
    #[serde(default)]
    swarm_id: String,
    created_at: Option<String>,
    backend: Option<String>,
}

#[derive(Deserialize, Default)]
struct Roster {
    title: Option<String>,
    #[serde(default)]
    members: Map<String, Value>,
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    seq: u64,
    #[serde(default)]
    agent: String,
    #[serde(default)]
    text: String,
    time: Option<String>,
    kind: Option<String>,
    request_id: Option<String>,
}

impl Swarm {
    pub fn dir(files: &SessionFiles) -> PathBuf {
        files.brain().join(".system_generated").join("swarm")
    }

    /// The session's swarm; `None` when its `brain/` holds none.
    pub fn read(files: &SessionFiles) -> Option<Swarm> {
        let dir = Swarm::dir(files);
        let anchor: Option<Anchor> = json(&dir.join("swarm.json"));
        let roster: Option<Roster> = json(&dir.join("members.json"));
        if anchor.is_none() && roster.is_none() {
            return None;
        }
        let anchor = anchor.unwrap_or_default();
        let roster = roster.unwrap_or_default();
        let field = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let mut members: Vec<Member> = roster
            .members
            .into_iter()
            .filter_map(|(name, v)| match v {
                Value::Object(fields) => {
                    Some(Member { conversation_id: field(&fields, "conversation_id"), role: field(&fields, "role"), name, fields })
                }
                _ => None,
            })
            .collect();
        members.sort_by(|a, b| a.name.cmp(&b.name));
        let board = dir.join("board.jsonl");
        let posts = std::fs::File::open(&board)
            .map(|f| BufReader::new(f).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0);
        Some(Swarm {
            plan: json(&dir.join("plan.json")).unwrap_or(Value::Null),
            dir,
            swarm_id: anchor.swarm_id,
            created_at: anchor.created_at,
            backend: anchor.backend,
            title: roster.title,
            members,
            posts,
        })
    }

    /// The session whose `brain/` holds `file`, a file of its swarm dir (`brain/<cid>/.system_generated/swarm/<file>`).
    pub fn files_of(file: &Path) -> Option<SessionFiles> {
        let named = |d: &&Path, name: &str| d.file_name().is_some_and(|n| n == name);
        let generated = file.parent().filter(|d| named(d, "swarm"))?.parent().filter(|d| named(d, ".system_generated"))?;
        let brain = generated.parent()?;
        let root = brain.parent().filter(|d| named(d, "brain"))?.parent()?;
        SessionFiles::from_db(&paths::agy_conversations_dir(root).join(format!("{}.db", brain.file_name()?.to_str()?)))
    }

    pub fn board(&self) -> PathBuf {
        self.dir.join("board.jsonl")
    }

    /// Whether a fork copied this swarm from the session that runs it: its id is not `cid`'s.
    pub fn inherited(&self, cid: &str) -> bool {
        !self.swarm_id.is_empty() && !self.swarm_id.eq_ignore_ascii_case(cid)
    }
}

/// The session under `root` that spawned conversation `cid`: the one whose `subagents/` holds its manifest, else the
/// one running a swarm whose roster lists it as a worker.
pub fn parent_of(root: &Path, cid: Uuid) -> Option<Uuid> {
    let mut brains: Vec<SessionFiles> = std::fs::read_dir(root.join("brain"))
        .ok()?
        .flatten()
        .filter_map(|e| Uuid::parse_str(e.file_name().to_str()?).ok())
        .filter(|id| *id != cid)
        .filter_map(|id| SessionFiles::from_db(&paths::agy_conversations_dir(root).join(format!("{id}.db"))))
        .collect();
    brains.sort_by_key(|f| f.id);
    let manifest = format!("{cid}.json");
    if let Some(f) = brains.iter().find(|f| f.subagents_dir().join(&manifest).is_file()) {
        return Some(f.id);
    }
    let cid = cid.to_string();
    let runs = |f: &SessionFiles| {
        Swarm::read(f).is_some_and(|s| {
            !s.inherited(&f.id.to_string()) && s.members.iter().any(|m| m.role == "worker" && m.conversation_id.eq_ignore_ascii_case(&cid))
        })
    };
    brains.iter().find(|f| runs(f)).map(|f| f.id)
}

/// `board.jsonl`'s lines, in file order; a line that does not parse is left out.
pub fn read_board(path: &Path) -> Vec<Post> {
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str::<Line>(&l).ok())
        .map(|l| Post {
            seq: l.seq,
            agent: l.agent,
            text: l.text,
            time: l.time,
            brief: l.kind.as_deref() == Some("brief"),
            request_id: l.request_id,
        })
        .collect()
}

fn json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agy::testkit::temp_root;
    use uuid::Uuid;

    fn files(root: &Path, id: Uuid) -> SessionFiles {
        SessionFiles { root: root.to_path_buf(), id, db: root.join("conversations").join(format!("{id}.db")) }
    }

    #[test]
    fn a_swarm_reads_its_roster_plan_and_board() {
        let root = temp_root("swarm-read");
        let cid = Uuid::new_v4();
        let f = files(&root, cid);
        let dir = Swarm::dir(&f);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("swarm.json"), format!(r#"{{"version":1,"swarm_id":"{cid}","created_at":"2026-11-30T19:35:19Z"}}"#)).unwrap();
        let members = format!(
            r#"{{"title":"Audit","members":{{"worker-b":{{"conversation_id":"{}","role":"worker","killed":true}},"coordinator":{{"conversation_id":"{cid}","role":"coordinator"}}}}}}"#,
            Uuid::nil()
        );
        std::fs::write(dir.join("members.json"), members).unwrap();
        std::fs::write(dir.join("plan.json"), r#"{"goal":{"title":"Ship"}}"#).unwrap();
        let board = concat!(
            r#"{"seq":1,"agent":"coordinator","text":"@worker-b go","time":"2026-12-01 01:07:51","kind":"brief","request_id":"ab50"}"#,
            "\n",
            r#"{"seq":2,"agent":"worker-b","text":"done"}"#,
            "\nnot json\n"
        );
        std::fs::write(dir.join("board.jsonl"), board).unwrap();

        let s = Swarm::read(&f).unwrap();
        assert_eq!((s.title.as_deref(), s.created_at.as_deref(), s.posts), (Some("Audit"), Some("2026-11-30T19:35:19Z"), 3));
        assert_eq!(s.members.iter().map(|m| (m.name.as_str(), m.role.as_str())).collect::<Vec<_>>(), [
            ("coordinator", "coordinator"),
            ("worker-b", "worker")
        ]);
        assert_eq!(s.members[1].fields["killed"], Value::Bool(true));
        assert_eq!(s.plan["goal"]["title"], "Ship");
        assert!(!s.inherited(&cid.to_string()));
        assert!(s.inherited(&Uuid::new_v4().to_string()));
        let posts = read_board(&s.board());
        assert_eq!(posts.len(), 2);
        assert!(posts[0].brief && !posts[1].brief);
        assert_eq!((posts[1].seq, posts[1].agent.as_str(), posts[1].time.as_deref()), (2, "worker-b", None));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_child_s_parent_is_the_session_holding_its_manifest_else_the_one_whose_own_roster_lists_it() {
        let root = temp_root("swarm-parent");
        let (owner, fork, spawned, worker, stranger) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let manifests = files(&root, owner).subagents_dir();
        std::fs::create_dir_all(&manifests).unwrap();
        std::fs::write(manifests.join(format!("{spawned}.json")), "{}").unwrap();
        for cid in [owner, fork] {
            let dir = Swarm::dir(&files(&root, cid));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("swarm.json"), format!(r#"{{"swarm_id":"{owner}"}}"#)).unwrap();
            let roster = format!(r#"{{"members":{{"w":{{"conversation_id":"{worker}","role":"worker"}},"c":{{"conversation_id":"{owner}","role":"coordinator"}}}}}}"#);
            std::fs::write(dir.join("members.json"), roster).unwrap();
        }
        assert_eq!(parent_of(&root, spawned), Some(owner));
        assert_eq!(parent_of(&root, worker), Some(owner), "a fork's copy of the roster is not its parent");
        assert_eq!(parent_of(&root, owner), None, "the coordinator is no one's worker");
        assert_eq!(parent_of(&root, stranger), None);

        let board = Swarm::dir(&files(&root, fork)).join("board.jsonl");
        assert_eq!(Swarm::files_of(&board), Some(files(&root, fork)));
        assert_eq!(Swarm::files_of(&root.join("board.jsonl")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_session_with_no_swarm_dir_has_no_swarm() {
        let root = temp_root("swarm-none");
        assert_eq!(Swarm::read(&files(&root, Uuid::new_v4())), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
