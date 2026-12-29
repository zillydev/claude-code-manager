//! OpenCode's tools, from sessions the real program stored (`testdata/opencode/*.sql`), read as the app reads them.

use ccm_core::store::{DiscoverCache, Generating, Roots, SessionFile, Store};
use ccm_core::testkit::opencode::Store as Database;
use ccm_domain::Provider;

use super::super::{Drawn, Field, Input, asked};
use super::{Card, cards_in, json, line, nth, prose, terminal};

/// The tool calls of the session titled `title` in the recorded database `name`.
fn cards(name: &str, title: &str) -> Vec<(String, Card)> {
    let database = Database::of(&[name]);
    let store = Store::new(Roots { opencode: Some(database.home.clone()), ..Roots::default() }, DiscoverCache::in_memory());
    let rows = store.discover().unwrap_or_else(|e| panic!("{e}")).rows;
    let row = rows.into_iter().find(|r| r.title == title).unwrap_or_else(|| panic!("no {title}"));
    let file = SessionFile { path: row.file_path.into(), id: row.id, provider: Provider::OpenCode, project: row.project };
    cards_in(&store.open(&file, None, Generating::Draw).unwrap_or_else(|e| panic!("{e}")).transcript)
}

fn snippet(c: &Card) -> Vec<&str> {
    match &c.input {
        Input::Shell(lines) => lines.iter().map(|l| l.text.as_str()).collect(),
        other => panic!("{} reads as {other:?}, not a snippet", c.name),
    }
}

#[test]
fn shell_calls_read_as_snippets_red_on_a_failure() {
    let ran = cards("tools", "Every tool");
    let failed = nth(&ran, "shell", 0);
    assert_eq!(snippet(&failed), ["# Fail", "echo out; echo err >&2; exit 3"]);
    assert_eq!(terminal(&failed), ("out\nerr\nExit code: 3", true));
    assert_eq!(terminal(&nth(&ran, "shell", 2)), ("a\n", false));
    let background = nth(&cards("background", "Background job"), "shell", 0);
    assert_eq!(snippet(&background), ["# Slow job", "# runs in the background", "echo begun; sleep 3; echo ended"]);
    let input = serde_json::json!({ "command": "ls", "workdir": "/work/code" });
    let elsewhere = super::card("shell", &input.to_string(), "ls", None, None, &super::Names::default());
    assert_eq!(snippet(&elsewhere), ["# in /work/code", "ls"]);
}

#[test]
fn an_edit_or_a_write_is_its_diff_alone_and_a_patch_its_text_over_each_files_changes() {
    let edits = cards("tools", "Every tool");
    for (tool, path, added, removed) in [("write", "new.txt", 2, 0), ("edit", "a.txt", 1, 1)] {
        let c = nth(&edits, tool, 0);
        let Input::Diff(d) = &c.input else { panic!("{tool} is no diff: {:?}", c.input) };
        assert_eq!((d.path.as_deref(), d.hunks.added(), d.hunks.removed()), (Some(path), added, removed), "{tool}");
        assert!(c.is_diff() && c.changes.is_none(), "{tool} shows what it did once");
    }
    assert!(terminal(&nth(&edits, "edit", 1)).1, "one that found nothing to replace");
    let patch = nth(&cards("tools", "Patches"), "patch", 0);
    assert!(json(&patch).starts_with("*** Begin Patch\n*** Add File: added.txt\n+fresh\n"), "{}", json(&patch));
    let Some(changes) = &patch.changes else { panic!("no changes") };
    let headings: Vec<String> = changes.files.iter().map(|f| f.heading().text().0).collect();
    assert_eq!(headings, ["Created added.txt +1", "Updated a.txt +1 −1", "Updated gone.txt +0 −1", "Updated moved.txt +1 −1"]);
}

#[test]
fn a_script_reads_as_its_text() {
    let c = nth(&cards("ends", "Bad ends"), "execute", 0);
    assert_eq!(json(&c), "throw new Error('bad now')");
}

#[test]
fn a_todo_list_is_a_checklist_with_the_one_under_way_in_the_header() {
    let c = nth(&cards("tools", "Every tool"), "todowrite", 0);
    assert_eq!((c.summary.as_str(), c.chips.as_slice()), ("First", &["0/1 done".to_owned()][..]));
    assert_eq!(c.input.drawn(), Drawn::Markdown("- ▸ **First**".into()));
    let todo = |content: &str, status: &str| serde_json::json!({ "content": content, "status": status, "priority": "low" });
    let input = serde_json::json!({ "todos": [todo("One", "completed"), todo("Two", "cancelled"), todo("Three", "pending")] });
    let c = super::card("todowrite", &input.to_string(), "", None, None, &super::Names::default());
    assert_eq!(c.chips, ["1/3 done"]);
    assert_eq!(c.input.drawn(), Drawn::Markdown("- ✓ One\n- – Two *(cancelled)*\n- ○ Three".into()));
}

#[test]
fn a_subagent_reads_as_its_brief_under_its_kind_and_a_launch_as_one_line() {
    let c = nth(&cards("subagents", "Parent"), "subagent", 0);
    assert_eq!((c.summary.as_str(), c.own_summary), ("Outer task", true));
    assert_eq!(c.chips, ["general", "background"]);
    assert_eq!(prose(&c), "Outer work please");
    assert_eq!(line(&c), "launched in background · agent ses_d43dce3a6ffeSW0vBdy2AU7nQA");
}

#[test]
fn a_skill_names_itself() {
    let c = nth(&cards("tools", "Every tool"), "skill", 0);
    assert!(prose(&c).contains("greet"), "{}", prose(&c));
}

#[test]
fn an_answered_question_is_the_users_bubble_and_a_dismissed_one_says_so() {
    let asked = cards("tools", "Every tool");
    let answer = |n: usize| nth(&asked, "question", n).answer.unwrap_or_else(|| panic!("question {n} has no answer"));
    let both = answer(0);
    let picked: Vec<Vec<&str>> =
        both.items.iter().map(|q| q.options.iter().filter(|o| o.picked).map(|o| o.label.as_str()).collect()).collect();
    assert_eq!(picked, [vec!["Red"], vec!["S", "L"]]);
    assert_eq!((both.items[0].header_text(), both.items[1].header_text()), ("COLOUR".into(), "SIZES · PICK ANY".into()));
    assert_eq!(nth(&asked, "question", 0).segments(), [(Field::Answer, Drawn::Plain(both.text()))]);
    let Some(outcome) = answer(1).outcome else { panic!("a dismissed question says nothing") };
    assert_eq!(super::super::outcome_text(&outcome), "Dismissed without an answer");
}

#[test]
fn a_permission_to_change_files_draws_each_one() {
    let file = |name: &str, patch: &str| serde_json::json!({ "file": name, "patch": patch });
    let input = serde_json::json!({ "files": [
        file("/r/a.txt", "Index: a.txt\n--- a.txt\n+++ a.txt\n@@ -1,1 +1,1 @@\n-old\n+new\n"),
        file("/r/b.txt", "--- b.txt\n+++ b.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n"),
        file("/r/image.png", "Binary files differ"),
    ] });
    let files = asked(&input);
    let of: Vec<_> = files.iter().map(|f| (f.path.as_deref(), f.hunks.added(), f.hunks.removed())).collect();
    assert_eq!(of, [(Some("/r/a.txt"), 1, 1), (Some("/r/b.txt"), 2, 0)]);
    assert!(asked(&serde_json::json!({ "command": "ls" })).is_empty());
}
