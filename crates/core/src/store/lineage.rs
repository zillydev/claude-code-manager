//! Infer copy/fork lineage between sessions in the same project directory from
//! shared message uuids. When Claude Code forks/resumes/background-copies a
//! session it reuses the SAME message uuids for the copied portion, so a large
//! uuid overlap is the reliable lineage signal — Claude Code does not always
//! write an explicit `forkedFrom`. A fork whose `derived-from` line names its
//! parent shares its uuids the same way, which is how its branch point is found.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::HashMap;

use uuid::Uuid;

/// Per-session inputs for lineage detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionUuids {
    /// The session id (the `.jsonl` file stem).
    pub id: Uuid,
    /// The session's first message uuid in file order (its tree root). For a
    /// copy this is the fork point; for an origin it's its own earliest message.
    pub head: Option<Uuid>,
    /// All message uuids in the session as `Uuid::as_u128`, sorted and deduplicated: integer order is the uuids'
    /// byte order, and unoptimised builds compare integers far faster than byte arrays.
    pub uuids: Box<[u128]>,
    /// Whether the session already has an explicit `forked_from` (skip — the
    /// explicit fork link already covers it).
    pub forked: bool,
    /// What the session's `derived-from` line says, when it has one.
    pub derived: Option<DerivedFork>,
}

impl SessionUuids {
    pub fn new(id: Uuid, head: Option<Uuid>, uuids: impl IntoIterator<Item = Uuid>, forked: bool) -> SessionUuids {
        let mut all: Vec<u128> = uuids.into_iter().map(|u| u.as_u128()).collect();
        all.sort_unstable();
        all.dedup();
        SessionUuids { id, head, uuids: all.into_boxed_slice(), forked, derived: None }
    }

    fn has(&self, u: Uuid) -> bool {
        self.uuids.binary_search(&u.as_u128()).is_ok()
    }
}

/// A fork whose `derived-from` line names its parent. It keeps the parent's uuids for every message it copied and
/// marks nowhere where the copy ends, so only the parent's uuids tell where it branched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedFork {
    /// The line's last source: the session this one was forked from.
    pub parent: Uuid,
    /// Its user and assistant lines, in file order: the copied ones, then its own. Each is drawn in some turn, so the
    /// fork point is always one a transcript can mark, as with a stamped fork.
    pub messages: Box<[Uuid]>,
    /// `(i, label)`: what to call the fork if it branched after `messages[i]` or a later one, up to the next entry.
    pub labels: Box<[(u32, Option<String>)]>,
}

impl DerivedFork {
    /// The last message `parent` has before the first it lacks, and the fork's label there; `None` when the fork's
    /// first message is not the parent's.
    pub fn branch(&self, parent: &SessionUuids) -> Option<(Uuid, Option<&str>)> {
        let own = self.messages.iter().position(|m| !parent.has(*m)).unwrap_or(self.messages.len());
        let at = own.checked_sub(1)?;
        let run = self.labels.partition_point(|(from, _)| *from as usize <= at).checked_sub(1);
        Some((self.messages[at], run.and_then(|r| self.labels[r].1.as_deref())))
    }
}

/// How many values two sorted, deduplicated slices share.
fn shared_count(a: &[u128], b: &[u128]) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            Ordering::Less => i += 1,
            Ordering::Greater => j += 1,
            Ordering::Equal => {
                n += 1;
                i += 1;
                j += 1;
            }
        }
    }
    n
}

/// For each non-explicitly-forked session `S`, find its copy-ancestor: another
/// session `A` that CONTAINS `S.head` as a non-root message (`A.head != S.head`),
/// which means `A` had that message before `S` was copied from it. Among
/// candidates, pick the largest uuid overlap (tie: larger uuid set, then smaller
/// id). Returns `descendant id -> (ancestor id, overlap count)`.
///
/// The `A.head != S.head` guard is what makes direction unambiguous and
/// cycle-free: if two sessions merely share the same starting message (siblings
/// or exact dupes) neither is treated as the other's ancestor.
pub fn copy_lineage<S: Borrow<SessionUuids>>(sessions: &[S]) -> HashMap<Uuid, (Uuid, usize)> {
    let sessions: Vec<&SessionUuids> = sessions.iter().map(Borrow::borrow).collect();
    // Only sessions holding some session's head can be an ancestor: one merge of each session's uuids against the
    // sorted heads finds them all, where comparing every pair is quadratic in a directory of hundreds.
    let mut heads: Vec<u128> = sessions.iter().filter(|s| !s.forked).filter_map(|s| s.head).map(|u| u.as_u128()).collect();
    heads.sort_unstable();
    heads.dedup();
    let mut holders: Vec<Vec<usize>> = vec![Vec::new(); heads.len()];
    for (i, a) in sessions.iter().enumerate() {
        let (mut x, mut k) = (0, 0);
        while x < a.uuids.len() && k < heads.len() {
            match a.uuids[x].cmp(&heads[k]) {
                Ordering::Less => x += 1,
                Ordering::Greater => k += 1,
                Ordering::Equal => {
                    holders[k].push(i);
                    x += 1;
                    k += 1;
                }
            }
        }
    }

    let mut out = HashMap::new();
    for s in &sessions {
        if s.forked {
            continue;
        }
        let Some(head) = s.head else { continue };
        let Ok(k) = heads.binary_search(&head.as_u128()) else { continue };
        // best = (overlap, ancestor_uuid_len, ancestor_id)
        let mut best: Option<(usize, usize, Uuid)> = None;
        for a in holders[k].iter().map(|&i| sessions[i]) {
            if a.id == s.id || a.head == Some(head) {
                continue; // shared start => not an ancestor
            }
            let overlap = shared_count(&s.uuids, &a.uuids);
            let better = match best {
                None => true,
                Some((bo, bl, bid)) => {
                    (overlap, a.uuids.len()) > (bo, bl) || ((overlap, a.uuids.len()) == (bo, bl) && a.id < bid)
                }
            };
            if better {
                best = Some((overlap, a.uuids.len(), a.id));
            }
        }
        if let Some((overlap, _, ancestor_id)) = best {
            out.insert(s.id, (ancestor_id, overlap));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }
    fn su(id: u128, head: u128, items: &[u128], forked: bool) -> SessionUuids {
        SessionUuids::new(u(id), Some(u(head)), items.iter().map(|n| u(*n)), forked)
    }

    #[test]
    fn descendant_links_to_ancestor_containing_its_head() {
        // A = origin: head A1, also contains the shared message S.
        // B = copy:   head S (the fork point), plus its own new message B2.
        let a = su(0xA, 1, &[1, 5], false);
        let b = su(0xB, 5, &[5, 2], false);
        let links = copy_lineage(&[a, b]);
        assert_eq!(links.get(&u(0xB)), Some(&(u(0xA), 1)));
        assert_eq!(links.get(&u(0xA)), None);
    }

    #[test]
    fn no_overlap_no_link() {
        let a = su(0xA, 1, &[1, 2], false);
        let b = su(0xB, 3, &[3, 4], false);
        let links = copy_lineage(&[a, b]);
        assert!(links.is_empty());
    }

    #[test]
    fn explicit_fork_is_skipped() {
        // B would otherwise link to A, but it already has an explicit forked_from.
        let a = su(0xA, 1, &[1, 5], false);
        let b = su(0xB, 5, &[5, 2], true);
        let links = copy_lineage(&[a, b]);
        assert_eq!(links.get(&u(0xB)), None);
    }

    #[test]
    fn shared_start_is_not_a_link() {
        // Two siblings share the same head (5) and overlap, but neither contains
        // the other's head as a non-root, so neither is the other's ancestor.
        let a = su(0xA, 5, &[5, 1], false);
        let b = su(0xB, 5, &[5, 2], false);
        let links = copy_lineage(&[a, b]);
        assert!(links.is_empty());
    }

    #[test]
    fn descendant_larger_than_ancestor_still_links() {
        // Ancestor A is small (head A1 + shared S). Descendant B copied S then grew
        // bigger. Direction must come from head-containment, not size.
        let a = su(0xA, 1, &[1, 5], false);
        let b =
            su(0xB, 5, &[5, 2, 3, 4], false);
        let links = copy_lineage(&[a, b]);
        assert_eq!(links.get(&u(0xB)), Some(&(u(0xA), 1)));
        assert_eq!(links.get(&u(0xA)), None);
    }

    #[test]
    fn a_derived_fork_branches_at_the_last_message_its_parent_has() {
        let parent = su(0xA, 1, &[1, 2, 3, 4], false);
        let labels = [(0, None), (1, Some("first own".into())), (3, Some("later".into()))];
        let fork = |messages: &[u128]| DerivedFork { parent: u(0xA), messages: messages.iter().map(|n| u(*n)).collect(), labels: labels.clone().into() };
        assert_eq!(fork(&[1, 2, 5, 6, 7]).branch(&parent), Some((u(2), Some("first own"))));
        assert_eq!(fork(&[1, 2, 3, 4, 5]).branch(&parent), Some((u(4), Some("later"))));
        assert_eq!(fork(&[1, 2, 3, 4]).branch(&parent), Some((u(4), Some("later"))), "a fork with nothing of its own yet");
        assert_eq!(fork(&[1, 5]).branch(&parent), Some((u(1), None)));
        assert_eq!(fork(&[9, 1, 2]).branch(&parent), None, "a fork whose first message its parent never had");
        assert_eq!(fork(&[]).branch(&parent), None);
    }

    /// The pairwise definition `copy_lineage` must agree with: every candidate ancestor is checked directly.
    fn oracle(sessions: &[SessionUuids]) -> HashMap<Uuid, (Uuid, usize)> {
        let set = |s: &SessionUuids| s.uuids.iter().copied().collect::<std::collections::HashSet<u128>>();
        let mut out = HashMap::new();
        for s in sessions.iter().filter(|s| !s.forked) {
            let Some(head) = s.head else { continue };
            let mut best: Option<(usize, usize, Uuid)> = None;
            for a in sessions {
                if a.id == s.id || a.head == Some(head) || !set(a).contains(&head.as_u128()) {
                    continue;
                }
                let overlap = set(s).intersection(&set(a)).count();
                let key = (overlap, a.uuids.len(), std::cmp::Reverse(a.id));
                if best.is_none_or(|(bo, bl, bid)| key > (bo, bl, std::cmp::Reverse(bid))) {
                    best = Some((overlap, a.uuids.len(), a.id));
                }
            }
            if let Some((overlap, _, id)) = best {
                out.insert(s.id, (id, overlap));
            }
        }
        out
    }

    proptest::proptest! {
        /// Small universes so heads collide, sessions share uuids, and overlaps and sizes tie.
        #[test]
        fn the_head_index_agrees_with_the_pairwise_definition(
            raw in proptest::collection::vec(
                (proptest::option::of(0u128..8), proptest::collection::vec(0u128..12, 0..8), proptest::bool::weighted(0.2)),
                0..9,
            ),
        ) {
            let sessions: Vec<SessionUuids> = raw
                .into_iter()
                .enumerate()
                .map(|(i, (head, rest, forked))| {
                    let all = head.into_iter().chain(rest).map(u);
                    SessionUuids::new(u(1000 + i as u128), head.map(u), all, forked)
                })
                .collect();
            proptest::prop_assert_eq!(copy_lineage(&sessions), oracle(&sessions));
        }
    }
}
