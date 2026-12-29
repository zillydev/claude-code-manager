//! One conversation as each CLI stores it.

use serde_json::json;
use uuid::Uuid;

use claude_code_manager_core::store::agy::testkit::Fixture;
use claude_code_manager_core::store::agy::SessionFiles;
use claude_code_manager_core::store::opencode::testkit::done;

use super::{Lines, Root, A};

pub const AGY: &str = "aaaaaaaa-1111-0000-0000-000000000009";
pub const OPENCODE: &str = "ses_0d43eb1c2ffeAbCdEfGhIjKlMn";
/// Epoch milliseconds of the hour the kit's sessions start at, 10:00 on 2026-03-01.
pub const TEN: i64 = 1_772_359_200_000;

pub fn agy_id() -> Uuid {
    Uuid::parse_str(AGY).unwrap()
}

/// A fixture under the root's Antigravity root, started when the Claude kit's sessions are.
pub fn fixture(root: &Root, id: Uuid, cwd: &str) -> Fixture {
    let mut f = Fixture::new(&root.agy(), id, cwd);
    f.start = "2026-03-01T10:00:00Z".parse().unwrap();
    f
}

/// One conversation as Claude Code writes it: a fix with a read, a failing command and an edit; a slash command;
/// an Esc before anything came back; a command and two questions; one more prompt, whose request a compaction precedes.
pub fn claude_twin() -> Lines {
    let mut l = Lines::new("/work/app");
    l.user("a1", "fix the failing test")
        .assistant("b1", "m1", "Looking first.", &[("t1", "Read", json!({ "file_path": "/work/app/src/lib.rs" }))])
        .result("c1", "t1", "fn add(a: i32, b: i32) -> i32 { a - b }", false)
        .assistant("b2", "m2", "", &[("t2", "Bash", json!({ "command": "cd /work/app && cargo test" }))])
        .result("c2", "t2", "Exit code 101\nassertion failed: add(2, 2) == 4", true)
        .assistant("b3", "m3", "", &[("t3", "Edit", json!({ "file_path": "/work/app/src/lib.rs", "old_string": "a - b", "new_string": "a + b" }))])
        .result("c3", "t3", "The file has been updated.", false)
        .assistant("b4", "m4", "Fixed.", &[])
        .harness("a2", "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args></command-args>")
        .user("a3", "now run the whole suite")
        .harness("91", "[Request interrupted by user]")
        .user("a4", "run it again, then ask me")
        .assistant("b5", "m5", "", &[("t4", "Bash", json!({ "command": "cargo test --workspace" }))])
        .result("c4", "t4", "ok", false)
        .assistant(
            "b6",
            "m6",
            "Two things.",
            &[("t5", "AskUserQuestion", json!({ "questions": [
                { "header": "Commit", "question": "Commit now?", "options": [{ "label": "Yes" }, { "label": "No" }], "multiSelect": false },
                { "header": "Scope", "question": "Which files?", "options": [{ "label": "All" }, { "label": "Only lib.rs" }], "multiSelect": false },
            ] }))],
        )
        .result_with("c5", "t5", "Your questions have been answered.", false, json!({ "answers": { "Commit now?": "Yes", "Which files?": "Only lib.rs" } }))
        .assistant("b7", "m7", "Committed.", &[])
        .user("a5", "anything left?")
        .compact("d1", "This session is being continued from a previous conversation.")
        .assistant("b8", "m8", "Nothing left.", &[]);
    l
}

/// The same conversation as the Antigravity CLI writes it.
pub fn agy_twin(root: &Root, id: Uuid) -> SessionFiles {
    let mut f = fixture(root, id, "/work/app");
    f.user("fix the failing test")
        .planner("Looking first.", &[("read_file", json!({ "Path": "/work/app/src/lib.rs" }))])
        .result("fn add(a: i32, b: i32) -> i32 { a - b }")
        .planner("", &[("run_command", json!({ "CommandLine": "cd /work/app && cargo test", "WaitMsBeforeAsync": 5000 }))])
        .failed_result("assertion failed: add(2, 2) == 4")
        .planner("", &[("replace_file_content", json!({ "TargetFile": "/work/app/src/lib.rs", "TargetContent": "a - b", "ReplacementContent": "a + b" }))])
        .result("The file has been updated.")
        .planner("Fixed.", &[])
        .user("/model")
        .user("now run the whole suite")
        // Esc mid-reply: the database keeps the canceled step and the text it had, the export does not.
        .planner("", &[])
        .step(|s| {
            s.status = 6;
            s.line = None;
        })
        .user("run it again, then ask me")
        .planner("", &[("run_command", json!({ "CommandLine": "cargo test --workspace", "WaitMsBeforeAsync": 5000 }))])
        .result("ok")
        .planner(
            "Two things.",
            &[("ask_question", json!({ "questions": [
                { "question": "Commit now?", "options": ["Yes", "No"], "is_multi_select": false },
                { "question": "Which files?", "options": ["All", "Only lib.rs"], "is_multi_select": false },
            ] }))],
        )
        .result("A1: Yes\nA2: Only lib.rs")
        .planner("Committed.", &[])
        .user("anything left?")
        .checkpoint("The user asked for a fix, a suite run and a commit.")
        .planner("Nothing left.", &[]);
    f.write()
}

/// The same conversation as OpenCode stores it. Its `/model` opens a picker, so a skill of that name stands for it.
pub fn opencode_twin(root: &Root) {
    let store = root.opencode();
    let mut talk = store.begin(OPENCODE, "/work/app", TEN);
    let plain = || json!({ "truncated": false });
    let edited = json!({ "files": [{ "file": "src/lib.rs", "patch": "@@ -1 +1 @@\n-a - b\n+a + b\n", "status": "modified" }] });
    let asked = json!({ "questions": [
        { "question": "Commit now?", "header": "Commit", "options": [{ "label": "Yes" }, { "label": "No" }] },
        { "question": "Which files?", "header": "Scope", "options": [{ "label": "All" }, { "label": "Only lib.rs" }] },
    ] });
    let answered = "User has answered your questions: \"Commit now?\"=\"Yes\", \"Which files?\"=\"Only lib.rs\". You can now continue with the user's answers in mind.";
    talk.user("fix the failing test")
        .reply("Looking first.", &[("read", json!({ "path": "/work/app/src/lib.rs" }), done("fn add(a: i32, b: i32) -> i32 { a - b }", plain()))])
        .reply("", &[("shell", json!({ "command": "cd /work/app && cargo test" }), done("assertion failed: add(2, 2) == 4\nExit code: 101", json!({ "exit": 101 })))])
        .reply("", &[("edit", json!({ "path": "/work/app/src/lib.rs", "oldString": "a - b", "newString": "a + b" }), done("Edited src/lib.rs (1 replacement)", edited))])
        .reply("Fixed.", &[])
        .idle("succeeded")
        .skill("model")
        .user("now run the whole suite")
        .stop()
        .user("run it again, then ask me")
        .reply("", &[("shell", json!({ "command": "cargo test --workspace" }), done("ok", json!({ "exit": 0 })))])
        .reply("Two things.", &[("question", asked, done(answered, json!({ "answers": [["Yes"], ["Only lib.rs"]] })))])
        .reply("Committed.", &[])
        .idle("succeeded")
        .user("anything left?")
        .compaction("auto", "The user asked for a fix, a suite run and a commit.")
        .reply("Nothing left.", &[])
        .idle("succeeded")
        .rename("Fix the failing test");
}

pub fn twins() -> Root {
    let root = Root::new();
    root.write(A, &claude_twin());
    agy_twin(&root, agy_id());
    opencode_twin(&root);
    root
}
