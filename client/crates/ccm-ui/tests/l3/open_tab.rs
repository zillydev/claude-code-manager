//! The Open tab (⌘4) over live fake hosts: a card for each CLI with its provider, name, project and whose window it
//! runs in, a running dot only while it runs a turn; a card's press shows the session here or in the window that owns
//! it, ✕ ends an idle host at once and asks first for a busy one, and Close idle never ends a host that runs a turn or
//! waits for an answer.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::SESSION_IDS;
use ccm_domain::backend::chat::{ChatCommand, HostPhase};
use ccm_domain::{Command, SessionId};
use ccm_ui::State;
use rune::Runtime;

use crate::support::{click, cmd, data, elements, frames, runtime, runtime_on, second_window, sent, sid, start_host};

/// The sessions `rt` lists, in order.
fn ids(rt: &Runtime<State>) -> Vec<SessionId> {
    rt.state.rows().iter().map(|r| r.id.clone()).collect()
}

/// Every `ChatCommand::Close` sent, with its session.
fn closes(backend: &FakeBackend) -> Vec<(String, bool)> {
    sent(backend, |c| match c {
        Command::Chat { session, command: ChatCommand::Close { force }, .. } => Some((session.to_string(), force)),
        _ => None,
    })
}

#[test]
fn each_live_host_shows_its_provider_name_window_and_a_dot_only_while_it_runs() {
    for (scenario, provider, name, running) in [
        ("claude-streaming", "claude", "Explain the tail follower", true),
        ("agy-streaming", "agy", "Read the steps table", true),
        ("claude-question", "claude", "Choose the storage", false),
    ] {
        let mut rt = runtime(scenario);
        cmd(&mut rt, '4');
        let host = format!("host:{}", ids(&rt)[0]);
        let tree = elements(&rt);
        assert_eq!(tree.text("open-total"), Some("1 open"), "{scenario}");
        assert_eq!(tree.label_in(&host, "provider"), Some(provider), "{scenario}");
        assert_eq!(tree.text_in(&host, "name"), Some(name), "{scenario}");
        assert_eq!(tree.text_in(&host, "window"), Some("· this window"), "{scenario}");
        assert_eq!(tree.label_in(&host, "status"), running.then_some("running"), "{scenario}: a dot only while a turn runs");
        assert!(!tree.has("group-here") && !tree.has("group-others"), "{scenario}: one window's cards need no caption");
        let close_idle = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("close-idle"));
        assert!(close_idle.is_some_and(|e| !e.focusable), "{scenario}: no idle host, so Close idle is disabled");
    }
}

#[test]
fn no_host_says_so() {
    let mut rt = runtime("idle");
    cmd(&mut rt, '4');
    let tree = elements(&rt);
    assert_eq!(tree.text("hosts-empty"), Some("No CLI runs in any window."));
    assert_eq!(tree.text("open-total"), Some("0 open"));
    assert_eq!(tree.label("open-head"), Some("0 open, 1 window"));
}

#[test]
fn close_idle_ends_the_idle_host_and_never_the_one_waiting_for_an_answer() {
    let mut merged = data("claude-question");
    let idle = data("idle");
    merged.rows.extend(idle.rows);
    merged.transcripts.extend(idle.transcripts);
    let backend = Arc::new(FakeBackend::from_data(merged));
    let mut rt = runtime_on(Arc::clone(&backend));
    let asking = ids(&rt)[0].clone();
    let quiet = sid(SESSION_IDS[0]);
    start_host(&backend, &quiet, rt.state.key());
    rt.frame(0.0);
    cmd(&mut rt, '4');
    assert_eq!(elements(&rt).texts_under("close-idle"), ["Close idle"]);
    click(&mut rt, "close-idle");
    assert_eq!(closes(&backend), [(quiet.to_string(), false)], "only the idle host was asked to close");
    rt.frame(0.0);
    let waiting = rt.state.activity(&asking).map(|a| (a.phase, a.state));
    assert_eq!(waiting, Some((HostPhase::Live, ccm_domain::SessionState::AwaitingInput)), "the question still waits");
    assert!(elements(&rt).has(&format!("host:{asking}")));
}

#[test]
fn closing_a_busy_host_asks_first_and_close_anyway_forces_it() {
    for (scenario, doing) in [("busy", "running"), ("claude-question", "waiting for you")] {
        let backend = Arc::new(FakeBackend::scenario(scenario).unwrap_or_else(|| panic!("scenario")));
        let mut rt = runtime_on(Arc::clone(&backend));
        let Some(busy) = rt.state.data().activity.first().map(|a| a.session.clone()) else { panic!("{scenario} runs a host") };
        cmd(&mut rt, '4');
        click(&mut rt, &format!("host:{busy}/close"));
        let tree = elements(&rt);
        assert_eq!(tree.text("guard-title"), Some("End this session's CLI?"), "{scenario}");
        assert_eq!(tree.text_in(&format!("blocked:{busy}"), "doing"), Some(doing), "{scenario}");
        assert!(closes(&backend).is_empty(), "{scenario}: nothing closes before the user confirms");
        click(&mut rt, "guard-confirm");
        assert_eq!(closes(&backend), [(busy.to_string(), true)], "{scenario}");
    }
}

#[test]
fn a_card_names_its_project_opens_here_and_lists_running_ones_first() {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let mut rt = runtime_on(Arc::clone(&backend));
    cmd(&mut rt, '4');
    let tree = elements(&rt);
    let mut hosts: Vec<(f64, String)> =
        tree.0.iter().filter(|e| !e.exiting).filter_map(|e| Some((e.top, e.key.as_deref()?.strip_prefix("host:")?.to_owned()))).collect();
    hosts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let running: Vec<bool> = hosts.iter().map(|(_, id)| tree.label_in(&format!("host:{id}"), "status") == Some("running")).collect();
    let first_idle = running.iter().position(|r| !r).unwrap_or(running.len());
    assert!(running[first_idle..].iter().all(|r| !r), "{running:?}");
    assert!(first_idle > 0 && first_idle < running.len(), "both kinds show: {running:?}");
    let (_, id) = &hosts[0];
    let row = rt.state.data().row(&sid(id)).cloned().unwrap_or_else(|| panic!("{id} is listed"));
    assert_eq!(tree.text_in(&format!("host:{id}"), "project"), Some(row.project.as_str()));
    assert!(!tree.has("window-key") && !tree.has("window-number") && !tree.has("window-keys"), "no window internals");
    click(&mut rt, &format!("host:{id}/name"));
    assert_eq!(rt.state.active_id(), Some(&row.id), "a press on the card opens its session here");
}

#[test]
fn closing_an_idle_host_ends_it_at_once() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let quiet = sid(SESSION_IDS[1]);
    start_host(&backend, &quiet, rt.state.key());
    rt.frame(0.0);
    cmd(&mut rt, '4');
    click(&mut rt, &format!("host:{quiet}/close"));
    assert_eq!(closes(&backend), [(quiet.to_string(), false)]);
    assert!(!elements(&rt).has("guard"));
}

#[test]
fn a_card_shows_its_session_in_the_window_that_owns_its_host_and_brings_it_forward() {
    let backend = Arc::new(FakeBackend::new());
    let mut main = runtime_on(Arc::clone(&backend));
    let (key, mut other) = second_window(&main, None);
    let (theirs, ours) = (sid(SESSION_IDS[1]), sid(SESSION_IDS[2]));
    start_host(&backend, &theirs, &key);
    start_host(&backend, &ours, main.state.key());
    frames(&mut [&mut main, &mut other]);
    cmd(&mut main, '4');
    let tree = elements(&main);
    assert_eq!(tree.label("open-head"), Some("2 open, 2 windows"));
    assert_eq!(tree.text("group-here"), Some("THIS WINDOW"));
    assert_eq!(tree.text("group-others"), Some("OTHER WINDOWS"));
    assert_eq!(tree.text_in(&format!("host:{ours}"), "window"), Some("· this window"));
    assert_eq!(tree.text_in(&format!("host:{theirs}"), "window"), Some("· other window"));
    let top = |id: &SessionId| tree.0.iter().find(|e| e.key.as_deref() == Some(&format!("host:{id}"))).map(|e| e.top);
    assert!(top(&ours) < top(&theirs), "this window's card comes first");
    click(&mut main, &format!("host:{theirs}"));
    other.frame(0.0);
    assert_eq!(other.state.active_id(), Some(&theirs), "the owning window shows it");
    assert_eq!(main.state.shared().focus_asked(), Some(key), "and is asked to come forward");
    assert_eq!(main.state.active_id(), None);
    click(&mut main, &format!("host:{ours}"));
    assert_eq!(main.state.active_id(), Some(&ours), "a host this window owns shows here");
}
