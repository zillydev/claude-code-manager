use std::collections::{BTreeMap, BTreeSet};

use super::{Entry, Histories, Journal, Millis, Record, Recovered};
use crate::{OrchConfig, lock};

impl Journal {
    pub(crate) fn startup(
        &self,
        cfg: &OrchConfig,
        now: Millis,
        backfill: impl FnOnce(BTreeMap<&str, &str>) -> std::io::Result<()>,
    ) -> Vec<Recovered> {
        if let Err(err) = ccm_core::persist::private_dir(&self.dir) {
            eprintln!("ccm-orch: closing {}: {err}", self.dir.display());
        }
        let mut plan = Retention {
            cutoff: now.saturating_sub(cfg.timers.journal_ttl_ms),
            ..Default::default()
        };
        let mut histories = self.scan(Some(&mut plan));
        let parents = histories.spawn_parents();
        if !parents.is_empty()
            && let Err(err) = backfill(parents)
        {
            eprintln!("ccm-orch: keeping journals until spawn parents can be saved: {err}");
            return histories.resolve();
        }
        // An unreadable journal can hide a parent or alias reference.
        if !plan.incomplete && !plan.expired.is_empty() {
            plan.prune(self, cfg, &mut histories);
        }
        histories.resolve()
    }
}

#[derive(Default)]
pub(super) struct Retention {
    cutoff: Millis,
    pub incomplete: bool,
    expired: BTreeSet<String>,
    keep: Vec<String>,
}

impl Retention {
    pub fn observe(&mut self, id: &str, records: &[Record], complete: bool) {
        // Rekeys refresh retention even though they don't reset the elapsed time displayed by ls.
        let known = records.iter().any(|r| match &r.entry {
            Entry::Spawned { .. }
            | Entry::Forked { .. }
            | Entry::Known { .. }
            | Entry::Refused { .. } => true,
            Entry::Rekeyed { to } => to != id,
            _ => false,
        });
        if complete && known && records.iter().all(|r| r.at_ms < self.cutoff) {
            self.expired.insert(id.to_owned());
        } else {
            self.keep.push(id.to_owned());
        }
    }

    fn prune(mut self, journal: &Journal, cfg: &OrchConfig, histories: &mut Histories) {
        let locks = lock::sessions(cfg);
        self.keep.extend(
            journal
                .read_index()
                .sessions
                .into_iter()
                .map(|live| live.session),
        );
        // A held ID may survive only as a RekeyedFrom entry in a renamed journal.
        for id in self.expired.iter().chain(histories.forwards.keys()) {
            if histories
                .sessions
                .get(id)
                .is_some_and(|s| s.cut_off().is_some())
                || (ccm_domain::SessionId::new(id).is_ok() && locks.holder(id).is_some())
            {
                self.keep.push(id.clone());
            }
        }

        // Retain both sides of each alias, and follow parent links only toward ancestors.
        let mut aliases: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (from, to) in &histories.forwards {
            aliases.entry(to).or_default().push(from);
        }
        let mut retained = BTreeSet::new();
        while let Some(id) = self.keep.pop() {
            if !retained.insert(id.clone()) {
                continue;
            }
            self.expired.remove(&id);
            if let Some(parent) = histories.sessions.get(&id).and_then(|s| s.parent.as_ref()) {
                self.keep.push(parent.clone());
            }
            if let Some(target) = histories.forwards.get(&id) {
                self.keep.push(target.clone());
            }
            if let Some(sources) = aliases.get(id.as_str()) {
                self.keep.extend(sources.iter().map(|s| (*s).to_owned()));
            }
        }

        // Start at real or missing destinations. Cycles and stubs behind a failed unlink stay on disk.
        let mut pending: BTreeSet<&str> = self
            .expired
            .iter()
            .map(String::as_str)
            .chain(aliases.keys().copied())
            .filter(|id| !histories.forwards.contains_key(*id) && !retained.contains(*id))
            .collect();
        while let Some(id) = pending.pop_first() {
            if self.expired.contains(id) {
                let Ok(_held) = locks.acquire(id) else {
                    continue;
                };
                if let Err(err) = std::fs::remove_file(journal.file(id)) {
                    eprintln!("ccm-orch: pruning journal {id}: {err}");
                    continue;
                }
                histories.sessions.remove(id);
            }
            if let Some(sources) = aliases.remove(id) {
                pending.extend(sources);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::Provider;
    use crate::config::Timers;
    use crate::journal::{Index, Live};
    use crate::protocol::State;

    fn known() -> Entry {
        Entry::Known {
            provider: Provider::Claude,
            cwd: "/work".into(),
        }
    }

    fn alias(to: &str) -> Entry {
        Entry::Rekeyed { to: to.into() }
    }

    #[test]
    fn seven_days_is_inclusive_even_for_a_config_without_the_timer() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = OrchConfig::in_dir(dir.path());
        let mut json = serde_json::to_value(cfg.timers).unwrap();
        json.as_object_mut().unwrap().remove("journal_ttl_ms");
        assert_eq!(serde_json::from_value::<Timers>(json).unwrap(), cfg.timers);
        let week = 7 * 86_400_000;
        assert_eq!(cfg.timers.journal_ttl_ms, week);
        std::fs::create_dir(&cfg.state_dir).unwrap();
        let journal = Journal::new(&cfg.state_dir);
        journal.append("first", 0, known()).unwrap();
        journal.rekey("first", "native", 4).unwrap();
        journal.append("older", 3, known()).unwrap();
        journal
            .append("older", 2, Entry::State { state: State::Idle })
            .unwrap();
        journal.append("damaged", 1, known()).unwrap();
        let damaged = journal.file("damaged");
        let mut text = std::fs::read_to_string(&damaged).unwrap();
        text.push('{');
        std::fs::write(damaged, text).unwrap();
        journal.startup(&cfg, week + 4, |_| Ok(()));
        assert!(!journal.file("older").exists());
        assert!(journal.file("native").exists());
        let held = lock::sessions(&cfg).acquire("first").unwrap();
        journal.startup(&cfg, week + 5, |_| Ok(()));
        assert!(journal.file("native").exists());
        drop(held);
        journal.startup(&cfg, week + 5, |_| Ok(()));
        assert!(!journal.file("native").exists());
        assert!(journal.file("damaged").exists());
    }

    #[test]
    fn rekeys_protect_both_directions_through_renames_and_missing_targets() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = OrchConfig::in_dir(dir.path());
        cfg.timers.journal_ttl_ms = 10;
        std::fs::create_dir(&cfg.state_dir).unwrap();
        let j = Journal::new(&cfg.state_dir);
        j.append("first", 1, known()).unwrap();
        j.append("minted", 2, alias("first")).unwrap();
        j.rekey("first", "native", 3).unwrap();
        j.append("recent", 15, alias("minted")).unwrap();
        j.append("lost", 1, alias("gone")).unwrap();
        j.append("fresh", 15, alias("absent")).unwrap();
        j.append("cycle1", 1, alias("cycle2")).unwrap();
        j.append("cycle2", 1, alias("cycle1")).unwrap();
        j.append("old", 1, alias("live")).unwrap();
        j.append("live", 15, known()).unwrap();
        j.append("indexed", 1, known()).unwrap();
        j.write_index(&Index {
            pid: 0,
            sessions: vec![Live {
                session: "indexed".into(),
                provider: Provider::Claude,
                state: State::Idle,
                pgid: None,
            }],
        })
        .unwrap();
        let sessions = j.startup(&cfg, 20, |_| Ok(()));
        let native = sessions.iter().find(|r| r.session == "native").unwrap();
        assert_eq!(native.aliases, ["first", "minted", "recent"]);
        assert!(!j.file("lost").exists());
        for id in [
            "minted", "native", "recent", "fresh", "old", "live", "indexed",
        ] {
            assert!(j.file(id).exists(), "{id}");
        }
        j.startup(&cfg, 26, |_| Ok(()));
        for id in ["minted", "native", "recent", "fresh", "old", "live"] {
            assert!(!j.file(id).exists(), "{id}");
        }
        for id in ["cycle1", "cycle2", "indexed"] {
            assert!(j.file(id).exists(), "{id}");
        }
    }
}
