//! What a document's family adds to how it reads: where each spawning call's child is (a workflow's agent calls
//! included), and which board an Agy coordinator's wakeups read.

use std::collections::HashMap;

use serde_json::Value;

use super::about::Kin;
use super::family::{links, Child};
use super::tool::WORKFLOW_AGENT;
use super::{tokens, Doc, DocKind};
use crate::store::Provider;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marks {
    /// ` [→ <addr> · <stats>]` for each spawning call, by (turn ordinal, call k).
    pub spawns: HashMap<(usize, usize), String>,
    /// The scoped address of the swarm board an Agy coordinator's wakeups read; `None` leaves them uncollapsed.
    pub board: Option<String>,
}

impl Marks {
    /// What call `k` of turn #`n` ends its line with: empty unless it spawned a child.
    pub fn spawn(&self, n: usize, k: usize) -> &str {
        self.spawns.get(&(n, k)).map_or("", String::as_str)
    }
}

/// Fill in `doc`'s marks from its relatives.
pub fn mark(doc: &mut Doc, kin: &Kin) {
    let f = &kin.family;
    let mut spawns: HashMap<(usize, usize), String> = links(doc, f)
        .into_iter()
        .filter(|(_, (_, k))| *k > 0)
        .filter_map(|(id, (turn, k))| {
            let child = f.get(&id)?;
            Some(((doc.turns[turn].n, k), format!(" [→ {} · {}]", f.addr(child), stats(child))))
        })
        .collect();
    // A workflow's agent calls are its agents: each names the address its transcript opens at.
    if doc.origin.kind == DocKind::Workflow {
        for turn in &doc.turns {
            for c in turn.calls().filter(|c| c.name == WORKFLOW_AGENT) {
                if let Some(agent) = f.agent_of(&doc.session_id, &c.id).filter(|a| a.path.is_file()) {
                    spawns.insert((turn.n, c.k), format!(" [→ {}]", f.addr(agent)));
                }
            }
        }
    }
    // A worker is woken by the board too, but rarely; only a coordinator's transcript fills with wakeups.
    let board = match doc.provider {
        Provider::Agy if kin.of.is_none() => f.children.iter().find(|c| c.kind == DocKind::SwarmBoard).map(|c| f.addr(c)),
        _ => None,
    };
    doc.origin.marks = Marks { spawns, board };
}

/// What the family's index says about a child without opening it: a run's size, else its kind.
fn stats(c: &Child) -> String {
    let u = |k: &str| c.meta.get(k).and_then(Value::as_u64);
    let mut facts: Vec<String> = match c.kind {
        DocKind::Workflow => [u("agentCount").map(|n| format!("{n} agent{}", if n == 1 { "" } else { "s" })), u("totalTokens").map(tokens)]
            .into_iter()
            .flatten()
            .collect(),
        _ => Vec::new(),
    };
    if facts.is_empty() {
        facts.push(c.kind.as_str().to_string());
    }
    if c.inherited {
        facts.push("a fork's copy".to_string());
    }
    facts.join(" · ")
}

#[cfg(test)]
mod tests {
    use crate::session::reader::treekit::*;

    #[test]
    fn a_spawning_call_names_its_child_and_a_coordinator_its_board() {
        let tmp = Tmp::new("marks");
        let doc = marked(&claude(&tmp));
        assert_eq!(doc.origin.marks.spawn(2, 1), " [→ da50b299/wf_c9ba42b7 · 5 agents · 6.0K tok]");
        assert_eq!(doc.origin.marks.spawn(2, 2), " [→ da50b299/a70cd75c · subagent]");
        assert_eq!((doc.origin.marks.spawn(2, 3), doc.origin.marks.board.as_deref()), ("", None), "a Claude session has no board");

        let root = agy(&tmp);
        let path = |cid: &str| root.join("conversations").join(format!("{cid}.db"));
        let coord = marked(&path(COORD));
        assert_eq!(coord.origin.marks.board.as_deref(), Some("0a572bd7/board"));
        assert_eq!(coord.origin.marks.spawns.values().filter(|m| m.contains("0a572bd7/stage2-integrator · swarm_worker")).count(), 1);
        let fork = marked(&path(FORK));
        assert_eq!(fork.origin.marks.board.as_deref(), Some("a9d23263/board"), "a fork's copy of the swarm still names its wakeups' board");
    }

    #[test]
    fn a_workflow_s_agent_call_names_the_address_its_transcript_opens_at() {
        use crate::session::reader::{about::Kin, address, view};
        let tmp = Tmp::new("marks-wf");
        claude(&tmp);
        let opened = address::open(&tmp.roots(), "da50b299/wf_c9ba42b7").unwrap();
        let mut doc = opened.doc;
        let kin = Kin::new(&doc, opened.family);
        super::mark(&mut doc, &kin);
        assert_eq!((doc.origin.marks.spawn(1, 1), doc.origin.marks.spawn(1, 2)), (" [→ da50b299/a6563289]", " [→ da50b299/a0000000000000003]"));
        assert_eq!(doc.origin.marks.spawn(2, 1), "", "an agent that left no transcript has no address that opens");
        let shown = view::show(&doc, doc.resolve("1.1").unwrap(), &Default::default(), &opts(&opened.name)).unwrap();
        assert!(shown.lines().next().unwrap().contains("· workflow_agent [→ da50b299/a6563289] · "), "{shown}");
    }

    #[test]
    fn read_and_show_end_a_spawning_call_with_where_its_child_is() {
        use crate::session::reader::view::{self, Detail, LineFilter, Opts};
        let tmp = Tmp::new("marks-read");
        let doc = marked(&claude(&tmp));
        let turn = doc.resolve("2").unwrap();
        let slices = doc.slices(Some(turn), Some(turn)).unwrap();
        let calls = view::read(&doc, &slices, None, &opts("da50b299"));
        assert!(calls.contains("▸2 Agent: y → Spawned. ⏎ agentId: a70cd75ca0f100098 (internal ID) [→ da50b299/a70cd75c · subagent]\n"), "{calls}");
        let results = view::read(&doc, &slices, None, &Opts { detail: Detail::Results, ..opts("da50b299") });
        assert!(results.contains("▸1 Workflow: {\"script\":\"x\"} [→ da50b299/wf_c9ba42b7 · 5 agents · 6.0K tok]\n"), "{results}");
        let shown = view::show(&doc, doc.resolve("2.2").unwrap(), &LineFilter::default(), &opts("da50b299")).unwrap();
        assert!(shown.lines().next().unwrap().contains("· call 2 of 2 · Agent [→ da50b299/a70cd75c · subagent] · "), "{shown}");
    }
}
