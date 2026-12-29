//! Chat through `RealBackend` on replayed CLIs: a turn end to end on each provider and on a listed session it resumes, a
//! new Claude session listed by the title Claude wrote for it, a resumed untitled one asking with its file's first prompt,
//! a delete refused while a turn runs, the quit ending every CLI's group while handing back the prompt it never read, and
//! a listed Agy session whose database went refused instead of carried on as a new conversation.

use ccm_core::persist::{ComposerStore, PendingStore, ReturnedStore};
use ccm_core::process::wait_group_gone;
use ccm_core::real::{BUSY, agy_store};
use ccm_domain::backend::chat::{ChatEvent, PromptStage, returned_texts};
use ccm_domain::{CloseDecision, Command, Event, Provider, SessionState};

use claude_code_manager_core::store::agy::testkit::{Fixture, SummaryFixture, write_summaries};
use claude_code_manager_core::store::paths::encode_project_dir;

use super::{Rig, claude, turn_lines};
use crate::cli::{asked, logged_until, path};
use crate::store::{RICH, RICH_ID, write_session};
use crate::{MAIN, NEVER, ended, sid};

const RESULT: &str = "\"type\":\"result\"";
const FLAKY: &str = "Fix the flaky login test in auth_test.rs";

/// `lines` in a file of the rig's, for a replay's `--append`.
fn companion(dir: &std::path::Path, name: &str, lines: &str) -> String {
    let file = dir.join(name);
    std::fs::write(&file, lines).unwrap_or_else(|e| panic!("{e}"));
    path(&file)
}

/// The `ai-title` line Claude writes once asked, under `turn-reply`'s recorded session id.
fn ai_title(title: &str) -> String {
    let recorded = crate::claude::recording("turn-reply").session();
    format!("{}\n", serde_json::json!({ "type": "ai-title", "aiTitle": title, "sessionId": recorded.as_str() }))
}

#[test]
fn a_claude_prompt_is_answered_and_its_turn_ends() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hello there");
    rig.chat_until(&s, "the turn's end", ended);
    assert!(rig.streamed(&s).ends_with("`wc -l` reports 3 lines."));
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER), "no member of the CLI's group outlives the quit");
}

#[test]
fn a_new_claude_session_goes_by_the_title_claude_writes_for_it() {
    // The turn's lines land as it ends, the title after it, as Claude writes them.
    let mut rig = Rig::with(|dirs, config| {
        let turn = companion(&dirs.bin, "turn.jsonl", &turn_lines(FLAKY, "Fixed."));
        let title = companion(&dirs.bin, "title.jsonl", &ai_title("Flaky login test"));
        let log = path(&dirs.bin.join("stdin.jsonl"));
        let flags = ["--log", &log, "--append", &turn, "--before", RESULT, "--append", &title, "--after", RESULT].map(String::from);
        config.claude_binary = Some(claude(dirs, "turn-reply", &flags));
    });
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, FLAKY);
    rig.chat_until(&s, "the turn's end", ended);
    // The replay writes the title whatever it is asked; the ask is what ccm owns.
    let lines = logged_until(&rig.dirs().bin.join("stdin.jsonl"), "the title ask", |l| asked(l, "generate_session_title"));
    let asks: Vec<_> = lines.iter().filter(|l| asked(l, "generate_session_title")).map(|l| l["request"].clone()).collect();
    let want = serde_json::json!({ "subtype": "generate_session_title", "description": FLAKY, "persist": true });
    assert_eq!(asks, [want]);
    // No LoadSessions: the poller sees the appended ai-title line move the file's signature, as the app relies on.
    rig.sessions_until("the row by Claude's title", |rows| rows.iter().any(|r| r.id == s && r.title == "Flaky login test"));
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn an_agy_prompt_is_answered_under_the_id_agy_minted() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Agy);
    rig.prompt(&s, "hello agy");
    let Event::SessionRekeyed { to, .. } = rig.until("the rekey", |e| matches!(e, Event::SessionRekeyed { from, .. } if *from == s)) else {
        panic!()
    };
    rig.chat_until(&to, "the turn's end", ended);
    assert_eq!(rig.streamed(&to), "ok");
    let pgid = rig.backend.pgid(&to).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

/// A listed Agy session whose `conversations/<id>.db` went (deleted while its window stayed open) is never carried on as
/// a fresh `session/new` conversation: the send is refused in words, its text goes back to the box, and no `agy acp` runs.
#[test]
fn a_send_to_an_agy_session_whose_database_went_starts_no_new_conversation() {
    let cid = uuid::Uuid::new_v4();
    let db = std::cell::RefCell::new(std::path::PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        let (root, work) = (agy_store(&dirs.agy_home), dirs.work.display().to_string());
        let mut session = Fixture::new(&root, cid, &work);
        session.user("hi there").planner("hello", &[]);
        *db.borrow_mut() = session.write().db;
        write_summaries(&root, &[SummaryFixture { id: cid, title: "Greeting", workspace: &work, ..Default::default() }]);
        let agy = dirs.bin.join("agy");
        let body = std::fs::read_to_string(&agy).unwrap_or_else(|e| panic!("{e}"));
        let log = format!("#!/bin/sh\necho \"$1\" >> '{}'\n", dirs.work.join("agy-runs.log").display());
        std::fs::write(&agy, body.replacen("#!/bin/sh\n", &log, 1)).unwrap_or_else(|e| panic!("{e}"));
    });
    rig.send(Command::LoadSessions);
    let s = sid(&cid.to_string());
    rig.sessions_until("the Agy row", |rows| rows.iter().any(|r| r.id == s));
    rig.window(MAIN);
    std::fs::remove_file(&*db.borrow()).unwrap_or_else(|e| panic!("{e}"));

    rig.prompt(&s, "carry on");
    let exit = rig.chat_until(&s, "the refused start", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(&exit.event, ChatEvent::Exit { exit } if exit.spawn_failed && exit.stderr_tail == [ccm_core::agy::GONE]), "{exit:?}");
    let back = rig.chat_until(&s, "the text back", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(matches!(&back.event, ChatEvent::Returned { returned, .. } if returned_texts(returned) == ["carry on"]), "{back:?}");
    rig.backend.shutdown();
    let runs = std::fs::read_to_string(rig.dirs().work.join("agy-runs.log")).unwrap_or_default();
    assert!(!runs.lines().any(|l| l == "acp"), "no agy host starts: {runs:?}");
    assert!(!rig.drain().iter().any(|e| matches!(e, Event::SessionRekeyed { .. })), "no conversation takes its place");
}

/// What the login shell exports in the env tests: a setting for each CLI, their credentials, the store roots, a Claude
/// Code session's marker and the shell's own state, each valued `login` so a value inherited from the test's own
/// environment is told apart (names no real environment holds, so none is inherited).
const LOGIN: [&str; 9] = [
    "CCM_TEST_LOGIN_ONLY_SETTING",
    "AGY_CCM_TEST_SETTING",
    "GEMINI_CCM_TEST_KEY",
    "ANTHROPIC_CCM_TEST_KEY",
    "CLAUDE_CCM_TEST_SETTING",
    "CLAUDE_CONFIG_DIR",
    "CCM_AGY_HOME",
    "CLAUDE_CODE_SESSION_ID",
    "SHLVL",
];

/// The login variables `provider`'s CLI was started with, through the real spawn path: its stand-in writes its
/// environment out before it replays one prompt.
fn login_vars_reaching(provider: Provider) -> Vec<String> {
    let mut rig = Rig::with(|dirs, config| {
        config.login_env =
            std::sync::Arc::new(ccm_core::real::LoginEnv::fixed(LOGIN.iter().map(|k| ((*k).to_owned(), "login".to_owned())).collect()));
        let dump = dirs.work.join("cli.env");
        let stand_in = match provider {
            Provider::Agy => dirs.bin.join("agy"),
            Provider::Claude => config.claude_binary.clone().unwrap_or_else(|| panic!("the rig's claude")),
            Provider::Codex | Provider::OpenCode => unreachable!("this check runs Claude and Agy"),
        };
        let body = std::fs::read_to_string(&stand_in).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&stand_in, body.replacen("#!/bin/sh\n", &format!("#!/bin/sh\nenv > '{}'\n", dump.display()), 1))
            .unwrap_or_else(|e| panic!("{e}"));
    });
    rig.window(MAIN);
    let s = rig.new_session(provider);
    rig.prompt(&s, "hello");
    // The stand-in wrote its environment before it began to answer.
    match provider {
        Provider::Agy => drop(rig.until("the rekey", |e| matches!(e, Event::SessionRekeyed { from, .. } if *from == s))),
        Provider::Claude => drop(rig.chat_until(&s, "the turn's end", ended)),
        Provider::Codex | Provider::OpenCode => unreachable!("this check runs Claude and Agy"),
    }
    let env = std::fs::read_to_string(rig.dirs().work.join("cli.env")).unwrap_or_else(|e| panic!("{e}"));
    let mut got: Vec<String> = env.lines().filter_map(|l| l.strip_suffix("=login")).map(str::to_owned).collect();
    got.sort();
    got
}

#[test]
fn an_agy_session_gets_its_own_login_settings_but_never_claudes_or_the_store_roots() {
    assert_eq!(login_vars_reaching(Provider::Agy), ["AGY_CCM_TEST_SETTING", "CCM_TEST_LOGIN_ONLY_SETTING", "GEMINI_CCM_TEST_KEY"]);
}

#[test]
fn a_claude_session_gets_its_own_login_settings_but_never_agys_or_the_store_roots() {
    assert_eq!(login_vars_reaching(Provider::Claude), ["ANTHROPIC_CCM_TEST_KEY", "CCM_TEST_LOGIN_ONLY_SETTING", "CLAUDE_CCM_TEST_SETTING"]);
}

#[test]
fn a_running_session_is_refused_a_delete_and_holds_its_window_open() {
    let mut rig = Rig::replaying("turn-interrupt-text");
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "sleep");
    rig.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    rig.send(Command::Delete { sessions: vec![s.clone()] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the refusal", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert!(sessions.is_empty());
    assert_eq!(refused, [(s.clone(), BUSY.to_owned())]);
    let held = |d: CloseDecision| matches!(d, CloseDecision::Block(r) if r.running == [s.clone()]);
    assert!(held(rig.backend.guard(Some(MAIN))) && held(rig.backend.guard(None)), "its window and the app stay open");
    assert_eq!(rig.backend.guard(Some("other#2")), CloseDecision::Allow);
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("the CLI still runs"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn an_idle_host_is_closed_before_its_session_is_deleted() {
    let mut rig = Rig::with(|dirs, config| {
        let turn = companion(&dirs.bin, "turn.jsonl", &turn_lines("hello", "hi"));
        config.claude_binary = Some(claude(dirs, "turn-reply", &["--append".into(), turn, "--before".into(), RESULT.into()]));
    });
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hello");
    rig.chat_until(&s, "the turn's end", ended);
    rig.host_state(&s, SessionState::Idle);
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.send(Command::Delete { sessions: vec![s.clone()] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!((sessions, refused), (vec![s.clone()], Vec::new()));
    let at = |hit: &dyn Fn(&Event) -> bool| rig.seen.iter().position(hit);
    let exit = at(&|e| matches!(e, Event::Chat(env) if env.session == s && matches!(&env.event, ChatEvent::Exit { exit } if exit.closed)));
    let deleted = at(&|e| matches!(e, Event::Deleted { .. }));
    assert!(exit.is_some_and(|exit| Some(exit) < deleted), "the host ended before its file went: exit {exit:?}, deleted {deleted:?}");
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn the_quit_ends_every_cli_and_hands_back_what_none_read() {
    let mut rig = Rig::replaying("interrupt-queued");
    rig.window(MAIN);
    let (claude, agy) = (rig.new_session(Provider::Claude), rig.new_session(Provider::Agy));
    rig.prompt(&agy, "hello");
    let Event::SessionRekeyed { to: agy, .. } = rig.until("agy's id", |e| matches!(e, Event::SessionRekeyed { .. })) else { panic!() };
    rig.chat_until(&agy, "agy's turn", ended);
    rig.prompt(&claude, "sleep");
    rig.chat_until(&claude, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = rig.prompt(&claude, "never read");
    rig.chat_until(&claude, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    let groups = [&claude, &agy].map(|s| rig.backend.pgid(s).unwrap_or_else(|| panic!("{s} runs")));

    rig.backend.shutdown();
    for pgid in groups {
        assert!(wait_group_gone(pgid, NEVER), "group {pgid} outlived the quit");
    }
    assert!(!rig.chats(&claude).iter().any(|e| matches!(e, ChatEvent::Returned { .. })), "a quitting window takes nothing");
    let kept = ReturnedStore::new(rig.dirs().config.join("returned.json")).take(&claude).unwrap_or_else(|e| panic!("returned: {e}"));
    assert_eq!(returned_texts(&kept), ["never read"], "kept on disk before shutdown returns, for the next launch");
    rig.backend.shutdown();
    rig.send(Command::LoadSessions);
    // A driver's own exit report may still land; nothing answers a command any more.
    let after = rig.backend.drain();
    assert!(!after.iter().any(|e| matches!(e, Event::Sessions(_) | Event::Warnings(_))), "a second quit and later commands do nothing");
}

#[test]
fn a_closed_windows_unread_prompt_is_kept_on_disk() {
    let mut rig = Rig::replaying("interrupt-queued");
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "sleep");
    rig.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = rig.prompt(&s, "kept for later");
    rig.chat_until(&s, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.send(Command::WindowClosed { key: MAIN.into() });
    assert_eq!(rig.backend.pgid(&s), Some(pgid), "closing a window must leave the host alive");
    assert!(matches!(rig.backend.guard(None), ccm_domain::CloseDecision::Block(_)), "quit still accounts for hosts with no window");
    rig.chat(&s, ccm_domain::backend::ChatCommand::Close { force: true });
    rig.chat_until(&s, "the closed host's end", |e| matches!(e, ChatEvent::Exit { .. }));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
    let kept = ReturnedStore::new(rig.dirs().config.join("returned.json")).take(&s).unwrap_or_else(|e| panic!("returned: {e}"));
    assert_eq!(returned_texts(&kept), ["kept for later"]);
}

/// A quit killed after it kept a queued prompt on disk and before `pending.json` dropped it: the next start's recovery
/// finds the prompt in both and hands it back once.
#[test]
fn a_quit_killed_before_its_pending_prompt_was_dropped_hands_it_back_once() {
    let mut rig = Rig::replaying("interrupt-queued");
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "sleep");
    rig.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = rig.prompt(&s, "kept by the quit");
    rig.chat_until(&s, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    rig.backend.shutdown();

    let config = rig.dirs().config.clone();
    let pending = serde_json::json!({s.as_str(): [{"prompt": queued.0, "text": "kept by the quit", "pid": 999_999_999}]});
    std::fs::write(config.join("pending.json"), pending.to_string()).unwrap_or_else(|e| panic!("{e}"));
    let returned = ReturnedStore::new(config.join("returned.json"));
    let composer = ComposerStore::new(config.join("composer.json"));
    let recovered = PendingStore::new(config.join("pending.json")).recover(&returned, &composer, 0);
    assert_eq!(recovered.unwrap_or_else(|e| panic!("{e}")), 1);
    assert_eq!(returned_texts(&returned.take(&s).unwrap_or_else(|e| panic!("{e}"))), ["kept by the quit"], "once, not once per write");
}

#[test]
fn a_listed_untitled_session_resumes_in_its_own_folder_and_asks_for_its_title_with_its_first_prompt() {
    let mut rig = Rig::with(|dirs, config| {
        let work = dirs.work.display().to_string();
        drop(write_session(&dirs.claude, "-work-app", RICH_ID, &RICH.replace("/work/app", &work)));
        let title = companion(&dirs.bin, "title.jsonl", &ai_title("Run the tests"));
        let flags = ["--log", &path(&dirs.bin.join("stdin.jsonl")), "--append", &title, "--before", RESULT].map(String::from);
        config.claude_binary = Some(claude(dirs, "turn-reply", &flags));
    });
    rig.window(MAIN);
    rig.send(Command::LoadSessions);
    rig.sessions_until("the listed session", |rows| rows.iter().any(|r| r.id.as_str() == RICH_ID));
    let s = sid(RICH_ID);
    rig.prompt(&s, "hello again");
    rig.chat_until(&s, "the resumed turn's end", ended);
    assert!(rig.streamed(&s).ends_with("`wc -l` reports 3 lines."));
    let lines = logged_until(&rig.dirs().bin.join("stdin.jsonl"), "the title ask", |l| asked(l, "generate_session_title"));
    let ask = lines.iter().find(|l| asked(l, "generate_session_title")).map(|l| l["request"]["description"].clone());
    assert_eq!(ask, Some(serde_json::json!("Run the tests")), "the file's first prompt, never this host's");
    // The replay appends where Claude writes: the folder of the cwd it was started in.
    let folder = rig.dirs().claude.join("projects").join(encode_project_dir(&rig.dirs().work.display().to_string()));
    let appended = std::fs::read_to_string(folder.join(format!("{RICH_ID}.jsonl"))).unwrap_or_default();
    assert!(appended.contains("\"aiTitle\":\"Run the tests\""), "started in the session's own folder: {appended}");
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

/// The drivers stamp their events with the backend's clock: a retry's deadline is measured from the pinned time the
/// activity row's countdown reads, never from the wall clock.
#[test]
fn a_retrys_deadline_is_on_the_backends_clock() {
    const PINNED: i64 = 4_000_000_000_000;
    let mut rig = Rig::with(|dirs, config| {
        config.claude_binary = Some(claude(dirs, "api-retry", &[]));
        config.clock = std::sync::Arc::new(|| PINNED);
    });
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "anything");
    let at = |e: &ChatEvent| if let ChatEvent::Activity { activity } = e { activity.retry_at_ms } else { None };
    let retry = rig.chat_until(&s, "the retry", |e| at(e).is_some());
    let deadline = at(&retry.event).unwrap_or_default();
    assert!((PINNED..=PINNED + 60_000).contains(&deadline), "593 ms after the pinned clock, not the wall's: {deadline}");
}

#[test]
fn a_busy_worker_protects_only_its_selected_family_and_releases_their_reservations() {
    let [owner, branch, sibling, unrelated] = [1, 2, 3, 4].map(crate::store::u);
    let mut rig = Rig::with(|dirs, config| {
        config.claude_binary = Some(claude(dirs, "turn-interrupt-text", &[]));
        for id in [&owner, &branch, &sibling, &unrelated] {
            write_session(&dirs.claude, "-work-app", id, &RICH.replace(RICH_ID, id));
        }
    });
    rig.window(MAIN);
    rig.sessions_until("the four files", |rows| rows.len() == 4);
    let busy = rig.new_session(Provider::Claude);
    rig.prompt(&busy, "sleep");
    rig.chat_until(&busy, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let parents = ccm_core::persist::ParentsStore::new(rig.dirs().config.join("spawn-parents.json"));
    parents.record_many([(busy.as_str(), branch.as_str()), (&branch, &owner), (&sibling, &owner)]).unwrap();
    let family = vec![sid(&sibling), sid(&owner), sid(&branch)];
    let mut targets = family.clone();
    targets.extend([sid(&unrelated), busy.clone()]);
    rig.send(Command::Delete { sessions: targets });
    let Event::Deleted { sessions, refused, .. } = rig.until("the partial delete", |e| matches!(e, Event::Deleted { .. })) else {
        panic!()
    };
    assert_eq!(sessions, [sid(&unrelated)]);
    assert!(refused.contains(&(busy, BUSY.to_owned())));
    assert_eq!(refused.len(), family.len() + 1);
    for id in &family {
        assert!(refused.iter().any(|(s, _)| s == id));
        assert!(rig.dirs().claude.join(format!("projects/-work-app/{id}.jsonl")).is_file());
    }
    rig.send(Command::Delete { sessions: family.clone() });
    let Event::Deleted { sessions, refused, .. } = rig.until("the retry", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!(sessions, family, "the refused request must release its own deleting marks");
    assert!(refused.is_empty());
}
