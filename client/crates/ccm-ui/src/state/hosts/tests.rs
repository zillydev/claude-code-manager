//! Which hosts Close idle ends and which the Open tab lists.

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::HostPhase;
use ccm_domain::{SessionId, SessionState};

use super::{idle_hosts, is_live};

fn host(id: &str, state: SessionState, phase: HostPhase) -> SessionActivity {
    let session = SessionId::new(id).unwrap_or_else(|e| panic!("{e}"));
    SessionActivity { waiting_since_ms: None, session, state, phase, window: Some("main#1".into()) }
}

#[test]
fn close_idle_ends_only_live_idle_hosts_never_a_busy_or_waiting_one() {
    let hosts = [
        host("idle", SessionState::Idle, HostPhase::Live),
        host("running", SessionState::Running, HostPhase::Live),
        host("asking", SessionState::AwaitingInput, HostPhase::Live),
        host("starting", SessionState::Idle, HostPhase::Starting),
        host("closing", SessionState::Idle, HostPhase::Closing),
        host("gone", SessionState::Idle, HostPhase::Exited),
        host("idle-too", SessionState::Idle, HostPhase::Live),
    ];
    let ended: Vec<String> = idle_hosts(&hosts).iter().map(ToString::to_string).collect();
    assert_eq!(ended, ["idle", "idle-too"]);
}

#[test]
fn the_open_tab_lists_starting_live_and_closing_hosts() {
    let listed: Vec<bool> = [HostPhase::None, HostPhase::Starting, HostPhase::Live, HostPhase::Closing, HostPhase::Exited]
        .map(|p| is_live(&host("s", SessionState::Idle, p)))
        .into();
    assert_eq!(listed, [false, true, true, true, false]);
}
