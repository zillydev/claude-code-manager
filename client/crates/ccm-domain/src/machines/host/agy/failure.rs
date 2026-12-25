//! Reads an Agy error row's text (`API error (attempt N): …` wrapping a Google API error body) into a `TurnFailure`:
//! its kind, HTTP status, message, the reset time of an exhausted quota and a validation link.

use std::sync::LazyLock;

use regex::Regex;

use crate::backend::chat::TurnFailure;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("a fixed pattern compiles: {e}"))
}

static JSON_CODE: LazyLock<Regex> = LazyLock::new(|| re(r#""code"\s*:\s*(\d{3})\b"#));
static WORD_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:error|http|status(?:\s+code)?|code)\s*[:=]?\s*(\d{3})\b"));
static MESSAGE: LazyLock<Regex> = LazyLock::new(|| re(r#""message"\s*:\s*"((?:[^"\\]|\\.)*)""#));
static VALIDATION_URL: LazyLock<Regex> = LazyLock::new(|| re(r#"(?i)validation_?url"?\s*[:=]\s*"?(https?://[^"\s,}\]]+)"#));
static RESET_STAMP: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"quotaResetTimeStamp"?\s*[:=]\s*"?(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.\d+)?(Z|[+-]\d{2}:\d{2})"#)
});
static RESET_DELAY: LazyLock<Regex> = LazyLock::new(|| re(r#"quotaResetDelay"?\s*[:=]\s*"?((?:\d+(?:\.\d+)?(?:ms|h|m|s))+)"#));
static RETRY_DELAY: LazyLock<Regex> = LazyLock::new(|| re(r#"retryDelay"?\s*[:=]\s*"?(\d+(?:\.\d+)?)s"#));
static RESETS_IN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)resets?\s+(?:in|after)\s+(\d+(?:\.\d+)?\s*[a-z]+(?:(?:\s*,\s*|\s+and\s+|\s*)\d+(?:\.\d+)?\s*[a-z]+)*)"));
static SPAN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(\d+(?:\.\d+)?)\s*(milliseconds?|ms|days?|d|hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)"));

/// gRPC status names Google APIs put in `status`, with the HTTP status each maps to.
const GRPC: [(&str, u16); 8] = [
    ("RESOURCE_EXHAUSTED", 429),
    ("UNAUTHENTICATED", 401),
    ("PERMISSION_DENIED", 403),
    ("INVALID_ARGUMENT", 400),
    ("FAILED_PRECONDITION", 400),
    ("UNAVAILABLE", 503),
    ("INTERNAL", 500),
    ("DEADLINE_EXCEEDED", 504),
];

/// The failure `text` reports; `kind` is `unknown` (Claude's word for it) when nothing in it is recognized.
pub(super) fn parse(text: &str, now_ms: u64) -> TurnFailure {
    let status = status(text);
    TurnFailure {
        kind: kind(text, status).to_string(),
        status,
        message: message(text),
        resets_at: resets_at(text, now_ms),
        action_url: VALIDATION_URL.captures(text).map(|c| c[1].to_string()),
        prompts: Vec::new(),
        texts: Vec::new(),
        stop_reason: None,
        limit: None,
    }
}

fn status(text: &str) -> Option<u16> {
    let numeric = |re: &Regex| re.captures_iter(text).filter_map(|c| c[1].parse::<u16>().ok()).find(|s| (400..600).contains(s));
    numeric(&JSON_CODE).or_else(|| numeric(&WORD_CODE)).or_else(|| GRPC.iter().find(|(name, _)| text.contains(name)).map(|(_, s)| *s))
}

fn kind(text: &str, status: Option<u16>) -> &'static str {
    if text.contains("VALIDATION_REQUIRED") {
        "validation_required"
    } else if text.contains("QUOTA_EXHAUSTED") {
        TurnFailure::QUOTA_EXHAUSTED
    } else if text.contains("INVALID_THINKING_SIGNATURE") {
        "invalid_thinking_signature"
    } else {
        match status {
            Some(429) => "rate_limit",
            Some(401) => "authentication_failed",
            Some(403) => "permission_denied",
            Some(400..=499) => "invalid_request",
            Some(500..=599) => "server_error",
            _ => "unknown",
        }
    }
}

/// The API body's own `message` when it has one, else the whole text.
fn message(text: &str) -> String {
    match MESSAGE.captures(text) {
        Some(c) => unescape(&c[1]),
        None => text.trim().to_string(),
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('u') => match unicode(chars.as_str()) {
                Some((c, rest)) => {
                    out.push(c);
                    chars = rest.chars();
                }
                None => out.push('u'),
            },
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// The character after a `\u`, and what follows it: four hex digits, or a surrogate pair written as two escapes.
fn unicode(s: &str) -> Option<(char, &str)> {
    let unit = |s: &str| u16::from_str_radix(s.get(..4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?, 16).ok();
    let (first, rest) = (unit(s)?, &s[4..]);
    let pair = rest.strip_prefix("\\u").and_then(|low| Some((unit(low)?, &low[4..])));
    if let Some((second, after)) = pair
        && let Some(Ok(c)) = char::decode_utf16([first, second]).next()
        && c.len_utf16() == 2
    {
        return Some((c, after));
    }
    Some((char::from_u32(u32::from(first)).unwrap_or(char::REPLACEMENT_CHARACTER), rest))
}

/// When the quota resets, epoch seconds: an absolute stamp first, then the quota's own delay, the retry delay, and
/// last a "Resets in 2h 5m" phrase.
fn resets_at(text: &str, now_ms: u64) -> Option<i64> {
    if let Some(c) = RESET_STAMP.captures(text) {
        let num = |i: usize| c[i].parse::<i64>().ok();
        let offset = offset_secs(&c[7])?;
        let date = days_from_civil(num(1)?, num(2)?, num(3)?);
        return Some(date * 86_400 + num(4)? * 3_600 + num(5)? * 60 + num(6)? - offset);
    }
    let delay_ms = RESET_DELAY
        .captures(text)
        .and_then(|c| span_ms(&c[1]))
        .or_else(|| RETRY_DELAY.captures(text).and_then(|c| c[1].parse::<f64>().ok()).map(|s| (s * 1000.0).round() as u64))
        .or_else(|| RESETS_IN.captures(text).and_then(|c| span_ms(&c[1])))?;
    i64::try_from((now_ms.saturating_add(delay_ms)).div_ceil(1000)).ok()
}

/// Milliseconds in a duration such as `2h3m4.5s` or `5 hours, 3 minutes`.
fn span_ms(text: &str) -> Option<u64> {
    let mut total = 0.0;
    let mut any = false;
    for c in SPAN.captures_iter(text) {
        let value: f64 = c[1].parse().ok()?;
        let unit = c[2].to_ascii_lowercase();
        let ms = match unit.as_str() {
            "ms" | "millisecond" | "milliseconds" => 1.0,
            u if u.starts_with('d') => 86_400_000.0,
            u if u.starts_with('h') => 3_600_000.0,
            u if u.starts_with('m') => 60_000.0,
            _ => 1000.0,
        };
        total += value * ms;
        any = true;
    }
    any.then_some(total.round() as u64)
}

fn offset_secs(zone: &str) -> Option<i64> {
    if zone == "Z" {
        return Some(0);
    }
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let hours: i64 = zone.get(1..3)?.parse().ok()?;
    let minutes: i64 = zone.get(4..6)?.parse().ok()?;
    Some(sign * (hours * 3_600 + minutes * 60))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
