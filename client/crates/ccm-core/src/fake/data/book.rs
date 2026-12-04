//! A session's turns as a scenario writes them: fixed ids from the session's number, turns on a fixed clock, and the
//! blocks a reply holds.

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ImageAttachment, PromptId};
use ccm_domain::backend::transcript::{Block, FileChanges, ToolResult, Turn, TurnKind};

use super::build::{BASE_MS, OPUS, SESSION_GAP_MS, TURN_GAP_MS};
use crate::fake::script::{Beat, Reply};

/// Session `ns`'s id, a UUID with `ns` in its first and last groups.
pub(super) fn sid(ns: u32) -> SessionId {
    SessionId::new(format!("{ns:08x}-5e55-4000-8000-{ns:012x}")).unwrap_or_else(|e| panic!("scenario ids are UUIDs: {e}"))
}

/// The n-th prompt a scenario sends on session `ns` (a client-minted id).
pub(super) fn prompt(ns: u32, n: u32) -> PromptId {
    PromptId(format!("{ns:08x}-0000-4000-a000-{n:012x}"))
}

/// The n-th line uuid (from 1) of session `ns`'s scenario file.
pub(super) fn line(ns: u32, n: u64) -> String {
    format!("{ns:08x}-0000-4000-8000-{n:012x}")
}

/// One session's turns, with ids and times from its number.
pub(super) struct Book {
    ns: u32,
    n: u64,
    /// Tool calls minted, for their ids.
    calls: u64,
    at: i64,
    turns: Vec<Turn>,
}

impl Book {
    pub(super) fn new(ns: u32) -> Book {
        Book { ns, n: 0, calls: 0, at: BASE_MS + i64::from(ns % 1000) * SESSION_GAP_MS, turns: Vec::new() }
    }

    /// The book's clock started `turns` turn gaps earlier, so a long book can end before its scenario's other sessions.
    pub(super) fn rewound(mut self, turns: usize) -> Book {
        self.at = self.at.saturating_sub(i64::try_from(turns).unwrap_or(i64::MAX).saturating_mul(TURN_GAP_MS));
        self
    }

    /// A new line uuid of this session's file.
    pub(super) fn uuid(&mut self) -> String {
        self.n += 1;
        line(self.ns, self.n)
    }

    /// A one-line turn of `kind`.
    pub(super) fn push(&mut self, kind: TurnKind) -> &mut Book {
        let uuid = self.uuid();
        self.at += TURN_GAP_MS;
        let turn = Turn {
            uuids: vec![uuid.clone()],
            fork_uuid: Some(uuid.clone()),
            uuid,
            sent_as: None,
            merged_uuids: Vec::new(),
            message_ids: Vec::new(),
            at_ms: Some(self.at),
            kind,
        };
        self.turns.push(turn);
        self
    }

    pub(super) fn user(&mut self, text: &str) -> &mut Book {
        self.push(TurnKind::User { text: text.to_owned(), images: Vec::new() })
    }

    /// A prompt with pasted images.
    pub(super) fn user_with(&mut self, text: &str, images: Vec<ImageAttachment>) -> &mut Book {
        self.push(TurnKind::User { text: text.to_owned(), images })
    }

    /// An assistant reply of one API message from Opus at high effort.
    pub(super) fn reply(&mut self, blocks: Vec<Block>) -> &mut Book {
        self.reply_as(OPUS, Some("high"), blocks)
    }

    /// An assistant reply of one API message: a line per block, and a result line after each call that has one.
    pub(super) fn reply_as(&mut self, model: &str, effort: Option<&str>, blocks: Vec<Block>) -> &mut Book {
        let message = format!("msg_{:08x}_{:06}", self.ns, self.n + 1);
        let (mut uuids, mut message_ids) = (Vec::new(), Vec::new());
        for block in &blocks {
            uuids.push(self.uuid());
            message_ids.push(message.clone());
            if let Block::ToolCall { result: Some(_), .. } = block {
                uuids.push(self.uuid());
            }
        }
        self.at += TURN_GAP_MS;
        let (Some(uuid), Some(last)) = (uuids.first().cloned(), uuids.last().cloned()) else { return self };
        let kind = TurnKind::Assistant { model: Some(model.to_owned()), effort: effort.map(str::to_owned), blocks };
        let turn =
            Turn { uuid, uuids, sent_as: None, merged_uuids: Vec::new(), message_ids, fork_uuid: Some(last), at_ms: Some(self.at), kind };
        self.turns.push(turn);
        self
    }

    /// A tool call with its result.
    pub(super) fn tool(&mut self, name: &str, input_json: &str, output: &str, is_error: bool) -> Block {
        let mut call = self.pending(name, input_json);
        if let Block::ToolCall { id, result, .. } = &mut call {
            *result = Some(ToolResult::text(id.clone(), output, is_error));
        }
        call
    }

    /// A tool call that never got a result, headed as the store heads it.
    pub(super) fn pending(&mut self, name: &str, input_json: &str) -> Block {
        self.calls += 1;
        let id = format!("toolu_{:08x}_{:06}", self.ns, self.calls);
        let summary = crate::store::tool_summary(name, input_json);
        Block::ToolCall { id, name: name.to_owned(), input_json: input_json.to_owned(), summary, result: None }
    }

    /// Adds `turn`, keeping its ids (a copy shares its parent's uuids) or giving every line a new one of this file.
    pub(super) fn copy(&mut self, turn: &Turn, keep_ids: bool) -> &mut Book {
        let mut turn = turn.clone();
        if !keep_ids {
            let fresh: Vec<String> = turn.uuids.iter().map(|_| self.uuid()).collect();
            let old = std::mem::replace(&mut turn.uuids, fresh.clone());
            let renamed = |id: &str| old.iter().position(|u| u == id).and_then(|at| fresh.get(at).cloned());
            turn.uuid = renamed(&turn.uuid).unwrap_or_else(|| turn.uuid.clone());
            turn.fork_uuid = turn.fork_uuid.as_deref().and_then(renamed);
        }
        self.at = self.at.max(turn.at_ms.unwrap_or(self.at));
        self.turns.push(turn);
        self
    }

    /// The uuid of the turn last added.
    pub(super) fn last(&self) -> String {
        self.turns.last().map(|t| t.uuid.clone()).unwrap_or_default()
    }

    pub(super) fn len(&self) -> usize {
        self.turns.len()
    }

    pub(super) fn turns(&self) -> Vec<Turn> {
        self.turns.clone()
    }
}

pub(super) fn text(text: &str) -> Block {
    Block::Text { text: text.to_owned() }
}

/// A `∴` summary, or real thinking when `text` is blank.
pub(super) fn thinking(text: &str) -> Block {
    Block::thinking(text)
}

pub(super) fn narration(text: &str) -> Block {
    Block::Narration { text: text.to_owned() }
}

/// `call` with `images` on its result.
pub(super) fn with_images(mut call: Block, images: Vec<ImageAttachment>) -> Block {
    if let Block::ToolCall { result: Some(r), .. } = &mut call {
        r.images = images;
    }
    call
}

/// `call` with the files its command changed on its result.
pub(super) fn with_changes(mut call: Block, changes: FileChanges) -> Block {
    if let Block::ToolCall { result: Some(r), .. } = &mut call {
        r.file_changes = Some(changes);
    }
    call
}

/// A session of plain exchanges: each prompt answered by one text reply.
pub(super) fn chat(ns: u32, exchanges: &[(&str, &str)]) -> Book {
    let mut book = Book::new(ns);
    for (prompt, answer) in exchanges {
        book.user(prompt).reply(vec![text(answer)]);
    }
    book
}

/// A reply that thinks, reads a file and answers: every block kind once.
pub(super) fn working(topic: &str) -> Reply {
    Reply::new(vec![
        Beat::thinking(&format!("The user wants {topic}. I should look at the code before I change anything, then explain the plan.")),
        Beat::tool("Read", r#"{"file_path":"/fake/code/src/main.rs"}"#, "fn main() {\n    println!(\"hello\");\n}"),
        Beat::text(&format!(
            "Here is how I would approach {topic}: first add a failing test, then make the smallest change that passes it."
        )),
    ])
}
