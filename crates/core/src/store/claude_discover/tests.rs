//! Fork lineage that needs more than one file: a `derived-from` fork placed against its parent, and which parent
//! wins when a file carries both a `derived-from` line and a `forkedFrom` stamp.

use std::fs;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::session::summary::SessionSummary;
use crate::store::paths::Roots;
use crate::store::{discover, DiscoverCache};

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn user(n: u128, text: &str) -> String {
    format!(r#"{{"type":"user","uuid":"{}","message":{{"role":"user","content":"{text}"}}}}"#, id(n))
}

fn reply(n: u128) -> String {
    format!(r#"{{"type":"assistant","uuid":"{}","message":{{"role":"assistant","content":[{{"type":"text","text":"ok"}}]}}}}"#, id(n))
}

/// `line` with the `forkedFrom` stamp a ccm fork writes on its cut line.
fn stamp(line: String, source: u128, at: u128) -> String {
    let ff = format!(r#""forkedFrom":{{"sessionId":"{}","messageUuid":"{}"}},"#, id(source), id(at));
    line.replacen('{', &format!("{{{ff}"), 1)
}

fn derived_from(parents: &[u128]) -> String {
    let sessions: Vec<String> = parents.iter().map(|p| format!(r#"{{"type":"claude_code_session","id":"{}","via":"fork"}}"#, id(*p))).collect();
    format!(r#"{{"type":"derived-from","v":1,"sessions":[{}]}}"#, sessions.join(","))
}

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

fn root(tag: &str) -> Root {
    let d = std::env::temp_dir().join(format!("cm-derived-{tag}-{}", std::process::id()));
    fs::remove_dir_all(&d).ok();
    Root(d)
}

fn write(root: &Path, session: u128, lines: &[String]) {
    let dir = root.join("projects/-work");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{}.jsonl", id(session))), lines.join("\n") + "\n").unwrap();
}

/// Each session's `(forked_from, forked_from_message, fork_boundary, fork_label)`, by id.
fn fork_of(root: &Path, session: u128) -> (Option<Uuid>, Option<Uuid>, Option<Uuid>, Option<String>) {
    let found = discover(&Roots { claude: Some(root.to_path_buf()), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap();
    let s: &SessionSummary = found.sessions.iter().find(|s| s.id == id(session)).unwrap();
    let parse = |u: &Option<String>| u.as_deref().map(|u| Uuid::parse_str(u).unwrap());
    (parse(&s.forked_from), parse(&s.forked_from_message), parse(&s.fork_boundary), s.fork_label.clone())
}

const ROOT: u128 = 0x5000;

#[test]
fn a_fork_after_a_prompt_snapshot_branches_at_the_reply_and_an_image_can_start_it() {
    let r = root("snapshot");
    let snapshot = format!(r#"{{"type":"attachment","uuid":"{}","attachment":{{"type":"prompt_snapshot"}}}}"#, id(3));
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2), snapshot.clone()]);
    let image = format!(
        r#"{{"type":"user","uuid":"{}","message":{{"role":"user","content":[{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"AA=="}}}}]}}}}"#,
        id(4)
    );
    write(&r.0, 0xf0, &[derived_from(&[ROOT]), user(1, "root prompt"), reply(2), snapshot, image, reply(5), user(6, "typed later")]);
    assert_eq!(fork_of(&r.0, 0xf0), (Some(id(ROOT)), Some(id(2)), Some(id(2)), Some("typed later".into())));
}

/// `--fork-session` of a ccm fork: the copied stamp names the grandparent, the fork's own line its parent.
#[test]
fn a_fork_session_fork_of_a_ccm_fork_links_to_the_ccm_fork() {
    let r = root("over-stamp");
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2)]);
    let ccm = [user(1, "root prompt"), stamp(reply(2), ROOT, 2), user(3, "ccm prompt"), reply(4)];
    write(&r.0, 0xc0, &ccm);
    let mut fork = vec![derived_from(&[0xc0])];
    fork.extend(ccm);
    fork.extend([user(5, "fork prompt"), reply(6)]);
    write(&r.0, 0xf0, &fork);
    assert_eq!(fork_of(&r.0, 0xf0), (Some(id(0xc0)), Some(id(4)), Some(id(4)), Some("fork prompt".into())));
    assert_eq!(fork_of(&r.0, 0xc0), (Some(id(ROOT)), Some(id(2)), Some(id(2)), Some("ccm prompt".into())));
}

/// A ccm fork of a `--fork-session` fork copies that fork's `derived-from` line along with its messages.
#[test]
fn a_ccm_fork_of_a_fork_session_fork_links_to_what_it_stamped() {
    let r = root("inherited-line");
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2)]);
    let fork = [derived_from(&[ROOT]), user(1, "root prompt"), reply(2), user(3, "fork prompt"), reply(4)];
    write(&r.0, 0xf0, &fork);
    let mut ccm = fork.to_vec();
    let cut = ccm.pop().unwrap();
    ccm.extend([stamp(cut, 0xf0, 4), user(5, "ccm prompt")]);
    write(&r.0, 0xc0, &ccm);
    assert_eq!(fork_of(&r.0, 0xf0), (Some(id(ROOT)), Some(id(2)), Some(id(2)), Some("fork prompt".into())));
    assert_eq!(fork_of(&r.0, 0xc0).0, Some(id(0xf0)), "the stamp, not the copied line");
    assert_eq!(fork_of(&r.0, 0xc0).1, Some(id(4)));
}
