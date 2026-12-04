//! The fake's store through the backend: meta's 3-way merge and rev, settings, lineage, global find, fork, delete,
//! a new session listed once its file has a turn, and the hooks' injected listings and file growth.

use ccm_core::Command;
use ccm_core::Event;
use ccm_core::fake::SESSION_IDS;
use ccm_core::fake::hooks::IDLE;
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::find::FindPage;
use ccm_domain::backend::meta::{MetaCommand, MetaDoc};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::TranscriptDelta;
use ccm_domain::{Provider, SessionId, SessionRow};

use super::{Fb, MAIN, data, sid};

fn meta(fb: &mut Fb, command: MetaCommand) -> (u64, MetaDoc) {
    fb.send(Command::Meta(command));
    let Event::Meta { rev, doc } = fb.until("the meta", |e| matches!(e, Event::Meta { .. })) else { panic!("not meta") };
    (rev, doc)
}

#[test]
fn meta_merges_a_stale_save_and_raises_its_rev_only_on_a_change() {
    let mut fb = Fb::new("inbox");
    let original = data("inbox").meta;
    assert_eq!(meta(&mut fb, MetaCommand::Load), (0, original.clone()));
    let (a, b) = (sid(0x102), sid(0x103));
    let alias = || MetaCommand::SetAlias { session: a.clone(), alias: Some("  Dark  ".into()) };
    let (rev, doc) = meta(&mut fb, alias());
    assert_eq!((rev, doc.sessions[a.as_str()].alias.as_deref()), (1, Some("Dark")));
    assert_eq!(meta(&mut fb, alias()).0, 1, "an unchanged document keeps its rev");
    let mut next = original.clone();
    next.sessions.entry(b.to_string()).or_default().note = Some("from a stale window".into());
    let (rev, doc) = meta(&mut fb, MetaCommand::Save { base: original, next });
    assert_eq!(rev, 2);
    assert_eq!(doc.sessions[a.as_str()].alias.as_deref(), Some("Dark"), "the other window's alias survives");
    assert_eq!(doc.sessions[b.as_str()].note.as_deref(), Some("from a stale window"));
}

#[test]
fn settings_save_clamped_and_load_back() {
    let mut fb = Fb::new("inbox");
    fb.send(Command::LoadSettings);
    assert_eq!(fb.until("settings", |e| matches!(e, Event::Settings(_))), Event::Settings(data("inbox").settings));
    let mut config = Config::default();
    config.typography.font_size = 99;
    fb.send(Command::SaveSettings(config.clone()));
    let saved = Event::Settings(config.clone().clamped());
    assert_eq!(fb.until("saved", |e| matches!(e, Event::Settings(_))), saved);
    fb.send(Command::LoadSettings);
    assert_eq!(fb.until("reloaded", |e| matches!(e, Event::Settings(_))), saved);
    let agy = |fb: &mut Fb| fb.until("where agy is", |e| matches!(e, Event::AgyProgram { .. }));
    assert_eq!(agy(&mut fb), Event::AgyProgram { found: Ok(ccm_core::fake::FAKE_AGY.to_owned()) }, "found in an install folder");
    config.sessions.agy.binary_path = "/nope/agy".into();
    fb.send(Command::SaveSettings(config));
    assert!(matches!(agy(&mut fb), Event::AgyProgram { found: Err(e) } if e.contains("/nope/agy is not an executable")));
}

fn find(fb: &mut Fb, query: &str, page: u32) -> FindPage {
    fb.send(Command::GlobalFind { query: query.into(), page });
    match fb.until("find", |e| matches!(e, Event::FindResults(_) | Event::FindRefused { .. })) {
        Event::FindResults(page) => page,
        other => panic!("{query:?}: {other:?}"),
    }
}

#[test]
fn the_list_comes_with_every_tool_its_sessions_called_most_used_first() {
    let mut fb = Fb::new("inbox");
    fb.send(Command::LoadSessions);
    let Event::Tools { tools } = fb.until("the tools", |e| matches!(e, Event::Tools { .. })) else { panic!("no tools") };
    assert!(!tools.is_empty(), "inbox's replies call tools");
    assert!(tools.windows(2).all(|w| w[0].1 >= w[1].1), "most used first: {tools:?}");
}

#[test]
fn global_find_filters_pages_and_refuses_a_malformed_query() {
    let mut fb = Fb::new("inbox");
    let cookie = find(&mut fb, "Cookie", 0);
    let [hit] = <[_; 1]>::try_from(cookie.hits).unwrap_or_else(|h| panic!("one hit, got {h:?}"));
    assert_eq!((hit.session, hit.role.as_str()), (sid(0x101), "assistant"));
    let matched: Vec<String> = hit.ranges.iter().map(|&(from, to)| hit.snippet[from as usize..to as usize].to_lowercase()).collect();
    assert!(!matched.is_empty() && matched.iter().all(|m| m == "cookie"), "{matched:?}");
    assert_eq!(hit.match_count as usize, matched.len(), "the one window holds every match of this short reply");
    assert!(find(&mut fb, "from:user cookie", 0).hits.is_empty());
    let docs = find(&mut fb, "tag:docs", 0);
    assert!(!docs.hits.is_empty() && docs.hits.iter().all(|h| h.session == sid(0x107)));
    assert_eq!(find(&mut fb, "tag:DOCS", 0).hits, docs.hits, "tags match without case, as the real store's selection does");
    let marks = find(&mut fb, "is:bookmarked", 0);
    let mut marked: Vec<&str> = marks.hits.iter().map(|h| h.message_uuid.as_str()).collect();
    marked.sort_unstable();
    let line = |ns: u32, n: u64| format!("{ns:08x}-0000-4000-8000-{n:012x}");
    assert_eq!(marked, [line(0x104, 2), line(0x10a, 1), line(0x10a, 4)].iter().map(String::as_str).collect::<Vec<_>>().as_slice());
    assert!(find(&mut fb, "provider:agy", 0).hits.iter().all(|h| [0x103, 0x105, 0x108, 0x10b].map(sid).contains(&h.session)));
    assert!(find(&mut fb, "  ", 0).hits.is_empty(), "an empty query walks nothing");
    fb.send(Command::GlobalFind { query: "from:nobody".into(), page: 0 });
    assert!(matches!(fb.until("refusal", |e| matches!(e, Event::FindRefused { .. })), Event::FindRefused { errors } if errors.len() == 1));

    let mut long = Fb::new("long-session");
    let (first, second) = (find(&mut long, "migration", 0), find(&mut long, "migration", 1));
    assert_eq!((first.hits.len(), first.truncated), (ccm_core::store::FIND_PAGE, true));
    assert!(second.hits.iter().all(|h| !first.hits.iter().any(|f| f.message_uuid == h.message_uuid)), "pages never overlap");
    assert!(find(&mut long, "tool:bash", 0).hits.iter().all(|h| h.role == "assistant"));
}

#[test]
fn a_fork_copies_up_to_its_cut_under_new_ids_and_joins_the_family() {
    let mut fb = Fb::new("lineage-family");
    let root = sid(0xc01);
    let cut = format!("{:08x}-0000-4000-8000-{:012x}", 0xc01, 4);
    fb.send(Command::Fork { session: root.clone(), at_message: cut.clone(), ask: 1 });
    let Event::Forked { from, ask, made: Ok(session) } = fb.until("the fork", |e| matches!(e, Event::Forked { .. })) else {
        panic!("no fork")
    };
    assert_eq!((from, ask), (root.clone(), 1));
    let Event::Sessions(rows) = fb.until("the list", |e| matches!(e, Event::Sessions(_))) else { panic!("no list") };
    let row = rows.iter().find(|r| r.id == session).unwrap_or_else(|| panic!("the fork is not listed"));
    assert_eq!((row.lineage.forked_from.as_ref(), row.lineage.forked_from_message.as_deref()), (Some(&root), Some(cut.as_str())));
    let (parent, copy) = (fb.open(1, &root, None).turns, fb.open(2, &session, None).turns);
    let at = parent.iter().position(|t| t.uuids.contains(&cut)).unwrap_or_else(|| panic!("no cut"));
    assert_eq!(copy.len(), at + 1);
    assert!(copy.iter().zip(&parent).all(|(c, p)| c.kind == p.kind && c.uuids.iter().all(|u| !p.uuids.contains(u))), "fresh ids");
    fb.send(Command::Lineage { session: session.clone() });
    let Event::Lineage { nodes, .. } = fb.until("lineage", |e| matches!(e, Event::Lineage { .. })) else { panic!("no lineage") };
    assert_eq!(nodes, ccm_domain::lineage::build_tree(&rows, &session));
    assert!(nodes.iter().any(|n| n.session == session && n.parent.as_ref() == Some(&root)));
    let answered = answers(&mut fb, &session);
    assert!(matches!(answered, ChatEvent::TurnEnded { ok: true, .. }), "the hosts know the fork: {answered:?}");
    fb.send(Command::Fork { session: root, at_message: "not-a-line".into(), ask: 2 });
    assert!(matches!(fb.until("the failure", |e| matches!(e, Event::Forked { .. })), Event::Forked { ask: 2, made: Err(_), .. }));
}

#[test]
fn delete_refuses_a_busy_session_and_closes_an_idle_host_first() {
    let mut fb = Fb::new("inbox");
    let (running, idle, unknown) = (sid(0x101), sid(0x102), sid(0xfff));
    fb.send(Command::Delete { sessions: vec![running.clone(), idle.clone(), unknown.clone()] });
    let Event::Deleted { sessions, refused, .. } = fb.until("deleted", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!(sessions, std::slice::from_ref(&idle));
    assert_eq!(refused.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>(), [running, unknown]);
    assert!(!fb.rows().iter().any(|r| r.id == idle));

    let mut fb = Fb::new("error-states");
    let hosted = sid(0x901);
    assert!(fb.activity().iter().any(|a| a.session == hosted), "its failed turn left the host live and idle");
    fb.send(Command::Delete { sessions: vec![hosted.clone()] });
    assert!(
        matches!(fb.until("deleted", |e| matches!(e, Event::Deleted { .. })), Event::Deleted { sessions, .. } if sessions == [hosted.clone()])
    );
    // The CLI ends off the backend's thread, so its exit may land on either side of `Deleted`.
    let closed = |e: &ChatEvent| matches!(e, ChatEvent::Exit { exit } if exit.closed);
    if !fb.chats(&hosted).iter().any(closed) {
        fb.chat_until(&hosted, "the close", closed);
    }
}

#[test]
fn a_new_session_is_listed_once_its_file_has_a_turn() {
    let mut fb = Fb::new("empty");
    fb.send(Command::WindowOpened { key: MAIN.into(), window_number: None });
    fb.send(Command::NewSession { provider: Provider::Agy, cwd: "/fake/code/new-app".into() });
    let Event::SessionCreated { session, .. } = fb.until("minted", |e| matches!(e, Event::SessionCreated { .. })) else { panic!() };
    assert!(fb.open(1, &session, None).turns.is_empty());
    fb.prompt(&session, "Scaffold the new app.");
    assert_eq!(fb.settle(&session), IDLE);
    let Event::Sessions(rows) = fb.until("listed", |e| matches!(e, Event::Sessions(r) if !r.is_empty())) else { panic!() };
    let row = rows.iter().find(|r| r.id == session).unwrap_or_else(|| panic!("not listed"));
    assert_eq!((row.title.as_str(), row.project.as_str(), row.provider), ("Scaffold the new app.", "new-app", Provider::Agy));
    assert_eq!(fb.open(2, &session, None).turns.len(), 2, "the prompt's step and the reply");
}

#[test]
fn the_hooks_list_sessions_and_grow_files_and_zed_opens_nothing() {
    let mut fb = Fb::new("inbox");
    let template = data("inbox").rows[0].clone();
    let id = SessionId::new("77777777-7777-4777-8777-777777777777").unwrap_or_else(|e| panic!("{e}"));
    fb.hooks.inject_sessions(vec![SessionRow { id: id.clone(), title: "Injected".into(), mtime_ms: i64::MAX, ..template }]);
    let Event::Sessions(rows) =
        fb.until("the injected row", |e| matches!(e, Event::Sessions(r) if r.iter().any(|r| r.title == "Injected")))
    else {
        panic!()
    };
    assert_eq!(rows[0].id, id, "newest first");
    let answered = answers(&mut fb, &id);
    assert!(matches!(answered, ChatEvent::TurnEnded { ok: true, .. }), "the hosts know an injected row: {answered:?}");
    let s = sid(0x102);
    let turns = fb.open(1, &s, None).turns;
    let mut appended = turns[0].clone();
    appended.uuid = "88888888-8888-4888-8888-888888888888".into();
    appended.uuids = vec![appended.uuid.clone()];
    let from = u32::try_from(turns.len()).unwrap_or(u32::MAX);
    fb.hooks.inject_delta(&s, &TranscriptDelta { from, turns: vec![appended.clone()], ..TranscriptDelta::default() });
    let Event::TranscriptDelta { delta, .. } = fb.until("the delta", |e| matches!(e, Event::TranscriptDelta { view: 1, .. })) else {
        panic!()
    };
    assert_eq!((delta.from as usize, delta.turns), (turns.len(), vec![appended]));
    fb.send(Command::OpenInZed { dir: "/fake/code/web-app".into() });
    assert_eq!(fb.backend.zed_opens(), ["/fake/code/web-app"]);
}

/// Sends `session` a prompt from the scenario's window: how its turn ends, or the refusal.
fn answers(fb: &mut Fb, session: &SessionId) -> ChatEvent {
    fb.send(Command::WindowOpened { key: MAIN.into(), window_number: None });
    fb.prompt(session, "Say something.");
    fb.chat_until(session, "an answer", |e| matches!(e, ChatEvent::TurnEnded { .. } | ChatEvent::Refused { .. })).event
}

#[test]
fn a_turn_lifts_its_row_and_reaches_only_the_views_still_open() {
    let mut fb = Fb::new("idle");
    let s = SessionId::new(SESSION_IDS[2]).unwrap_or_else(|e| panic!("{e}"));
    assert_ne!(fb.rows()[0].id, s, "the last row to start with");
    fb.open(1, &s, None);
    fb.open(2, &s, None);
    fb.send(Command::CloseTranscript { view: 1 });
    fb.send(Command::WindowOpened { key: MAIN.into(), window_number: None });
    fb.prompt(&s, "Profile it again.");
    assert_eq!(fb.settle(&s), IDLE);
    let deltas =
        |seen: &[Event], view: u64| seen.iter().filter(|e| matches!(e, Event::TranscriptDelta { view: v, .. } if *v == view)).count();
    assert_eq!((deltas(&fb.seen, 1), deltas(&fb.seen, 2) > 0), (0, true), "a closed view is no longer followed");
    let rows = fb.rows();
    assert_eq!((&rows[0].id, rows[0].latest_prompt.as_deref()), (&s, Some("Profile it again.")), "the file's growth lifts its row");
    let unknown = sid(0xfff);
    fb.send(Command::OpenTranscript { view: 3, session: unknown, branch: None });
    let failed = fb.until("the failure", |e| matches!(e, Event::Failed { .. } | Event::Transcript { view: 3, .. }));
    assert!(matches!(&failed, Event::Failed { what, .. } if what == "open transcript"), "{failed:?}");
}

#[test]
fn message_previews_answer_in_the_order_asked_and_leave_out_what_no_turn_holds() {
    let mut fb = Fb::new("inbox");
    let session = sid(0x104);
    let turns = data("inbox").transcripts[&session].turns.clone();
    let (Some(asked), Some(reply)) = (turns.first(), turns.last()) else { panic!("0x104 has turns") };
    // A line inside the reply (its tool call's) previews the whole turn, by its text.
    let inside = reply.uuids[1].clone();
    let messages = vec![inside.clone(), "00000000-0000-4000-8000-00000000dead".into(), asked.uuid.clone()];
    fb.send(Command::MessagePreviews { session: session.clone(), messages });
    let Event::MessagePreviews { session: answered, previews } = fb.until("the previews", |e| matches!(e, Event::MessagePreviews { .. }))
    else {
        panic!("not previews")
    };
    assert_eq!(answered, session);
    let seen: Vec<(&str, Option<&str>, &str, bool)> =
        previews.iter().map(|p| (p.message_uuid.as_str(), p.role.as_deref(), p.text.as_str(), p.at_ms.is_some())).collect();
    assert_eq!(
        seen,
        [
            (inside.as_str(), Some("assistant"), "The hot path is discover().", true),
            (asked.uuid.as_str(), Some("user"), "Profile discovery.", true)
        ]
    );
}

#[test]
fn an_image_the_scenario_holds_reads_and_any_other_is_not_found() {
    let mut fb = Fb::new("cards");
    for (path, found) in [("/fake/shots/after.png", true), ("/fake/shots/gone.png", false)] {
        fb.send(Command::ReadImage { path: path.into() });
        let Event::ImageRead { path: read_path, read } = fb.until("the image", |e| matches!(e, Event::ImageRead { .. })) else {
            panic!("no image")
        };
        assert_eq!(read_path, path);
        assert_eq!(read.is_ok(), found, "{path}: {read:?}");
    }
}
