//! The notice over the box when a turn failed or the CLI ended (`turn_notice`, `exit_notice`), in plain words naming
//! who answers, with what the user can do about it. A usage limit's notice changes tense when it resets.

use ccm_domain::backend::chat::{HostExit, TurnFailure};
use ccm_domain::find::query::LocalDateTime;
use ccm_domain::{Provider, ansi};

use super::NEW_BUTTON;
use crate::tokens::Tone;

/// Retry sends this, never the failed prompt.
pub const RETRY_PROMPT: &str = "continue";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send `RETRY_PROMPT`.
    Retry,
    /// The failed turn's prompts back into the box (`edit_into`).
    Edit,
    /// A page the CLI asks the user to visit.
    OpenUrl(String),
    Dismiss,
}

impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Action::Retry => "Retry",
            Action::Edit => "Edit",
            Action::OpenUrl(_) => "Open link",
            Action::Dismiss => "Dismiss",
        }
    }

    pub fn tooltip(&self) -> Option<String> {
        match self {
            Action::Retry => Some(format!("Send “{RETRY_PROMPT}”")),
            Action::Edit => Some("Edit in the box (↑)".into()),
            Action::OpenUrl(url) => Some(url.clone()),
            Action::Dismiss => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// `Muted` for information, `Warning`, `Danger`.
    pub tone: Tone,
    pub text: String,
    /// A dim line under it: what the CLI said, first line.
    pub detail: Option<String>,
    /// The whole of what the CLI said, when it says more than `detail`.
    pub tooltip: Option<String>,
    /// In order; `Dismiss` is always last.
    pub actions: Vec<Action>,
    /// The action drawn filled.
    pub primary: Option<Action>,
    /// When a limit resets, epoch ms, while that is ahead: the notice reads differently from then on.
    pub changes_at_ms: Option<i64>,
}

impl Notice {
    fn new(tone: Tone, text: String, actions: Vec<Action>) -> Notice {
        let primary = actions.first().cloned();
        let mut actions = actions;
        actions.push(Action::Dismiss);
        Notice { tone, text, detail: None, tooltip: None, actions, primary, changes_at_ms: None }
    }

    fn said(self, (detail, whole): (Option<String>, Option<String>)) -> Notice {
        let tooltip = whole.filter(|w| Some(w.trim()) != detail.as_deref());
        Notice { detail, tooltip, ..self }
    }
}

/// The detail line and tooltip for what the CLI said: its first non-blank line, and the whole.
fn cli_said(text: &str) -> (Option<String>, Option<String>) {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
    (first, (!text.trim().is_empty()).then(|| text.to_string()))
}

/// What a limit is called, by Claude's `rateLimitType`; Agy names none.
pub fn limit_name(limit: Option<&str>, provider: Provider) -> &'static str {
    match (limit, provider) {
        (Some("five_hour"), _) => "5-hour limit",
        (Some("seven_day" | "seven_day_overage_included"), _) => "weekly limit",
        (Some("seven_day_opus"), _) => "weekly Opus limit",
        (Some("seven_day_sonnet"), _) => "weekly Sonnet limit",
        (Some("overage"), _) => "extra usage",
        (_, Provider::Agy) => "Antigravity quota",
        (_, Provider::Claude | Provider::Codex | Provider::OpenCode) => "usage limit",
    }
}

/// Whose servers answer, as a sentence begins with them and names them later: OpenCode stands in front of many vendors'.
pub(super) fn servers(provider: Provider) -> (String, String) {
    if provider == Provider::OpenCode {
        return ("The model provider".into(), "the model provider".into());
    }
    let theirs = format!("{}'s servers", provider.who());
    (theirs.clone(), theirs)
}

const SIGNED_OUT: [&str; 3] = ["Not logged in", "Login expired", "Authentication required"];
const ACCOUNT: [&str; 6] =
    ["oauth_org_not_allowed", "account_on_hold", "verification_required", "billing_error", "cloud_credential_error", "permission_denied"];

/// The notice for a failed turn. `zone` gives the local offset from UTC (minutes) at an epoch ms; `ssh` is a remote
/// session's SSH destination, where signing in happens.
pub fn turn_notice(f: &TurnFailure, provider: Provider, now_ms: i64, zone: &dyn Fn(i64) -> i32, ssh: Option<&str>) -> Notice {
    let w = provider.who();
    let kind = f.kind.as_str();
    // Which vendor it is, and which of its limits, only the message says.
    let vendor = |notice: Notice| if provider == Provider::OpenCode { notice.said(cli_said(&f.message)) } else { notice };
    match kind {
        "rate_limit" | TurnFailure::QUOTA_EXHAUSTED => {
            return vendor(limit_notice(limit_name(f.limit.as_deref(), provider), f.resets_at, now_ms, zone));
        }
        "validation_required" => {
            let actions = f.action_url.iter().map(|u| Action::OpenUrl(u.clone())).collect();
            return Notice::new(Tone::Danger, format!("{w} needs you to verify your account."), actions).said(cli_said(&f.message));
        }
        _ => {}
    }
    let auth = kind == "authentication_failed";
    if auth && (matches!(provider, Provider::Agy | Provider::OpenCode) || SIGNED_OUT.iter().any(|s| f.message.trim_start().starts_with(s)))
    {
        let how = match (provider, ssh) {
            (Provider::Claude, None) => "run claude in a terminal and type /login there".to_owned(),
            (Provider::Agy, None) => "run agy in a terminal and sign in there".to_owned(),
            (Provider::Codex, None) => "run codex login in a terminal".to_owned(),
            (Provider::OpenCode, None) => "run opencode auth login in a terminal".to_owned(),
            (Provider::Claude, Some(to)) => format!("run ssh -t {to} claude and type /login there"),
            (Provider::Agy, Some(to)) => format!("run ssh -t {to} agy and sign in there"),
            (Provider::Codex, Some(to)) => format!("run ssh -t {to} codex login"),
            (Provider::OpenCode, Some(to)) => format!("run ssh -t {to} opencode auth login"),
        };
        let to = if provider == Provider::OpenCode { " to the model provider" } else { "" };
        return vendor(Notice::new(Tone::Danger, format!("{w} wasn't signed in{to}. To sign in, {how}."), Vec::new()));
    }
    if auth || ACCOUNT.contains(&kind) {
        return Notice::new(Tone::Danger, format!("{w} can't use this account right now."), Vec::new()).said(cli_said(&f.message));
    }
    if matches!(kind, "server_error" | "overloaded") || f.status.is_some_and(|s| s >= 500) {
        let text = format!("{} had a problem, so this reply failed. Try again in a moment.", servers(provider).0);
        return vendor(Notice::new(Tone::Danger, text, vec![Action::Retry]));
    }
    if kind == "invalid_request" && f.message.trim_start().starts_with("Prompt is too long") {
        let text = format!(
            "This is more than the model can take at once, and compacting can't make it fit. Start a new session with {NEW_BUTTON}, with less pasted or attached."
        );
        return Notice::new(Tone::Danger, text, Vec::new());
    }
    if kind == "refusal" || f.stop_reason.as_deref() == Some("refusal") {
        let actions = if f.texts.is_empty() { Vec::new() } else { vec![Action::Edit] };
        let whose = if provider == Provider::OpenCode { servers(provider).0 } else { w.to_owned() };
        return Notice::new(Tone::Warning, format!("{whose}'s safeguards ended this reply. Edit your message and send it again."), actions);
    }
    Notice::new(Tone::Danger, "This reply failed.".into(), vec![Action::Retry]).said(cli_said(&f.message))
}

fn limit_notice(name: &str, resets_at: Option<i64>, now_ms: i64, zone: &dyn Fn(i64) -> i32) -> Notice {
    let Some(at_ms) = resets_at.map(|s| s * 1000) else {
        return Notice { primary: None, ..Notice::new(Tone::Warning, format!("You've reached your {name}."), vec![Action::Retry]) };
    };
    let at = when(at_ms, now_ms, zone);
    if at_ms > now_ms {
        let notice = Notice::new(Tone::Warning, format!("You've used your {name}. It resets {at}."), vec![Action::Retry]);
        return Notice { primary: None, changes_at_ms: Some(at_ms), ..notice };
    }
    Notice::new(Tone::Muted, format!("Your {name} reset {at}."), vec![Action::Retry])
}

/// The notice for a CLI that ended on its own (none for one the client closed). `returned`: the prompts its exit put
/// back in the box.
pub fn exit_notice(exit: &HostExit, returned: u32, provider: Provider) -> Option<Notice> {
    if exit.closed {
        return None;
    }
    let w = provider.who();
    // Each entry on its own, so an unterminated escape on one line can't swallow the lines after it.
    let drawn: Vec<String> = exit.stderr_tail.iter().map(|l| ansi::strip(l)).collect();
    let detail = ansi::last_drawn_line(&drawn);
    let tail = drawn.join("\n").trim().to_string();
    let said = (detail, (!tail.is_empty()).then_some(tail));
    if exit.at_start {
        let back = if returned > 1 { "messages are" } else { "message is" };
        let notice = Notice::new(Tone::Danger, format!("{w} couldn't start, so your {back} back in the box."), Vec::new());
        return Some(notice.said(said));
    }
    let text = match returned {
        0 => format!("{w} stopped unexpectedly. Your next message starts it again."),
        1 => format!("{w} stopped unexpectedly. Your queued message is back in the box; sending it starts {w} again."),
        _ => format!("{w} stopped unexpectedly. Your queued messages are back in the box; sending them starts {w} again."),
    };
    let actions = if exit.during_turn && returned == 0 { vec![Action::Retry] } else { Vec::new() };
    Some(Notice::new(Tone::Danger, text, actions).said(said))
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// 1970-01-01 was a Thursday, counting from Sunday.
const EPOCH_WEEKDAY: i64 = 4;
const DAY_SECS: i64 = 86_400;

/// When `at_ms` falls, as local time says it from `now_ms`: `at 11:30 AM`, `tomorrow at 9:00 AM`, `on Wed 2 Dec at 9:00 AM`.
pub fn when(at_ms: i64, now_ms: i64, zone: &dyn Fn(i64) -> i32) -> String {
    let local = |ms: i64| LocalDateTime::from_epoch_secs(ms.div_euclid(1000), zone(ms));
    let (Some(at), Some(now)) = (local(at_ms), local(now_ms)) else { return String::new() };
    let day = |t: LocalDateTime| LocalDateTime { hour: 0, minute: 0, ..t }.to_epoch_secs(0).div_euclid(DAY_SECS);
    let hour = if at.hour % 12 == 0 { 12 } else { at.hour % 12 };
    let time = format!("{hour}:{:02} {}", at.minute, if at.hour < 12 { "AM" } else { "PM" });
    match day(at) - day(now) {
        0 => format!("at {time}"),
        1 => format!("tomorrow at {time}"),
        _ => {
            let weekday = WEEKDAYS[(day(at) + EPOCH_WEEKDAY).rem_euclid(7) as usize];
            let month = MONTHS[usize::from(at.month.saturating_sub(1))];
            format!("on {weekday} {} {month} at {time}", at.day)
        }
    }
}

/// The box after Edit puts the failed turn's `texts` back: ahead of what it holds, once (a second Edit only moves the
/// caret), with the caret after them.
pub fn edit_into(box_text: &str, texts: &[String]) -> (String, usize) {
    let text = texts.join("\n\n");
    if box_text == text || box_text.starts_with(&format!("{text}\n\n")) {
        return (box_text.to_string(), text.len());
    }
    if box_text.is_empty() {
        return (text.clone(), text.len());
    }
    let ahead = format!("{text}\n\n");
    (format!("{ahead}{box_text}"), ahead.len())
}

#[cfg(test)]
mod tests;
