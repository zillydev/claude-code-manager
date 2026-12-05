//! What a turn is, and what a document is: a top-level session or one of its children.

use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    User,
    Assistant,
    /// A slash command the user ran.
    Command,
    /// A `!` shell command the user ran, with its output as the turn's one call.
    Bash,
    /// A background task's notice, with its report as the turn's one call.
    Task,
    /// A message from a teammate, a subagent or another session: `sender (kind · tag): body`.
    Peer,
    /// The "continued from a previous conversation" turn a compaction writes.
    Recap,
    ApiError,
    System,
    Summary,
    /// Claude Code's `[Request interrupted by user]` line: the user stopped the reply.
    Interrupt,
    /// One phase of a workflow run, with its agents as the turn's calls.
    Phase,
    /// A swarm board line assigning work: `swarm add`'s brief.
    Brief,
    /// A swarm board line an agent posted.
    Post,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::User => "user",
            Kind::Assistant => "assistant",
            Kind::Command => "command",
            Kind::Bash => "bash",
            Kind::Task => "task",
            Kind::Peer => "peer",
            Kind::Recap => "recap",
            Kind::ApiError => "error",
            Kind::System => "system",
            Kind::Summary => "summary",
            Kind::Interrupt => "interrupt",
            Kind::Phase => "phase",
            Kind::Brief => "brief",
            Kind::Post => "post",
        }
    }

    /// Whether the turn is a notice that starts a reply without the user: a task's or a peer's.
    pub fn is_notice(self) -> bool {
        matches!(self, Kind::Task | Kind::Peer)
    }

    /// Whether the turn is something the user did.
    pub fn is_user_side(self) -> bool {
        matches!(self, Kind::User | Kind::Command | Kind::Bash | Kind::Interrupt)
    }
}

/// What a [`super::Doc`] is: a top-level session, or a document read beside one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DocKind {
    #[default]
    Session,
    Subagent,
    Teammate,
    WorkflowAgent,
    SwarmWorker,
    Workflow,
    SwarmBoard,
}

impl DocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DocKind::Session => "session",
            DocKind::Subagent => "subagent",
            DocKind::Teammate => "teammate",
            DocKind::WorkflowAgent => "workflow_agent",
            DocKind::SwarmWorker => "swarm_worker",
            DocKind::Workflow => "workflow",
            DocKind::SwarmBoard => "swarm_board",
        }
    }
}

/// Where a document sits in its family; the default is a top-level session.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Origin {
    pub kind: DocKind,
    /// The scoped address, `<parent>/<child>` (`da50b299/wf_c9ba42b7`); empty for a top-level session.
    pub addr: String,
    /// The id of the top-level session the document belongs to.
    pub parent: Option<String>,
    /// `#n.k` of the call in the parent that spawned it, when known.
    pub spawn: Option<String>,
    /// The kind's metadata, as `info --json` prints it.
    pub meta: Map<String, Value>,
    /// Named text that is not a turn: a workflow's `script`, `args`, `logs`, `result` and `error`.
    pub sections: Vec<Section>,
    /// What `read`, `outline` and `show` add from the document's family.
    pub marks: super::marks::Marks,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_and_workflow_turns_are_neither_the_users_nor_notices() {
        for k in [Kind::Phase, Kind::Brief, Kind::Post] {
            assert!(!k.is_user_side() && !k.is_notice(), "{}", k.label());
        }
        assert_eq!([Kind::Phase, Kind::Brief, Kind::Post].map(Kind::label), ["phase", "brief", "post"]);
    }

    #[test]
    fn a_document_is_a_session_unless_its_origin_says_otherwise() {
        let o = Origin::default();
        assert_eq!((o.kind.as_str(), o.addr.as_str(), o.parent), ("session", "", None));
        let all = [
            DocKind::Session,
            DocKind::Subagent,
            DocKind::Teammate,
            DocKind::WorkflowAgent,
            DocKind::SwarmWorker,
            DocKind::Workflow,
            DocKind::SwarmBoard,
        ];
        let labels = all.map(DocKind::as_str);
        assert_eq!(labels, ["session", "subagent", "teammate", "workflow_agent", "swarm_worker", "workflow", "swarm_board"]);
    }
}
