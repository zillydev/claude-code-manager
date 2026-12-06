//! Claude's tools in `cards-claude.json`.

use super::super::{AskKind, Input, Output};
use super::{Of, cards_of, json, line, nth, prose, terminal};

const SESSION: Of = Of::Claude;

#[test]
fn edits_read_as_diffs_of_their_two_texts() {
    let cards = cards_of(SESSION);
    let Input::Diff(edit) = nth(&cards, "Edit", 0).input else { panic!("Edit is no diff") };
    assert_eq!(edit.path.as_deref(), Some("/work/code/core/src/cache.rs"));
    assert_eq!((edit.hunks.added(), edit.hunks.removed()), (2, 2));
    assert_eq!(edit.hunks.lines.last().map(|l| l.text.as_str()), Some("}"), "the unchanged closing line is kept");
    let Input::Diff(write) = nth(&cards, "Write", 0).input else { panic!("Write is no diff") };
    assert_eq!((write.hunks.added(), write.hunks.removed()), (4, 0));
    let Input::Diff(multi) = nth(&cards, "MultiEdit", 0).input else { panic!("MultiEdit is no diff") };
    assert_eq!(multi.path.as_deref(), Some("/work/code/web/app.ts"), "its heading names the file, as multi-replace's does");
    let texts: Vec<&str> = multi.hunks.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["const a = 1;", "const a = 2;", "", "let b = 'x';", "let b = 'y';"], "hunks a blank line apart");
    let Input::Diff(nb) = nth(&cards, "NotebookEdit", 0).input else { panic!("NotebookEdit is no diff") };
    assert_eq!((nb.hunks.added(), nb.hunks.removed()), (1, 0), "a notebook cell with no old source");
    assert_eq!(nth(&cards, "Edit", 0).input_lines, 5);
}

#[test]
fn shell_calls_read_as_snippets_with_their_settings_as_notes() {
    let cards = cards_of(SESSION);
    let test = nth(&cards, "Bash", 0);
    let Input::Shell(lines) = &test.input else { panic!("Bash is no snippet") };
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["# Run the core tests", "# timeout 5m", "cargo test -p ccm-core 2>&1 | tail -3"]);
    assert!(lines[0].note && !lines[2].note);
    let (out, error) = terminal(&test);
    assert!(out.contains("\u{1b}[32m") && !error, "the result keeps its escapes for the view to colour");
    let Some(super::super::Drawn::Plain(drawn)) = test.output.as_ref().map(Output::drawn) else { panic!("no drawn result") };
    assert!(drawn.starts_with("test result: ok."), "find reads the text the escapes leave");

    let changed = nth(&cards, "Bash", 1);
    let Some(ch) = &changed.changes else { panic!("no file changes") };
    assert_eq!((ch.count(), ch.added(), ch.removed()), (4, 3, 1));
    assert_eq!(ch.files[0].heading().text().0, "Updated /work/code/README.md +1 −1");
    assert_eq!(ch.files[1].heading().text().0, "Created /work/code/NOTES.md +2");
    assert_eq!(ch.more_text().as_deref(), Some("…and 2 more files"));
    assert!(ch.files[1].hunks.patch.starts_with("--- /dev/null\n+++ b/work/code/NOTES.md\n@@ -0,0 +1,2 @@\n+# Notes"));

    let Input::Shell(bg) = nth(&cards, "Bash", 2).input else { panic!("no snippet") };
    assert_eq!(bg[0].text, "# runs in the background");
    assert_eq!(terminal(&nth(&cards, "Bash", 3)), ("Error: exit 1", true));
}

#[test]
fn reads_searches_and_mcp_calls_read_as_json_over_terminal_text() {
    let cards = cards_of(SESSION);
    let read = nth(&cards, "Read", 0);
    assert_eq!(json(&read), "{\n  \"file_path\": \"/work/code/docs/shot.png\"\n}");
    assert_eq!(terminal(&read), ("[image]", false));
    for name in ["Grep", "Glob", "WebFetch", "WebSearch"] {
        let c = nth(&cards, name, 0);
        assert!(json(&c).starts_with("{\n  \""), "{name}");
        assert!(!terminal(&c).1, "{name}");
    }
    let mcp = nth(&cards, "mcp__deployer-prod__fetch_app_logs", 0);
    assert_eq!(mcp.name, "deployer-prod · fetch_app_logs");
    assert!(terminal(&mcp).0.starts_with("{\n  \"logs\": [\n"), "a one-line JSON result is pretty-printed");
    let open = nth(&cards, "Grep", 1);
    assert_eq!(open.output, None, "a call with no result");
    let todo = nth(&cards, "TodoWrite", 0);
    assert!(json(&todo).contains("\"todos\""), "TodoWrite reads as JSON, as the Tauri app draws it");
    assert!(json(&nth(&cards, "ExitPlanMode", 0)).contains("\"plan\""));
}

#[test]
fn task_tools_read_as_what_they_ask_with_their_task_named() {
    let cards = cards_of(SESSION);
    let create = nth(&cards, "TaskCreate", 0);
    assert_eq!(prose(&create), "Creates task **Port the cache**\n\n*Porting the cache*\n\nMove cache.rs to ccm-core.");
    assert_eq!((create.chips.as_slice(), line(&create)), (&["#3".to_owned()][..], "created #3"));
    let update = nth(&cards, "TaskUpdate", 0);
    assert_eq!(update.summary, "#3 Port the cache", "named by the subject TaskCreate gave it");
    assert_eq!((update.status.as_deref(), update.chips.as_slice()), (Some("in_progress"), &["blocked by #1, #2".to_owned()][..]));
    assert_eq!(prose(&update), "Updates task #3\n\n**Status** `in_progress`\n\n**Blocked by** #1, #2");
    assert_eq!(line(&update), "Updated task #3 status");
    assert_eq!(nth(&cards, "TaskUpdate", 1).status.as_deref(), Some("completed"));
    let get = nth(&cards, "TaskGet", 0);
    assert_eq!((get.summary.as_str(), prose(&get)), ("#3 Port the cache", "Reads task `#3`"));
    let list = nth(&cards, "TaskList", 0);
    assert_eq!(prose(&list), "Lists the session's tasks");
    assert!(matches!(list.output, Some(Output::Terminal { .. })), "a list over several lines stays terminal text");
    let waited = nth(&cards, "TaskOutput", 0);
    assert_eq!(prose(&waited), "Waits up to 30s for task `b7k2`");
    assert_eq!((waited.summary.as_str(), waited.status.as_deref()), ("npm run dev", Some("running")), "named by the shell");
    assert_eq!(terminal(&waited).0, "shell command · running\n\nready on :5173");
    let peeked = nth(&cards, "TaskOutput", 1);
    assert_eq!(prose(&peeked), "Reads task `b7k2` without waiting");
    assert_eq!(line(&peeked), "shell command · running · not ready yet");
    let stop = nth(&cards, "TaskStop", 0);
    assert_eq!((prose(&stop), line(&stop), stop.chips.as_slice()), ("Stops task `b7k2`", "stopped", &["b7k2".to_owned()][..]));
}

#[test]
fn agents_skills_messages_and_workflows_read_as_briefs_and_launch_lines() {
    let cards = cards_of(SESSION);
    let skill = nth(&cards, "Skill", 0);
    assert_eq!((prose(&skill), line(&skill)), ("Runs skill `verify-ui`\n\ncheck the **transcript**", "launched"));
    let audit = nth(&cards, "Agent", 0);
    assert_eq!(prose(&audit), "Read **cache.rs** first:\n- `key()`\n- `evict()`");
    assert_eq!(audit.chips, ["general-purpose", "opus", "high", "worktree", "background"]);
    assert_eq!(line(&audit), "launched in background · agent a1b2c3");
    assert!(audit.own_summary, "the description is no part of the brief");
    let report = nth(&cards, "Agent", 1);
    assert!(matches!(&report.output, Some(Output::Prose(md)) if md.starts_with("## Found")), "a foreground report is prose");
    assert!(report.chips.is_empty());
    assert_eq!(terminal(&nth(&cards, "Agent", 2)), ("Agent failed: model overloaded", true));
    let older = nth(&cards, "Task", 0);
    assert_eq!((prose(&older), older.chips.as_slice()), ("List the modules.", &["Explore".to_owned()][..]));
    let send = nth(&cards, "SendMessage", 0);
    assert_eq!(send.chips, ["→ Audit the cache"], "the recipient named by the agent's launch");
    assert_eq!((prose(&send), line(&send)), ("Please also read **evict()**.", "Resuming agent a1b2c3 with your message"));
    let wf = nth(&cards, "Workflow", 0);
    assert!(prose(&wf).starts_with("```json\n{\n  \"fast\": true\n}\n```\n\n```js\nexport const meta"));
    assert_eq!(line(&wf), "launched in background · run run_42 · lint and test");
}

#[test]
fn answered_questions_read_as_the_users_answer_and_an_open_one_as_its_card() {
    let cards = cards_of(SESSION);
    let Some(two) = nth(&cards, "AskUserQuestion", 0).answer else { panic!("no answer") };
    let db = &two.items[0];
    assert_eq!((db.header.as_str(), db.question.as_str(), db.multi), ("Database", "Which database?", false));
    assert!(db.options[0].picked && !db.options[1].picked);
    assert_eq!(db.options[0].preview, "CREATE TABLE t (id INTEGER);", "a picked option keeps its preview");
    let picked: Vec<bool> = two.items[1].options.iter().map(|o| o.picked).collect();
    assert_eq!(picked, [true, true, false], "several picks read label by label");
    let Some(typed) = nth(&cards, "AskUserQuestion", 1).answer else { panic!("no typed answer") };
    assert_eq!(typed.items[0].typed, "whatever is fastest");
    let Some(dismissed) = nth(&cards, "AskUserQuestion", 2).answer else { panic!("no dismissal") };
    assert_eq!(dismissed.outcome.as_ref().map(super::super::outcome_text), Some("Dismissed without an answer"));
    let open = nth(&cards, "AskUserQuestion", 3);
    assert!(open.answer.is_none());
    let Input::Ask(lines) = &open.input else { panic!("an open question is no question card") };
    assert_eq!(lines[0].text, "Database · Which database?");
    assert_eq!(lines[1].text, "  • SQLite — One file");
    assert!(lines.iter().all(|l| !l.chosen) && lines.iter().all(|l| l.kind != AskKind::Outcome));
    assert!(two.text().starts_with("DATABASE\nWhich database?\nSQLite — One file\nCREATE TABLE t (id INTEGER);\n"));
}
