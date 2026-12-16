use super::*;
use crate::store::FIND_PAGE;
use ccm_domain::{backend::FindPage, find::query::SearchQuery};
use std::{
    sync::mpsc::{self, SyncSender},
    time::Instant,
};

pub(super) struct Searches {
    timer: SyncSender<Instant>,
    next: u64,
    active: BTreeMap<u64, Search>,
}

struct Search {
    page: FindPage,
    parsed: SearchQuery,
    pending: BTreeMap<MachineId, u64>,
    deadline: Instant,
}

impl Search {
    fn command(&self, request_id: u64, page: u32, offset_ms: i64) -> Command {
        let (after, before) = (clock::remote_secs(offset_ms, self.parsed.after), clock::remote_secs(offset_ms, self.parsed.before));
        Command::FindOnMachine { request_id, page, query: self.page.query.clone(), after, before }
    }

    fn finish(mut self) -> Event {
        if !self.parsed.errors.is_empty() {
            return Event::FindRefused { errors: self.parsed.errors };
        }
        let page = &mut self.page;
        page.hits.sort_by(|a, b| {
            b.at_ms
                .cmp(&a.at_ms)
                .then_with(|| a.machine.cmp(&b.machine))
                .then_with(|| a.session.cmp(&b.session))
                .then_with(|| a.message_uuid.cmp(&b.message_uuid))
        });
        let start = (page.page as usize).saturating_mul(FIND_PAGE);
        page.truncated |= page.hits.len() > start.saturating_add(FIND_PAGE);
        page.hits = std::mem::take(&mut page.hits).into_iter().skip(start).take(FIND_PAGE).collect();
        Event::FindResults(self.page)
    }
}

impl Searches {
    pub fn new(wakers: Arc<Mutex<Vec<Waker>>>) -> Result<Self, String> {
        let (timer, rx) = mpsc::sync_channel::<Instant>(1);
        crate::util::thread("ccm-find-deadline", move || {
            while let Ok(mut at) = rx.recv() {
                loop {
                    match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(next) => at = at.min(next),
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                    }
                }
                let callbacks = lock(&wakers).clone();
                for wake in callbacks {
                    wake();
                }
            }
        })
        .map_err(|e| e.to_string())?;
        Ok(Self { timer, next: 0, active: BTreeMap::new() })
    }

    pub fn start(&mut self, backend: &MultiBackend, query: String, page: u32) {
        self.next += 1;
        let parsed = SearchQuery::parse_with(&query, &*backend.offset);
        let mut search = Search {
            page: FindPage { query, page, ..Default::default() },
            parsed,
            pending: BTreeMap::new(),
            deadline: Instant::now() + Duration::from_secs(10),
        };
        if search.parsed.errors.is_empty() && search.parsed.is_runnable() {
            for daemon in backend.all() {
                let m = daemon.snapshot();
                if let Some(id) = m.id
                    && let Some(generation) = daemon.generation()
                    && search.parsed.machine.as_ref().is_none_or(|label| label.eq_ignore_ascii_case(&m.label))
                {
                    search.pending.insert(id, generation);
                    daemon.send(search.command(self.next, 0, daemon.clock_offset_ms()));
                }
            }
        }
        self.timer.try_send(search.deadline).ok();
        self.active.insert(self.next, search);
    }

    pub fn reply(&mut self, id: &MachineId, daemon: &DaemonBackend, request: u64, result: Result<FindPage, Vec<String>>) {
        let Some(search) = self.active.get_mut(&request) else { return };
        let Some(generation) = search.pending.remove(id) else { return };
        if daemon.generation() != Some(generation) {
            return;
        }
        let offset = daemon.clock_offset_ms();
        match result {
            Ok(page) => {
                search.page.hits.extend(page.hits.into_iter().map(|mut hit| {
                    hit.machine = id.clone();
                    hit.at_ms = hit.at_ms.map(|ms| ms.saturating_sub(offset));
                    hit
                }));
                if page.truncated && page.page < search.page.page {
                    search.pending.insert(id.clone(), generation);
                    daemon.send(search.command(request, page.page + 1, offset));
                } else {
                    search.page.truncated |= page.truncated;
                }
            }
            Err(errors) => search.parsed.errors = errors,
        }
    }

    /// `live` names each machine's current connection generation. A pending local always answers, so only remotes
    /// are cut off at the deadline.
    pub fn finish(&mut self, live: impl Fn(&MachineId) -> Option<u64>, now: Instant, out: &mut Vec<Event>) {
        let mut ready = Vec::new();
        let mut rearm: Option<Instant> = None;
        for (request, search) in &mut self.active {
            search.pending.retain(|id, generation| live(id) == Some(*generation));
            let late = now >= search.deadline;
            if search.pending.is_empty() || late && !search.pending.contains_key(&MachineId::Local) {
                ready.push(*request);
            } else if !late {
                rearm = Some(rearm.map_or(search.deadline, |at| at.min(search.deadline)));
            }
        }
        for request in ready {
            if let Some(search) = self.active.remove(&request) {
                out.push(search.finish());
            }
        }
        if let Some(at) = rearm {
            self.timer.try_send(at).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(query: &str, pending: &[MachineId], deadline: Instant) -> Search {
        Search {
            page: FindPage { query: query.into(), ..Default::default() },
            parsed: SearchQuery::default(),
            pending: pending.iter().map(|id| (id.clone(), 1)).collect(),
            deadline,
        }
    }

    fn finished(out: &[Event]) -> Vec<&str> {
        out.iter()
            .map(|e| match e {
                Event::FindResults(page) => page.query.as_str(),
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_later_search_never_waits_behind_an_earlier_stalled_one() {
        let (timer, armed) = mpsc::sync_channel(1);
        let mut searches = Searches { timer, next: 0, active: BTreeMap::new() };
        let now = Instant::now();
        let remote = MachineId::Remote("r".into());
        let (past, soon, later) = (now - Duration::from_secs(1), now + Duration::from_secs(4), now + Duration::from_secs(9));
        searches.active.insert(1, search("local past deadline", &[MachineId::Local, remote.clone()], past));
        searches.active.insert(2, search("remote before deadline", std::slice::from_ref(&remote), soon));
        searches.active.insert(3, search("remote past deadline", std::slice::from_ref(&remote), past));
        searches.active.insert(4, search("answered", &[], later));
        searches.active.insert(5, search("remote later", std::slice::from_ref(&remote), later));
        let mut out = Vec::new();
        searches.finish(|_| Some(1), now, &mut out);
        assert_eq!(finished(&out), ["remote past deadline", "answered"]);
        assert_eq!(searches.active.keys().copied().collect::<Vec<_>>(), [1, 2, 5]);
        assert_eq!(armed.try_recv(), Ok(soon), "the timer waits for the earliest deadline still pending");

        out.clear();
        searches.finish(|id| (*id == MachineId::Local).then_some(1), now, &mut out);
        assert_eq!(finished(&out), ["remote before deadline", "remote later"], "a dropped remote is no longer waited on");
        assert_eq!(searches.active.keys().copied().collect::<Vec<_>>(), [1], "a pending local still waits");
        assert!(armed.try_recv().is_err(), "nothing left to wait for until the local answers");
    }
}
