//! Names for the ids a session's tool calls pass around, read from the calls that minted them (`sessionNames.ts`): a
//! background task's id (an agent, a shell command, a workflow) names what it runs, and a created task's number its
//! subject. A later call's card reads them (`TaskStop`'s header, `SendMessage`'s `→` chip) through a `Lookup`, which
//! keeps each name it read so the card is read again only when one of those changes.

use std::collections::BTreeMap;

use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use serde_json::Value;

use super::agents::{self, is_agent, is_workflow};
use super::json::pick;
use super::shell::is_shell;
use super::tasks::{backgrounded, created};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Names {
    pub background: BTreeMap<String, String>,
    pub tasks: BTreeMap<String, String>,
}

impl Names {
    /// The names `turns` mint. Each result is checked by its wording first, so only the few calls that launch
    /// something have their input parsed.
    pub fn of(turns: &[Turn]) -> Names {
        let mut names = Names::default();
        let calls = turns.iter().flat_map(|t| match &t.kind {
            TurnKind::Assistant { blocks, .. } => blocks.as_slice(),
            _ => &[],
        });
        for b in calls {
            let Block::ToolCall { name, input_json, summary, result: Some(result), .. } = b else { continue };
            let text = result.text.as_str();
            let input = || serde_json::from_str::<Value>(input_json).unwrap_or_default();
            if is_agent(name) {
                if let Some(id) = agents::launch_id(text)
                    && let Some(d) = agents::description(&input())
                {
                    names.background.insert(id.to_owned(), d.to_owned());
                }
            } else if is_shell(name) {
                if let Some(id) = backgrounded(text)
                    && let Some(what) = pick(&input(), &["description", "toolSummary", "command", "CommandLine"])
                {
                    names.background.insert(id.to_owned(), what.lines().next().unwrap_or_default().to_owned());
                }
            } else if is_workflow(name) {
                if let Some(id) = agents::workflow_task(text).filter(|_| !summary.is_empty()) {
                    names.background.insert(id.to_owned(), summary.clone());
                }
            } else if name == "TaskCreate"
                && let Some((n, subject)) = created(text)
            {
                names.tasks.insert(n.to_owned(), subject.to_owned());
            }
        }
        names
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Background,
    Task,
}

/// A name a card looked up and what it found.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NameRead {
    kind: Kind,
    id: String,
    found: Option<String>,
}

impl Names {
    fn get(&self, kind: Kind, id: &str) -> Option<&String> {
        match kind {
            Kind::Background => self.background.get(id),
            Kind::Task => self.tasks.get(id),
        }
    }

    /// Whether every name in `read` still reads as it did.
    pub fn still(&self, read: &[NameRead]) -> bool {
        read.iter().all(|r| self.get(r.kind, &r.id) == r.found.as_ref())
    }
}

/// One card's view of the names, keeping each lookup.
pub struct Lookup<'a> {
    names: &'a Names,
    read: Vec<NameRead>,
}

impl<'a> Lookup<'a> {
    pub fn new(names: &'a Names) -> Lookup<'a> {
        Lookup { names, read: Vec::new() }
    }

    /// What background task `id` runs.
    pub fn background(&mut self, id: &str) -> Option<String> {
        self.look(Kind::Background, id)
    }

    /// Created task `id`'s subject.
    pub fn task(&mut self, id: &str) -> Option<String> {
        self.look(Kind::Task, id)
    }

    fn look(&mut self, kind: Kind, id: &str) -> Option<String> {
        let found = self.names.get(kind, id).cloned();
        self.read.push(NameRead { kind, id: id.to_owned(), found: found.clone() });
        found
    }

    pub fn into_read(self) -> Vec<NameRead> {
        self.read
    }
}
