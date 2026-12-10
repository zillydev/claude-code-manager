//! Regenerate title on the installed CLI: once a Claude session has a turn and the `ai-title` its host asked for,
//! `RegenerateTitle` names it again through a hostless `claude -p --no-session-persistence` (`generate_session_title`,
//! `persist: false`), which answers a fresh title, writes no session file and leaves the session's own file as it was.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ccm_core::timing;
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::{Command, Event, Provider};

use crate::rig::Rig;

/// Every file under `dir` and its bytes.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return BTreeMap::new() };
    let mut out = BTreeMap::new();
    for p in entries.filter_map(Result::ok).map(|e| e.path()) {
        if p.is_dir() {
            out.extend(files(&p));
        } else if let Ok(bytes) = std::fs::read(&p) {
            out.insert(p, bytes);
        }
    }
    out
}

pub fn regenerated_by_a_hostless_claude() {
    let mut rig = Rig::new("regenerate title", Provider::Claude);
    let from = rig.mark();
    let own = rig.prompt("We are migrating the billing tables from MySQL to Postgres. Reply in one sentence: what is the first step?");
    let end = rig.turn_end(from);
    assert!(end.ok, "the turn failed: {:#?}", rig.chats(from));
    let titled = timing::poll_until(Duration::from_secs(20), || {
        rig.drain();
        rig.ai_title().is_some_and(|t| !t.trim().is_empty())
    });
    assert!(titled, "the host's own ai-title never landed in {:?}", rig.session_files());
    rig.note_group();
    let projects = rig.claude_dir.join("projects");
    let before = files(&projects);

    let session = rig.session();
    let (asked, sent) = (rig.mark(), std::time::Instant::now());
    rig.send(Command::RegenerateTitle { session: session.clone(), ask: 7, automatic: false });
    let at = rig.wait(asked, "the regenerated title", |e| matches!(e, Event::TitleRegenerated { ask: 7, .. }));
    let Event::TitleRegenerated { title, .. } = rig.seen[at].clone() else { panic!("not a TitleRegenerated") };
    let title = title.unwrap_or_else(|why| panic!("no title: {why:?} ({})", why.why()));
    assert!(!title.trim().is_empty() && title.chars().count() <= 100, "{title:?}");
    eprintln!("live: claude regenerated {:?} as {title:?} in {:?}", rig.ai_title(), rig.seen_at[at] - sent);

    // Its own prompt's lifecycle can still finish after the turn ended; any other prompt would be a request to the host.
    let other = |env: &&ccm_domain::backend::ChatEnvelope| matches!(&env.event, ChatEvent::Prompt { prompt, .. } if *prompt != own);
    let hosted: Vec<_> = rig.chats(asked).into_iter().filter(|env| env.session == session).filter(other).collect();
    assert!(hosted.is_empty(), "the session's host was sent nothing: {hosted:#?}");
    assert!(files(&projects) == before, "no session file was written or changed under {}", projects.display());
    rig.finish();
}
