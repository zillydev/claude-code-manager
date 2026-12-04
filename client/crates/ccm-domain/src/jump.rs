//! Where a jump target (a message uuid from global find, a mark or a link) sits against what the transcript draws.
//! Decided from the turns, never from what is laid out: an unbuilt row and a message the render lacks look alike there.

use crate::backend::transcript::Turn;
use crate::rows::covers;

/// Where a jump to a message lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Located {
    /// A drawn turn covers it: the turn's position among the drawn ones.
    Drawn(usize),
    /// Only a turn the appearance mode drops covers it.
    ModeHidden,
    /// No turn of this render covers it: it is on a branch the session rewound away from.
    OffPath,
}

/// Locates `uuid` among `all` (every turn of the render) and `drawn` (the indexes into `all` the mode keeps, ascending,
/// as `appearance::Mode::kept` gives them).
pub fn locate(uuid: &str, all: &[Turn], drawn: &[usize]) -> Located {
    if let Some(at) = drawn.iter().position(|&i| all.get(i).is_some_and(|t| covers(t, uuid))) {
        return Located::Drawn(at);
    }
    if all.iter().any(|t| covers(t, uuid)) { Located::ModeHidden } else { Located::OffPath }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::appearance::by_id;
    use crate::appearance::testkit::{assistant, call, text, turn, user};
    use crate::backend::transcript::TurnKind;

    fn turns() -> Vec<Turn> {
        vec![
            user("u1", "hi"),
            assistant(&["a1", "a1b"], vec![call("Bash", Some("ok"))]),
            turn(&["s1"], TurnKind::System { text: "s".into() }),
            assistant(&["a2"], vec![text("done")]),
        ]
    }

    #[test]
    fn a_target_is_drawn_hidden_by_the_mode_or_off_the_path() {
        let all = turns();
        let conversation = by_id("conversation").kept(&all);
        assert_eq!(conversation, [0, 3]);
        assert_eq!(locate("a2", &all, &conversation), Located::Drawn(1), "its place among the drawn turns");
        assert_eq!(locate("a1b", &all, &conversation), Located::ModeHidden, "a line the dropped reply covers");
        assert_eq!(locate("s1", &all, &conversation), Located::ModeHidden);
        assert_eq!(locate("gone", &all, &conversation), Located::OffPath);
        let everything: Vec<usize> = (0..all.len()).collect();
        assert_eq!(locate("a1b", &all, &everything), Located::Drawn(1));
        assert_eq!(locate("", &all, &everything), Located::OffPath, "no turn answers to the empty uuid");
    }

    proptest! {
        #[test]
        fn drawn_means_a_kept_turn_covers_it(keep in prop::collection::vec(any::<bool>(), 4), pick in 0usize..6) {
            let all = turns();
            let drawn: Vec<usize> = (0..all.len()).filter(|&i| keep[i]).collect();
            let uuid = ["u1", "a1", "a1b", "s1", "a2", "nope"][pick];
            let owner = all.iter().position(|t| covers(t, uuid));
            let expected = match owner {
                Some(i) => drawn.iter().position(|&d| d == i).map_or(Located::ModeHidden, Located::Drawn),
                None => Located::OffPath,
            };
            prop_assert_eq!(locate(uuid, &all, &drawn), expected);
        }
    }
}
