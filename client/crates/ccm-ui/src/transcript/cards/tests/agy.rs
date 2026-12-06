//! Agy's tools in `cards-agy.json`.

use super::super::{Drawn, Input};
use super::{Of, cards_of, json, line, nth, prose, terminal};

const SESSION: Of = Of::Agy;

#[test]
fn agy_edits_read_as_diffs() {
    let cards = cards_of(SESSION);
    let diff = |name: &str| match nth(&cards, name, 0).input {
        Input::Diff(d) => d,
        other => panic!("{name} reads as {other:?}"),
    };
    let replace = diff("replace_file_content");
    assert_eq!((replace.path.as_deref(), replace.hunks.added(), replace.hunks.removed()), (Some("/work/code/a.py"), 1, 1));
    let multi = diff("multi_replace_file_content");
    assert_eq!((multi.hunks.added(), multi.hunks.removed(), multi.hunks.lines.len()), (2, 2, 5));
    assert_eq!((diff("write_to_file").hunks.added(), diff("write_to_file").hunks.removed()), (3, 0));
    assert_eq!(diff("edit_file").path.as_deref(), Some("/work/code/c.ts"));
    assert_eq!(diff("write_file").hunks.added(), 1);
}

#[test]
fn run_command_reads_as_a_snippet_and_names_its_background_task() {
    let cards = cards_of(SESSION);
    let build = nth(&cards, "run_command", 0);
    let Input::Shell(lines) = &build.input else { panic!("no snippet") };
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "# Build and test",
            "# in /work/code/web",
            "# keeps running as a daemon",
            "# runs outside the sandbox",
            "# notifies after 2m",
            "npm run build",
            "npm test",
        ]
    );
    let manage = nth(&cards, "manage_task", 0);
    assert_eq!((manage.summary.as_str(), manage.chips.as_slice()), ("Build and test", &["task-3".to_owned()][..]));
    assert_eq!(prose(&manage), "Sends input to task `task-3`\n\n```\ny\n```");
    assert_eq!(terminal(&nth(&cards, "run_command", 1)), ("make: *** No rule to make target 'nope'.  Stop.", true));
}

#[test]
fn agy_reads_and_searches_read_as_json() {
    let cards = cards_of(SESSION);
    for name in ["view_file", "grep_search", "find_by_name", "list_dir", "search_web", "read_url_content"] {
        let c = nth(&cards, name, 0);
        assert!(json(&c).starts_with("{\n  \""), "{name}");
        assert!(!terminal(&c).1, "{name}");
    }
}

#[test]
fn agy_subagents_messages_and_plans_read_as_briefs_and_checklists() {
    let cards = cards_of(SESSION);
    let team = nth(&cards, "invoke_subagent", 0);
    assert_eq!(prose(&team), "**researcher**\n\nFind the steps table.\n\n**reviewer**\n\nReview it.");
    assert_eq!(team.chips, ["gemini-3-pro", "high", "background"]);
    assert_eq!(line(&team), "launched in background · agent 4f1e9a2b-0000-4000-8000-000000000001");
    let writer = nth(&cards, "invoke_subagent", 1);
    assert_eq!(prose(&writer), "Draft the **docs**.");
    assert!(writer.chips.is_empty());
    let define = nth(&cards, "define_subagent", 0);
    assert_eq!(prose(&define), "Defines subagent `linter`\n\n*Runs lints*\n\n**Allowed** write tools\n\nYou lint.");
    let send = nth(&cards, "send_message", 0);
    assert_eq!(send.chips, ["→ researcher"], "the recipient named by its launch");
    assert_eq!((prose(&send), line(&send)), ("Any progress?", "Message sent to researcher."));
    let post = nth(&cards, "post_message", 0);
    assert!(post.chips.is_empty());
    assert_eq!(prose(&post), "Halfway.");
    let schedule = nth(&cards, "schedule", 0);
    assert_eq!(prose(&schedule), "Fires in 5m, at most 3 times\n\n**Cancelled by** any message\n\nCheck the build.");
    let steps = nth(&cards, "update_steps", 0);
    assert_eq!((steps.summary.as_str(), steps.chips.as_slice()), ("Port", &["1/5 done".to_owned()][..]));
    let Input::Checklist(list) = &steps.input else { panic!("update_steps is no checklist") };
    assert_eq!(list.len(), 5);
    assert_eq!(
        steps.input.drawn(),
        Drawn::Markdown("- ✓ Read\n- ▸ **Port**\n- ○ Test\n- – Docs *(skipped)*\n- ✗ Ship *(failed)*".to_owned())
    );
    let wf = nth(&cards, "run_workflow", 0);
    assert_eq!(prose(&wf), "Nightly\n\n```python\nprint('hi')\n```");
}

#[test]
fn agy_questions_answer_by_number_and_a_skip_is_a_dismissal() {
    let cards = cards_of(SESSION);
    let Some(answered) = nth(&cards, "ask_question", 0).answer else { panic!("no answer") };
    let picked: Vec<(&str, bool)> = answered.items[0].options.iter().map(|o| (o.label.as_str(), o.picked)).collect();
    assert_eq!(picked, [("staging", true), ("production", false)]);
    let Some(skipped) = nth(&cards, "ask_question", 1).answer else { panic!("no dismissal") };
    assert!(skipped.items[0].options.iter().all(|o| !o.picked));
    assert_eq!(skipped.outcome.as_ref().map(super::super::outcome_text), Some("Dismissed without an answer"));
}
