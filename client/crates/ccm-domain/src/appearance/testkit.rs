//! Turn builders shared by the view-rule tests.

use crate::backend::transcript::{Block, ToolResult, Turn, TurnKind};
use crate::session::{LineageRefs, Provider, SessionId, SessionRow, SessionState};

pub fn turn(uuids: &[&str], kind: TurnKind) -> Turn {
    Turn {
        uuid: uuids.first().map_or_else(String::new, |u| (*u).to_owned()),
        uuids: uuids.iter().map(|u| (*u).to_owned()).collect(),
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: None,
        kind,
    }
}

pub fn user(uuid: &str, text: &str) -> Turn {
    turn(&[uuid], TurnKind::User { text: text.to_owned(), images: Vec::new() })
}

pub fn assistant(uuids: &[&str], blocks: Vec<Block>) -> Turn {
    turn(uuids, TurnKind::Assistant { model: None, effort: None, fast: None, context_tokens: None, block_times: Vec::new(), blocks })
}

pub fn text(t: &str) -> Block {
    Block::Text { text: t.to_owned() }
}

pub fn call(name: &str, result: Option<&str>) -> Block {
    Block::ToolCall {
        id: format!("t-{name}"),
        name: name.to_owned(),
        input_json: "{}".to_owned(),
        summary: String::new(),
        result: result.map(|r| ToolResult::text(format!("t-{name}"), r.to_owned(), false)),
        context_tokens: None,
    }
}

pub fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

/// A session row named `id` (its title too) with the given lineage.
pub fn row(id: &str, lineage: LineageRefs) -> SessionRow {
    SessionRow {
        id: sid(id),
        machine: Default::default(),
        title: id.to_owned(),
        has_generated_title: false,
        project: "proj".to_owned(),
        state: SessionState::Idle,
        provider: Provider::Claude,
        cwd: None,
        git_branch: None,
        file_path: format!("/p/{id}.jsonl"),
        mtime_ms: 0,
        last_event_ms: None,
        latest_prompt: None,
        awaiting_input: false,
        open_asks: Vec::new(),
        total_tokens: 0,
        model: None,
        effort: None,
        spawned_by: None,
        automation: None,
        lineage,
    }
}

pub fn forked(parent: &str, message: &str) -> LineageRefs {
    LineageRefs { forked_from: Some(sid(parent)), forked_from_message: Some(message.to_owned()), ..LineageRefs::default() }
}

pub fn copied(parent: &str, message: &str) -> LineageRefs {
    LineageRefs { copied_from: Some(sid(parent)), copied_from_message: Some(message.to_owned()), ..LineageRefs::default() }
}
