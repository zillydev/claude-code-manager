//! Every command that is not a chat's, answered with its events: transcripts and branches, find, meta, fork, lineage,
//! delete, settings, Zed, windows and links, and the failures each names.

use std::path::PathBuf;

use ccm_core::claude::SKIP_PERMISSIONS_ENV;
use ccm_core::persist::ConfigStore;
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::meta::MetaCommand;
use ccm_domain::lineage::LineageEdge;
use ccm_domain::{Command, Event, Provider, SessionId};
use claude_code_manager_core::store::agy::testkit::Fixture;

use super::{Dirs, Rig, failed};
use crate::cli::{path, script};
use crate::store::{RICH, RICH_ID, u, write_session};
use crate::{MAIN, ended, sid};

fn rich() -> Rig {
    let mut rig = Rig::with(|dirs, _| drop(write_session(&dirs.claude, "-work-app", RICH_ID, RICH)));
    rig.send(Command::LoadSessions);
    rig.sessions_until("the rich session", |rows| rows.iter().any(|r| r.id.as_str() == RICH_ID));
    rig
}

#[test]
fn the_list_comes_with_every_tool_its_sessions_called() {
    let mut rig = rich();
    let Event::Tools { tools } = rig.until("the tools", |e| matches!(e, Event::Tools { .. })) else { panic!() };
    assert_eq!(tools, [("Bash".to_owned(), 1)]);
}

#[test]
fn a_transcript_opens_live_or_on_a_rewound_branch_and_an_unknown_one_fails() {
    let mut rig = rich();
    rig.send(Command::OpenTranscript { view: 1, session: sid(RICH_ID), branch: None });
    let Event::Transcript { view: 1, transcript } = rig.until("the live render", |e| matches!(e, Event::Transcript { view: 1, .. })) else {
        panic!()
    };
    assert_eq!((transcript.session.as_str(), transcript.branch.as_deref()), (RICH_ID, None));
    assert!(!transcript.turns.is_empty());
    rig.send(Command::OpenTranscript { view: 2, session: sid(RICH_ID), branch: Some(u(7)) });
    let Event::Transcript { transcript, .. } = rig.until("the branch", |e| matches!(e, Event::Transcript { view: 2, .. })) else {
        panic!()
    };
    assert_eq!(transcript.branch, Some(u(7)), "a rewound branch is read-only");
    rig.send(Command::CloseTranscript { view: 1 });
    rig.send(Command::OpenTranscript { view: 3, session: sid("99999999-9999-4999-8999-999999999999"), branch: None });
    rig.until("view 3's failed open", |e| matches!(e, Event::TranscriptFailed { view: 3, .. }));
}

#[test]
fn find_runs_a_parsed_query_narrowed_by_tags_and_refuses_a_malformed_one() {
    let mut rig = rich();
    rig.send(Command::GlobalFind { query: "run the TESTS".into(), page: 0 });
    let Event::FindResults(page) = rig.until("the hits", |e| matches!(e, Event::FindResults(_))) else { panic!() };
    assert_eq!((page.query.as_str(), page.page), ("run the TESTS", 0));
    assert!(page.hits.iter().any(|h| h.session.as_str() == RICH_ID && h.message_uuid == u(1)), "{page:#?}");

    rig.send(Command::GlobalFind { query: "tag:infra run".into(), page: 0 });
    let Event::FindResults(page) = rig.until("no tagged hits", |e| matches!(e, Event::FindResults(_))) else { panic!() };
    assert!(page.hits.is_empty(), "no session carries the tag yet");
    rig.send(Command::Meta(MetaCommand::SetTags { session: sid(RICH_ID), tags: vec!["Infra".into()] }));
    rig.send(Command::GlobalFind { query: "tag:infra run".into(), page: 0 });
    let Event::FindResults(page) = rig.until("the tagged hits", |e| matches!(e, Event::FindResults(_))) else { panic!() };
    assert!(!page.hits.is_empty() && page.hits.iter().all(|h| h.session.as_str() == RICH_ID));

    rig.send(Command::GlobalFind { query: "from:robot run".into(), page: 0 });
    let Event::FindRefused { errors } = rig.until("the refusal", |e| matches!(e, Event::FindRefused { .. })) else { panic!() };
    assert_eq!(errors.len(), 1, "{errors:?}");
    rig.send(Command::GlobalFind { query: "   ".into(), page: 0 });
    let Event::FindResults(page) = rig.until("an empty page", |e| matches!(e, Event::FindResults(_))) else { panic!() };
    assert!(page.hits.is_empty());
}

#[test]
fn meta_answers_with_the_stored_document_and_its_rev() {
    let mut rig = Rig::new();
    rig.send(Command::Meta(MetaCommand::Load));
    let Event::Meta { rev, doc } = rig.until("the stored meta", |e| matches!(e, Event::Meta { .. })) else { panic!() };
    assert!(doc.sessions.is_empty());
    rig.send(Command::Meta(MetaCommand::SetAlias { session: sid(RICH_ID), alias: Some(" Tests ".into()) }));
    let Event::Meta { rev: next, doc } = rig.until("the alias", |e| matches!(e, Event::Meta { .. })) else { panic!() };
    assert!(next > rev);
    assert_eq!(doc.sessions.get(RICH_ID).and_then(|m| m.alias.as_deref()), Some("Tests"));
    let mut edited = doc.clone();
    edited.sessions.entry(RICH_ID.to_owned()).or_default().note = Some("a note".into());
    rig.send(Command::Meta(MetaCommand::Save { base: doc, next: edited }));
    let Event::Meta { doc, .. } = rig.until("the merged save", |e| matches!(e, Event::Meta { .. })) else { panic!() };
    let meta = doc.sessions.get(RICH_ID).cloned().unwrap_or_default();
    assert_eq!((meta.alias.as_deref(), meta.note.as_deref()), (Some("Tests"), Some("a note")));
}

#[test]
fn a_fork_is_listed_before_it_is_answered_and_joins_the_lineage() {
    let mut rig = rich();
    rig.send(Command::Fork { session: sid(RICH_ID), at_message: u(5), ask: 7 });
    let Event::Forked { from, ask, made: Ok(session) } = rig.until("the fork", |e| matches!(e, Event::Forked { .. })) else { panic!() };
    assert_eq!((from.as_str(), ask), (RICH_ID, 7));
    let listed = rig.seen.iter().any(|e| matches!(e, Event::Sessions(rows) if rows.iter().any(|r| r.id == session)));
    assert!(listed, "the copy is listed before the window hears of it");
    rig.send(Command::Lineage { session: session.clone() });
    let Event::Lineage { nodes, .. } = rig.until("the tree", |e| matches!(e, Event::Lineage { .. })) else { panic!() };
    let tree: Vec<(&str, LineageEdge, u32)> = nodes.iter().map(|n| (n.session.as_str(), n.edge, n.depth)).collect();
    assert_eq!(tree, [(RICH_ID, LineageEdge::Root, 0), (session.as_str(), LineageEdge::Forked, 1)]);
    rig.send(Command::Fork { session: sid(RICH_ID), at_message: "not-a-uuid".into(), ask: 8 });
    rig.until("the failed fork", |e| matches!(e, Event::Forked { ask: 8, made: Err(_), .. }));
}

/// The copy is this backend's, so a fork made in any window or by `ccm session fork` has its source's tags, and by the time
/// its window hears of it.
#[test]
fn a_fork_takes_its_sources_tags_and_none_of_its_alias_or_note() {
    let mut rig = rich();
    let alias = Some("mine".to_owned());
    rig.send(Command::Meta(MetaCommand::SetAlias { session: sid(RICH_ID), alias }));
    rig.send(Command::Meta(MetaCommand::SetNote { session: sid(RICH_ID), note: Some("keep".into()) }));
    rig.send(Command::Meta(MetaCommand::SetTags { session: sid(RICH_ID), tags: vec!["Infra".into(), "wip".into()] }));
    rig.send(Command::Fork { session: sid(RICH_ID), at_message: u(5), ask: 1 });
    let Event::Forked { made: Ok(session), .. } = rig.until("the fork", |e| matches!(e, Event::Forked { .. })) else { panic!() };
    let doc = rig.seen.iter().rev().find_map(|e| if let Event::Meta { doc, .. } = e { Some(doc.clone()) } else { None });
    let doc = doc.unwrap_or_else(|| panic!("no meta"));
    let meta = &doc.sessions[session.as_str()];
    assert_eq!((&meta.tags[..], &meta.alias, &meta.note), (&["Infra".to_owned(), "wip".to_owned()][..], &None, &None));
}

#[test]
fn delete_trashes_claude_removes_agy_with_its_meta_and_refuses_the_unknown() {
    let cid = uuid::Uuid::new_v4();
    let mut rig = Rig::with(|dirs, config| {
        write_session(&dirs.claude, "-work-app", RICH_ID, RICH);
        let mut session = Fixture::new(&config.agy_root, cid, "/work/app");
        session.user("one").planner("first", &[]);
        session.write();
    });
    let agy = sid(&cid.to_string());
    let parents = ccm_core::persist::ParentsStore::new(rig.dirs().config.join("spawn-parents.json"));
    parents.record_many([(RICH_ID, "root"), (agy.as_str(), RICH_ID), ("survivor", agy.as_str())]).unwrap();
    rig.send(Command::LoadSessions);
    rig.sessions_until("both sessions", |rows| rows.len() == 2 && rows.iter().any(|r| r.id == agy && r.provider == Provider::Agy));
    for session in [sid(RICH_ID), agy.clone()] {
        rig.send(Command::Meta(MetaCommand::SetNote { session, note: Some("keep?".into()) }));
    }
    let stranger = sid("99999999-9999-4999-8999-999999999999");
    let deleting = rig.mark();
    rig.send(Command::Delete { sessions: vec![sid(RICH_ID), agy.clone(), stranger.clone()] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!(sessions, [sid(RICH_ID), agy.clone()]);
    assert_eq!(parents.load().unwrap(), [(RICH_ID.into(), "root".into()), ("survivor".into(), agy.to_string())].into());
    assert_eq!(refused.iter().map(|(s, _)| s).collect::<Vec<_>>(), [&stranger]);
    let meta = rig.seen.iter().rev().find_map(|e| if let Event::Meta { doc, .. } = e { Some(doc.clone()) } else { None });
    let meta = meta.unwrap_or_else(|| panic!("no meta"));
    assert!(meta.sessions.contains_key(RICH_ID) && !meta.sessions.contains_key(agy.as_str()), "only Agy's meta goes: {meta:?}");
    assert!(rig.dirs().claude.join(".trash/claude-code-manager").is_dir(), "Claude's went to the root's trash");
    // The poller's pass can list the trashed files before the worker sends `Deleted`, and then the worker's own pass has
    // nothing new to send.
    rig.rewind(deleting);
    rig.sessions_until("an empty list", <[_]>::is_empty);
}

#[test]
fn the_backend_names_its_config_folder_and_status_file() {
    let rig = Rig::new();
    let paths = rig.backend.paths();
    assert_eq!(paths.config_dir, rig.dirs().config);
    assert_eq!(paths.status_file, rig.dirs().config.join("session-status.json"), "a release build's own status file");
    let dev = Rig::with(|_, config| config.dev_build = true);
    let paths = dev.backend.paths();
    assert_eq!(paths.status_file, dev.dirs().config.join("session-status.dev.json"));
}

#[test]
fn settings_reach_every_window_and_the_next_cli_start() {
    let mut rig = Rig::new();
    rig.send(Command::LoadSettings);
    let Event::Settings(config) = rig.until("the settings", |e| matches!(e, Event::Settings(_))) else { panic!() };
    assert!(config.sessions.agy.binary_path.ends_with("bin/agy"), "the file the rig wrote");
    let program = |provider| move |e: &Event| matches!(e, Event::Program { provider: p, .. } if *p == provider);
    let Event::Program { found, .. } = rig.until("where agy is", program(Provider::Agy)) else { panic!() };
    assert_eq!(found, Ok(config.sessions.agy.binary_path.clone()), "the explicit binary resolves to itself");
    let Event::Program { found, .. } = rig.until("where codex is", program(Provider::Codex)) else { panic!() };
    assert_eq!(found, Ok(config.sessions.codex.binary_path.clone()));
    let mut next = config.clone();
    next.theme = "light".into();
    next.typography.font_size = 99;
    rig.send(Command::SaveSettings(next));
    let Event::Settings(saved) = rig.until("the saved settings", |e| matches!(e, Event::Settings(_))) else { panic!() };
    assert_eq!((saved.theme.as_str(), saved.typography.font_size), ("light", 18), "stored clamped");
    assert_eq!(ConfigStore::new(rig.dirs().config.join("config.json")).load(), saved);

    let mut moved = saved;
    moved.sessions.agy.binary_path = "~/gone/agy".into();
    rig.send(Command::SaveSettings(moved));
    rig.until("the moved binary", |e| matches!(e, Event::Settings(c) if c.sessions.agy.binary_path == "~/gone/agy"));
    let gone = rig.dir.join("gone/agy").display().to_string();
    let Event::Program { found, .. } = rig.until("the moved agy", program(Provider::Agy)) else { panic!() };
    assert!(found.as_ref().is_err_and(|e| e.contains(&format!("{gone} is not an executable"))), "{found:?}");
    rig.window(MAIN);
    let s = rig.new_session(Provider::Agy);
    rig.prompt(&s, "hello");
    let exit = rig.chat_until(&s, "the failed start", |e| matches!(e, ChatEvent::Exit { exit } if exit.at_start));
    let ChatEvent::Exit { exit } = exit.event else { panic!() };
    assert!(exit.stderr_tail.iter().any(|l| l.contains(&format!("{gone} is not an executable"))), "the next start used it: {exit:?}");
}

/// `bin/<name>` behind `bin/<name>-logged`, which first appends to `bin/<name>.env` what `SKIP_PERMISSIONS_ENV` was and its arguments.
fn logged(dirs: &Dirs, name: &str) -> PathBuf {
    let (inner, log) = (dirs.bin.join(name), dirs.bin.join(format!("{name}.env")));
    let body = format!("echo \"${{{SKIP_PERMISSIONS_ENV}-unset}}|$*\" >> '{}'\nexec '{}' \"$@\"", log.display(), inner.display());
    script(&dirs.bin.join(format!("{name}-logged")), &body)
}

/// What `SKIP_PERMISSIONS_ENV` was at each start of `bin/<name>` whose arguments `matches`.
fn bypass_seen(rig: &Rig, name: &str, matches: impl Fn(&str) -> bool) -> Vec<String> {
    let log = std::fs::read_to_string(rig.dirs().bin.join(format!("{name}.env"))).unwrap_or_default();
    log.lines().filter_map(|l| l.split_once('|')).filter(|(_, args)| matches(args)).map(|(seen, _)| seen.to_owned()).collect()
}

fn save_bypass(rig: &mut Rig, on: bool) {
    let mut config = ConfigStore::new(rig.dirs().config.join("config.json")).load();
    config.sessions.even_more_dangerously_skip_permissions = on;
    rig.send(Command::SaveSettings(config));
    rig.until("the saved bypass", |e| matches!(e, Event::Settings(c) if c.sessions.even_more_dangerously_skip_permissions == on));
}

/// What `SKIP_PERMISSIONS_ENV` was for a new Claude session's host, through one turn.
fn claude_host(rig: &mut Rig) -> Vec<String> {
    let s: SessionId = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hello");
    rig.chat_until(&s, "the turn's end", ended);
    bypass_seen(rig, "claude", |args| args.contains(s.as_str()))
}

#[test]
fn the_claude_bypass_setting_reaches_claude_hosts_from_startup_and_each_save_and_never_agy() {
    // Off adds nothing, so a host then sees what the app inherited, as a terminal launch keeps it.
    let inherited = std::env::var(SKIP_PERMISSIONS_ENV).unwrap_or_else(|_| "unset".into());
    let mut rig = Rig::with(|dirs, config| {
        let store = ConfigStore::new(dirs.config.join("config.json"));
        let mut settings = store.load();
        settings.sessions.even_more_dangerously_skip_permissions = true;
        settings.sessions.agy.binary_path = path(&logged(dirs, "agy"));
        store.save(settings).unwrap_or_else(|e| panic!("{e}"));
        config.claude_binary = Some(logged(dirs, "claude"));
    });
    rig.window(MAIN);
    assert_eq!(claude_host(&mut rig), ["1"], "on in the settings the app started with");
    save_bypass(&mut rig, false);
    assert_eq!(claude_host(&mut rig), [inherited.as_str()], "turned off");
    save_bypass(&mut rig, true);
    assert_eq!(claude_host(&mut rig), ["1"], "turned back on");

    let agy = rig.new_session(Provider::Agy);
    rig.prompt(&agy, "hello agy");
    let Event::SessionRekeyed { to, .. } = rig.until("agy's id", |e| matches!(e, Event::SessionRekeyed { from, .. } if *from == agy))
    else {
        panic!()
    };
    rig.chat_until(&to, "agy's turn", ended);
    let agy = bypass_seen(&rig, "agy", |_| true);
    assert!(!agy.is_empty() && agy.iter().all(|seen| seen == "unset"), "agy never sees Claude's bypass: {agy:?}");
}

#[test]
fn zed_opens_through_the_opener_and_a_gone_folder_fails() {
    let mut rig = Rig::new();
    let work = rig.dirs().work.display().to_string();
    rig.send(Command::OpenInZed { dir: work.clone() });
    rig.send(Command::OpenInZed { dir: format!("{work}/gone") });
    rig.until("the failed open", |e| failed(e, "open in zed"));
    assert_eq!(rig.opener.effects(), [("zed".to_owned(), work)]);
}

#[test]
fn windows_route_links_and_new_sessions_are_minted() {
    let mut rig = rich();
    rig.window(MAIN);
    rig.send(Command::WindowShows { key: MAIN.into(), session: Some(sid(RICH_ID)) });
    rig.send(Command::OpenUrl { url: format!("claude-code-manager://session/{RICH_ID}") });
    rig.until("the link", |e| matches!(e, Event::OpenSession { window: Some(w), session } if w == MAIN && session.as_str() == RICH_ID));
    rig.send(Command::OpenUrl { url: "https://example.com".into() });
    rig.until("the refused link", |e| matches!(e, Event::LinkRefused { url, .. } if url == "https://example.com"));
    rig.send(Command::WindowFocused { key: MAIN.into() });
    let work = rig.dirs().work.display().to_string();
    rig.send(Command::NewSession { cwd: work.clone(), ask: 1 });
    rig.until("the new session", |e| matches!(e, Event::SessionCreated { cwd, .. } if *cwd == work));
    rig.send(Command::WindowClosed { key: MAIN.into() });
}

#[test]
fn message_previews_read_the_file_in_the_order_asked_and_an_unlisted_session_fails() {
    let mut rig = rich();
    let messages = vec![u(5), "not-a-uuid".into(), u(1)];
    rig.send(Command::MessagePreviews { session: sid(RICH_ID), messages });
    let Event::MessagePreviews { session, previews } = rig.until("the previews", |e| matches!(e, Event::MessagePreviews { .. })) else {
        panic!()
    };
    assert_eq!(session.as_str(), RICH_ID);
    let asked: Vec<&str> = previews.iter().map(|p| p.message_uuid.as_str()).collect();
    assert_eq!(asked, [u(5), u(1)], "{previews:#?}");
    assert!(previews.iter().all(|p| !p.text.is_empty() && p.at_ms.is_some() && p.text.chars().count() <= 60), "{previews:#?}");
    rig.send(Command::MessagePreviews { session: sid("99999999-9999-4999-8999-999999999999"), messages: vec![u(1)] });
    rig.until("the failed previews", |e| failed(e, "message previews"));
}

#[test]
fn an_image_file_reads_by_path_or_from_home_and_a_missing_one_says_why() {
    let mut rig = Rig::new();
    let shot = rig.dirs().work.join("shot.png");
    std::fs::write(&shot, b"\x89PNG data").unwrap_or_else(|e| panic!("{e}"));
    for path in [shot.display().to_string(), "~/work/shot.png".to_owned()] {
        rig.send(Command::ReadImage { path: path.clone() });
        let Event::ImageRead { read, .. } = rig.until("the image", |e| matches!(e, Event::ImageRead { path: p, .. } if *p == path)) else {
            panic!()
        };
        let image = read.unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!((image.media_type.as_str(), image.base64.as_str()), ("image/png", "iVBORyBkYXRh"));
    }
    rig.send(Command::ReadImage { path: "/nowhere/gone.png".into() });
    let gone = rig.until("the missing one", |e| matches!(e, Event::ImageRead { path, .. } if path == "/nowhere/gone.png"));
    assert!(matches!(gone, Event::ImageRead { read: Err(why), .. } if why == "not_found"));
}

#[test]
fn a_turn_image_pins_per_turn_survives_overwrite_and_deletion_and_prunes_on_delete() {
    use ccm_domain::backend::transcript::{ImageSource, TurnImageKey};
    let mut rig = rich();
    let shot = rig.dirs().work.join("shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nv1").unwrap_or_else(|e| panic!("{e}"));
    let session = sid(RICH_ID);
    let k1 = TurnImageKey { session: session.clone(), turn: "t1".into(), block: 0, path: shot.display().to_string() };
    let k2 = TurnImageKey { session: session.clone(), turn: "t2".into(), block: 0, path: shot.display().to_string() };

    let read = |rig: &mut Rig, key: &TurnImageKey| {
        rig.send(Command::ReadTurnImage { key: key.clone() });
        let Event::TurnImageRead { read, .. } = rig.until("turn image", |e| matches!(e, Event::TurnImageRead { key: k, .. } if k == key))
        else {
            panic!()
        };
        read.unwrap_or_else(|e| panic!("{key:?}: {e}"))
    };

    let first = read(&mut rig, &k1);
    assert_eq!(first.source, ImageSource::Live);

    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nv2-updated").unwrap_or_else(|e| panic!("{e}"));
    let second = read(&mut rig, &k2);
    assert_eq!(second.source, ImageSource::Live);
    assert_ne!(second.image.base64, first.image.base64);

    let earlier = read(&mut rig, &k1);
    assert_eq!(earlier.image.base64, first.image.base64, "turn 1 keeps v1 after overwrite");
    assert_eq!(earlier.source, ImageSource::Snapshot);

    std::fs::remove_file(&shot).unwrap_or_else(|e| panic!("{e}"));
    let gone1 = read(&mut rig, &k1);
    let gone2 = read(&mut rig, &k2);
    assert_eq!((gone1.image.base64, gone1.source), (first.image.base64, ImageSource::Archived));
    assert_eq!((gone2.image.base64, gone2.source), (second.image.base64, ImageSource::Archived));

    let blobs_dir = rig.dirs().config.join("media/blobs");
    assert_eq!(std::fs::read_dir(&blobs_dir).unwrap_or_else(|e| panic!("{e}")).count(), 2);

    rig.send(Command::Delete { sessions: vec![session] });
    rig.until("deleted", |e| matches!(e, Event::Deleted { sessions, .. } if sessions.len() == 1));
    assert_eq!(std::fs::read_dir(&blobs_dir).unwrap_or_else(|e| panic!("{e}")).count(), 0, "blobs pruned on delete");
}

#[test]
fn a_spawn_parent_change_alone_republishes_the_cached_catalog() {
    let mut rig = rich();
    let path = rig.dirs().config.join("spawn-parents.json");
    let store = ccm_core::persist::ParentsStore::new(&path);
    for parent in ["first", "other"] {
        store.record(RICH_ID, parent).unwrap();
        rig.backend.poll_now();
        rig.sessions_until("the new parent", |rows| rows.iter().any(|r| r.id.as_str() == RICH_ID && r.spawned_by == Some(sid(parent))));
    }
    std::fs::remove_file(path).unwrap();
    rig.backend.poll_now();
    rig.sessions_until("the removed parent", |rows| rows.iter().any(|r| r.id.as_str() == RICH_ID && r.spawned_by.is_none()));
}
