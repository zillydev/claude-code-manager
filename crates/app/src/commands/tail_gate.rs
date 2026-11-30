//! Which live-tail events reach a window. Every open or stop in a window takes a number, and a tail sends only while
//! the open it follows still holds its window's newest one.
//!
//! Numbers are unique across all windows for the life of the process: labels are reused (`window::next_window_label`),
//! so a closed window's tail, still mid-batch, must never pass for an open of the next window given its label.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default)]
pub struct TailGate {
    last: u64,
    /// Per window, the number of its newest open or stop.
    opens: HashMap<String, u64>,
}

impl TailGate {
    /// Starts an open (or a stop) in `label`, superseding any still in flight; returns its number.
    pub fn begin(&mut self, label: &str) -> u64 {
        self.last += 1;
        self.opens.insert(label.to_string(), self.last);
        self.last
    }

    /// Whether open `seq` is still the window's newest: a superseded one must not install or send.
    pub fn is_latest(&self, label: &str, seq: u64) -> bool {
        self.opens.get(label) == Some(&seq)
    }

    /// A closed window's opens are all stale.
    pub fn forget(&mut self, label: &str) {
        self.opens.remove(label);
    }
}

/// Runs `send` only while open `seq` is `label`'s newest, under the lock that numbers opens and stops, so a switch
/// cannot land between the check and the send.
pub fn while_current<S: AsRef<TailGate>>(state: &Mutex<S>, label: &str, seq: u64, send: impl FnOnce()) -> bool {
    let Ok(guard) = state.lock() else { return false };
    if !guard.as_ref().is_latest(label, seq) {
        return false;
    }
    send();
    true
}

impl AsRef<TailGate> for TailGate {
    fn as_ref(&self) -> &TailGate {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_later_open_supersedes_an_earlier_one() {
        let mut g = TailGate::default();
        let first = g.begin("main");
        let second = g.begin("main");
        assert!(!g.is_latest("main", first), "the slower, older open installs nothing");
        assert!(g.is_latest("main", second));
    }

    #[test]
    fn a_stop_supersedes_an_open_in_flight() {
        let mut g = TailGate::default();
        let open = g.begin("main");
        g.begin("main"); // stop_watching
        assert!(!g.is_latest("main", open));
    }

    #[test]
    fn windows_sequence_their_opens_independently() {
        let mut g = TailGate::default();
        let a = g.begin("a");
        let b = g.begin("b");
        assert!(g.is_latest("a", a));
        assert!(g.is_latest("b", b));
    }

    #[test]
    fn an_open_finishing_after_its_window_closed_is_stale() {
        let mut g = TailGate::default();
        let open = g.begin("main");
        g.forget("main");
        assert!(!g.is_latest("main", open));
    }

    #[test]
    fn a_new_window_reusing_a_closed_ones_label_never_hears_its_tail() {
        // Labels are reused (`window::next_window_label`): win-1 closes mid-batch and a new win-1 opens a session.
        let mut g = TailGate::default();
        let old = g.begin("win-1");
        g.forget("win-1");
        let new = g.begin("win-1");
        assert!(g.is_latest("win-1", new));
        assert!(!g.is_latest("win-1", old), "the closed window's tail would send into the new window's session");
    }

    const LABELS: [&str; 3] = ["main", "win-1", "win-2"];

    #[derive(Debug, Clone)]
    enum Op {
        /// `open_session` numbers an open; its parse finishes at a later `Install`.
        Open(usize),
        /// The parse of the n-th open still unfinished finishes: it installs a tail if it is still the newest.
        Install(usize),
        /// `stop_watching`, as a window does before every open and on close.
        Stop(usize),
        /// The window is destroyed; its label may come back as a new window.
        Forget(usize),
        /// The window closes and a new one given its label opens a session at once.
        Reload(usize),
        /// The n-th tail ever installed sends an event, however long ago it was superseded.
        Tail(usize),
    }

    fn op() -> impl Strategy<Value = Op> {
        let label = 0..LABELS.len();
        prop_oneof![
            3 => label.clone().prop_map(Op::Open),
            3 => (0usize..8).prop_map(Op::Install),
            1 => label.clone().prop_map(Op::Stop),
            1 => label.clone().prop_map(Op::Forget),
            1 => label.prop_map(Op::Reload),
            4 => (0usize..8).prop_map(Op::Tail),
        ]
    }

    /// An open as the model knows it: a number of the model's own, unique across every window and lifetime.
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Opened {
        id: usize,
        label: usize,
        seq: u64,
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]

        /// Across windows (with labels reused) and any order of opens, stops, closes, reloads, finished parses and
        /// tail events: an open installs, and its tail sends, iff it is still its window's newest.
        #[test]
        fn a_tail_reaches_only_its_own_windows_current_open(ops in proptest::collection::vec(op(), 1..60)) {
            let state = Mutex::new(TailGate::default());
            // The model: each window's newest open or stop, by model id.
            let mut newest: [Option<usize>; 3] = [None; 3];
            let next_id = std::cell::Cell::new(0);
            let fresh = || {
                next_id.set(next_id.get() + 1);
                next_id.get()
            };
            let mut parsing: Vec<Opened> = Vec::new();
            let mut tails: Vec<Opened> = Vec::new();
            let open = |newest: &mut [Option<usize>; 3], parsing: &mut Vec<Opened>, label: usize| {
                let seq = state.lock().unwrap().begin(LABELS[label]);
                let id = fresh();
                newest[label] = Some(id);
                parsing.push(Opened { id, label, seq });
            };
            for op in ops {
                match op {
                    Op::Open(l) => open(&mut newest, &mut parsing, l),
                    Op::Install(n) if !parsing.is_empty() => {
                        let o = parsing.remove(n % parsing.len());
                        let installs = state.lock().unwrap().is_latest(LABELS[o.label], o.seq);
                        prop_assert_eq!(installs, newest[o.label] == Some(o.id), "open {:?} installing", o);
                        if installs {
                            tails.push(o);
                        }
                    }
                    Op::Install(_) => {}
                    Op::Stop(l) => {
                        state.lock().unwrap().begin(LABELS[l]);
                        newest[l] = Some(fresh());
                    }
                    Op::Forget(l) => {
                        state.lock().unwrap().forget(LABELS[l]);
                        newest[l] = None;
                    }
                    Op::Reload(l) => {
                        state.lock().unwrap().forget(LABELS[l]);
                        open(&mut newest, &mut parsing, l);
                    }
                    Op::Tail(n) if !tails.is_empty() => {
                        let t = tails[n % tails.len()];
                        let sent = while_current(&state, LABELS[t.label], t.seq, || {});
                        prop_assert_eq!(sent, newest[t.label] == Some(t.id), "tail of {:?}", t);
                    }
                    Op::Tail(_) => {}
                }
            }
        }
    }
}
