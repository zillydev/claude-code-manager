//! `ccm-core` against the real CLIs, opt in: `RealBackend` over a sandbox of the test's own (`live_sandbox`) runs the installed
//! `claude`, `agy` and `codex` through Commands only and waits on its Events. Every test is `#[ignore]`d, so `cargo test -p
//! ccm-core` never spends a model turn; `client/scripts/live-tests.sh` (`make test-client-live`) scrubs the environment,
//! hands down the sign-ins and runs them with `--ignored`, in parallel, and every rig refuses to start without them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod background;
mod codex;
mod handshake;
mod levels;
#[path = "../shared/live_sandbox.rs"]
mod live_sandbox;
mod probe;
mod retitle;
mod rig;
mod scenarios;
mod stream;
mod tail;
mod title;
mod turns;
mod ultracode;
mod unborn;

use ccm_domain::Provider;

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_creates_a_session_whose_file_reconciles_with_the_stream() {
    scenarios::create(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_runs_a_new_session_once_set_provider_names_it() {
    unborn::chosen_at_send(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_runs_a_new_session_once_set_provider_names_it() {
    unborn::chosen_at_send(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn codex_runs_a_new_session_once_set_provider_names_it() {
    if codex::ready("codex_runs_a_new_session_once_set_provider_names_it") {
        unborn::chosen_at_send(Provider::Codex);
    }
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn codex_names_a_new_session_through_claude_without_the_user() {
    if codex::ready("codex_names_a_new_session_through_claude_without_the_user") {
        codex::auto_titled();
    }
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn codex_runs_the_picked_model_at_ultra() {
    if codex::ready("codex_runs_the_picked_model_at_ultra") {
        codex::model_and_effort();
    }
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn codex_answers_an_approval_from_its_card() {
    if codex::ready("codex_answers_an_approval_from_its_card") {
        codex::approval_answered();
    }
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn codex_queues_and_steers_prompts_sent_mid_turn() {
    if codex::ready("codex_queues_and_steers_prompts_sent_mid_turn") {
        codex::queue_and_steer();
    }
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn codex_forks_a_finished_reply_and_archives_its_parent() {
    if codex::ready("codex_forks_a_finished_reply_and_archives_its_parent") {
        codex::fork_and_archive();
    }
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_titles_a_new_session_while_its_first_turn_runs() {
    title::titled_while_the_first_turn_runs();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_regenerates_a_sessions_title_with_no_host_and_no_file() {
    retitle::regenerated_by_a_hostless_claude();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_draws_a_reply_once_while_it_streams() {
    stream::agy_reply_draws_once_while_it_streams();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_creates_a_session_whose_file_reconciles_with_the_stream() {
    scenarios::create(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_stops_a_streaming_turn_and_keeps_its_host() {
    scenarios::interrupt(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_stops_a_streaming_turn_and_keeps_its_host() {
    scenarios::interrupt(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_resumes_a_closed_session_in_a_new_host() {
    scenarios::resume(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_resumes_a_closed_session_in_a_new_host() {
    scenarios::resume(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_quit_mid_turn_leaves_no_process() {
    scenarios::quit_mid_turn(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_quit_mid_turn_leaves_no_process() {
    scenarios::quit_mid_turn(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_stop_before_initialize_cancels_the_unread_prompt() {
    handshake::stop_before_live(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_stop_before_session_open_cancels_the_held_prompt() {
    handshake::stop_before_live(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_lists_its_models_before_a_new_sessions_first_send() {
    probe::cold_models(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_lists_its_models_before_a_new_sessions_first_send() {
    probe::cold_models(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn codex_lists_its_models_before_a_new_sessions_first_send() {
    if codex::ready("codex_lists_its_models_before_a_new_sessions_first_send") {
        probe::cold_models(Provider::Codex);
    }
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_applies_a_collapsed_model_and_its_effort() {
    levels::collapsed_model_and_effort();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_turns_ultracode_on_and_off_with_no_model_turn() {
    ultracode::round_trip();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_streams_a_thinking_summary_at_the_chosen_effort() {
    turns::thinking_at_effort();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_runs_a_bash_call_live_and_keeps_it_once_settled() {
    turns::shell_tool_call(Provider::Claude);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_runs_a_run_command_call_live_and_keeps_it_once_settled() {
    turns::shell_tool_call(Provider::Agy);
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_background_sleep_keeps_the_session_running_past_idle() {
    background::keeps_running_past_idle();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn claude_quit_mid_background_sleep_reaps_the_sleep() {
    background::quit_reaps_a_sleeping_grandchild();
}

#[test]
#[ignore = "real model turns: make test-client-live"]
fn agy_print_session_wakes_its_tail_mid_turn() {
    tail::print_session_wakes_its_tail_mid_turn();
}
