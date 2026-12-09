//! `Views::refresh`: a hosted Agy turn's end reaches the followers of that session's opens, and only theirs.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ccm_domain::backend::chat::{ChatEvent, HostExit};
use ccm_domain::backend::transcript::TranscriptDelta;
use ccm_domain::{Event, Provider, SessionId};
use claude_code_manager_core::store::agy::testkit::Fixture;
use claude_code_manager_core::store::paths::Roots;
use serde_json::json;

use super::{Views, ends_stream};
use crate::outbox::Outbox;
use crate::store::{DiscoverCache, Follower, Generating, SessionFile, Store};

const NEVER: Duration = Duration::from_secs(20);

/// One open of an Agy session whose reply agy is still writing, followed while `streaming` says Leave: its deltas, and
/// each read the follower made.
struct Followed {
    session: SessionId,
    deltas: Receiver<TranscriptDelta>,
    reads: Receiver<()>,
}

fn follow(views: &Views, outbox: &Outbox, root: &std::path::Path, view: u64, streaming: &Arc<AtomicBool>) -> Followed {
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(root, cid, "/work/app");
    session.user("hi").planner("Half a rep", &[]).line(|l| l["status"] = json!("GENERATING")).step(|s| s.status = 8);
    let files = session.write();
    let id = SessionId::new(cid.to_string()).unwrap_or_else(|e| panic!("{e}"));
    let file = SessionFile { id: id.clone(), provider: Provider::Agy, path: files.db.clone(), project: "app".to_owned() };
    let store = Store::new(Roots { claude: None, agy: Some(root.to_path_buf()), codex: None }, DiscoverCache::in_memory());
    let opened = store.open(&file, None, Generating::Leave).unwrap_or_else(|e| panic!("open: {e}"));
    let shown = Event::Transcript { view, transcript: opened.transcript };
    let number = views.show(outbox, view, shown, None).unwrap_or_else(|| panic!("open"));
    let (read, reads) = channel();
    let streaming = Arc::clone(streaming);
    let generating = move || {
        read.send(()).ok();
        if streaming.load(Ordering::SeqCst) { Generating::Leave } else { Generating::Draw }
    };
    let (tx, deltas) = channel();
    let tail = opened.tail.unwrap_or_else(|| panic!("a tail"));
    let follower = Follower::start(tail, generating, move |d| tx.send(d).is_ok()).unwrap_or_else(|e| panic!("follow: {e}"));
    views.attach(view, number, follower, Some(id.clone()));
    reads.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the follower never read: {e}"));
    Followed { session: id, deltas, reads }
}

#[test]
fn a_turns_end_rereads_its_sessions_opens_and_no_others() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (views, outbox) = (Views::default(), Outbox::default());
    let streaming = Arc::new(AtomicBool::new(true));
    let ended = follow(&views, &outbox, dir.path(), 1, &streaming);
    let other = follow(&views, &outbox, dir.path(), 2, &streaming);
    streaming.store(false, Ordering::SeqCst);

    views.refresh(&ended.session);
    let d = ended.deltas.recv_timeout(NEVER).unwrap_or_else(|e| panic!("no delta for the ended turn's open: {e}"));
    assert_eq!(d.from, 1, "the stopped reply after the prompt: {d:?}");
    assert!(other.reads.try_recv().is_err() && other.deltas.try_recv().is_err(), "another session's open is left alone");
}

#[test]
fn a_turns_end_its_stop_an_exit_and_detached_works_end_end_a_stream() {
    let exit = HostExit { code: Some(0), stderr_tail: Vec::new(), closed: true, at_start: false, during_turn: false };
    assert!(ends_stream(&ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None }));
    assert!(ends_stream(&ChatEvent::Exit { exit }));
    assert!(ends_stream(&ChatEvent::Detached { active: false }));
    assert!(!ends_stream(&ChatEvent::Detached { active: true }));
    assert!(!ends_stream(&ChatEvent::Delta { message_id: "m".into(), index: 0, text: "x".into() }));
}
