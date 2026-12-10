use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;

use super::sid;
use crate::backend::chat::{ChatEnvelope, ChatEvent, ChatSnapshot, HostExit, HostPhase, RunState};
use crate::machines::host::{Claim, Floor, Floors, HostRegistry};
use crate::session::SessionId;

fn run() -> ChatEvent {
    ChatEvent::Run { run: RunState::Running }
}

fn exit() -> ChatEvent {
    ChatEvent::Exit {
        exit: HostExit { code: Some(0), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: false, spawn_failed: false },
    }
}

fn spawned(claim: Claim) -> u64 {
    let Claim::Spawn { host, starting } = claim else { panic!("expected a spawn, got {claim:?}") };
    assert_eq!((starting.host, starting.seq, &starting.event), (host, 1, &ChatEvent::Phase { phase: HostPhase::Starting }));
    host
}

#[test]
fn a_session_spawns_once_and_is_reused_or_busy_until_released() {
    let (mut hosts, s) = (HostRegistry::new(), sid("s"));
    let host = spawned(hosts.claim(&s, "main#1"));
    assert_eq!(hosts.claim(&s, "main#1"), Claim::Reuse { host });
    assert_eq!(hosts.claim(&s, "window#2"), Claim::Busy { owner: "main#1".into() });
    let closing = hosts.close(&s).unwrap_or_else(|| panic!("a starting host closes"));
    assert_eq!(closing.envelope.event, ChatEvent::Phase { phase: HostPhase::Closing });
    assert_eq!(hosts.claim(&s, "main#1"), Claim::Wait, "a send waits for the release");
    assert!(!hosts.release(&s, host), "never released before its exit is numbered");
    let [envelope] = hosts.observe(&s, host, exit()).try_into().unwrap_or_else(|v| panic!("one exit: {v:?}"));
    let ChatEvent::Exit { exit } = envelope.event else { panic!("an exit") };
    assert!(exit.closed && exit.at_start, "the client closed it before it said anything: {exit:?}");
    assert_eq!(hosts.claim(&s, "window#2"), Claim::Wait);
    assert!(hosts.release(&s, host) && hosts.phase(&s) == HostPhase::None);
    assert!(spawned(hosts.claim(&s, "window#2")) > host, "a new generation");
}

#[test]
fn the_first_word_promotes_to_live_and_the_registry_authors_every_phase() {
    let (mut hosts, s) = (HostRegistry::new(), sid("s"));
    let host = spawned(hosts.claim(&s, "w#1"));
    assert!(hosts.observe(&s, host, ChatEvent::Phase { phase: HostPhase::Exited }).is_empty(), "a driver's phase is dropped");
    let out = hosts.observe(&s, host, run());
    let seen: Vec<(u64, &ChatEvent)> = out.iter().map(|e| (e.seq, &e.event)).collect();
    assert_eq!(seen, vec![(2, &ChatEvent::Phase { phase: HostPhase::Live }), (3, &run())]);
    assert_eq!(hosts.observe(&s, host, run()).len(), 1);
    assert!(hosts.observe(&s, host + 1, run()).is_empty(), "another generation's event is dropped");
    let [gone] = hosts.observe(&s, host, exit()).try_into().unwrap_or_else(|v| panic!("one exit: {v:?}"));
    let ChatEvent::Exit { exit } = gone.event else { panic!("an exit") };
    assert!(!exit.closed && !exit.at_start, "a self exit of a live host: {exit:?}");
    assert!(hosts.observe(&s, host, run()).is_empty(), "nothing follows an exit");
}

#[test]
fn closing_a_window_closes_only_its_hosts_and_a_failed_spawn_frees_the_session() {
    let (mut hosts, a, b, c) = (HostRegistry::new(), sid("a"), sid("b"), sid("c"));
    let (ha, _hb) = (spawned(hosts.claim(&a, "one#1")), spawned(hosts.claim(&b, "two#2")));
    let hc = spawned(hosts.claim(&c, "one#1"));
    let closed: Vec<(SessionId, u64)> = hosts.close_window("one#1").into_iter().map(|c| (c.session, c.host)).collect();
    assert_eq!(closed, vec![(a.clone(), ha), (c.clone(), hc)]);
    assert_eq!(hosts.phase(&b), HostPhase::Starting);
    assert!(hosts.close_window("one#1").is_empty(), "closing is idempotent");
    assert_eq!(hosts.close_all().len(), 1);
    assert!(!hosts.spawn_failed(&a, ha + 100) && hosts.spawn_failed(&a, ha));
    assert_eq!(hosts.phase(&a), HostPhase::None);
}

#[test]
fn a_snapshot_covers_its_seq_and_the_floor_drops_what_it_covered() {
    let (mut hosts, s) = (HostRegistry::new(), sid("s"));
    let host = spawned(hosts.claim(&s, "w#1"));
    let early = hosts.observe(&s, host, run());
    let snapshot = hosts
        .snapshot(&s, host, ChatEvent::Snapshot { snapshot: Box::new(ChatSnapshot::default()) })
        .unwrap_or_else(|| panic!("a running host snapshots"));
    assert_eq!(snapshot.seq, 3, "at the last seq taken, not a new one");
    let stale = hosts.snapshot(&s, host + 1, ChatEvent::Snapshot { snapshot: Box::new(ChatSnapshot::default()) });
    assert_eq!(stale, None, "only the current generation snapshots");
    let mut floors = Floors::new();
    assert!(floors.admit(&snapshot) && floors.admit(&snapshot), "a snapshot applies at its own floor");
    assert!(early.iter().all(|e| !floors.admit(e)), "events the snapshot covered are dropped");
    let next = hosts.observe(&s, host, run());
    assert!(next.iter().all(|e| floors.admit(e)) && next.iter().all(|e| !floors.admit(e)), "each applies once");
    assert_eq!(floors.floor(&s), Some(Floor { host, seq: 4 }));
    let newer = ChatEnvelope { session: s.clone(), host: host + 1, seq: 1, event: run() };
    assert!(floors.admit(&newer) && !floors.admit(&next[0]), "an older generation never applies after a newer one");
}

#[derive(Clone, Debug)]
enum Op {
    Claim(usize, usize),
    Event(usize, bool),
    Exit(usize, bool),
    Close(usize),
    CloseWindow(usize),
    CloseAll,
    Release(usize, bool),
    SpawnFailed(usize),
    Snapshot(usize, usize),
    /// Window `.0` receives the `.1`-th envelope ever sent (modulo), so replays and stale ones are delivered too.
    Deliver(usize, usize),
}

fn op() -> impl Strategy<Value = Op> {
    let i = || 0..3usize;
    prop_oneof![
        3 => (i(), i()).prop_map(|(s, w)| Op::Claim(s, w)),
        4 => (i(), any::<bool>()).prop_map(|(s, stale)| Op::Event(s, stale)),
        2 => (i(), any::<bool>()).prop_map(|(s, stale)| Op::Exit(s, stale)),
        1 => i().prop_map(Op::Close),
        1 => i().prop_map(Op::CloseWindow),
        1 => Just(Op::CloseAll),
        2 => (i(), any::<bool>()).prop_map(|(s, stale)| Op::Release(s, stale)),
        1 => i().prop_map(Op::SpawnFailed),
        1 => (i(), i()).prop_map(|(s, w)| Op::Snapshot(s, w)),
        5 => (i(), any::<usize>()).prop_map(|(w, n)| Op::Deliver(w, n)),
    ]
}

/// The registry under test plus what its outputs promised, checked after every step.
#[derive(Default)]
struct Model {
    hosts: HostRegistry,
    /// Hosts spawned and not yet released (or failed), per session.
    alive: BTreeMap<SessionId, Vec<u64>>,
    /// Every generation each session ever had.
    history: BTreeMap<SessionId, Vec<u64>>,
    last_host: u64,
    last_seq: BTreeMap<u64, u64>,
    /// Hosts whose `Phase::Closing`, and whose `Exit`, was numbered.
    closing: BTreeSet<u64>,
    exited: BTreeSet<u64>,
    sent: Vec<ChatEnvelope>,
    floors: [Floors; 3],
    applied: [BTreeMap<SessionId, Floor>; 3],
}

impl Model {
    fn host(&self, s: &SessionId, stale: bool) -> u64 {
        let current = self.hosts.slot(s).map_or(0, |slot| slot.host);
        let older = self.history.get(s).and_then(|h| h.iter().rev().find(|h| **h != current).copied());
        if stale { older.unwrap_or(current + 1000) } else { current }
    }

    fn numbered(&mut self, out: Vec<ChatEnvelope>) {
        for e in out {
            let last = self.last_seq.entry(e.host).or_insert(0);
            assert_eq!(e.seq, *last + 1, "seq rises by one per host: {e:?}");
            *last = e.seq;
            assert!(!self.exited.contains(&e.host), "nothing follows a host's exit: {e:?}");
            match &e.event {
                ChatEvent::Phase { phase: HostPhase::Closing } => _ = self.closing.insert(e.host),
                ChatEvent::Exit { exit } => {
                    assert_eq!(exit.closed, self.closing.contains(&e.host), "closed iff the client closed it first: {e:?}");
                    self.exited.insert(e.host);
                }
                _ => {}
            }
            self.sent.push(e);
        }
    }

    fn step(&mut self, op: Op, sessions: &[SessionId]) {
        let window = |w: usize| format!("w#{w}");
        match op {
            Op::Claim(s, w) => {
                let s = &sessions[s];
                let before = self.hosts.phase(s);
                if let Claim::Spawn { host, starting } = self.hosts.claim(s, &window(w)) {
                    assert!(!matches!(before, HostPhase::Closing | HostPhase::Exited), "no spawn while {before:?}");
                    assert!(host > self.last_host, "generations strictly increase");
                    self.last_host = host;
                    self.alive.entry(s.clone()).or_default().push(host);
                    self.history.entry(s.clone()).or_default().push(host);
                    self.numbered(vec![*starting]);
                }
            }
            Op::Event(s, stale) => {
                let host = self.host(&sessions[s], stale);
                let out = self.hosts.observe(&sessions[s], host, run());
                assert!(!stale || out.is_empty(), "a stale generation's event is never numbered");
                self.numbered(out);
            }
            Op::Exit(s, stale) => {
                let host = self.host(&sessions[s], stale);
                let out = self.hosts.observe(&sessions[s], host, exit());
                self.numbered(out);
            }
            Op::Close(s) => {
                let out = self.hosts.close(&sessions[s]).map(|c| c.envelope);
                self.numbered(out.into_iter().collect());
            }
            Op::CloseWindow(w) => {
                let out = self.hosts.close_window(&window(w)).into_iter().map(|c| c.envelope).collect();
                self.numbered(out);
            }
            Op::CloseAll => {
                let out = self.hosts.close_all().into_iter().map(|c| c.envelope).collect();
                self.numbered(out);
            }
            Op::Release(s, stale) => {
                let host = self.host(&sessions[s], stale);
                if self.hosts.release(&sessions[s], host) {
                    assert!(self.exited.contains(&host), "released only after its exit was numbered");
                    self.alive.entry(sessions[s].clone()).or_default().retain(|h| *h != host);
                }
            }
            Op::SpawnFailed(s) => {
                let host = self.host(&sessions[s], false);
                let starting = self.hosts.phase(&sessions[s]) == HostPhase::Starting;
                if starting && self.hosts.spawn_failed(&sessions[s], host) {
                    self.alive.entry(sessions[s].clone()).or_default().retain(|h| *h != host);
                }
            }
            Op::Snapshot(s, w) => {
                let host = self.host(&sessions[s], false);
                let snap = ChatEvent::Snapshot { snapshot: Box::new(ChatSnapshot::default()) };
                if let Some(e) = self.hosts.snapshot(&sessions[s], host, snap) {
                    self.deliver(w, &e);
                }
            }
            Op::Deliver(w, n) if !self.sent.is_empty() => {
                let e = self.sent[n % self.sent.len()].clone();
                self.deliver(w, &e);
            }
            Op::Deliver(..) => {}
        }
    }

    fn deliver(&mut self, w: usize, e: &ChatEnvelope) {
        let at = Floor { host: e.host, seq: e.seq };
        let floor = self.applied[w].get(&e.session).copied();
        if self.floors[w].admit(e) {
            let snapshot = matches!(e.event, ChatEvent::Snapshot { .. });
            assert!(floor.is_none_or(|f| at > f || (snapshot && at >= f)), "applied {at:?} at or below the floor {floor:?}");
            self.applied[w].insert(e.session.clone(), at);
        } else {
            assert!(floor.is_some_and(|f| at <= f), "dropped {at:?} above the floor {floor:?}");
        }
    }

    fn check(&self) {
        for (s, hosts) in &self.alive {
            assert!(hosts.len() <= 1, "two live hosts for {s}: {hosts:?}");
            assert_eq!(self.hosts.slot(s).map(|slot| slot.host), hosts.first().copied(), "the registry's host for {s}");
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn one_host_per_session_rising_generations_and_seqs_and_a_floor_that_never_goes_back(
        ops in prop::collection::vec(op(), 0..80),
    ) {
        let sessions = [sid("a"), sid("b"), sid("c")];
        let mut model = Model::default();
        for op in ops {
            model.step(op, &sessions);
            model.check();
        }
    }
}

#[test]
fn notes_number_in_order_with_the_driver_and_go_out_of_band_without_a_host() {
    let (mut hosts, s) = (HostRegistry::new(), sid("s"));
    let none = hosts.note(&s, run());
    assert_eq!((none.host, none.seq), (0, 0), "no host: out of band");
    let host = spawned(hosts.claim(&s, "w#1"));
    let refused = ChatEvent::Refused { what: "send".into(), reason: "x".into() };
    let note = hosts.note(&s, refused);
    assert_eq!((note.host, note.seq), (host, 2));
    assert_eq!(hosts.phase(&s), HostPhase::Starting, "a note is not the CLI speaking");
    let out = hosts.observe(&s, host, run());
    assert_eq!(out.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4], "Live, then the run, after the note");
    let mut floors = Floors::new();
    assert!(floors.admit(&out[1]));
    assert!(floors.admit(&none), "out of band always applies");
    assert_eq!(floors.floor(&s), Some(Floor { host, seq: 4 }), "and never moves the floor");
}

#[test]
fn a_rekey_moves_the_host_and_its_numbering() {
    let (mut hosts, from, to) = (HostRegistry::new(), sid("minted"), sid("agys"));
    let host = spawned(hosts.claim(&from, "w#1"));
    assert!(!hosts.rekey(&to, &from), "nothing to move");
    assert!(hosts.rekey(&from, &to));
    assert_eq!(hosts.phase(&from), HostPhase::None);
    assert!(hosts.observe(&from, host, run()).is_empty(), "the old id hears nothing");
    let out = hosts.observe(&to, host, run());
    assert_eq!((out[0].session.clone(), out[0].seq), (to.clone(), 2));
    spawned(hosts.claim(&from, "w#1"));
    assert!(!hosts.rekey(&from, &to), "never onto a session that has a host");
}
