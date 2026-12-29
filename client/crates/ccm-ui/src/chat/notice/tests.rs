//! The notices for each failure and exit, and Edit putting the prompts back, with Antigravity's kinds. Local time is
//! UTC here, so a date written below is the local one.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{HostExit, PromptId, TurnFailure};
use ccm_domain::find::query::LocalDateTime;

use super::*;
use crate::tokens::Tone;

const C: Provider = Provider::Claude;
const A: Provider = Provider::Agy;

fn utc(_: i64) -> i32 {
    0
}

fn ms(month: u8, day: u8, hour: u8, minute: u8) -> i64 {
    LocalDateTime::new(2026, month, day, hour, minute).map_or(0, |t| t.to_epoch_secs(0) * 1000)
}

/// 2026-11-26 09:00, and a limit resetting at 11:30 the same day.
fn now() -> i64 {
    ms(11, 26, 9, 0)
}

fn fail(kind: &str, status: Option<u16>, message: &str) -> TurnFailure {
    TurnFailure {
        kind: kind.into(),
        status,
        message: message.into(),
        resets_at: None,
        action_url: None,
        prompts: Vec::new(),
        texts: Vec::new(),
        stop_reason: None,
        limit: None,
    }
}

fn notice(f: &TurnFailure, provider: Provider) -> Notice {
    turn_notice(f, provider, now(), &utc, None)
}

#[test]
fn a_limit_says_when_it_resets_and_turns_to_retry_once_it_has() {
    let at = |reset: i64, now: i64| limit_notice(limit_name(Some("five_hour"), C), Some(reset / 1000), now, &utc);
    let resets = ms(11, 26, 11, 30);
    let future = at(resets, now());
    assert_eq!(future.text, "You've used your 5-hour limit. It resets at 11:30 AM.");
    assert_eq!((future.tone, future.primary.clone(), future.changes_at_ms), (Tone::Warning, None, Some(resets)));
    assert_eq!(future.actions, [Action::Retry, Action::Dismiss]);
    let passed = at(resets, resets);
    assert_eq!((passed.text.as_str(), passed.tone), ("Your 5-hour limit reset at 11:30 AM.", Tone::Muted));
    assert_eq!((passed.primary, passed.changes_at_ms), (Some(Action::Retry), None));
    assert_eq!(at(resets, ms(11, 26, 11, 29)).text, "You've used your 5-hour limit. It resets at 11:30 AM.");
    assert_eq!(at(resets, ms(11, 26, 11, 31)).text, "Your 5-hour limit reset at 11:30 AM.");
    assert_eq!(at(ms(11, 25, 23, 0), resets).text, "Your 5-hour limit reset on Wed 25 Nov at 11:00 PM.");
    let none = notice(&fail("rate_limit", Some(429), "You've hit your usage limit."), C);
    assert_eq!((none.text.as_str(), none.tone, none.primary), ("You've reached your usage limit.", Tone::Warning, None));
    let named = TurnFailure { resets_at: Some(resets / 1000), limit: Some("seven_day_opus".into()), ..fail("rate_limit", Some(429), "") };
    assert_eq!(notice(&named, C).text, "You've used your weekly Opus limit. It resets at 11:30 AM.");
    let quota = TurnFailure { resets_at: Some(ms(11, 26, 11, 30) / 1000), ..fail("quota_exhausted", None, "quota") };
    assert_eq!(notice(&quota, A).text, "You've used your Antigravity quota. It resets at 11:30 AM.");
}

#[test]
fn reset_times_read_as_today_tomorrow_or_a_date() {
    let w = |at: i64, now: i64| when(at, now, &utc);
    assert_eq!(w(ms(11, 27, 0, 5), now()), "tomorrow at 12:05 AM");
    assert_eq!(w(ms(11, 27, 9, 0), now()), "tomorrow at 9:00 AM");
    assert_eq!(w(ms(11, 27, 23, 59), now()), "tomorrow at 11:59 PM");
    assert_eq!(w(ms(12, 2, 9, 0), now()), "on Wed 2 Dec at 9:00 AM");
    assert_eq!(w(ms(11, 28, 0, 0), now()), "on Sat 28 Nov at 12:00 AM");
    assert_eq!(w(ms(12, 1, 9, 0), ms(11, 30, 22, 0)), "tomorrow at 9:00 AM", "across a month's end");
    assert_eq!(w(ms(11, 26, 12, 0), now()), "at 12:00 PM");
    let ahead = |_: i64| 600;
    assert_eq!(when(ms(11, 26, 14, 30), now(), &ahead), "tomorrow at 12:30 AM", "the local day, ten hours east");
    assert_eq!(limit_name(Some("seven_day"), C), "weekly limit");
    assert_eq!(limit_name(Some("seven_day_overage_included"), C), "weekly limit");
    assert_eq!(limit_name(Some("seven_day_opus"), C), "weekly Opus limit");
    assert_eq!(limit_name(Some("seven_day_sonnet"), C), "weekly Sonnet limit");
    assert_eq!(limit_name(Some("overage"), C), "extra usage");
    assert_eq!(limit_name(Some("other"), C), "usage limit");
}

#[test]
fn server_auth_account_and_size_failures() {
    let server = "Claude's servers had a problem, so this reply failed. Try again in a moment.";
    for f in [
        fail("server_error", Some(500), "x"),
        fail("server_error", Some(529), "Overloaded"),
        fail("overloaded", None, ""),
        fail("api_error", Some(503), ""),
    ] {
        let n = notice(&f, C);
        assert_eq!((n.text.as_str(), n.detail, n.primary), (server, None, Some(Action::Retry)), "{f:?}");
    }
    assert_eq!(
        notice(&fail("server_error", Some(502), "x"), A).text,
        "Antigravity's servers had a problem, so this reply failed. Try again in a moment."
    );
    let signed_out = notice(&fail("authentication_failed", Some(401), "Not logged in · Please run /login"), C);
    assert_eq!(signed_out.text, "Claude wasn't signed in. To sign in, run claude in a terminal and type /login there.");
    assert_eq!((signed_out.actions, signed_out.detail), (vec![Action::Dismiss], None));
    assert_eq!(
        notice(&fail("authentication_failed", Some(401), "Invalid API key"), A).text,
        "Antigravity wasn't signed in. To sign in, run agy in a terminal and sign in there."
    );
    for text in ["Invalid API key · Fix external API key", "Your organization's setting forbids it", "Something new"] {
        let n = notice(&fail("authentication_failed", Some(401), text), C);
        assert_eq!(
            (n.text.as_str(), n.detail.as_deref(), n.tooltip.as_deref()),
            ("Claude can't use this account right now.", Some(text), None)
        );
    }
    assert_eq!(notice(&fail("billing_error", None, "Add credits"), C).text, "Claude can't use this account right now.");
    assert_eq!(notice(&fail("permission_denied", Some(403), "denied"), A).text, "Antigravity can't use this account right now.");
    let long = notice(&fail("invalid_request", Some(400), "Prompt is too long: 210000 tokens > 200000"), C);
    assert_eq!(
        long.text,
        "This is more than the model can take at once, and compacting can't make it fit. Start a new session with + New, with less pasted or attached."
    );
    assert!(long.primary.is_none());
}

#[test]
fn any_other_failure_shows_the_first_line_and_retries() {
    let raw = "\nAn image in the conversation exceeds the dimension limit.\nmore";
    let n = notice(&fail("invalid_request", Some(400), raw), C);
    assert_eq!((n.text.as_str(), n.tone), ("This reply failed.", Tone::Danger));
    assert_eq!((n.detail.as_deref(), n.tooltip.as_deref()), (Some("An image in the conversation exceeds the dimension limit."), Some(raw)));
    assert_eq!(n.actions, [Action::Retry, Action::Dismiss]);
    let end_turn = notice(&fail("unknown", None, "the model failed mid-reply"), A);
    assert_eq!((end_turn.text.as_str(), end_turn.detail.as_deref()), ("This reply failed.", Some("the model failed mid-reply")));
    let blank = notice(&fail("unknown", None, "  "), C);
    assert_eq!((blank.detail, blank.tooltip), (None, None));
}

#[test]
fn agy_validation_links_to_its_page_and_a_refusal_offers_edit() {
    let url = "https://example.com/validate-account";
    let f = TurnFailure {
        action_url: Some(url.into()),
        ..fail("validation_required", Some(403), "Verify your account to keep using this model.")
    };
    let n = notice(&f, A);
    assert_eq!(n.text, "Antigravity needs you to verify your account.");
    assert_eq!(
        (n.primary.clone(), n.detail.as_deref()),
        (Some(Action::OpenUrl(url.into())), Some("Verify your account to keep using this model."))
    );
    assert_eq!(n.primary.map(|a| (a.label(), a.tooltip())), Some(("Open link", Some(url.to_string()))));
    let refusal = TurnFailure { texts: vec!["one".into()], prompts: vec![PromptId("p".into())], ..fail("refusal", None, "") };
    let r = notice(&refusal, C);
    assert_eq!(
        (r.text.as_str(), r.tone, r.primary),
        ("Claude's safeguards ended this reply. Edit your message and send it again.", Tone::Warning, Some(Action::Edit))
    );
    assert_eq!(notice(&fail("refusal", None, ""), C).actions, [Action::Dismiss]);
    // Claude names a refusal by the reply's stop reason, whatever its error kind; a server error still reads as one.
    let stopped = TurnFailure { stop_reason: Some("refusal".into()), texts: vec!["one".into()], ..fail("unknown", None, "") };
    assert_eq!((notice(&stopped, C).tone, notice(&stopped, C).primary), (Tone::Warning, Some(Action::Edit)));
    let server = TurnFailure { stop_reason: Some("refusal".into()), ..fail("server_error", Some(500), "") };
    assert!(notice(&server, C).text.starts_with("Claude's servers had a problem"));
}

fn exit(stderr: &[&str], at_start: bool, during: bool) -> HostExit {
    HostExit {
        code: Some(1),
        stderr_tail: stderr.iter().map(|s| s.to_string()).collect(),
        closed: false,
        at_start,
        during_turn: during,
        spawn_failed: false,
    }
}

#[test]
fn a_crash_and_a_failed_start_put_back_what_they_returned() {
    let crash = |returned, during| exit_notice(&exit(&["at x", "Error: boom"], false, during), returned, C);
    let Some(mid) = crash(0, true) else { panic!("a notice") };
    assert_eq!(mid.text, "Claude stopped unexpectedly. Your next message starts it again.");
    assert_eq!(
        (mid.detail.as_deref(), mid.tooltip.as_deref(), mid.primary),
        (Some("Error: boom"), Some("at x\nError: boom"), Some(Action::Retry))
    );
    assert_eq!(crash(0, false).map(|n| n.actions), Some(vec![Action::Dismiss]), "not during a turn: nothing to retry");
    assert_eq!(
        crash(1, true).map(|n| (n.text, n.primary)),
        Some(("Claude stopped unexpectedly. Your queued message is back in the box; sending it starts Claude again.".into(), None))
    );
    assert_eq!(
        crash(2, true).map(|n| n.text),
        Some("Claude stopped unexpectedly. Your queued messages are back in the box; sending them starts Claude again.".into())
    );
    let quiet = exit_notice(&exit(&[], false, true), 0, C);
    assert_eq!(quiet.map(|n| (n.detail, n.tooltip)), Some((None, None)));
    let start = |returned| exit_notice(&exit(&["No such file or directory (os error 2)"], true, false), returned, A);
    let Some(one) = start(1) else { panic!("a notice") };
    assert_eq!(one.text, "Antigravity couldn't start, so your message is back in the box.");
    assert_eq!((one.detail.as_deref(), one.tooltip.as_deref()), (Some("No such file or directory (os error 2)"), None));
    assert_eq!(start(3).map(|n| n.text), Some("Antigravity couldn't start, so your messages are back in the box.".into()));
    assert_eq!(start(0).map(|n| n.text), Some("Antigravity couldn't start, so your message is back in the box.".into()));
    assert_eq!(exit_notice(&HostExit { closed: true, ..exit(&["bye"], false, true) }, 0, C), None, "a close is no crash");
}

#[test]
fn an_exit_notice_quotes_stderr_as_drawn() {
    let said = |stderr: &[&str]| exit_notice(&exit(stderr, false, true), 0, C).map(|n| (n.detail, n.tooltip));
    assert_eq!(said(&["bad config", "\u{1b}[0m"]), Some((Some("bad config".into()), None)));
    assert_eq!(said(&["\u{1b}[31m\u{1b}[0m"]), Some((None, None)));
    assert_eq!(said(&["\u{1b}[31mbad config\u{1b}[0m"]), Some((Some("bad config".into()), None)));
    assert_eq!(said(&["\u{1b}[1mat x\u{1b}[0m", "\u{1b}[31mboom\u{1b}[0m"]), Some((Some("boom".into()), Some("at x\nboom".into()))));
    let unfinished = said(&["\u{1b}]0;unfinished", "at x", "Error: boom"]);
    assert_eq!(unfinished, Some((Some("Error: boom".into()), Some("at x\nError: boom".into()))), "an open escape ends with its line");
}

#[test]
fn edit_puts_the_prompts_back_ahead_of_the_draft_once() {
    let texts = ["one".to_string(), "two".to_string()];
    let (first, caret) = edit_into("draft", &texts);
    assert_eq!((first.as_str(), caret), ("one\n\ntwo\n\ndraft", 10));
    assert_eq!(edit_into(&first, &texts), (first.clone(), 8), "a second Edit leaves one copy");
    assert_eq!(edit_into("one more", &["one".to_string()]).0, "one\n\none more");
    assert_eq!(edit_into("", &texts), ("one\n\ntwo".to_string(), 8));
    assert_eq!(Action::Retry.tooltip().as_deref(), Some("Send “continue”"));
    assert_eq!(Action::Edit.tooltip().as_deref(), Some("Edit in the box (↑)"));
}

#[test]
fn a_remote_session_signs_in_over_ssh() {
    let f = fail("authentication_failed", None, "Not logged in");
    let n = turn_notice(&f, Provider::Claude, now(), &utc, Some("omarchy"));
    assert_eq!(n.text, "Claude wasn't signed in. To sign in, run ssh -t omarchy claude and type /login there.");
    let n = turn_notice(&f, Provider::Codex, now(), &utc, Some("dev@box"));
    assert!(n.text.ends_with("run ssh -t dev@box codex login."), "{}", n.text);
}

/// OpenCode answers for any vendor, so its notices name none and add what the vendor said.
#[test]
fn an_opencode_failure_is_its_model_providers() {
    let of = |kind: &str, status, says: &str| {
        let n = turn_notice(&fail(kind, status, says), Provider::OpenCode, now(), &utc, None);
        (n.text, n.detail.unwrap_or_default())
    };
    let boom = of("server_error", Some(500), "boom");
    assert_eq!(boom, ("The model provider had a problem, so this reply failed. Try again in a moment.".into(), "boom".into()));
    let key = of("authentication_failed", Some(401), "Incorrect API key provided");
    let how = "OpenCode wasn't signed in to the model provider. To sign in, run opencode auth login in a terminal.";
    assert_eq!(key, (how.into(), "Incorrect API key provided".into()));
    let quota = of("rate_limit", Some(429), "You exceeded your current quota");
    assert_eq!(quota, ("You've reached your usage limit.".into(), "You exceeded your current quota".into()));
    assert_eq!(of("refusal", None, "").0, "The model provider's safeguards ended this reply. Edit your message and send it again.");
}
