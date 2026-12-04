//! The Claude session of `cards`: a prompt and a reply per group of cards (prose, edits, shell, reads and searches,
//! plans and tasks, agents and skills, questions), then every turn kind that is not a reply.

use ccm_domain::backend::transcript::{Block, FileChange, FileChanges, Hunk};
use serde_json::json;

use super::super::build::{Book, OPUS, narration, text, thinking, with_changes, with_images};
use super::{call, failed, png, turns};

const SONNET: &str = "claude-sonnet-4-5-20250929";
const HAIKU: &str = "claude-haiku-4-5";

const INSIGHT: &str = "`★ Insight ─────────────────────────────────────`\nThe cache key ignores the inode, so a replaced file \
reads as unchanged.\n`─────────────────────────────────────────────────`\n\nSee `docs/shot.png` and `core/src/cache.rs`.";

const MARKDOWN: &str = "# The cache\n\n## Why it misses\n\nThe key is the **path** alone; see [the design](https://example.com/design) \
and the [issue](https://github.com/example/repo/issues/42).\n\n| file | hits | misses |\n|---|---:|---:|\n| cache.rs | 120 | 4 |\n\
| store.rs | 98 | 31 |\n\n- [x] Reproduce\n- [ ] Fix the key\n  - [ ] Migrate old entries\n\n> A quote, with `inline code`.\n\n\
```rust\nfn key(p: &Path) -> String {\n    p.display().to_string()\n}\n```\n\n1. First\n2. Second\n\n---\n\n*Done.*";

/// A reply naming image files (`cards::SHOTS_ON_DISK` are on the fake's disk): one drawn by Markdown, one in inline
/// code, one in inline code the disk lacks, and one Markdown image the disk lacks.
const SHOTS: &str = "Here is the settings page after the fix:\n\n![The settings page](/fake/shots/after.png)\n\nThe one before \
is `/fake/shots/before.png`, and the crash dialog was `~/shots/crash.png`.\n\n![](/fake/shots/gone.png)";

pub(super) fn book(ns: u32) -> Book {
    let mut book = Book::new(ns);
    book.user_with("Here is the screenshot.", vec![png()]).reply(vec![text(INSIGHT), text(MARKDOWN)]);
    book.user("Think it through first.").reply_as(
        SONNET,
        Some("medium"),
        vec![
            thinking(""),
            thinking("Compare the two caches before editing."),
            narration("Checked both caches"),
            text("Both caches key on the path."),
        ],
    );
    let edits = edits(&mut book);
    book.user("Fix the key.").reply(edits);
    let shell = shell(&mut book);
    book.user("Run the tests.").reply_as(OPUS, Some("max"), shell);
    let reads = reads(&mut book);
    book.user("Look around.").reply_as(HAIKU, None, reads);
    let tasks = tasks(&mut book);
    book.user("Plan the port.").reply(tasks);
    let agents = agents(&mut book);
    book.user("Get help.").reply_as(SONNET, Some("low"), agents);
    let questions = questions(&mut book);
    book.user("Ask me what you need.").reply(questions);
    book.user("Show me the screenshots.").reply(vec![text(SHOTS)]);
    turns::claude_turns(&mut book);
    book
}

fn edits(book: &mut Book) -> Vec<Block> {
    let edit = json!({
        "file_path": "/fake/code/core/src/cache.rs",
        "old_string": "fn key(p: &Path) -> String {\n    p.display().to_string()\n}",
        "new_string": "fn key(p: &Path, inode: u64) -> String {\n    format!(\"{}#{inode}\", p.display())\n}",
    });
    let write = json!({ "file_path": "/fake/code/core/src/new.rs", "content": "//! New module.\npub fn hello() -> &'static str {\n    \"hi\"\n}\n" });
    let multi = json!({
        "file_path": "/fake/code/web/app.ts",
        "edits": [{ "old_string": "const a = 1;", "new_string": "const a = 2;" }, { "old_string": "let b = 'x';", "new_string": "let b = 'y';" }],
    });
    let notebook = json!({ "notebook_path": "/fake/code/nb/analysis.ipynb", "new_source": "df.describe()", "cell_id": "c3" });
    vec![
        call(book, "Edit", &edit, "The file /fake/code/core/src/cache.rs has been updated."),
        call(book, "Write", &write, "File created successfully at: /fake/code/core/src/new.rs"),
        call(book, "MultiEdit", &multi, "Applied 2 edits to /fake/code/web/app.ts"),
        call(book, "NotebookEdit", &notebook, "Updated cell c3"),
        text("The key now carries the inode."),
    ]
}

fn shell(book: &mut Book) -> Vec<Block> {
    let test = json!({ "command": "cargo test -p ccm-core 2>&1 | tail -3", "description": "Run the core tests", "timeout": 300_000, "run_in_background": false });
    let ansi =
        "\u{1b}[32mtest result: ok\u{1b}[0m. 48 passed; 0 failed\n\u{1b}[1mDoc-tests\u{1b}[0m ccm_core\n\u{1b}[33m1 ignored\u{1b}[0m";
    let sed = json!({ "command": "sed -i '' s/foo/bar/ README.md && touch NOTES.md", "description": "Rename foo" });
    let readme = FileChange {
        path: "/fake/code/README.md".into(),
        created: false,
        hunks: vec![Hunk {
            old_start: 12,
            old_lines: 2,
            new_start: 12,
            new_lines: 2,
            lines: lines(&[" ## Usage", "-Run foo.", "+Run bar."]),
        }],
    };
    let notes = FileChange {
        path: "/fake/code/NOTES.md".into(),
        created: true,
        hunks: vec![Hunk { old_start: 0, old_lines: 0, new_start: 1, new_lines: 2, lines: lines(&["+# Notes", "+bar"]) }],
    };
    let changed = with_changes(call(book, "Bash", &sed, ""), FileChanges { files: vec![readme, notes], more: 2 });
    let background = json!({ "command": "npm run dev", "run_in_background": true });
    vec![
        call(book, "Bash", &test, ansi),
        changed,
        call(book, "Bash", &background, "Command running in background with ID: b7k2"),
        failed(book, "Bash", &json!({ "command": "false" }), "Error: exit 1"),
        text("The tests pass; the dev server runs as b7k2."),
    ]
}

fn reads(book: &mut Book) -> Vec<Block> {
    let shot = with_images(call(book, "Read", &json!({ "file_path": "/fake/code/docs/shot.png" }), "[image]"), vec![png()]);
    let grep = "core/src/cache.rs:12:fn key(p: &Path) -> String {\ncore/src/store.rs:40:    let k = key(&path);\ncore/src/tail.rs:7:use crate::cache::key;";
    let logs = r#"{"logs":[{"level":"warn","msg":"slow query","ms":812}],"next":null}"#;
    vec![
        shot,
        call(book, "Grep", &json!({ "pattern": "fn key", "path": "/fake/code/core" }), grep),
        call(book, "Glob", &json!({ "pattern": "**/*.rs" }), "core/src/cache.rs\ncore/src/store.rs"),
        call(
            book,
            "WebFetch",
            &json!({ "url": "https://example.com/spec", "prompt": "Summarize" }),
            "The spec defines a path-keyed cache.",
        ),
        call(book, "WebSearch", &json!({ "query": "rune virtual rows" }), "1. Rune virtual rows — docs\n2. Rune scroll anchors"),
        call(book, "mcp__deployer-prod__fetch_app_logs", &json!({ "app": "web", "lines": 50 }), logs),
        book.pending("Grep", &json!({ "pattern": "inode" }).to_string()),
        text("Nothing else keys on the path."),
    ]
}

fn tasks(book: &mut Book) -> Vec<Block> {
    let todos = json!({ "todos": [
        { "content": "Write the spec", "status": "in_progress", "activeForm": "Writing the spec" },
        { "content": "Build it", "status": "pending", "activeForm": "Building" },
        { "content": "Ship it", "status": "completed", "activeForm": "Shipping" },
    ]});
    let create = json!({ "subject": "Port the cache", "activeForm": "Porting the cache", "description": "Move cache.rs to ccm-core." });
    let list = "#1 [completed] Reproduce\n#2 [completed] Write the spec\n#3 [in_progress] Port the cache";
    let output = "<retrieval_status>success</retrieval_status>\n<task_id>b7k2</task_id>\n<task_type>local_bash</task_type>\n\
<status>running</status>\n<output>\nready on :5173\n</output>";
    let waiting = "<retrieval_status>not_ready</retrieval_status>\n<task_id>b7k2</task_id>\n<task_type>local_bash</task_type>\n<status>running</status>";
    vec![
        call(book, "TodoWrite", &todos, "Todos have been modified successfully."),
        call(book, "ExitPlanMode", &json!({ "plan": "1. Add the inode to the key\n2. Migrate the cache" }), "User has approved your plan."),
        call(book, "TaskCreate", &create, "Task #3 created successfully: Port the cache"),
        call(book, "TaskUpdate", &json!({ "taskId": "3", "status": "in_progress", "addBlockedBy": ["1", "2"] }), "Updated task #3 status"),
        call(book, "TaskUpdate", &json!({ "taskId": "3", "status": "completed" }), "Updated task #3 status"),
        call(book, "TaskGet", &json!({ "taskId": "3" }), "#3 Port the cache [completed]"),
        call(book, "TaskList", &json!({}), list),
        call(book, "TaskOutput", &json!({ "task_id": "b7k2", "block": true, "timeout": 30_000 }), output),
        call(book, "TaskOutput", &json!({ "task_id": "b7k2", "block": false }), waiting),
        call(book, "TaskStop", &json!({ "task_id": "b7k2" }), r#"{"message":"Successfully stopped task: b7k2 (npm run dev)"}"#),
    ]
}

fn agents(book: &mut Book) -> Vec<Block> {
    let audit = json!({
        "description": "Audit the cache", "subagent_type": "general-purpose", "model": "opus", "effort": "high", "isolation": "worktree",
        "run_in_background": true, "prompt": "Read **cache.rs** first:\n- `key()`\n- `evict()`",
    });
    let launched = "Async agent launched successfully.\nagentId: a1b2c3 (internal ID)\nThe agent is working in the background.";
    let report = "## Found\n- 2 stale links\n\n| file | line |\n|---|---|\n| README.md | 12 |";
    let send = json!({ "to": "a1b2c3", "summary": "Also check evict()", "message": "Please also read **evict()**." });
    let workflow = json!({ "script": "export const meta = { name: 'gate', description: 'lint and test' };\nawait run('make lint');", "args": { "fast": true } });
    vec![
        call(book, "Skill", &json!({ "skill": "verify-ui", "args": "check the **transcript**" }), "Launching skill: verify-ui"),
        call(book, "Agent", &audit, launched),
        call(book, "Agent", &json!({ "description": "Check the docs", "prompt": "Check `README.md`." }), report),
        failed(book, "Agent", &json!({ "description": "Broken", "prompt": "x" }), "Agent failed: model overloaded"),
        call(
            book,
            "Task",
            &json!({ "description": "Older brief", "subagent_type": "Explore", "prompt": "List the modules." }),
            "core, web, docs",
        ),
        call(book, "SendMessage", &send, r#"{"success":true,"message":"Resuming agent a1b2c3 with your message"}"#),
        call(book, "Workflow", &workflow, "Workflow launched in background. Task ID: w9\nRun ID: run_42\nSummary: lint and test"),
    ]
}

fn questions(book: &mut Book) -> Vec<Block> {
    let two = json!({ "questions": [
        { "question": "Which database?", "header": "Database", "multiSelect": false, "options": [
            { "label": "SQLite", "description": "One file", "preview": "CREATE TABLE t (id INTEGER);" },
            { "label": "Postgres", "description": "A server" },
        ]},
        { "question": "Which features?", "header": "Features", "multiSelect": true, "options": [
            { "label": "Due dates" }, { "label": "Tags" }, { "label": "Sync" },
        ]},
    ]});
    let one = json!({ "questions": [{ "question": "Which database?", "header": "Database", "multiSelect": false, "options": [
        { "label": "SQLite", "description": "One file" }, { "label": "Postgres", "description": "A server" },
    ]}]});
    let answered = "User has answered your questions: \"Which database?\"=\"SQLite\" selected preview:\nCREATE TABLE t (id INTEGER);, \
\"Which features?\"=\"Due dates, Tags\". You can now continue with the user's answers in mind.";
    let typed = "User has answered your questions: \"Which database?\"=(no option selected) notes: whatever is fastest. You can now \
continue with the user's answers in mind.";
    vec![
        call(book, "AskUserQuestion", &two, answered),
        call(book, "AskUserQuestion", &one, typed),
        call(book, "AskUserQuestion", &one, "The user doesn't want to proceed with this tool use. The tool use was rejected."),
        book.pending("AskUserQuestion", &one.to_string()),
        text("SQLite it is."),
    ]
}

fn lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|l| (*l).to_owned()).collect()
}
