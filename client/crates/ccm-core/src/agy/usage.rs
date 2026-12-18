//! Antigravity's account limits: `agy usage --json` (about 6 s, from the network), whose `command.data.groups` hold a
//! model group's 5-hour and weekly buckets as the fraction left.

use std::time::Duration;

use ccm_domain::usage::{HOUR_MS, Meter, UsageBucket, UsageSnapshot, WEEK_MS, rfc3339_ms};
use serde_json::Value;

use super::driver;
use crate::driver::{DriverSpec, UsageFailure};
use crate::process::{Heard, ask_once};
use crate::usage::{failure, percent};
use crate::util::str_at;

const SIGNED_OUT: &str = "Not signed in — run agy to sign in";

/// What `agy usage --json` prints for the CLI `spec` names; `within` bounds the whole run.
pub fn usage(spec: &DriverSpec, within: Duration) -> Result<UsageSnapshot, UsageFailure> {
    let mut out = String::new();
    let asked = ask_once(driver::command(spec, &["usage", "--json"]), &[], within, |heard| match heard {
        Heard::Line(line) => {
            out.push_str(line);
            out.push('\n');
            None
        }
        Heard::End { stderr } => Some(parse(&out).map_err(|why| signed_out(stderr).unwrap_or(why))),
    });
    asked.map_err(failure)
}

/// The groups in agy's order, each group's 5-hour bucket before its weekly one, `remaining_fraction` turned to `% used`.
pub fn parse(out: &str) -> Result<UsageSnapshot, String> {
    let Some(doc) = out.lines().rev().find_map(|l| serde_json::from_str::<Value>(l.trim()).ok().filter(Value::is_object)) else {
        return Err(signed_out(&[out.to_owned()]).unwrap_or_else(|| "agy printed no usage".to_owned()));
    };
    if let Some(status) = str_at(&doc, "status").filter(|s| *s != "SUCCESS") {
        return Err(str_at(&doc, "response").map(str::trim).filter(|r| !r.is_empty()).unwrap_or(status).to_owned());
    }
    let groups = doc.pointer("/command/data/groups").and_then(Value::as_array).ok_or_else(|| "agy listed no limits".to_owned())?;
    let mut buckets = Vec::new();
    for group in groups {
        let name = str_at(group, "name").unwrap_or("Models");
        let mut listed: Vec<&Value> = group.get("buckets").and_then(Value::as_array).into_iter().flatten().collect();
        listed.sort_by_key(|b| match str_at(b, "window") {
            Some("5h") => 0,
            Some("weekly") => 1,
            _ => 2,
        });
        buckets.extend(listed.into_iter().filter_map(|b| bucket(group_label(name), b)));
    }
    Ok(UsageSnapshot { plan: None, buckets, meter: Meter::default() })
}

fn group_label(name: &str) -> &str {
    match name {
        "Gemini Models" => "Gemini",
        "Claude and GPT models" => "Claude & GPT",
        other => other,
    }
}

fn bucket(group: &str, b: &Value) -> Option<UsageBucket> {
    let left = b.get("remaining_fraction").and_then(Value::as_f64)?;
    let (window, window_ms) = match str_at(b, "window") {
        Some("5h") => ("5h".to_owned(), Some(5 * HOUR_MS)),
        Some("weekly") => ("Weekly".to_owned(), Some(WEEK_MS)),
        _ => (str_at(b, "name").unwrap_or("Limit").to_owned(), None),
    };
    let id = str_at(b, "id").map_or_else(|| format!("{group}/{window}"), str::to_owned);
    let used_percent = percent((1.0 - left.clamp(0.0, 1.0)) * 100.0);
    let resets_at_ms = str_at(b, "reset_time").and_then(rfc3339_ms);
    Some(UsageBucket { id, label: format!("{group} · {window}"), used_percent, resets_at_ms, window_ms })
}

/// agy signed out says so on stderr and exits 1 ("Please sign in to view account usage").
fn signed_out(text: &[String]) -> Option<String> {
    text.iter().any(|l| l.to_lowercase().contains("sign in")).then(|| SIGNED_OUT.to_owned())
}
