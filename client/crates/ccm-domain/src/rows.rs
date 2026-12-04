//! A turn's identity on the page: which message uuids address it, and the key its row keeps while deltas replace the
//! turns around it.

use std::collections::HashSet;

use crate::backend::transcript::Turn;

/// Whether a message `uuid` addresses `turn`: its head or any line it covers.
pub fn covers(turn: &Turn, uuid: &str) -> bool {
    !uuid.is_empty() && (turn.uuid == uuid || turn.uuids.iter().any(|u| u == uuid))
}

/// A row's own key: the uuid a queued prompt was sent as (what its live row carried), else its head uuid, else its
/// first line's; `None` for a turn with no line of its own (a system line, a compaction divider).
pub fn row_key(turn: &Turn) -> Option<&str> {
    [turn.sent_as.as_deref(), Some(turn.uuid.as_str()), turn.uuids.first().map(String::as_str)]
        .into_iter()
        .flatten()
        .find(|k| !k.is_empty())
}

/// Unique keys for every turn of a file, in order: a turn with no key takes `#{index}`, and a repeated key gets
/// `#{index}` appended. Indexes count all turns, which neither a mode nor a delta from a later turn moves.
pub fn row_keys(turns: &[Turn]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::with_capacity(turns.len());
    turns
        .iter()
        .enumerate()
        .map(|(i, turn)| {
            let mut key = row_key(turn).map_or_else(|| format!("#{i}"), str::to_owned);
            if seen.contains(&key) {
                key = format!("{key}#{i}");
            }
            seen.insert(key.clone());
            key
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::testkit::{assistant, text, turn, user};
    use crate::backend::transcript::TurnKind;

    #[test]
    fn a_row_is_keyed_by_what_it_was_sent_as_then_its_head() {
        let mut queued = user("file-line", "hi");
        queued.sent_as = Some("prompt-id".into());
        assert_eq!(row_key(&queued), Some("prompt-id"));
        assert_eq!(row_key(&user("u1", "hi")), Some("u1"));
        let mut headless = assistant(&["a1", "a2"], vec![text("ok")]);
        headless.uuid.clear();
        assert_eq!(row_key(&headless), Some("a1"));
        assert_eq!(row_key(&turn(&[], TurnKind::System { text: "s".into() })), None);
    }

    #[test]
    fn keys_are_unique_and_stay_put_when_a_delta_grows_the_last_turn() {
        let system = || turn(&[], TurnKind::System { text: "s".into() });
        let mut turns = vec![user("u1", "a"), system(), user("u1", "dup"), assistant(&["a1"], vec![text("x")])];
        let keys = row_keys(&turns);
        assert_eq!(keys, ["u1", "#1", "u1#2", "a1"]);
        if let TurnKind::Assistant { blocks, .. } = &mut turns[3].kind {
            blocks.push(text("more"));
        }
        turns[3].uuids.push("a1b".into());
        turns.push(system());
        let grown = row_keys(&turns);
        assert_eq!(grown[..4], keys[..], "a grown reply keeps its key");
        assert_eq!(grown[4], "#4");
    }

    #[test]
    fn a_turn_covers_its_head_and_lines_and_never_the_empty_uuid() {
        let reply = assistant(&["a1", "a1b"], vec![text("ok")]);
        assert!(covers(&reply, "a1") && covers(&reply, "a1b") && !covers(&reply, "a2"));
        assert!(!covers(&turn(&[], TurnKind::Interrupted), ""));
    }
}
