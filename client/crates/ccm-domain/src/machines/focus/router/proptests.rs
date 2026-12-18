//! Random window, host and link sequences through `Router::step`, checked against a plain model after every step.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;

use super::*;
use crate::window::WindowKeys;

const LABELS: [&str; 3] = ["main", "window", "window"];
const SESSIONS: [&str; 4] = ["s0", "s1", "s2", "s3"];

/// Windows are named by index into every key ever issued, so closed (stale) keys are exercised too.
#[derive(Clone, Debug)]
enum Op {
    Open(usize),
    /// `Opened` again for an issued key, with or without a number: a number update, or a late callback after a close.
    Reopen(usize, Option<i64>),
    Listen(usize),
    Focus(usize),
    Show(usize, Option<usize>),
    Close(usize),
    HostStart(usize, usize),
    /// A send or answer to session `.0` from window `.1`.
    HostTouch(usize, usize),
    HostRun(usize, SessionState),
    HostRekey(usize, usize),
    HostEnd(usize),
    Remember(usize, usize),
    Link(usize, u64),
}

fn state() -> impl Strategy<Value = SessionState> {
    prop_oneof![Just(SessionState::Idle), Just(SessionState::Running), Just(SessionState::AwaitingInput)]
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    let w = any::<usize>;
    let s = || 0..SESSIONS.len();
    let op = prop_oneof![
        (0..LABELS.len()).prop_map(Op::Open),
        (w(), prop::option::of(1..1_000i64)).prop_map(|(w, n)| Op::Reopen(w, n)),
        w().prop_map(Op::Listen),
        w().prop_map(Op::Focus),
        (w(), prop::option::of(s())).prop_map(|(w, s)| Op::Show(w, s)),
        w().prop_map(Op::Close),
        (s(), w()).prop_map(|(s, w)| Op::HostStart(s, w)),
        (s(), w()).prop_map(|(s, w)| Op::HostTouch(s, w)),
        (s(), state()).prop_map(|(s, st)| Op::HostRun(s, st)),
        (s(), s()).prop_map(|(a, b)| Op::HostRekey(a, b)),
        s().prop_map(Op::HostEnd),
        (s(), w()).prop_map(|(s, w)| Op::Remember(s, w)),
        (s(), 0..3_000u64).prop_map(|(s, dt)| Op::Link(s, dt)),
    ];
    prop::collection::vec(op, 0..64)
}

fn sid(i: usize) -> SessionId {
    SessionId::new(SESSIONS[i]).unwrap_or_else(|e| panic!("{e}"))
}

/// What the router should know, kept the simple way. `keys` stands in for the UI, the one issuer of window keys.
#[derive(Default)]
struct Model {
    keys: WindowKeys,
    issued: Vec<WindowKey>,
    live: BTreeSet<WindowKey>,
    numbers: BTreeMap<WindowKey, i64>,
    shows: BTreeMap<WindowKey, SessionId>,
    /// Each host's home window and run state.
    hosts: BTreeMap<SessionId, (WindowKey, SessionState)>,
    /// Last home window remembered after a host ended.
    last_home: BTreeMap<SessionId, WindowKey>,
    last_focused: Option<WindowKey>,
    clock: u64,
    last_link: Option<(SessionId, u64)>,
}

impl Model {
    fn key(&self, n: usize) -> Option<WindowKey> {
        (!self.issued.is_empty()).then(|| self.issued[n % self.issued.len()].clone())
    }

    /// The busy hosts a close of `window` (or, with `None`, the quit) would end: every one, unless a window remains.
    fn busy(&self, window: Option<&WindowKey>) -> usize {
        let ends = window.is_none_or(|w| self.live.iter().all(|k| k == w));
        if ends { self.hosts.values().filter(|(_, run)| run.is_busy()).count() } else { 0 }
    }

    /// Where a closed window's hosts go: the last focused, else a numbered window (`main`, then oldest), else `main`,
    /// else the oldest.
    fn fallback(&self) -> Option<WindowKey> {
        self.last_focused
            .clone()
            .or_else(|| self.live.iter().filter(|k| self.numbers.contains_key(*k)).min_by_key(|k| (!k.is_main(), k.nonce())).cloned())
            .or_else(|| self.live.iter().min_by_key(|k| (!k.is_main(), k.nonce())).cloned())
    }

    fn status_window(&self, session: &SessionId) -> Option<i64> {
        if let Some((home, _)) = self.hosts.get(session) {
            return self.numbers.get(home).copied();
        }
        self.last_home.get(session).and_then(|home| self.numbers.get(home).copied()).or_else(|| {
            let mut keys: Vec<&WindowKey> = self.live.iter().collect();
            keys.sort_by_key(|k| (!k.is_main(), k.nonce()));
            keys.into_iter().filter(|k| self.shows.get(*k) == Some(session)).find_map(|k| self.numbers.get(k).copied())
        })
    }
}

fn input(m: &mut Model, op: &Op) -> Option<RouterInput> {
    Some(match *op {
        Op::Open(l) => {
            let window = m.keys.open(LABELS[l]);
            m.issued.push(window.clone());
            m.live.insert(window.clone());
            RouterInput::Opened { window, window_number: None }
        }
        Op::Reopen(w, n) => RouterInput::Opened { window: m.key(w)?, window_number: n },
        Op::Listen(w) => RouterInput::Listening { window: m.key(w)? },
        Op::Focus(w) => RouterInput::Focused { window: m.key(w)? },
        Op::Show(w, s) => RouterInput::Shows { window: m.key(w)?, session: s.map(sid) },
        Op::Close(w) => RouterInput::Closed { window: m.key(w)? },
        Op::HostStart(s, w) => RouterInput::HostStarted { session: sid(s), window: m.key(w)? },
        Op::HostTouch(s, w) => RouterInput::HostTouched { session: sid(s), window: m.key(w)? },
        Op::HostRun(s, run) => RouterInput::HostRun { session: sid(s), run },
        Op::HostRekey(a, b) => RouterInput::HostRekeyed { from: sid(a), to: sid(b) },
        Op::HostEnd(s) => RouterInput::HostEnded { session: sid(s) },
        Op::Remember(s, w) => RouterInput::RememberHome { session: sid(s), window: m.key(w)? },
        Op::Link(s, dt) => {
            m.clock += dt;
            RouterInput::Link { session: sid(s), now_ms: m.clock }
        }
    })
}

/// Mirrors `input` into the model; returns whether a link input is a repeat the router must drop.
fn apply(m: &mut Model, input: &RouterInput) -> bool {
    match input {
        RouterInput::Opened { window, window_number: Some(n) } if m.live.contains(window) => drop(m.numbers.insert(window.clone(), *n)),
        RouterInput::Shows { window, session } if m.live.contains(window) => match session {
            Some(s) => drop(m.shows.insert(window.clone(), s.clone())),
            None => drop(m.shows.remove(window)),
        },
        RouterInput::Focused { window } if m.live.contains(window) => m.last_focused = Some(window.clone()),
        RouterInput::Closed { window } if m.live.contains(window) => {
            m.live.remove(window);
            m.numbers.remove(window);
            m.shows.remove(window);
            if m.last_focused.as_ref() == Some(window) {
                m.last_focused = None;
            }
            match m.fallback() {
                Some(survivor) => {
                    m.hosts.values_mut().filter(|(home, _)| home == window).for_each(|h| h.0 = survivor.clone());
                    m.last_home.values_mut().filter(|home| *home == window).for_each(|h| *h = survivor.clone());
                }
                None => {
                    m.hosts.clear();
                    m.last_home.clear();
                }
            }
        }
        RouterInput::HostStarted { session, window } => {
            m.last_home.remove(session);
            let home = if m.live.contains(window) { Some(window.clone()) } else { m.fallback() };
            if let Some(home) = home {
                m.hosts.insert(session.clone(), (home, SessionState::Idle));
            }
        }
        RouterInput::RememberHome { session, window } => {
            if !m.hosts.contains_key(session) {
                let home = if m.live.contains(window) { Some(window.clone()) } else { m.fallback() };
                if let Some(home) = home {
                    m.last_home.insert(session.clone(), home);
                }
            }
        }
        RouterInput::HostTouched { session, window } if m.live.contains(window) => {
            if let Some(host) = m.hosts.get_mut(session) {
                host.0 = window.clone();
            }
        }
        RouterInput::HostRun { session, run } => {
            if let Some(host) = m.hosts.get_mut(session) {
                host.1 = *run;
            }
        }
        RouterInput::HostRekeyed { from, to } => {
            if let Some(host) = m.hosts.remove(from) {
                m.last_home.remove(to);
                m.hosts.insert(to.clone(), host);
            } else if let Some(home) = m.last_home.remove(from) {
                m.last_home.insert(to.clone(), home);
            }
        }
        RouterInput::HostEnded { session } => {
            if let Some((home, _)) = m.hosts.remove(session) {
                m.last_home.insert(session.clone(), home);
            }
        }
        RouterInput::Link { session, now_ms } => {
            let repeat = m.last_link.as_ref().is_some_and(|(s, at)| s == session && now_ms - at < REPEAT_WINDOW_MS);
            if !repeat {
                m.last_link = Some((session.clone(), *now_ms));
            }
            return repeat;
        }
        _ => {}
    }
    false
}

fn check_guard(r: &Router, scope: GuardScope<'_>, busy: usize) -> Result<(), TestCaseError> {
    match r.guard(scope) {
        CloseDecision::Allow => prop_assert_eq!(busy, 0, "{:?} allowed with busy hosts", scope),
        CloseDecision::Block(reason) => prop_assert_eq!(reason.running.len() + reason.awaiting_input.len(), busy),
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn the_router_keeps_windows_hosts_and_links_consistent(ops in ops()) {
        let mut r = Router::new();
        let mut m = Model::default();
        for op in ops {
            let Some(input) = input(&mut m, &op) else { continue };
            let pending_before = r.pending_link().cloned();
            let effects = r.step(input.clone());
            let released: Vec<&RouterEffect> = effects.iter().filter(|e| matches!(e, RouterEffect::ReleaseHosts { .. })).collect();
            match &input {
                RouterInput::Closed { window } if m.live.len() == 1 && m.live.contains(window) => {
                    let all: Vec<SessionId> = m.hosts.keys().cloned().collect();
                    let want = (!all.is_empty()).then(|| RouterEffect::ReleaseHosts { window: window.clone(), sessions: all });
                    prop_assert_eq!(released, want.iter().collect::<Vec<_>>(), "the last window's close ends every host");
                }
                RouterInput::HostStarted { session, window } if m.live.is_empty() => {
                    let want = RouterEffect::ReleaseHosts { window: window.clone(), sessions: vec![session.clone()] };
                    prop_assert_eq!(released, vec![&want], "a host with no window left to hold it was kept");
                }
                _ => prop_assert!(released.is_empty()),
            }
            let repeat = apply(&mut m, &input);

            prop_assert_eq!(r.windows().cloned().collect::<BTreeSet<_>>(), m.live.clone());
            let nonces: BTreeSet<u64> = m.live.iter().map(WindowKey::nonce).collect();
            prop_assert_eq!(nonces.len(), m.live.len(), "two live windows share a nonce");
            let hosts: BTreeMap<SessionId, (WindowKey, SessionState)> =
                r.hosts().map(|(s, o, run)| (s.clone(), (o.clone(), run))).collect();
            prop_assert_eq!(&hosts, &m.hosts);
            for key in &m.issued {
                prop_assert_eq!(r.window_number(key), m.numbers.get(key).copied(), "{} has the wrong number", key);
            }
            for (session, (home, _)) in &m.hosts {
                prop_assert!(m.live.contains(home), "{} is homed on a closed window", session);
                prop_assert_eq!(r.status_window(session), m.numbers.get(home).copied(), "status names another number");
            }
            let unhosted = r.status_windows();
            for i in 0..SESSIONS.len() {
                let s = sid(i);
                prop_assert_eq!(r.status_window(&s), m.status_window(&s), "status_window disagrees for {}", s);
                if !m.hosts.contains_key(&s) {
                    prop_assert_eq!(unhosted.get(&s).copied(), m.status_window(&s), "status_windows disagrees for {}", s);
                } else {
                    prop_assert!(!unhosted.contains_key(&s), "live host {} leaked into unhosted status_windows", s);
                }
            }
            prop_assert_eq!(r.last_focused(), m.last_focused.as_ref());

            let opens: Vec<(&Option<WindowKey>, &SessionId)> = effects
                .iter()
                .filter_map(|e| match e { RouterEffect::OpenSession { window, session } => Some((window, session)), _ => None })
                .collect();
            prop_assert!(opens.len() <= 1, "one link opened twice: {:?}", opens);
            for (window, session) in opens {
                prop_assert_eq!(r.pending_link(), None, "a delivered link is still pending");
                match window {
                    Some(window) => prop_assert!(m.live.contains(window)),
                    None => prop_assert!(m.live.is_empty(), "a new window opened while one was open"),
                }
                if m.shows.values().any(|s| s == session) {
                    prop_assert_eq!(window.as_ref().and_then(|w| m.shows.get(w)), Some(session), "a shown session's link went elsewhere");
                }
            }
            if let RouterInput::Link { session, .. } = &input {
                let shown = effects.iter().any(|e| matches!(e, RouterEffect::OpenSession { session: s, .. } if s == session));
                if repeat {
                    prop_assert!(effects.is_empty(), "a repeat within {}ms acted", REPEAT_WINDOW_MS);
                    prop_assert_eq!(r.pending_link(), pending_before.as_ref());
                } else {
                    prop_assert!(shown || r.pending_link() == Some(session), "a fresh link was neither shown nor held");
                }
            }

            for key in &m.live {
                check_guard(&r, GuardScope::Window(key), m.busy(Some(key)))?;
            }
            check_guard(&r, GuardScope::App, m.busy(None))?;
        }
    }
}
