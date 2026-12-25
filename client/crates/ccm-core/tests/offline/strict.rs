//! `ccm-replay --strict` over `codex app-server` 0.175.0's recorded approval (`codex-wire/ask-command-0.175.0`), fed the
//! recorder's own lines: renumbered ids, another prompt id and another client name keep the contract, while a wrong
//! thread id, a malformed approval answer, a skipped or reordered request, an unexpected one, a line that is not JSON
//! or not UTF-8, a line after the trace, stdin closing early or at a hold, and a report that cannot be written each
//! break it. Ids the client does not mint (a thread it archives, the session Claude was started on, a turn Codex
//! named) are held to what the replay showed it, whatever the client minted beside them. Claude's wire keeps the same
//! contract (`claude-wire/turn-mermaid`), and the Codex acts write where the requested thread says.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

use serde_json::{Value, json};

use crate::NEVER;
use crate::cli::{claude_trace, codex_trace, fifo, path, replay};

const TRACE: &str = "ask-command-0.175.0";
const THREAD: &str = "01a25f75-8395-7cb3-8200-fd713db75f99";

/// The client lines `trace` recorded, in order.
fn recorded_inputs(trace: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(trace).unwrap_or_else(|e| panic!("{trace}: {e}"));
    let records = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap_or_else(|e| panic!("{e}")));
    records
        .filter_map(|r| match (r["dir"].as_str(), r["stdin"].as_str()) {
            (Some("out"), _) => Some(r["msg"].clone()),
            (_, Some(line)) => Some(serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}"))),
            _ => None,
        })
        .collect()
}

/// The lines the recorder wrote, as a client following the contract writes them: its request ids from 11, its own
/// prompt id and its own name.
fn client() -> Vec<Value> {
    let mut lines = recorded_inputs(&codex_trace(TRACE));
    for line in &mut lines {
        if let (Some(_), Some(id)) = (line.get("method"), line["id"].as_u64()) {
            line["id"] = json!(id + 10);
        }
    }
    lines[0]["params"]["clientInfo"] = json!({"name": "claude-code-manager", "version": "9.9.9"});
    lines[4]["params"]["clientUserMessageId"] = json!("5e55a000-0000-4000-8000-0000000000aa");
    lines
}

/// What a strict replay wrote and reported after reading its stdin to the end, and how it exited.
struct Played {
    code: Option<i32>,
    stdout: Vec<Value>,
    stderr: String,
    report: String,
}

/// A strict replay of `trace` with `flags` ahead of `args`, under `env`, reporting to `report`.
struct Replay {
    trace: String,
    flags: Vec<String>,
    args: Vec<String>,
    env: Vec<(String, String)>,
    report: Option<PathBuf>,
}

impl Replay {
    fn of(trace: &str) -> Replay {
        Replay { trace: trace.to_owned(), flags: Vec::new(), args: Vec::new(), env: Vec::new(), report: None }
    }

    fn flags(mut self, flags: &[&str]) -> Replay {
        self.flags.extend(flags.iter().map(|f| (*f).to_owned()));
        self
    }

    fn args(mut self, args: &[&str]) -> Replay {
        self.args.extend(args.iter().map(|a| (*a).to_owned()));
        self
    }

    fn env(mut self, key: &str, value: &str) -> Replay {
        self.env.push((key.to_owned(), value.to_owned()));
        self
    }

    fn report(mut self, at: &Path) -> Replay {
        self.report = Some(at.to_path_buf());
        self
    }

    fn lines(self, lines: &[Value]) -> Played {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        self.bytes(text.into_bytes())
    }

    /// Writes `stdin` on a thread of its own while the replay's output is drained, then closes it, all within `NEVER`:
    /// a replay that stops reading early, or never ends, fails the test rather than hanging it.
    fn bytes(self, stdin: Vec<u8>) -> Played {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let report = self.report.unwrap_or_else(|| dir.path().join("report"));
        let mut child = Command::new(replay())
            .arg(&self.trace)
            .args(["--strict".to_owned(), path(&report)])
            .args(&self.flags)
            .args(&self.args)
            .envs(self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("{}: {e}", replay()));
        let pid = child.id();
        let mut input = child.stdin.take().unwrap_or_else(|| panic!("stdin"));
        // A replay that stops early closes its end; what it read is what the report says.
        std::thread::spawn(move || drop(input.write_all(&stdin)));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || tx.send(child.wait_with_output()));
        let out = match rx.recv_timeout(NEVER) {
            Ok(out) => out.unwrap_or_else(|e| panic!("{e}")),
            Err(_) => {
                // SAFETY: kill only signals the child this test spawned.
                unsafe { libc::kill(i32::try_from(pid).unwrap_or(0), libc::SIGKILL) };
                panic!("the replay never ended within {NEVER:?}");
            }
        };
        let stdout =
            String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect();
        let report = std::fs::read_to_string(&report).unwrap_or_default();
        Played { code: out.status.code(), stdout, stderr: String::from_utf8_lossy(&out.stderr).into_owned(), report }
    }
}

fn play(lines: &[Value]) -> Played {
    Replay::of(&codex_trace(TRACE)).args(&["app-server"]).lines(lines)
}

/// The violation a replay reported; it ended with status 3 and never kept the contract.
fn broken(played: &Played) -> String {
    assert_eq!(played.code, Some(3), "a violation ends the replay with 3: {} {}", played.report, played.stderr);
    assert!(!played.report.contains("kept"), "{}", played.report);
    let why = played.report.lines().find_map(|l| l.strip_prefix("violation: "));
    why.unwrap_or_else(|| panic!("no violation in {:?}", played.report)).to_owned()
}

fn kept(played: &Played) {
    assert_eq!((played.code, played.report.as_str()), (Some(0), "kept\n"), "{}", played.stderr);
}

#[test]
fn the_recorded_lines_under_the_client_s_own_ids_keep_the_contract_and_are_answered_under_them() {
    let played = play(&client());
    kept(&played);
    let answered: Vec<&Value> = played.stdout.iter().filter(|l| l.get("method").is_none()).map(|l| &l["id"]).collect();
    assert_eq!(answered, [&json!(11), &json!(12), &json!(13), &json!(14)], "each answer under the id the client gave");
    let asked = played.stdout.iter().find(|l| l["method"] == "item/commandExecution/requestApproval").unwrap_or_else(|| panic!("asked"));
    assert_eq!(asked["id"], json!(0), "Codex's own request ids are its own");
}

#[test]
fn a_turn_on_another_thread_than_codex_minted_breaks_the_contract() {
    let mut lines = client();
    lines[4]["params"]["threadId"] = json!("01a25f75-0000-7000-8000-000000000bad");
    let why = broken(&play(&lines));
    assert!(why.contains("/params/threadId") && why.contains(THREAD), "{why}");
}

#[test]
fn a_malformed_approval_answer_breaks_the_contract() {
    for (answer, at) in [
        (json!({"id": 0, "result": {"decision": "yes"}}), "/result/decision"),
        (json!({"id": 0, "result": {}}), "/result/decision"),
        (json!({"id": 7, "result": {"decision": "accept"}}), "/id"),
    ] {
        let mut lines = client();
        lines[5] = answer.clone();
        let why = broken(&play(&lines));
        assert!(why.contains(at), "{answer}: {why}");
    }
}

#[test]
fn a_skipped_or_reordered_request_breaks_the_contract() {
    let mut skipped = client();
    skipped.remove(2);
    let why = broken(&play(&skipped));
    assert!(why.contains("skipping \"model/list\""), "{why}");

    let mut reordered = client();
    reordered.swap(3, 4);
    let why = broken(&play(&reordered));
    assert!(why.contains("\"turn/start\"") && why.contains("skipping \"thread/start\""), "{why}");
}

#[test]
fn an_unexpected_request_or_a_line_after_the_trace_breaks_the_contract_and_nothing_is_kept() {
    let mut unexpected = client();
    unexpected[2] = json!({"id": 12, "method": "thread/archive", "params": {"threadId": THREAD}});
    let why = broken(&play(&unexpected));
    assert!(why.contains("not the recorded \"model/list\""), "{why}");

    let mut after = client();
    after.push(json!({"id": 15, "method": "thread/unsubscribe", "params": {"threadId": THREAD}}));
    let why = broken(&play(&after));
    assert!(why.starts_with("line 7 comes after the trace's end"), "{why}");
}

#[test]
fn a_line_that_is_not_json_or_not_utf8_breaks_the_contract() {
    let lines: Vec<String> = client().iter().map(Value::to_string).collect();
    let mut garbage = lines.clone();
    garbage.insert(2, "{\"id\": 12, \"method\"".into());
    let text: String = garbage.iter().map(|l| format!("{l}\n")).collect();
    let why = broken(&Replay::of(&codex_trace(TRACE)).bytes(text.into_bytes()));
    assert!(why.contains("line 3 is not JSON"), "{why}");

    let mut bytes: Vec<u8> = lines[..2].iter().flat_map(|l| format!("{l}\n").into_bytes()).collect();
    bytes.extend(b"{\"id\":12,\"method\":\"model/list\",\"params\":{\"x\":\"\xff\xfe\"}}\n");
    bytes.extend(lines[3..].iter().flat_map(|l| format!("{l}\n").into_bytes()));
    let why = broken(&Replay::of(&codex_trace(TRACE)).bytes(bytes));
    assert!(why.contains("line 3 is not UTF-8"), "{why}");
}

#[test]
fn stdin_closing_before_every_recorded_input_was_read_breaks_the_contract() {
    let lines = client();
    let why = broken(&play(&lines[..5]));
    assert!(why.contains("stdin closed with 1 recorded inputs unread"), "{why}");
}

/// Every input read, but the trace's last line is held when stdin closes: the trace was never played to its end.
#[test]
fn stdin_closing_at_a_hold_after_the_last_input_breaks_the_contract() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let release = fifo(dir.path(), "release");
    let played = Replay::of(&codex_trace(TRACE)).flags(&["--hold-before", "turn/completed", "--release", &path(&release)]).lines(&client());
    let why = broken(&played);
    assert!(why.contains("at a hold"), "{why}");
}

#[test]
fn a_report_that_cannot_be_written_fails_the_replay() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let played = Replay::of(&codex_trace(TRACE)).report(dir.path()).lines(&client());
    assert_ne!(played.code, Some(0), "a contract no report holds is not kept: {}", played.stderr);
    assert!(played.stderr.contains("--strict"), "{}", played.stderr);
}

/// Only `initialize`'s `clientInfo` names the client; anywhere else it is a field like any other.
#[test]
fn client_info_outside_initialize_breaks_the_contract() {
    let mut lines = client();
    lines[2]["params"]["clientInfo"] = json!({"name": "claude-code-manager", "version": "9.9.9"});
    let why = broken(&play(&lines));
    assert!(why.contains("/params/clientInfo"), "{why}");
}

/// A thread the client names but did not mint (one it archives) is held to the one recorded, not bound to the first
/// the client names.
#[test]
fn an_archive_of_another_thread_than_recorded_breaks_the_contract() {
    let trace = codex_trace("one-shot-archive-0.175.0");
    let lines = recorded_inputs(&trace);
    kept(&Replay::of(&trace).lines(&lines));
    let mut other = lines;
    other[2]["params"]["threadId"] = json!("01a25f00-0000-7000-8000-0000000bad01");
    let why = broken(&Replay::of(&trace).lines(&other));
    assert!(why.contains("/params/threadId") && why.contains("01a25f00-0000-7000-8000-00000000f001"), "{why}");
}

/// A prompt on another session than the one Claude was started on (`--session-id`) breaks the contract; on that
/// session, with `"parent_tool_use_id": null` as written, it keeps it, and Claude answers under the client's ids.
#[test]
fn a_claude_turn_keeps_the_contract_only_on_the_session_claude_was_started_on() {
    const SESSION: &str = "7e57c1a0-0000-4000-8000-000000000001";
    let trace = claude_trace("turn-mermaid");
    let mut lines = recorded_inputs(&trace);
    lines[0]["request_id"] = json!("ccm-1");
    lines[1]["uuid"] = json!("7e57c1a0-0000-4000-8000-0000000000bb");
    lines[1]["session_id"] = json!(SESSION);
    assert_eq!(lines[1]["parent_tool_use_id"], Value::Null);
    let played = Replay::of(&trace).args(&["-p", "--session-id", SESSION]).lines(&lines);
    kept(&played);
    let answered = played.stdout.iter().find(|l| l["type"] == "control_response").map(|l| &l["response"]["request_id"]);
    let result = played.stdout.iter().find(|l| l["type"] == "result").map(|l| &l["session_id"]);
    assert_eq!((answered, result), (Some(&json!("ccm-1")), Some(&json!(SESSION))));

    let mut elsewhere = lines.clone();
    elsewhere[1]["session_id"] = json!("7e57c1a0-0000-4000-8000-0000000000ff");
    let why = broken(&Replay::of(&trace).args(&["-p", "--session-id", SESSION]).lines(&elsewhere));
    assert!(why.contains("/session_id") && why.contains(SESSION), "{why}");

    lines[1]["parent_tool_use_id"] = json!("toolu_01");
    let why = broken(&Replay::of(&trace).args(&["-p", "--session-id", SESSION]).lines(&lines));
    assert!(why.contains("/parent_tool_use_id"), "{why}");
}

/// A prompt id the client minted that equals the turn id Codex mints later still leaves that turn a literal the client
/// must echo: a Stop naming another turn breaks the contract, one naming Codex's keeps it.
#[test]
fn a_minted_id_equal_to_a_codex_turn_id_never_frees_the_turn_id() {
    const TURN: &str = "01a25f72-1ae0-7b11-aff8-5588eec4b420";
    let trace = codex_trace("ask-stop-0.175.0");
    let mut lines = recorded_inputs(&trace);
    lines[4]["params"]["clientUserMessageId"] = json!(TURN);
    kept(&Replay::of(&trace).lines(&lines));
    lines[6]["params"]["turnId"] = json!("01a25f72-0000-7000-8000-00000000bad0");
    let why = broken(&Replay::of(&trace).lines(&lines));
    assert!(why.contains("/params/turnId") && why.contains(TURN), "{why}");
}

/// A Codex trace whose process opens thread A, then archives thread B (named by the client), with a rollout for each
/// under a `CODEX_HOME` of its own.
fn two_threads(dir: &Path) -> (String, PathBuf) {
    let (a, b) = ("01a26000-0000-7000-8000-00000000000a", "01a26000-0000-7000-8000-00000000000b");
    let lines = [
        json!({"dir": "out", "proc": "c", "msg": {"id": 1, "method": "thread/start", "params": {}}}),
        json!({"dir": "in", "proc": "c", "msg": {"id": 1, "result": {"thread": {"id": a}}}}),
        json!({"dir": "out", "proc": "c", "msg": {"id": 2, "method": "thread/archive", "params": {"threadId": b}}}),
        json!({"dir": "in", "proc": "c", "msg": {"id": 2, "result": {}}}),
        json!({"dir": "in", "proc": "c", "msg": {"method": "thread/archived", "params": {"threadId": b}}}),
    ];
    let trace = dir.join("two-threads.jsonl");
    std::fs::write(&trace, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap_or_else(|e| panic!("{e}"));
    let home = dir.join("codex");
    let day = home.join("sessions/2026/12/11");
    std::fs::create_dir_all(&day).unwrap_or_else(|e| panic!("{e}"));
    for id in [a, b] {
        std::fs::write(day.join(format!("rollout-2026-12-11T00-00-00-{id}.jsonl")), "{}\n").unwrap_or_else(|e| panic!("{e}"));
    }
    (path(&trace), home)
}

#[test]
fn archive_moves_the_rollout_of_the_thread_the_client_archived() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (trace, home) = two_threads(dir.path());
    let inputs = recorded_inputs(&trace);
    let played = Replay::of(&trace).flags(&["--archive", "--before", "thread/archived"]).env("CODEX_HOME", &path(&home)).lines(&inputs);
    kept(&played);
    let archived: Vec<String> = std::fs::read_dir(home.join("archived_sessions"))
        .unwrap_or_else(|e| panic!("{e}"))
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(archived, ["rollout-2026-12-11T00-00-00-01a26000-0000-7000-8000-00000000000b.jsonl"], "B's, not the thread opened first");
}

#[test]
fn index_keeps_lines_apart_refuses_malformed_rows_and_needs_an_absolute_codex_home() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (trace, home) = two_threads(dir.path());
    let inputs = recorded_inputs(&trace);
    let row = json!({"id": "01a26000-0000-7000-8000-00000000000b", "thread_name": "named", "updated_at": "2026-12-11T00:00:00Z"});
    let rows = dir.path().join("index.jsonl");
    std::fs::write(&rows, format!("{row}\n")).unwrap_or_else(|e| panic!("{e}"));
    let index = home.join("session_index.jsonl");
    std::fs::write(&index, r#"{"id":"earlier","thread_name":"kept","updated_at":"2026-12-10T00:00:00Z"}"#)
        .unwrap_or_else(|e| panic!("{e}"));
    let indexing = |rows: &Path, home: &str| {
        Replay::of(&trace).flags(&["--index", &path(rows), "--before", "thread/archived"]).env("CODEX_HOME", home).lines(&inputs)
    };
    kept(&indexing(&rows, &path(&home)));
    let text = std::fs::read_to_string(&index).unwrap_or_else(|e| panic!("{e}"));
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect();
    assert_eq!((lines.len(), &lines[1]), (2, &row), "the row on a line of its own: {text:?}");

    let malformed = dir.path().join("malformed.jsonl");
    std::fs::write(&malformed, "{\"id\": 7}\n").unwrap_or_else(|e| panic!("{e}"));
    let played = indexing(&malformed, &path(&home));
    assert!(played.code == Some(2) && played.report.contains("error: ") && played.report.contains("--index"), "{}", played.report);
    assert_eq!(std::fs::read_to_string(&index).unwrap_or_default(), text, "a refused row writes nothing");

    let played = indexing(&rows, "relative/codex");
    assert!(played.code == Some(2) && played.report.contains("CODEX_HOME"), "{}", played.report);
}

/// A trace row that is no wire line (an unknown `dir`, or `in` or `out` with no `msg`) is refused, never played.
#[test]
fn a_trace_row_of_no_known_direction_or_without_its_line_is_refused() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let initialize = json!({"id": 1, "method": "initialize", "params": {}});
    for (row, said) in [
        (json!({"dir": "sideways", "proc": "c", "msg": {"method": "noise"}}), "dir"),
        (json!({"dir": "in", "proc": "c"}), "msg"),
        (json!({"dir": "out", "proc": "c"}), "msg"),
    ] {
        let trace = dir.path().join("bad.jsonl");
        let first = json!({"dir": "out", "proc": "c", "msg": initialize});
        std::fs::write(&trace, format!("{first}\n{row}\n")).unwrap_or_else(|e| panic!("{e}"));
        let played = Replay::of(&path(&trace)).flags(&["--proc", "c"]).lines(std::slice::from_ref(&initialize));
        assert!(played.code == Some(2) && played.stderr.contains(said), "{row}: {:?} {}", played.code, played.stderr);
    }
}
