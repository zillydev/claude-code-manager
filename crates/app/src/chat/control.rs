//! Control requests ccm sends Claude: which it may send, how long it waits, and how an answer finds its asker.

use std::collections::HashMap;
use std::future::Future;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

pub const NO_HOST: &str = "Claude isn't running for this session.";
pub const IN_TERMINAL: &str = "This session is running in the Terminal tab.";
pub const IN_OTHER_WINDOW: &str = "This session is open in another window.";

/// A subtype `chat_control` sends, and how long it waits for the answer.
#[derive(Debug, PartialEq, Eq)]
pub struct Allowed {
    pub subtype: &'static str,
    pub deadline: Duration,
}

const TEN: Duration = Duration::from_secs(10);

const fn row(subtype: &'static str) -> Allowed {
    Allowed { subtype, deadline: TEN }
}

pub const ALLOWED: &[Allowed] = &[
    row("get_usage"),
    row("get_context_usage"),
    row("get_session_cost"),
    row("get_settings"),
    row("list_models"),
    row("mcp_status"),
    row("file_suggestions"),
    row("set_model"),
    row("apply_flag_settings"),
    row("set_max_thinking_tokens"),
    row("cancel_async_message"),
    row("stop_task"),
];

/// What `apply_flag_settings` may carry: the overlay can also hold permission rules and hooks.
pub const FLAG_KEYS: &[&str] = &["effortLevel", "fastMode"];

/// Why a request got no answer, as the frontend receives it.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    NotAllowed,
    NoHost,
    Elsewhere,
    Refused,
    Timeout,
    Exited,
    Failed,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ControlError {
    pub kind: ErrorKind,
    pub message: String,
    /// Claude's `error_code`, when it gave one.
    pub code: Option<String>,
}

impl ControlError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        ControlError { kind, message: message.into(), code: None }
    }
    pub fn refused(error: String, code: Option<String>) -> Self {
        ControlError { kind: ErrorKind::Refused, message: error, code }
    }
    pub fn no_host() -> Self {
        Self::new(ErrorKind::NoHost, NO_HOST)
    }
    pub fn exited() -> Self {
        Self::new(ErrorKind::Exited, "Claude stopped before answering.")
    }
    pub fn failed(detail: impl std::fmt::Display) -> Self {
        Self::new(ErrorKind::Failed, format!("Couldn't reach Claude: {detail}."))
    }
    pub fn timeout(deadline: Duration) -> Self {
        let secs = deadline.as_secs_f64();
        let secs = if secs.fract() == 0.0 { format!("{secs:.0}") } else { format!("{secs}") };
        Self::new(ErrorKind::Timeout, format!("Claude didn't answer in {secs} seconds."))
    }
}

/// `Value::Null` for an answer with no body.
pub type Outcome = Result<Value, ControlError>;

fn not_allowed(what: impl std::fmt::Display) -> ControlError {
    ControlError::new(ErrorKind::NotAllowed, format!("ccm doesn't send {what}."))
}

/// The row for `request` when ccm may send it as given.
pub fn check(request: &Value) -> Result<&'static Allowed, ControlError> {
    let subtype = request.get("subtype").and_then(Value::as_str);
    let Some(subtype) = subtype.filter(|_| request.is_object()) else {
        return Err(not_allowed("a request without a subtype"));
    };
    let allowed = ALLOWED.iter().find(|a| a.subtype == subtype).ok_or_else(|| not_allowed(format!("`{subtype}`")))?;
    if request.get("request_id").is_some() {
        return Err(not_allowed(format!("`{subtype}` with a request_id of its own")));
    }
    if subtype == "apply_flag_settings" {
        let Some(settings) = request.get("settings").and_then(Value::as_object) else {
            return Err(not_allowed("`apply_flag_settings` without its settings"));
        };
        if let Some(key) = settings.keys().find(|k| !FLAG_KEYS.contains(&k.as_str())) {
            return Err(not_allowed(format!("`apply_flag_settings` with `{key}`")));
        }
    }
    Ok(allowed)
}

type Done = Box<dyn FnOnce(Outcome) + Send>;

/// A host's requests written and not yet answered, by `request_id`. Each callback runs after the mutex is let go,
/// so it may register another request; it never takes the pool or translator lock.
#[derive(Clone, Default)]
pub struct Waiters(Arc<Mutex<HashMap<String, Done>>>);

impl Waiters {
    pub fn register(&self, id: &str, done: impl FnOnce(Outcome) + Send + 'static) {
        if let Ok(mut w) = self.0.lock() {
            w.insert(id.to_string(), Box::new(done));
        }
    }

    /// False when nobody waits on `id`: a late answer, one for a request another host made, or an echo.
    pub fn settle(&self, id: &str, outcome: Outcome) -> bool {
        let done = self.0.lock().ok().and_then(|mut w| w.remove(id));
        done.map(|d| d(outcome)).is_some()
    }

    /// Drops the waiter for `id` without calling it; true when there was one.
    pub fn forget(&self, id: &str) -> bool {
        self.0.lock().ok().and_then(|mut w| w.remove(id)).is_some()
    }

    /// The process went: every request still waiting is `exited`.
    pub fn fail_all(&self) {
        let all: Vec<Done> = self.0.lock().map(|mut w| w.drain().map(|(_, d)| d).collect()).unwrap_or_default();
        for d in all {
            d(Err(ControlError::exited()));
        }
    }

    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.0.lock().map(|w| w.len()).unwrap_or_default()
    }
}

/// How long a request past its deadline still waits when `withdraw` found its answer already being settled.
const SETTLING: Duration = Duration::from_secs(1);

/// Waits up to `deadline` for `rx`, off the async runtime; on the deadline calls `withdraw` and returns `timeout`,
/// unless `withdraw` says the answer got there first. The wait starts when called, so several run at once.
pub fn await_outcome(
    rx: Receiver<Outcome>,
    deadline: Duration,
    withdraw: impl FnOnce() -> bool + Send + 'static,
) -> impl Future<Output = Outcome> {
    let waited = tauri::async_runtime::spawn_blocking(move || match rx.recv_timeout(deadline) {
        Ok(outcome) => outcome,
        Err(RecvTimeoutError::Timeout) => {
            if withdraw() {
                return Err(ControlError::timeout(deadline));
            }
            rx.recv_timeout(SETTLING).unwrap_or_else(|_| Err(ControlError::timeout(deadline)))
        }
        Err(RecvTimeoutError::Disconnected) => Err(ControlError::failed("the request's waiter was dropped")),
    });
    async move { waited.await.unwrap_or_else(|e| Err(ControlError::failed(e))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;

    #[test]
    fn check_passes_each_row() {
        for a in ALLOWED {
            let mut request = json!({ "subtype": a.subtype });
            if a.subtype == "apply_flag_settings" {
                request["settings"] = json!({ "effortLevel": "low", "fastMode": true });
            }
            assert_eq!(check(&request).map(|r| r.subtype), Ok(a.subtype), "{request}");
            assert_eq!(a.deadline, Duration::from_secs(10));
        }
    }

    #[test]
    fn check_refuses_what_ccm_does_not_send() {
        for subtype in ["initialize", "interrupt", "background_tasks", "set_permission_mode", "no_such_thing"] {
            let e = check(&json!({ "subtype": subtype })).unwrap_err();
            assert_eq!((e.kind, e.message.as_str()), (ErrorKind::NotAllowed, format!("ccm doesn't send `{subtype}`.").as_str()));
        }
        let refused = [
            json!({ "subtype": "get_usage", "request_id": "mine" }),
            json!({ "subtype": "apply_flag_settings", "settings": { "permissions": { "allow": ["Bash"] } } }),
            json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": "low", "hooks": {} } }),
            json!({ "subtype": "apply_flag_settings" }),
            json!({ "model": "sonnet" }),
            json!("get_usage"),
        ];
        for r in &refused {
            assert_eq!(check(r).map_err(|e| e.kind), Err(ErrorKind::NotAllowed), "{r}");
        }
        assert!(check(&refused[1]).unwrap_err().message.contains("`permissions`"));
    }

    #[test]
    fn the_error_serializes_as_the_frontend_reads_it() {
        assert_eq!(
            serde_json::to_value(ControlError::refused("Model 'x' not found".into(), Some("not_found".into()))).unwrap(),
            json!({ "kind": "refused", "message": "Model 'x' not found", "code": "not_found" })
        );
        assert_eq!(serde_json::to_value(ControlError::no_host()).unwrap()["code"], Value::Null);
        assert_eq!(ControlError::timeout(Duration::from_secs(10)).message, "Claude didn't answer in 10 seconds.");
        assert_eq!(ControlError::timeout(Duration::from_millis(50)).message, "Claude didn't answer in 0.05 seconds.");
    }

    fn into(tx: std::sync::mpsc::Sender<(String, Outcome)>, id: &str) -> impl FnOnce(Outcome) + Send + 'static {
        let id = id.to_string();
        move |o| drop(tx.send((id, o)))
    }

    #[test]
    fn waiters_settle_out_of_order_by_id() {
        let w = Waiters::default();
        let (tx, rx) = channel();
        for id in ["a", "b", "c"] {
            w.register(id, into(tx.clone(), id));
        }
        assert!(w.settle("c", Ok(json!(3))));
        assert!(w.settle("a", Ok(Value::Null)));
        assert!(w.settle("b", Err(ControlError::refused("no".into(), None))));
        let got: Vec<(String, Outcome)> = rx.try_iter().collect();
        assert_eq!(got[0], ("c".into(), Ok(json!(3))));
        assert_eq!(got[1], ("a".into(), Ok(Value::Null)));
        assert_eq!(got[2].0, "b");
        assert!(!w.settle("a", Ok(json!(1))), "settled once");
        assert!(!w.settle("claude-echo", Ok(json!(1))), "nobody waits on an id ccm never wrote");
    }

    #[test]
    fn a_late_answer_after_forget_is_dropped() {
        let w = Waiters::default();
        let called = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&called);
        w.register("x", move |_| {
            c.fetch_add(1, Ordering::SeqCst);
        });
        assert!(w.forget("x"));
        assert!(!w.forget("x"));
        assert!(!w.settle("x", Ok(Value::Null)));
        assert_eq!(called.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn fail_all_reaches_each_waiter() {
        let w = Waiters::default();
        let (tx, rx) = channel();
        for id in ["a", "b"] {
            w.register(id, into(tx.clone(), id));
        }
        w.fail_all();
        let mut got: Vec<(String, Outcome)> = rx.try_iter().collect();
        got.sort_by(|x, y| x.0.cmp(&y.0));
        assert_eq!(got, [("a".into(), Err(ControlError::exited())), ("b".into(), Err(ControlError::exited()))]);
        assert_eq!(w.pending(), 0);
    }

    #[test]
    fn a_callback_may_register_another_request() {
        let w = Waiters::default();
        let (tx, rx) = channel();
        let again = w.clone();
        w.register("first", move |_| again.register("second", into(tx, "second")));
        assert!(w.settle("first", Ok(Value::Null)), "no deadlock on the waiters' own mutex");
        assert!(w.settle("second", Ok(json!(2))));
        assert_eq!(rx.try_recv().unwrap(), ("second".into(), Ok(json!(2))));
        let chained = w.clone();
        w.register("x", move |_| chained.register("y", |_| {}));
        w.fail_all();
        assert_eq!(w.pending(), 1, "fail_all lets go of the mutex before calling");
    }

    #[test]
    fn await_outcome_times_out_and_withdraws_once() {
        let (_tx, rx) = channel::<Outcome>();
        let withdrawn = Arc::new(AtomicUsize::new(0));
        let w = Arc::clone(&withdrawn);
        let deadline = Duration::from_millis(50);
        let started = std::time::Instant::now();
        let got = tauri::async_runtime::block_on(await_outcome(rx, deadline, move || {
            w.fetch_add(1, Ordering::SeqCst);
            true
        }));
        assert_eq!(got, Err(ControlError::timeout(deadline)));
        assert!(started.elapsed() >= deadline);
        assert_eq!(withdrawn.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn await_outcome_returns_the_answer_without_withdrawing() {
        let (tx, rx) = channel::<Outcome>();
        tx.send(Ok(json!({ "model": "sonnet" }))).unwrap();
        let got = tauri::async_runtime::block_on(await_outcome(rx, Duration::from_secs(5), || panic!("withdrawn")));
        assert_eq!(got, Ok(json!({ "model": "sonnet" })));
        let (tx, rx) = channel::<Outcome>();
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            tx.send(Ok(json!("late"))).unwrap();
        });
        let got = tauri::async_runtime::block_on(await_outcome(rx, Duration::from_millis(50), || false));
        assert_eq!(got, Ok(json!("late")), "an answer that beat the withdrawal is the outcome, not a timeout");
        late.join().unwrap();
        let (tx, rx) = channel::<Outcome>();
        drop(tx);
        let got = tauri::async_runtime::block_on(await_outcome(rx, Duration::from_secs(5), || panic!("withdrawn")));
        assert_eq!(got.unwrap_err().kind, ErrorKind::Failed);
    }

    #[test]
    fn waits_started_together_run_to_their_own_deadlines_at_once() {
        let (_a, ra) = channel::<Outcome>();
        let (_b, rb) = channel::<Outcome>();
        let started = std::time::Instant::now();
        let first = await_outcome(ra, Duration::from_millis(300), || true);
        let second = await_outcome(rb, Duration::from_millis(300), || true);
        tauri::async_runtime::block_on(async {
            first.await.unwrap_err();
            second.await.unwrap_err();
        });
        assert!(started.elapsed() < Duration::from_millis(550), "waited one after the other: {:?}", started.elapsed());
    }
}
