//! Codex's account limits: one `codex app-server` asked `initialize`, then `account/rateLimits/read`, whose snapshots
//! (one per limit id) hold a primary and an optional secondary window; a running host's `account/rateLimits/updated`
//! carries one snapshot of the same shape, with only what changed.

use std::time::Duration;

use ccm_domain::usage::{Meter, UsageBucket, UsageSnapshot};
use serde_json::Value;

use super::rpc::{self, Incoming};
use super::{APP_SERVER_ARGS, ENV_REMOVE};
use crate::driver::{DriverSpec, UsageFailure};
use crate::hosts::{Clock, wall_clock};
use crate::process::{Heard, converse};
use crate::usage::{answered, percent, title_words};
use crate::util::str_at;

const INITIALIZE: u64 = 1;
const READ: u64 = 2;
/// The limit every plan has; any other is named in its buckets' labels.
const DEFAULT_LIMIT: &str = "codex";
const SIGNED_OUT: &str = "Not signed in — run codex login";
/// Margin around `now + window` when deciding whether Codex's `resetsAt` at `0%` is an unstarted window's placeholder.
const IDLE_RESET_SLACK_MS: u64 = 60_000;

/// What `account/rateLimits/read` says of the account the CLI `spec` names is signed in to; `within` bounds the run.
pub fn usage(spec: &DriverSpec, within: Duration) -> Result<UsageSnapshot, UsageFailure> {
    usage_on(spec, within, &wall_clock())
}

/// Like [`usage`], comparing `resetsAt` against `clock` when deciding whether a `0%` rolling window has started.
pub fn usage_on(spec: &DriverSpec, within: Duration, clock: &Clock) -> Result<UsageSnapshot, UsageFailure> {
    let command = spec.command(&APP_SERVER_ARGS, &ENV_REMOVE);
    let asked = converse(command, &[rpc::initialize(INITIALIZE)], true, within, |heard, say| {
        let Heard::Line(line) = heard else { return None };
        let Some(Incoming::Response { id, outcome }) = rpc::parse(line) else { return None };
        match id.as_u64()? {
            INITIALIZE => {
                say.push(rpc::initialized());
                say.push(rpc::request(READ, "account/rateLimits/read", Value::Null));
                None
            }
            READ => Some(Ok(match outcome {
                Ok(result) => read(&result, clock()),
                Err(err) if err.message.contains("authentication") => Err(UsageFailure::NoLimits(SIGNED_OUT.to_owned())),
                Err(err) => Err(UsageFailure::Failed(err.message)),
            })),
            _ => None,
        }
    });
    answered(asked)
}

/// A `account/rateLimits/read` result at `now_ms`: every snapshot of `rateLimitsByLimitId` (the default limit first),
/// else its one `rateLimits`.
pub fn read(result: &Value, now_ms: i64) -> Result<UsageSnapshot, UsageFailure> {
    let mut snapshots: Vec<&Value> =
        result.get("rateLimitsByLimitId").and_then(Value::as_object).into_iter().flat_map(|m| m.values()).collect();
    if snapshots.is_empty() {
        snapshots.extend(result.get("rateLimits").filter(|s| s.is_object()));
    }
    snapshots.sort_by_key(|s| str_at(s, "limitId") != Some(DEFAULT_LIMIT));
    let parts: Vec<UsageSnapshot> = snapshots.into_iter().map(|s| limits(s, now_ms)).collect();
    if parts.iter().all(|p| p.buckets.is_empty()) {
        return Err(UsageFailure::NoLimits("Codex reported no limits".to_owned()));
    }
    Ok(parts.into_iter().fold(UsageSnapshot::default(), |all, part| all.merged(part)))
}

/// One `RateLimitSnapshot` at `now_ms`, holding only the windows and plan it names, as a notification's is folded in.
pub fn limits(snapshot: &Value, now_ms: i64) -> UsageSnapshot {
    let limit = str_at(snapshot, "limitId").unwrap_or(DEFAULT_LIMIT);
    let name = (limit != DEFAULT_LIMIT).then(|| str_at(snapshot, "limitName").map_or_else(|| title_words(limit), str::to_owned));
    let buckets = ["primary", "secondary"]
        .into_iter()
        .filter_map(|slot| {
            let window = snapshot.get(slot).filter(|w| w.is_object())?;
            let used = window.get("usedPercent").and_then(Value::as_f64)?;
            let mins = window.get("windowDurationMins").and_then(Value::as_i64);
            let span = window_label(mins);
            let label = name.as_ref().map_or_else(|| span.clone(), |name| format!("{name} · {span}"));
            let window_ms = mins.filter(|&m| m > 0).map(|m| m.saturating_mul(60_000));
            let resets_at_ms = window
                .get("resetsAt")
                .and_then(Value::as_i64)
                .map(|s| s.saturating_mul(1000))
                .filter(|&at| !idle_reset(used, at, window_ms, now_ms));
            Some(UsageBucket { id: format!("{limit}/{slot}"), label, used_percent: percent(used), resets_at_ms, window_ms })
        })
        .collect();
    UsageSnapshot { plan: str_at(snapshot, "planType").and_then(plan), buckets, meter: Meter::default() }
}

/// Codex fills an unstarted `0%` rolling window's `resetsAt` with `now + window` on every poll instead of omitting it.
fn idle_reset(used: f64, resets_at_ms: i64, window_ms: Option<i64>, now_ms: i64) -> bool {
    used <= 0.0 && window_ms.is_some_and(|span| resets_at_ms.abs_diff(now_ms.saturating_add(span)) <= IDLE_RESET_SLACK_MS)
}

fn plan(id: &str) -> Option<String> {
    let known = match id {
        "unknown" | "" => return None,
        "prolite" => "Pro Lite",
        "promax" => "Pro Max",
        "plus" => "Plus",
        "pro" => "Pro",
        "team" => "Team",
        "free" => "Free",
        "go" => "Go",
        "business" => "Business",
        "enterprise" => "Enterprise",
        "edu" => "Edu",
        other => return Some(title_words(other)),
    };
    Some(known.to_owned())
}

fn window_label(mins: Option<i64>) -> String {
    match mins {
        Some(300) => "5-hour".to_owned(),
        Some(1440) => "Daily".to_owned(),
        Some(10080) => "Weekly".to_owned(),
        Some(m) if m > 0 && m % 1440 == 0 => format!("{}-day", m / 1440),
        Some(m) if m > 0 && m % 60 == 0 => format!("{}-hour", m / 60),
        Some(m) if m > 0 => format!("{m}-minute"),
        _ => "Limit".to_owned(),
    }
}
