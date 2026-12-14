//! The live tail of an open `agy` session. `agy` settles steps in place after exporting them (a canceled call, a
//! backgrounded command), so each wake re-renders the session and reports what changed since the last render.

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::transcript;
use crate::session::render::{Heading, RenderedBlock, RenderedSession, RenderedTurn, SessionStats, ToolCallResult, ToolResultUpdate};

/// What a wake found since the last one.
#[derive(Debug, Default)]
pub struct Delta {
    /// New turns, oldest first. An assistant turn whose `uuid` is the shown transcript's last turn's carries only
    /// the steps added to it since: its blocks and uuids extend that turn.
    pub turns: Vec<RenderedTurn>,
    pub results: Vec<ToolResultUpdate>,
    pub heading: Option<Heading>,
    /// The header's figures and step count, when either changed.
    pub stats: Option<(SessionStats, usize)>,
}

pub struct Tail {
    db: PathBuf,
    project_label: String,
    shown: RenderedSession,
}

impl Tail {
    /// Carry on from `opened`, the render the window already shows.
    pub fn new(db: &Path, opened: RenderedSession) -> Tail {
        Tail { db: db.to_path_buf(), project_label: opened.project_label.clone(), shown: opened }
    }

    pub fn step(&mut self) -> Result<Delta> {
        let next = transcript::open(&self.db, self.project_label.clone())?;
        let (turns, results) = diff(&self.shown.turns, &next.turns);
        let heading = (next.heading() != self.shown.heading()).then(|| next.heading());
        let stats = (next.stats != self.shown.stats || next.event_count != self.shown.event_count)
            .then(|| (next.stats.clone(), next.event_count));
        self.shown = next;
        Ok(Delta { turns, results, heading, stats })
    }
}

fn head(turn: &RenderedTurn) -> Option<&str> {
    match turn {
        RenderedTurn::User { uuid, .. } | RenderedTurn::Assistant { uuid, .. } | RenderedTurn::TaskNotification { uuid, .. } => {
            Some(uuid)
        }
        other => other.uuids().first().map(String::as_str),
    }
}

/// The same turn in both renders: steps only ever append, so a turn keeps its place and its head step.
fn same_turn(a: &RenderedTurn, b: &RenderedTurn) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b) && head(a) == head(b)
}

fn result_differs(a: &ToolCallResult, b: &ToolCallResult) -> bool {
    a.text != b.text || a.is_error != b.is_error
}

fn update(id: &str, r: &ToolCallResult, replace: bool) -> ToolResultUpdate {
    ToolResultUpdate {
        tool_use_id: id.to_string(),
        text: r.text.clone(),
        is_error: r.is_error,
        images: r.images.clone(),
        file_changes: r.file_changes.as_deref().cloned(),
        replace,
    }
}

/// Results that arrived or changed on calls `before` already showed.
fn settled(before: &[RenderedBlock], after: &[RenderedBlock], out: &mut Vec<ToolResultUpdate>) {
    for (b, a) in before.iter().zip(after) {
        let (RenderedBlock::ToolCall { id, result: was, .. }, RenderedBlock::ToolCall { id: same, result: Some(now), .. }) = (b, a)
        else {
            continue;
        };
        match was {
            _ if id != same => {}
            None => out.push(update(id, now, false)),
            Some(was) if result_differs(was, now) => out.push(update(id, now, true)),
            Some(_) => {}
        }
    }
}

/// The turns and results `next` adds to `prev`.
fn diff(prev: &[RenderedTurn], next: &[RenderedTurn]) -> (Vec<RenderedTurn>, Vec<ToolResultUpdate>) {
    let mut results = Vec::new();
    let kept = prev.iter().zip(next).take_while(|(p, n)| same_turn(p, n)).count();
    for (p, n) in prev[..kept].iter().zip(&next[..kept]) {
        if let (RenderedTurn::Assistant { blocks: was, .. }, RenderedTurn::Assistant { blocks: now, .. }) = (p, n) {
            settled(was, now, &mut results);
        }
    }
    let mut turns = Vec::new();
    // The last shown turn may have grown: a reply that called a tool goes on after its result, and a step's usage
    // lands once it finishes, after its text showed.
    if kept > 0 && kept == prev.len() {
        if let (
            RenderedTurn::Assistant { blocks: was, uuids: had, context_tokens: had_context, .. },
            RenderedTurn::Assistant { blocks, uuids, fork_uuid, context_tokens, .. },
        ) = (&prev[kept - 1], &next[kept - 1])
        {
            if blocks.len() > was.len() || uuids.len() > had.len() || context_tokens != had_context {
                let mut grown = next[kept - 1].clone();
                if let RenderedTurn::Assistant { blocks: b, uuids: u, fork_uuid: f, .. } = &mut grown {
                    *b = blocks[was.len().min(blocks.len())..].to_vec();
                    *u = uuids.iter().filter(|x| !had.contains(x)).cloned().collect();
                    f.clone_from(fork_uuid);
                }
                turns.push(grown);
            }
        }
    }
    turns.extend(next[kept..].iter().cloned());
    (turns, results)
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn tail(s: &mut Fixture) -> Tail {
        let db = s.write().db;
        Tail::new(&db, transcript::open(&db, "app".into()).unwrap())
    }

    fn kinds(turns: &[RenderedTurn]) -> Vec<&'static str> {
        turns
            .iter()
            .map(|t| match t {
                RenderedTurn::User { .. } => "user",
                RenderedTurn::Assistant { .. } => "assistant",
                RenderedTurn::Compaction { .. } => "compaction",
                RenderedTurn::Summary { .. } => "summary",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn a_new_prompt_and_reply_arrive_as_new_turns() {
        let root = temp_root("tail-new");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("hi").planner("hello", &[]);
        let mut t = tail(&mut s);
        assert!(t.step().unwrap().turns.is_empty(), "nothing changed");

        s.user("again").planner("sure", &[]);
        s.write();
        let d = t.step().unwrap();
        assert_eq!(kinds(&d.turns), ["user", "assistant"]);
        let (_, steps) = d.stats.expect("the step count grew");
        assert_eq!(steps, 4);
    }

    #[test]
    fn a_reply_going_on_after_its_tool_extends_the_shown_turn() {
        let root = temp_root("tail-grow");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("list").planner("", &[("run_command", json!({ "CommandLine": "ls" }))]);
        let mut t = tail(&mut s);
        let RenderedTurn::Assistant { uuid: head, .. } = t.shown.turns[1].clone() else { panic!() };

        s.result("a.txt").planner("one file", &[]);
        s.write();
        let d = t.step().unwrap();
        assert_eq!(d.results.len(), 1, "the call's result back-fills");
        assert!(!d.results[0].replace);
        let [RenderedTurn::Assistant { uuid, blocks, uuids, .. }] = d.turns.as_slice() else { panic!("{:?}", d.turns) };
        assert_eq!(uuid, &head, "continues the shown turn");
        assert!(matches!(blocks.as_slice(), [RenderedBlock::Text { text }] if text == "one file"), "only the new blocks");
        assert_eq!(uuids.len(), 2, "the result step and the new planner step");
    }

    /// A reply's text shows while agy writes it; its usage lands when it finishes, and the shown reply takes it on.
    #[test]
    fn usage_landing_after_the_text_updates_the_shown_reply() {
        let root = temp_root("tail-context");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("hi").planner("hello", &[]).generating();
        let mut t = tail(&mut s);
        let mut shown = t.shown.turns.clone();
        assert!(matches!(shown[1], RenderedTurn::Assistant { context_tokens: None, .. }));

        s.line(|l| {
            l["status"] = json!("DONE");
            l["input_tokens"] = json!(9_000);
            l["cache_read_tokens"] = json!(500);
        })
        .step(|st| st.status = crate::store::agy::DONE);
        s.write();
        let d = t.step().unwrap();
        let [RenderedTurn::Assistant { blocks, uuids, context_tokens, .. }] = d.turns.as_slice() else { panic!("{:?}", d.turns) };
        assert!(blocks.is_empty() && uuids.is_empty(), "nothing new to draw");
        assert_eq!(*context_tokens, Some(9_500));
        d.turns.into_iter().for_each(|turn| crate::session::render::push_turn(&mut shown, turn));
        let json = |turns: &[RenderedTurn]| serde_json::to_value(turns).unwrap();
        assert_eq!(json(&shown), json(&t.shown.turns), "joined, as a whole render draws it");
    }

    #[test]
    fn a_settled_result_replaces_the_one_shown() {
        let root = temp_root("tail-replace");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("build").planner("", &[("run_command", json!({ "CommandLine": "make" }))]).result("RUNNING");
        let mut t = tail(&mut s);

        s.line(|l| l["content"] = json!("built"));
        s.write();
        let d = t.step().unwrap();
        assert!(d.turns.is_empty());
        assert_eq!(d.results.len(), 1);
        assert!(d.results[0].replace, "a shown result is overwritten, not skipped");
        assert_eq!(d.results[0].text, "built");
    }

    #[test]
    fn a_rename_changes_only_the_heading() {
        let root = temp_root("tail-title");
        let cid = Uuid::new_v4();
        let mut s = Fixture::new(&root, cid, "/work/app");
        s.user("hi").planner("hello", &[]);
        let mut t = tail(&mut s);
        std::fs::create_dir_all(root.join("annotations")).unwrap();
        std::fs::write(root.join("annotations").join(format!("{cid}.pbtxt")), "title:\"Renamed\"\n").unwrap();
        let d = t.step().unwrap();
        let h = d.heading.expect("a new heading");
        assert_eq!((h.title.as_str(), h.latest_prompt.as_deref()), ("Renamed", Some("hi")));
        assert!(d.turns.is_empty() && d.stats.is_none());
    }
}
