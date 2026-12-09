//! Fork and delete against the store's own roots: a fork is rediscovered with its parent, a Claude delete lands in that
//! root's trash, an Agy delete waits for `agy` to let the session go, and a file outside the roots is refused.

use std::os::unix::io::AsRawFd;
use std::path::Path;

use ccm_core::store::SessionFile;
use ccm_domain::Provider;
use claude_code_manager_core::store::agy::agy_step_uuid;
use claude_code_manager_core::store::agy::testkit::Fixture;

use super::{RICH, RICH_ID, file, row, rows, store, temp, u, write_session};
use crate::sid;

fn listed(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn a_claude_fork_lands_beside_its_source_and_is_rediscovered_as_its_child() {
    let (_tmp, root) = temp();
    // Claude names project folders from the realpath of its cwd: this one differs from what `/work/app` encodes to.
    write_session(&root, "-private-work-app", RICH_ID, RICH);
    let store = store(Some(&root), None);
    let forked = store.fork(&file(&rows(&store), RICH_ID), &u(5)).unwrap_or_else(|e| panic!("fork: {e}"));
    assert_eq!(forked.provider, Provider::Claude);
    assert_eq!(forked.path.parent(), Some(root.join("projects/-private-work-app").as_path()));
    assert!(!root.join("projects/-work-app").exists(), "the folder the copy was first written to is gone");

    let rows = rows(&store);
    let child = row(&rows, forked.session.as_str());
    assert_eq!(child.lineage.forked_from.as_ref().map(|s| s.as_str()), Some(RICH_ID));
    assert_eq!(child.lineage.forked_from_message.as_deref(), Some(u(5).as_str()));
    let opened =
        store.open(&file(&rows, forked.session.as_str()), None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open: {e}"));
    assert_eq!(opened.transcript.turns.len(), 2, "the copy ends with the reply it was cut at");
}

#[test]
fn a_fork_at_an_unknown_message_fails() {
    let (_tmp, root) = temp();
    write_session(&root, "-work-app", RICH_ID, RICH);
    let store = store(Some(&root), None);
    let f = file(&rows(&store), RICH_ID);
    assert!(store.fork(&f, "not-a-uuid").is_err());
    assert!(store.fork(&f, &u(0x77)).is_err());
}

#[test]
fn an_agy_fork_is_rediscovered_with_its_parent() {
    let (_tmp, root) = temp();
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&root, cid, "/work/app");
    session.user("one").planner("first", &[]).user("two").planner("second", &[]);
    session.write();
    let store = store(None, Some(&root));
    let cut = agy_step_uuid(cid, 1).to_string();
    let forked = store.fork(&file(&rows(&store), &cid.to_string()), &cut).unwrap_or_else(|e| panic!("fork: {e}"));
    assert_eq!(forked.provider, Provider::Agy);

    let rows = rows(&store);
    let child = row(&rows, forked.session.as_str());
    assert_eq!(child.lineage.forked_from.as_ref().map(|s| s.as_str()), Some(cid.to_string().as_str()));
    assert_eq!(child.lineage.forked_from_message.as_deref(), Some(cut.as_str()));
    assert_eq!(child.file_path, forked.path.display().to_string());
}

#[test]
fn a_claude_delete_moves_the_file_to_its_roots_trash() {
    let (_tmp, root) = temp();
    let path = write_session(&root, "-work-app", RICH_ID, RICH);
    let store = store(Some(&root), None);
    let deleted = store.delete(&[file(&rows(&store), RICH_ID)]);
    assert_eq!((deleted.sessions.clone(), deleted.refused.clone()), (vec![sid(RICH_ID)], vec![]));
    assert!(!path.exists());
    let trash = root.join(".trash/claude-code-manager");
    let [trashed] = deleted.trashed.as_slice() else { panic!("{deleted:?}") };
    assert_eq!(trashed.parent(), Some(trash.as_path()));
    assert_eq!(std::fs::read_to_string(trashed).ok().as_deref(), Some(RICH));
    let info = std::fs::read_to_string(trashed.with_extension("jsonl.trashinfo")).unwrap_or_else(|e| panic!("trashinfo: {e}"));
    let info: serde_json::Value = serde_json::from_str(&info).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(info["original_path"].as_str(), Some(path.display().to_string().as_str()));
    assert!(info["deleted_at"].is_string());
    assert_eq!(listed(&trash).len(), 2);
    assert!(rows(&store).is_empty(), "the trash is never listed");
}

#[test]
fn an_agy_delete_is_refused_while_agy_holds_the_session_and_done_once_it_lets_go() {
    let (_tmp, root) = temp();
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&root, cid, "/work/app");
    session.user("one").planner("first", &[]);
    let files = session.write();
    let store = store(None, Some(&root));
    let target = file(&rows(&store), &cid.to_string());

    let holder = std::fs::File::open(files.presence_lock()).unwrap_or_else(|e| panic!("lock: {e}"));
    // SAFETY: the descriptor is open for the call.
    assert_eq!(unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX) }, 0);
    let refused = store.delete(std::slice::from_ref(&target));
    assert!(refused.sessions.is_empty(), "{refused:?}");
    assert_eq!(refused.refused.len(), 1);
    assert!(files.db.is_file(), "nothing was removed");

    drop(holder);
    let deleted = store.delete(&[target]);
    assert_eq!(deleted.sessions, [sid(&cid.to_string())], "{deleted:?}");
    assert!(!files.db.exists() && !files.brain().exists());
    assert!(rows(&store).is_empty());
}

#[test]
fn a_session_outside_the_roots_in_use_is_refused() {
    let (_tmp, dir) = temp();
    let (root, elsewhere) = (dir.join("claude"), dir.join("elsewhere"));
    write_session(&root, "-work-app", RICH_ID, RICH);
    let stray = write_session(&elsewhere, "-work-app", RICH_ID, RICH);
    let store = store(Some(&root), None);
    let target = SessionFile { id: sid(RICH_ID), provider: Provider::Claude, path: stray.clone(), project: "app".to_owned() };
    let deleted = store.delete(std::slice::from_ref(&target));
    let [(id, why)] = deleted.refused.as_slice() else { panic!("{deleted:?}") };
    assert_eq!(id.as_str(), RICH_ID);
    assert!(why.contains("not under"), "{why}");
    assert!(stray.is_file());
    assert!(store.fork(&target, &u(5)).is_err_and(|e| e.contains("not under")));
    // `..` climbs out of the root while every component still starts with it.
    let climbing = root.join("projects/-work-app/../../../elsewhere/projects/-work-app").join(format!("{RICH_ID}.jsonl"));
    let deleted = store.delete(&[SessionFile { path: climbing, ..target }]);
    assert!(deleted.sessions.is_empty() && deleted.refused.len() == 1, "{deleted:?}");
    assert!(stray.is_file());
    assert!(!elsewhere.join(".trash").exists() && !root.join(".trash").exists());

    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&elsewhere, cid, "/work/app");
    session.user("one").planner("first", &[]);
    let files = session.write();
    let agy = SessionFile { id: sid(&cid.to_string()), provider: Provider::Agy, path: files.db.clone(), project: "app".to_owned() };
    let store = super::store(None, Some(&root));
    let deleted = store.delete(std::slice::from_ref(&agy));
    assert!(deleted.refused.first().is_some_and(|(_, why)| why.contains("not under")), "{deleted:?}");
    assert!(files.db.is_file());
    assert!(store.fork(&agy, &agy_step_uuid(cid, 1).to_string()).is_err_and(|e| e.contains("not under")));
}
