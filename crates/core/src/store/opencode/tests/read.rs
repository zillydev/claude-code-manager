//! Rows to turns, one recorded database at a time.

use super::draw::draw;
use super::*;
use crate::image_file::image_from_base64;
use crate::session::reader::{Doc, Kind};
use crate::session::render::{RenderedBlock, RenderedTurn};
use crate::store::recorded::{Compacted, Usage};
use crate::store::Generating;

fn drawn(fixture: &str, title: &str) -> String {
    draw(&read(&Store::of(&[fixture]).titled(title)).unwrap())
}

#[test]
fn each_prompt_draws_with_the_requests_that_answered_it_as_one_reply() {
    insta::assert_snapshot!(drawn("multi", "My own name"), @r#"
    user "Say hello again"
    stub/m
      thinks "The user wants a greeting. "
      "Hello there. "
      ends
    "#);
    let store = Store::of(&["multi"]);
    insta::assert_snapshot!(draw(&read(&store.session(PROMPTED[0])).unwrap()), @r#"
    user "Say hello"
    stub/m
      thinks "The user wants a greeting. "
      "Hello there. "
      ends
    user "Which year is it?"
    stub/m
      "I will run it. "
      shell(echo 2026) ok "2026\n"
      "It printed 2026. "
      ends
    user "Think harder"
    stub/m high
      "Thought about it. "
      ends
    user "Only plan"
    stub/n
      "Here is a plan. "
      ends
    "#);
}

#[test]
fn every_tool_draws_with_what_it_returned() {
    insta::assert_snapshot!(drawn("tools", "Every tool"), @r##"
    user "Use every tool"
    stub/m
      "Calling shell. "
      shell(echo out; echo err >&2; exit 3) failed "out\nerr\nExit code: 3"
      "Calling read. "
      read(a.txt) ok "Read file a.txt, lines 1-2\n1: alpha\n2: beta\n[Output truncate"…
      "Calling read. "
      read(.) ok "Read directory ., entries 1-6\n.git/\n.opencode/\na.txt\ndot.png"…
      "Calling read. "
      read(dot.png) ok "Image read successfully: dot.png [image/png]" + 1 image
      "Calling read. "
      read(missing.txt) failed "File not found: missing.txt"
      "Calling write. "
      write(new.txt) ok "Created file successfully: new.txt"
      "Calling edit. "
      edit(a.txt) ok "Edited a.txt (1 replacement)" a.txt@1
      "Calling edit. "
      edit(a.txt) failed "Could not find oldString in a.txt. It must match exactly, in"…
      "Calling glob. "
      glob(*.txt) ok "/Users/dev/project/new.txt\n/Users/dev/project/a.txt\n/Users/d"…
      "Calling grep. "
      grep(alpha) ok "Found 1 matches\n/Users/dev/project/a.txt:\n  Line 1: alpha\n"
      "Calling webfetch. "
      webfetch(http://127.0.0.1:62882/page) ok "# Title\n\nBody text"
      "Calling skill. "
      skill(greet) ok "<skill_content name=\"greet\">\n# Skill: greet\n\nSay hello polit"…
      "Calling todowrite. "
      todowrite(First) ok "Todos updated: 0/1 completed, 1 in progress. In progress: \"F"…
      "Calling nosuchtool. "
      nosuchtool({"x":1}) failed "No tool named \"nosuchtool\" is currently available. Please us"…
      "Calling execute. "
      execute(const r = await tools.opencode.models({}); return Object.keys(r)) ok "[\"total\",\"next\",\"providers\"]"
      "Calling shell. "
      shell(yes line | head -3000) ok "line\nline\nline\nline\nline\nline\nline\nline\nline\nline\nline\nline\n"…
      "All used. "
      ends
    user "Two at once"
    stub/m
      shell(echo a) ok "a\n"
      shell(echo b) ok "b\n"
      "Both ran. "
      ends
    user "Ask me"
    stub/m
      question(Which colour?) ok "User has answered your questions: \"Which colour?\"=\"Red\", \"Wh"…
      "Noted. "
      ends
    user "Ask again"
    stub/m
      question(Go on?) failed "The user dismissed this question"
      ends
    stopped
    ! echo from the user -> "from the user"
    "##);
    insta::assert_snapshot!(drawn("tools", "Patches"), @r#"
    user "Patch files"
    stub/gpt-9
      patch(added.txt, a.txt, gone.txt, old.txt) ok "Success. Updated the following files:\nA added.txt\nM a.txt\nD "… new added.txt@1 a.txt@1 gone.txt@1 moved.txt@1
      "Patched. "
      ends
    "#);
}

/// OpenCode stores a script that threw and a command that was killed as completed calls.
#[test]
fn a_completed_call_or_command_that_went_wrong_draws_as_failed() {
    insta::assert_snapshot!(drawn("ends", "Bad ends"), @r#"
    user "Fail in every way"
    stub/m
      "Killing it. "
      shell(echo dying; kill -9 $$) failed "dying\nExit code: 137 (SIGKILL)"
      "Throwing. "
      execute(throw new Error('bad now')) failed "Error: bad now\n    at <program>:1:7"
      "All failed. "
      ends
    ! echo mine; exit 3 -> "mine" failed "Command exited with code 3"
    ! echo cut; sleep 20 -> "Shell command output is no longer available." failed "Command cancelled"
    "#);
    let shown = |metadata: &str| {
        let state = format!(r#"{{"status":"completed","input":{{}},"content":[],"metadata":{metadata}}}"#);
        call::shown(&serde_json::from_str(&state).unwrap(), &call::Media::unloaded()).unwrap().is_error
    };
    for failed in [r#"{"exit":3}"#, r#"{"signal":"SIGTERM"}"#, r#"{"timeout":true}"#, r#"{"killed":true}"#, r#"{"error":true}"#] {
        assert!(shown(failed), "{failed}");
    }
    for fine in [r#"{"exit":0}"#, r#"{"error":false}"#, r#"{"timeout":5000}"#, "{}"] {
        assert!(!shown(fine), "{fine}");
    }
    let store = Store::of(&["ends"]);
    store.writer.execute(r#"update session_message set data = json_set(data, '$.status', 'timeout') where type = 'shell'"#, []).unwrap();
    assert_eq!(draw(&read(&store.titled("Bad ends")).unwrap()).matches("failed \"Command timed out\"").count(), 2);
}

#[test]
fn a_failure_draws_once_and_a_stop_ends_the_reply_it_cut() {
    let store = Store::of(&["failures"]);
    let all: Vec<String> = store.every().iter().map(|s| read(s).unwrap()).map(|r| format!("== {}\n{}", r.rendered.title, draw(&r))).collect();
    insta::assert_snapshot!(all.join("\n"), @r#"
    == Be refused
    user "Be refused"
    error "The stand-in rejects this."
    == No key
    user "No key"
    error "Bad key"
    == Retry once
    user "Retry once"
    stub/m
      "Worked the second time. "
      ends
    == Break off
    user "Break off"
    stub/m
      "Half a rep "
    error "OpenAI Chat stream ended without finish_reason"
    stub/m
      "Whole reply. "
      ends
    == Waiting to retry
    user "Keep retrying"
    stub/m
      "Got there. "
      ends
    == Stopped mid-text
    user "Carry on first"
    stub/m
      "Carrying on. "
      ends
    user "Talk for long"
    stub/m
      "word word word word word word word word word word word word "…
      ends
    stopped
    user "Carry on"
    stub/m
      "Carrying on. "
      ends
    == Stopped mid-tool
    user "Run for long"
    stub/m
      "Starting. "
      shell(echo begun; sleep 30) failed "begun\n\n[full output saved to /Users/dev/data/opencode/shell/"…
      ends
    stopped
    == Its server died
    user "Die midway"
    "#);
}

/// OpenCode quit in the middle of both turns, so nothing ended them.
#[test]
fn a_turn_nothing_ended_offers_no_fork() {
    insta::assert_snapshot!(drawn("quit_midturn", "Quit mid-text"), @r#"
    user "Slow"
    stub/m
      "word word word word word word word word word word word word "…
    "#);
    insta::assert_snapshot!(drawn("quit_midturn", "Quit mid-tool"), @r#"
    user "Sleep"
    stub/m
      shell(sleep 20) failed "Tool execution interrupted"
    "#);
}

#[test]
fn a_running_call_draws_only_for_a_reader_with_no_stream_of_its_own() {
    for (fixture, title, call) in [("running_tool", "Stopped mid-tool", 1), ("asking", "Every tool", 0)] {
        let session = Store::of(&[fixture]);
        let session = (session.titled(title), session);
        let last = |generating| opened(&session.0, generating).turns.pop().unwrap();
        let RenderedTurn::Assistant { blocks, uuids, .. } = last(Generating::Draw) else { panic!("{title}: no reply is drawn") };
        let Some(RenderedBlock::ToolCall { id, result: None, .. }) = blocks.last() else { panic!("{title}: the call is not drawn as running") };
        assert_eq!(blocks.len(), call + 1);
        assert!(!uuids.contains(id), "{title}: the live call would be retired before its row draws");
        match last(Generating::Leave) {
            RenderedTurn::Assistant { blocks, uuids: left, .. } if call == 1 => assert_eq!((blocks.len(), left), (1, uuids)),
            RenderedTurn::User { .. } if call == 0 => {}
            other => panic!("{title}: {other:?}"),
        }
    }
}

/// The row of a block still streaming holds no text, and a reply of that alone is not there yet.
#[test]
fn a_reply_shows_once_a_block_of_it_is_whole() {
    let store = Store::of(&["running_text"]);
    let session = store.titled("Stopped mid-text");
    let turns = || read(&session).unwrap().rendered.turns;
    assert!(matches!(turns().last(), Some(RenderedTurn::User { text, .. }) if text == "Talk for long"));
    let message = "msg_2bc22fccc0015N8tnVLQYp51Ic";
    let set = |sql: &str| assert_eq!(store.writer.execute(sql, [message]).unwrap(), 1);
    set(r#"update session_part set data = '{"type":"text","text":"word "}' where message_id = ?1"#);
    let Some(RenderedTurn::Assistant { uuids, .. }) = turns().pop() else { panic!("a whole block is drawn") };
    assert_eq!(uuids, [ids::message_uuid(message), ids::part_uuid(message, 0)].map(|u| u.to_string()));
    // Cut before it said anything, the block is listed all the same: the live one it was has to go.
    set(r#"update session_part set data = '{"type":"text","text":""}' where message_id = ?1"#);
    set(r#"update session_message set data = json_set(data, '$.time.completed', 1798452740789) where id = ?1"#);
    let Some(RenderedTurn::Assistant { uuids: cut, blocks, .. }) = turns().pop() else { panic!("the cut block has no turn") };
    assert_eq!((cut, blocks.len()), (uuids, 0));
}

#[test]
fn a_steer_and_a_queued_prompt_share_the_turn_and_its_one_end() {
    insta::assert_snapshot!(drawn("steer", "Steered"), @r#"
    user "Go slowly"
    stub/m
      "Slow. "
      shell(sleep 2; echo slow) ok "slow\n"
    user "Steer words"
    stub/m
      "Took the steer. "
    user "Then this"
    stub/m
      "Queued one done. "
      ends
    "#);
    let store = Store::of(&["steer"]);
    let last = "delete from session_message where type = 'assistant' and seq = 25";
    assert_eq!(store.writer.execute(last, []).unwrap(), 1);
    let unanswered = draw(&read(&store.titled("Steered")).unwrap());
    assert!(unanswered.ends_with("user \"Then this\"") && !unanswered.contains("ends\n"), "a fork after an earlier reply would keep the prompt: {unanswered}");
}

#[test]
fn a_command_the_user_runs_beside_a_turn_leaves_its_reply_the_fork_point() {
    let store = Store::of(&["background"]);
    let session = store.titled("Background job");
    let beside = r#"insert into session_message values ('msg_1', ?1, 'shell', 20, 0, 0, '{"command":"ls","output":{"output":"a"}}')"#;
    store.writer.execute(beside, [&session.id]).unwrap();
    let drawn = draw(&read(&session).unwrap());
    assert!(drawn.contains("\"It is running. \"\n  ends\n! ls -> \"a\"\ntask completed"), "{drawn}");
}

#[test]
fn a_background_result_and_a_nudge_draw_but_no_message_meant_for_the_model_alone() {
    insta::assert_snapshot!(drawn("background", "Background job"), @r#"
    user "Start it"
    stub/m
      "Starting. "
      shell(echo begun; sleep 3; echo ended) ok "Command moved to the background (shell ID: sh_2bc2352ad0017a"…
      "It is running. "
      ends
    task completed "echo begun; sleep 3; echo ended" "begun\nended"
    stub/m
      "It ended. "
      ends
    "#);
    insta::assert_snapshot!(drawn("skills", "Skills and commands"), @r#"
    command /greet
    stub/m
      "Greeted. "
      ends
    user "Reviewed this please"
    stub/m
      "Reviewed it. "
      ends
    user "Use it"
    stub/m
      "Greeted. "
      ends
    system "A nudge"
    stub/m
      "Nudged. "
      ends
    user "Use it again"
    stub/m
      "Used. "
      ends
    "#);
    insta::assert_snapshot!(drawn("subagents", "Parent"), @r#"
    user "Delegate"
    stub/m
      "Delegating. "
      subagent(Outer task) ok "The subagent is working in the background (sessionID: ses_d4"…
      "Launched it. "
      ends
    task completed "Outer task" "Waiting for the inner one. \n\nBackground work still running:\n"…
    stub/m
      "Launched it. "
      ends
    task completed "Outer task" "Outer finished. "
    stub/m
      "Launched it. "
      ends
    user "Follow up"
    stub/m
      "Fine. "
      ends
    "#);
    let store = Store::of(&["skills"]);
    let session = store.titled("Skills and commands");
    let before = draw(&read(&session).unwrap());
    for (n, row) in [
        r#"{"text":"Continue.","description":"Continuing after restart","metadata":{"notice":"restart"}}"#,
        r#"{"text":"The following shell command was executed by the user:\n<background-result>","metadata":{"source":"shell"}}"#,
        r#"{"text":"<fork-notice>\nThis is a fork.\n</fork-notice>","description":"Fork notice"}"#,
    ]
    .iter()
    .enumerate()
    {
        let sql = "insert into session_message values (?1, ?2, 'synthetic', ?3, 0, 0, ?4)";
        store.writer.execute(sql, rusqlite::params![format!("msg_{n}"), session.id, 100 + n, row]).unwrap();
    }
    assert_eq!(draw(&read(&session).unwrap()), before);
}

#[test]
fn every_kind_of_background_job_draws_how_it_ended_and_what_it_said() {
    insta::assert_snapshot!(drawn("ends", "Background work"), @r#"
    user "Work beside"
    stub/m
      execute(return 'the answer is ' + (40 + 2)) ok "Script cm_2bd8a5764001WBRvnQN7hbmCMX started in the backgrou"…
      execute(throw new Error('bad script')) ok "Script cm_2bd8a5766001zsj4A1WmvRecDx started in the backgrou"…
      subagent(count files) ok "The subagent is working in the background (sessionID: ses_d4"…
    task completed "Script" "the answer is 42"
    task failed "Script" "Error: bad script\n    at <program>:1:7"
    stub/m
      "Noted. "
    task failed "count files" "The stand-in rejects this."
    stub/m
      "Noted. "
      ends
    "#);
    let store = Store::of(&["background"]);
    let session = store.titled("Background job");
    let command = "cat > page <<EOF\n<b class=\"x\">\n</b>\nEOF";
    let sql = "update session_message set data = json_set(data, '$.description', ?1, '$.text', ?2) where type = 'synthetic'";
    let text = format!("<background-result kind=\"shell\" id=\"sh_1\" state=\"completed\" command=\"{command}\">\nmade it\n\n</background-result>");
    store.writer.execute(sql, [command, &text]).unwrap();
    let result = read(&session).unwrap().rendered.turns.into_iter().find_map(|t| match t {
        RenderedTurn::TaskNotification { result, .. } => Some(result),
        _ => None,
    });
    assert_eq!(result.as_deref(), Some("made it"), "the command's own text is no part of it");
}

#[test]
fn a_compaction_divides_the_session_and_a_failed_one_says_why() {
    insta::assert_snapshot!(drawn("compacted", "Compacted"), @r###"
    user "First"
    stub/m
      "One. One. One. One. One. One. One. One. One. One. One. One. "…
      ends
    user "Second"
    stub/m
      "Two. "
      ends
    command /compact
    --- after 4
    summary "## Objective\n- Talk\n\n## Requirements\n- (none)\n\n## Decisions\n"…
    user "After"
    stub/m
      "After compaction. "
      ends
    "###);
    insta::assert_snapshot!(drawn("compacted", "Compaction failed"), @r#"
    user "Second"
    stub/m
      "Two. "
      ends
    command /compact -> "Compaction failed: Compaction summary did not match the requ"…
    "#);
    let store = Store::of(&["compacted"]);
    let doc = Doc::open(&store.titled("Compacted").path()).unwrap();
    assert_eq!(doc.segments, 2);
    let after: Vec<Kind> = doc.turns.iter().filter(|t| t.segment == 2).map(|t| t.kind).collect();
    assert_eq!(after, [Kind::Recap, Kind::User, Kind::Assistant], "its summary repeats what came before");
    let session = store.titled("Compacted");
    let reply = "delete from session_message where session_id = ?1 and seq > 28";
    store.writer.execute(reply, [&session.id]).unwrap();
    assert_eq!(read(&session).unwrap().rendered.stats.context_tokens, 0, "what a compaction left is not known before the next reply");
    let listed = super::super::discover::discover(&store.home).unwrap().sessions;
    assert_eq!(listed.iter().find(|s| s.id == session.id).map(|s| s.total_tokens), Some(0));
}

#[test]
fn a_staged_revert_hides_the_messages_it_takes_back() {
    let store = Store::of(&["reverts"]);
    let staged = store.titled("Revert staged");
    insta::assert_snapshot!(draw(&read(&staged).unwrap()), @r#"
    user "Write a file"
    stub/m
      write(made.txt) ok "Wrote file successfully: made.txt"
      "Made it. "
      ends
    "#);
    assert_eq!(Doc::open(&staged.path()).unwrap().abandoned, 3, "a prompt and two replies");
    assert_eq!(read(&staged).unwrap().rendered.latest_prompt.as_deref(), Some("Write a file"));
    let cleared = read(&store.titled("Revert cleared")).unwrap();
    assert_eq!(cleared.rendered.turns.len(), 4);
}

/// Red in `media`, by the name OpenCode stores the same bytes under in `media_blob`.
const RED: &str = "97a3a410c9bca540512251c37ce63982edccbed54c6f2e1d06ec717b9f753e29";

#[test]
fn a_picture_is_read_from_the_row_or_from_its_blob_wherever_the_database_is() {
    use base64::Engine;
    let inline = Store::of(&["media"]);
    insta::assert_snapshot!(draw(&read(&inline.titled("Pictures")).unwrap()), @r#"
    user "Look at this" + 1 image
    stub/m
      "A red square. "
      ends
    user "Read the picture"
    stub/m
      read(blue.png) ok "Image read successfully: blue.png [image/png]" + 1 image
      "Blue. "
      ends
    user "Again" + 1 image
    stub/m
      "Same one. "
      ends
    "#);
    let open = |store: &Store, home: &Home| {
        let session = Locator { db: home.db.clone(), ..store.titled("Pictures") };
        transcript::open(&session.path(), String::new(), Generating::Draw, &call::Media::of(home)).unwrap().turns
    };
    let pictures = |turn: &RenderedTurn| match turn {
        RenderedTurn::User { images, .. } => images.iter().map(|i| (i.media_type.clone(), i.data.clone())).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let prompt = |store: &Store| pictures(&open(store, &store.home)[0]);
    let red = prompt(&inline);
    assert_eq!(red.len(), 1, "the attached text is no picture");
    assert!(image_from_base64(&red[0].0, &red[0].1).is_some());

    let blobs = Store::of(&["media_blob"]);
    assert_eq!(prompt(&blobs), []);
    let RenderedTurn::Assistant { blocks, .. } = &open(&blobs, &blobs.home)[3] else { panic!("no reply") };
    let Some(RenderedBlock::ToolCall { result: Some(result), .. }) = blocks.first() else { panic!("no call") };
    assert_eq!(result.text, "Image read successfully: blue.png [image/png]\nImage unavailable");
    let counted = draw(&read(&blobs.titled("Pictures")).unwrap());
    assert!(counted.contains("user \"Look at this\" + 1 image\n"), "a reader of the text only counts them: {counted}");
    std::fs::create_dir(blobs.home.data.join("blobs")).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(&red[0].1).unwrap();
    std::fs::write(blobs.home.data.join("blobs").join(RED), bytes).unwrap();
    assert_eq!(prompt(&blobs), red);
    let elsewhere = tempfile::TempDir::new().unwrap();
    let moved = Home { db: elsewhere.path().join("mine.db"), ..blobs.home.clone() };
    blobs.writer.execute("vacuum into ?1", [moved.db.to_str().unwrap()]).unwrap();
    assert_eq!(pictures(&open(&blobs, &moved)[0]), red, "`OPENCODE_DB` moves the database alone");
    // A name that is no hash is a path into the user's files.
    std::fs::write(blobs.home.data.join("secret"), b"\x89PNG").unwrap();
    let outside = "update session_message set data = replace(data, 'media:' || ?1, 'media:../secret')";
    blobs.writer.execute(outside, [RED]).unwrap();
    assert_eq!(prompt(&blobs), []);
}

#[test]
fn parts_inside_the_message_read_as_part_rows_do() {
    insta::assert_snapshot!(drawn("whole", "Whole messages"), @r#"
    user "Go"
    stub/m
      thinks "Think. "
      "Hi. "
      shell(echo a) ok "a\n"
      "Done. "
      ends
    "#);
    let store = Store::of(&["whole"]);
    let read = read(&store.titled("Whole messages")).unwrap();
    let RenderedTurn::Assistant { uuids, .. } = &read.rendered.turns[1] else { panic!("no reply") };
    let first = "msg_2bc22c344001D0BduGmIIRhzxE";
    let second = "msg_2bc22c3c4001zfViCzjy50MY9s";
    let part = |index| ids::part_uuid(first, index);
    let want = [ids::message_uuid(first), part(0), part(1), part(2), ids::message_uuid(second), ids::part_uuid(second, 0)];
    assert_eq!(uuids, &want.map(|u| u.to_string()));
}

#[test]
fn a_version_1_session_reads_under_the_names_tools_have_now() {
    let store = Store::of(&["legacy"]);
    let session = store.session("ses_3a1b2c3d4ffeAAAAAAAAAAAAAA");
    let r = read(&session).unwrap();
    insta::assert_snapshot!(draw(&r), @r#"
    user "Old prompt a"
    stub/m high
      thinks "Old thought"
      "Old reply"
      shell(ls) ok "a.txt\n"
      edit(/Users/dev/project/a.txt) ok "Edit applied successfully." /Users/dev/project/a.txt@1
      todowrite({"todos":[]}) ok "[]"
      patch(b.txt, a.txt) ok "Success. Updated the following files:\nA b.txt\nM c.txt" new b.txt@1 c.txt@1
    "#);
    assert_eq!(r.rendered.title, "Old prompt a", "its placeholder title is no name");
    assert_eq!(r.recorded.ended, Some(true), "it has no message ending its turns");
    let call = |name: &str, input: &str| {
        let sql = "update session_message set data = json_set(data, '$.content[2].name', ?2, '$.content[2].state.input', json(?3)) where session_id = ?1 and seq = 1";
        store.writer.execute(sql, [&session.id, name, input]).unwrap();
        let doc = Doc::open(&session.path()).unwrap();
        let call = doc.model_calls().next().unwrap().clone();
        (call.name, call.input.to_string())
    };
    let now = |name: &str, input: &str| (name.to_owned(), input.to_owned());
    assert_eq!(call("task", r#"{"subagent_type":"explore"}"#), now("subagent", r#"{"agent":"explore"}"#));
    assert_eq!(call("apply_patch", r#"{"patchText":"x"}"#), now("patch", r#"{"patchText":"x"}"#));
    assert_eq!(call("skill", r#"{"name":"greet"}"#), now("skill", r#"{"id":"greet"}"#));
    assert_eq!(call("mcp_notes", r#"{"filePath":"a","name":"b"}"#), now("mcp_notes", r#"{"filePath":"a","name":"b"}"#), "another tool's are its own");
}

#[test]
fn a_recording_counts_what_its_own_turns_and_nothing_else_used() {
    let used = |store: &Store, title: &str| {
        let r = read(&store.titled(title)).unwrap();
        let turns: u64 = r.recorded.turns.iter().filter_map(|t| t.usage).map(|u| u.input + u.output).sum();
        let t = &r.rendered.stats.tokens;
        (turns, r.recorded.loose, t.input + t.cache_read + t.output)
    };
    let usage = |input, cached, output| Usage { input, cached, output, cache_write: 0 };
    let store = Store::of(&["compacted", "reverts", "fork", "multi"]);
    assert_eq!(used(&store, "Compacted"), (5310, usage(900, 0, 90), 6300), "the compaction");
    assert_eq!(used(&store, "Revert committed"), (210, usage(200, 80, 10), 420), "the replies it deleted");
    assert_eq!(used(&store, "My own name"), (132, usage(100, 40, 5), 237), "the request for its title");
    let fork = store.titled("Stub title (fork #2)");
    let parent = read(&store.titled("Compacted (fork #1)")).unwrap();
    assert_eq!((parent.recorded.loose, parent.rendered.stats.duration_secs, parent.rendered.event_count), (Usage::default(), None, 0));
    assert!(parent.recorded.turns.iter().any(|t| t.usage.is_some_and(|u| u.output > 0)), "a copied turn keeps its parent's");
    let own = read(&fork).unwrap();
    assert_eq!((own.rendered.event_count, own.rendered.stats.models[0].turn_count), (2, 1));
    let title = "update session_v2 set tokens_input = tokens_input + 1000 where id = ?1";
    store.writer.execute(title, [&fork.id]).unwrap();
    assert_eq!(read(&fork).unwrap().recorded.loose, usage(1000, 0, 0), "what it copied is not its own");
    let recorded = crate::session::reader::stats::of(&store.titled("Compacted").path()).unwrap();
    assert_eq!(recorded.total_tokens(), Some(6220), "all the session's columns hold but what it read from the cache");
}

#[test]
fn a_turn_keeps_its_key_in_every_fork_even_one_taken_before_its_reply_ended() {
    let store = Store::of(&["fork", "fork_midturn"]);
    let keys = |session: Locator| read(&session).unwrap().recorded.turns.into_iter().map(|t| t.key.unwrap()).collect::<Vec<_>>();
    let parent = keys(store.session("ses_d43dcf06fffeKdQBEn15I5hbeq"));
    let fork = keys(store.session("ses_d43dcebfafferX98Pb2nC0s3cR"));
    assert_eq!((parent.len(), fork.len()), (6, 6));
    assert_eq!(parent[..4], fork[..4]);
    assert!(parent[4] != fork[4] && parent[5] != fork[5]);
    let (whole, cut) = (store.titled("Looks twice"), store.titled("Looks twice (fork #1)"));
    let calls = |session: &Locator| read(session).unwrap().recorded.calls.len();
    assert_eq!((calls(&whole), calls(&cut)), (2, 1));
    assert_eq!(keys(whole), keys(cut)[..2]);
}

#[test]
fn a_call_records_its_times_its_exit_code_and_the_context_it_added() {
    let store = Store::of(&["tools"]);
    let r = read(&store.titled("Every tool")).unwrap();
    let RenderedTurn::Assistant { blocks, .. } = &r.rendered.turns[1] else { panic!("no reply") };
    let Some(RenderedBlock::ToolCall { id, .. }) = blocks.get(1) else { panic!("no call") };
    let call = &r.recorded.calls[id];
    let ms = |t: Option<chrono::DateTime<chrono::Utc>>| t.unwrap().timestamp_millis();
    assert_eq!((ms(call.started), ms(call.completed), call.exit_code), (1798452728905, 1798452728980, Some(3)));
    assert_eq!(id, &ids::part_uuid("msg_2bc22d41c001zEPWLM3lXgj356", 1).to_string(), "the provider's own id repeats");

    let store = Store::of(&["fork"]);
    let session = store.session("ses_d43dcf06fffeKdQBEn15I5hbeq");
    let more = "update session_message set data = json_set(data, '$.tokens.input', 5000) where session_id = ?1 and seq = 27";
    store.writer.execute(more, [&session.id]).unwrap();
    let r = read(&session).unwrap();
    let added: Vec<_> = r.recorded.calls.values().filter_map(|c| c.context_tokens).map(|t| (t.tokens, t.exact)).collect();
    let before = match &r.rendered.turns[3] {
        RenderedTurn::Assistant { context_tokens, .. } => *context_tokens,
        other => panic!("{other:?}"),
    };
    assert_eq!((before, added), (Some(5000), vec![(4800, true)]));
}

/// Every sentence is one OpenCode 2.6.7 or ccm's own refusal left in a database.
#[test]
fn a_call_the_user_turned_down_or_stopped_is_no_failure_and_one_a_rule_refused_is() {
    let declined = |kind: &str, message: &str, metadata: &str| {
        let state = format!(r#"{{"status":"error","input":{{}},"error":{{"type":"{kind}","message":"{message}"}},"metadata":{metadata}}}"#);
        call::shown(&serde_json::from_str(&state).unwrap(), &call::Media::unloaded()).unwrap().declined
    };
    for (kind, message, metadata) in [
        ("aborted", "The user declined this tool call", "null"),
        ("aborted", "The user dismissed this question", "null"),
        ("permission.rejected", "Use make instead", "null"),
        ("tool.execution", "The user dismissed the question without answering.", "null"),
        ("tool.execution", "Command interrupted by the user before it started.", "null"),
        ("tool.execution", "x\\n\\nCommand interrupted by the user (shell ID: sh_1).", r#"{"interrupted":true}"#),
    ] {
        assert!(declined(kind, message, metadata), "{message}");
    }
    for (kind, message) in [
        ("aborted", "Tool execution interrupted: shell"),
        ("aborted", "Tool execution interrupted: subagent (sessionID: ses_1)"),
        ("aborted", "Permission request cancelled because the location shut down."),
        ("aborted", "Interaction cancelled because the location shut down"),
        ("aborted", "Interrupted by server restart."),
        ("permission.rejected", "Permission denied: shell"),
        ("permission.rejected", "Permission shell needs approval, and nobody is present to give it"),
        ("permission.rejected", "Blocked by configuration policy"),
        ("tool.execution", "File not found: missing.txt"),
        ("unknown", "ccm: This main copy changes only by merge."),
    ] {
        assert!(!declined(kind, message, r#"{"interrupted":false}"#), "{message}");
    }
    let stats = |fixture: &str, title: &str| {
        let stats = crate::session::reader::stats::of(&Store::of(&[fixture]).titled(title).path()).unwrap();
        (stats.calls, stats.failed)
    };
    assert_eq!(stats("failures", "Stopped mid-tool"), (1, 0));
    assert_eq!(stats("tools", "Every tool"), (20, 4), "all but the question the user dismissed");
}

/// OpenCode stores the user's Stop and its service's own end with the same words.
#[test]
fn a_call_cut_with_its_request_is_the_users_doing_only_where_their_stop_ended_the_turn() {
    let store = Store::of(&["cut_off"]);
    let cut = |title: &str| {
        let session = store.titled(title);
        let said = "select json_extract(data, '$.state.error.message') from session_part where session_id = ?1 and type = 'tool'";
        let said: String = store.writer.query_row(said, [&session.id], |r| r.get(0)).unwrap();
        (said, read(&session).unwrap().recorded.calls.into_values().map(|c| c.declined).collect::<Vec<_>>())
    };
    for (title, declined) in [("Question stopped", true), ("Command ended", false), ("Never resumed", false)] {
        assert_eq!(cut(title), ("Tool execution interrupted".to_owned(), vec![declined]), "{title}");
    }
    let end = |title: &str, outcome: &str| {
        let sql = "update session_message set data = json_set(data, '$.outcome', ?1) where type = 'idle' and session_id = ?2";
        store.writer.execute(sql, [outcome, &store.titled(title).id]).unwrap();
        cut(title).1
    };
    assert_eq!(end("Command ended", "interrupted"), [false], "they stopped the request that went on after it");
    assert_eq!(end("Question stopped", "failed"), [false], "a request the provider failed cuts its calls too");
    let is_cut = |message: &str| call::is_cut(&serde_json::json!({ "error": { "type": "aborted", "message": message } }));
    assert!(is_cut("Tool execution interrupted (sessionID: ses_1)"), "a subagent's names it");
    assert!(!is_cut("Tool execution interrupted: shell"), "the service was gone");
}

#[test]
fn a_call_records_the_subagent_it_reached() {
    let r = read(&Store::of(&["subagents"]).session("ses_d43dce4bbffedzAu3d91CrMvpX")).unwrap().recorded;
    let reached: Vec<_> = r.calls.into_values().map(|c| c.agent).collect();
    assert_eq!(reached, [Some("ses_d43dce3a6ffeSW0vBdy2AU7nQA".to_owned())]);
    let state = serde_json::from_str(r#"{"metadata":{"sessionID":"ses_1"}}"#).unwrap();
    assert_eq!(["subagent", "mcp_notes"].map(|tool| call::subagent(tool, &state)), [Some("ses_1"), None], "another tool's fields are its own");
}

#[test]
fn a_compaction_records_who_asked_for_it_and_the_context_it_emptied() {
    let found = |store: &Store, title: &str| {
        let r = read(&store.titled(title)).unwrap().recorded;
        let ms = |c: &Compacted| c.at.unwrap().timestamp_millis();
        r.compactions.iter().map(|c| (c.after, ms(c), c.trigger.clone(), c.context)).collect::<Vec<_>>()
    };
    let store = Store::of(&["compacted"]);
    let manual = Some("manual".to_owned());
    assert_eq!(found(&store, "Compacted"), [(Some(4), 1798452755580, manual.clone(), Some(100))], "after the `/compact` that asked for it");
    assert_eq!(found(&store, "Compaction failed"), [], "it emptied nothing");
    store.writer.execute("update session_message set data = json_set(data, '$.reason', 'auto') where type = 'compaction'", []).unwrap();
    assert_eq!(found(&store, "Compacted"), [(Some(3), 1798452755580, Some("auto".to_owned()), Some(100))]);
}

#[test]
fn how_a_turn_ended_and_how_long_it_ran_are_recorded() {
    let store = Store::of(&["multi", "failures"]);
    let r = read(&store.session(PROMPTED[0])).unwrap().recorded;
    let runs: Vec<_> = r.completions.iter().map(|c| (c.turn, c.duration_ms)).collect();
    assert_eq!(runs, [(1, 67), (3, 136), (5, 22), (7, 22)], "a model picked between turns begins none");
    let ended = |title: &str| read(&store.titled(title)).unwrap().recorded.ended;
    let every = ["Be refused", "Retry once", "Stopped mid-tool", "Its server died", "Named at birth"].map(ended);
    assert_eq!(every, [Some(false), Some(true), Some(false), Some(false), None]);
    let running = Store::of(&["running_text"]);
    let next = running.titled("Stopped mid-text");
    running.writer.execute("delete from session_message where session_id = ?1 and seq > 14", [&next.id]).unwrap();
    assert_eq!(read(&next).unwrap().recorded.ended, Some(false), "its turn has only begun");
    let stopped = read(&store.titled("Stopped mid-tool")).unwrap().recorded;
    assert_eq!(stopped.turns.iter().map(|t| t.interrupted).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!(stopped.completions, []);
}

#[test]
fn a_recording_has_one_entry_per_turn_of_its_doc() {
    for fixture in FIXTURES {
        let store = Store::of(&[fixture]);
        for session in store.every() {
            let (doc, recorded) = read(&session).unwrap().into_recorded();
            let at = format!("{fixture}: {}", session.id);
            assert_eq!(recorded.turns.len(), doc.turns.len(), "{at}");
            assert!(recorded.completions.iter().all(|c| c.turn < doc.turns.len()), "{at}");
            for (turn, record) in doc.turns.iter().zip(&recorded.turns) {
                assert_eq!(record.usage.is_some(), turn.kind == Kind::Assistant, "{at} {}", turn.n);
                assert_eq!(record.interrupted, turn.kind == Kind::Interrupt, "{at} {}", turn.n);
                assert!(turn.calls().all(|c| c.id.is_empty() || recorded.calls.contains_key(&c.id)), "{at} {}", turn.n);
            }
        }
    }
}

#[test]
fn one_bad_row_hides_itself_alone() {
    let store = Store::of(&["multi"]);
    let session = store.session(PROMPTED[0]);
    let before = draw(&read(&session).unwrap());
    store.writer.execute("update session_part set data = '{' where message_id = 'msg_2bc22ce42001io53mxFsZifj0j'", []).unwrap();
    let odd = "insert into session_message values ('msg_x', ?1, 'from-the-future', 100, 0, 0, '{\"text\":\"?\"}')";
    store.writer.execute(odd, [&session.id]).unwrap();
    assert_eq!(draw(&read(&session).unwrap()), before.replace("\n  \"Thought about it. \"", ""));
}
