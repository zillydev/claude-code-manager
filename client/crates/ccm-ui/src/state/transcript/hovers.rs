//! Whether each prompt's, reply's and slash command's row is hovered, as a live opacity its head's actions draw at:
//! the row's hover handler sets it without running the view (the scroll path moves rows under a still pointer), and an
//! element at no opacity takes no press, so the actions never act while hidden.

use std::collections::HashMap;

use ccm_domain::backend::transcript::{Turn, TurnKind};
use rune::Live;

use super::rows::{Row, RowKind};
use crate::tokens::opacity;

#[derive(Default)]
pub struct Hovers {
    by_row: HashMap<String, Live<f32>>,
}

impl Hovers {
    /// A handle for every row with actions, kept across rebuilds so a built row's binding stays the live one.
    pub fn refresh(&mut self, rows: &[Row], turns: &[Turn]) {
        let acts = |r: &&Row| matches!(r.kind, RowKind::Turn(_)) && turns.get(r.turn).is_some_and(|t| acts(&t.kind));
        let keep: HashMap<String, Live<f32>> = rows
            .iter()
            .filter(acts)
            .map(|r| (r.key.clone(), self.by_row.remove(&r.key).unwrap_or_else(|| Live::new(opacity::HIDDEN))))
            .collect();
        self.by_row = keep;
    }

    /// Row `key`'s hover opacity, when it has actions.
    pub fn get(&self, key: &str) -> Option<&Live<f32>> {
        self.by_row.get(key)
    }
}

/// Whether a turn of `kind` has a head's actions: a prompt, a reply or a slash command.
pub fn acts(kind: &TurnKind) -> bool {
    matches!(kind, TurnKind::User { .. } | TurnKind::Assistant { .. } | TurnKind::Command { .. })
}
