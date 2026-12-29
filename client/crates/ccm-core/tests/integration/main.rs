//! `ccm-core` against the real CLIs, opt in: `RealBackend` over a sandbox of the test's own (`live_sandbox`) runs the installed
//! `claude`, `agy`, `codex` and `opencode` through Commands only and waits on its Events. Every test is `#[ignore]`d, so `cargo
//! test -p ccm-core` never spends a model turn; `client/scripts/live-tests.sh` (`make test-client-live`) scrubs the environment,
//! hands down the sign-ins and runs them with `--ignored`, in parallel, and every rig refuses to start without them. Each
//! test is declared with `live!`, whose name starts with its CLI's, so it prints the `ccm-live-test:` line the runner
//! counts each CLI's run and skipped tests by.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod background;
mod codex;
mod fork;
mod handshake;
mod interrupt;
mod levels;
#[path = "../shared/live_sandbox.rs"]
mod live_sandbox;
mod opencode;
mod permissions;
mod probe;
mod retitle;
mod rig;
mod scenarios;
mod steer;
mod stream;
mod tail;
mod title;
mod turns;
mod ultracode;
mod unborn;
mod usage;

use ccm_domain::Provider;
/// What `live_sandbox` runs OpenCode with.
use claude_code_manager_core::store::opencode::testkit as opencode_kit;

/// `name`'s CLI: the provider its name starts with.
fn provider_of(name: &str) -> Provider {
    let named = Provider::ALL.into_iter().find(|p| name.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with('_')));
    named.unwrap_or_else(|| panic!("{name}: start a live test's name with its CLI's (claude_, agy_, codex_ or opencode_)"))
}

/// Each `name => body;` an `#[ignore]`d test that runs `body` through `live_sandbox::tally` for `name`'s CLI.
macro_rules! live {
    ($($name:ident => $body:expr;)*) => {$(
        #[test]
        #[ignore = "real model turns: make test-client-live"]
        fn $name() {
            let name = stringify!($name);
            live_sandbox::tally(provider_of(name), name, || $body);
        }
    )*};
}

live! {
    claude_creates_a_session_whose_file_reconciles_with_the_stream => scenarios::create(Provider::Claude);
    claude_runs_a_new_session_once_set_provider_names_it => unborn::chosen_at_send(Provider::Claude);
    agy_runs_a_new_session_once_set_provider_names_it => unborn::chosen_at_send(Provider::Agy);
    codex_runs_a_new_session_once_set_provider_names_it => unborn::chosen_at_send(Provider::Codex);
    codex_names_a_new_session_through_claude_without_the_user => codex::auto_titled();
    codex_runs_the_picked_model_at_ultra => codex::model_and_effort("ultra");
    codex_runs_the_picked_model_at_persistent => codex::model_and_effort("persistent");
    codex_answers_an_approval_from_its_card => codex::approval_answered();
    codex_queues_and_steers_prompts_sent_mid_turn => codex::queue_and_steer();
    codex_interrupts_a_turn_and_runs_ahead_of_its_queue => interrupt::codex();
    claude_interrupts_a_turn_runs_ahead_of_the_queue_and_never_loses_a_taken_steer => interrupt::claude();
    codex_forks_a_finished_reply_and_archives_its_parent => codex::fork_and_archive();
    claude_forks_a_slash_command_whole_and_resumes_the_fork => fork::at_a_command();
    claude_titles_a_new_session_while_its_first_turn_runs => title::titled_while_the_first_turn_runs();
    claude_regenerates_a_sessions_title_with_no_host_and_no_file => retitle::regenerated_by_a_hostless_claude();
    agy_draws_a_reply_once_while_it_streams => stream::agy_reply_draws_once_while_it_streams();
    agy_steers_a_streaming_reply_below_the_rest_of_it => steer::while_streaming();
    agy_steers_a_running_tool_and_answers_after_it => steer::during_a_tool();
    agy_creates_a_session_whose_file_reconciles_with_the_stream => scenarios::create(Provider::Agy);
    claude_stops_a_streaming_turn_and_keeps_its_host => scenarios::interrupt(Provider::Claude);
    agy_stops_a_streaming_turn_and_keeps_its_host => scenarios::interrupt(Provider::Agy);
    claude_resumes_a_closed_session_in_a_new_host => scenarios::resume(Provider::Claude);
    agy_resumes_a_closed_session_in_a_new_host => scenarios::resume(Provider::Agy);
    claude_quit_mid_turn_leaves_no_process => scenarios::quit_mid_turn(Provider::Claude);
    agy_quit_mid_turn_leaves_no_process => scenarios::quit_mid_turn(Provider::Agy);
    claude_stop_before_initialize_cancels_the_unread_prompt => handshake::stop_before_live(Provider::Claude);
    agy_stop_before_session_open_cancels_the_held_prompt => handshake::stop_before_live(Provider::Agy);
    claude_lists_its_models_before_a_new_sessions_first_send => probe::cold_models(Provider::Claude);
    agy_lists_its_models_before_a_new_sessions_first_send => probe::cold_models(Provider::Agy);
    codex_lists_its_models_before_a_new_sessions_first_send => probe::cold_models(Provider::Codex);
    claude_reports_its_account_limits_with_no_host => usage::limits(Provider::Claude);
    agy_reports_its_account_limits_with_no_host => usage::limits(Provider::Agy);
    codex_reports_its_account_limits_with_no_host => usage::limits(Provider::Codex);
    agy_applies_a_collapsed_model_and_its_effort => levels::collapsed_model_and_effort();
    claude_turns_ultracode_on_and_off_with_no_model_turn => ultracode::round_trip();
    claude_streams_a_thinking_summary_at_the_chosen_effort => turns::thinking_at_effort();
    claude_runs_a_bash_call_live_and_keeps_it_once_settled => turns::shell_tool_call(Provider::Claude);
    claude_asks_a_protected_removal_on_its_card => permissions::protected_removal_waits_on_its_card();
    claude_grants_a_protected_removal_when_skipping_protected_prompts => permissions::protected_removal_granted_when_skipping();
    agy_runs_a_run_command_call_live_and_keeps_it_once_settled => turns::shell_tool_call(Provider::Agy);
    claude_background_sleep_keeps_the_session_running_past_idle => background::keeps_running_past_idle();
    claude_quit_mid_background_sleep_reaps_the_sleep => background::quit_reaps_a_sleeping_grandchild();
    agy_print_session_wakes_its_tail_mid_turn => tail::print_session_wakes_its_tail_mid_turn();
    opencode_creates_a_session_whose_rows_reconcile_with_the_stream => scenarios::create(Provider::OpenCode);
    opencode_runs_a_new_session_once_set_provider_names_it => unborn::chosen_at_send(Provider::OpenCode);
    opencode_stops_a_streaming_turn_and_keeps_its_host => scenarios::interrupt(Provider::OpenCode);
    opencode_resumes_a_closed_session_in_a_new_host => scenarios::resume(Provider::OpenCode);
    opencode_lists_its_models_before_a_new_sessions_first_send => probe::cold_models(Provider::OpenCode);
    opencode_runs_a_shell_call_live_and_keeps_it_once_settled => turns::shell_tool_call(Provider::OpenCode);
    opencode_answers_permissions_and_a_question_from_their_cards => opencode::cards_and_a_question();
    opencode_steers_queues_and_sends_now => opencode::steers_queues_and_sends_now();
    opencode_shows_and_shares_a_terminals_turn => opencode::a_terminals_prompts();
    opencode_goes_on_after_its_service_is_killed => opencode::goes_on_after_a_crash();
    opencode_keeps_a_stop_over_its_services_end => opencode::a_stop_outlives_a_crash();
    opencode_leaves_a_stopped_service_until_a_send => opencode::a_stopped_service_waits_for_a_send();
    opencode_stays_out_of_another_programs_turn => opencode::stays_out_of_another_programs_turn();
    opencode_hears_all_of_a_turn_over_dropped_connections => opencode::a_dropped_connection_changes_nothing();
    opencode_forks_a_finished_reply_and_archives_its_parent => opencode::forks_and_archives();
    opencode_starts_over_a_dead_services_state_file => opencode::starts_over_a_dead_services_state_file();
    opencode_runs_the_picked_model_and_refuses_an_unlisted_one => opencode::only_listed_picks_are_sent();
    opencode_close_mid_turn_leaves_nothing_of_ours => opencode::a_close_leaves_nothing_of_ours();
    opencode_is_not_started_from_a_sandbox => opencode::refused_in_a_sandbox("opencode_is_not_started_from_a_sandbox");
    opencode_stores_sessions_in_the_tables_the_testkit_writes => opencode::stores_in_the_tables_the_testkit_writes();
}

/// The one test that signs OpenCode in, so the only one of its that a run can miss.
#[test]
#[ignore = "a real model turn: make test-client-live, with CCM_LIVE_OPENCODE_KEY set"]
fn opencode_answers_on_a_real_model() {
    let (provider, name) = (Provider::OpenCode, "opencode_answers_on_a_real_model");
    match std::env::var("CCM_LIVE_OPENCODE_KEY") {
        Ok(key) if !key.is_empty() => drop(live_sandbox::tally(provider, name, || opencode::answers_on_a_real_model(&key))),
        _ => live_sandbox::skipped(provider, name, "CCM_LIVE_OPENCODE_KEY holds no key of OpenCode's own vendor (opencode.ai/auth)"),
    }
}
