//! The live walks' scripts dry-run on the store fixtures through the same realtime spawn, so a key one waits on or
//! presses that no view draws fails here, offline, before a live walk spends a model turn on it. The fork-and-find walk
//! forks a fixture session and jumps to its first hit; each new-session walk starts a session whose CLI `ccm-replay`
//! plays, appending what the real CLI writes as its turns run (Claude's session lines, agy's conversation database rows,
//! Codex's rollout), so the new session lists as a live one does, and the Codex one is held to `minted_once` as the live
//! one is; the Codex reopening walk deep-links a fixture session holding a draft and sends it. A live run's stderr
//! reader notes the groups and sessions its lines name as each arrives, and a live test's folder outlives the test.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ccm_core::testkit::AgyStep;
use ccm_domain::Provider;
use ccm_domain::backend::composer::{ComposerDoc, Draft};
use serde_json::{Value, json};

use crate::support::agy::{Trace, Turn, answering};
use crate::support::fixtures::{FIXTURES, iso};
use crate::support::live::{
    ASK, Action, Backend, COMPOSER, CWD, DRAFT, FIRST, LAST, LIVE_GROUP, LIVE_REKEYED, LiveJob, RUN, SESSION, STATUS, TAB, again, ask,
    asking_settings, find_count, hit_cards, hit_sessions, last_row, minted_once, read_stderr, reply_row, run_token, shut_down_once,
    spawn_live,
};
use crate::support::live_sandbox::Sandbox;
use crate::support::{NEVER, Replay, Seed, Store, TALL, Who, claim, read_back};

/// The session the fork-and-find walk forks: `claude-edit-diff`, whose replies say `sum_two`.
const FORKED: &str = "claude-edit-diff";
/// The new-session walk's folder under the run's HOME, as the walk types it.
const WALK_DIR: &str = "walk";
/// What a Claude CLI prints when its turn ends.
const RESULT: &str = "\"type\":\"result\"";
/// The session the Codex reopening walk deep-links, whose `composer.json` holds the walk's draft, and the reply its CLI
/// plays.
const REOPENED: &str = "inbox/notes";
const REOPEN: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture(REOPENED), reply)]);

#[test]
fn the_live_fork_and_find_walk_resolves_its_keys_on_the_fixtures() {
    let [(id, transcript)] = read_back("dry-fork-find-store", Store::Fixtures, [FORKED]);
    let tokens = [(RUN, "sum_two".to_owned()), (SESSION, id), (FIRST, reply_row(&transcript)), (LAST, last_row(&transcript))];
    let job = LiveJob {
        name: "dry-fork-find",
        script: "live-fork-find.json",
        at: "end",
        backend: Backend::Fixtures(Seed::FIXTURES),
        size: Some(TALL),
        tokens: &tokens,
        actions: &[],
        config: &[],
        unwaited: &[],
    };
    let run = spawn_live(&job);
    run.reached(&["start", "shown", "opened", "forked", "searching", "found", "jumped", "details", "end"]);
    assert!(find_count(&run.tree) >= 1, "find counted its hits: {:?}", run.tree.text("find-count"));
    assert!(hit_sessions(&run.tree) >= 1, "find drew a session's header");
    let cards = hit_cards(&run.tree);
    assert!(!cards.is_empty() && cards.iter().all(|c| c.contains("sum_two")), "every hit says sum_two: {cards:?}");
    assert!(run.tree.text("details-session").is_some_and(|s| !s.is_empty()), "Details names the session the first hit opened");
    shut_down_once(&run);
}

#[test]
fn the_live_claude_walk_lists_its_new_session_and_resolves_its_keys_on_a_replay() {
    new_session_walk("dry-new-claude", "live-claude.json", (Who::NewClaude, new_claude));
}

#[test]
fn the_live_agy_walk_lists_its_new_session_and_resolves_its_keys_on_a_replay() {
    new_session_walk("dry-new-agy", "live-agy.json", (Who::NewAgy, new_agy));
}

/// `script`, a new-session walk in `~/walk`, on the fixtures with `play` for its CLI: it passes every mark, and the
/// session it made lists and stays in the pane through its follow-up and the Stop.
fn new_session_walk(name: &str, script: &str, play: (Who<'static>, fn(&Path) -> Replay)) {
    let tokens = [(RUN, run_token(0)), (CWD, format!("~/{WALK_DIR}"))];
    let plays = [play];
    let job = LiveJob {
        name,
        script,
        at: "end",
        backend: Backend::Fixtures(Seed::FIXTURES.plays(&plays)),
        size: None,
        tokens: &tokens,
        actions: &[],
        config: &[],
        // A replayed turn can end within one frame, so no frame draws it running.
        unwaited: &["activity-line"],
    };
    let run = spawn_live(&job);
    run.reached(&["start", "created", "asked", "replied", "asked-again", "followed", "writing", "stopped", "idle", "end"]);
    let session = run.session().unwrap_or_else(|| panic!("no ccm-live: session line:\n{}", run.stderr.join("\n")));
    assert!(run.tree.has(&format!("session:{session}")), "the new session lists: {:?}", run.tree.session_rows());
    assert!(run.tree.has("session-header"), "the pane still shows it after its follow-up and the Stop");
    shut_down_once(&run);
}

#[test]
fn the_live_codex_walk_rekeys_its_new_session_once_and_resolves_its_keys_on_a_replay() {
    let (run, codex) = (run_token(0), Provider::Codex);
    let draft = again(codex, &run);
    let tokens = [(CWD, format!("~/{WALK_DIR}")), (TAB, codex.as_str().to_owned()), (ASK, ask(codex, &run)), (DRAFT, draft.clone())];
    let actions = [("drafted", Action::Read(STATUS)), ("end", Action::Read(COMPOSER))];
    let settings = asking_settings();
    let job = LiveJob {
        name: "dry-new-codex",
        script: "live-ask.json",
        at: "end",
        backend: Backend::Fixtures(Seed::FIXTURES.plays(&[(Who::Codex, new_codex)])),
        size: None,
        tokens: &tokens,
        actions: &actions,
        config: &[settings],
        unwaited: &["activity-line"],
    };
    let run = spawn_live(&job);
    run.reached(&["start", "created", "asked", "approval", "replied", "drafted", "details", "end"]);
    minted_once(&run, &draft);
    shut_down_once(&run);
}

#[test]
fn the_live_codex_reopen_walk_opens_its_link_beside_a_second_window_and_sends_the_draft_on_a_replay() {
    let [(id, transcript)] = read_back("dry-reopen-store", Store::Fixtures, [REOPENED]);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let mut left = ComposerDoc::default();
    left.drafts.insert(id.clone(), Draft { text: again(Provider::Codex, &run_token(0)), at_ms: now, ..Draft::default() });
    let left = [(COMPOSER, serde_json::to_string(&left).unwrap())];
    let tokens = [(SESSION, id), (LAST, last_row(&transcript))];
    let job = LiveJob {
        name: "dry-codex-reopen",
        script: "live-reopen.json",
        at: "end",
        backend: Backend::Fixtures(REOPEN),
        size: None,
        tokens: &tokens,
        actions: &[],
        config: &left,
        unwaited: &["activity-line"],
    };
    let run = spawn_live(&job);
    run.reached(&["start", "opened", "asked", "replied", "listed", "end"]);
    let open = run.tree.label("open-head").unwrap_or_default();
    assert!(open.ends_with("2 windows"), "the link opened with two windows: {open:?}");
    assert!(run.rekeys().is_empty(), "a reopened session keeps its id: {:?}", run.rekeys());
    shut_down_once(&run);
}

/// Any Codex session's CLI in the run at `dir`: `ask-command`, a new thread whose turn asks to run a command outside
/// its folder and replies once allowed, its rollout appended before the turn ends, so discovery lists the thread.
fn new_codex(dir: &Path) -> Replay {
    walk_dir(dir);
    let rollout = format!("{FIXTURES}/codex-wire/ask-command-0.175.0.rollout.jsonl");
    Replay::new("codex-wire/ask-command-0.175.0").flags(&["--append", &rollout, "--before", "turn/completed"])
}

fn reply(_: &Path) -> Replay {
    Replay::new("claude-wire/turn-reply")
}

/// The walk's folder in the run at `dir`, made: `~/walk` under the run's HOME.
fn walk_dir(dir: &Path) -> PathBuf {
    let cwd = dir.join("home").join(WALK_DIR);
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("{}: {e}", cwd.display()));
    cwd
}

/// Any new Claude session's CLI in the run at `dir`: `three_turns`, appending before its first result the session lines
/// the real CLI writes as its turns run, so discovery lists the session, in the walk's folder, which it makes.
fn new_claude(dir: &Path) -> Replay {
    let cwd = walk_dir(dir);
    let trace = three_turns(dir);
    let lines = dir.join("new-claude-lines.jsonl");
    std::fs::write(&lines, session_lines(&trace, &cwd)).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
    let (trace, lines) = (trace.display().to_string(), lines.display().to_string());
    Replay::new(&trace).flags(&["--append", &lines, "--before", RESULT])
}

/// The walk's three turns as one trace written in `dir`: `thinking`'s two answered turns, then `turn-interrupt-text`'s
/// turn, which streams text until a Stop. That turn's lines go on from its prompt (its init answer is `thinking`'s), on
/// `thinking`'s session id and clock, its request ids renamed apart.
fn three_turns(dir: &Path) -> PathBuf {
    let (first, then) = (trace_lines("thinking"), trace_lines("turn-interrupt-text"));
    let (session, other) = (recorded_session(&first), recorded_session(&then));
    let end = first.iter().filter_map(|v| v["t"].as_f64()).fold(0.0, f64::max);
    let prompt = then.iter().position(|v| v["stdin"].as_str().is_some_and(|s| s.contains("\"type\":\"user\"")));
    let prompt = prompt.unwrap_or_else(|| panic!("turn-interrupt-text sends no prompt"));
    let tail = then[prompt..].iter().map(|v| {
        let mut v = v.clone();
        for side in ["stdin", "stdout"] {
            if let Some(line) = v[side].as_str() {
                v[side] = line.replace(&other, &session).replace("\"rec-", "\"tail-rec-").into();
            }
        }
        v["t"] = (v["t"].as_f64().unwrap_or_default() + end + 1.0).into();
        v
    });
    let text: String = first.iter().cloned().chain(tail).map(|v| v.to_string() + "\n").collect();
    let path = dir.join("three-turns.jsonl");
    std::fs::write(&path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    path
}

/// The lines of recorded trace `claude-wire/<name>.jsonl`.
fn trace_lines(name: &str) -> Vec<Value> {
    let path = Path::new(FIXTURES).join(format!("claude-wire/{name}.jsonl"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).collect()
}

/// The session id a trace was recorded under: its `--session-id`, the meta line's last argument.
fn recorded_session(lines: &[Value]) -> String {
    let args = lines.first().and_then(|v| v["meta"]["args"].as_array());
    args.and_then(|a| a.last()).and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| panic!("no recorded session id"))
}

/// The session file the real CLI writes for `trace`'s turns in `cwd`: each user and assistant line it printed, chained,
/// under the recorded session id (`--append` puts the live one in its place).
fn session_lines(trace: &Path, cwd: &Path) -> String {
    let text = std::fs::read_to_string(trace).unwrap_or_else(|e| panic!("{}: {e}", trace.display()));
    let printed = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok()?["stdout"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()))
        .filter(|v| v["type"] == "user" || v["type"] == "assistant");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let mut parent = Value::Null;
    let mut out = String::new();
    for v in printed {
        let line = json!({
            "parentUuid": parent,
            "isSidechain": false,
            "userType": "external",
            "cwd": cwd.display().to_string(),
            "sessionId": v["session_id"],
            "version": "2.1.332",
            "type": v["type"],
            "message": v["message"],
            "uuid": v["uuid"],
            "timestamp": iso(now),
        });
        parent = v["uuid"].clone();
        out.push_str(&format!("{line}\n"));
    }
    out
}

/// Every Agy session's CLI in the run at `dir`, a new one included: `acp-session`'s first turn twice (the second under
/// a request id of its own), then the turn its client stopped with `session/cancel`; before each turn's answer the
/// replay appends the rows agy writes as that turn runs, so discovery lists the session in the walk's folder and the
/// host reads each turn's own steps.
fn new_agy(dir: &Path) -> Replay {
    let recorded = Trace::recorded("acp-session");
    let prompts = recorded.prompts();
    let cancel = (0..recorded.0.len()).find(|&at| recorded.sent(at, "session/cancel"));
    let cancel = cancel.unwrap_or_else(|| panic!("acp-session cancels no turn"));
    let stopped = prompts.iter().rev().copied().find(|&p| p < cancel).unwrap_or_else(|| panic!("acp-session cancels no prompt"));
    let first = prompts.first().copied().unwrap_or_else(|| panic!("acp-session sends no prompt"));
    let (first_end, stopped_end) = (recorded.answer(first), recorded.answer(stopped));
    let own_id = recorded.0.iter().filter_map(|v| v["msg"]["id"].as_u64()).max().unwrap_or_default() + 1;
    let again = recorded.0[first..=first_end].iter().map(|v| {
        let mut v = v.clone();
        if v["msg"]["id"] == recorded.0[first]["msg"]["id"] {
            v["msg"]["id"] = own_id.into();
        }
        v
    });
    let lines = recorded.0[..=first_end].iter().cloned().chain(again).chain(recorded.0[stopped..=stopped_end].iter().cloned());
    let trace = Trace(lines.collect());
    let turns: Vec<Turn> = trace.prompts().into_iter().map(|at| trace.turn(at)).collect();
    let steps: Vec<[AgyStep; 2]> = turns
        .iter()
        .map(|t| [AgyStep::Prompt(&t.prompt), if t.stopped { AgyStep::Stopped(&t.reply) } else { AgyStep::Reply(&t.reply) }])
        .collect();
    let appends: Vec<(&[AgyStep], String)> = steps.iter().zip(&turns).map(|(s, t)| (s.as_slice(), answering(t))).collect();
    trace.play(dir, &walk_dir(dir), &appends)
}

/// A live run notes a CLI's process group and its session in the run's folder as the `ccm-live:` line naming them arrives,
/// while the run goes on: a walk that then fails, or that `live-tests.sh` kills at its deadline, still leaves them for
/// its orphan check.
#[test]
fn a_live_run_notes_each_group_and_session_as_its_line_arrives() {
    let run = claim("live-noted-early");
    let (reader, mut writer) = std::io::pipe().unwrap();
    let noted = |kind: &str| -> Vec<String> {
        let files = std::fs::read_dir(run.join(kind)).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default();
        let mut lines: Vec<String> = files
            .iter()
            .flat_map(|f| std::fs::read_to_string(f).unwrap_or_default().lines().map(str::to_owned).collect::<Vec<_>>())
            .collect();
        lines.sort();
        lines
    };
    let ((seen, groups, sessions), said) = std::thread::scope(|scope| {
        let reading = scope.spawn(|| read_stderr(reader, Some(&run)));
        writeln!(writer, "{LIVE_GROUP} 4242 provisional").unwrap();
        writeln!(writer, "{LIVE_REKEYED} provisional minted").unwrap();
        let seen = ccm_core::timing::poll_until(NEVER, || noted("groups") == ["4242"] && noted("sessions").len() == 3);
        let then = (seen, noted("groups"), noted("sessions"));
        // Closed before asserting: a reader still waiting on an open pipe would hold the scope forever.
        drop(writer);
        (then, reading.join().unwrap())
    });
    assert!(seen, "noted only {groups:?} and {sessions:?} while the run went on: record each line as it arrives");
    assert_eq!(noted("sessions"), ["minted", "provisional", "provisional"], "each line's sessions");
    assert_eq!(said.len(), 2, "every line kept: {said:?}");
}

/// The runner finds what a live test left by the files it has open, once every test is over: with the folder gone it would
/// find nothing.
#[test]
fn a_live_tests_folder_stays_for_the_runner_to_look_at() {
    let (run, auth) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let auth = auth.path().canonicalize().unwrap();
    std::fs::create_dir(auth.join("antigravity-cli")).unwrap();
    std::fs::write(auth.join("antigravity-cli/antigravity-oauth-token"), "{}").unwrap();
    let sandbox = Sandbox::within(run.path(), &auth);
    let work = sandbox.workdir(Provider::OpenCode, "left");
    assert!(work.starts_with(run.path().canonicalize().unwrap()));
    drop(sandbox);
    assert!(work.is_dir(), "{} went with its test", work.display());
}
