//! Fork lineage that needs more than one file: a `--fork-session` fork placed against its parent, named by its
//! `derived-from` line or by the author of its last copied reply, and which parent wins when a file carries both a
//! `derived-from` line and a `forkedFrom` stamp.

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

/// `line` with the `requestSessionId` Claude Code writes on a reply a fork copied, naming the session that wrote it.
fn authored(line: String, author: u128) -> String {
    line.replacen('{', &format!(r#"{{"requestSessionId":"{}","#, id(author)), 1)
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
    let s: &SessionSummary = found.sessions.iter().find(|s| s.id == id(session).to_string()).unwrap();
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

/// Sessions a provenance-less fork family's files can be told apart by: `--fork-session` under API-key sign-in or
/// `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` writes neither a `derived-from` line nor `forkedFrom`.
const FORK_A: u128 = 0xa0;
const FORK_B: u128 = 0xb0;

#[test]
fn a_fork_without_provenance_links_to_the_session_its_copied_reply_names() {
    let r = root("no-provenance");
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2)]);
    write(&r.0, FORK_A, &[user(1, "root prompt"), authored(reply(2), ROOT), user(3, "fork prompt"), reply(4)]);
    assert_eq!(fork_of(&r.0, FORK_A), (Some(id(ROOT)), Some(id(2)), Some(id(2)), Some("fork prompt".into())));
    assert_eq!(fork_of(&r.0, ROOT), (None, None, None, None));
}

/// Each sibling holds the other's whole copied run, so containment alone would make either the other's parent.
#[test]
fn sibling_forks_without_provenance_link_to_their_parent_not_each_other() {
    let r = root("no-provenance-siblings");
    // The parent carried on after both forks, so neither fork extends it.
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2), user(5, "root later"), reply(6)]);
    write(&r.0, FORK_A, &[user(1, "root prompt"), authored(reply(2), ROOT), user(3, "a prompt"), reply(4)]);
    write(&r.0, FORK_B, &[user(1, "root prompt"), authored(reply(2), ROOT), user(7, "b prompt"), reply(8)]);
    assert_eq!(fork_of(&r.0, FORK_A), (Some(id(ROOT)), Some(id(2)), Some(id(2)), Some("a prompt".into())));
    assert_eq!(fork_of(&r.0, FORK_B), (Some(id(ROOT)), Some(id(2)), Some(id(2)), Some("b prompt".into())));
    assert_eq!(fork_of(&r.0, ROOT).0, None);
}

#[test]
fn a_fork_of_a_fork_without_provenance_links_to_its_own_parent() {
    let r = root("no-provenance-grandchild");
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2)]);
    let fork_a = [user(1, "root prompt"), authored(reply(2), ROOT), user(3, "a prompt"), reply(4)];
    write(&r.0, FORK_A, &fork_a);
    let grandchild = [user(1, "root prompt"), authored(reply(2), ROOT), user(3, "a prompt"), authored(reply(4), FORK_A), user(5, "aa prompt"), reply(6)];
    write(&r.0, 0xaa, &grandchild);
    assert_eq!(fork_of(&r.0, 0xaa), (Some(id(FORK_A)), Some(id(4)), Some(id(4)), Some("aa prompt".into())));
    assert_eq!(fork_of(&r.0, FORK_A), (Some(id(ROOT)), Some(id(2)), Some(id(2)), Some("a prompt".into())));
}

/// Without a reply's author a shared start could be a fork or a sibling of either session, so neither links.
#[test]
fn unrelated_sessions_and_a_shared_start_without_an_author_stay_unlinked() {
    let r = root("no-provenance-unrelated");
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2)]);
    write(&r.0, 0xd0, &[user(10, "other prompt"), reply(11)]);
    write(&r.0, 0xe0, &[user(1, "root prompt"), reply(2), user(12, "more"), reply(13)]);
    for s in [ROOT, 0xd0, 0xe0] {
        assert_eq!(fork_of(&r.0, s), (None, None, None, None), "session {s:x}");
    }
}

#[test]
fn a_reply_author_that_never_held_the_copy_is_no_parent() {
    let r = root("no-provenance-stranger");
    write(&r.0, 0xd0, &[user(10, "other prompt"), reply(11)]);
    write(&r.0, FORK_A, &[user(1, "root prompt"), authored(reply(2), 0xd0), user(3, "fork prompt"), reply(4)]);
    write(&r.0, FORK_B, &[user(1, "root prompt"), authored(reply(2), 0xdead), user(5, "fork prompt"), reply(6)]);
    assert_eq!(fork_of(&r.0, FORK_A).0, None, "an author in the directory without the copied messages");
    assert_eq!(fork_of(&r.0, FORK_B).0, None, "an author not in the directory");
}

/// A continuation copies its source from a later message on; a fork of it names the continuation as its copied
/// replies' author. With the continuation trashed that author vouches for nothing, and the fork is a copy of the root.
#[test]
fn a_fork_whose_named_parent_is_gone_is_a_copy_of_an_earlier_ancestor() {
    const CONTINUATION: u128 = 0xc0;
    let r = root("no-provenance-trashed-parent");
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2), user(3, "root later"), reply(4)]);
    let continuation = [user(3, "root later"), reply(4), user(5, "continued"), reply(6)];
    let fork = [user(3, "root later"), reply(4), user(5, "continued"), authored(reply(6), CONTINUATION), user(7, "fork prompt"), reply(8)];
    write(&r.0, CONTINUATION, &continuation);
    write(&r.0, FORK_A, &fork);
    let lineage = |session| {
        let found = discover(&Roots { claude: Some(r.0.clone()), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap();
        let s = found.sessions.into_iter().find(|s| s.id == id(session).to_string()).unwrap();
        (s.forked_from, s.copied_from)
    };
    assert_eq!(lineage(FORK_A), (Some(id(CONTINUATION).to_string()), None), "a fork, not also a copy");
    assert_eq!(lineage(CONTINUATION), (None, Some(id(ROOT).to_string())));

    fs::remove_file(r.0.join(format!("projects/-work/{}.jsonl", id(CONTINUATION)))).unwrap();
    assert_eq!(lineage(FORK_A), (None, Some(id(ROOT).to_string())));
}

/// A ccm fork copies a `--fork-session` fork's lines byte for byte, its copied replies' authors too.
#[test]
fn a_ccm_fork_of_a_fork_without_provenance_links_to_what_it_stamped() {
    let r = root("no-provenance-ccm");
    write(&r.0, ROOT, &[user(1, "root prompt"), reply(2)]);
    let fork = [user(1, "root prompt"), authored(reply(2), ROOT), user(3, "fork prompt"), reply(4)];
    write(&r.0, FORK_A, &fork);
    let mut ccm = fork.to_vec();
    let cut = ccm.pop().unwrap();
    ccm.extend([stamp(cut, FORK_A, 4), user(5, "ccm prompt")]);
    write(&r.0, 0xc0, &ccm);
    assert_eq!(fork_of(&r.0, 0xc0).0, Some(id(FORK_A)), "the stamp, not a copied reply's author");
}

/// The real family in `testdata/claude/fork-session-no-provenance` (see its MANIFEST): no fork carries provenance,
/// and the root carried on in place after all three forks.
#[test]
fn a_real_fork_family_without_provenance_links_each_fork_to_its_parent() {
    let r = root("no-provenance-real");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/claude/fork-session-no-provenance");
    let dir = r.0.join("projects/-work");
    fs::create_dir_all(&dir).unwrap();
    for file in fs::read_dir(&fixture).unwrap() {
        let file = file.unwrap().path();
        fs::copy(&file, dir.join(file.file_name().unwrap())).unwrap();
    }
    let u = |s: &str| Some(Uuid::parse_str(s).unwrap());
    let (root, fork_a, fork_b, fork_a_a) = (
        u("768ddd0e-74f7-49a2-93c2-a7d0066d8383"),
        u("60e02f13-bb4f-4379-bffb-392bb3244539"),
        u("aa14b9ad-cd65-4c36-b721-d91a850a8338"),
        u("ac39868e-5e87-4355-81da-528263356f45"),
    );
    let found = discover(&Roots { claude: Some(r.0.clone()), ..Roots::default() }, &DiscoverCache::in_memory()).unwrap();
    let link = |s: Option<Uuid>| {
        let s = found.sessions.iter().find(|x| Some(&x.id) == s.map(|s| s.to_string()).as_ref()).unwrap();
        let parse = |v: &Option<String>| v.as_deref().map(|v| Uuid::parse_str(v).unwrap());
        (parse(&s.forked_from), parse(&s.forked_from_message), s.fork_label.clone(), s.copied_from.clone())
    };
    let root_reply = u("13fdc69f-cde0-4666-b8c4-836b3f63513e");
    assert_eq!(link(root), (None, None, None, None));
    assert_eq!(link(fork_a), (root, root_reply, Some("fork-a prompt".into()), None));
    assert_eq!(link(fork_b), (root, root_reply, Some("fork-b prompt".into()), None));
    assert_eq!(link(fork_a_a), (fork_a, u("9cddf989-efc4-44be-a190-dd83f57461ce"), Some("fork-a-a prompt".into()), None));
}
