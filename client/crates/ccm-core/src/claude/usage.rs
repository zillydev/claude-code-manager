//! Claude's account limits: a hostless `claude -p` asked `initialize`, then `get_usage`, whose `rate_limits.limits`
//! names each limit (the 5-hour window, the weekly one, a model's own weekly one) with its `% used` and reset.

use std::time::Duration;

use ccm_domain::usage::{HOUR_MS, Meter, UsageBucket, UsageSnapshot, WEEK_MS, rfc3339_ms};
use serde_json::Value;

use super::{hostless, wire};
use crate::driver::{DriverSpec, UsageFailure};
use crate::process::Heard;
use crate::usage::{answered, percent, title_words};
use crate::util::str_at;

const ASK: &str = "ccm-usage-init";
const USAGE: &str = "ccm-usage";
const SIGNED_OUT: &str = "Not signed in — run claude, then /login";
/// A sign-in with no plan limits to report: an API key, or a `CLAUDE_CODE_OAUTH_TOKEN` setup token.
const NO_LIMITS: &str = "This sign-in reports no plan limits";

/// What `get_usage` says of the account the CLI `spec` names is signed in to; `within` bounds the whole run.
pub fn usage(spec: &DriverSpec, within: Duration) -> Result<UsageSnapshot, UsageFailure> {
    let lines = [wire::initialize(ASK), wire::get_usage(USAGE)];
    let (mut account, mut said) = (None::<Account>, None::<Result<Value, String>>);
    let asked = hostless::ask(spec, &lines, within, |heard| {
        match heard {
            Heard::Line(line) => match hostless::answer(line)? {
                a if a.request_id == ASK => account = Some(account_from(a.said.as_ref().ok())),
                a if a.request_id == USAGE => {
                    said = Some(a.said.map_err(|why| if why.is_empty() { "Claude refused get_usage".into() } else { why }))
                }
                _ => return None,
            },
            Heard::End { .. } => {
                account.get_or_insert(Account { signed_in: true, plan: None });
            }
        }
        // A signed-out CLI and a token sign-in answer `get_usage` alike: `initialize` tells them apart and names the plan.
        let (account, said) = (account.as_ref()?, said.take()?);
        Some(said.map(|r| {
            let mut snapshot = parse(&r, account.signed_in)?;
            if let Some(label) = &account.plan {
                snapshot.plan = Some(label.clone());
            }
            Ok(snapshot)
        }))
    });
    answered(asked)
}

struct Account {
    signed_in: bool,
    plan: Option<String>,
}

/// Whether `initialize`'s `account` names a sign-in (`tokenSource: "none"` when signed out) and its display plan name.
fn account_from(initialized: Option<&Value>) -> Account {
    let Some(initialized) = initialized else {
        return Account { signed_in: false, plan: None };
    };
    let signed_in = initialized.pointer("/account/tokenSource").and_then(Value::as_str) != Some("none");
    let label = initialized
        .pointer("/account/subscriptionType")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| if s.chars().any(|c| c.is_ascii_uppercase() || c == ' ') { s.to_owned() } else { plan(s) });
    Account { signed_in, plan: label }
}

/// A `get_usage` answer's limits: `rate_limits.limits` in the CLI's order, or its older `five_hour` and `seven_day`
/// when it lists none; `percent_precise` rounded, as the CLI's own meter draws it.
pub fn parse(response: &Value, signed_in: bool) -> Result<UsageSnapshot, UsageFailure> {
    let plan = str_at(response, "subscription_type").filter(|p| !p.is_empty()).map(plan);
    if response.get("rate_limits_available").and_then(Value::as_bool) != Some(true) {
        return Err(UsageFailure::NoLimits(if signed_in { NO_LIMITS } else { SIGNED_OUT }.to_owned()));
    }
    // Null while available: the CLI could not fetch them this time.
    let Some(limits) = response.get("rate_limits").filter(|l| l.is_object()) else {
        return Err(UsageFailure::Failed("Claude could not fetch its limits".to_owned()));
    };
    let level = |key: &str, or: u8| limits.pointer(key).and_then(Value::as_u64).and_then(|v| u8::try_from(v).ok()).unwrap_or(or);
    let defaults = Meter::default();
    let meter = Meter { warning: level("/meter/warning", defaults.warning), critical: level("/meter/critical", defaults.critical) };
    let listed: Vec<UsageBucket> = limits.get("limits").and_then(Value::as_array).into_iter().flatten().filter_map(bucket).collect();
    let buckets = if listed.is_empty() { windows(limits) } else { listed };
    Ok(UsageSnapshot { plan, buckets, meter })
}

fn plan(id: &str) -> String {
    match id {
        "max" => "Max".to_owned(),
        "pro" => "Pro".to_owned(),
        "team" => "Team".to_owned(),
        "enterprise" => "Enterprise".to_owned(),
        "free" => "Free".to_owned(),
        other => title_words(other),
    }
}

/// One `limits` entry; its id is its `kind`, and a scoped one's scope key with it.
fn bucket(entry: &Value) -> Option<UsageBucket> {
    let kind = str_at(entry, "kind")?;
    let share = entry.get("percent_precise").or_else(|| entry.get("percent")).and_then(Value::as_f64)?;
    let model = entry.pointer("/scope/model/display_name").and_then(Value::as_str).filter(|m| !m.is_empty());
    let scope = str_at(entry, "scope_key").filter(|k| !k.is_empty());
    let group = str_at(entry, "group");
    let weekly = |label: String| (label, Some(WEEK_MS));
    let (label, window_ms) = match (kind, group) {
        ("five_hour" | "session", _) | (_, Some("five_hour")) => ("5-hour".to_owned(), Some(5 * HOUR_MS)),
        ("weekly_all", _) => weekly("Weekly · All models".to_owned()),
        ("weekly_scoped", _) => weekly(format!("Weekly · {}", model.map_or_else(|| title_words(scope.unwrap_or("scoped")), str::to_owned))),
        (other, Some("weekly")) => weekly(title_words(other)),
        (other, _) => (title_words(other), None),
    };
    let id = scope.map_or_else(|| kind.to_owned(), |scope| format!("{kind}:{scope}"));
    let resets_at_ms = str_at(entry, "resets_at").and_then(rfc3339_ms);
    Some(UsageBucket { id, label, used_percent: percent(share), resets_at_ms, window_ms })
}

/// `five_hour` and `seven_day`, each `{utilization, resets_at}` or null.
fn windows(limits: &Value) -> Vec<UsageBucket> {
    [("five_hour", "5-hour", 5 * HOUR_MS), ("seven_day", "Weekly · All models", WEEK_MS)]
        .into_iter()
        .filter_map(|(id, label, span_ms)| {
            let window = limits.get(id).filter(|w| w.is_object())?;
            let share = window.get("utilization_precise").or_else(|| window.get("utilization")).and_then(Value::as_f64)?;
            let resets_at_ms = str_at(window, "resets_at").and_then(rfc3339_ms);
            let used_percent = percent(share);
            Some(UsageBucket { id: id.to_owned(), label: label.to_owned(), used_percent, resets_at_ms, window_ms: Some(span_ms) })
        })
        .collect()
}
