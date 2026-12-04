//! The Agy session of `cards`: every Agy tool as the Antigravity CLI writes its input, Agy's thoughts (always `∴`
//! summaries), a cancelled reply and the turns Agy's store renders besides replies.

use ccm_domain::backend::transcript::{Block, TurnKind};
use serde_json::json;

use super::super::build::{Book, text, thinking};
use super::{call, failed, png};

const PRO: &str = "gemini-3-pro";
const FLASH: &str = "gemini-3-flash";

pub(super) fn book(ns: u32) -> Book {
    let mut book = Book::new(ns);
    book.user_with("Port the steps reader; this is the old one.", vec![png()]).reply_as(
        PRO,
        Some("high"),
        vec![thinking("Reading the steps table first."), text("I'll port it in three passes.")],
    );
    let edits = edits(&mut book);
    book.user("Make the edits.").reply_as(PRO, Some("high"), edits);
    let run = run(&mut book);
    book.user("Build and look around.").reply_as(FLASH, Some("low"), run);
    let agents = agents(&mut book);
    book.user("Split the work.").reply_as(PRO, Some("low"), agents);
    let questions = questions(&mut book);
    book.user("Ask me first.").reply_as(PRO, Some("high"), questions);
    book.push(TurnKind::System { text: "Context is 80% full.".into() });
    let task = |summary: &str, result: &str| TurnKind::TaskNotification {
        text: result.into(),
        status: Some("completed".into()),
        summary: Some(summary.into()),
    };
    book.push(task("Background task #3 completed", "build ok\n12 tests passed"));
    book.push(task("Agent researcher finished", "The steps table is `steps(id, status, title)`."));
    book.user("Stop that.").reply_as(FLASH, None, vec![text("Stopping the build."), text("[Canceled by user]")]);
    book.push(TurnKind::ApiError { text: "Error".into() });
    book.push(TurnKind::Compaction { messages_before: 7, summary: Some("Ported the steps reader.".into()) });
    book.user("Carry on.").reply_as(PRO, Some("high"), vec![text("The reader is ported.")]);
    book
}

fn edits(book: &mut Book) -> Vec<Block> {
    let chunks = json!({ "TargetFile": "/fake/code/a.py", "ReplacementChunks": [
        { "TargetContent": "a = 1", "ReplacementContent": "a = 2" }, { "TargetContent": "c = 3", "ReplacementContent": "d = 4" },
    ]});
    vec![
        call(
            book,
            "replace_file_content",
            &json!({ "TargetFile": "/fake/code/a.py", "TargetContent": "x = 1", "ReplacementContent": "x = 2" }),
            "Edited a.py",
        ),
        call(book, "multi_replace_file_content", &chunks, "Edited a.py in 2 places"),
        call(
            book,
            "write_to_file",
            &json!({ "TargetFile": "/fake/code/b.go", "CodeContent": "package main\n\nfunc main() {}\n" }),
            "Created b.go",
        ),
        call(book, "edit_file", &json!({ "Path": "/fake/code/c.ts", "Target": "let a", "Replacement": "const a" }), "Edited c.ts"),
        call(book, "write_file", &json!({ "Path": "/fake/code/d.md", "Content": "# D\n" }), "Wrote d.md"),
    ]
}

fn run(book: &mut Book) -> Vec<Block> {
    let build = json!({
        "CommandLine": "npm run build\nnpm test", "toolSummary": "Build and test", "Cwd": "/fake/code/web", "IsDaemon": true,
        "BypassSandbox": true, "NotificationTimeoutSeconds": 120,
    });
    vec![
        call(book, "run_command", &build, "The command is still running in the background as task-3"),
        failed(
            book,
            "run_command",
            &json!({ "CommandLine": "make nope", "Cwd": "/fake/code" }),
            "make: *** No rule to make target 'nope'.  Stop.",
        ),
        call(book, "view_file", &json!({ "AbsolutePath": "/fake/code/a.py" }), "1: a = 2\n2: x = 2"),
        call(book, "grep_search", &json!({ "Query": "def main", "SearchPath": "/fake/code" }), "a.py:3: def main():"),
        call(book, "find_by_name", &json!({ "Pattern": "*.py", "SearchDirectory": "/fake/code" }), "a.py\nb.py"),
        call(book, "list_dir", &json!({ "DirectoryPath": "/fake/code" }), "a.py\nb.go\nc.ts\nd.md"),
        call(book, "search_web", &json!({ "query": "acp protocol" }), "Agent Client Protocol — spec"),
        call(book, "read_url_content", &json!({ "Url": "https://example.com" }), "Example Domain"),
    ]
}

fn agents(book: &mut Book) -> Vec<Block> {
    let team = json!({ "Subagents": [
        { "Role": "researcher", "TypeName": "general", "Prompt": "Find the steps table." },
        { "Role": "reviewer", "Prompt": "Review it." },
    ], "Model": "gemini-3-pro", "Effort": "high" });
    let started = "Started subagent researcher. Conversation ID: 4f1e9a2b-0000-4000-8000-000000000001";
    let define = json!({ "name": "linter", "description": "Runs lints", "enable_write_tools": true, "system_prompt": "You lint." });
    let send = json!({ "Recipient": "4f1e9a2b-0000-4000-8000-000000000001", "Summary": "Ping", "Message": "Any progress?" });
    let schedule = json!({ "DurationSeconds": 300, "MaxIterations": 3, "TimerCondition": "any", "Prompt": "Check the build." });
    let steps = json!({ "steps": [
        { "title": "Read", "status": "done" }, { "title": "Port", "status": "in_progress" }, { "title": "Test", "status": "pending" },
        { "title": "Docs", "status": "skipped" }, { "title": "Ship", "status": "failed" },
    ]});
    vec![
        call(book, "invoke_subagent", &team, started),
        call(book, "invoke_subagent", &json!({ "Role": "writer", "Prompt": "Draft the **docs**." }), "The docs are drafted."),
        call(book, "define_subagent", &define, "Defined linter"),
        call(book, "send_message", &send, "Message sent to researcher."),
        call(book, "post_message", &json!({ "Summary": "Status", "Message": "Halfway." }), "Posted."),
        call(book, "manage_task", &json!({ "Action": "send_input", "TaskId": "task-3", "Input": "y" }), "Sent."),
        call(book, "schedule", &schedule, "Scheduled."),
        call(book, "update_steps", &steps, "Steps updated."),
        call(book, "run_workflow", &json!({ "Description": "Nightly", "Script": "print('hi')" }), "hi"),
    ]
}

fn questions(book: &mut Book) -> Vec<Block> {
    let env = json!({ "questions": [{ "question": "Which env?", "is_multi_select": false, "options": ["staging", "production"] }] });
    vec![
        call(book, "ask_question", &env, "A1: staging"),
        call(book, "ask_question", &env, "A1: User Skipped"),
        text("Deploying to staging."),
    ]
}
