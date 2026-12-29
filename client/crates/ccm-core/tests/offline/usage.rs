//! Each provider's usage fetch over what its CLI said (`claude` 2.1.347's `get_usage`, `agy` 1.5.31's `usage --json`,
//! `codex app-server` 0.177.4's `account/rateLimits/read`): the plan and every limit as `% used` with its reset, each
//! way it fails as the words the row shows, a missing program left out, and Codex's rolling notification as a partial.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ccm_core::codex::Translator;
use ccm_core::driver::{DriverSpec, UsageFailure};
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::usage::{HOUR_MS, Meter, UsageBucket, UsageSnapshot, WEEK_MS, rfc3339_ms};
use serde_json::{Value, json};

use crate::NEVER;
use crate::cli::{claude_trace, codex_kept, codex_replay, codex_trace, edited, fifo, path, replay, script};

/// A stand-in body playing `agy usage --json` as agy 1.5.31 printed it, one line.
pub fn agy_usage() -> String {
    format!("exec '{}' '{}' \"$@\"", replay(), crate::cli::agy_trace("usage-1.5.31"))
}

fn spec(dir: &Path, program: PathBuf) -> DriverSpec {
    DriverSpec {
        session: crate::sid("usage"),
        cwd: dir.to_path_buf(),
        moved: false,
        resume: false,
        program,
        program_args: Vec::new(),
        env: vec![("CODEX_HOME".into(), dir.join("codex").display().to_string())],
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: None,
        fast: None,
        title: None,
        permissions: Default::default(),
        start_service: false,
        returned: Vec::new(),
    }
}

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"))
}

fn rows(s: &UsageSnapshot) -> Vec<(&str, &str, u8)> {
    s.buckets.iter().map(|b| (b.id.as_str(), b.label.as_str(), b.used_percent)).collect()
}

fn spans(s: &UsageSnapshot) -> Vec<Option<i64>> {
    s.buckets.iter().map(|b| b.window_ms).collect()
}

const FIVE_HOURS: Option<i64> = Some(5 * HOUR_MS);
const WEEK: Option<i64> = Some(WEEK_MS);

fn failed(why: &str) -> Result<UsageSnapshot, UsageFailure> {
    Err(UsageFailure::Failed(why.to_owned()))
}

fn no_limits(why: &str) -> Result<UsageSnapshot, UsageFailure> {
    Err(UsageFailure::NoLimits(why.to_owned()))
}

#[test]
fn claude_names_its_plan_and_each_limit_from_get_usage() {
    let dir = dir();
    let claude = script(&dir.path().join("claude"), &format!("exec '{}' '{}' \"$@\"", replay(), claude_trace("get-usage")));
    let got = ccm_core::claude::usage(&spec(dir.path(), claude), NEVER).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan.as_deref(), Some("Claude Ultra"));
    assert_eq!(rows(&got), [("weekly_all", "Weekly · All models", 28), ("weekly_scoped:fable", "Weekly · Fable", 29)]);
    assert_eq!(spans(&got), [WEEK, WEEK]);
    assert_eq!(got.buckets[0].resets_at_ms, rfc3339_ms("2026-12-23T13:00:00+00:00"));
    assert_eq!(got.meter, Meter { warning: 75, critical: 90 });

    // Without `account.subscriptionType` in `initialize`, the plan falls back to `get_usage`'s `subscription_type`.
    let no_init_plan =
        edited(&claude_trace("get-usage"), &[(r#"\"subscriptionType\":\"Claude Ultra\","#, "")], &dir.path().join("fallback.jsonl"));
    let fallback = script(&dir.path().join("fallback"), &format!("exec '{}' '{no_init_plan}' \"$@\"", replay()));
    let got = ccm_core::claude::usage(&spec(dir.path(), fallback), NEVER).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan.as_deref(), Some("Max"));

    let signed_out = script(&dir.path().join("out"), &format!("exec '{}' '{}' \"$@\"", replay(), claude_trace("get-usage-signed-out")));
    assert_eq!(ccm_core::claude::usage(&spec(dir.path(), signed_out), NEVER), no_limits("Not signed in — run claude, then /login"));
}

#[test]
fn a_token_sign_in_with_no_plan_limits_is_never_called_signed_out() {
    // A `CLAUDE_CODE_OAUTH_TOKEN` sign-in runs turns, yet `get_usage` answers it as it answers a signed-out CLI.
    let dir = dir();
    let token = r#"\"tokenSource\":\"CLAUDE_CODE_OAUTH_TOKEN\""#;
    let trace = edited(&claude_trace("get-usage-signed-out"), &[(r#"\"tokenSource\":\"none\""#, token)], &dir.path().join("token.jsonl"));
    let claude = script(&dir.path().join("claude"), &format!("exec '{}' '{trace}' \"$@\"", replay()));
    assert_eq!(ccm_core::claude::usage(&spec(dir.path(), claude), NEVER), no_limits("This sign-in reports no plan limits"));

    // Synthetic: no recording of an API-key sign-in exists. `regenerate_title` reads the same account as signed in.
    let key = r#"\"tokenSource\":\"none\",\"apiKeySource\":\"ANTHROPIC_API_KEY\""#;
    let trace = edited(&claude_trace("get-usage-signed-out"), &[(r#"\"tokenSource\":\"none\""#, key)], &dir.path().join("key.jsonl"));
    let claude = script(&dir.path().join("keyed"), &format!("exec '{}' '{trace}' \"$@\"", replay()));
    assert_eq!(ccm_core::claude::usage(&spec(dir.path(), claude), NEVER), no_limits("This sign-in reports no plan limits"));

    // Synthetic too: Bedrock signs in through AWS, so its account names the provider alone.
    let edits = [(r#"\"tokenSource\":\"none\","#, ""), (r#"\"apiProvider\":\"firstParty\""#, r#"\"apiProvider\":\"bedrock\""#)];
    let trace = edited(&claude_trace("get-usage-signed-out"), &edits, &dir.path().join("bedrock.jsonl"));
    let claude = script(&dir.path().join("bedrock"), &format!("exec '{}' '{trace}' \"$@\"", replay()));
    assert_eq!(ccm_core::claude::usage(&spec(dir.path(), claude), NEVER), no_limits("This sign-in reports no plan limits"));
}

#[test]
fn claude_reads_the_older_windows_and_a_five_hour_limit() {
    let windows = json!({ "subscription_type": "pro", "rate_limits_available": true, "rate_limits": {
        "five_hour": { "utilization": 92, "resets_at": "2026-12-17T23:00:00+00:00" },
        "seven_day": { "utilization": 78.4, "utilization_precise": 78.4, "resets_at": "2026-12-23T18:30:00+00:00" },
        "meter": { "warning": 60, "critical": 85 } } });
    let got = ccm_core::claude::parse_usage(&windows, true).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!((got.plan.as_deref(), got.meter), (Some("Pro"), Meter { warning: 60, critical: 85 }));
    assert_eq!(rows(&got), [("five_hour", "5-hour", 92), ("seven_day", "Weekly · All models", 78)]);
    assert_eq!(spans(&got), [FIVE_HOURS, WEEK]);

    let listed = json!({ "subscription_type": "team_premium", "rate_limits_available": true, "rate_limits": { "limits": [
        { "kind": "five_hour", "group": "five_hour", "percent": 40, "resets_at": null },
        { "kind": "weekly_scoped", "group": "weekly", "percent_precise": 99.6, "scope": null, "scope_key": "opus" },
        { "kind": "weekly_overflow", "group": "weekly", "percent": 140 } ] } });
    let got = ccm_core::claude::parse_usage(&listed, true).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan.as_deref(), Some("Team Premium"), "an unknown plan id as words");
    assert_eq!(
        rows(&got),
        [("five_hour", "5-hour", 40), ("weekly_scoped:opus", "Weekly · Opus", 100), ("weekly_overflow", "Weekly Overflow", 100)]
    );
    assert_eq!(spans(&got), [FIVE_HOURS, WEEK, WEEK], "a limit in the weekly group runs a week");
    let unavailable = json!({ "subscription_type": "max", "rate_limits_available": false });
    assert_eq!(ccm_core::claude::parse_usage(&unavailable, true), no_limits("This sign-in reports no plan limits"));
    let unfetched = json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": null });
    assert_eq!(ccm_core::claude::parse_usage(&unfetched, true), failed("Claude could not fetch its limits"));
}

#[test]
fn agy_keeps_only_the_gemini_weekly_limit() {
    let dir = dir();
    let agy = script(&dir.path().join("agy"), &format!("[ \"$1 $2\" = 'usage --json' ] || exit 9\n{}", agy_usage()));
    let got = ccm_core::agy::usage(&spec(dir.path(), agy), NEVER).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan, None, "a CLI whose acp fails still reports its quota without a plan");
    assert_eq!(rows(&got), [("gemini-weekly", "Gemini · Weekly", 24)]);
    assert_eq!(spans(&got), [WEEK]);
    assert_eq!(got.buckets[0].resets_at_ms, rfc3339_ms("2026-12-19T21:52:07Z"));

    let both = script(
        &dir.path().join("agy-both"),
        &format!(
            "if [ \"$1\" = usage ]; then {}\nelif [ \"$1\" = acp ]; then exec '{}' '{}' \"$@\"\nelse exit 9\nfi",
            agy_usage(),
            replay(),
            crate::cli::agy_trace("tier-1.5.31"),
        ),
    );
    let got = ccm_core::agy::usage(&spec(dir.path(), both), NEVER).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan.as_deref(), Some("Google AI Ultra"));
    assert_eq!(rows(&got), [("gemini-weekly", "Gemini · Weekly", 24)]);

    // An older agy that does not advertise `_meta.antigravity.tier` is never sent `authenticate`.
    let old_acp = script(
        &dir.path().join("agy-old"),
        &format!(
            "if [ \"$1\" = usage ]; then {}\nelse\nread _\nprintf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1}}}}'\nfi",
            agy_usage()
        ),
    );
    let got = ccm_core::agy::usage(&spec(dir.path(), old_acp), NEVER).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan, None);
    assert_eq!(rows(&got), [("gemini-weekly", "Gemini · Weekly", 24)]);

    // An `authenticate` error leaves the quota intact with no plan.
    let err_acp = script(
        &dir.path().join("agy-err"),
        &format!(
            "if [ \"$1\" = usage ]; then {}\nelse\nread _\nprintf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"agentCapabilities\":{{\"_meta\":{{\"antigravity\":{{\"tier\":true}}}}}}}}}}'\nread _\nprintf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":2,\"error\":{{\"code\":-32800,\"message\":\"Sign-in was cancelled.\"}}}}'\nfi",
            agy_usage()
        ),
    );
    let got = ccm_core::agy::usage(&spec(dir.path(), err_acp), NEVER).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan, None);
    assert_eq!(rows(&got), [("gemini-weekly", "Gemini · Weekly", 24)]);
}

#[test]
fn agy_tier_runs_in_parallel_when_oauth_signed_in_and_skips_acp_when_signed_out() {
    let dir = dir();
    let gate = fifo(dir.path(), "acp-started");
    // `usage --json` blocks on `gate` until `acp` writes to it, proving both run concurrently.
    let parallel = script(
        &dir.path().join("agy-parallel"),
        &format!(
            "if [ \"$1 $2\" = 'login --status' ]; then echo 'Signed in as user@example.com (Google OAuth).'\n\
             elif [ \"$1\" = usage ]; then read _ < '{}'\n{}\n\
             elif [ \"$1\" = acp ]; then printf 'go\\n' > '{}'\nexec '{}' '{}' \"$@\"\n\
             else exit 9\nfi",
            path(&gate),
            agy_usage(),
            path(&gate),
            replay(),
            crate::cli::agy_trace("tier-1.5.31"),
        ),
    );
    let got = ccm_core::agy::usage(&spec(dir.path(), parallel), Duration::from_secs(5)).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan.as_deref(), Some("Google AI Ultra"));
    assert_eq!(rows(&got), [("gemini-weekly", "Gemini · Weekly", 24)]);

    // When `login --status` reports signed out, `agy acp` must never run (it would open a browser login flow).
    let acp_ran = dir.path().join("acp-ran");
    let signed_out = script(
        &dir.path().join("agy-signed-out"),
        &format!(
            "if [ \"$1 $2\" = 'login --status' ]; then echo \"Error: not signed in; run 'antigravity login' to sign in\" >&2; exit 1\n\
             elif [ \"$1\" = usage ]; then echo 'Error: Please sign in to view account usage.' >&2; exit 1\n\
             elif [ \"$1\" = acp ]; then echo ran > '{}'; exit 1\n\
             else exit 9\nfi",
            path(&acp_ran),
        ),
    );
    assert_eq!(ccm_core::agy::usage(&spec(dir.path(), signed_out), NEVER), no_limits("Not signed in — run agy to sign in"));
    assert!(!acp_ran.exists(), "signed-out agy must never spawn acp authenticate");

    // A non-OAuth sign-in does not launch `acp` ahead of `usage --json`.
    let non_oauth_acp = dir.path().join("non-oauth-acp");
    let non_oauth = script(
        &dir.path().join("agy-api-key"),
        &format!(
            "if [ \"$1 $2\" = 'login --status' ]; then echo 'Signed in via GEMINI_API_KEY.'\n\
             elif [ \"$1\" = usage ]; then echo 'Error: Please sign in to view account usage.' >&2; exit 1\n\
             elif [ \"$1\" = acp ]; then echo ran > '{}'; exit 1\n\
             else exit 9\nfi",
            path(&non_oauth_acp),
        ),
    );
    assert_eq!(ccm_core::agy::usage(&spec(dir.path(), non_oauth), NEVER), no_limits("Not signed in — run agy to sign in"));
    assert!(!non_oauth_acp.exists(), "non-OAuth login --status defers acp until usage succeeds");
}

#[test]
fn agy_signed_out_garbage_and_an_unknown_group_read_as_the_user_needs() {
    let dir = dir();
    let out = script(
        &dir.path().join("agy"),
        "echo 'Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.' >&2; exit 1",
    );
    assert_eq!(ccm_core::agy::usage(&spec(dir.path(), out), NEVER), no_limits("Not signed in — run agy to sign in"));
    let garbage = script(&dir.path().join("garbage"), "echo 'Fetching usage...'; echo 'boom' >&2; exit 2");
    assert_eq!(ccm_core::agy::usage(&spec(dir.path(), garbage), NEVER), failed("agy printed no usage"));
    let failed_status = r#"{"status":"ERROR","response":"Quota service unavailable"}"#;
    assert_eq!(ccm_core::agy::parse_usage(failed_status), failed("Quota service unavailable"));
    let refused = r#"{"status":"ERROR","response":"Please sign in to view account usage."}"#;
    assert_eq!(ccm_core::agy::parse_usage(refused), no_limits("Not signed in — run agy to sign in"));
    let future = json!({"status": "SUCCESS", "command": {"data": {"groups": [
        {"name": "Imagen Models", "buckets": [
            {"id": "img-daily", "name": "Daily Limit Remaining", "window": "daily", "remaining_fraction": 0.5},
            {"id": "img-5h", "window": "5h", "remaining_fraction": -0.5, "reset_time": "2026-12-17T20:00:00Z"},
            {"id": "img-weekly", "window": "weekly", "remaining_fraction": -0.5, "reset_time": "2026-12-20T20:00:00Z"},
            {"id": "img-full", "window": "weekly", "remaining_fraction": 1.2}
        ]},
        {"name": "Partner Models", "buckets": [
            {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.4}
        ]}
    ]}}});
    let got = ccm_core::agy::parse_usage(&future.to_string()).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(rows(&got), [("img-weekly", "Imagen Models · Weekly", 100), ("img-full", "Imagen Models · Weekly", 0)]);
    assert_eq!(got.buckets[1].resets_at_ms, None, "a full bucket has no timer");
    assert_eq!(spans(&got), [WEEK, WEEK]);
}

#[test]
fn codex_reads_its_plan_and_windows_and_opens_no_thread() {
    let dir = dir();
    let codex = codex_replay(&dir.path().join("codex-cli"), &codex_trace("rate-limits-0.177.4"), &[Vec::new()]);
    let got = ccm_core::codex::usage(&spec(dir.path(), codex.clone()), NEVER).unwrap_or_else(|e| panic!("{e:?}"));
    codex_kept(&codex, 1);
    assert_eq!(got.plan.as_deref(), Some("Pro Lite"));
    assert_eq!(rows(&got), [("codex/primary", "Weekly", 23)]);
    assert_eq!(spans(&got), [WEEK]);
    assert_eq!(got.buckets[0].resets_at_ms, Some(1_797_888_056_000));
}

#[test]
fn codex_names_a_second_limit_and_says_when_it_is_signed_out() {
    let window = |used: u32, mins: u32| json!({ "usedPercent": used, "windowDurationMins": mins, "resetsAt": 1_797_888_056 });
    let read = json!({ "rateLimitsByLimitId": {
        "spark": { "limitId": "spark", "limitName": "GPT-6 Spark", "primary": window(91, 300), "secondary": null, "planType": "plus" },
        "codex": { "limitId": "codex", "primary": window(10, 300), "secondary": window(80, 10080), "planType": "plus" } } });
    let got = ccm_core::codex::usage::read(&read, 0).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(got.plan.as_deref(), Some("Plus"));
    assert_eq!(
        rows(&got),
        [("codex/primary", "5-hour", 10), ("codex/secondary", "Weekly", 80), ("spark/primary", "GPT-6 Spark · 5-hour", 91)]
    );
    assert_eq!(spans(&got), [FIVE_HOURS, WEEK, FIVE_HOURS]);
    let unspanned = json!({ "rateLimits": { "primary": { "usedPercent": 5, "windowDurationMins": 0 } } });
    assert_eq!(ccm_core::codex::usage::read(&unspanned, 0).map(|s| spans(&s)), Ok(vec![None]), "no length: no window");
    assert_eq!(ccm_core::codex::usage::read(&json!({ "rateLimits": { "primary": null } }), 0), no_limits("Codex reported no limits"));

    let dir = dir();
    let refused = r#"{"id":2,"error":{"code":-32600,"message":"codex account authentication required to read rate limits"}}"#;
    let body = format!("read -r _; echo '{{\"id\":1,\"result\":{{}}}}'; read -r _; read -r _; echo '{refused}'; cat >/dev/null");
    let codex = script(&dir.path().join("codex"), &body);
    assert_eq!(ccm_core::codex::usage(&spec(dir.path(), codex), NEVER), no_limits("Not signed in — run codex login"));
}

#[test]
fn codex_treats_zero_percent_reset_at_now_plus_window_as_untimed() {
    let now_s = 1_797_718_590i64;
    let now_ms = now_s * 1000;
    let week_s = 10_080 * 60;
    let five_h_s = 300 * 60;
    let read = json!({ "rateLimitsByLimitId": {
        "codex": {
            "limitId": "codex",
            "planType": "prolite",
            "primary": { "usedPercent": 0, "windowDurationMins": 10080, "resetsAt": now_s + week_s },
            "secondary": { "usedPercent": 0, "windowDurationMins": 300, "resetsAt": now_s + five_h_s - 3 }
        },
        "skew": {
            "limitId": "skew",
            "primary": { "usedPercent": 0, "windowDurationMins": 300, "resetsAt": now_s + five_h_s + 3 }
        },
        "started": {
            "limitId": "started",
            "primary": { "usedPercent": 0, "windowDurationMins": 10080, "resetsAt": now_s + week_s - 120 },
            "secondary": { "usedPercent": 0.4, "windowDurationMins": 10080, "resetsAt": now_s + week_s }
        },
        "used": {
            "limitId": "used",
            "primary": { "usedPercent": 1, "windowDurationMins": 10080, "resetsAt": now_s + week_s }
        }
    } });
    let got = ccm_core::codex::usage::read(&read, now_ms).unwrap_or_else(|e| panic!("{e:?}"));
    let reset = |id: &str| got.buckets.iter().find(|b| b.id == id).and_then(|b| b.resets_at_ms);
    assert_eq!(reset("codex/primary"), None, "0% resetting at exact now + 7d is unstarted");
    assert_eq!(reset("codex/secondary"), None, "0% within RTT slack of now + 5h is unstarted");
    assert_eq!(reset("skew/primary"), None, "0% slightly ahead of now + 5h from clock skew is unstarted");
    assert_eq!(reset("started/primary"), Some((now_s + week_s - 120) * 1000), "0% well inside its window keeps its timer");
    assert_eq!(reset("started/secondary"), Some((now_s + week_s) * 1000), "non-zero fractional usage keeps its timer");
    assert_eq!(reset("used/primary"), Some((now_s + week_s) * 1000), "non-zero usage keeps its timer");

    let dir = dir();
    let mut translator = Translator::new(spec(dir.path(), PathBuf::from("codex")));
    let line = json!({ "method": "account/rateLimits/updated", "params": { "rateLimits": {
        "limitId": "codex", "planType": "prolite",
        "primary": { "usedPercent": 0, "windowDurationMins": 10080, "resetsAt": now_s + week_s },
        "secondary": null } } });
    let out = translator.on_line(&line.to_string(), now_ms);
    let resets: Vec<Option<i64>> = out
        .events
        .iter()
        .filter_map(|e| if let ChatEvent::Usage { usage } = e { Some(usage.buckets[0].resets_at_ms) } else { None })
        .collect();
    assert_eq!(resets, [None], "a rolling notification drops the same placeholder reset");
}

#[test]
fn a_rolling_notification_is_a_partial_snapshot() {
    let dir = dir();
    let mut translator = Translator::new(spec(dir.path(), PathBuf::from("codex")));
    let line = json!({ "method": "account/rateLimits/updated", "params": { "rateLimits": {
        "limitId": "codex", "planType": null, "primary": { "usedPercent": 81, "windowDurationMins": 10080, "resetsAt": null },
        "secondary": null } } });
    let out = translator.on_line(&line.to_string(), 0);
    let usage: Vec<&UsageSnapshot> =
        out.events.iter().filter_map(|e| if let ChatEvent::Usage { usage } = e { Some(usage) } else { None }).collect();
    let bucket = UsageBucket { id: "codex/primary".into(), label: "Weekly".into(), used_percent: 81, resets_at_ms: None, window_ms: WEEK };
    assert_eq!(usage, [&UsageSnapshot { plan: None, buckets: vec![bucket], meter: Meter::default() }], "no plan, only the window named");
    assert_eq!(out.events.len(), 1, "nothing else is said of it");
}

#[test]
fn a_missing_program_is_left_out_and_a_hang_is_ended() {
    let dir = dir();
    let missing = spec(dir.path(), dir.path().join("no-such-claude"));
    assert_eq!(ccm_core::claude::usage(&missing, NEVER), Err(UsageFailure::Missing));
    let hang = script(&dir.path().join("agy"), "exec tail -f /dev/null");
    let got = ccm_core::agy::usage(&spec(dir.path(), hang), Duration::from_millis(300));
    assert_eq!(got, failed("No answer within 300ms"));
}

#[test]
fn the_usage_event_names_its_provider_on_the_wire() {
    let event = ccm_domain::Event::Usage { provider: ccm_domain::Provider::Agy, update: ccm_domain::usage::UsageUpdate::Missing };
    let wire: Value = serde_json::to_value(&event).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(wire, json!({ "event": "usage", "provider": "agy", "update": { "kind": "missing" } }));
}
