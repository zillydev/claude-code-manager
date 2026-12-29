//! Antigravity's account limits: `agy usage --json` (~6 s, from the network) keeping Gemini's weekly quota as `% used`,
//! paired with `agy acp` `authenticate` (~2.5–3 s) for the subscription plan name (`Google AI Ultra`).

use std::time::{Duration, Instant};

use ccm_domain::usage::{Meter, UsageBucket, UsageSnapshot, WEEK_MS, rfc3339_ms};
use serde_json::{Value, json};

use super::rpc::{self, Incoming};
use super::{ACP_ARGS, driver};
use crate::driver::{DriverSpec, UsageFailure};
use crate::process::{Heard, ask_once, converse};
use crate::usage::{answered, percent};
use crate::util::str_at;

const INITIALIZE: u64 = 1;
const AUTHENTICATE: u64 = 2;
/// `agy login --status` reads local credentials in ~0.3 s; bound it so a hung binary never stalls the fetch.
const LOGIN_STATUS_TIMEOUT: Duration = Duration::from_secs(3);
/// `agy acp` `authenticate` makes two network calls (~2.5–3 s); bound it so a broken binary never stalls quota.
const TIER_TIMEOUT: Duration = Duration::from_secs(10);
const SIGNED_OUT: &str = "Not signed in — run agy to sign in";

enum AuthCheck {
    OAuthSignedIn,
    SignedOut,
    Unknown,
}

enum ParallelTier {
    Resolved(Option<String>),
    Deferred,
}

/// What `agy usage --json` prints for the CLI `spec` names, enriched with the account's plan name from `agy acp`;
/// `within` bounds the whole run.
pub fn usage(spec: &DriverSpec, within: Duration) -> Result<UsageSnapshot, UsageFailure> {
    let started = Instant::now();
    // Gate the parallel `agy acp` tier lookup on `agy login --status` confirming Google OAuth: `agy acp`
    // `authenticate` opens a browser sign-in flow when signed out.
    let (asked, parallel_tier) = std::thread::scope(|scope| {
        let tier_task = std::thread::Builder::new().name("ccm-agy-tier".into()).spawn_scoped(scope, || {
            match auth_check(spec, within.min(LOGIN_STATUS_TIMEOUT)) {
                AuthCheck::OAuthSignedIn => {
                    let left = within.saturating_sub(started.elapsed()).min(TIER_TIMEOUT);
                    ParallelTier::Resolved((!left.is_zero()).then(|| tier(spec, left)).flatten())
                }
                AuthCheck::SignedOut => ParallelTier::Resolved(None),
                AuthCheck::Unknown => ParallelTier::Deferred,
            }
        });
        let mut out = String::new();
        let asked = ask_once(driver::command(spec, &["usage", "--json"]), &[], within, |heard| match heard {
            Heard::Line(line) => {
                out.push_str(line);
                out.push('\n');
                None
            }
            Heard::End { stderr, .. } => Some(Ok(parse(&out).map_err(|why| signed_out(stderr).unwrap_or(why)))),
        });
        let parallel_tier = tier_task.ok().and_then(|h| h.join().ok()).unwrap_or(ParallelTier::Deferred);
        (asked, parallel_tier)
    });
    let mut snapshot = answered(asked)?;
    snapshot.plan = match parallel_tier {
        ParallelTier::Resolved(plan) => plan,
        ParallelTier::Deferred => {
            let remaining = within.saturating_sub(started.elapsed()).min(TIER_TIMEOUT);
            (!remaining.is_zero()).then(|| tier(spec, remaining)).flatten()
        }
    };
    Ok(snapshot)
}

fn auth_check(spec: &DriverSpec, within: Duration) -> AuthCheck {
    let mut out = String::new();
    let asked = ask_once(driver::command(spec, &["login", "--status"]), &[], within, |heard| match heard {
        Heard::Line(line) => {
            out.push_str(line);
            out.push('\n');
            None
        }
        Heard::End { stderr, .. } => Some(Ok(classify_auth(&out, stderr))),
    });
    asked.unwrap_or(AuthCheck::Unknown)
}

fn classify_auth(stdout: &str, stderr: &[String]) -> AuthCheck {
    let out = stdout.to_lowercase();
    if out.contains("signed in") && !out.contains("not signed in") && out.contains("oauth") {
        return AuthCheck::OAuthSignedIn;
    }
    if out.contains("not signed in") || stderr.iter().any(|l| l.to_lowercase().contains("not signed in")) {
        return AuthCheck::SignedOut;
    }
    AuthCheck::Unknown
}

/// Best-effort subscription plan name from `agy acp` (`initialize` -> `authenticate` with `oauth-personal`), only when
/// `initialize` advertises `_meta.antigravity.tier: true`. Any error leaves the quota snapshot intact without a plan.
fn tier(spec: &DriverSpec, within: Duration) -> Option<String> {
    let init = rpc::request(
        INITIALIZE,
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": {"name": "claude-code-manager", "version": env!("CARGO_PKG_VERSION")},
        }),
    );
    let asked = converse(driver::command(spec, &ACP_ARGS), &[init], true, within, |heard, say| match heard {
        Heard::Line(line) => {
            let Incoming::Response { id, outcome } = rpc::parse(line)? else { return None };
            match id.as_u64()? {
                INITIALIZE => {
                    let supports =
                        outcome.ok().and_then(|r| r.pointer("/agentCapabilities/_meta/antigravity/tier").and_then(Value::as_bool))
                            == Some(true);
                    if !supports {
                        return Some(Ok(None));
                    }
                    say.push(rpc::request(AUTHENTICATE, "authenticate", json!({"methodId": "oauth-personal"})));
                    None
                }
                AUTHENTICATE => Some(Ok(outcome.ok().as_ref().and_then(tier_name))),
                _ => None,
            }
        }
        Heard::End { .. } => Some(Ok(None)),
    });
    asked.ok().flatten()
}

/// The tier's human name from an ACP `authenticate` result (`_meta.antigravity.tier.name`).
pub fn tier_name(result: &Value) -> Option<String> {
    result.pointer("/_meta/antigravity/tier/name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// Weekly buckets from non-third-party model groups (Gemini weekly), turning `remaining_fraction` into `% used`.
pub fn parse(out: &str) -> Result<UsageSnapshot, UsageFailure> {
    let failed = |why: &str| UsageFailure::Failed(why.to_owned());
    let Some(doc) = out.lines().rev().find_map(|l| serde_json::from_str::<Value>(l.trim()).ok().filter(Value::is_object)) else {
        return Err(signed_out(&[out.to_owned()]).unwrap_or_else(|| failed("agy printed no usage")));
    };
    if let Some(status) = str_at(&doc, "status").filter(|s| *s != "SUCCESS") {
        let why = str_at(&doc, "response").map(str::trim).filter(|r| !r.is_empty()).unwrap_or(status);
        return Err(signed_out(&[why.to_owned()]).unwrap_or_else(|| failed(why)));
    }
    let groups = doc.pointer("/command/data/groups").and_then(Value::as_array).ok_or_else(|| failed("agy listed no limits"))?;
    let mut buckets = Vec::new();
    for group in groups {
        let name = str_at(group, "name").unwrap_or("Models");
        if name.eq_ignore_ascii_case("Claude and GPT models") {
            continue;
        }
        let listed = group.get("buckets").and_then(Value::as_array).into_iter().flatten();
        buckets.extend(listed.filter_map(|b| bucket(group_label(name), b)));
    }
    Ok(UsageSnapshot { plan: None, buckets, meter: Meter::default() })
}

fn group_label(name: &str) -> &str {
    match name {
        "Gemini Models" => "Gemini",
        other => other,
    }
}

fn bucket(group: &str, b: &Value) -> Option<UsageBucket> {
    if str_at(b, "window") != Some("weekly") {
        return None;
    }
    let id = str_at(b, "id");
    if id.is_some_and(|id| id.starts_with("3p-")) {
        return None;
    }
    let left = b.get("remaining_fraction").and_then(Value::as_f64)?;
    let id = id.map_or_else(|| format!("{group}/Weekly"), str::to_owned);
    let used_percent = percent((1.0 - left.clamp(0.0, 1.0)) * 100.0);
    let resets_at_ms = str_at(b, "reset_time").and_then(rfc3339_ms);
    Some(UsageBucket { id, label: format!("{group} · Weekly"), used_percent, resets_at_ms, window_ms: Some(WEEK_MS) })
}

/// agy signed out says so on stderr and exits 1 ("Please sign in to view account usage").
fn signed_out(text: &[String]) -> Option<UsageFailure> {
    text.iter().any(|l| l.to_lowercase().contains("sign in")).then(|| UsageFailure::NoLimits(SIGNED_OUT.to_owned()))
}
