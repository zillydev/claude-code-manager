//! Sessions an agent spawned as workers: which session owns each, and the SQL that folds them into their owner.

use std::collections::{BTreeMap, HashSet};

/// The session that spawned a worker, and the one its chain of spawns starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Worker<'a> {
    pub parent: &'a str,
    pub root: &'a str,
}

/// `None` for a session nothing spawned. A cycle is cut at its smallest id, as the app cuts it, so that session is
/// nobody's worker and the others are its own.
pub(crate) fn resolve<'a>(id: &'a str, parents: &'a BTreeMap<String, String>) -> Option<Worker<'a>> {
    let parent_of = |id: &str| parents.get(id).map(String::as_str).filter(|p| *p != id);
    let parent = parent_of(id)?;
    let mut path = vec![id];
    let mut seen = HashSet::from([id]);
    let mut at = parent;
    while seen.insert(at) {
        path.push(at);
        let Some(next) = parent_of(at) else { return Some(Worker { parent, root: at }) };
        at = next;
    }
    let root = path.into_iter().skip_while(|p| *p != at).min()?;
    (root != id).then_some(Worker { parent, root })
}

/// Take the workers out of scope, but for the sessions whose keys `named` lists.
pub(crate) fn skip(named: &str) -> String {
    format!("update x_sessions set in_scope = 0, skipped = 1 where in_scope and spawned_by is not null and session not in ({named});")
}

/// Take the sessions whose keys `excluded` lists from their owner, on whose key every fold joins; the workers they
/// spawned stay with that owner.
pub(crate) fn detach(excluded: &str) -> String {
    format!("update x_sessions set spawn_root_key = null where session in ({excluded});")
}

/// Each worker's counts under the key of the session that owns it, in the shape of `s_children`'s.
pub(crate) const SUMS: &str = "select w.spawn_root_key, 1, c.calls, c.failed, c.in_tok, c.out_tok
                          from x_sessions w join x_worker_totals c on c.session = w.session where w.spawn_root_key is not null and c.error is null";

/// What a session's children add up to, beside its own counts; a session that failed to load has none recorded.
pub(crate) fn rollup() -> String {
    let sums = [("k.workers", "workers"), ("k.calls", "child_calls"), ("k.failed", "child_failed"), ("k.in_tok", "child_in_tok"), ("k.out_tok", "child_out_tok"), ("w.n", "swarms")];
    sums.map(|(sum, name)| format!("iif(s.error is null, coalesce({sum}, 0), null) as {name}, ")).concat()
}

/// The workers of the sessions in scope, as rows of the `children` view.
pub(crate) const CHILDREN: &str = "select w.owner_sid, w.sid, s.provider, w.workspace, w.repos, w.space, w.sid, 'spawned_worker',
                iif(w.spawned_by = w.owner_sid, '', w.spawned_by), '', '', s.title, null,
                (select t.model from s_turns t where t.session = s.key and t.model is not null order by t.n desc limit 1),
                null, c.turns, c.calls, c.failed, c.in_tok, c.out_tok, c.cache_write, c.cache_read, c.duration_ms
         from x_workers w join s_sessions s on s.key = w.worker join x_worker_totals c on c.session = w.worker";

/// `x_worker_totals` takes copied turns off the stored counts, not a sum of a worker's own turns: usage no turn carries is
/// only in the stored ones. `x_worker_failures` holds the calls the `failures` view, narrowed to the scope, does not.
pub(crate) fn views(copies: bool, not_copy: &str) -> String {
    let copied = "from x_copy cp cross join s_turns t on t.session = cp.session and t.n = cp.n where cp.session = s.key";
    let own = |column: &str| if copies { format!("s.{column}") } else { format!("s.{column} - coalesce((select sum(t.{column}) {copied}), 0) as {column}") };
    let turns = if copies { "s.turns" } else { "s.turns - w.copied as turns" };
    let counts = ["calls", "failed", "in_tok", "out_tok", "cache_write", "cache_read"].map(own).join(", ");
    format!(
        "create temp view x_workers as
         select x.session as owner, x.sid as owner_sid, x.workspace, x.repos, x.space, x.label,
                w.session as worker, w.sid, w.spawned_by, w.in_scope
         from x_sessions x cross join x_sessions w on w.spawn_root_key = x.session
         join s_sessions s on s.key = w.session where x.in_scope and s.error is null;

         create temp view x_worker_totals as
         select w.session, s.error, {turns}, {counts},
                (select sum(r.duration_ms) from s_replies r left join x_copy cp on cp.session = r.session and cp.n = r.n
                 where r.session = s.key {not_copy}) as duration_ms
         from x_sessions w join s_sessions s on s.key = w.session where w.spawned_by is not null;

         create temp view x_worker_failures as
         select w.owner_sid as sid, c.ts, w.sid || ' ' || case when t.id = '' then t.n else t.id end || '.' || c.k as at,
                c.tool, c.program, c.signature
         from x_workers w cross join s_calls c on c.session = w.worker
         join s_turns t on t.session = c.session and t.n = c.n
         left join x_copy cp on cp.session = c.session and cp.n = c.n
         where not w.in_scope and c.is_error = 1 and c.rejected = 0 {not_copy};"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn edges(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(c, p)| (c.to_string(), p.to_string())).collect()
    }

    #[test]
    fn a_worker_names_its_parent_and_the_session_its_chain_starts_from() {
        let parents = edges(&[("b", "a"), ("c", "b"), ("d", "d")]);
        assert_eq!(resolve("a", &parents), None);
        assert_eq!(resolve("b", &parents), Some(Worker { parent: "a", root: "a" }));
        assert_eq!(resolve("c", &parents), Some(Worker { parent: "b", root: "a" }));
        assert_eq!(resolve("d", &parents), None, "a session never spawned itself");
    }

    #[test]
    fn a_cycle_belongs_to_its_smallest_id_whichever_branch_leads_into_it() {
        let parents = edges(&[("a", "c"), ("b", "c"), ("c", "b")]);
        assert_eq!(resolve("b", &parents), None);
        assert_eq!(resolve("c", &parents), Some(Worker { parent: "b", root: "b" }));
        assert_eq!(resolve("a", &parents), Some(Worker { parent: "c", root: "b" }));
    }

    proptest! {
        #[test]
        fn every_root_is_a_session_nothing_spawned(links in proptest::collection::vec(0usize..40, 1..40)) {
            let parents: BTreeMap<String, String> = links.iter().enumerate().map(|(c, p)| (c.to_string(), p.to_string())).collect();
            for id in parents.keys() {
                if let Some(w) = resolve(id, &parents) {
                    prop_assert_ne!(w.root, id.as_str());
                    prop_assert_eq!(resolve(w.root, &parents), None);
                }
            }
        }
    }
}
