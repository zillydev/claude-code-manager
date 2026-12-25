use proptest::prelude::*;

use crate::backend::chat::{AgyStep, ChatEvent};
use crate::machines::host::{AgyContinuation, AgyWire, classify_agy_turn};

const NOW_MS: u64 = 1_700_000_000_000;

fn row(idx: i64, step_type: i64, status: i64, error: Option<&str>) -> AgyStep {
    AgyStep { idx, step_type, status, error: error.map(str::to_string), holds: Vec::new() }
}

fn failed(steps: &[AgyStep]) -> crate::backend::chat::TurnFailure {
    classify_agy_turn(10, steps, "end_turn", NOW_MS).unwrap_or_else(|| panic!("a failure: {steps:?}"))
}

const QUOTA: &str = r#"API error (attempt 1): Error 429: {"error":{"code":429,"message":"You have exhausted your capacity on this model.","status":"RESOURCE_EXHAUSTED","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"QUOTA_EXHAUSTED","metadata":{"quotaResetDelay":"2h3m4.5s","quotaResetTimeStamp":"2026-12-03T14:30:00Z"}},{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"7384.5s"}]}}"#;

#[test]
fn a_trailing_error_row_fails_the_turn_with_its_parsed_kind_status_and_reset() {
    let f = failed(&[row(9, 15, 3, None), row(11, 14, 3, None), row(12, 17, 3, Some(QUOTA))]);
    assert_eq!((f.kind.as_str(), f.status), ("quota_exhausted", Some(429)));
    assert_eq!(f.message, "You have exhausted your capacity on this model.");
    // 2026-12-03T14:30:00Z: the absolute stamp wins over both delays.
    assert_eq!(f.resets_at, Some(1_796_308_200));
}

#[test]
fn reset_delays_count_from_now_in_their_order_of_trust() {
    let delay = failed(&[row(11, 17, 3, Some(r#"QUOTA_EXHAUSTED "quotaResetDelay":"1h30m""#))]);
    assert_eq!(delay.resets_at, Some(1_700_000_000 + 5_400));
    let retry = failed(&[row(11, 17, 3, Some(r#"RESOURCE_EXHAUSTED "retryDelay": "42s""#))]);
    assert_eq!((retry.kind.as_str(), retry.status, retry.resets_at), ("rate_limit", Some(429), Some(1_700_000_042)));
    let phrase = failed(&[row(11, 17, 3, Some("Individual quota reached. Resets in 2 hours, 5 minutes."))]);
    assert_eq!(phrase.resets_at, Some(1_700_000_000 + 7_500));
    assert_eq!(phrase.kind, "unknown");
    let offset = failed(&[row(11, 17, 3, Some(r#""quotaResetTimeStamp": "2026-12-03T16:30:00+02:00""#))]);
    assert_eq!(offset.resets_at, Some(1_796_308_200), "a zone offset is taken off");
    let half = failed(&[row(11, 17, 3, Some(r#""retryDelay": "0.5s""#))]);
    assert_eq!(half.resets_at, Some(1_700_000_001), "a part second rounds up, never before the reset");
    let ms = failed(&[row(11, 17, 3, Some(r#""quotaResetDelay": "250ms""#))]);
    assert_eq!(ms.resets_at, Some(1_700_000_001));
    let day = failed(&[row(11, 17, 3, Some("Resets in 1 day."))]);
    assert_eq!(day.resets_at, Some(1_700_000_000 + 86_400));
}

#[test]
fn validation_signature_and_status_kinds() {
    let text = r#"Error 403: {"error":{"code":403,"message":"Verify your account","status":"PERMISSION_DENIED","details":[{"reason":"VALIDATION_REQUIRED","metadata":{"validation_url":"https://accounts.example.com/verify?x=1"}}]}}"#;
    let v = failed(&[row(11, 17, 3, Some(text))]);
    assert_eq!((v.kind.as_str(), v.action_url.as_deref()), ("validation_required", Some("https://accounts.example.com/verify?x=1")));
    assert_eq!(failed(&[row(11, 17, 3, Some("400 INVALID_THINKING_SIGNATURE in turn"))]).kind, "invalid_thinking_signature");
    assert_eq!(failed(&[row(11, 17, 3, Some(r#"{"error":{"code":503,"status":"UNAVAILABLE"}}"#))]).kind, "server_error");
    assert_eq!(failed(&[row(11, 17, 3, Some("rpc error: UNAUTHENTICATED"))]).status, Some(401));
    let body = |code: u16| format!(r#"{{"error":{{"code":{code},"message":"say \"no\"\nnow"}}}}"#);
    let denied = failed(&[row(11, 17, 3, Some(&body(403)))]);
    assert_eq!((denied.kind.as_str(), denied.status), ("permission_denied", Some(403)), "the body's code alone gives the status");
    assert_eq!(denied.message, "say \"no\"\nnow", "the body's message, unescaped");
    let escaped = r#"{"error":{"code":400,"message":"use \u003cb\u003e \ud83d\ude00 \/ C:\\u003c \ud83d \u12"}}"#;
    assert_eq!(failed(&[row(11, 17, 3, Some(escaped))]).message, "use <b> 😀 / C:\\u003c \u{fffd} u12", "a broken escape keeps its text");
    assert_eq!(failed(&[row(11, 17, 3, Some(&body(401)))]).kind, "authentication_failed");
    let planner = failed(&[row(11, 15, 7, Some("HTTP 500 upstream"))]);
    assert_eq!((planner.kind.as_str(), planner.status), ("server_error", Some(500)));
}

#[test]
fn a_recovered_retry_a_stop_and_rows_before_the_baseline_never_fail() {
    let retried = [row(11, 15, 7, None), row(12, 17, 3, Some("API error (attempt 1): stream idle timeout")), row(13, 15, 3, None)];
    assert_eq!(classify_agy_turn(10, &retried, "end_turn", NOW_MS), None);
    assert_eq!(classify_agy_turn(10, &[row(11, 17, 3, Some("boom"))], "cancelled", NOW_MS), None);
    assert_eq!(classify_agy_turn(12, &[row(12, 17, 3, Some("old"))], "end_turn", NOW_MS), None);
    let refusal = classify_agy_turn(10, &[row(11, 15, 3, None)], "refusal", NOW_MS).unwrap_or_else(|| panic!("refusal is quota"));
    assert_eq!((refusal.kind.as_str(), refusal.stop_reason.as_deref()), ("quota_exhausted", Some("refusal")));
}

#[test]
fn detached_work_starts_after_the_reply_and_ends_on_usage() {
    let mut agy = AgyContinuation::new();
    assert_eq!(agy.step(AgyWire::Meta), None, "the commands and title agy sends at start are not background work");
    assert_eq!(agy.step(AgyWire::PromptSent), None);
    assert_eq!(agy.step(AgyWire::Work), None, "an update inside the RPC is the turn itself");
    assert_eq!(agy.step(AgyWire::PromptReplied), None);
    assert_eq!(agy.step(AgyWire::Work), Some(ChatEvent::Detached { active: true }));
    assert_eq!(agy.step(AgyWire::Work), None);
    assert_eq!(agy.step(AgyWire::Usage), Some(ChatEvent::Detached { active: false }));
    agy.step(AgyWire::Work);
    assert_eq!(agy.step(AgyWire::Exit), Some(ChatEvent::Detached { active: false }));
    agy.step(AgyWire::Work);
    assert_eq!(agy.step(AgyWire::PromptSent), Some(ChatEvent::Detached { active: false }), "a new turn ends the stretch");
    assert_eq!(agy.step(AgyWire::Work), None);
}

fn step_row() -> impl Strategy<Value = (i64, i64)> {
    (prop::sample::select(vec![14i64, 15, 17, 23, 132]), prop::sample::select(vec![3i64, 6, 7, 1]))
}

fn wire() -> impl Strategy<Value = AgyWire> {
    prop_oneof![
        Just(AgyWire::PromptSent),
        Just(AgyWire::PromptReplied),
        Just(AgyWire::Work),
        Just(AgyWire::Usage),
        Just(AgyWire::Meta),
        Just(AgyWire::Exit)
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn only_the_last_row_after_the_baseline_decides(
        rows in prop::collection::vec(step_row(), 0..12),
        baseline in 0i64..6,
        rotate in 0usize..12,
    ) {
        let mut steps: Vec<AgyStep> =
            rows.iter().enumerate().map(|(i, (t, s))| row(i as i64, *t, *s, Some("Error 500: x"))).collect();
        let last = steps.iter().filter(|s| s.idx > baseline).max_by_key(|s| s.idx).cloned();
        let len = steps.len().max(1);
        steps.rotate_left(rotate % len);
        let verdict = classify_agy_turn(baseline, &steps, "end_turn", NOW_MS);
        match last {
            Some(r) if r.step_type == 17 => prop_assert!(verdict.is_some(), "a trailing 17 always fails"),
            Some(r) if r.step_type == 15 && r.status == 7 => prop_assert!(verdict.is_some()),
            _ => prop_assert!(verdict.is_none(), "a 17 followed by a later row was a retry: {steps:?}"),
        }
    }

    #[test]
    fn detached_toggles_alternate_and_never_start_inside_a_prompt(wires in prop::collection::vec(wire(), 0..40)) {
        let mut agy = AgyContinuation::new();
        let mut shown = false;
        for w in wires {
            let open = agy.in_turn();
            let toggle = agy.step(w);
            prop_assert!(w != AgyWire::Meta || toggle.is_none(), "metadata never toggles");
            if let Some(ChatEvent::Detached { active }) = toggle {
                prop_assert_ne!(active, shown, "toggles alternate");
                prop_assert!(!active || !open, "detached only with no prompt RPC open");
                shown = active;
            }
            prop_assert_eq!(agy.is_detached(), shown);
            prop_assert!(!(agy.in_turn() && agy.is_detached()), "a running turn is never background work");
        }
    }
}
