//! The transcript's live tail: what the shown session's host streams or was sent and the file does not hold yet, as
//! rows after the settled ones (`LiveTurn::view` joins the two, so nothing draws twice). A live prompt is keyed as its
//! settled row will be (`turn:<prompt id>`, Agy's by the file's uuid once named), so it never remounts; a reply that
//! continues the file's last turn draws inside that turn's row; a delta changes only its row's revision, never the
//! settled rows, and the list's version moves only when the tail's keys do.

use ccm_domain::backend::chat::BlockKind;
use ccm_domain::machines::host::{LiveBlock, LiveTurn, ViewItem};

use super::TranscriptView;
use super::rows::{Gap, Row, RowKind};

/// A live row's content.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LiveRow {
    /// Prompts the CLI took together, as the file will write them in one line.
    Prompt { text: String },
    /// A reply's blocks so far.
    Reply { blocks: Vec<LivePiece> },
    /// A local slash command's printed output with no prompt of its own in the tail.
    Output { text: String },
    /// A local slash command and what it printed, as the file's command row draws them (one row, `› /cmd` over `⎿`).
    Command { command: String, output: String },
    /// `⎿ Stopped by you` under a reply a Stop cut, until the file says so.
    Stopped,
}

/// One live block as its row draws it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LivePiece {
    pub kind: BlockKind,
    /// Text, thinking, or a tool call's input JSON so far.
    pub text: String,
    pub tool: Option<String>,
    pub tool_id: Option<String>,
    /// The model writing it, which the reply's head names.
    pub model: Option<String>,
    /// Its `BlockStop` arrived.
    pub done: bool,
}

impl LivePiece {
    fn of(b: &LiveBlock) -> LivePiece {
        let (tool, tool_id, model) = (b.tool_name.clone(), b.tool_id.clone(), b.model.clone());
        LivePiece { kind: b.kind, text: b.text.clone(), tool, tool_id, model, done: b.done }
    }
}

/// Blocks continuing the last settled reply: the row they draw in, what they draw and the revision they draw at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extension {
    pub key: String,
    pub blocks: Vec<LivePiece>,
    pub rev: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Tail {
    rows: Vec<Row>,
    /// Each row's reply message id, which keys a reply before its first block settles.
    messages: Vec<Option<String>>,
    extends: Option<Extension>,
}

/// A row's key and content before revisions: the tail being built.
struct Built {
    key: String,
    message: Option<String>,
    row: LiveRow,
}

impl TranscriptView {
    /// Every row the list draws: the settled ones, then the live tail.
    pub fn count(&self) -> usize {
        self.rows.len() + self.tail.rows.len()
    }

    /// Row `at` of every row the list draws.
    pub fn entry(&self, at: usize) -> Option<&Row> {
        self.rows.get(at).or_else(|| self.tail.rows.get(at.checked_sub(self.rows.len())?))
    }

    pub fn live_rows(&self) -> &[Row] {
        &self.tail.rows
    }

    /// The live blocks drawn inside settled row `key`, if it continues there.
    pub fn extension(&self, key: &str) -> Option<&Extension> {
        self.tail.extends.as_ref().filter(|e| e.key == key)
    }

    /// The tail again from `live` over the transcript's turns, `stopped` when a Stop cut the last turn; true when what
    /// it draws changed.
    pub(in crate::state) fn live(&mut self, live: Option<&LiveTurn>, stopped: bool) -> bool {
        let turns = self.turns();
        let items = live.map(|l| l.view(turns)).unwrap_or_default();
        let last_row = turns.len().checked_sub(1).and_then(|last| self.rows.iter().rfind(|r| r.turn == last && is_turn(r)));
        let mut built = Vec::new();
        let mut extends = None;
        for (at, item) in items.iter().enumerate() {
            match item {
                ViewItem::Turn(_) => {}
                ViewItem::Reply { continues: true, blocks } if last_row.is_some() => {
                    extends = last_row.map(|r| (r.key.clone(), blocks.iter().map(|b| LivePiece::of(b)).collect::<Vec<_>>()));
                }
                ViewItem::Reply { blocks, .. } => {
                    let message = blocks.first().map(|b| b.message_id.clone());
                    let key = match blocks.first().and_then(|b| b.uuid.as_deref()) {
                        Some(uuid) => format!("turn:{uuid}"),
                        None => format!("live:{}", message.as_deref().unwrap_or_default()),
                    };
                    let row = LiveRow::Reply { blocks: blocks.iter().map(|b| LivePiece::of(b)).collect() };
                    built.push(Built { key, message, row });
                }
                ViewItem::Prompt(item) => {
                    let settled = item.prompts.last().and_then(|p| p.settled_as.as_deref());
                    let key = format!("turn:{}", settled.or(item.uuid()).unwrap_or_default());
                    built.push(Built { key, message: None, row: LiveRow::Prompt { text: item.text() } });
                }
                ViewItem::Output(o) => match built.last_mut() {
                    // The command it printed for: the file writes both as one row, under the prompt's key.
                    Some(Built { row: LiveRow::Prompt { text }, .. }) => {
                        let command = std::mem::take(text);
                        if let Some(last) = built.last_mut() {
                            last.row = LiveRow::Command { command, output: o.text.clone() };
                        }
                    }
                    _ => {
                        let key = format!("live:out:{}", o.uuid.clone().unwrap_or_else(|| at.to_string()));
                        built.push(Built { key, message: None, row: LiveRow::Output { text: o.text.clone() } });
                    }
                },
            }
        }
        let replied = built.last().is_some_and(|b| matches!(b.row, LiveRow::Reply { .. })) || extends.is_some();
        if stopped && replied {
            built.push(Built { key: "live:stopped".into(), message: None, row: LiveRow::Stopped });
        }
        let extended = self.extend(extends);
        self.hand_heights(&built);
        let keys_moved = built.len() != self.tail.rows.len() || built.iter().zip(&self.tail.rows).any(|(b, r)| b.key != r.key);
        let mut changed = keys_moved || extended;
        let mut rows = Vec::with_capacity(built.len());
        for b in &built {
            let kind = RowKind::Live(b.row.clone());
            let kept = self.tail.rows.iter().find(|r| r.key == b.key && r.kind == kind).map(|r| r.rev);
            changed |= kept.is_none();
            let rev = kept.unwrap_or_else(|| self.fresh_rev());
            let gap = if b.row == LiveRow::Stopped { Gap::Tucked } else { Gap::Row };
            rows.push(Row { key: b.key.clone(), id: b.key.clone(), turn: usize::MAX, kind, gap, rev, tables: false });
        }
        self.tail.messages = built.into_iter().map(|b| b.message).collect();
        self.tail.rows = rows;
        if keys_moved {
            self.version += 1;
        }
        changed
    }

    /// The blocks continuing the last settled reply; true when they changed.
    fn extend(&mut self, extends: Option<(String, Vec<LivePiece>)>) -> bool {
        let same = match (&self.tail.extends, &extends) {
            (Some(was), Some((key, blocks))) => was.key == *key && was.blocks == *blocks,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.tail.extends = extends.map(|(key, blocks)| Extension { key, blocks, rev: self.fresh_rev() });
        }
        !same
    }

    /// A reply keyed by its message until its first block settled takes its uuid's key, and one the file now holds
    /// leaves for its settled row: either way its measured height goes with it, so the rows below stay put.
    fn hand_heights(&mut self, built: &[Built]) {
        for (row, message) in self.tail.rows.iter().zip(&self.tail.messages) {
            let Some(message) = message else { continue };
            if built.iter().any(|b| b.key == row.key) {
                continue;
            }
            let renamed = built.iter().find(|b| b.message.as_deref() == Some(message.as_str())).map(|b| b.key.clone());
            let settled = || {
                let turns = self.transcript.as_ref().map_or(&[][..], |t| &t.turns);
                let turn = turns.iter().position(|t| t.message_ids.iter().any(|m| m == message))?;
                self.rows.iter().find(|r| r.turn == turn && is_turn(r)).map(|r| r.key.clone())
            };
            if let Some(to) = renamed.or_else(settled) {
                self.heights.hand_over(&row.key, &to);
            }
        }
    }

    fn fresh_rev(&mut self) -> u64 {
        self.next_rev += 1;
        self.next_rev
    }
}

fn is_turn(r: &Row) -> bool {
    matches!(r.kind, RowKind::Turn(_))
}
