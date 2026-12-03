use std::collections::BTreeSet;

use proptest::prelude::*;

use super::*;

fn id(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_reused_label_gets_a_new_key() {
    let mut keys = WindowKeys::new();
    let first = keys.open("window");
    assert!(keys.close(&first));
    let second = keys.open("window");
    assert_ne!(first, second);
    assert_ne!(first.to_string(), second.to_string());
    assert_eq!((second.label.as_str(), second.nonce()), ("window", 2));
    assert!(!keys.open.contains(&first) && keys.open.contains(&second));
    assert!(!keys.close(&first), "a closed window closes once");
}

#[test]
fn a_key_parses_back_from_its_contract_string() {
    let mut keys = WindowKeys::new();
    let key = keys.open("a#b");
    assert_eq!(WindowKey::parse(&key.to_string()), Some(key));
    for bad in ["", "main", "main#", "#1", "main#0", "main#+1", "main#01", "main#x", "main#1 "] {
        assert_eq!(WindowKey::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn open_keys_list_oldest_first() {
    let mut keys = WindowKeys::new();
    let (a, b, c) = (keys.open("main"), keys.open("window"), keys.open("a-session"));
    keys.close(&b);
    assert_eq!(keys.open_keys().cloned().collect::<Vec<_>>(), vec![a, c]);
}

#[test]
fn a_window_closes_only_when_nothing_it_hosts_is_busy() {
    let (a, b, c) = (id("a"), id("b"), id("c"));
    assert_eq!(close_decision([]), CloseDecision::Allow);
    assert_eq!(close_decision([(&a, SessionState::Idle), (&b, SessionState::Idle)]), CloseDecision::Allow);
    let blocked = close_decision([(&a, SessionState::Running), (&b, SessionState::Idle), (&c, SessionState::AwaitingInput)]);
    let CloseDecision::Block(reason) = blocked else { panic!("a running session must block: {blocked:?}") };
    assert_eq!(reason, BlockReason { running: vec![a], awaiting_input: vec![c] });
    assert_eq!(reason.summary(), "1 session running, 1 session waiting for you");
}

#[test]
fn the_summary_counts_each_kind() {
    let reason = BlockReason { running: vec![id("a"), id("b")], awaiting_input: Vec::new() };
    assert_eq!(reason.summary(), "2 sessions running");
}

#[derive(Clone, Debug)]
enum Op {
    Open(usize),
    /// Close the n-th open window (modulo how many are open).
    Close(usize),
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    prop::collection::vec(prop_oneof![(0..3usize).prop_map(Op::Open), any::<usize>().prop_map(Op::Close)], 0..64)
}

fn state() -> impl Strategy<Value = SessionState> {
    prop_oneof![Just(SessionState::Idle), Just(SessionState::Running), Just(SessionState::AwaitingInput)]
}

proptest! {
    #[test]
    fn keys_never_collide_across_open_close_and_reuse(ops in ops()) {
        const LABELS: [&str; 3] = ["main", "window", "session"];
        let mut keys = WindowKeys::new();
        let mut issued = BTreeSet::new();
        let mut open: Vec<WindowKey> = Vec::new();
        for op in ops {
            match op {
                Op::Open(label) => {
                    let key = keys.open(LABELS[label]);
                    prop_assert!(issued.insert(key.to_string()), "{key} was issued twice");
                    prop_assert_eq!(WindowKey::parse(&key.to_string()), Some(key.clone()));
                    open.push(key);
                }
                Op::Close(n) if !open.is_empty() => {
                    let key = open.remove(n % open.len());
                    prop_assert!(keys.close(&key));
                }
                Op::Close(_) => {}
            }
            prop_assert_eq!(keys.open_keys().cloned().collect::<Vec<_>>(), open.clone());
        }
    }

    #[test]
    fn close_is_allowed_iff_no_hosted_session_is_busy(states in prop::collection::vec(state(), 0..16)) {
        let ids: Vec<SessionId> = (0..states.len()).map(|i| id(&format!("s{i}"))).collect();
        let decision = close_decision(ids.iter().zip(states.iter().copied()));
        let busy = states.iter().filter(|s| s.is_busy()).count();
        match decision {
            CloseDecision::Allow => prop_assert_eq!(busy, 0),
            CloseDecision::Block(reason) => {
                prop_assert!(busy > 0);
                prop_assert_eq!(reason.running.len() + reason.awaiting_input.len(), busy);
            }
        }
    }
}
