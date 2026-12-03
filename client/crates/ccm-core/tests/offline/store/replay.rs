//! A view built from the open render plus every tail delta equals a fresh render of the same file, wherever the file
//! was cut when it opened and however the rest arrived: the tail and the full render must never drift apart.

use std::path::Path;

use ccm_core::store::{SessionFile, Tail};
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, Transcript, TranscriptDelta, TurnKind, TurnStats};
use claude_code_manager_core::store::agy::testkit::Fixture;
use serde_json::json;

use super::{RICH, RICH_ID, append, line, store, temp, u, user, write_session};
use crate::sid;

/// The view a delta stream builds, applied the way the contract says.
struct View {
    t: Transcript,
}

impl View {
    fn apply(&mut self, d: TranscriptDelta) {
        let from = usize::try_from(d.from).unwrap_or(usize::MAX);
        assert!(from <= self.t.turns.len(), "a delta starts inside the view: {} > {}", d.from, self.t.turns.len());
        self.t.turns.truncate(from);
        self.t.turns.extend(d.turns);
        for r in d.results {
            for turn in &mut self.t.turns {
                let TurnKind::Assistant { blocks, .. } = &mut turn.kind else { continue };
                for b in blocks {
                    if let Block::ToolCall { id, result, .. } = b
                        && *id == r.tool_id
                    {
                        *result = Some(r.clone());
                    }
                }
            }
        }
        if let Some(title) = d.title {
            self.t.title = title;
            self.t.latest_prompt = d.latest_prompt;
        }
        if let Some(stats) = d.stats {
            self.t.stats = stats;
        }
    }

    fn drain(&mut self, tail: &mut Tail) {
        if let Some(d) = tail.step().unwrap_or_else(|e| panic!("step: {e}")) {
            self.apply(d);
        }
    }
}

fn open(file: &SessionFile) -> (View, Tail) {
    let opened = store(None, None).open(file, None).unwrap_or_else(|e| panic!("open: {e}"));
    (View { t: opened.transcript }, opened.tail.unwrap_or_else(|| panic!("the live branch has a tail")))
}

fn fresh(file: &SessionFile) -> Transcript {
    store(None, None).open(file, None).unwrap_or_else(|e| panic!("open: {e}")).transcript
}

/// The rich session's live branch (its abandoned draft left out: a tail only ever extends the live one), then a slash
/// command whose output is its own line, a reply that calls a tool and finishes after the result, and a prompt.
fn linear() -> Vec<String> {
    let draft = [6, 7].map(|n| format!("\"uuid\":\"{}\"", u(n)));
    let mut lines: Vec<String> = RICH.lines().filter(|l| !draft.iter().any(|d| l.contains(d.as_str()))).map(|l| format!("{l}\n")).collect();
    let command = "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args></command-args>";
    lines.push(line(user(command), RICH_ID, 0x20, Some(16), 20));
    lines.push(line(user("<local-command-stdout>Set model to opus</local-command-stdout>"), RICH_ID, 0x21, Some(0x20), 21));
    lines.push(line(user("Read a.rs"), RICH_ID, 0x22, Some(0x21), 22));
    let call = json!([{ "type": "tool_use", "id": "toolu_7", "name": "Read", "input": { "file_path": "/work/app/a.rs" } }]);
    lines.push(line(super::reply("msg_7", call), RICH_ID, 0x23, Some(0x22), 23));
    let result = json!([{ "type": "tool_result", "tool_use_id": "toolu_7", "content": "fn main() {}" }]);
    lines.push(line(json!({ "type": "user", "message": { "role": "user", "content": result } }), RICH_ID, 0x24, Some(0x23), 24));
    lines.push(line(super::text_reply("msg_8", "It is empty."), RICH_ID, 0x25, Some(0x24), 25));
    lines.push(line(user("Thanks again"), RICH_ID, 0x26, Some(0x25), 26));
    lines
}

fn claude(path: &Path) -> SessionFile {
    SessionFile { id: sid(RICH_ID), provider: Provider::Claude, path: path.to_path_buf(), project: "app".to_owned() }
}

fn assert_same(view: &Transcript, want: &Transcript, why: &str) {
    for (i, (got, want)) in view.turns.iter().zip(&want.turns).enumerate() {
        assert_eq!(got, want, "turn {i} ({why})");
    }
    assert_eq!(view.turns.len(), want.turns.len(), "{why}: {:#?}", view.turns);
    assert_eq!((&view.title, &view.latest_prompt), (&want.title, &want.latest_prompt), "{why}");
    assert_eq!(view.stats, want.stats, "{why}");
}

#[test]
fn a_claude_view_built_from_deltas_matches_a_fresh_render_wherever_it_opened() {
    let lines = linear();
    for cut in 1..lines.len() {
        for one_by_one in [true, false] {
            let (_tmp, root) = temp();
            let path = write_session(&root, "-work-app", RICH_ID, &lines[..cut].concat());
            let file = claude(&path);
            let (mut view, mut tail) = open(&file);
            if one_by_one {
                for l in &lines[cut..] {
                    append(&path, l);
                    view.drain(&mut tail);
                }
            } else {
                append(&path, &lines[cut..].concat());
                view.drain(&mut tail);
            }
            assert_same(&view.t, &fresh(&file), &format!("opened at line {cut}, one by one: {one_by_one}"));
        }
    }
}

#[test]
fn an_agy_view_built_from_deltas_matches_a_fresh_render_step_by_step() {
    let (_tmp, root) = temp();
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&root, cid, "/work/app");
    session.user("build it");
    let files = session.write();
    let file = SessionFile { id: sid(&cid.to_string()), provider: Provider::Agy, path: files.db.clone(), project: "app".to_owned() };
    let (mut view, mut tail) = open(&file);
    let steps: [&dyn Fn(&mut Fixture); 6] = [
        &|s| {
            s.planner("", &[("run_command", json!({ "CommandLine": "make" }))]);
        },
        &|s| {
            s.result("RUNNING");
        },
        // agy settles a backgrounded command in place: only the shown call's result changes.
        &|s| {
            s.line(|l| l["content"] = json!("built"));
        },
        &|s| {
            s.planner("Built.", &[]);
        },
        &|s| {
            s.checkpoint("We built it.");
        },
        &|s| {
            s.user("ship it").planner("Shipped.", &[]);
        },
    ];
    for (i, step) in steps.iter().enumerate() {
        step(&mut session);
        session.write();
        view.drain(&mut tail);
        assert_same(&view.t, &fresh(&file), &format!("after step {i}"));
    }
    assert_ne!(view.t.stats, TurnStats::default());
}
