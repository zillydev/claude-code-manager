use std::collections::HashMap;
use std::sync::Mutex;

use claude_code_manager_core::session::status::{ExternalState, FileTurn};
use claude_code_manager_core::session::summary::SessionSummary;
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_core::store::{self, ActivitySample, External};

use crate::commands::SessionActivity;

/// App-global cache shared by every window: one discovery + one activity scan,
/// computed once (single-flight) and refreshed by the background poller.
pub struct Shared {
    data: Mutex<SharedData>,
    /// Serializes `discover()` so concurrent cold-cache callers don't duplicate it.
    compute: Mutex<()>,
    /// Discovery's parse cache, so a poll re-parses only the files that changed.
    cache: store::DiscoverCache,
}

#[derive(Default)]
struct SharedData {
    sessions: Option<Vec<SessionSummary>>,
    /// Tool call counts from the same discovery as `sessions`, most used first.
    tool_counts: Vec<store::ToolCount>,
    /// The poller's rows as scanned and stamped, before verdicts.
    activity: Vec<SessionActivity>,
    /// `activity` with verdicts, plus every other non-idle session; what windows see.
    derived: Vec<SessionActivity>,
    file_sig: u64,
    /// Per-session last-viewed times (epoch s), merged from every window's
    /// localStorage. Feeds the published status file's unread/idle split.
    last_viewed: std::collections::BTreeMap<String, i64>,
    /// When each session an outside process holds went idle, kept from tick to tick: the wait is
    /// dated by the tick that first saw it, where a fresh date each tick would never read as seen.
    parked_since: HashMap<String, i64>,
}

pub struct PollOutcome {
    pub activity: Vec<SessionActivity>,
    pub sessions_changed: bool,
}

impl Shared {
    pub fn new(cache: store::DiscoverCache) -> Self {
        Shared { data: Mutex::new(SharedData::default()), compute: Mutex::new(()), cache }
    }

    /// Cached sessions; computes once under `compute` on a cold cache.
    pub fn sessions(&self, roots: &Roots) -> Result<Vec<SessionSummary>, String> {
        let cached = self.data.lock().unwrap().sessions.clone();
        if let Some(s) = cached {
            return Ok(s);
        }
        let _c = self.compute.lock().unwrap();
        let filled = self.data.lock().unwrap().sessions.clone();
        if let Some(s) = filled {
            return Ok(s); // another caller filled it while we waited
        }
        self.discover_into(roots)
    }

    /// Every tool called in the discovered sessions; discovers first on a cold cache.
    pub fn tool_counts(&self, roots: &Roots) -> Result<Vec<store::ToolCount>, String> {
        self.sessions(roots)?;
        Ok(self.data.lock().unwrap().tool_counts.clone())
    }

    /// Force a re-discover (manual refresh), bypassing the cache.
    pub fn refresh_sessions(&self, roots: &Roots) -> Result<Vec<SessionSummary>, String> {
        let _c = self.compute.lock().unwrap();
        self.discover_into(roots)
    }

    pub fn activity(&self) -> Vec<SessionActivity> {
        self.data.lock().unwrap().derived.clone()
    }

    /// Store the poller's rows once stamped with what only it knows (the terminal pool),
    /// so a `rederive` between ticks never sees them half-built.
    pub fn set_activity(&self, activity: Vec<SessionActivity>) {
        self.data.lock().unwrap().activity = activity;
    }

    /// Merge a window's map, keeping the per-session maximum — windows report
    /// independently and none is authoritative, so "most recently seen" wins.
    pub fn merge_last_viewed(&self, incoming: std::collections::BTreeMap<String, i64>) {
        let mut d = self.data.lock().unwrap();
        for (id, at) in incoming {
            let slot = d.last_viewed.entry(id).or_insert(at);
            if at > *slot {
                *slot = at;
            }
        }
    }

    pub fn last_viewed(&self) -> std::collections::BTreeMap<String, i64> {
        self.data.lock().unwrap().last_viewed.clone()
    }

    /// Every row's verdict at `now` (see `activity::derive`), cached for `session_activity`.
    pub fn derive(&self, sessions: &[SessionSummary], now: i64) -> Vec<SessionActivity> {
        let (base, viewed) = {
            let d = self.data.lock().unwrap();
            (d.activity.clone(), d.last_viewed.clone())
        };
        let rows = crate::activity::derive(&base, sessions, &viewed, now);
        self.data.lock().unwrap().derived = rows.clone();
        rows
    }

    /// `derive` from the cached discovery only: `None` before the first one, which a command
    /// on the main thread must not run.
    pub fn rederive(&self, now: i64) -> Option<Vec<SessionActivity>> {
        let sessions = self.data.lock().unwrap().sessions.clone()?;
        Some(self.derive(&sessions, now))
    }

    /// One poller tick at `now`: scan activity (always) and re-discover iff the dir signature changed.
    /// The rows are stored by `set_activity` once the poller has stamped them.
    pub fn poll(&self, roots: &Roots, now: i64) -> PollOutcome {
        let samples = store::scan_activity(roots, 60);
        let activity = rows_of(&samples, &mut self.data.lock().unwrap().parked_since, now);

        let sig = store::dir_signature(roots);
        let changed = self.data.lock().unwrap().file_sig != sig;
        let sessions_changed = if changed {
            let _c = self.compute.lock().unwrap();
            let _ = self.discover_into(roots);
            true
        } else {
            false
        };
        PollOutcome { activity, sessions_changed }
    }

    /// Discover + record signature + store. Caller must hold `compute`.
    fn discover_into(&self, roots: &Roots) -> Result<Vec<SessionSummary>, String> {
        self.discover_into_with(roots, store::discover)
    }

    /// The signature is taken before discovery walks the dirs, so a file written while it runs leaves the two
    /// different and the next poll discovers again, instead of matching a listing that never saw the file.
    fn discover_into_with<E: ToString>(
        &self,
        roots: &Roots,
        discover: impl FnOnce(&Roots, &store::DiscoverCache) -> Result<store::Discovery, E>,
    ) -> Result<Vec<SessionSummary>, String> {
        let sig = store::dir_signature(roots);
        let disc = discover(roots, &self.cache).map_err(|e| e.to_string())?;
        let mut d = self.data.lock().unwrap();
        d.sessions = Some(disc.sessions.clone());
        d.tool_counts = disc.tool_counts;
        d.file_sig = sig;
        Ok(disc.sessions)
    }
}

/// The scan's samples as rows. A session an outside process holds idle keeps the time it was first
/// seen that way, in `parked_since`, for as long as it stays so.
fn rows_of(samples: &[ActivitySample], parked_since: &mut HashMap<String, i64>, now: i64) -> Vec<SessionActivity> {
    let mut still_parked: HashMap<String, i64> = HashMap::new();
    let rows = samples
        .iter()
        .map(|s| {
            let id = s.id.to_string();
            let at = s.last_event_at.map(|t| {
                t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
            });
            let mut row = SessionActivity::from_file(id.clone(), FileTurn::from_last(at, s.awaiting_input));
            row.state.external = s.external.map(|external| match external {
                External::Running => ExternalState::Running,
                External::Free => ExternalState::Free,
                External::Parked => {
                    let since = parked_since.get(&id).copied().unwrap_or(now);
                    still_parked.insert(id, since);
                    ExternalState::IdleParked { since }
                }
            });
            row
        })
        .collect();
    *parked_since = still_parked;
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::time::{Duration, UNIX_EPOCH};

    fn sample(id: u128, at: Option<u64>, external: Option<External>) -> ActivitySample {
        ActivitySample {
            id: uuid::Uuid::from_u128(id),
            last_event_at: at.map(|t| UNIX_EPOCH + Duration::from_secs(t)),
            awaiting_input: false,
            external,
        }
    }

    #[test]
    fn an_outside_wait_is_dated_by_the_tick_that_first_saw_it() {
        let mut parked = HashMap::new();
        let since = |rows: &[SessionActivity]| match rows[0].state.external {
            Some(ExternalState::IdleParked { since }) => Some(since),
            _ => None,
        };
        let parked_now = [sample(1, Some(900), Some(External::Parked))];
        assert_eq!(since(&rows_of(&parked_now, &mut parked, 1000)), Some(1000));
        assert_eq!(since(&rows_of(&parked_now, &mut parked, 1003)), Some(1000), "the same wait, three seconds on");
        // It went back to work, then idle again: a new wait.
        let working = rows_of(&[sample(1, Some(900), Some(External::Running))], &mut parked, 1006);
        assert_eq!(working[0].state.external, Some(ExternalState::Running));
        assert!(parked.is_empty());
        assert_eq!(since(&rows_of(&parked_now, &mut parked, 1009)), Some(1009));
        // A session the scan no longer reports is no longer waiting.
        rows_of(&[], &mut parked, 1012);
        assert!(parked.is_empty());
    }

    #[test]
    fn a_sample_becomes_a_row_with_its_file_turn_and_outside_state() {
        let mut parked = HashMap::new();
        let rows = rows_of(
            &[sample(1, Some(900), None), sample(2, None, Some(External::Free)), sample(3, None, Some(External::Running))],
            &mut parked,
            1000,
        );
        assert_eq!(rows[0].state.file, FileTurn::Claude { at: 900 });
        assert_eq!((rows[0].last_event_at, rows[0].state.external), (900, None), "Claude Code's files can't say");
        assert_eq!((rows[1].state.file, rows[1].state.external), (FileTurn::Empty, Some(ExternalState::Free)));
        assert_eq!(rows[2].state.external, Some(ExternalState::Running));
    }

    #[test]
    fn tool_counts_come_from_discovery_on_a_cold_cache() {
        let root = std::env::temp_dir().join(format!("cm-shared-tools-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(
            proj.join("00000000-0000-0000-0000-00000000bb01.jsonl"),
            concat!(
                r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000001b1","timestamp":"2026-09-10T05:00:00Z","message":{"role":"user","content":"go"}}"#, "\n",
                r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000002b1","parentUuid":"00000000-0000-0000-0000-0000000001b1","timestamp":"2026-09-10T05:00:01Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t","name":"Grep","input":{}}]}}"#, "\n",
            ),
        )
        .unwrap();
        let counts = Shared::new(store::DiscoverCache::in_memory()).tool_counts(&Roots { claude: Some(root.clone()), ..Roots::default() }).unwrap();
        assert_eq!(counts, vec![store::ToolCount { name: "Grep".into(), count: 1 }]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_session_written_while_discovery_runs_is_listed_by_the_next_poll() {
        let root = std::env::temp_dir().join(format!("cm-shared-race-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        std::fs::create_dir_all(&proj).unwrap();
        let write = |n: u8| {
            let id = format!("00000000-0000-0000-0000-0000000000{n:02x}");
            let line = format!(
                r#"{{"type":"user","uuid":"00000000-0000-0000-0000-0000000001{n:02x}","timestamp":"2026-09-10T05:00:00Z","message":{{"role":"user","content":"go"}}}}"#
            );
            std::fs::write(proj.join(format!("{id}.jsonl")), line + "\n").unwrap();
            id
        };
        let first = write(1);
        let roots = Roots { claude: Some(root.clone()), ..Roots::default() };
        let shared = Shared::new(store::DiscoverCache::in_memory());
        let mut second = String::new();
        let listed = shared
            .discover_into_with(&roots, |roots, cache| {
                let disc = store::discover(roots, cache);
                second = write(2);
                disc
            })
            .unwrap();
        assert_eq!(listed.iter().map(|s| s.id.to_string()).collect::<Vec<_>>(), vec![first.clone()]);
        assert!(shared.poll(&roots, 0).sessions_changed, "the write landed after the walk");
        let mut ids: Vec<String> = shared.sessions(&roots).unwrap().iter().map(|s| s.id.to_string()).collect();
        ids.sort();
        assert_eq!(ids, vec![first, second]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn last_viewed_merges_by_maximum() {
        let s = Shared::new(store::DiscoverCache::in_memory());
        s.merge_last_viewed(BTreeMap::from([("a".into(), 100), ("b".into(), 50)]));
        // A second window reports an older view for `a` and a newer one for `b`:
        // neither window is authoritative, so the newest wins per session.
        s.merge_last_viewed(BTreeMap::from([("a".into(), 90), ("b".into(), 70)]));
        let got = s.last_viewed();
        assert_eq!(got["a"], 100);
        assert_eq!(got["b"], 70);
    }
}
