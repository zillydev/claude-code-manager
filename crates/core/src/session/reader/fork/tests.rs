use super::super::testkit::{uid, Lines};
use super::super::{assign_ids, CallResult, Origin};
use super::*;
use crate::store::agy::testkit::{temp_root, Fixture};
use crate::store::codex::testkit::{codex_line, Root};
use crate::store::opencode::testkit::Store;
use serde_json::{json, Value};
use uuid::Uuid;

/// One row of a table: a turn's kind, its fork point, and for a reply whether it ended its turn.
type Row = (Kind, Option<&'static str>, bool);

const fn ended(point: &'static str) -> Row {
    (Kind::Assistant, Some(point), true)
}
const fn runs(point: Option<&'static str>) -> Row {
    (Kind::Assistant, point, false)
}
const fn turn(kind: Kind, point: Option<&'static str>) -> Row {
    (kind, point, false)
}

fn call(result: Option<&str>) -> Part {
    let result = result.map(|text| CallResult { text: text.into(), is_error: false, images: 0 });
    Part::Call(super::super::Call { k: 1, id: "c".into(), name: "Bash".into(), input: json!({}), result })
}

/// Each turn's id is its ordinal as eight hex digits; a reply runs on the model `m<n>`, and ends in a call unless it
/// ended its turn.
fn doc(provider: Provider, rows: &[Row]) -> Doc {
    let turns = rows.iter().enumerate().map(|(i, &(kind, point, ended))| {
        let n = i + 1;
        let reply = (kind == Kind::Assistant).then(|| Reply { model: Some(format!("m{n}")), effort: Some("low".into()), ended });
        let text = Part::Text("text".into());
        let parts = if kind == Kind::Assistant && !ended { vec![text, call(Some("out"))] } else { vec![text] };
        Turn { n, id: String::new(), uuids: vec![format!("{n:08x}")], segment: 1, kind, ts: None, parts, fork: point.map(Into::into), reply }
    });
    let mut turns: Vec<Turn> = turns.collect();
    assign_ids(&mut turns);
    Doc {
        session_id: "s".into(),
        provider,
        title: String::new(),
        path: "s".into(),
        cwd: None,
        git_branch: None,
        models: Vec::new(),
        efforts: Vec::new(),
        file_bytes: 0,
        segments: 1,
        abandoned: 0,
        turns,
        origin: Origin::default(),
        forked_from: None,
    }
}

/// The point, last turn kept and model of the cut `at` or `before` names, or the refusal.
fn asked(doc: &Doc, at: Option<&str>, before: Option<&str>) -> Result<(String, usize, Option<String>), String> {
    let made = cut(doc, at, before).and_then(|c| fork_point(doc, c)).map_err(|e| e.to_string())?;
    Ok((made.point, doc.turns[made.last].n, made.model))
}
fn at(doc: &Doc, a: &str) -> Result<(String, usize, Option<String>), String> {
    asked(doc, Some(a), None)
}
fn before(doc: &Doc, a: &str) -> Result<(String, usize, Option<String>), String> {
    asked(doc, None, Some(a))
}
fn latest(doc: &Doc) -> Result<(String, usize, Option<String>), String> {
    asked(doc, None, None)
}
fn kept(point: &str, n: usize, model: &str) -> Result<(String, usize, Option<String>), String> {
    Ok((point.into(), n, Some(model.into())))
}

use Kind::{ApiError, Bash, Interrupt, Peer, Recap, System, Task, User};

#[test]
fn a_cli_that_cuts_anywhere_keeps_the_turn_named_and_seeds_from_the_last_reply_kept() {
    for provider in [Provider::Claude, Provider::Agy] {
        let d = doc(provider, &[turn(User, Some("u1")), ended("a2"), turn(User, Some("u3")), runs(Some("a4")), runs(Some("a5")), turn(System, None)]);
        assert_eq!(at(&d, "2"), kept("a2", 2, "m2"));
        assert_eq!(at(&d, "3"), kept("u3", 3, "m2"), "an unanswered prompt seeds from the reply before it");
        assert_eq!(at(&d, "1"), Ok(("u1".into(), 1, None)), "no reply is kept");
        assert_eq!(at(&d, "4"), kept("a5", 5, "m5"), "outline shows #4–#5 as one reply under #4's id");
        assert_eq!(at(&d, "5"), at(&d, "00000004"), "whichever of its turns is named");
        assert_eq!(before(&d, "3"), kept("a2", 2, "m2"));
        assert_eq!(before(&d, "4"), kept("u3", 3, "m2"));
        assert_eq!(before(&d, "5"), kept("a4", 4, "m4"), "an exclusive cut may split a reply");
        let why = at(&d, "6").unwrap_err();
        assert_eq!(why, "no fork can end on turn #6 00000006 (system). The nearest turn it can end on is #5 00000005: --at 00000005");
    }
}

#[test]
fn a_cli_that_cuts_turns_refuses_a_prompt_and_an_unfinished_reply() {
    for provider in [Provider::Codex, Provider::OpenCode] {
        let cli = provider.label();
        let d = doc(provider, &[turn(User, None), ended("t1"), turn(User, None), ended("t2"), turn(User, None), runs(None)]);
        assert_eq!(at(&d, "2"), kept("t1", 2, "m2"));
        assert_eq!(before(&d, "3"), kept("t1", 2, "m2"), "a prompt is dropped on every CLI");
        assert_eq!(before(&d, "5"), kept("t2", 4, "m4"));
        assert_eq!(
            at(&d, "3").unwrap_err(),
            format!(
                "turn #3 00000003 is a prompt, and {cli} forks only where a turn ended: use --before 00000003 to drop it and what follows. \
                 The nearest turn it can end on is #2 00000002: --at 00000002"
            )
        );
        let why = at(&d, "6").unwrap_err();
        assert!(why.starts_with(&format!("turn #6 00000006 has not finished, and {cli}")) && why.ends_with("--at 00000004"), "{why}");
        let why = at(&d, "1").unwrap_err();
        assert!(why.ends_with("--at 00000002"), "with none before it, the next one: {why}");
        assert_eq!(latest(&d), kept("t2", 4, "m4"), "the running turn is left out");
    }
}

/// A prompt steered into a running turn has no cut just before it: the closest one would drop what the turn did first.
#[test]
fn a_cut_that_would_drop_more_than_asked_is_refused() {
    let d = doc(Provider::Codex, &[turn(User, None), ended("t1"), turn(User, None), runs(None), turn(User, None), ended("t2")]);
    let why = before(&d, "5").unwrap_err();
    assert!(why.contains("would also drop turn #4 00000004") && why.ends_with("--at 00000002"), "{why}");
    // What the user ran beside the turns, and lines that are no message, are no reason to refuse.
    let d = doc(Provider::OpenCode, &[turn(User, None), ended("t1"), turn(Interrupt, None), turn(Bash, None), turn(System, None), turn(User, None)]);
    assert_eq!(before(&d, "6"), kept("t1", 2, "m2"));
}

#[test]
fn nothing_precedes_the_first_turn() {
    for provider in Provider::ALL {
        let d = doc(provider, &[turn(System, None), turn(User, None), ended("a")]);
        for first in ["1", "2"] {
            let why = before(&d, first).unwrap_err();
            assert!(why.starts_with("nothing comes before turn") && why.contains("`ccm session spawn`"), "{why}");
        }
    }
}

#[test]
fn a_call_is_no_cut_and_neither_are_two() {
    let d = doc(Provider::Claude, &[turn(User, Some("u")), runs(Some("a"))]);
    for why in [at(&d, "2.1"), before(&d, "2.1")] {
        assert_eq!(why.unwrap_err(), "00000002.1 is a tool call, and a fork keeps whole turns: name its turn, 00000002");
    }
    assert!(asked(&d, Some("1"), Some("2")).unwrap_err().contains("give one"));
    assert!(at(&d, "9").unwrap_err().contains("no turn #9"));
}

#[test]
fn a_codex_fork_names_its_parent_for_the_turns_it_inherited() {
    let mut d = doc(Provider::Codex, &[turn(User, None), ended("t9")]);
    d.forked_from = Some("parent-id".into());
    for why in [at(&d, "7"), at(&d, "abcdef99"), before(&d, "abcdef99"), before(&d, "1")] {
        let why = why.unwrap_err();
        assert!(why.contains("fork parent-id"), "{why}");
    }
    let mut empty = doc(Provider::Codex, &[]);
    empty.forked_from = Some("parent-id".into());
    assert!(latest(&empty).unwrap_err().contains("fork parent-id"));
}

#[test]
fn with_no_address_a_fork_ends_after_the_last_finished_reply() {
    let start = [turn(User, Some("u1")), ended("a2")];
    let cases: [(&str, &[Row], usize); 10] = [
        ("idle", &[], 2),
        ("a prompt not answered yet", &[turn(User, Some("u3"))], 2),
        ("a running call", &[turn(User, Some("u3")), runs(Some("a4"))], 2),
        ("a prompt sent into the running turn", &[turn(User, Some("u3")), runs(Some("a4")), turn(User, Some("u5"))], 2),
        ("a stopped reply", &[turn(User, Some("u3")), runs(Some("a4")), turn(Interrupt, None)], 4),
        ("a reply an API error ended", &[turn(User, Some("u3")), runs(Some("a4")), turn(ApiError, None)], 4),
        ("a `!` command after it", &[turn(Bash, Some("b3")), turn(System, None)], 3),
        ("a compaction after it", &[turn(Recap, Some("r3"))], 3),
        ("a notice that started a turn", &[turn(Task, Some("n3")), runs(Some("a4"))], 2),
        ("a peer's message", &[turn(Bash, Some("b3")), turn(Peer, Some("p4"))], 3),
    ];
    for (what, more, want) in cases {
        for provider in [Provider::Claude, Provider::Agy] {
            let d = doc(provider, &[&start, more].concat());
            assert_eq!(latest(&d).map(|(_, n, _)| n), Ok(want), "{what}");
        }
    }
    let d = doc(Provider::Claude, &[turn(User, Some("u1")), runs(Some("a2"))]);
    assert_eq!(latest(&d).unwrap_err(), "session s has no finished reply to fork after. The nearest turn it can end on is #2 00000002: --at 00000002");
}

/// Claude's own lines: a tool result ends no reply, and one goes on past a hook's line.
#[test]
fn claude_s_stop_reasons_say_which_reply_ended() {
    let mut l = Lines::new();
    l.user("a1", "go").stop("end_turn").assistant("b1", "done", &[]).user("a2", "more").stop("tool_use");
    l.assistant("b2", "Looking.", &[("t1", "Bash", json!({ "command": "ls" }))]);
    assert_eq!(latest(&l.doc()).unwrap().0, uid("b1"), "the call still runs");
    l.result("c2", "t1", "files", false);
    let d = l.doc();
    assert_eq!(latest(&d).unwrap().0, uid("b1"), "the model has not said more yet");
    assert_eq!(at(&d, "4").unwrap().0, uid("c2"), "a reply's cut takes its results along, past the id it goes by");
    l.attachment("d1").stop("end_turn").assistant("b3", "Two files.", &[]);
    let d = l.doc();
    assert_eq!(latest(&d).unwrap(), (uid("b3"), 4, Some("claude-test".into())));
    assert_eq!(at(&d, "b2b2b2b2"), latest(&d), "by the id outline shows, the whole reply");
}

#[test]
fn a_claude_line_with_no_stop_reason_ended_when_the_user_went_on() {
    let mut l = Lines::new();
    l.user("a1", "go").assistant("b1", "done", &[]);
    assert!(latest(&l.doc()).is_err(), "it may still be writing");
    l.user("a2", "thanks");
    assert_eq!(latest(&l.doc()).unwrap().0, uid("b1"));
}

#[test]
fn a_claude_bash_line_is_cut_after_its_output() {
    let mut l = Lines::new();
    l.stop("end_turn").user("a1", "go").assistant("b1", "ok", &[]);
    l.user("e1", "<bash-input>ls</bash-input>").user("e2", "<bash-stdout>files</bash-stdout><bash-stderr></bash-stderr>");
    let d = l.doc();
    assert_eq!((d.turns[2].kind, latest(&d).unwrap().0), (Bash, uid("e2")));
}

#[test]
fn agy_s_steps_say_which_reply_ended() {
    let root = temp_root("fork-point");
    let mut f = Fixture::new(&root, Uuid::new_v4(), "/work/app");
    let step = |f: &Fixture, i| crate::store::agy::agy_step_uuid(f.cid, i).to_string();
    let read = |f: &mut Fixture| Doc::open(&f.write().db).unwrap();
    let ls = [("run_command", json!({ "CommandLine": "ls" }))];
    f.user("go").planner("done", &[]).user("more").planner("", &ls);
    assert_eq!(latest(&read(&mut f)).unwrap().0, step(&f, 1), "its call has no result");
    assert_eq!(at(&read(&mut f), "3").unwrap().0, step(&f, 2), "a prompt");
    f.result("files");
    let d = read(&mut f);
    assert_eq!((latest(&d).unwrap().0, at(&d, "4").unwrap().0), (step(&f, 1), step(&f, 4)), "the reply goes on after a result");
    f.planner("Two files.", &[]);
    assert_eq!(latest(&read(&mut f)).unwrap().0, step(&f, 5));
    f.user("again").planner("Half", &[]).generating();
    assert_eq!(latest(&read(&mut f)).unwrap().0, step(&f, 5), "a reply agy is still writing");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn codex_forks_at_the_turns_that_ended() {
    let root = Root::of(&[]);
    let path = root.dir.join("rollout-2026-12-30T00-00-00-01a2c802-b472-7223-a324-f2a611973418.jsonl");
    let event = |payload: Value| ("event_msg", payload);
    let item = |t: &str, id: &str, kind: &str, part: &str| {
        event(json!({ "type": "item_completed", "turn_id": t, "item": { "type": kind, "id": id, "content": [{ "type": part, "text": "words" }] } }))
    };
    let begin = |t: &str, model: &str| {
        [event(json!({ "type": "task_started", "turn_id": t })), ("turn_context", json!({ "turn_id": t, "model": model, "effort": "low" }))]
    };
    let (one, two, three) = ("aaaaaaaa-1", "bbbbbbbb-2", "cccccccc-3");
    let mut lines = vec![("session_meta", json!({ "id": "01a2c802-b472-7223-a324-f2a611973418", "cwd": "/w", "cli_version": "0.180.0" }))];
    lines.extend(begin(one, "gpt-a"));
    lines.extend([item(one, "11111111", "UserMessage", "text"), item(one, "m1", "AgentMessage", "Text"), event(json!({ "type": "task_complete", "turn_id": one }))]);
    lines.extend(begin(two, "gpt-b"));
    lines.extend([item(two, "22222222", "UserMessage", "text"), item(two, "m2", "AgentMessage", "Text"), event(json!({ "type": "turn_aborted", "turn_id": two }))]);
    lines.extend(begin(three, "gpt-c"));
    lines.extend([item(three, "33333333", "UserMessage", "text"), item(three, "m3", "AgentMessage", "Text")]);
    let lines: Vec<String> = lines.into_iter().enumerate().map(|(n, (kind, p))| codex_line(&json!("2026-12-30T00:00:00Z"), n as u64, kind, p)).collect();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let d = Doc::open(&path).unwrap();
    let points: Vec<Option<&str>> = d.turns.iter().map(|t| t.fork.as_deref()).collect();
    assert_eq!(points, [None, Some(one), None, Some(two), None, None]);
    assert_eq!(latest(&d), kept(two, 4, "gpt-b"), "a stopped turn ended; the running one did not");
    assert_eq!(before(&d, "33333333"), kept(two, 4, "gpt-b"));
    assert!(at(&d, "22222222").unwrap_err().contains("use --before 22222222"));
}

#[test]
fn opencode_forks_at_its_idle_rows() {
    let dir = tempfile_dir();
    let store = Store::at(&dir);
    let mut talk = store.begin("ses_fork", "/w", 1_790_000_000_000);
    talk.user("one").reply("first", &[]).idle("succeeded");
    let end = |talk: &crate::store::opencode::testkit::Talk<'_>| crate::store::opencode::ids::message_uuid(&talk.newest("idle")).to_string();
    let first = end(&talk);
    talk.user("two").reply("half", &[]);
    let d = Doc::open(&talk.session.path()).unwrap();
    assert_eq!(latest(&d), kept(&first, 2, "stub/m"));
    assert_eq!(before(&d, "3"), kept(&first, 2, "stub/m"));
    assert!(at(&d, "4").unwrap_err().contains("has not finished"));
    talk.idle("interrupted");
    let d = Doc::open(&talk.session.path()).unwrap();
    assert_eq!(latest(&d), kept(&end(&talk), 4, "stub/m"));
    std::fs::remove_dir_all(&dir).ok();
}

fn tempfile_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ccm-fork-point-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
