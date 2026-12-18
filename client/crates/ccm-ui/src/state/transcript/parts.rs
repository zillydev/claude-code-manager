//! What a turn's row draws that takes work to read from its turn: each tool call's card (its input parsed, its diff
//! found, its result read) and the images it carries. Kept per turn by its content revision, so a fold, a mode switch,
//! a scroll that remounts a row or a delta elsewhere never reads a turn again; when the session's names change, only
//! a card that read a name now reading differently is read again.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{Block, PeerKind, Turn, TurnKind};

use super::images::Images;
use crate::transcript::cards::{Card, Names, card};
use crate::transcript::shots::{Named, named};

/// A card shared between the cache and the rows: equal and hashed by identity, since the cache hands out the same
/// one until its turn changes (and the row's revision says so anyway).
#[derive(Clone, Debug)]
pub struct CardRef(pub Arc<Card>);

impl PartialEq for CardRef {
    fn eq(&self, other: &CardRef) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CardRef {}

impl Hash for CardRef {
    fn hash<H: Hasher>(&self, h: &mut H) {
        Arc::as_ptr(&self.0).hash(h);
    }
}

impl std::ops::Deref for CardRef {
    type Target = Card;
    fn deref(&self) -> &Card {
        &self.0
    }
}

/// One turn's parts: its calls' cards by block, and its images (the prompt's under `None`, a result's under its block)
/// by the image store's id.
#[derive(Clone, Debug, Default)]
pub struct TurnParts {
    rev: u64,
    names: u64,
    pub cards: Vec<(usize, CardRef)>,
    pub images: Vec<(Option<usize>, u64)>,
    /// A subagent's message's sender, named by what its Agent call was for.
    pub sender: Option<String>,
    /// The image files each of a reply's text blocks names.
    pub named: Vec<(usize, Named)>,
}

#[derive(Default)]
pub struct Parts {
    names: Names,
    names_rev: u64,
    turns: HashMap<usize, TurnParts>,
}

impl Parts {
    /// The session's names again from all its turns; the cards that read them are read again only when they changed.
    pub fn renamed(&mut self, turns: &[Turn]) {
        let names = Names::of(turns);
        if names != self.names {
            self.names = names;
            self.names_rev += 1;
        }
    }

    /// Turn `at`'s parts at content revision `rev`, read now unless they already were.
    pub fn refresh(&mut self, at: usize, rev: u64, turn: &Turn, images: &mut Images) {
        let names_rev = self.names_rev;
        if let Some(parts) = self.turns.get_mut(&at).filter(|p| p.rev == rev) {
            if parts.names != names_rev {
                parts.sender = sender(turn, &self.names);
                for (b, c) in &mut parts.cards {
                    if !self.names.still(&c.names)
                        && let Some(fresh) = blocks(turn).get(*b).and_then(|block| card_of(block, &self.names))
                    {
                        *c = fresh;
                    }
                }
                parts.names = names_rev;
            }
            return;
        }
        let parts = read(turn, &self.names, images);
        self.turns.insert(at, TurnParts { rev, names: names_rev, ..parts });
    }

    /// The session's names for background tasks and created tasks, which some cards read.
    pub fn names(&self) -> &Names {
        &self.names
    }

    /// Bumps whenever the session's names change, which some cards read.
    pub fn names_rev(&self) -> u64 {
        self.names_rev
    }

    pub fn get(&self, at: usize) -> Option<&TurnParts> {
        self.turns.get(&at)
    }

    /// Turns past `len` are gone (a delta cut the file).
    pub fn truncate(&mut self, len: usize) {
        self.turns.retain(|at, _| *at < len);
    }
}

fn read(turn: &Turn, names: &Names, images: &mut Images) -> TurnParts {
    let mut parts = TurnParts { sender: sender(turn, names), ..TurnParts::default() };
    let mut add = |block: Option<usize>, list: &[ImageAttachment], parts: &mut TurnParts| {
        parts.images.extend(list.iter().map(|a| (block, images.request(a))));
    };
    if let TurnKind::User { images: list, .. } = &turn.kind {
        add(None, list, &mut parts);
    }
    for (b, block) in blocks(turn).iter().enumerate() {
        if let Block::Text { text } = block {
            parts.named.extend(Some(named(text)).filter(|n| !n.is_empty()).map(|n| (b, n)));
        }
        let Some(c) = card_of(block, names) else { continue };
        parts.cards.push((b, c));
        if let Block::ToolCall { result: Some(r), .. } = block {
            add(Some(b), &r.images, &mut parts);
        }
    }
    parts
}

/// A subagent is known by its Agent call's description, as SendMessage's chip names it.
fn sender(turn: &Turn, names: &Names) -> Option<String> {
    let TurnKind::PeerMessage { kind: PeerKind::Subagent, from, .. } = &turn.kind else { return None };
    names.background.get(from).cloned()
}

fn blocks(turn: &Turn) -> &[Block] {
    match &turn.kind {
        TurnKind::Assistant { blocks, .. } => blocks,
        _ => &[],
    }
}

/// The card for `block` when it is a tool call.
fn card_of(block: &Block, names: &Names) -> Option<CardRef> {
    let Block::ToolCall { name, input_json, summary, result, context_tokens, .. } = block else { return None };
    Some(CardRef(Arc::new(card(name, input_json, summary, result.as_ref(), *context_tokens, names))))
}

impl TurnParts {
    pub fn card(&self, block: usize) -> Option<&CardRef> {
        self.cards.iter().find(|(b, _)| *b == block).map(|(_, c)| c)
    }
}
