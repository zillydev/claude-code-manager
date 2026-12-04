//! L2 against the real CLIs, opt in: `RealBackend` over the agents' lanes (`scripts/real-claude.sh`, `scripts/real-agy.sh`)
//! runs the installed `claude` and `agy` through Commands only and waits on its Events. Every test is `#[ignore]`d, so
//! `cargo test -p ccm-core` never spends a model turn; `client/scripts/real-lane-tests.sh` (`make smoke-real-core`)
//! claims both lanes, scrubs the environment and runs them with `--ignored --test-threads=1`, and every rig refuses to
//! start unless `ccm_core::real::lanes::claimed` agrees.

#![deny(clippy::unwrap_used, clippy::expect_used)]

mod handshake;
mod rig;
mod scenarios;

use ccm_domain::Provider;

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn claude_creates_a_session_whose_file_reconciles_with_the_stream() {
    scenarios::create(Provider::Claude);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn agy_creates_a_session_whose_file_reconciles_with_the_stream() {
    scenarios::create(Provider::Agy);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn claude_stops_a_streaming_turn_and_keeps_its_host() {
    scenarios::interrupt(Provider::Claude);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn agy_stops_a_streaming_turn_and_keeps_its_host() {
    scenarios::interrupt(Provider::Agy);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn claude_resumes_a_closed_session_in_a_new_host() {
    scenarios::resume(Provider::Claude);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn agy_resumes_a_closed_session_in_a_new_host() {
    scenarios::resume(Provider::Agy);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn claude_quit_mid_turn_leaves_no_process() {
    scenarios::quit_mid_turn(Provider::Claude);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn agy_quit_mid_turn_leaves_no_process() {
    scenarios::quit_mid_turn(Provider::Agy);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn claude_stop_before_initialize_cancels_the_unread_prompt() {
    handshake::stop_before_live(Provider::Claude);
}

#[test]
#[ignore = "spends real model turns on the lanes: client/scripts/real-lane-tests.sh"]
fn agy_stop_before_session_open_cancels_the_held_prompt() {
    handshake::stop_before_live(Provider::Agy);
}
